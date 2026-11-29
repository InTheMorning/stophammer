//! Admission rules for music podcasts (ADR 0114 section 3).

use std::collections::HashSet;

use rusqlite::{Connection, params};

use crate::db::feed_group_condition;
use crate::ingest::{IngestFeedData, IngestValueTimeSplit};
use crate::model::ValueTimeSplitForm;

/// A music show episode has this number of known songs or more (§3.4).
pub const SHOW_EPISODE_SONGS: usize = 6;
/// The minimum part of music show episodes for a whole feed (§3.4).
pub const FEED_MIN_SHOW_PART: f64 = 0.5;
/// The minimum number of music show episodes for a whole feed (§3.4).
pub const FEED_MIN_SHOW_EPISODES: usize = 3;
/// A shown episode has this number of known songs or more (§3.4).
pub const EPISODE_MIN_SONGS: usize = 3;
/// The minimum number of shown episodes (§3.4).
pub const FEED_MIN_SHOWN_EPISODES: usize = 1;

/// The result of the rule for one feed body (§3.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdmissionResult {
    WholeFeed,
    EpisodesOnly(HashSet<String>),
    Refused(RefusalReason),
}

/// The reason of a refusal (§3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalReason {
    NoSong,
    TooFewEpisodes,
}

/// Reads `MUSIC_PODCAST_ALLOW_GUIDS` (§3.6). The values are lower case.
#[must_use]
pub fn allow_guids_from_env() -> HashSet<String> {
    std::env::var("MUSIC_PODCAST_ALLOW_GUIDS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|guid| !guid.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// Applies the music show cutoffs to one feed body.
///
/// # Errors
///
/// Returns an error when the known-song callback fails.
pub fn admission_result<F, S>(
    feed: &IngestFeedData,
    allow_guids: &HashSet<String, S>,
    mut known_song: F,
) -> rusqlite::Result<AdmissionResult>
where
    S: std::hash::BuildHasher,
    F: FnMut(&IngestValueTimeSplit) -> rusqlite::Result<bool>,
{
    if allow_guids.contains(&feed.feed_guid.trim().to_ascii_lowercase()) {
        return Ok(AdmissionResult::WholeFeed);
    }

    let mut show_episodes = HashSet::new();
    let mut music_show_count = 0;
    let mut any_song = false;
    for episode in &feed.tracks {
        let mut songs = 0;
        for split in &episode.value_time_splits {
            if split.form == ValueTimeSplitForm::Remote && known_song(split)? {
                songs += 1;
            }
        }
        any_song |= songs > 0;
        if songs >= SHOW_EPISODE_SONGS {
            music_show_count += 1;
        }
        if songs >= EPISODE_MIN_SONGS {
            show_episodes.insert(episode.track_guid.clone());
        }
    }

    let episode_count = feed.tracks.len();
    let show_count = f64::from(u32::try_from(music_show_count).unwrap_or(u32::MAX));
    let episodes = f64::from(u32::try_from(episode_count).unwrap_or(u32::MAX));
    if music_show_count >= FEED_MIN_SHOW_EPISODES
        && episode_count > 0
        && (show_count / episodes) >= FEED_MIN_SHOW_PART
    {
        return Ok(AdmissionResult::WholeFeed);
    }
    if show_episodes.len() >= FEED_MIN_SHOWN_EPISODES {
        return Ok(AdmissionResult::EpisodesOnly(show_episodes));
    }
    Ok(AdmissionResult::Refused(if any_song {
        RefusalReason::TooFewEpisodes
    } else {
        RefusalReason::NoSong
    }))
}

/// Checks whether a remote split names a held music feed or track.
///
/// # Errors
///
/// Returns a database error when the lookup fails.
pub fn known_song(conn: &Connection, split: &IngestValueTimeSplit) -> rusqlite::Result<bool> {
    if split.form != ValueTimeSplitForm::Remote {
        return Ok(false);
    }
    let in_group = feed_group_condition("f", 2);
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM feeds f WHERE f.feed_guid = ?1 AND {in_group}) OR EXISTS(SELECT 1 FROM tracks t JOIN feeds f ON f.feed_guid = t.feed_guid WHERE t.track_guid = ?3 AND {in_group})"
    );
    conn.query_row(
        &sql,
        params![split.remote_feed_guid, "music", split.remote_item_guid],
        |row| row.get(0),
    )
}
