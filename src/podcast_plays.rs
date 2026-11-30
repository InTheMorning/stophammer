//! Database reads for podcast plays of music tracks (ADR 0115).

use std::collections::HashMap;

use rusqlite::{Connection, params, params_from_iter, types::Value};

use crate::db::{self, DbError};

#[cfg(feature = "test-util")]
static PLAY_COUNTS_FOR_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Resets the test count for calls to `play_counts_for`.
#[cfg(feature = "test-util")]
pub fn reset_play_counts_for_calls() {
    PLAY_COUNTS_FOR_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);
}

/// Returns the test count for calls to `play_counts_for`.
#[cfg(feature = "test-util")]
pub fn play_counts_for_calls() -> usize {
    PLAY_COUNTS_FOR_CALLS.load(std::sync::atomic::Ordering::SeqCst)
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayRow {
    pub feed_guid: String,
    pub feed_title: String,
    pub feed_image_url: Option<String>,
    pub track_guid: String,
    pub title: String,
    pub pub_date: Option<i64>,
    pub entry_count: i64,
    pub first_start_time_secs: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlayCounts {
    pub podcast_play_count: i64,
    pub podcast_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayCursor {
    pub pub_date: Option<i64>,
    pub feed_guid: String,
    pub track_guid: String,
}

// Keep the match rule in one SQL fragment for every read.
fn match_rule(feed: &str, track: &str, music_group_param: usize) -> String {
    format!(
        "v.form = 'remote' AND v.remote_item_guid IS NOT NULL AND v.remote_item_guid != '' \
         AND v.remote_item_guid = {track} AND (v.remote_feed_guid = {feed} OR \
         (NOT EXISTS (SELECT 1 FROM feeds known WHERE known.feed_guid = v.remote_feed_guid) \
          AND (SELECT COUNT(*) FROM tracks mt JOIN feeds mf ON mf.feed_guid = mt.feed_guid \
               WHERE mt.track_guid = v.remote_item_guid AND {}) = 1))",
        db::feed_group_condition("mf", music_group_param)
    )
}

const PLAY_FROM: &str = " FROM value_time_splits v \
    JOIN tracks ep ON ep.feed_guid = v.source_feed_guid AND ep.track_guid = v.source_track_guid \
    JOIN feeds pf ON pf.feed_guid = ep.feed_guid ";

const PLAY_FILTER: &str = " AND ep.hidden = 0 AND ";

fn grouped_sql(feed: &str, track: &str) -> String {
    format!(
        "SELECT pf.feed_guid, pf.title, pf.image_url, ep.track_guid, ep.title, ep.pub_date, \
         COUNT(*), CAST(MIN(v.start_time_secs) AS INTEGER){PLAY_FROM} \
         WHERE {} {PLAY_FILTER}{} GROUP BY pf.feed_guid, ep.track_guid",
        db::feed_group_condition("pf", 3),
        match_rule(feed, track, 4)
    )
}

/// Reads one ordered page of podcast plays.
///
/// # Errors
///
/// Returns an error when `SQLite` cannot read the play rows.
pub fn plays_page(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
    after: Option<&PlayCursor>,
    limit: usize,
) -> Result<(Vec<PlayRow>, Option<PlayCursor>), DbError> {
    let mut sql = grouped_sql("?1", "?2");
    if after.is_some() {
        sql.push_str(" HAVING (?5 IS NULL AND (ep.pub_date IS NULL AND (pf.feed_guid, ep.track_guid) > (?6, ?7))) \
            OR (?5 IS NOT NULL AND (ep.pub_date IS NULL OR ep.pub_date < ?5 OR \
            (ep.pub_date = ?5 AND (pf.feed_guid, ep.track_guid) > (?6, ?7))))");
    }
    sql.push_str(
        " ORDER BY (ep.pub_date IS NULL), ep.pub_date DESC, pf.feed_guid, ep.track_guid LIMIT ?8",
    );
    let limit = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(
            params![
                feed_guid,
                track_guid,
                "podcast",
                "music",
                after.and_then(|c| c.pub_date),
                after.map_or("", |c| c.feed_guid.as_str()),
                after.map_or("", |c| c.track_guid.as_str()),
                limit
            ],
            |row| {
                Ok(PlayRow {
                    feed_guid: row.get(0)?,
                    feed_title: row.get(1)?,
                    feed_image_url: row.get(2)?,
                    track_guid: row.get(3)?,
                    title: row.get(4)?,
                    pub_date: row.get(5)?,
                    entry_count: row.get(6)?,
                    first_start_time_secs: row.get(7)?,
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let has_more = rows.len() > usize::try_from(limit.saturating_sub(1)).unwrap_or(0);
    let mut rows = rows;
    if has_more {
        rows.pop();
    }
    let cursor = has_more
        .then(|| rows.last())
        .flatten()
        .map(|row| PlayCursor {
            pub_date: row.pub_date,
            feed_guid: row.feed_guid.clone(),
            track_guid: row.track_guid.clone(),
        });
    Ok((rows, cursor))
}

/// Reads the play and podcast counts for one song.
///
/// # Errors
///
/// Returns an error when `SQLite` cannot read the counts.
pub fn play_counts(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<PlayCounts, DbError> {
    Ok(
        *play_counts_for(conn, &[(feed_guid.to_owned(), track_guid.to_owned())])?
            .get(&(feed_guid.to_owned(), track_guid.to_owned()))
            .unwrap_or(&PlayCounts::default()),
    )
}

/// Reads play and podcast counts for a set of songs in one SQL statement.
///
/// # Errors
///
/// Returns an error when `SQLite` cannot read the counts.
pub fn play_counts_for(
    conn: &Connection,
    songs: &[(String, String)],
) -> Result<HashMap<(String, String), PlayCounts>, DbError> {
    #[cfg(feature = "test-util")]
    PLAY_COUNTS_FOR_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if songs.is_empty() {
        return Ok(HashMap::new());
    }
    let values = (0..songs.len())
        .map(|i| format!("(?{}, ?{})", i * 2 + 1, i * 2 + 2))
        .collect::<Vec<_>>()
        .join(",");
    let group_param = songs.len() * 2 + 1;
    let music_param = group_param + 1;
    let rule = match_rule("t.feed_guid", "t.track_guid", music_param);
    let sql = format!(
        "WITH target(feed_guid,track_guid) AS (VALUES {values}), plays AS ( \
         SELECT t.feed_guid,t.track_guid,pf.feed_guid podcast_guid,ep.track_guid episode_guid \
         FROM target t JOIN value_time_splits v ON v.remote_item_guid=t.track_guid \
         JOIN tracks ep ON ep.feed_guid=v.source_feed_guid AND ep.track_guid=v.source_track_guid \
         JOIN feeds pf ON pf.feed_guid=ep.feed_guid \
         WHERE ep.hidden=0 AND {} AND {rule} GROUP BY t.feed_guid,t.track_guid,pf.feed_guid,ep.track_guid) \
         SELECT t.feed_guid,t.track_guid,COUNT(p.episode_guid),COUNT(DISTINCT p.podcast_guid) \
         FROM target t LEFT JOIN plays p ON p.feed_guid=t.feed_guid AND p.track_guid=t.track_guid \
         GROUP BY t.feed_guid,t.track_guid",
        db::feed_group_condition("pf", group_param)
    );
    let mut bind: Vec<Value> = songs
        .iter()
        .flat_map(|(f, t)| [Value::Text(f.clone()), Value::Text(t.clone())])
        .collect();
    bind.push(Value::Text("podcast".into()));
    bind.push(Value::Text("music".into()));
    let mut result = HashMap::new();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(bind), |row| {
        Ok((
            (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
            PlayCounts {
                podcast_play_count: row.get(2)?,
                podcast_count: row.get(3)?,
            },
        ))
    })?;
    for row in rows {
        let (key, counts) = row?;
        result.insert(key, counts);
    }
    Ok(result)
}
