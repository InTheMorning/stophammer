//! Removal of the repeated replace events of the event log (ADR 0134).
//!
//! ADR 0116 stops new repeated events. This module removes the old ones from
//! a copy of a database that no process uses. It keeps the last event of each
//! group, so a node that applies the short log gets the same source rows.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::db::DbError;

/// The replace events of the seven source layers (ADR 0116 item 3).
const SOURCE_LAYER_EVENTS: [&str; 7] = [
    "source_contributor_claims_replaced",
    "source_entity_ids_replaced",
    "source_entity_links_replaced",
    "source_release_claims_replaced",
    "source_item_enclosures_replaced",
    "source_item_transcripts_replaced",
    "source_platform_claims_replaced",
];

const FEED_RETIRED: &str = "feed_retired";
const FEED_GUID_CHANGED: &str = "feed_guid_changed";

/// The result of [`write_reduced_database`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovalReport {
    /// The number of events before the removal.
    pub events_before: i64,
    /// The number of removed events.
    pub removed: usize,
    /// The highest `seq`, which is equal before and after the removal.
    pub highest_seq: i64,
    /// The size of the `-wal` file of the copy after the delete, in bytes.
    pub wal_bytes: u64,
    /// The size of the source file, in bytes.
    pub bytes_before: u64,
    /// The size of the new file, in bytes.
    pub bytes_after: u64,
}

/// Deletes the repeated replace events of the log and gives their number.
///
/// A group is a sequence of events of one source layer and one subject with
/// an equal payload. The comparison ignores each `observed_at`, the row IDs
/// and the sequence of the rows. The last event of each group stays. A
/// `feed_retired` or `feed_guid_changed` event of the subject ends a group
/// (ADR 0134 §1).
///
/// # Errors
///
/// Returns [`DbError`] if a query fails or a payload is not JSON. No event is
/// deleted then.
pub fn remove_repeated_events(conn: &mut Connection) -> Result<usize, DbError> {
    let tx = conn.transaction()?;
    let repeated = repeated_event_seqs(&tx)?;
    {
        let mut delete = tx.prepare("DELETE FROM events WHERE seq = ?1")?;
        for seq in &repeated {
            delete.execute(params![seq])?;
        }
    }
    tx.commit()?;
    Ok(repeated.len())
}

/// Writes `target` as a copy of `source` without the repeated events.
///
/// The function changes no row of `source`. It moves the `-wal` file of
/// `source` into the database file first, and it fails if a process uses
/// `source`. It writes a copy beside `target`, removes the events there and
/// writes `target` from the copy with `VACUUM INTO`. Then it does the checks
/// of ADR 0134 §5. It deletes the copy, and it deletes `target` after an error.
///
/// # Errors
///
/// Returns [`DbError`] if `target` or the copy exists, if a process uses
/// `source`, if a file or database operation fails, or if a check fails.
pub fn write_reduced_database(source: &Path, target: &Path) -> Result<RemovalReport, DbError> {
    let work = with_suffix(target, ".work");
    for path in [target, &work] {
        if path.exists() {
            return Err(DbError::Other(format!("{} exists", path.display())));
        }
    }
    close_wal(source)?;
    let result = reduce(source, &work, target);
    for path in [
        &work,
        &with_suffix(&work, "-wal"),
        &with_suffix(&work, "-journal"),
    ] {
        remove_if_present(path)?;
    }
    if result.is_err() {
        remove_if_present(target)?;
        remove_if_present(&with_suffix(target, "-journal"))?;
    }
    result
}

fn reduce(source: &Path, work: &Path, target: &Path) -> Result<RemovalReport, DbError> {
    std::fs::copy(source, work).map_err(|e| file_error(work, &e))?;
    let mut conn = open_exclusive(work)?;
    let removed = remove_repeated_events(&mut conn)?;
    let wal_bytes = std::fs::metadata(with_suffix(work, "-wal")).map_or(0, |meta| meta.len());
    conn.execute(
        "VACUUM INTO ?1",
        params![
            target
                .to_str()
                .ok_or_else(|| { DbError::Other(format!("{} is not UTF-8", target.display())) })?
        ],
    )?;
    drop(conn);

    let (before, after) = (open_unused(source)?, open_unused(target)?);
    let (events_before, highest_seq) = compare(&before, &after, removed)?;
    Ok(RemovalReport {
        events_before,
        removed,
        highest_seq,
        wal_bytes,
        bytes_before: file_size(source)?,
        bytes_after: file_size(target)?,
    })
}

/// Gives the `seq` of each event that a later equal event repeats.
fn repeated_event_seqs(conn: &Connection) -> Result<Vec<i64>, DbError> {
    let types = SOURCE_LAYER_EVENTS
        .iter()
        .chain(&[FEED_RETIRED, FEED_GUID_CHANGED])
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(", ");
    // The index gives the rows in sequence, so SQLite does not sort the
    // payloads in a temporary file.
    let mut stmt = conn.prepare(&format!(
        "SELECT seq, event_type, subject_guid, payload_json \
         FROM events INDEXED BY idx_events_seq_unique \
         WHERE event_type IN ({types}) ORDER BY seq"
    ))?;
    let mut rows = stmt.query([])?;

    // For each subject, the newest event of each source layer.
    let mut open_groups: HashMap<String, HashMap<String, (i64, [u8; 32])>> = HashMap::new();
    let mut repeated = Vec::new();
    while let Some(row) = rows.next()? {
        let seq: i64 = row.get(0)?;
        let event_type: String = row.get(1)?;
        let subject: String = row.get(2)?;
        let payload: Value = serde_json::from_str(row.get_ref(3)?.as_str().map_err(|e| {
            DbError::Other(format!("the payload of event {seq} is not text: {e}"))
        })?)?;
        match event_type.as_str() {
            FEED_RETIRED => {
                open_groups.remove(&subject);
            }
            FEED_GUID_CHANGED => {
                open_groups.remove(&subject);
                for field in ["old_guid", "new_guid"] {
                    if let Some(guid) = payload[field].as_str() {
                        open_groups.remove(guid);
                    }
                }
            }
            _ => {
                let digest = layer_digest(payload);
                let previous = open_groups
                    .entry(subject)
                    .or_default()
                    .insert(event_type, (seq, digest));
                if let Some((previous_seq, previous_digest)) = previous
                    && previous_digest == digest
                {
                    repeated.push(previous_seq);
                }
            }
        }
    }
    Ok(repeated)
}

/// Gives a digest of the facts of a replace payload.
///
/// `observed_at`, the row IDs and the sequence of the rows are not facts of
/// the source.
fn layer_digest(mut payload: Value) -> [u8; 32] {
    if let Some(fields) = payload.as_object_mut() {
        for rows in fields.values_mut().filter_map(Value::as_array_mut) {
            for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                row.remove("observed_at");
                row.remove("id");
            }
            rows.sort_by_cached_key(Value::to_string);
        }
    }
    Sha256::digest(payload.to_string()).into()
}

/// Does the checks of ADR 0134 §5 and gives the number of events and the
/// highest `seq` before the removal.
fn compare(before: &Connection, after: &Connection, removed: usize) -> Result<(i64, i64), DbError> {
    let integrity: String = after.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        return Err(DbError::Other(format!("integrity_check: {integrity}")));
    }

    let tables = table_names(before)?;
    if tables != table_names(after)? {
        return Err(DbError::Other("the tables are different".into()));
    }
    for table in tables.iter().filter(|name| *name != "events") {
        let sql = format!("SELECT COUNT(*) FROM \"{}\"", table.replace('"', "\"\""));
        let count = |conn: &Connection| conn.query_row(&sql, [], |row| row.get::<_, i64>(0));
        let (old, new) = (count(before)?, count(after)?);
        if old != new {
            return Err(DbError::Other(format!(
                "table {table} has {old} rows before and {new} rows after"
            )));
        }
    }

    let log = |conn: &Connection| {
        conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(seq), 0) FROM events",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
    };
    let (events_before, highest_before) = log(before)?;
    let (events_after, highest_after) = log(after)?;
    if highest_before != highest_after {
        return Err(DbError::Other(format!(
            "the highest seq is {highest_before} before and {highest_after} after"
        )));
    }
    if i64::try_from(removed).ok() != Some(events_before - events_after) {
        return Err(DbError::Other(format!(
            "{removed} events removed, but {events_before} before and {events_after} after"
        )));
    }
    if newest_events(before)? != newest_events(after)? {
        return Err(DbError::Other(
            "the newest events of the types and subjects are different".into(),
        ));
    }
    Ok((events_before, highest_before))
}

/// Gives the names of the tables that store rows, also the shadow tables of
/// a search index. A virtual table has no root page.
fn table_names(conn: &Connection) -> Result<Vec<String>, DbError> {
    let names = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND rootpage > 0 ORDER BY name",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(names)
}

/// Gives the `seq`, the ID and the signature of the newest event of each type
/// and subject.
fn newest_events(conn: &Connection) -> Result<HashSet<(i64, String, String)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT seq, event_type, subject_guid, event_id, signature \
         FROM events INDEXED BY idx_events_seq_unique ORDER BY seq",
    )?;
    let mut rows = stmt.query([])?;
    let mut newest = HashMap::new();
    while let Some(row) = rows.next()? {
        let key: (String, String) = (row.get(1)?, row.get(2)?);
        newest.insert(key, (row.get(0)?, row.get(3)?, row.get(4)?));
    }
    Ok(newest.into_values().collect())
}

/// Moves the `-wal` file of `path` into the database file, and removes the
/// side files.
fn close_wal(path: &Path) -> Result<(), DbError> {
    let conn = open_exclusive(path)?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    conn.close().map_err(|(_, e)| DbError::from(e))?;
    // An exclusive connection does not use the `-shm` file, so it does not
    // delete one that a stopped process left. The last usual connection does.
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    conn.close().map_err(|(_, e)| DbError::from(e))?;
    for side_file in [with_suffix(path, "-wal"), with_suffix(path, "-shm")] {
        if side_file.exists() {
            return Err(DbError::Other(format!(
                "{} exists, so a process can use the database",
                side_file.display()
            )));
        }
    }
    Ok(())
}

/// Opens a database for this connection only. Fails if a process uses it.
fn open_exclusive(path: &Path) -> Result<Connection, DbError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.execute_batch(
        "PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT; PRAGMA cache_size = -65536;",
    )?;
    Ok(conn)
}

/// Opens a file that no process changes, and makes no side file.
fn open_unused(path: &Path) -> Result<Connection, DbError> {
    let mut url =
        url::Url::from_file_path(std::path::absolute(path).map_err(|e| file_error(path, &e))?)
            .map_err(|()| DbError::Other(format!("{} is not a file path", path.display())))?;
    url.set_query(Some("immutable=1"));
    Ok(Connection::open_with_flags(
        url.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

fn file_size(path: &Path) -> Result<u64, DbError> {
    Ok(std::fs::metadata(path)
        .map_err(|e| file_error(path, &e))?
        .len())
}

fn remove_if_present(path: &Path) -> Result<(), DbError> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(file_error(path, &e)),
        _ => Ok(()),
    }
}

fn file_error(path: &Path, error: &std::io::Error) -> DbError {
    DbError::Other(format!("{}: {error}", path.display()))
}
