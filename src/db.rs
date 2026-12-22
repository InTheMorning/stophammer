#![allow(
    clippy::missing_errors_doc,
    reason = "db.rs exposes many thin Result-returning helpers; keeping per-item docs here is low-value noise"
)]
#![allow(
    clippy::too_many_lines,
    reason = "db.rs intentionally centralizes SQL-heavy flows and delete/rebuild routines"
)]

//! Database access layer for stophammer.
//!
//! All SQL operations are collected here: schema initialisation, per-entity
//! upserts, event insertion, crawl-cache management, and the single
//! `ingest_transaction` that writes an entire feed ingest atomically.
//!
//! Errors are surfaced as [`DbError`], which wraps rusqlite and `serde_json`
//! failures. `api.rs` pattern-matches on the variants to produce appropriate
//! HTTP status codes, so the typed error is intentional.

use crate::event::{Event, EventPayload, EventType};
use crate::model::{
    CopySummary, Feed, FeedListValueRaw, FeedPaymentRoute, FeedPodrollItem, FeedRemoteItemRaw,
    LiveEvent, PaymentRoute, RouteRecipient, RouteType, SourceContributorClaim,
    SourceEntityIdClaim, SourceEntityLink, SourceItemEnclosure, SourceItemTranscript,
    SourcePlatformClaim, SourceReleaseClaim, Track, TrackRemoteItemRaw, ValueTimeSplit,
    ValueTimeSplitForm, ValueTimeSplitRecipient, feed_recipient_set, order_key, recipient_set,
};
use crate::signing::NodeSigner;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock}; // Issue-SEQ-INTEGRITY — 2026-03-14

pub type Db = Arc<Mutex<Connection>>;

/// Ingest-time track plus its child rows.
pub type TrackIngestBundle = (
    Track,
    Vec<PaymentRoute>,
    Vec<ValueTimeSplit>,
    Vec<TrackRemoteItemRaw>,
);

/// Default `SQLite` database path for local CLI tools and daemon env fallbacks.
pub const DEFAULT_DB_PATH: &str = "./stophammer.db";

// ── Errors ──────────────────────────────────────────────────────────────────

/// Errors returned by all database operations in this module.
// Mutex safety compliant — 2026-03-12
pub enum DbError {
    /// A rusqlite operation failed (query, execute, or schema application).
    Rusqlite(rusqlite::Error),
    /// A JSON serialisation or deserialisation step failed.
    Json(serde_json::Error),
    /// The database mutex was poisoned (a thread panicked while holding the lock).
    Poisoned,
    /// A non-SQLite, non-JSON error (e.g. connection pool failure).
    // Issue-WAL-POOL — 2026-03-14
    Other(String),
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Rusqlite(e)
    }
}

impl From<serde_json::Error> for DbError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rusqlite(e) => write!(f, "SQLite error: {e}"),
            Self::Json(e) => write!(f, "JSON error: {e}"),
            Self::Poisoned => write!(f, "database mutex poisoned"),
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl fmt::Debug for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Rusqlite(e) => Some(e),
            Self::Json(e) => Some(e),
            Self::Poisoned | Self::Other(_) => None,
        }
    }
}

// ── EventRow ─────────────────────────────────────────────────────────────────

/// A pre-assembled event ready to be written to the `events` table.
///
/// `signed_by` and `signature` are no longer stored here because the
/// signature covers the DB-assigned `seq` (Issue-SEQ-INTEGRITY). The
/// `NodeSigner` passed to [`ingest_transaction`] signs each event after
/// insertion and updates the row with the real signature.
// CRIT-03 Debug derive — 2026-03-13
// Issue-SEQ-INTEGRITY — 2026-03-14
#[derive(Debug)]
pub struct EventRow {
    /// Globally unique identifier for this event (UUID v4).
    pub event_id: String,
    /// Discriminant describing the kind of state change this event records.
    pub event_type: EventType,
    /// Canonical JSON representation of the event-specific payload.
    pub payload_json: String,
    /// GUID of the primary entity this event concerns (feed, track, etc.).
    pub subject_guid: String,
    /// Unix timestamp (seconds) at which the event was created.
    pub created_at: i64,
    /// Human-readable warnings produced by the verifier chain, if any.
    pub warnings: Vec<String>,
}

// ── ExternalIdRow ──────────────────────────────────────────────────────────────

/// A row from the `external_ids` table linking an entity to an external system.
// CRIT-03 Debug derive — 2026-03-13
#[derive(Debug)]
pub struct ExternalIdRow {
    pub id: i64,
    pub scheme: String,
    pub value: String,
}

// ── Migrations ───────────────────────────────────────────────────────────────
// Issue-MIGRATIONS — 2026-03-14

/// Ordered list of schema migrations.  Each entry is a SQL script that is
/// applied exactly once, inside its own transaction.  The `schema_migrations`
/// table tracks which versions have already been applied, so restarts never
/// re-execute earlier migrations and data is never silently dropped.
const MIGRATIONS: &[&str] = &[
    // Migration 1: baseline schema (formerly src/schema.sql, all DROPs removed)
    include_str!("../migrations/0001_baseline.sql"),
    // Migration 2: scope artist credits to feed_guid (Issue-ARTIST-IDENTITY — 2026-03-14)
    include_str!("../migrations/0002_artist_credit_feed_scope.sql"),
    // Migration 3: unique constraint on search_entities (Issue-HASH-COLLISION — 2026-03-14)
    include_str!("../migrations/0003_search_entities_unique.sql"),
    // Migration 4: add proof_level to proof_tokens (Issue-PROOF-LEVEL — 2026-03-14)
    include_str!("../migrations/0004_proof_level.sql"),
    // Migration 5: add live-events and feed-level remote-item staging tables.
    include_str!("../migrations/0005_live_events_and_remote_items.sql"),
    // Migration 6: add staged source-claim tables for contributors and IDs.
    include_str!("../migrations/0006_source_claim_staging.sql"),
    // Migration 7: add staged source-claim tables for links and release facts.
    include_str!("../migrations/0007_source_link_and_release_claims.sql"),
    // Migration 8: preserve raw contributor roles and add a normalized copy.
    include_str!("../migrations/0008_source_contributor_role_norm.sql"),
    // Migration 9: add staged source item enclosures for primary/alternate media variants.
    include_str!("../migrations/0009_source_item_enclosures.sql"),
    // Migration 10: add staged source platform claims for platform/owner provenance.
    include_str!("../migrations/0010_source_platform_claims.sql"),
    // Migration 11: add deterministic canonical release/recording derived tables.
    include_str!("../migrations/0011_canonical_release_recording.sql"),
    // Migration 12: add durable resolver queue and resolver coordination state.
    include_str!("../migrations/0012_resolver_queue.sql"),
    // Migration 13: add durable artist identity review items and operator overrides.
    include_str!("../migrations/0013_artist_identity_reviews.sql"),
    // Migration 14: add feed-scoped resolved overlay tables for authoritative replication.
    include_str!("../migrations/0014_resolved_overlay_tables.sql"),
    // Migration 15: scope live-event uniqueness by feed and preserve legacy rows.
    include_str!("../migrations/0015_live_events_feed_scoped_key.sql"),
    // Migration 19: add cleanup triggers for direct feed/track deletes on legacy tables.
    include_str!("../migrations/0019_feed_delete_cleanup_triggers.sql"),
    // Migration 20: dedupe legacy NULL-scoped artist credits and enforce normalized uniqueness.
    include_str!("../migrations/0020_artist_credit_null_scope_dedup.sql"),
    // Migration 21: normalize route custom fields to empty strings instead of NULL.
    include_str!("../migrations/0021_route_custom_value_normalization.sql"),
    // Migration 25: add source-first feed/track artist, publisher, artwork, and date fields.
    include_str!("../migrations/0025_source_first_feed_track_fields.sql"),
    // Migration 26: drop retired canonical release/recording tables and rebuild delete triggers.
    include_str!("../migrations/0026_drop_canonical_release_recording_tables.sql"),
    // Migration 27: add source-first track publisher text.
    include_str!("../migrations/0027_add_track_publisher_text.sql"),
    // Migration 28: add staged source item transcripts for podcast:transcript support.
    include_str!("../migrations/0028_source_item_transcripts.sql"),
    // Migration 29: add track-level raw podcast:remoteItem evidence.
    include_str!("../migrations/0029_track_remote_items.sql"),
    // Migration 30: drop wallet identity subsystem and rebuild delete triggers without wallet refs.
    include_str!("../migrations/0030_drop_wallet_tables.sql"),
    // Migration 31: expression index on lower(track_artist) for artist lookup endpoint.
    include_str!("../migrations/0031_track_artist_lower_index.sql"),
    // Migration 32: make source track storage feed-scoped so duplicate raw track GUIDs can coexist.
    include_str!("../migrations/0032_feed_scoped_track_identity.sql"),
    // Migration 33: preserve contributor-scoped podcast:person npub evidence.
    include_str!("../migrations/0033_source_contributor_npub.sql"),
    // Migration 34: keep the feed build time apart from the publication date
    // (ADR 0043)
    include_str!("../migrations/0034_feed_last_build_date.sql"),
    // Migration 35: store the raw `rel` attribute of a `podcast:remoteItem`
    // (ADR 0049)
    include_str!("../migrations/0035_remote_item_rel.sql"),
    // Migration 36: record which URL gave which podcast:guid, seeded from
    // the stored feeds (ADR 0049 Section 1)
    include_str!("../migrations/0036_feed_url_observations.sql"),
    // Migration 37: name the source of feeds.release_artist (ADR 0049 §5)
    include_str!("../migrations/0037_feed_release_artist_source.sql"),
    // Migration 38: a signed, replicated block on one feed GUID or one exact
    // feed URL (ADR 0053 §1)
    include_str!("../migrations/0038_feed_blocks.sql"),
    // Migration 39: the self link a source body declares for its own feed
    // (ADR 0052 §2)
    include_str!("../migrations/0039_feed_declared_self_url.sql"),
    // Migration 40: a summary row for each pair of GUID and URL that mirrors
    // a feed, and the overflow counter of a GUID at its row limit
    // (ADR 0058 §1, §1a)
    include_str!("../migrations/0040_feed_copies.sql"),
    // Migration 41: the new-feed-url and podcast:locked declarations a
    // source body makes for itself (ADR 0052 §2, task 006)
    include_str!("../migrations/0041_feed_move_declarations.sql"),
    // Migration 42: legacy GUID change state and supersession links (ADR 0052).
    include_str!("../migrations/0042_feed_guid_changes.sql"),
    // Migration 43: itemGuid and title of channel remote items, and
    // feed_list_value_raw for musicL value blocks (ADR 0060 §2, §4)
    include_str!("../migrations/0043_list_feed_items.sql"),
    // Migration 44: the relay link (uri and protocol) of a live item
    // (ADR 0064 §3)
    include_str!("../migrations/0044_live_item_relay_link.sql"),
    // Migration 45: the count of a gone answer from the stored source URL of
    // a feed (ADR 0067 §2)
    include_str!("../migrations/0045_source_gone_answers.sql"),
    // Migration 46: drop proof_challenges and proof_tokens, and rebuild the
    // feed delete trigger without them (ADR 0056 §3, task 002)
    include_str!("../migrations/0046_drop_proof_tables.sql"),
    // Migration 47: rebuild `feeds` and `tracks` with no `artist_credit_id`,
    // and drop the seven tables that only served the compatibility artist
    // credit (ADR 0034 §11)
    include_str!("../migrations/0047_drop_artist_credit.sql"),
    // Migration 48: indexes for the route history read of a feed (ADR 0053
    // §4, musicindex.org request 8)
    include_str!("../migrations/0048_route_history_indexes.sql"),
    // Migration 49: add item titles and image URL to feed_copies table
    // (ADR 0058 §1c, task 006)
    include_str!("../migrations/0049_copy_titles_and_image.sql"),
    // Migration 50: add channel-level remote items to feed_copies table
    // (ADR 0058 §1d, task 007)
    include_str!("../migrations/0050_copy_remote_items.sql"),
    // Migration 51: store the sort key of each feed title (ADR 0070 §1,
    // task 001)
    include_str!("../migrations/0051_feed_title_sort.sql"),
    // Migration 52: add the duration, the enclosure URL and the publication
    // date of each item, and the channel author, to feed_copies (ADR 0058
    // §1e, task 008)
    include_str!("../migrations/0052_copy_item_facts.sql"),
    // Migration 53: store both forms of a value time split, with the stated
    // values, and the recipients of a local split (ADR 0073 §2, task 001)
    include_str!("../migrations/0053_value_time_split_forms.sql"),
    // Migration 54: the search index holds only name, title and description,
    // in a normal FTS5 table (ADR 0078 §1 and §6, task 001)
    include_str!("../migrations/0054_search_index_text_columns.sql"),
    // Migration 55: the hold of a retire that writes no block (ADR 0079 §1,
    // task 001)
    include_str!("../migrations/0055_retired_source_holds.sql"),
    // Migration 56: a release keeps the hold row and sets released_at (ADR
    // 0079 §1 and §3)
    include_str!("../migrations/0056_retired_source_hold_release.sql"),
    // Migration 57: store the host of each feed URL (ADR 0080 §5, task 004)
    include_str!("../migrations/0057_feed_host.sql"),
    // Migration 58: store the label of a source link (ADR 0082 §2, task 002)
    include_str!("../migrations/0058_source_link_label.sql"),
    // Migration 59: store the URLs that a record left by a move (ADR 0083 §4,
    // task 002)
    include_str!("../migrations/0059_feed_left_urls.sql"),
    // Migration 60: store the arrival tag and the returns of a record (ADR 0083
    // §4 and §5, task 006)
    include_str!("../migrations/0060_feed_move_state.sql"),
    // Migration 61: give an arrival tag to each record that a candidate moved
    // (ADR 0083 §4)
    include_str!("../migrations/0061_feed_move_state_fill.sql"),
    // Migration 62: store the sort key of each track title (ADR 0084 §8,
    // task 001)
    include_str!("../migrations/0062_track_title_sort.sql"),
    include_str!("../migrations/0063_title_sort_order_key.sql"),
    // Migration 64: clear each live item content_link that is its stream
    // (ADR 0093 §4)
    include_str!("../migrations/0064_live_content_link_not_stream.sql"),
    // Migration 65: keep route text and reserve value block fields (ADR 0098 §2).
    include_str!("../migrations/0065_value_block_fields.sql"),
    // Migration 66: remove pending GUID change state (ADR 0106 §4).
    include_str!("../migrations/0066_drop_feed_guid_changes.sql"),
    // Migration 67: store channel podcast:podroll entries (ADR 0107).
    include_str!("../migrations/0067_feed_podroll_items.sql"),
    // Migration 68: keep the medium group of each feed and the group set of
    // the node (ADR 0110 §2 and §5.2).
    include_str!("../migrations/0068_medium_groups.sql"),
    // Migration 69: the admission list of each group (ADR 0110 §3.4).
    include_str!("../migrations/0069_medium_admission_urls.sql"),
    // Migration 70: the medium group of each feed row and track row of the
    // search index (ADR 0110 §5.4).
    include_str!("../migrations/0070_search_entities_medium_group.sql"),
    // Entry 65 adds the refusal timer kind (ADR 0110 §10.3).
    include_str!("../migrations/0071_source_gone_answer_kind.sql"),
    // Migration 72 makes the source feed mandatory for each value time split (ADR 0039).
    include_str!("../migrations/0072_vts_source_feed_not_null.sql"),
    // Migration 73 stores the group that a feed block allows (ADR 0113 §1).
    include_str!("../migrations/0073_feed_block_allowed_group.sql"),
    // Migration 74 stores whether a podcast episode is hidden (ADR 0114 §4).
    include_str!("../migrations/0074_track_hidden.sql"),
    // Migration 75 indexes remote item GUIDs for podcast play reads (ADR 0115 §5.1).
    include_str!("../migrations/0075_vts_remote_item_index.sql"),
    // Migration 76 indexes the recent feed order and the remote feed URL.
    include_str!("../migrations/0076_recent_feed_and_remote_url_indexes.sql"),
    // Migration 77 keeps each live value of a live item (ADR 0125 section 3).
    include_str!("../migrations/0077_live_event_values.sql"),
    // Migration 78 indexes the newest tracks (ADR 0128 section 6).
    include_str!("../migrations/0078_recent_track_index.sql"),
    // Migration 79 indexes the tracks of an artist name for GET /v1/tracks.
    include_str!("../migrations/0079_artist_track_index.sql"),
    // Migration 80 makes `entity_quality` a WITHOUT ROWID table.
    include_str!("../migrations/0080_entity_quality_without_rowid.sql"),
    include_str!("../migrations/0081_problem_read_indexes.sql"),
    include_str!("../migrations/0082_person_feeds.sql"),
    include_str!("../migrations/0083_alternate_enclosure_sources.sql"),
    // Migration 84: delete each row of search_entities, so the repair fills
    // the search index again with the letter fold of `fold_search_text`
    include_str!("../migrations/0084_search_index_letter_fold.sql"),
    include_str!("../migrations/0085_search_index_word_fold.sql"),
    include_str!("../migrations/0086_search_index_compatibility_fold.sql"),
    // Migration 87: the order key of the track artist name, and its index
    include_str!("../migrations/0087_track_artist_key.sql"),
];

/// First line of a migration that must run with foreign key enforcement
/// turned off before its transaction starts.
///
/// `SQLite` ignores `PRAGMA foreign_keys` set inside a transaction, and
/// [`run_migrations`] runs each migration inside one. A migration that drops
/// a table another table's foreign key names — as migration 0047 does,
/// rebuilding `feeds` and `tracks` — needs the setting off before its
/// transaction opens, or the drop is refused. ADR 0034 §11 owns this rule.
const FOREIGN_KEYS_OFF_MARKER: &str = "-- stophammer: foreign_keys=off";

/// Reads the highest migration version `schema_migrations` records, or `0`
/// when the table does not exist yet (a database no migration has ever
/// opened). Used by [`try_open_db`] to decide, before `run_migrations` runs,
/// which historical-watermark repair a database still needs.
///
/// # Errors
///
/// Returns [`DbError`] if a query against `sqlite_master` or
/// `schema_migrations` fails.
fn recorded_migration_version(conn: &Connection) -> Result<i64, DbError> {
    let table_exists: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
        [],
        |r| r.get(0),
    )?;
    if !table_exists {
        return Ok(0);
    }
    let version: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?;
    Ok(version)
}

/// Reports whether the recorded version agrees with the migrations of this code.
///
/// A migration's version is its 1-indexed position in [`MIGRATIONS`]. A
/// database that ran each migration records `total`, and a database that
/// waits for a newly appended migration records less. A recorded version
/// above `total` means that the database and the code disagree: the database
/// came from a later build, or it recorded versions by a different
/// numbering. A migration appended to this code then gets a version that the
/// database treats as applied, and the runner skips it.
///
/// ADR 0046 owns this behaviour.
fn migrations_can_advance(recorded_version: i64, total: usize) -> bool {
    let total = i64::try_from(total).unwrap_or(i64::MAX);
    recorded_version <= total
}

/// Applies any pending schema migrations to `conn`.
///
/// On the very first run the `schema_migrations` table is created.  Each
/// migration runs inside a transaction so that a failure rolls back cleanly
/// without leaving the database in a half-migrated state.
///
/// # Errors
///
/// Returns [`DbError`] if any migration SQL fails or if the bookkeeping
/// queries fail.
fn run_migrations(conn: &mut Connection) -> Result<(), DbError> {
    // Ensure the tracker table exists (idempotent).
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );",
    )?;

    let current: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?;

    if !migrations_can_advance(current, MIGRATIONS.len()) {
        tracing::error!(
            recorded_version = current,
            migration_count = MIGRATIONS.len(),
            "ADR 0046: the database records migration version {current}, but the code \
             has only {} migrations. A migration appended to this code gets a version \
             that the database treats as applied, and the runner skips it. Run the \
             build that made this database, or add an ensure_*_schema repair in \
             src/db.rs and call it from open_db.",
            MIGRATIONS.len(),
        );
    }

    for (idx, sql) in MIGRATIONS.iter().enumerate() {
        // Migration versions are 1-indexed; the array will never have enough
        // entries for the index to overflow i64.
        let version = i64::try_from(idx).expect("migration count overflowed i64") + 1;
        if version <= current {
            continue;
        }

        let needs_foreign_keys_off = sql.lines().next() == Some(FOREIGN_KEYS_OFF_MARKER);
        if needs_foreign_keys_off {
            conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        }

        let result = run_one_migration(conn, sql, version, needs_foreign_keys_off);

        // ADR 0034 §11: foreign keys go back on after the transaction, even
        // when the migration failed and rolled back.
        if needs_foreign_keys_off {
            conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        }

        result?;
    }

    Ok(())
}

/// Runs one migration's SQL inside its own transaction, records its version,
/// and commits.
///
/// When `needs_foreign_keys_off` is set, the caller has already turned
/// foreign key enforcement off before this call. After the migration SQL
/// runs, this checks `PRAGMA foreign_key_check` before the commit: a row
/// means the rebuild left a dangling reference, and the transaction rolls
/// back (by returning before `commit`) with an error that names the
/// migration version. ADR 0034 §11 owns this rule.
///
/// # Errors
///
/// Returns [`DbError`] if the migration SQL fails, the foreign key check
/// finds a violation, or the bookkeeping insert or commit fails.
fn run_one_migration(
    conn: &mut Connection,
    sql: &str,
    version: i64,
    needs_foreign_keys_off: bool,
) -> Result<(), DbError> {
    // Issue-CHECKED-TX — 2026-03-16: conn is freshly opened in open_db, no nesting.
    let tx = conn.transaction()?;
    tx.execute_batch(sql)?;

    if needs_foreign_keys_off {
        let mut stmt = tx.prepare("PRAGMA foreign_key_check")?;
        let has_violation = stmt.query(())?.next()?.is_some();
        drop(stmt);
        if has_violation {
            // Dropping `tx` here rolls back every change this migration made.
            return Err(DbError::Other(format!(
                "migration {version} left a foreign key violation with foreign keys off; \
                 rolled back"
            )));
        }
    }

    tx.execute(
        "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
        params![version, unix_now()],
    )?;
    tx.commit()?;
    Ok(())
}

/// Test-only seam onto [`run_one_migration`], so an integration test can
/// exercise the `-- stophammer: foreign_keys=off` marker (ADR 0034 §11) with
/// SQL of its own choosing, without adding a real entry to [`MIGRATIONS`].
///
/// Detects the marker the same way [`run_migrations`] does, sets
/// `PRAGMA foreign_keys` off and back on around the call, and returns
/// whatever [`run_one_migration`] returns.
///
/// # Errors
///
/// Returns [`DbError`] under the same conditions as [`run_one_migration`].
#[cfg(feature = "test-util")]
pub fn run_one_migration_for_test(
    conn: &mut Connection,
    sql: &str,
    version: i64,
) -> Result<(), DbError> {
    let needs_foreign_keys_off = sql.lines().next() == Some(FOREIGN_KEYS_OFF_MARKER);
    if needs_foreign_keys_off {
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    }

    let result = run_one_migration(conn, sql, version, needs_foreign_keys_off);

    if needs_foreign_keys_off {
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    }

    result
}

fn table_has_column(
    conn: &Connection,
    table_name: &str,
    column_name: &str,
) -> Result<bool, DbError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table_name})"))?;
    let columns = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for column in columns {
        if column? == column_name {
            return Ok(true);
        }
    }
    Ok(false)
}

fn tracks_are_feed_scoped(conn: &Connection) -> Result<bool, DbError> {
    let mut stmt = conn.prepare("PRAGMA table_info(tracks)")?;
    let columns = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(1)?, row.get::<_, i64>(5)?))
    })?;

    let mut track_guid_is_pk = false;
    let mut feed_guid_is_pk = false;
    for column in columns {
        let (name, pk_position) = column?;
        if name == "track_guid" && pk_position > 0 {
            track_guid_is_pk = true;
        } else if name == "feed_guid" && pk_position > 0 {
            feed_guid_is_pk = true;
        }
    }

    Ok(track_guid_is_pk && feed_guid_is_pk)
}

fn ensure_feed_scoped_track_identity_schema(conn: &mut Connection) -> Result<(), DbError> {
    let tracks_are_feed_scoped = tracks_are_feed_scoped(conn)?;
    let remote_items_are_feed_scoped =
        table_has_column(conn, "track_remote_items_raw", "feed_guid")?;

    if tracks_are_feed_scoped && remote_items_are_feed_scoped {
        return Ok(());
    }

    if tracks_are_feed_scoped {
        repair_track_remote_items_feed_scope(conn)
    } else {
        let tx = conn.transaction()?;
        tx.execute_batch(include_str!(
            "../migrations/0032_feed_scoped_track_identity.sql"
        ))?;
        tx.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            params![26_i64, unix_now()],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn repair_track_remote_items_feed_scope(conn: &mut Connection) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    tx.execute_batch(
        "ALTER TABLE track_remote_items_raw RENAME TO track_remote_items_raw_legacy_feed_scope_repair;

         CREATE TABLE track_remote_items_raw (
             id               INTEGER PRIMARY KEY,
             feed_guid        TEXT,
             track_guid       TEXT NOT NULL,
             position         INTEGER NOT NULL,
             medium           TEXT,
             remote_feed_guid TEXT NOT NULL,
             remote_feed_url  TEXT,
             source           TEXT NOT NULL DEFAULT 'podcast_remote_item',
             UNIQUE(feed_guid, track_guid, position),
             FOREIGN KEY (feed_guid, track_guid) REFERENCES tracks(feed_guid, track_guid)
         ) STRICT;

         INSERT INTO track_remote_items_raw (
             id, feed_guid, track_guid, position, medium, remote_feed_guid, remote_feed_url, source
         )
         SELECT
             r.id, t.feed_guid, r.track_guid, r.position, r.medium,
             r.remote_feed_guid, r.remote_feed_url, r.source
         FROM track_remote_items_raw_legacy_feed_scope_repair r
         LEFT JOIN tracks t ON t.track_guid = r.track_guid;

         CREATE INDEX IF NOT EXISTS idx_track_remote_items_track_0032
             ON track_remote_items_raw(feed_guid, track_guid);
         CREATE INDEX IF NOT EXISTS idx_track_remote_items_guid_0032
             ON track_remote_items_raw(remote_feed_guid);
         CREATE INDEX IF NOT EXISTS idx_track_remote_items_track_guid_only_0032
             ON track_remote_items_raw(track_guid);",
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
        params![26_i64, unix_now()],
    )?;
    tx.commit()?;
    Ok(())
}

/// Adds `feeds.last_build_date` when migration 0034 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already equals this migration's position never runs it. An existing index
/// sits at that watermark, so the column has to be repaired on open. ADR 0043
/// owns the field. This repair leaves `schema_migrations` untouched, because
/// the watermark it would write is already claimed by an earlier migration.
fn ensure_feed_last_build_date_schema(conn: &Connection) -> Result<(), DbError> {
    if table_has_column(conn, "feeds", "last_build_date")? {
        return Ok(());
    }

    conn.execute_batch("ALTER TABLE feeds ADD COLUMN last_build_date INTEGER;")?;
    Ok(())
}

/// Adds `rel` to `feed_remote_items_raw` and `track_remote_items_raw` when
/// migration 0035 could not run.
///
/// Migration versions are array positions. ADR 0046 records that a production
/// database already recorded version 29 before this migration existed, and
/// migration 0035 is the 29th entry in [`MIGRATIONS`], so that database skips
/// it and never gains the `rel` columns on its own. This repair runs after
/// [`ensure_feed_scoped_track_identity_schema`], so it sees the final shape of
/// `track_remote_items_raw` whichever path that repair took. ADR 0049 owns the
/// field.
fn ensure_remote_item_rel_schema(conn: &Connection) -> Result<(), DbError> {
    if !table_has_column(conn, "feed_remote_items_raw", "rel")? {
        conn.execute_batch("ALTER TABLE feed_remote_items_raw ADD COLUMN rel TEXT;")?;
    }
    if !table_has_column(conn, "track_remote_items_raw", "rel")? {
        conn.execute_batch("ALTER TABLE track_remote_items_raw ADD COLUMN rel TEXT;")?;
    }
    Ok(())
}

/// Adds `feeds.release_artist_source` when migration 0037 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it. Migration 0047
/// (ADR 0034 §11) rebuilds `feeds` copying every column the current schema
/// declares, so a node missing this one needs it repaired first, not only
/// after `run_migrations`. ADR 0049 §5 owns the field.
fn ensure_feed_release_artist_source_schema(conn: &Connection) -> Result<(), DbError> {
    if table_has_column(conn, "feeds", "release_artist_source")? {
        return Ok(());
    }

    conn.execute_batch("ALTER TABLE feeds ADD COLUMN release_artist_source TEXT;")?;
    Ok(())
}

/// Adds `feeds.declared_self_url` when migration 0039 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it. Migration 0047
/// (ADR 0034 §11) rebuilds `feeds` copying every column the current schema
/// declares, so a node missing this one needs it repaired first, not only
/// after `run_migrations`. ADR 0052 §2 owns the field.
fn ensure_feed_declared_self_url_schema(conn: &Connection) -> Result<(), DbError> {
    if table_has_column(conn, "feeds", "declared_self_url")? {
        return Ok(());
    }

    conn.execute_batch("ALTER TABLE feeds ADD COLUMN declared_self_url TEXT;")?;
    Ok(())
}

/// Adds `feeds.declared_new_feed_url`, `feeds.podcast_locked` and
/// `feeds.locked_owner` when migration 0041 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it. Migration 0047
/// (ADR 0034 §11) rebuilds `feeds` copying every column the current schema
/// declares, so a node missing one of these needs it repaired first, not
/// only after `run_migrations`. ADR 0052 sections 2, 3 and 6, task 006, own
/// the fields.
fn ensure_feed_move_declaration_schema(conn: &Connection) -> Result<(), DbError> {
    if !table_has_column(conn, "feeds", "declared_new_feed_url")? {
        conn.execute_batch("ALTER TABLE feeds ADD COLUMN declared_new_feed_url TEXT;")?;
    }
    if !table_has_column(conn, "feeds", "podcast_locked")? {
        conn.execute_batch("ALTER TABLE feeds ADD COLUMN podcast_locked INTEGER;")?;
    }
    if !table_has_column(conn, "feeds", "locked_owner")? {
        conn.execute_batch("ALTER TABLE feeds ADD COLUMN locked_owner TEXT;")?;
    }
    Ok(())
}

/// Adds `feeds.title_sort` when migration 0051 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it. Migration 0051
/// comes after migration 0047 (ADR 0034 §11), so no pre-`run_migrations`
/// guard is needed: the rebuild that migration performs predates this
/// column and never depends on it. ADR 0070 §1, task 001 owns the field.
fn ensure_feed_title_sort_schema(conn: &Connection) -> Result<(), DbError> {
    if table_has_column(conn, "feeds", "title_sort")? {
        return Ok(());
    }

    conn.execute_batch("ALTER TABLE feeds ADD COLUMN title_sort TEXT;")?;
    Ok(())
}

/// Adds `tracks.title_sort` when migration 0062 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it. ADR 0084 §8 owns
/// the column.
fn ensure_track_title_sort_schema(conn: &Connection) -> Result<(), DbError> {
    if table_has_column(conn, "tracks", "title_sort")? {
        return Ok(());
    }

    conn.execute_batch("ALTER TABLE tracks ADD COLUMN title_sort TEXT;")?;
    Ok(())
}

/// Adds `feeds.feed_host` when migration 0057 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it. ADR 0080 §5 owns
/// the column.
fn ensure_feed_host_schema(conn: &Connection) -> Result<(), DbError> {
    if table_has_column(conn, "feeds", "feed_host")? {
        return Ok(());
    }

    conn.execute_batch("ALTER TABLE feeds ADD COLUMN feed_host TEXT;")?;
    Ok(())
}

/// Adds the ADR 0058 §1e item-fact columns to `feed_copies` when migration
/// 0052 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it. Migration 0052
/// comes after migration 0047 (ADR 0034 §11), so no pre-`run_migrations`
/// guard is needed: the rebuild that migration performs predates these
/// columns and never depends on them. ADR 0058 §1e, task 008 owns the
/// columns.
///
/// `feed_copies` itself is not part of the baseline schema; migration 0040
/// creates it (ADR 0058 §1). A database whose watermark sits ahead of every
/// migration (ADR 0046) never ran that migration either, so this repair
/// does nothing when the table itself is still missing.
fn ensure_copy_item_facts_schema(conn: &Connection) -> Result<(), DbError> {
    let table_exists: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'feed_copies'",
        [],
        |row| row.get(0),
    )?;
    if !table_exists || table_has_column(conn, "feed_copies", "item_durations")? {
        return Ok(());
    }

    conn.execute_batch(
        "ALTER TABLE feed_copies ADD COLUMN item_durations TEXT;\n\
         ALTER TABLE feed_copies ADD COLUMN item_enclosure_urls TEXT;\n\
         ALTER TABLE feed_copies ADD COLUMN item_pub_dates TEXT;\n\
         ALTER TABLE feed_copies ADD COLUMN author TEXT;",
    )?;
    Ok(())
}

/// Creates `retired_source_holds` when migration 0055 could not run.
///
/// A database whose watermark already reached the position of migration 0055
/// never runs it (ADR 0046). The SQL of the migration has `IF NOT EXISTS`, so
/// this repair runs it at each open (ADR 0079 §1).
fn ensure_retired_source_holds_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(include_str!("../migrations/0055_retired_source_holds.sql"))?;
    Ok(())
}

/// Adds `released_at` to `retired_source_holds` when migration 0056 could not
/// run.
///
/// A database whose watermark already reached the position of migration 0056
/// never runs it (ADR 0046). This repair adds the column when it is absent
/// (ADR 0079 §1 and §3). It runs after [`ensure_retired_source_holds_schema`],
/// so the table exists.
fn ensure_retired_source_hold_release_schema(conn: &Connection) -> Result<(), DbError> {
    if table_has_column(conn, "retired_source_holds", "released_at")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE retired_source_holds ADD COLUMN released_at INTEGER;")?;
    Ok(())
}

/// Rebuilds `value_time_splits` with the two forms of ADR 0073 §2 when
/// migration 0053 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it (ADR 0046). This
/// repair tests for the `form` column. When the column is absent, it runs
/// the SQL of migration 0053 in one transaction. `try_open_db` also runs this
/// repair before `run_migrations`, because migration 0065 (ADR 0098 §2)
/// rebuilds `value_time_split_recipients`, a table of migration 0053.
/// ADR 0073 §2, task 001 owns the columns.
fn ensure_value_time_split_forms_schema(conn: &mut Connection) -> Result<(), DbError> {
    if table_has_column(conn, "value_time_splits", "form")? {
        return Ok(());
    }

    let tx = conn.transaction()?;
    tx.execute_batch(include_str!(
        "../migrations/0053_value_time_split_forms.sql"
    ))?;
    tx.commit()?;
    Ok(())
}

fn ensure_source_contributor_npub_schema(conn: &Connection) -> Result<(), DbError> {
    if table_has_column(conn, "source_contributor_claims", "npub")? {
        return Ok(());
    }

    conn.execute_batch("ALTER TABLE source_contributor_claims ADD COLUMN npub TEXT;")?;
    conn.execute(
        "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
        params![27_i64, unix_now()],
    )?;
    Ok(())
}

// ── open_db ──────────────────────────────────────────────────────────────────

/// Opens the `SQLite` database at `path` and runs pending schema migrations.
///
/// PRAGMAs are applied before migrations so that WAL mode, foreign keys, and
/// synchronous settings are active for all subsequent operations.
///
/// # Errors
///
/// Returns [`DbError`] if the file cannot be opened, the startup PRAGMAs
/// cannot be applied, or migrations fail.
// SP-01 stable FTS5 hash — 2026-03-13
// Note: Hash stability is enforced by using SipHash-2-4 with fixed
// keys in search::rowid_for. If the hash ever changes, the index must be
// dropped and re-populated from the source tables.
// HIGH-02 impl AsRef<Path> param — 2026-03-13
pub fn try_open_db(path: impl AsRef<std::path::Path>) -> Result<Connection, DbError> {
    let mut conn = Connection::open(path.as_ref())?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;\n\
         PRAGMA foreign_keys = ON;\n\
         PRAGMA synchronous = NORMAL;\n\
         PRAGMA cache_size = -65536;",
    )?;
    // ADR 0034 §11: migration 0047 (array position 41) rebuilds `feeds` and
    // `tracks`, copying every column an earlier migration adds. A node whose
    // recorded watermark already skipped one of those migrations (ADR 0046)
    // needs the repair before 0047 runs, not only after, or 0047's copy
    // fails on the missing column. Each repair below runs only when the
    // watermark recorded before this open already reached that migration's
    // own array position: `run_migrations` is about to run that migration
    // for real otherwise, and repairing it here first would make its own
    // `ADD COLUMN` fail on a column that already exists.
    let recorded_before_open = recorded_migration_version(&conn)?;
    if recorded_before_open >= 26 {
        // Migration 0032, `ensure_feed_scoped_track_identity_schema`.
        ensure_feed_scoped_track_identity_schema(&mut conn)?;
    }
    if recorded_before_open >= 27 {
        // Migration 0033, `ensure_source_contributor_npub_schema`.
        ensure_source_contributor_npub_schema(&conn)?;
    }
    if recorded_before_open >= 28 {
        // Migration 0034, `ensure_feed_last_build_date_schema`.
        ensure_feed_last_build_date_schema(&conn)?;
    }
    if recorded_before_open >= 29 {
        // Migration 0035, `ensure_remote_item_rel_schema`.
        ensure_remote_item_rel_schema(&conn)?;
    }
    if recorded_before_open >= 31 {
        // Migration 0037, `ensure_feed_release_artist_source_schema`.
        ensure_feed_release_artist_source_schema(&conn)?;
    }
    if recorded_before_open >= 33 {
        // Migration 0039, `ensure_feed_declared_self_url_schema`.
        ensure_feed_declared_self_url_schema(&conn)?;
    }
    if recorded_before_open >= 35 {
        // Migration 0041, `ensure_feed_move_declaration_schema`.
        ensure_feed_move_declaration_schema(&conn)?;
    }
    if recorded_before_open >= 47 {
        // Migration 0053, `ensure_value_time_split_forms_schema`.
        ensure_value_time_split_forms_schema(&mut conn)?;
    }
    run_migrations(&mut conn)?;
    ensure_feed_scoped_track_identity_schema(&mut conn)?;
    ensure_source_contributor_npub_schema(&conn)?;
    ensure_feed_last_build_date_schema(&conn)?;
    ensure_remote_item_rel_schema(&conn)?;
    ensure_feed_release_artist_source_schema(&conn)?;
    ensure_feed_declared_self_url_schema(&conn)?;
    ensure_feed_move_declaration_schema(&conn)?;
    ensure_feed_title_sort_schema(&conn)?;
    ensure_track_title_sort_schema(&conn)?;
    ensure_track_artist_key_schema(&conn)?;
    ensure_feed_host_schema(&conn)?;
    ensure_copy_item_facts_schema(&conn)?;
    ensure_value_time_split_forms_schema(&mut conn)?;
    ensure_retired_source_holds_schema(&conn)?;
    ensure_retired_source_hold_release_schema(&conn)?;
    ensure_search_index_text_columns(&mut conn)?;
    ensure_search_index_track_identity(&mut conn)?;
    ensure_search_index_feed_row_types(&mut conn)?;
    ensure_feed_title_sort_filled(&mut conn)?;
    ensure_track_title_sort_filled(&mut conn)?;
    ensure_track_artist_key_filled(&mut conn)?;
    ensure_feed_host_filled(&mut conn)?;
    Ok(conn)
}

/// Updates the table statistics of the query planner when they are old.
///
/// The planner needs the statistics to select an expression index, such as
/// the index of the recent feed order. When `first` is true, the call also
/// examines each table that is not used yet on this connection (`0x10000`).
///
/// Each mask keeps the bit `0x10`. Without it, the analysis has no limit,
/// and an ANALYZE of a table with no statistics reads each page of
/// each index. The default mask `0xfffe` has the bit.
///
/// The call is not part of the open, so that a slow disk cannot make the
/// start longer than the health check allows.
///
/// # Errors
///
/// Returns [`DbError`] if the statement fails.
pub fn optimize(conn: &Connection, first: bool) -> Result<(), DbError> {
    if first {
        conn.execute_batch("PRAGMA optimize = 0x10012;")?;
    } else {
        conn.execute_batch("PRAGMA optimize;")?;
    }
    Ok(())
}

/// Replaces the old `search_index` table and fills the new table from the
/// source tables.
///
/// ADR 0078 §1 and §6, task 001. The repair runs when one of these is true:
/// the definition of `search_index` in `sqlite_master` has `content=''`, or
/// `search_entities` has no row and `feeds` has a row. The second condition
/// covers a stop after migration 0054 replaced the table and before the fill.
/// In one transaction, the repair drops the table, creates it, deletes each
/// row of `search_entities` and fills the index for each feed. A stop during
/// the repair leaves the old state, and the next open runs the repair again.
/// A second open after a complete repair runs no repair. This repair runs
/// before each other repair that writes the index, because a `DELETE` by
/// rowid fails on the old table.
fn ensure_search_index_text_columns(conn: &mut Connection) -> Result<(), DbError> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name = 'search_index'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let has_old_definition = sql.is_some_and(|text| text.contains("content=''"));
    let needs_fill: bool = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM search_entities) \
         AND EXISTS(SELECT 1 FROM feeds)",
        [],
        |row| row.get(0),
    )?;
    if !has_old_definition && !needs_fill {
        return Ok(());
    }

    let started = std::time::Instant::now();
    let tx = conn.transaction()?;
    tx.execute_batch(
        "DROP TABLE IF EXISTS search_index; \
         CREATE VIRTUAL TABLE search_index USING fts5( \
             name, title, description, tokenize='unicode61' \
         ); \
         DELETE FROM search_entities;",
    )?;
    let feed_guids: Vec<String> = tx
        .prepare("SELECT feed_guid FROM feeds")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for feed_guid in &feed_guids {
        sync_source_read_models_for_feed(&tx, feed_guid)?;
    }
    tx.commit()?;

    tracing::info!(
        feeds = feed_guids.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "db: replaced the search index with the text columns of ADR 0078"
    );
    Ok(())
}

/// Rebuilds the search index when it holds a track row keyed by a bare track
/// GUID.
///
/// Since tracks became feed-scoped, each search and quality row of a track is
/// keyed by [`canonical_track_entity_id`]. The rows written before that change
/// keep the bare GUID, and no write replaces them, so one track can match a
/// search two times. Thus the repair clears the whole index with a `DELETE`
/// and fills it again from the source tables (ADR 0078 §2). A database with no
/// bare-GUID track row skips the repair, so it runs one time.
fn ensure_search_index_track_identity(conn: &mut Connection) -> Result<(), DbError> {
    let has_bare_track_rows: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM search_entities \
         WHERE entity_type = 'track' AND entity_id NOT LIKE '[\"%')",
        [],
        |row| row.get(0),
    )?;
    if !has_bare_track_rows {
        return Ok(());
    }

    let started = std::time::Instant::now();
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM search_index", [])?;
    tx.execute("DELETE FROM search_entities", [])?;
    let stale_quality_rows = tx.execute(
        "DELETE FROM entity_quality \
         WHERE entity_type = 'track' AND entity_id NOT LIKE '[\"%'",
        [],
    )?;
    let feed_guids: Vec<String> = tx
        .prepare("SELECT feed_guid FROM feeds")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for feed_guid in &feed_guids {
        sync_source_read_models_for_feed(&tx, feed_guid)?;
    }
    tx.commit()?;

    tracing::info!(
        feeds = feed_guids.len(),
        stale_quality_rows,
        elapsed_ms = started.elapsed().as_millis(),
        "db: rebuilt the search index without bare track GUID rows"
    );
    Ok(())
}

/// Adds missing `publisher`, `playlist` and podcast `feed` search-entity rows.
///
/// ADR 0110 §5.4: a node that held a podcast feed before the group rows
/// existed has no `feed` row for it. This repair adds those rows.
///
/// ADR 0071 §5 and ADR 0094 §1a: the index holds a publisher feed and a
/// `musicL` feed each as its own entity type. A node that opened before these
/// decisions has no such row for a feed that it already held. This repair
/// only adds the missing rows. It never clears an existing row, so a second
/// open adds none.
fn ensure_search_index_feed_row_types(conn: &mut Connection) -> Result<(), DbError> {
    let missing_feed_guids: Vec<String> = conn
        .prepare(
            "SELECT f.feed_guid FROM feeds f \
             WHERE lower(f.raw_medium) = 'publisher' AND NOT EXISTS ( \
                 SELECT 1 FROM search_entities e \
                 WHERE e.entity_type = 'publisher' AND e.entity_id = f.feed_guid \
             ) \
             UNION ALL \
             SELECT f.feed_guid FROM feeds f \
             WHERE lower(f.raw_medium) IN ('musicl', 'podcastl') AND NOT EXISTS ( \
                 SELECT 1 FROM search_entities e \
                 WHERE e.entity_type = 'playlist' AND e.entity_id = f.feed_guid \
             ) \
             UNION ALL \
             SELECT f.feed_guid FROM feeds f \
             WHERE lower(f.raw_medium) = 'podcast' AND NOT EXISTS ( \
                 SELECT 1 FROM search_entities e \
                 WHERE e.entity_type = 'feed' AND e.entity_id = f.feed_guid \
             )",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    if missing_feed_guids.is_empty() {
        return Ok(());
    }

    let started = std::time::Instant::now();
    let tx = conn.transaction()?;
    for feed_guid in &missing_feed_guids {
        sync_source_read_models_for_feed(&tx, feed_guid)?;
    }
    tx.commit()?;

    tracing::info!(
        feeds = missing_feed_guids.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "db: added the publisher and playlist rows the search index did not hold"
    );
    Ok(())
}

/// Fills `feeds.title_sort` for each row where it is null.
///
/// `SQLite` cannot give the Unicode folding the key needs, so
/// [`order_key`] computes it in Rust from the stored `title`, and this
/// repair writes the result back. Migration 0063 clears each value, so the
/// first start after it writes the order key of ADR 0090 into each row. A database with no null `title_sort`
/// skips the repair. Migration 0051 adds the column with no value, so only
/// a database that opened before migration 0051 ran still has a null row
/// here: `upsert_feed` and `ingest_transaction` derive `title_sort` from
/// `title` at every write, including a write that applies a historical
/// signed event, so no write after this repair's first run ever leaves a
/// row null again. ADR 0070 §1, task 001.
fn ensure_feed_title_sort_filled(conn: &mut Connection) -> Result<(), DbError> {
    let has_null_title_sort: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM feeds WHERE title_sort IS NULL)",
        [],
        |row| row.get(0),
    )?;
    if !has_null_title_sort {
        return Ok(());
    }

    let started = std::time::Instant::now();
    let tx = conn.transaction()?;
    let rows: Vec<(String, String)> = tx
        .prepare("SELECT feed_guid, title FROM feeds WHERE title_sort IS NULL")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    {
        let mut stmt = tx.prepare("UPDATE feeds SET title_sort = ?1 WHERE feed_guid = ?2")?;
        for (feed_guid, title) in &rows {
            stmt.execute(params![order_key(title), feed_guid])?;
        }
    }
    tx.commit()?;

    tracing::info!(
        feeds = rows.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "db: filled feeds.title_sort from title"
    );
    Ok(())
}

/// Fills `tracks.title_sort` for each row where it is null.
///
/// `SQLite` cannot make the key, so [`order_key`] makes it in Rust from the
/// stored `title`. Migration 0063 clears each value for the order key of ADR
/// 0090. A database with no null `title_sort` skips the repair.
/// `upsert_track` and `ingest_transaction` derive the value at each write, so
/// a write never leaves a null row. ADR 0084 §8.
fn ensure_track_title_sort_filled(conn: &mut Connection) -> Result<(), DbError> {
    let has_null_title_sort: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tracks WHERE title_sort IS NULL)",
        [],
        |row| row.get(0),
    )?;
    if !has_null_title_sort {
        return Ok(());
    }

    let started = std::time::Instant::now();
    let tx = conn.transaction()?;
    let rows: Vec<(String, String, String)> = tx
        .prepare("SELECT feed_guid, track_guid, title FROM tracks WHERE title_sort IS NULL")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    {
        let mut stmt = tx.prepare(
            "UPDATE tracks SET title_sort = ?1 WHERE feed_guid = ?2 AND track_guid = ?3",
        )?;
        for (feed_guid, track_guid, title) in &rows {
            stmt.execute(params![order_key(title), feed_guid, track_guid])?;
        }
    }
    tx.commit()?;

    tracing::info!(
        tracks = rows.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "db: filled tracks.title_sort from title"
    );
    Ok(())
}

/// Adds `tracks.artist_key` and its index when migration 0087 could not run.
///
/// Migration versions are array positions, so a database whose watermark
/// already reached this migration's position never runs it.
fn ensure_track_artist_key_schema(conn: &Connection) -> Result<(), DbError> {
    if !table_has_column(conn, "tracks", "artist_key")? {
        conn.execute_batch("ALTER TABLE tracks ADD COLUMN artist_key TEXT;")?;
    }
    conn.execute_batch(
        "DROP INDEX IF EXISTS idx_tracks_artist_created;
         CREATE INDEX IF NOT EXISTS idx_tracks_artist_key_created
             ON tracks(artist_key, created_at DESC, track_guid DESC);",
    )?;
    Ok(())
}

/// Fills `tracks.artist_key` for each row that has an artist name and no key.
///
/// `SQLite` cannot make the key, so [`order_key`] makes it in Rust from the
/// stored `track_artist`. `upsert_track` and `ingest_transaction` derive the
/// value at each write, so a write never leaves such a row. A database with
/// no such row skips the repair.
fn ensure_track_artist_key_filled(conn: &mut Connection) -> Result<(), DbError> {
    const MISSING: &str = "artist_key IS NULL AND track_artist IS NOT NULL";
    let has_missing_key: bool = conn.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM tracks WHERE {MISSING})"),
        [],
        |row| row.get(0),
    )?;
    if !has_missing_key {
        return Ok(());
    }

    let started = std::time::Instant::now();
    let tx = conn.transaction()?;
    let rows: Vec<(String, String, String)> = tx
        .prepare(&format!(
            "SELECT feed_guid, track_guid, track_artist FROM tracks WHERE {MISSING}"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    {
        let mut stmt = tx.prepare(
            "UPDATE tracks SET artist_key = ?1 WHERE feed_guid = ?2 AND track_guid = ?3",
        )?;
        for (feed_guid, track_guid, artist) in &rows {
            stmt.execute(params![order_key(artist), feed_guid, track_guid])?;
        }
    }
    tx.commit()?;

    tracing::info!(
        tracks = rows.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "db: filled tracks.artist_key from track_artist"
    );
    Ok(())
}

/// The SQL expression for the held feed that a listed item resolves to.
///
/// `alias` names a row of `feed_remote_items_raw` or `feed_podroll_items`. The
/// expression follows the order of [`resolve_listed_feed`]: the GUID, the
/// observed URL, then the stored URL. It gives null when no held feed fits.
fn listed_feed_guid(alias: &str) -> String {
    listed_feed_guid_columns(
        &format!("{alias}.remote_feed_guid"),
        &format!("{alias}.remote_feed_url"),
    )
}

fn listed_feed_guid_columns(guid: &str, url: &str) -> String {
    format!(
        "COALESCE(\
         (SELECT t.feed_guid FROM feeds t WHERE t.feed_guid = {guid}), \
         (SELECT t.feed_guid FROM feed_url_observations o JOIN feeds t ON t.feed_guid = o.feed_guid \
            WHERE o.url = {url}), \
         (SELECT t.feed_guid FROM feeds t WHERE t.feed_url = {url}))"
    )
}

/// The SQL expression for the group of a listed item (ADR 0110 §7.1).
///
/// The group of an item is the group of its target feed. The expression gives
/// null when no held feed fits the item (§7.5), and when the target is a
/// publisher feed. This expression is the one join of §7.6. Each read of a
/// publisher feed calls it, in SQL or through [`listed_item_group`].
#[must_use]
pub fn listed_feed_group(alias: &str) -> String {
    format!(
        "(SELECT g.medium_group FROM feeds g WHERE g.feed_guid = {})",
        listed_feed_guid(alias)
    )
}

/// Gives the group of the target feed of one listed item, or `None`.
///
/// This function runs [`listed_feed_group`] on one pair of values. A caller
/// that reads items one by one uses it, so that it applies the same join as
/// the lists and the search.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn listed_item_group(
    conn: &Connection,
    remote_feed_guid: &str,
    remote_feed_url: Option<&str>,
) -> Result<Option<String>, DbError> {
    let sql = format!(
        "SELECT {} FROM (SELECT ?1 AS remote_feed_guid, ?2 AS remote_feed_url) item",
        listed_feed_group("item")
    );
    Ok(conn
        .prepare_cached(&sql)?
        .query_row(params![remote_feed_guid, remote_feed_url], |row| row.get(0))?)
}

/// The SQL condition that an ordinary feed row is in a group (ADR 0110 §6.2).
///
/// `alias` names the `feeds` table in the statement. Publisher feeds have no
/// stored group; callers use [`publisher_group_condition`] for those rows.
#[must_use]
pub fn feed_group_condition(alias: &str, param: usize) -> String {
    format!(
        "({alias}.medium_group = ?{param} OR ({alias}.medium_group IS NULL AND lower(trim(COALESCE({alias}.raw_medium, ''))) NOT IN ('publisher', 'person') AND ?{param} = 'music'))"
    )
}

/// The SQL condition that a publisher feed has an item in a group (ADR 0110 §7.6).
#[must_use]
pub fn publisher_group_condition(feed_guid: &str, param: usize) -> String {
    let target_group = listed_feed_group("item");
    format!(
        "EXISTS(SELECT 1 FROM feed_remote_items_raw item WHERE item.feed_guid = {feed_guid} AND ({target_group}) = ?{param})"
    )
}

fn person_group_condition(feed_guid: &str, param: usize) -> String {
    let work_group = feed_group_condition("w", param);
    format!(
        "EXISTS(SELECT 1 FROM source_contributor_claims c JOIN feeds w ON w.feed_guid = c.feed_guid WHERE (c.target_feed_guid = {feed_guid} OR c.target_feed_url = (SELECT p.feed_url FROM feeds p WHERE p.feed_guid = {feed_guid}) OR EXISTS(SELECT 1 FROM feed_url_observations o WHERE o.feed_guid = {feed_guid} AND o.url = c.target_feed_url)) AND ({work_group} OR (lower(trim(w.raw_medium)) = 'publisher' AND c.entity_type = 'feed' AND ?{param} = 'music')))"
    )
}

/// The SQL condition that a feed row belongs to a group's path (ADR 0110 §7.6).
#[must_use]
pub fn feed_path_condition(alias: &str, param: usize) -> String {
    format!(
        "({} OR (lower(trim({alias}.raw_medium)) = 'publisher' AND {}) OR (lower(trim({alias}.raw_medium)) = 'person' AND {}))",
        feed_group_condition(alias, param),
        publisher_group_condition(&format!("{alias}.feed_guid"), param),
        person_group_condition(&format!("{alias}.feed_guid"), param)
    )
}

/// Returns whether the feed `feed_guid` is held and is in the path of `group`.
///
/// A publisher feed is in a path by the join of ADR 0110 §7.6.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn feed_in_group(
    conn: &Connection,
    group: stophammer_parser::medium_group::MediumGroup,
    feed_guid: &str,
) -> Result<bool, DbError> {
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_guid = ?1 AND {})",
        feed_path_condition("feeds", 2)
    );
    Ok(conn.query_row(&sql, params![feed_guid, group.name()], |row| row.get(0))?)
}

/// Returns whether the node holds the feed `feed_guid` in a group other than
/// `group` (ADR 0110 §6.2). A feed that the node does not hold gives `false`.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn feed_in_other_group(
    conn: &Connection,
    group: stophammer_parser::medium_group::MediumGroup,
    feed_guid: &str,
) -> Result<bool, DbError> {
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_guid = ?1 AND NOT {})",
        feed_path_condition("feeds", 2)
    );
    Ok(conn.query_row(&sql, params![feed_guid, group.name()], |row| row.get(0))?)
}

/// Gives the medium group name that `raw_medium` selects, or `None`.
///
/// ADR 0110 §5.2. The value is `None` for a publisher feed, for a medium in
/// no group and for an absent medium. The map is in `stophammer_parser`
/// (ADR 0110 §1.5).
#[must_use]
pub fn medium_group_of(raw_medium: Option<&str>) -> Option<&'static str> {
    match stophammer_parser::medium_group::classify(raw_medium) {
        stophammer_parser::medium_group::MediumClass::Group(group) => Some(group.name()),
        _ => None,
    }
}

/// Gives the host of a feed URL: lower case, with no trailing dot.
///
/// ADR 0080 §5. A URL that does not parse, or that has no host, gives the
/// empty text. The empty text means "no host".
#[must_use]
pub fn feed_host_of(feed_url: &str) -> String {
    url::Url::parse(feed_url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_lowercase))
        .map(|host| host.trim_end_matches('.').to_owned())
        .unwrap_or_default()
}

/// Fills `feeds.feed_host` for each row where it is null.
///
/// ADR 0080 §5. The fill runs in one transaction. A URL with no host gets the
/// empty text, so the next start does not read the row again. A database with
/// no null `feed_host` skips the repair. Each writer of `feed_url` sets
/// `feed_host` in the same statement, so no write after the first run leaves
/// a row null again.
fn ensure_feed_host_filled(conn: &mut Connection) -> Result<(), DbError> {
    let has_null_feed_host: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_host IS NULL)",
        [],
        |row| row.get(0),
    )?;
    if !has_null_feed_host {
        return Ok(());
    }

    let started = std::time::Instant::now();
    let tx = conn.transaction()?;
    let rows: Vec<(String, String)> = tx
        .prepare("SELECT feed_guid, feed_url FROM feeds WHERE feed_host IS NULL")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    {
        let mut stmt = tx.prepare("UPDATE feeds SET feed_host = ?1 WHERE feed_guid = ?2")?;
        for (feed_guid, feed_url) in &rows {
            stmt.execute(params![feed_host_of(feed_url), feed_guid])?;
        }
    }
    tx.commit()?;

    tracing::info!(
        feeds = rows.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "db: filled feeds.feed_host from feed_url"
    );
    Ok(())
}

/// Opens the `SQLite` database at `path` and runs pending schema migrations.
///
/// This convenience wrapper preserves the existing panic-on-failure behavior
/// for short-lived tools and tests that intentionally rely on immediate aborts.
///
/// # Panics
///
/// Panics if [`try_open_db`] returns an error.
#[must_use]
pub fn open_db(path: impl AsRef<std::path::Path>) -> Connection {
    try_open_db(path).expect("failed to open database")
}

// ── Helper: serialize EventType to snake_case string (no quotes) ─────────────

fn event_type_str(et: &EventType) -> Result<String, DbError> {
    let s = serde_json::to_string(et)?;
    Ok(s.trim_matches('"').to_string())
}

/// Returns the internal track entity key used for search and quality rows.
///
/// # Panics
///
/// Panics if serializing a tuple of two strings to JSON ever fails.
#[must_use]
pub fn canonical_track_entity_id(feed_guid: &str, track_guid: &str) -> String {
    serde_json::to_string(&(feed_guid, track_guid))
        .expect("serializing a pair of strings to JSON cannot fail")
}

/// Columns that change with a feed record's GUID (ADR 0106 §2).
pub const GUID_CHANGE_COLUMNS: &[(&str, &str)] = &[
    ("feeds", "feed_guid"),
    ("tracks", "feed_guid"),
    ("payment_routes", "feed_guid"),
    ("feed_payment_routes", "feed_guid"),
    ("feed_list_value_raw", "feed_guid"),
    ("value_time_splits", "source_feed_guid"),
    ("feed_remote_items_raw", "feed_guid"),
    ("feed_podroll_items", "feed_guid"),
    ("track_remote_items_raw", "feed_guid"),
    ("live_events", "feed_guid"),
    ("source_contributor_claims", "feed_guid"),
    ("source_entity_ids", "feed_guid"),
    ("source_entity_links", "feed_guid"),
    ("source_release_claims", "feed_guid"),
    ("source_item_enclosures", "feed_guid"),
    ("source_item_transcripts", "feed_guid"),
    ("source_platform_claims", "feed_guid"),
    ("feed_url_observations", "feed_guid"),
    ("source_gone_answers", "feed_guid"),
    ("feed_copies", "feed_guid"),
    ("feed_copy_overflow", "feed_guid"),
    ("feed_left_urls", "feed_guid"),
    ("feed_move_state", "feed_guid"),
];

/// GUID columns that stay unchanged, with each reason (ADR 0106 §2).
pub const GUID_CHANGE_STAYS: &[(&str, &str, &str)] = &[
    (
        "source_contributor_claims",
        "target_feed_guid",
        "the raw credit target (ADR 0130 section 3)",
    ),
    (
        "feed_remote_items_raw",
        "remote_feed_guid",
        "a different feed",
    ),
    ("feed_podroll_items", "remote_feed_guid", "a different feed"),
    (
        "track_remote_items_raw",
        "remote_feed_guid",
        "a different feed",
    ),
    ("value_time_splits", "remote_feed_guid", "a different feed"),
    ("events", "subject_guid", "signed history"),
    ("feed_guid_supersessions", "old_guid", "the navigation link"),
    ("feed_guid_supersessions", "new_guid", "the navigation link"),
    ("retired_source_holds", "feed_guid", "the retired GUID hold"),
];

/// Changes one feed GUID and its dependent rows in the caller's transaction (ADR 0106 §2).
pub(crate) fn change_feed_guid_sql(
    conn: &Connection,
    old_guid: &str,
    new_guid: &str,
) -> Result<bool, DbError> {
    let held: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_guid = ?1)",
        params![old_guid],
        |row| row.get(0),
    )?;
    if !held {
        return Ok(false);
    }

    conn.execute_batch("PRAGMA defer_foreign_keys = ON;")?;

    let mut stmt =
        conn.prepare("SELECT track_guid FROM tracks WHERE feed_guid = ?1 ORDER BY track_guid")?;
    let track_guids = stmt
        .query_map(params![old_guid], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    crate::search::delete_from_search_index(conn, "feed", old_guid)?;
    crate::search::delete_from_search_index(conn, "publisher", old_guid)?;
    crate::search::delete_from_search_index(conn, "person", old_guid)?;
    crate::search::delete_from_search_index(conn, "playlist", old_guid)?;
    for track_guid in &track_guids {
        crate::search::delete_from_search_index(
            conn,
            "track",
            &canonical_track_entity_id(old_guid, track_guid),
        )?;
        conn.execute(
            "UPDATE entity_quality SET entity_id = ?1 WHERE entity_type = 'track' AND entity_id = ?2",
            params![canonical_track_entity_id(new_guid, track_guid), canonical_track_entity_id(old_guid, track_guid)],
        )?;
    }
    conn.execute(
        "UPDATE entity_quality SET entity_id = ?1 WHERE entity_type = 'feed' AND entity_id = ?2",
        params![new_guid, old_guid],
    )?;

    for (table, column) in GUID_CHANGE_COLUMNS {
        conn.execute(
            &format!("UPDATE {table} SET {column} = ?1 WHERE {column} = ?2"),
            params![new_guid, old_guid],
        )?;
    }
    Ok(true)
}

#[must_use]
pub fn parse_canonical_track_entity_id(entity_id: &str) -> Option<(String, String)> {
    serde_json::from_str::<(String, String)>(entity_id).ok()
}

// ── Helper: current unix timestamp ──────────────────────────────────────────

// SP-05 epoch guard — 2026-03-12
/// Returns the current Unix timestamp in seconds.
///
/// # Panics
///
/// Panics if the system clock is before the Unix epoch (1970-01-01T00:00:00Z).
/// This indicates a misconfigured system clock that would corrupt all
/// time-based operations.
#[must_use]
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is before Unix epoch — check system time configuration")
        .as_secs()
        .cast_signed()
}

// ── get_payment_routes_for_track ─────────────────────────────────────────────
// Issue-12 PATCH emits events — 2026-03-13

/// Returns all payment routes for `track_guid`.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_payment_routes_for_track(
    conn: &Connection,
    track_guid: &str,
) -> Result<Vec<PaymentRoute>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, track_guid, feed_guid, recipient_name, route_type, address, \
         NULLIF(custom_key, ''), NULLIF(custom_value, ''), split, fee, value_type, value_method, block_index \
         FROM payment_routes WHERE track_guid = ?1",
    )?;
    let rows = stmt.query_map(params![track_guid], |row| {
        let rt_str: String = row.get(4)?;
        let fee_i: i64 = row.get(9)?;
        Ok(PaymentRoute {
            id: row.get(0)?,
            track_guid: row.get(1)?,
            feed_guid: row.get(2)?,
            recipient_name: row.get(3)?,
            route_type: RouteType::from_text(&rt_str),
            address: row.get(5)?,
            custom_key: row.get(6)?,
            custom_value: row.get(7)?,
            split: row.get(8)?,
            fee: fee_i != 0,
            value_type: row.get(10)?,
            value_method: row.get(11)?,
            block_index: row.get(12)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

pub fn get_payment_routes_for_feed_track(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Vec<PaymentRoute>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, track_guid, feed_guid, recipient_name, route_type, address, \
         NULLIF(custom_key, ''), NULLIF(custom_value, ''), split, fee, value_type, value_method, block_index \
         FROM payment_routes WHERE feed_guid = ?1 AND track_guid = ?2",
    )?;
    let rows = stmt.query_map(params![feed_guid, track_guid], |row| {
        let rt_str: String = row.get(4)?;
        let fee_i: i64 = row.get(9)?;
        Ok(PaymentRoute {
            id: row.get(0)?,
            track_guid: row.get(1)?,
            feed_guid: row.get(2)?,
            recipient_name: row.get(3)?,
            route_type: RouteType::from_text(&rt_str),
            address: row.get(5)?,
            custom_key: row.get(6)?,
            custom_value: row.get(7)?,
            split: row.get(8)?,
            fee: fee_i != 0,
            value_type: row.get(10)?,
            value_method: row.get(11)?,
            block_index: row.get(12)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

/// The columns of a `value_time_splits` read, in the order of
/// [`value_time_split_from_row`] (ADR 0073 §2).
const VALUE_TIME_SPLIT_COLUMNS: &str = "id, source_feed_guid, source_track_guid, position, form, \
     start_time_secs, duration_secs, remote_feed_guid, remote_item_guid, \
     remote_start_time_secs, remote_percentage, created_at, value_type, value_method, block_index";

/// The SQL that deletes the recipients of each split of one track (ADR 0073
/// §2). `?1` is the feed GUID and `?2` is the track GUID. Run it before each
/// delete of the splits of a track. Do not depend on the cascade only,
/// because a connection can run with foreign keys off.
const DELETE_FEED_TRACK_SPLIT_RECIPIENTS_SQL: &str = "DELETE FROM value_time_split_recipients \
     WHERE split_id IN (SELECT id FROM value_time_splits \
     WHERE source_track_guid = ?2 AND source_feed_guid = ?1)";

/// Maps one row of [`VALUE_TIME_SPLIT_COLUMNS`] to a split with no
/// recipients. [`attach_value_time_split_recipients`] adds them.
fn value_time_split_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ValueTimeSplit> {
    let form_text: String = row.get(4)?;
    let form = match form_text.as_str() {
        "local" => ValueTimeSplitForm::Local,
        _ => ValueTimeSplitForm::Remote,
    };
    Ok(ValueTimeSplit {
        id: row.get(0)?,
        source_feed_guid: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
        source_track_guid: row.get(2)?,
        position: row.get(3)?,
        form,
        start_time_secs: row.get(5)?,
        duration_secs: row.get(6)?,
        remote_feed_guid: row.get(7)?,
        remote_item_guid: row.get(8)?,
        remote_start_time_secs: row.get(9)?,
        remote_percentage: row.get(10)?,
        recipients: Vec::new(),
        created_at: row.get(11)?,
        value_type: row.get(12)?,
        value_method: row.get(13)?,
        block_index: row.get(14)?,
    })
}

/// Reads the recipients of each split, in `position` order (ADR 0073 §2).
fn attach_value_time_split_recipients(
    conn: &Connection,
    splits: &mut [ValueTimeSplit],
) -> Result<(), DbError> {
    let mut stmt = conn.prepare(
        "SELECT recipient_name, route_type, address, NULLIF(custom_key, ''), \
         NULLIF(custom_value, ''), split, fee, value_type, value_method, block_index \
         FROM value_time_split_recipients WHERE split_id = ?1 ORDER BY position, id",
    )?;
    for split in splits.iter_mut() {
        let Some(split_id) = split.id else {
            continue;
        };
        let rows = stmt.query_map(params![split_id], |row| {
            let rt_str: String = row.get(1)?;
            let fee_i: i64 = row.get(6)?;
            Ok(ValueTimeSplitRecipient {
                recipient_name: row.get(0)?,
                route_type: RouteType::from_text(&rt_str),
                address: row.get(2)?,
                custom_key: row.get(3)?,
                custom_value: row.get(4)?,
                split: row.get(5)?,
                fee: fee_i != 0,
                value_type: row.get(7)?,
                value_method: row.get(8)?,
                block_index: row.get(9)?,
            })
        })?;
        split.recipients = rows.collect::<Result<_, _>>()?;
    }
    Ok(())
}

/// Inserts one split and its recipients (ADR 0073 §2). The values are
/// stored as stated, with no default and no limit.
fn insert_value_time_split(
    conn: &Connection,
    source_feed_guid: &str,
    source_track_guid: &str,
    s: &ValueTimeSplit,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO value_time_splits (source_feed_guid, source_track_guid, position, form, \
         start_time_secs, duration_secs, remote_feed_guid, remote_item_guid, \
         remote_start_time_secs, remote_percentage, created_at, value_type, value_method, block_index) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            source_feed_guid,
            source_track_guid,
            s.position,
            s.form.as_str(),
            s.start_time_secs,
            s.duration_secs,
            s.remote_feed_guid,
            s.remote_item_guid,
            s.remote_start_time_secs,
            s.remote_percentage,
            s.created_at,
            s.value_type,
            s.value_method,
            s.block_index,
        ],
    )?;
    let split_id = conn.last_insert_rowid();
    for (position, r) in s.recipients.iter().enumerate() {
        let route_type = r.route_type.as_str();
        conn.execute(
            "INSERT INTO value_time_split_recipients (split_id, position, recipient_name, \
             route_type, address, custom_key, custom_value, split, fee, value_type, value_method, block_index) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                split_id,
                i64::try_from(position).unwrap_or(i64::MAX),
                r.recipient_name,
                route_type,
                r.address,
                r.custom_key.as_deref().unwrap_or(""),
                r.custom_value.as_deref().unwrap_or(""),
                r.split,
                i64::from(r.fee),
                r.value_type,
                r.value_method,
                r.block_index,
            ],
        )?;
    }
    Ok(())
}

/// Returns the value-time splits of one feed-scoped track, in `position`
/// order, each with its recipients (ADR 0073 §2).
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_value_time_splits_for_feed_track(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Vec<ValueTimeSplit>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {VALUE_TIME_SPLIT_COLUMNS} FROM value_time_splits \
         WHERE source_track_guid = ?2 AND source_feed_guid = ?1 \
         ORDER BY position, id"
    ))?;
    let mut splits: Vec<ValueTimeSplit> = stmt
        .query_map(params![feed_guid, track_guid], value_time_split_from_row)?
        .collect::<Result<_, _>>()?;
    attach_value_time_split_recipients(conn, &mut splits)?;
    Ok(splits)
}

// ── upsert_feed ───────────────────────────────────────────────────────────────

/// Inserts or updates a feed row keyed on `feed_guid`.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL upsert fails.
pub fn upsert_feed(conn: &Connection, feed: &Feed) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, description, image_url, \
         publisher, language, explicit, itunes_type, release_artist, release_artist_sort, release_date, \
         release_kind, episode_count, newest_item_at, oldest_item_at, created_at, updated_at, raw_medium, \
         last_build_date, release_artist_source, title_sort, feed_host, medium_group) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, \
         ?21, ?22, ?23, ?24, ?25) \
         ON CONFLICT(feed_guid) DO UPDATE SET \
           feed_url         = excluded.feed_url, \
           title            = excluded.title, \
           title_lower      = excluded.title_lower, \
           description      = excluded.description, \
           image_url        = excluded.image_url, \
           publisher        = excluded.publisher, \
           language         = excluded.language, \
           explicit         = excluded.explicit, \
           itunes_type      = excluded.itunes_type, \
           release_artist   = excluded.release_artist, \
           release_artist_sort = excluded.release_artist_sort, \
           release_date     = excluded.release_date, \
           release_kind     = excluded.release_kind, \
           episode_count    = excluded.episode_count, \
           newest_item_at   = excluded.newest_item_at, \
           oldest_item_at   = excluded.oldest_item_at, \
           updated_at       = excluded.updated_at, \
           raw_medium       = excluded.raw_medium, \
           last_build_date  = excluded.last_build_date, \
           release_artist_source = excluded.release_artist_source, \
           title_sort       = excluded.title_sort, \
           feed_host        = excluded.feed_host, \
           medium_group     = excluded.medium_group",
        params![
            feed.feed_guid,
            feed.feed_url,
            feed.title,
            feed.title_lower,
            feed.description,
            feed.image_url,
            feed.publisher,
            feed.language,
            i64::from(feed.explicit),
            feed.itunes_type,
            feed.release_artist,
            feed.release_artist_sort,
            feed.release_date,
            feed.release_kind,
            feed.episode_count,
            feed.newest_item_at,
            feed.oldest_item_at,
            feed.created_at,
            feed.updated_at,
            feed.raw_medium,
            feed.last_build_date,
            feed.release_artist_source,
            // ADR 0070 §1: the sort key is derived from `title` at each
            // write, here, not read from `feed`. `Feed` carries no
            // `title_sort` field, so a signed `FeedUpserted` event never
            // encodes this column, and a historical event cannot write a
            // stale or missing key over a correct one.
            order_key(&feed.title),
            // ADR 0080 §5: the host comes from `feed_url` at each write. `Feed`
            // carries no `feed_host` field.
            feed_host_of(&feed.feed_url),
            // ADR 0110 §5.2: the group comes from `raw_medium` at each write.
            // `Feed` carries no group field.
            medium_group_of(feed.raw_medium.as_deref()),
        ],
    )?;
    // A record now holds this GUID, so no link goes from it (ADR 0106 §3).
    delete_guid_supersession_of_live_feed(conn, &feed.feed_guid)?;
    Ok(())
}

// ── upsert_track ──────────────────────────────────────────────────────────────

/// Inserts or updates a track row keyed on `(feed_guid, track_guid)`.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL upsert fails.
pub fn upsert_track(conn: &Connection, track: &Track) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO tracks (track_guid, feed_guid, title, title_lower, pub_date, \
         duration_secs, image_url, publisher, language, enclosure_url, enclosure_type, enclosure_bytes, track_number, season, \
         explicit, description, track_artist, track_artist_sort, created_at, updated_at, title_sort, hidden, artist_key) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23) \
         ON CONFLICT(feed_guid, track_guid) DO UPDATE SET \
           title            = excluded.title, \
           title_lower      = excluded.title_lower, \
           pub_date         = excluded.pub_date, \
           duration_secs    = excluded.duration_secs, \
           image_url        = excluded.image_url, \
           publisher        = excluded.publisher, \
           language         = excluded.language, \
           enclosure_url    = excluded.enclosure_url, \
           enclosure_type   = excluded.enclosure_type, \
           enclosure_bytes  = excluded.enclosure_bytes, \
            track_number     = excluded.track_number, \
            season           = excluded.season, \
            explicit         = excluded.explicit, \
            description      = excluded.description, \
            track_artist     = excluded.track_artist, \
            track_artist_sort = excluded.track_artist_sort, \
            title_sort       = excluded.title_sort, \
            artist_key       = excluded.artist_key, \
            hidden           = excluded.hidden, \
            updated_at       = excluded.updated_at",
        params![
            track.track_guid,
            track.feed_guid,
            track.title,
            track.title_lower,
            track.pub_date,
            track.duration_secs,
            track.image_url,
            track.publisher,
            track.language,
            track.enclosure_url,
            track.enclosure_type,
            track.enclosure_bytes,
            track.track_number,
            track.season,
            i64::from(track.explicit),
            track.description,
            track.track_artist,
            track.track_artist_sort,
            track.created_at,
            track.updated_at,
            // ADR 0084 §8: derived from `title` at each write, as for feeds.
            order_key(&track.title),
            i64::from(track.hidden),
            // The key of `GET /v1/tracks?artist=`, derived from `track_artist`
            // at each write.
            track.track_artist.as_deref().map(order_key),
        ],
    )?;
    Ok(())
}

/// Rebuilds source-layer `feed`/`track` search rows and quality scores for one
/// feed without touching canonical tables.
pub fn sync_source_read_models_for_feed(conn: &Connection, feed_guid: &str) -> Result<(), DbError> {
    let Some(feed) = get_feed_by_guid(conn, feed_guid)? else {
        return Ok(());
    };

    // ADR 0110 §5.4: a feed and a track of a group hold the group in their
    // search rows. The first medium of the group gives the `feed` row and the
    // track rows. The second medium gives the `playlist` row. A publisher feed
    // gives the `publisher` row, with no group.
    let group = match stophammer_parser::medium_group::classify(feed.raw_medium.as_deref()) {
        stophammer_parser::medium_group::MediumClass::Group(group) => Some(group),
        _ => None,
    };
    let medium = feed.raw_medium.as_deref().unwrap_or_default().trim();
    let is_main_medium = group.is_some_and(|g| medium.eq_ignore_ascii_case(g.mediums()[0]));
    let is_playlist_feed = group.is_some_and(|g| medium.eq_ignore_ascii_case(g.mediums()[1]));
    let is_publisher_feed = crate::medium::is_publisher(feed.raw_medium.as_deref());

    // ADR 0071 §5 and ADR 0094 §1a: a feed holds at most one feed row type.
    // A change of `raw_medium` removes the row type that the feed left and
    // writes the row type that it entered. A feed with no `raw_medium` or an
    // unknown value holds no row.
    for (entity_type, keep) in [
        ("feed", is_main_medium),
        ("publisher", is_publisher_feed),
        (
            "person",
            crate::medium::is_person(feed.raw_medium.as_deref()),
        ),
        ("playlist", is_playlist_feed),
    ] {
        if keep {
            crate::search::populate_search_index_in_group(
                conn,
                group,
                entity_type,
                &feed.feed_guid,
                feed.release_artist.as_deref().unwrap_or(""),
                &feed.title,
                feed.description.as_deref().unwrap_or(""),
            )?;
        } else {
            crate::search::delete_from_search_index(conn, entity_type, &feed.feed_guid)?;
        }
    }

    let feed_score = crate::quality::compute_feed_quality(conn, &feed.feed_guid)?;
    crate::quality::store_quality(conn, "feed", &feed.feed_guid, feed_score)?;

    for track in get_tracks_for_feed(conn, feed_guid)? {
        if is_main_medium {
            crate::search::populate_search_index_in_group(
                conn,
                group,
                "track",
                &canonical_track_entity_id(&track.feed_guid, &track.track_guid),
                track.track_artist.as_deref().unwrap_or(""),
                &track.title,
                track.description.as_deref().unwrap_or(""),
            )?;
        } else {
            crate::search::delete_from_search_index(
                conn,
                "track",
                &canonical_track_entity_id(&track.feed_guid, &track.track_guid),
            )?;
        }
        let track_score = crate::quality::compute_track_quality_for_feed_track(
            conn,
            &track.feed_guid,
            &track.track_guid,
        )?;
        crate::quality::store_quality(
            conn,
            "track",
            &canonical_track_entity_id(&track.feed_guid, &track.track_guid),
            track_score,
        )?;
    }

    Ok(())
}

// ── replace_payment_routes ────────────────────────────────────────────────────

pub fn replace_payment_routes_for_feed_track(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
    routes: &[PaymentRoute],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM payment_routes WHERE feed_guid = ?1 AND track_guid = ?2",
        params![feed_guid, track_guid],
    )?;
    for r in routes {
        let route_type = r.route_type.as_str();
        conn.execute(
            "INSERT INTO payment_routes (track_guid, feed_guid, recipient_name, route_type, address, \
             custom_key, custom_value, split, fee, value_type, value_method, block_index) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                track_guid,
                feed_guid,
                r.recipient_name,
                route_type,
                r.address,
                r.custom_key.as_deref().unwrap_or(""),
                r.custom_value.as_deref().unwrap_or(""),
                r.split,
                i64::from(r.fee),
                r.value_type,
                r.value_method,
                r.block_index,
            ],
        )?;
    }
    Ok(())
}

// ── replace_feed_payment_routes ─────────────────────────────────────────────

/// Deletes all feed-level payment routes for `feed_guid` and inserts `routes`.
///
/// # Errors
///
/// Returns [`DbError`] if any SQL delete/insert or JSON serialisation fails.
pub fn replace_feed_payment_routes(
    conn: &Connection,
    feed_guid: &str,
    routes: &[FeedPaymentRoute],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM feed_payment_routes WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for r in routes {
        let route_type = r.route_type.as_str();
        conn.execute(
            "INSERT INTO feed_payment_routes (feed_guid, recipient_name, route_type, address, \
             custom_key, custom_value, split, fee, value_type, value_method, block_index) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                r.feed_guid,
                r.recipient_name,
                route_type,
                r.address,
                r.custom_key.as_deref().unwrap_or(""),
                r.custom_value.as_deref().unwrap_or(""),
                r.split,
                i64::from(r.fee),
                r.value_type,
                r.value_method,
                r.block_index,
            ],
        )?;
    }
    Ok(())
}

/// Replaces all value blocks of a `musicL` feed (ADR 0060 §4).
///
/// # Errors
///
/// Returns [`DbError`] if any SQL delete or insert fails.
pub fn replace_feed_list_value_raw(
    conn: &Connection,
    feed_guid: &str,
    list_values: &[FeedListValueRaw],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM feed_list_value_raw WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for v in list_values {
        let route_type = v.route_type.as_str();
        conn.execute(
            "INSERT INTO feed_list_value_raw (feed_guid, recipient_name, route_type, address, \
             custom_key, custom_value, split, fee, position, value_type, value_method, block_index) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                &v.feed_guid,
                &v.recipient_name,
                route_type,
                &v.address,
                v.custom_key.as_deref().unwrap_or(""),
                v.custom_value.as_deref().unwrap_or(""),
                v.split,
                i64::from(v.fee),
                v.position,
                v.value_type,
                v.value_method,
                v.block_index,
            ],
        )?;
    }
    Ok(())
}

/// Deletes the value-time splits of one feed-scoped track, with their
/// recipients, and inserts `splits` (ADR 0073 §2).
///
/// # Errors
///
/// Returns [`DbError`] if any SQL delete or insert fails.
pub fn replace_value_time_splits_for_feed_track(
    conn: &Connection,
    source_feed_guid: &str,
    source_track_guid: &str,
    splits: &[ValueTimeSplit],
) -> Result<(), DbError> {
    conn.execute(
        DELETE_FEED_TRACK_SPLIT_RECIPIENTS_SQL,
        params![source_feed_guid, source_track_guid],
    )?;
    conn.execute(
        "DELETE FROM value_time_splits WHERE source_track_guid = ?2 AND source_feed_guid = ?1",
        params![source_feed_guid, source_track_guid],
    )?;
    for s in splits {
        let feed_guid = if s.source_feed_guid.is_empty() {
            source_feed_guid
        } else {
            s.source_feed_guid.as_str()
        };
        insert_value_time_split(conn, feed_guid, source_track_guid, s)?;
    }
    Ok(())
}

/// Tests if a held work or publisher names a person feed.
///
/// # Errors
/// Returns an error if the query fails.
pub fn person_feed_is_named(
    conn: &Connection,
    guid: &str,
    url: &str,
    groups: &[stophammer_parser::medium_group::MediumGroup],
) -> Result<bool, DbError> {
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM source_contributor_claims c JOIN feeds f ON f.feed_guid = c.feed_guid WHERE (c.target_feed_guid = ?1 OR c.target_feed_url = ?2) AND ({} OR (lower(trim(f.raw_medium)) = 'publisher' AND c.entity_type = 'feed')))",
        feed_group_condition("f", 3)
    );
    for group in groups {
        if conn.query_row(&sql, params![guid, url, group.name()], |row| {
            row.get::<_, bool>(0)
        })? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Gets the work and entity feeds that can have credit links with this feed.
///
/// # Errors
/// Returns an error if the query fails.
pub fn credit_link_neighbors(conn: &Connection, guid: &str) -> Result<Vec<String>, DbError> {
    let credit_target = listed_feed_guid_columns("c.target_feed_guid", "c.target_feed_url");
    let remote_target = listed_feed_guid("r");
    let sql = format!(
        "SELECT ?1 UNION SELECT c.feed_guid FROM source_contributor_claims c WHERE {credit_target} = ?1 UNION SELECT {remote_target} FROM feed_remote_items_raw r JOIN feeds f ON f.feed_guid = r.feed_guid WHERE r.feed_guid = ?1 AND lower(trim(f.raw_medium)) IN ('person', 'publisher') UNION SELECT r.feed_guid FROM feed_remote_items_raw r JOIN feeds f ON f.feed_guid = r.feed_guid WHERE {remote_target} = ?1 AND lower(trim(f.raw_medium)) IN ('person', 'publisher')"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([guid], |row| row.get::<_, Option<String>>(0))?;
    let mut result = Vec::new();
    for row in rows {
        if let Some(guid) = row? {
            result.push(guid);
        }
    }
    Ok(result)
}

// ── feed_remote_items_raw ───────────────────────────────────────────────────

/// Returns the raw feed-level `podcast:remoteItem` refs for a feed ordered by position.
pub fn get_feed_remote_items_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<FeedRemoteItemRaw>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, feed_guid, position, medium, remote_feed_guid, remote_feed_url, rel, source, \
         remote_item_guid, remote_item_title, role, group_name \
         FROM feed_remote_items_raw WHERE feed_guid = ?1 ORDER BY position",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(FeedRemoteItemRaw {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            position: row.get(2)?,
            medium: row.get(3)?,
            remote_feed_guid: row.get(4)?,
            remote_feed_url: row.get(5)?,
            rel: row.get(6)?,
            source: row.get(7)?,
            remote_item_guid: row.get(8)?,
            remote_item_title: row.get(9)?,
            role: row.get(10)?,
            group_name: row.get(11)?,
        })
    })?;

    let mut items = Vec::new();
    for row in rows {
        items.push(row?);
    }
    Ok(items)
}

/// Returns whether a held music feed names the publisher by GUID or source URL.
pub fn music_feed_names_publisher(
    conn: &Connection,
    publisher_guid: &str,
    publisher_url: &str,
) -> Result<bool, DbError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM feed_remote_items_raw r \
         JOIN feeds f ON f.feed_guid = r.feed_guid \
         WHERE f.medium_group = 'music' AND lower(r.medium) = 'publisher' \
         AND (r.remote_feed_guid = ?1 OR r.remote_feed_url = ?2))",
        params![publisher_guid, publisher_url],
        |row| row.get(0),
    )
    .map_err(DbError::from)
}

/// Gets the podroll rows of a feed in position sequence (ADR 0107 §2).
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_feed_podroll_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<FeedPodrollItem>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, position, medium, remote_feed_guid, remote_feed_url \
         FROM feed_podroll_items WHERE feed_guid = ?1 ORDER BY position",
    )?;
    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(FeedPodrollItem {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            position: row.get(2)?,
            medium: row.get(3)?,
            remote_feed_guid: row.get(4)?,
            remote_feed_url: row.get(5)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

/// Replaces the podroll rows of a feed (ADR 0107 §2).
///
/// # Errors
///
/// Returns [`DbError`] if a statement fails.
pub fn replace_feed_podroll(
    conn: &Connection,
    feed_guid: &str,
    podroll: &[FeedPodrollItem],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM feed_podroll_items WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for item in podroll {
        conn.execute(
            "INSERT INTO feed_podroll_items \
             (feed_guid, position, medium, remote_feed_guid, remote_feed_url) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                item.feed_guid,
                item.position,
                item.medium,
                item.remote_feed_guid,
                item.remote_feed_url
            ],
        )?;
    }
    Ok(())
}

pub fn get_track_remote_items_for_feed_track(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Vec<TrackRemoteItemRaw>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, track_guid, position, medium, remote_feed_guid, remote_feed_url, rel, source \
         FROM track_remote_items_raw \
         WHERE track_guid = ?2 AND (feed_guid = ?1 OR feed_guid IS NULL) \
         ORDER BY position",
    )?;
    let rows = stmt.query_map(params![feed_guid, track_guid], |row| {
        Ok(TrackRemoteItemRaw {
            id: row.get(0)?,
            feed_guid: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            track_guid: row.get(2)?,
            position: row.get(3)?,
            medium: row.get(4)?,
            remote_feed_guid: row.get(5)?,
            remote_feed_url: row.get(6)?,
            rel: row.get(7)?,
            source: row.get(8)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

/// Replaces the raw feed-level `podcast:remoteItem` refs for a feed.
pub fn replace_feed_remote_items_raw(
    conn: &Connection,
    feed_guid: &str,
    remote_items: &[FeedRemoteItemRaw],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM feed_remote_items_raw WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for item in remote_items {
        conn.execute(
            "INSERT INTO feed_remote_items_raw \
             (feed_guid, position, medium, remote_feed_guid, remote_feed_url, rel, source, \
             remote_item_guid, remote_item_title, role, group_name) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                &item.feed_guid,
                item.position,
                &item.medium,
                &item.remote_feed_guid,
                &item.remote_feed_url,
                &item.rel,
                &item.source,
                &item.remote_item_guid,
                &item.remote_item_title,
                &item.role,
                &item.group_name,
            ],
        )?;
    }
    Ok(())
}

pub fn replace_track_remote_items_raw(
    conn: &Connection,
    track_guid: &str,
    remote_items: &[TrackRemoteItemRaw],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM track_remote_items_raw WHERE track_guid = ?1",
        params![track_guid],
    )?;
    for item in remote_items {
        conn.execute(
            "INSERT INTO track_remote_items_raw \
             (track_guid, position, medium, remote_feed_guid, remote_feed_url, rel, source) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &item.track_guid,
                item.position,
                &item.medium,
                &item.remote_feed_guid,
                &item.remote_feed_url,
                &item.rel,
                &item.source,
            ],
        )?;
    }
    Ok(())
}

pub fn replace_track_remote_items_raw_for_feed_track(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
    remote_items: &[TrackRemoteItemRaw],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM track_remote_items_raw WHERE track_guid = ?2 AND (feed_guid = ?1 OR feed_guid IS NULL)",
        params![feed_guid, track_guid],
    )?;
    for item in remote_items {
        conn.execute(
            "INSERT INTO track_remote_items_raw \
             (feed_guid, track_guid, position, medium, remote_feed_guid, remote_feed_url, rel, source) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                if item.feed_guid.is_empty() {
                    feed_guid
                } else {
                    item.feed_guid.as_str()
                },
                track_guid,
                item.position,
                &item.medium,
                &item.remote_feed_guid,
                &item.remote_feed_url,
                &item.rel,
                &item.source,
            ],
        )?;
    }
    Ok(())
}

// ── live_events ─────────────────────────────────────────────────────────────

/// Returns the current ephemeral live-event rows for a feed.
pub fn get_live_events_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<LiveEvent>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT live_item_guid, feed_guid, title, content_link, status, scheduled_start, \
         scheduled_end, created_at, updated_at, live_value_uri, live_value_protocol, live_values \
         FROM live_events WHERE feed_guid = ?1 ORDER BY COALESCE(scheduled_start, created_at), live_item_guid",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(LiveEvent {
            live_item_guid: row.get(0)?,
            feed_guid: row.get(1)?,
            title: row.get(2)?,
            content_link: row.get(3)?,
            status: row.get(4)?,
            scheduled_start: row.get(5)?,
            scheduled_end: row.get(6)?,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
            live_value_uri: row.get(9)?,
            live_value_protocol: row.get(10)?,
            live_values: live_values_column(row, 11)?,
        })
    })?;

    let mut events = Vec::new();
    for row in rows {
        events.push(row?);
    }
    Ok(events)
}

/// Reads live-event rows across every public feed, after a cursor, ordered
/// by `feed_guid`, then `live_item_guid` (ADR 0064 section 6).
///
/// Joins `feeds`, so a feed the index no longer holds — after a delete or a
/// block (ADR 0053, ADR 0057) — gives no row. `cursor` is the `(feed_guid,
/// live_item_guid)` of the last row a caller already read; `None` starts at
/// the first row. Gives every matching row with no `LIMIT`: ADR 0064 section
/// 6 puts the view and the raw filters after this read, in Rust, because SQL
/// cannot call the pure rules of `src/live.rs`. The caller takes its own page
/// from the rows this gives.
///
/// The `(feed_guid, live_item_guid)` primary key of `live_events` already
/// orders and indexes this read; no migration adds an index for it.
///
/// ADR 0126 item 60: the shared filter reads the feed of each live item.
pub(crate) fn get_live_events_after_cursor_filtered(
    conn: &Connection,
    group: stophammer_parser::medium_group::MediumGroup,
    cursor: Option<(&str, &str)>,
    filters: Option<&crate::search::SearchFilters>,
) -> Result<Vec<LiveEvent>, DbError> {
    let (feed_guid, live_item_guid) = cursor.map_or((None, None), |(f, l)| {
        (Some(f.to_owned()), Some(l.to_owned()))
    });
    let mut values: Vec<rusqlite::types::Value> = vec![
        feed_guid.into(),
        live_item_guid.into(),
        group.name().to_owned().into(),
    ];
    let (join, conditions) = filters.map_or_else(
        || (String::new(), "1".to_owned()),
        |filters| crate::search::list_filter_conditions(filters, "feed", group, &mut values),
    );
    let in_group = feed_group_condition("f", 3);
    let mut stmt = conn.prepare(&format!(
        "SELECT le.live_item_guid, le.feed_guid, le.title, le.content_link, le.status, \
         le.scheduled_start, le.scheduled_end, le.created_at, le.updated_at, \
         le.live_value_uri, le.live_value_protocol, le.live_values \
         FROM live_events le JOIN feeds f ON f.feed_guid = le.feed_guid {join} \
         WHERE (?1 IS NULL OR (le.feed_guid, le.live_item_guid) > (?1, ?2)) \
         AND {in_group} AND ({conditions}) ORDER BY le.feed_guid, le.live_item_guid"
    ))?;
    Ok(stmt
        .query_map(rusqlite::params_from_iter(values), |row| {
            Ok(LiveEvent {
                live_item_guid: row.get(0)?,
                feed_guid: row.get(1)?,
                title: row.get(2)?,
                content_link: row.get(3)?,
                status: row.get(4)?,
                scheduled_start: row.get(5)?,
                scheduled_end: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
                live_value_uri: row.get(9)?,
                live_value_protocol: row.get(10)?,
                live_values: live_values_column(row, 11)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

/// Replaces the current ephemeral live-event rows for a feed.
fn dedupe_live_events(live_events: &[LiveEvent]) -> Vec<LiveEvent> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::with_capacity(live_events.len());
    for live_event in live_events {
        if seen.insert(live_event.live_item_guid.clone()) {
            deduped.push(live_event.clone());
        }
    }
    deduped
}

/// Keeps the first row of each `live_item_guid`, then sorts the result by
/// `live_item_guid`. ADR 0064 §4: the node compares stored and new live rows
/// in this order, so a change of RSS order alone changes nothing.
fn dedupe_and_sort_live_events(live_events: &[LiveEvent]) -> Vec<LiveEvent> {
    let mut deduped = dedupe_live_events(live_events);
    deduped.sort_by(|a, b| a.live_item_guid.cmp(&b.live_item_guid));
    deduped
}

#[must_use]
pub fn dedupe_source_contributor_claims(
    claims: &[SourceContributorClaim],
) -> Vec<SourceContributorClaim> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::with_capacity(claims.len());
    for claim in claims {
        let key = (
            claim.feed_guid.clone(),
            claim.entity_type.clone(),
            claim.entity_id.clone(),
            claim.position,
            claim.source.clone(),
        );
        if seen.insert(key) {
            deduped.push(claim.clone());
        }
    }
    deduped
}

#[must_use]
pub fn dedupe_source_entity_links(links: &[SourceEntityLink]) -> Vec<SourceEntityLink> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::with_capacity(links.len());
    for link in links {
        let key = (
            link.feed_guid.clone(),
            link.entity_type.clone(),
            link.entity_id.clone(),
            link.link_type.clone(),
            link.url.clone(),
        );
        if seen.insert(key) {
            deduped.push(link.clone());
        }
    }
    deduped
}

#[must_use]
pub fn dedupe_source_entity_ids(claims: &[SourceEntityIdClaim]) -> Vec<SourceEntityIdClaim> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::with_capacity(claims.len());
    for claim in claims {
        let key = (
            claim.feed_guid.clone(),
            claim.entity_type.clone(),
            claim.entity_id.clone(),
            claim.scheme.clone(),
            claim.value.clone(),
        );
        if seen.insert(key) {
            deduped.push(claim.clone());
        }
    }
    deduped
}

#[must_use]
pub fn dedupe_source_release_claims(claims: &[SourceReleaseClaim]) -> Vec<SourceReleaseClaim> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::with_capacity(claims.len());
    for claim in claims {
        let key = (
            claim.feed_guid.clone(),
            claim.entity_type.clone(),
            claim.entity_id.clone(),
            claim.claim_type.clone(),
            claim.position,
        );
        if seen.insert(key) {
            deduped.push(claim.clone());
        }
    }
    deduped
}

#[must_use]
pub fn dedupe_source_item_enclosures(
    enclosures: &[SourceItemEnclosure],
) -> Vec<SourceItemEnclosure> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::with_capacity(enclosures.len());
    for enclosure in enclosures {
        let key = (
            enclosure.feed_guid.clone(),
            enclosure.entity_type.clone(),
            enclosure.entity_id.clone(),
            enclosure.position,
            enclosure.url.clone(),
        );
        if seen.insert(key) {
            deduped.push(enclosure.clone());
        }
    }
    deduped
}

/// Decodes the `live_values` JSON column of a `live_events` row (ADR 0125
/// section 3). A text that does not decode is a conversion error.
fn live_values_column(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Vec<crate::model::LiveValue>> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

/// Decodes stored enclosure sources (ADR 0132 section 2).
fn enclosure_sources_column(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Vec<crate::model::SourceItemEnclosureSource>> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

/// Inserts one `live_events` row with its list of live values (ADR 0125
/// section 3).
fn insert_live_event(conn: &Connection, live_event: &LiveEvent) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO live_events \
         (live_item_guid, feed_guid, title, content_link, status, scheduled_start, scheduled_end, created_at, updated_at, live_value_uri, live_value_protocol, live_values) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            &live_event.live_item_guid,
            &live_event.feed_guid,
            &live_event.title,
            &live_event.content_link,
            &live_event.status,
            live_event.scheduled_start,
            live_event.scheduled_end,
            live_event.created_at,
            live_event.updated_at,
            &live_event.live_value_uri,
            &live_event.live_value_protocol,
            serde_json::to_string(&live_event.live_values)?,
        ],
    )?;
    Ok(())
}

pub fn replace_live_events_for_feed(
    conn: &Connection,
    feed_guid: &str,
    live_events: &[LiveEvent],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM live_events WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for live_event in dedupe_live_events(live_events) {
        insert_live_event(conn, &live_event)?;
    }
    Ok(())
}

// ── source_contributor_claims ───────────────────────────────────────────────

/// Returns the staged contributor claims for a feed ordered by entity + position.
pub fn get_source_contributor_claims_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<SourceContributorClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, name, role, role_norm, group_name, href, \
         img, npub, source, extraction_path, observed_at, target_feed_guid, target_feed_url \
         FROM source_contributor_claims WHERE feed_guid = ?1 \
         ORDER BY entity_type, entity_id, position, id",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(SourceContributorClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            name: row.get(5)?,
            role: row.get(6)?,
            role_norm: row.get(7)?,
            group_name: row.get(8)?,
            href: row.get(9)?,
            img: row.get(10)?,
            npub: row.get(11)?,
            source: row.get(12)?,
            extraction_path: row.get(13)?,
            observed_at: row.get(14)?,
            target_feed_guid: row.get(15)?,
            target_feed_url: row.get(16)?,
        })
    })?;

    let mut claims = Vec::new();
    for row in rows {
        claims.push(row?);
    }
    Ok(claims)
}

/// Replaces the staged contributor claims for a feed.
pub fn replace_source_contributor_claims_for_feed(
    conn: &Connection,
    feed_guid: &str,
    claims: &[SourceContributorClaim],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM source_contributor_claims WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for claim in dedupe_source_contributor_claims(claims) {
        conn.execute(
            "INSERT INTO source_contributor_claims \
             (feed_guid, entity_type, entity_id, position, name, role, role_norm, group_name, href, img, npub, \
              source, extraction_path, observed_at, target_feed_guid, target_feed_url) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                &claim.feed_guid,
                &claim.entity_type,
                &claim.entity_id,
                claim.position,
                &claim.name,
                &claim.role,
                &claim.role_norm,
                &claim.group_name,
                &claim.href,
                &claim.img,
                &claim.npub,
                &claim.source,
                &claim.extraction_path,
                claim.observed_at,
                &claim.target_feed_guid,
                &claim.target_feed_url,
            ],
        )?;
    }
    Ok(())
}

// ── source_entity_ids ───────────────────────────────────────────────────────

/// Returns the staged entity-ID claims for a feed ordered by entity + position.
pub fn get_source_entity_ids_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<SourceEntityIdClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, scheme, value, source, \
         extraction_path, observed_at \
         FROM source_entity_ids WHERE feed_guid = ?1 \
         ORDER BY entity_type, entity_id, position, scheme, value, id",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(SourceEntityIdClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            scheme: row.get(5)?,
            value: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
        })
    })?;

    let mut claims = Vec::new();
    for row in rows {
        claims.push(row?);
    }
    Ok(claims)
}

/// Replaces the staged entity-ID claims for a feed.
pub fn replace_source_entity_ids_for_feed(
    conn: &Connection,
    feed_guid: &str,
    claims: &[SourceEntityIdClaim],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM source_entity_ids WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for claim in dedupe_source_entity_ids(claims) {
        conn.execute(
            "INSERT INTO source_entity_ids \
             (feed_guid, entity_type, entity_id, position, scheme, value, source, extraction_path, observed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                &claim.feed_guid,
                &claim.entity_type,
                &claim.entity_id,
                claim.position,
                &claim.scheme,
                &claim.value,
                &claim.source,
                &claim.extraction_path,
                claim.observed_at,
            ],
        )?;
    }
    Ok(())
}

// ── source_entity_links ─────────────────────────────────────────────────────

/// Returns the staged entity-link claims for a feed ordered by entity + position.
pub fn get_source_entity_links_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<SourceEntityLink>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, link_type, url, source, \
         extraction_path, observed_at, label \
         FROM source_entity_links WHERE feed_guid = ?1 \
         ORDER BY entity_type, entity_id, position, link_type, url, id",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(SourceEntityLink {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            link_type: row.get(5)?,
            url: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
            label: row.get(10)?,
        })
    })?;

    let mut links = Vec::new();
    for row in rows {
        links.push(row?);
    }
    Ok(links)
}

/// Replaces the staged entity-link claims for a feed.
pub fn replace_source_entity_links_for_feed(
    conn: &Connection,
    feed_guid: &str,
    links: &[SourceEntityLink],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM source_entity_links WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for link in dedupe_source_entity_links(links) {
        conn.execute(
            "INSERT INTO source_entity_links \
             (feed_guid, entity_type, entity_id, position, link_type, url, source, extraction_path, observed_at, label) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                &link.feed_guid,
                &link.entity_type,
                &link.entity_id,
                link.position,
                &link.link_type,
                &link.url,
                &link.source,
                &link.extraction_path,
                link.observed_at,
                &link.label,
            ],
        )?;
    }
    Ok(())
}

// ── source_release_claims ───────────────────────────────────────────────────

/// Returns the staged release claims for a feed ordered by entity + position.
pub fn get_source_release_claims_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<SourceReleaseClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, claim_type, claim_value, source, \
         extraction_path, observed_at \
         FROM source_release_claims WHERE feed_guid = ?1 \
         ORDER BY entity_type, entity_id, claim_type, position, id",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(SourceReleaseClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            claim_type: row.get(5)?,
            claim_value: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
        })
    })?;

    let mut claims = Vec::new();
    for row in rows {
        claims.push(row?);
    }
    Ok(claims)
}

/// Replaces the staged release claims for a feed.
pub fn replace_source_release_claims_for_feed(
    conn: &Connection,
    feed_guid: &str,
    claims: &[SourceReleaseClaim],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM source_release_claims WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for claim in dedupe_source_release_claims(claims) {
        conn.execute(
            "INSERT INTO source_release_claims \
             (feed_guid, entity_type, entity_id, position, claim_type, claim_value, source, extraction_path, observed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                &claim.feed_guid,
                &claim.entity_type,
                &claim.entity_id,
                claim.position,
                &claim.claim_type,
                &claim.claim_value,
                &claim.source,
                &claim.extraction_path,
                claim.observed_at,
            ],
        )?;
    }
    Ok(())
}

// ── source_item_enclosures ──────────────────────────────────────────────────

/// Returns the staged item-enclosure rows for a feed ordered by entity + position.
pub fn get_source_item_enclosures_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<SourceItemEnclosure>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, url, mime_type, bytes, rel, \
         title, is_primary, source, extraction_path, observed_at, is_default, bitrate, height, lang, codecs, sources \
         FROM source_item_enclosures WHERE feed_guid = ?1 \
         ORDER BY entity_type, entity_id, position, url, id",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(SourceItemEnclosure {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            url: row.get(5)?,
            mime_type: row.get(6)?,
            bytes: row.get(7)?,
            rel: row.get(8)?,
            title: row.get(9)?,
            is_primary: row.get(10)?,
            source: row.get(11)?,
            extraction_path: row.get(12)?,
            observed_at: row.get(13)?,
            is_default: row.get(14)?,
            bitrate: row.get(15)?,
            height: row.get(16)?,
            lang: row.get(17)?,
            codecs: row.get(18)?,
            sources: enclosure_sources_column(row, 19)?,
        })
    })?;

    let mut enclosures = Vec::new();
    for row in rows {
        enclosures.push(row?);
    }
    Ok(enclosures)
}

/// Replaces the staged item-enclosure rows for a feed.
pub fn replace_source_item_enclosures_for_feed(
    conn: &Connection,
    feed_guid: &str,
    enclosures: &[SourceItemEnclosure],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM source_item_enclosures WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for enclosure in dedupe_source_item_enclosures(enclosures) {
        conn.execute(
            "INSERT INTO source_item_enclosures \
             (feed_guid, entity_type, entity_id, position, url, mime_type, bytes, rel, title, is_primary, source, extraction_path, observed_at, is_default, bitrate, height, lang, codecs, sources) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                &enclosure.feed_guid,
                &enclosure.entity_type,
                &enclosure.entity_id,
                enclosure.position,
                &enclosure.url,
                &enclosure.mime_type,
                enclosure.bytes,
                &enclosure.rel,
                &enclosure.title,
                enclosure.is_primary,
                &enclosure.source,
                &enclosure.extraction_path,
                enclosure.observed_at,
                enclosure.is_default,
                enclosure.bitrate,
                enclosure.height,
                &enclosure.lang,
                &enclosure.codecs,
                serde_json::to_string(&enclosure.sources)?,
            ],
        )?;
    }
    Ok(())
}

// ── source_item_transcripts ─────────────────────────────────────────────────

/// Returns the staged item-transcript rows for a feed ordered by entity + position.
pub fn get_source_item_transcripts_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<SourceItemTranscript>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, url, mime_type, language, rel, \
         source, extraction_path, observed_at \
         FROM source_item_transcripts WHERE feed_guid = ?1 \
         ORDER BY entity_type, entity_id, position, url, id",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(SourceItemTranscript {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            url: row.get(5)?,
            mime_type: row.get(6)?,
            language: row.get(7)?,
            rel: row.get(8)?,
            source: row.get(9)?,
            extraction_path: row.get(10)?,
            observed_at: row.get(11)?,
        })
    })?;

    let mut transcripts = Vec::new();
    for row in rows {
        transcripts.push(row?);
    }
    Ok(transcripts)
}

#[must_use]
pub fn dedupe_source_item_transcripts(
    transcripts: &[SourceItemTranscript],
) -> Vec<SourceItemTranscript> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::with_capacity(transcripts.len());
    for transcript in transcripts {
        let key = (
            transcript.feed_guid.clone(),
            transcript.entity_type.clone(),
            transcript.entity_id.clone(),
            transcript.position,
            transcript.url.clone(),
        );
        if seen.insert(key) {
            deduped.push(transcript.clone());
        }
    }
    deduped
}

/// Replaces the staged item-transcript rows for a feed.
pub fn replace_source_item_transcripts_for_feed(
    conn: &Connection,
    feed_guid: &str,
    transcripts: &[SourceItemTranscript],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM source_item_transcripts WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for transcript in dedupe_source_item_transcripts(transcripts) {
        conn.execute(
            "INSERT INTO source_item_transcripts \
             (feed_guid, entity_type, entity_id, position, url, mime_type, language, rel, source, extraction_path, observed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                &transcript.feed_guid,
                &transcript.entity_type,
                &transcript.entity_id,
                transcript.position,
                &transcript.url,
                &transcript.mime_type,
                &transcript.language,
                &transcript.rel,
                &transcript.source,
                &transcript.extraction_path,
                transcript.observed_at,
            ],
        )?;
    }
    Ok(())
}

// ── source_platform_claims ──────────────────────────────────────────────────

/// Returns the staged platform claims for a feed.
pub fn get_source_platform_claims_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<SourcePlatformClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, platform_key, url, owner_name, source, extraction_path, observed_at \
         FROM source_platform_claims WHERE feed_guid = ?1 \
         ORDER BY platform_key, extraction_path, url, owner_name, id",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok(SourcePlatformClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            platform_key: row.get(2)?,
            url: row.get(3)?,
            owner_name: row.get(4)?,
            source: row.get(5)?,
            extraction_path: row.get(6)?,
            observed_at: row.get(7)?,
        })
    })?;

    let mut claims = Vec::new();
    for row in rows {
        claims.push(row?);
    }
    Ok(claims)
}

/// Replaces the staged platform claims for a feed.
pub fn replace_source_platform_claims_for_feed(
    conn: &Connection,
    feed_guid: &str,
    claims: &[SourcePlatformClaim],
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM source_platform_claims WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for claim in claims {
        conn.execute(
            "INSERT INTO source_platform_claims \
             (feed_guid, platform_key, url, owner_name, source, extraction_path, observed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &claim.feed_guid,
                &claim.platform_key,
                &claim.url,
                &claim.owner_name,
                &claim.source,
                &claim.extraction_path,
                claim.observed_at,
            ],
        )?;
    }
    Ok(())
}

// ── delete_track ────────────────────────────────────────────────────────────

/// Cascade-deletes a track and all child rows, respecting FK constraints.
///
/// Deletes in order: `value_time_split_recipients`, `value_time_splits`,
/// `payment_routes`,
/// `entity_quality`, then the `tracks` row itself.
///
/// Idempotent: calling with a non-existent `track_guid` is a no-op.
///
/// # Errors
///
/// Returns [`DbError`] if any SQL delete fails or the raw `track_guid` is
/// ambiguous across feeds.
pub fn delete_track(conn: &mut Connection, track_guid: &str) -> Result<(), DbError> {
    let Some(track) = get_track_by_guid(conn, track_guid)? else {
        return Ok(());
    };
    delete_track_for_feed(conn, &track.feed_guid, &track.track_guid)
}

/// Idempotent: calling with a non-existent `(feed_guid, track_guid)` pair is a no-op.
pub fn delete_track_for_feed(
    conn: &mut Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<(), DbError> {
    let sp = conn.savepoint()?;
    delete_track_sql(&sp, feed_guid, track_guid)?;
    sp.commit()?;
    Ok(())
}

/// Inner implementation of track cascade-delete: executes all SQL deletes on
/// the provided connection without managing its own transaction.  Callers
/// must ensure they are already inside a transaction or savepoint.
pub(crate) fn delete_track_sql(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<(), DbError> {
    // ADR 0078 §3: delete the index row of the track in the same transaction.
    crate::search::delete_from_search_index(
        conn,
        "track",
        &canonical_track_entity_id(feed_guid, track_guid),
    )?;
    conn.execute(
        DELETE_FEED_TRACK_SPLIT_RECIPIENTS_SQL,
        params![feed_guid, track_guid],
    )?;
    conn.execute(
        "DELETE FROM value_time_splits WHERE source_track_guid = ?2 AND source_feed_guid = ?1",
        params![feed_guid, track_guid],
    )?;
    conn.execute(
        "DELETE FROM payment_routes WHERE feed_guid = ?1 AND track_guid = ?2",
        params![feed_guid, track_guid],
    )?;
    conn.execute(
        "DELETE FROM entity_quality WHERE entity_type = 'track' AND entity_id IN (?1, ?2)",
        params![canonical_track_entity_id(feed_guid, track_guid), track_guid],
    )?;
    conn.execute(
        "DELETE FROM track_remote_items_raw WHERE track_guid = ?2 AND (feed_guid = ?1 OR feed_guid IS NULL)",
        params![feed_guid, track_guid],
    )?;
    conn.execute(
        "DELETE FROM tracks WHERE feed_guid = ?1 AND track_guid = ?2",
        params![feed_guid, track_guid],
    )?;
    Ok(())
}

// ── delete_feed ─────────────────────────────────────────────────────────────

/// Cascade-deletes a feed and all child rows, respecting FK constraints.
///
/// Uses correlated subqueries (`WHERE col IN (SELECT track_guid FROM tracks
/// WHERE feed_guid = ?1)`) so that child-row deletion is O(1) SQL operations
/// regardless of the number of tracks. Deletes in dependency order: track-level
/// children, feed-level children, tracks, then the feed itself.
///
/// Idempotent: calling with a non-existent `feed_guid` is a no-op.
///
/// # Errors
///
/// Returns [`DbError`] if any SQL query or delete fails.
// DB performance compliant (subqueries) — 2026-03-12
pub fn delete_feed(conn: &mut Connection, feed_guid: &str) -> Result<(), DbError> {
    let sp = conn.savepoint()?;
    delete_feed_sql(&sp, feed_guid)?;
    sp.commit()?;
    Ok(())
}

/// Inner implementation of feed cascade-delete: executes all SQL deletes on
/// the provided connection without managing its own transaction.  Callers
/// must ensure they are already inside a transaction or savepoint.
// DB performance compliant (subqueries) — 2026-03-12
pub(crate) fn delete_feed_sql(conn: &Connection, feed_guid: &str) -> Result<(), DbError> {
    let mut stmt =
        conn.prepare("SELECT track_guid FROM tracks WHERE feed_guid = ?1 ORDER BY track_guid ASC")?;
    let track_guids = stmt
        .query_map(params![feed_guid], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;

    // ADR 0078 section 3: delete each search row before the feed row.
    crate::search::delete_from_search_index(conn, "feed", feed_guid)?;
    crate::search::delete_from_search_index(conn, "publisher", feed_guid)?;
    crate::search::delete_from_search_index(conn, "person", feed_guid)?;
    crate::search::delete_from_search_index(conn, "playlist", feed_guid)?;
    for track_guid in &track_guids {
        crate::search::delete_from_search_index(
            conn,
            "track",
            &canonical_track_entity_id(feed_guid, track_guid),
        )?;
    }

    conn.execute(
        "DELETE FROM value_time_split_recipients WHERE split_id IN \
         (SELECT id FROM value_time_splits WHERE source_feed_guid = ?1)",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM value_time_splits WHERE source_feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM payment_routes WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM track_remote_items_raw WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    for track_guid in &track_guids {
        conn.execute(
            "DELETE FROM track_remote_items_raw WHERE track_guid = ?2 AND feed_guid IS NULL",
            params![feed_guid, track_guid],
        )?;
    }

    conn.execute(
        "DELETE FROM feed_payment_routes WHERE feed_guid = ?1",
        params![feed_guid],
    )?;

    for track_guid in &track_guids {
        conn.execute(
            "DELETE FROM entity_quality WHERE entity_type = 'track' AND entity_id IN (?1, ?2)",
            params![canonical_track_entity_id(feed_guid, track_guid), track_guid],
        )?;
    }
    conn.execute(
        "DELETE FROM entity_quality WHERE entity_type = 'feed' AND entity_id = ?1",
        params![feed_guid],
    )?;

    conn.execute(
        "DELETE FROM feed_remote_items_raw WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM feed_podroll_items WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM live_events WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM source_contributor_claims WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM source_entity_ids WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM source_entity_links WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM source_release_claims WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM source_item_enclosures WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM source_item_transcripts WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM source_platform_claims WHERE feed_guid = ?1",
        params![feed_guid],
    )?;

    // ADR 0058 Section 1: a feed delete also removes the mirror summaries and
    // the overflow counter of the GUID.
    conn.execute(
        "DELETE FROM feed_copies WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM feed_copy_overflow WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    // ADR 0083 section 4: a feed delete also removes the left URLs and the move
    // state of the GUID.
    conn.execute(
        "DELETE FROM feed_left_urls WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    conn.execute(
        "DELETE FROM feed_move_state WHERE feed_guid = ?1",
        params![feed_guid],
    )?;

    conn.execute(
        "DELETE FROM tracks WHERE feed_guid = ?1",
        params![feed_guid],
    )?;

    conn.execute("DELETE FROM feeds WHERE feed_guid = ?1", params![feed_guid])?;

    Ok(())
}

// ── delete_feed_with_event ───────────────────────────────────────────────────

/// Cascade-deletes a feed, records a `FeedRetired` event, and writes each
/// block of `blocks`, all in a single atomic transaction.
///
/// Uses correlated subqueries for track-level child deletion, matching the
/// strategy in [`delete_feed`].
///
/// After the delete and the `FeedRetired` event, this inserts each block of
/// `blocks` and signs one `FeedBlocked` event for each block that was
/// actually written. A block whose kind/value pair already has a row writes
/// nothing and signs no event. ADR 0053 Section 1.
///
/// Returns every event written, `FeedRetired` first, then one `FeedBlocked`
/// per new block, so the caller can fan out all of them.
///
/// # Errors
///
/// Returns [`DbError`] if any SQL statement, JSON serialisation, or the
/// transaction commit fails.
// DB performance compliant (subqueries) — 2026-03-12
// Issue-SEQ-INTEGRITY — 2026-03-14
#[expect(
    clippy::too_many_arguments,
    reason = "all event fields are required for a complete atomic delete+event"
)]
pub fn delete_feed_with_event(
    conn: &mut Connection,
    feed_guid: &str,
    event_id: &str,
    payload_json: &str,
    subject_guid: &str,
    signer: &NodeSigner,
    created_at: i64,
    warnings: &[String],
    blocks: &[FeedBlock],
) -> Result<Vec<Event>, DbError> {
    let tx = conn.transaction()?;
    // ADR 0079 §1: a retire with no block keeps a hold. Read the source URL
    // of the record before the delete removes it.
    let hold_source_url = if blocks.is_empty() {
        tx.query_row(
            "SELECT feed_url FROM feeds WHERE feed_guid = ?1",
            params![feed_guid],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    } else {
        None
    };
    delete_feed_sql(&tx, feed_guid)?;
    if let Some(source_url) = hold_source_url {
        // ADR 0079 §1 and §3: a new retire writes an active hold, also over a
        // released one. The reason is the reason of the FeedRetired event.
        let reason = serde_json::from_str::<crate::event::FeedRetiredPayload>(payload_json)?
            .reason
            .unwrap_or_default();
        tx.execute(
            "INSERT OR REPLACE INTO retired_source_holds \
             (feed_guid, source_url, reason, retired_at, released_at) \
             VALUES (?1, ?2, ?3, ?4, NULL)",
            params![feed_guid.to_lowercase(), source_url, reason, created_at],
        )?;
    }

    let et_str = event_type_str(&EventType::FeedRetired)?;
    let warnings_json = serde_json::to_string(warnings)?;
    // Issue-SEQ-INTEGRITY — 2026-03-14: insert with placeholder, sign with seq, update.
    let seq = tx.query_row(
        "INSERT INTO events \
         (event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at, warnings_json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT COALESCE(MAX(seq),0)+1 FROM events), ?7, ?8) \
         RETURNING seq",
        params![event_id, et_str, payload_json, subject_guid, signer.pubkey_hex(), "", created_at, warnings_json],
        |row| row.get::<_, i64>(0),
    )?;
    let (signed_by, signature) = signer.sign_event(
        event_id,
        &EventType::FeedRetired,
        payload_json,
        subject_guid,
        created_at,
        seq,
    );
    update_event_signature(&tx, event_id, &signed_by, &signature)?;

    let retired_tagged = format!(r#"{{"type":"feed_retired","data":{payload_json}}}"#);
    let retired_payload: EventPayload = serde_json::from_str(&retired_tagged)?;
    let mut events = Vec::with_capacity(1 + blocks.len());
    events.push(Event {
        event_id: event_id.to_string(),
        event_type: EventType::FeedRetired,
        payload: retired_payload,
        subject_guid: subject_guid.to_string(),
        signed_by,
        signature,
        seq,
        created_at,
        warnings: warnings.to_vec(),
        payload_json: payload_json.to_string(),
    });

    // ADR 0053 Section 1: a retirement blocks the GUID and the source URL in
    // the same transaction, signing one FeedBlocked event per new block.
    for block in blocks {
        if !insert_feed_block(&tx, block)? {
            continue;
        }
        let block_event_id = uuid::Uuid::new_v4().to_string();
        let block_payload = crate::event::FeedBlockedPayload {
            block_id: block.block_id.clone(),
            kind: block.kind,
            value: block.value.clone(),
            reason: block.reason.clone(),
            blocked_at: block.blocked_at,
            allowed_group: block.allowed_group.clone(),
        };
        let block_payload_json = serde_json::to_string(&block_payload)?;
        let (block_seq, block_signed_by, block_signature) = insert_event(
            &tx,
            &block_event_id,
            &EventType::FeedBlocked,
            &block_payload_json,
            &block.block_id,
            signer,
            created_at,
            &[],
        )?;
        let block_tagged = format!(r#"{{"type":"feed_blocked","data":{block_payload_json}}}"#);
        let block_ev_payload: EventPayload = serde_json::from_str(&block_tagged)?;
        events.push(Event {
            event_id: block_event_id,
            event_type: EventType::FeedBlocked,
            payload: block_ev_payload,
            subject_guid: block.block_id.clone(),
            signed_by: block_signed_by,
            signature: block_signature,
            seq: block_seq,
            created_at,
            warnings: vec![],
            payload_json: block_payload_json,
        });
    }

    tx.commit()?;
    Ok(events)
}

// ── delete_track_with_event ──────────────────────────────────────────────────

/// Cascade-deletes a track and records a `TrackRemoved` event in a single
/// atomic transaction, returning the assigned event `seq`.
///
/// # Errors
///
/// Returns [`DbError`] if any SQL statement, JSON serialisation, or the
/// transaction commit fails.
// Issue-SEQ-INTEGRITY — 2026-03-14
#[expect(
    clippy::too_many_arguments,
    reason = "all event fields are required for a complete atomic delete+event"
)]
pub fn delete_track_with_event(
    conn: &mut Connection,
    feed_guid: &str,
    track_guid: &str,
    event_id: &str,
    payload_json: &str,
    subject_guid: &str,
    signer: &NodeSigner,
    created_at: i64,
    warnings: &[String],
) -> Result<(i64, String, String), DbError> {
    let tx = conn.transaction()?;

    // ADR 0078 §3: `delete_track_sql` also deletes the index row of the track.
    delete_track_sql(&tx, feed_guid, track_guid)?;

    let et_str = event_type_str(&crate::event::EventType::TrackRemoved)?;
    let warnings_json = serde_json::to_string(warnings)?;
    // Issue-SEQ-INTEGRITY — 2026-03-14: insert with placeholder, sign with seq, update.
    let seq = tx.query_row(
        "INSERT INTO events \
         (event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at, warnings_json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT COALESCE(MAX(seq),0)+1 FROM events), ?7, ?8) \
         RETURNING seq",
        params![event_id, et_str, payload_json, subject_guid, signer.pubkey_hex(), "", created_at, warnings_json],
        |row| row.get::<_, i64>(0),
    )?;
    let (signed_by, signature) = signer.sign_event(
        event_id,
        &crate::event::EventType::TrackRemoved,
        payload_json,
        subject_guid,
        created_at,
        seq,
    );
    update_event_signature(&tx, event_id, &signed_by, &signature)?;

    tx.commit()?;
    Ok((seq, signed_by, signature))
}

// ── get_feed_by_guid ────────────────────────────────────────────────────────

/// Looks up the feed row by `feed_guid`, returning `None` if absent.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_feed_by_guid(conn: &Connection, feed_guid: &str) -> Result<Option<Feed>, DbError> {
    let result = conn.query_row(
        "SELECT feed_guid, feed_url, title, title_lower, description, image_url, \
         publisher, language, explicit, itunes_type, release_artist, release_artist_sort, release_date, \
         release_kind, episode_count, newest_item_at, oldest_item_at, created_at, updated_at, raw_medium, \
         last_build_date, release_artist_source \
         FROM feeds WHERE feed_guid = ?1",
        params![feed_guid],
        |row| {
            let explicit_i: i64 = row.get(8)?;
            Ok(Feed {
                feed_guid:        row.get(0)?,
                feed_url:         row.get(1)?,
                title:            row.get(2)?,
                title_lower:      row.get(3)?,
                description:      row.get(4)?,
                image_url:        row.get(5)?,
                publisher:        row.get(6)?,
                language:         row.get(7)?,
                explicit:         explicit_i != 0,
                itunes_type:      row.get(9)?,
                release_artist:   row.get(10)?,
                release_artist_sort: row.get(11)?,
                release_date:     row.get(12)?,
                release_kind:     row.get(13)?,
                episode_count:    row.get(14)?,
                newest_item_at:   row.get(15)?,
                oldest_item_at:   row.get(16)?,
                created_at:       row.get(17)?,
                updated_at:       row.get(18)?,
                raw_medium:       row.get(19)?,
                last_build_date:  row.get(20)?,
                release_artist_source: row.get(21)?,
            })
        },
    ).optional()?;

    Ok(result)
}

// ── get_track_by_guid ───────────────────────────────────────────────────────

/// Looks up the track row by `track_guid`, returning `None` if absent.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails or the raw `track_guid` is
/// ambiguous across feeds.
pub fn get_track_by_guid(conn: &Connection, track_guid: &str) -> Result<Option<Track>, DbError> {
    let tracks = get_tracks_by_guid(conn, track_guid)?;
    match tracks.as_slice() {
        [] => Ok(None),
        [track] => Ok(Some(track.clone())),
        _ => Err(DbError::Other(format!(
            "track_guid {track_guid} is ambiguous; resolve with feed scope"
        ))),
    }
}

/// Returns all track rows matching the given source `track_guid`.
///
/// Today this usually returns at most one row, but callers that expose the
/// flat `/v1/tracks/{guid}` compatibility route use this helper so they can
/// detect and report future cross-feed collisions safely.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_tracks_by_guid(conn: &Connection, track_guid: &str) -> Result<Vec<Track>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT track_guid, feed_guid, title, title_lower, pub_date, \
         duration_secs, image_url, publisher, language, enclosure_url, enclosure_type, enclosure_bytes, track_number, \
         season, explicit, description, track_artist, track_artist_sort, created_at, updated_at, hidden \
         FROM tracks WHERE track_guid = ?1 ORDER BY feed_guid ASC",
    )?;

    let rows = stmt.query_map(params![track_guid], |row| {
        let explicit_i: i64 = row.get(14)?;
        Ok(Track {
            track_guid: row.get(0)?,
            feed_guid: row.get(1)?,
            title: row.get(2)?,
            title_lower: row.get(3)?,
            pub_date: row.get(4)?,
            duration_secs: row.get(5)?,
            image_url: row.get(6)?,
            publisher: row.get(7)?,
            language: row.get(8)?,
            enclosure_url: row.get(9)?,
            enclosure_type: row.get(10)?,
            enclosure_bytes: row.get(11)?,
            track_number: row.get(12)?,
            season: row.get(13)?,
            explicit: explicit_i != 0,
            description: row.get(15)?,
            track_artist: row.get(16)?,
            track_artist_sort: row.get(17)?,
            created_at: row.get(18)?,
            updated_at: row.get(19)?,
            hidden: row.get::<_, i64>(20)? != 0,
        })
    })?;

    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

/// Looks up a track by the canonical `(feed_guid, track_guid)` pair.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_track_for_feed(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Option<Track>, DbError> {
    let result = conn
        .query_row(
            "SELECT track_guid, feed_guid, title, title_lower, pub_date, \
         duration_secs, image_url, publisher, language, enclosure_url, enclosure_type, enclosure_bytes, track_number, \
         season, explicit, description, track_artist, track_artist_sort, created_at, updated_at, hidden \
         FROM tracks WHERE feed_guid = ?1 AND track_guid = ?2",
            params![feed_guid, track_guid],
            |row| {
                let explicit_i: i64 = row.get(14)?;
                Ok(Track {
                    track_guid: row.get(0)?,
                    feed_guid: row.get(1)?,
                    title: row.get(2)?,
                    title_lower: row.get(3)?,
                    pub_date: row.get(4)?,
                    duration_secs: row.get(5)?,
                    image_url: row.get(6)?,
                    publisher: row.get(7)?,
                    language: row.get(8)?,
                    enclosure_url: row.get(9)?,
                    enclosure_type: row.get(10)?,
                    enclosure_bytes: row.get(11)?,
                    track_number: row.get(12)?,
                    season: row.get(13)?,
                    explicit: explicit_i != 0,
                    description: row.get(15)?,
                    track_artist: row.get(16)?,
                    track_artist_sort: row.get(17)?,
                    created_at: row.get(18)?,
                    updated_at: row.get(19)?,
                    hidden: row.get::<_, i64>(20)? != 0,
                })
            },
        )
        .optional()?;

    Ok(result)
}

// ── get_tracks_for_feed ─────────────────────────────────────────────────────

/// Returns all tracks belonging to the given `feed_guid`.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_tracks_for_feed(conn: &Connection, feed_guid: &str) -> Result<Vec<Track>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT track_guid, feed_guid, title, title_lower, pub_date, \
         duration_secs, image_url, publisher, language, enclosure_url, enclosure_type, enclosure_bytes, track_number, \
         season, explicit, description, track_artist, track_artist_sort, created_at, updated_at, hidden \
         FROM tracks WHERE feed_guid = ?1",
    )?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        let explicit_i: i64 = row.get(14)?;
        Ok(Track {
            track_guid: row.get(0)?,
            feed_guid: row.get(1)?,
            title: row.get(2)?,
            title_lower: row.get(3)?,
            pub_date: row.get(4)?,
            duration_secs: row.get(5)?,
            image_url: row.get(6)?,
            publisher: row.get(7)?,
            language: row.get(8)?,
            enclosure_url: row.get(9)?,
            enclosure_type: row.get(10)?,
            enclosure_bytes: row.get(11)?,
            track_number: row.get(12)?,
            season: row.get(13)?,
            explicit: explicit_i != 0,
            description: row.get(15)?,
            track_artist: row.get(16)?,
            track_artist_sort: row.get(17)?,
            created_at: row.get(18)?,
            updated_at: row.get(19)?,
            hidden: row.get::<_, i64>(20)? != 0,
        })
    })?;

    let mut tracks = Vec::new();
    for row in rows {
        tracks.push(row?);
    }
    Ok(tracks)
}

// ── get_feed_payment_routes_for_feed ────────────────────────────────────────
// Issue-WRITE-AMP — 2026-03-14

/// Returns all feed-level payment routes for the given `feed_guid`.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_feed_payment_routes_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<FeedPaymentRoute>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, recipient_name, route_type, address, \
         NULLIF(custom_key, ''), NULLIF(custom_value, ''), split, fee, value_type, value_method, block_index \
         FROM feed_payment_routes WHERE feed_guid = ?1",
    )?;
    let rows = stmt.query_map(params![feed_guid], |row| {
        let rt_str: String = row.get(3)?;
        let fee_i: i64 = row.get(8)?;
        Ok(FeedPaymentRoute {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            recipient_name: row.get(2)?,
            route_type: RouteType::from_text(&rt_str),
            address: row.get(4)?,
            custom_key: row.get(5)?,
            custom_value: row.get(6)?,
            split: row.get(7)?,
            fee: fee_i != 0,
            value_type: row.get(9)?,
            value_method: row.get(10)?,
            block_index: row.get(11)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

/// Returns the list value block for a `musicL` feed (ADR 0060 §4).
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_feed_list_value_raw_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<FeedListValueRaw>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, recipient_name, route_type, address, \
         NULLIF(custom_key, ''), NULLIF(custom_value, ''), split, fee, position, value_type, value_method, block_index \
         FROM feed_list_value_raw WHERE feed_guid = ?1 ORDER BY position",
    )?;
    let rows = stmt.query_map(params![feed_guid], |row| {
        let rt_str: String = row.get(3)?;
        let fee_i: i64 = row.get(8)?;
        Ok(FeedListValueRaw {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            recipient_name: row.get(2)?,
            route_type: RouteType::from_text(&rt_str),
            address: row.get(4)?,
            custom_key: row.get(5)?,
            custom_value: row.get(6)?,
            split: row.get(7)?,
            fee: fee_i != 0,
            position: row.get(9)?,
            value_type: row.get(10)?,
            value_method: row.get(11)?,
            block_index: row.get(12)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

// ── diff helpers ────────────────────────────────────────────────────────────
// Issue-WRITE-AMP — 2026-03-14

/// Compares two feeds by their content fields (ignoring timestamps and
/// computed fields like `episode_count`, `newest_item_at`, `oldest_item_at`).
fn feed_fields_changed(existing: &Feed, new: &Feed) -> bool {
    existing.title != new.title
        || existing.description != new.description
        || existing.image_url != new.image_url
        || existing.publisher != new.publisher
        || existing.language != new.language
        || existing.explicit != new.explicit
        || existing.itunes_type != new.itunes_type
        || existing.release_artist != new.release_artist
        || existing.release_artist_sort != new.release_artist_sort
        || existing.release_date != new.release_date
        || existing.release_kind != new.release_kind
        || existing.raw_medium != new.raw_medium
        || existing.feed_url != new.feed_url
}

/// Compares two tracks by their content fields (ignoring timestamps).
fn track_fields_changed(existing: &Track, new: &Track) -> bool {
    existing.title != new.title
        || existing.pub_date != new.pub_date
        || existing.duration_secs != new.duration_secs
        || existing.image_url != new.image_url
        || existing.language != new.language
        || existing.enclosure_url != new.enclosure_url
        || existing.enclosure_type != new.enclosure_type
        || existing.enclosure_bytes != new.enclosure_bytes
        || existing.track_number != new.track_number
        || existing.season != new.season
        || existing.explicit != new.explicit
        || existing.description != new.description
        || existing.publisher != new.publisher
        || existing.track_artist != new.track_artist
        || existing.track_artist_sort != new.track_artist_sort
        || existing.hidden != new.hidden
}

/// The fields of a recipient that a feed gives, with no row `id`.
///
/// The four route records have these fields. One comparison serves each of
/// them (ADR 0098 §5).
#[derive(PartialEq)]
struct RouteContent<'a> {
    recipient_name: Option<&'a str>,
    route_type: &'a RouteType,
    address: &'a str,
    custom_key: Option<&'a str>,
    custom_value: Option<&'a str>,
    split: i64,
    fee: bool,
    value_type: Option<&'a str>,
    value_method: Option<&'a str>,
    block_index: Option<i64>,
}

/// Gives the [`RouteContent`] of a route record.
///
/// The store writes an empty text for a missing custom field and reads it
/// back as `None`. A feed can give an empty attribute. The two are equal, so
/// an empty text becomes `None` here.
macro_rules! route_content {
    ($route:expr) => {
        RouteContent {
            recipient_name: $route.recipient_name.as_deref(),
            route_type: &$route.route_type,
            address: &$route.address,
            custom_key: $route.custom_key.as_deref().filter(|text| !text.is_empty()),
            custom_value: $route
                .custom_value
                .as_deref()
                .filter(|text| !text.is_empty()),
            split: $route.split,
            fee: $route.fee,
            value_type: $route.value_type.as_deref(),
            value_method: $route.value_method.as_deref(),
            block_index: $route.block_index,
        }
    };
}

/// Compares two sets of feed payment routes by their content fields
/// (ignoring `id` which is DB-assigned).
fn feed_routes_changed(existing: &[FeedPaymentRoute], new: &[FeedPaymentRoute]) -> bool {
    // Compare route-by-route; order matters.
    existing.len() != new.len()
        || existing
            .iter()
            .zip(new)
            .any(|(a, b)| route_content!(a) != route_content!(b))
}

fn feed_remote_items_changed(existing: &[FeedRemoteItemRaw], new: &[FeedRemoteItemRaw]) -> bool {
    existing.len() != new.len()
        || existing.iter().zip(new.iter()).any(|(a, b)| {
            a.position != b.position
                || a.medium != b.medium
                || a.remote_feed_guid != b.remote_feed_guid
                || a.remote_feed_url != b.remote_feed_url
                || a.rel != b.rel
                || a.source != b.source
                || a.remote_item_guid != b.remote_item_guid
                || a.remote_item_title != b.remote_item_title
                || a.role != b.role
                || a.group_name != b.group_name
        })
}

/// Tells if the podroll of a feed changed (ADR 0107 §3). It does not compare
/// the row `id`, because a stored row has one and a new row does not.
fn feed_podroll_changed(existing: &[FeedPodrollItem], new: &[FeedPodrollItem]) -> bool {
    existing.len() != new.len()
        || existing.iter().zip(new).any(|(a, b)| {
            a.position != b.position
                || a.medium != b.medium
                || a.remote_feed_guid != b.remote_feed_guid
                || a.remote_feed_url != b.remote_feed_url
        })
}

fn feed_list_values_changed(existing: &[FeedListValueRaw], new: &[FeedListValueRaw]) -> bool {
    // Compare value-by-value; order matters.
    existing.len() != new.len()
        || existing
            .iter()
            .zip(new)
            .any(|(a, b)| a.position != b.position || route_content!(a) != route_content!(b))
}

/// Tells if the routes or the value time splits of a known track changed
/// (ADR 0098 §5). It does not compare the row `id`.
fn track_payment_fields_changed(
    existing_routes: &[PaymentRoute],
    new_routes: &[PaymentRoute],
    existing_splits: &[ValueTimeSplit],
    new_splits: &[ValueTimeSplit],
) -> bool {
    let routes_changed = existing_routes.len() != new_routes.len()
        || existing_routes
            .iter()
            .zip(new_routes)
            .any(|(a, b)| route_content!(a) != route_content!(b));
    let splits_changed = existing_splits.len() != new_splits.len()
        || existing_splits.iter().zip(new_splits).any(|(a, b)| {
            a.position != b.position
                || a.form != b.form
                // The store reads `-0.0` back as `0.0`. The sum with `0.0`
                // makes the two equal.
                || (a.start_time_secs + 0.0).to_bits() != (b.start_time_secs + 0.0).to_bits()
                || a.duration_secs != b.duration_secs
                || a.remote_feed_guid != b.remote_feed_guid
                || a.remote_item_guid != b.remote_item_guid
                || a.remote_start_time_secs != b.remote_start_time_secs
                || a.remote_percentage != b.remote_percentage
                || a.value_type != b.value_type
                || a.value_method != b.value_method
                || a.block_index != b.block_index
                || a.recipients.len() != b.recipients.len()
                || a.recipients
                    .iter()
                    .zip(&b.recipients)
                    .any(|(left, right)| route_content!(left) != route_content!(right))
        });
    routes_changed || splits_changed
}

fn track_remote_items_changed(existing: &[TrackRemoteItemRaw], new: &[TrackRemoteItemRaw]) -> bool {
    existing.len() != new.len()
        || existing.iter().zip(new.iter()).any(|(a, b)| {
            a.position != b.position
                || a.medium != b.medium
                || a.remote_feed_guid != b.remote_feed_guid
                || a.remote_feed_url != b.remote_feed_url
                || a.source != b.source
        })
}

/// Compares stored and new live rows. ADR 0064 §4: the caller sorts both
/// lists by `live_item_guid` first, so a matching index pair names the same
/// row.
fn live_events_changed(existing: &[LiveEvent], new: &[LiveEvent]) -> bool {
    existing.len() != new.len()
        || existing.iter().zip(new.iter()).any(|(a, b)| {
            a.live_item_guid != b.live_item_guid
                || a.title != b.title
                || a.content_link != b.content_link
                || a.status != b.status
                || a.scheduled_start != b.scheduled_start
                || a.scheduled_end != b.scheduled_end
                || a.live_value_uri != b.live_value_uri
                || a.live_value_protocol != b.live_value_protocol
                || a.live_values != b.live_values
        })
}

/// Gives the rows of one claim layer in the sequence of `key`.
///
/// Issue-WRITE-AMP: the stored rows have the sequence of their SQL read, and
/// the new rows have the sequence of the request body. A compare by position
/// then counted a layer with no change as changed. Each `source_*_changed`
/// function puts its two lists in one sequence before it compares them.
fn in_claim_order<'a, T, K: Ord>(rows: &'a [T], key: impl Fn(&'a T) -> K) -> Vec<&'a T> {
    let mut ordered: Vec<&'a T> = rows.iter().collect();
    ordered.sort_by_key(|row| key(row));
    ordered
}

fn source_contributor_claims_changed(
    existing: &[SourceContributorClaim],
    new: &[SourceContributorClaim],
) -> bool {
    existing.len() != new.len()
        || in_claim_order(existing, |row| {
            (
                &row.entity_type,
                &row.entity_id,
                row.position,
                &row.name,
                &row.role,
            )
        })
        .into_iter()
        .zip(in_claim_order(new, |row| {
            (
                &row.entity_type,
                &row.entity_id,
                row.position,
                &row.name,
                &row.role,
            )
        }))
        .any(|(a, b)| {
            a.feed_guid != b.feed_guid
                || a.entity_type != b.entity_type
                || a.entity_id != b.entity_id
                || a.position != b.position
                || a.name != b.name
                || a.role != b.role
                || a.group_name != b.group_name
                || a.href != b.href
                || a.img != b.img
                || a.target_feed_guid != b.target_feed_guid
                || a.target_feed_url != b.target_feed_url
                || a.npub != b.npub
                || a.source != b.source
                || a.extraction_path != b.extraction_path
        })
}

fn source_entity_ids_changed(
    existing: &[SourceEntityIdClaim],
    new: &[SourceEntityIdClaim],
) -> bool {
    existing.len() != new.len()
        || in_claim_order(existing, |row| {
            (
                &row.entity_type,
                &row.entity_id,
                row.position,
                &row.scheme,
                &row.value,
            )
        })
        .into_iter()
        .zip(in_claim_order(new, |row| {
            (
                &row.entity_type,
                &row.entity_id,
                row.position,
                &row.scheme,
                &row.value,
            )
        }))
        .any(|(a, b)| {
            a.feed_guid != b.feed_guid
                || a.entity_type != b.entity_type
                || a.entity_id != b.entity_id
                || a.position != b.position
                || a.scheme != b.scheme
                || a.value != b.value
                || a.source != b.source
                || a.extraction_path != b.extraction_path
        })
}

fn source_entity_links_changed(existing: &[SourceEntityLink], new: &[SourceEntityLink]) -> bool {
    existing.len() != new.len()
        || in_claim_order(existing, |row| {
            (
                &row.entity_type,
                &row.entity_id,
                row.position,
                &row.link_type,
                &row.url,
            )
        })
        .into_iter()
        .zip(in_claim_order(new, |row| {
            (
                &row.entity_type,
                &row.entity_id,
                row.position,
                &row.link_type,
                &row.url,
            )
        }))
        .any(|(a, b)| {
            a.feed_guid != b.feed_guid
                || a.entity_type != b.entity_type
                || a.entity_id != b.entity_id
                || a.position != b.position
                || a.link_type != b.link_type
                || a.url != b.url
                || a.source != b.source
                || a.extraction_path != b.extraction_path
                || a.label != b.label
        })
}

fn source_release_claims_changed(
    existing: &[SourceReleaseClaim],
    new: &[SourceReleaseClaim],
) -> bool {
    existing.len() != new.len()
        || in_claim_order(existing, |row| {
            (
                &row.entity_type,
                &row.entity_id,
                &row.claim_type,
                row.position,
            )
        })
        .into_iter()
        .zip(in_claim_order(new, |row| {
            (
                &row.entity_type,
                &row.entity_id,
                &row.claim_type,
                row.position,
            )
        }))
        .any(|(a, b)| {
            a.feed_guid != b.feed_guid
                || a.entity_type != b.entity_type
                || a.entity_id != b.entity_id
                || a.position != b.position
                || a.claim_type != b.claim_type
                || a.claim_value != b.claim_value
                || a.source != b.source
                || a.extraction_path != b.extraction_path
        })
}

fn source_item_enclosures_changed(
    existing: &[SourceItemEnclosure],
    new: &[SourceItemEnclosure],
) -> bool {
    existing.len() != new.len()
        || in_claim_order(existing, |row| {
            (&row.entity_type, &row.entity_id, row.position, &row.url)
        })
        .into_iter()
        .zip(in_claim_order(new, |row| {
            (&row.entity_type, &row.entity_id, row.position, &row.url)
        }))
        .any(|(a, b)| {
            a.feed_guid != b.feed_guid
                || a.entity_type != b.entity_type
                || a.entity_id != b.entity_id
                || a.position != b.position
                || a.url != b.url
                || a.mime_type != b.mime_type
                || a.bytes != b.bytes
                || a.rel != b.rel
                || a.title != b.title
                || a.is_default != b.is_default
                || a.bitrate != b.bitrate
                || a.height != b.height
                || a.lang != b.lang
                || a.codecs != b.codecs
                || a.sources != b.sources
                || a.is_primary != b.is_primary
                || a.source != b.source
                || a.extraction_path != b.extraction_path
        })
}

fn source_item_transcripts_changed(
    existing: &[SourceItemTranscript],
    new: &[SourceItemTranscript],
) -> bool {
    existing.len() != new.len()
        || in_claim_order(existing, |row| {
            (&row.entity_type, &row.entity_id, row.position, &row.url)
        })
        .into_iter()
        .zip(in_claim_order(new, |row| {
            (&row.entity_type, &row.entity_id, row.position, &row.url)
        }))
        .any(|(a, b)| {
            a.feed_guid != b.feed_guid
                || a.entity_type != b.entity_type
                || a.entity_id != b.entity_id
                || a.position != b.position
                || a.url != b.url
                || a.mime_type != b.mime_type
                || a.language != b.language
                || a.rel != b.rel
                || a.source != b.source
                || a.extraction_path != b.extraction_path
        })
}

fn source_platform_claims_changed(
    existing: &[SourcePlatformClaim],
    new: &[SourcePlatformClaim],
) -> bool {
    existing.len() != new.len()
        || in_claim_order(existing, |row| (&row.platform_key, &row.url))
            .into_iter()
            .zip(in_claim_order(new, |row| (&row.platform_key, &row.url)))
            .any(|(a, b)| {
                a.feed_guid != b.feed_guid
                    || a.platform_key != b.platform_key
                    || a.url != b.url
                    || a.owner_name != b.owner_name
                    || a.source != b.source
                    || a.extraction_path != b.extraction_path
            })
}

// ── build_diff_events ───────────────────────────────────────────────────────
// Issue-WRITE-AMP — 2026-03-14

/// Queries existing DB state and builds event rows only for entities that
/// actually changed compared to what is stored.
///
/// On first ingest (feed not yet in DB), all events are emitted. On
/// re-ingest, only entities whose fields actually differ produce events.
///
/// For a GUID change (`guid_change` is true), no feed has the new GUID yet,
/// so the function emits all events. It also emits the replace event of each
/// empty set, so a community node deletes the rows that the body removed
/// (ADR 0106 §2 step 4 and acceptance 6).
///
/// # Errors
///
/// Returns [`DbError`] if any SQL query or JSON serialisation fails.
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the data needed to build events"
)]
pub fn build_diff_events(
    conn: &Connection,
    feed: &Feed,
    remote_items: &[FeedRemoteItemRaw],
    podroll: &[FeedPodrollItem],
    source_contributor_claims: &[SourceContributorClaim],
    source_entity_ids: &[SourceEntityIdClaim],
    source_entity_links: &[SourceEntityLink],
    source_release_claims: &[SourceReleaseClaim],
    source_item_enclosures: &[SourceItemEnclosure],
    source_item_transcripts: &[SourceItemTranscript],
    source_platform_claims: &[SourcePlatformClaim],
    feed_routes: &[FeedPaymentRoute],
    feed_list_values: &[FeedListValueRaw],
    live_events: &[LiveEvent],
    tracks: &[TrackIngestBundle],
    now: i64,
    warnings: &[String],
    guid_change: bool,
) -> Result<Vec<EventRow>, DbError> {
    // Use feed existence as the primary gate: if the feed is not yet in the
    // DB, this is a first ingest and all events must be emitted.
    let existing_feed = get_feed_by_guid(conn, &feed.feed_guid)?;

    existing_feed.map_or_else(
        || {
            build_all_events(
                feed,
                remote_items,
                podroll,
                source_contributor_claims,
                source_entity_ids,
                source_entity_links,
                source_release_claims,
                source_item_enclosures,
                source_item_transcripts,
                source_platform_claims,
                feed_routes,
                feed_list_values,
                live_events,
                tracks,
                now,
                warnings,
                guid_change,
            )
        },
        |ef| {
            build_changed_events(
                conn,
                feed,
                remote_items,
                podroll,
                source_contributor_claims,
                source_entity_ids,
                source_entity_links,
                source_release_claims,
                source_item_enclosures,
                source_item_transcripts,
                source_platform_claims,
                feed_routes,
                feed_list_values,
                live_events,
                tracks,
                now,
                warnings,
                &ef,
            )
        },
    )
}

/// Emits all events unconditionally (first ingest of a feed).
///
/// When `emit_empty` is true, the function also emits the replace event of
/// each empty set. A GUID change needs this, because the community node
/// holds the rows of the record under the old GUID (ADR 0106 §2).
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors build_diff_events params"
)]
fn build_all_events(
    feed: &Feed,
    remote_items: &[FeedRemoteItemRaw],
    podroll: &[FeedPodrollItem],
    source_contributor_claims: &[SourceContributorClaim],
    source_entity_ids: &[SourceEntityIdClaim],
    source_entity_links: &[SourceEntityLink],
    source_release_claims: &[SourceReleaseClaim],
    source_item_enclosures: &[SourceItemEnclosure],
    source_item_transcripts: &[SourceItemTranscript],
    source_platform_claims: &[SourcePlatformClaim],
    feed_routes: &[FeedPaymentRoute],
    feed_list_values: &[FeedListValueRaw],
    live_events: &[LiveEvent],
    tracks: &[TrackIngestBundle],
    now: i64,
    warnings: &[String],
    emit_empty: bool,
) -> Result<Vec<EventRow>, DbError> {
    let mut event_rows: Vec<EventRow> = Vec::new();
    let warn_vec: Vec<String> = warnings.to_vec();

    event_rows.push(build_feed_upserted_event(feed, now, &warn_vec)?);

    if emit_empty || !feed_routes.is_empty() {
        event_rows.push(build_feed_routes_event(feed, feed_routes, now, &warn_vec)?);
    }
    if emit_empty || !feed_list_values.is_empty() {
        event_rows.push(build_feed_list_value_event(
            feed,
            feed_list_values,
            now,
            &warn_vec,
        )?);
    }
    if emit_empty || !remote_items.is_empty() {
        event_rows.push(build_feed_remote_items_event(
            feed,
            remote_items,
            podroll,
            now,
            &warn_vec,
        )?);
    }
    if emit_empty || !source_contributor_claims.is_empty() {
        event_rows.push(build_source_contributor_claims_event(
            feed,
            source_contributor_claims,
            now,
            &warn_vec,
        )?);
    }
    if emit_empty || !source_entity_ids.is_empty() {
        event_rows.push(build_source_entity_ids_event(
            feed,
            source_entity_ids,
            now,
            &warn_vec,
        )?);
    }
    if emit_empty || !source_entity_links.is_empty() {
        event_rows.push(build_source_entity_links_event(
            feed,
            source_entity_links,
            now,
            &warn_vec,
        )?);
    }
    if emit_empty || !source_release_claims.is_empty() {
        event_rows.push(build_source_release_claims_event(
            feed,
            source_release_claims,
            now,
            &warn_vec,
        )?);
    }
    if emit_empty || !source_item_enclosures.is_empty() {
        event_rows.push(build_source_item_enclosures_event(
            feed,
            source_item_enclosures,
            now,
            &warn_vec,
        )?);
    }
    if emit_empty || !source_item_transcripts.is_empty() {
        event_rows.push(build_source_item_transcripts_event(
            feed,
            source_item_transcripts,
            now,
            &warn_vec,
        )?);
    }
    if emit_empty || !source_platform_claims.is_empty() {
        event_rows.push(build_source_platform_claims_event(
            feed,
            source_platform_claims,
            now,
            &warn_vec,
        )?);
    }
    let sorted_live_events = dedupe_and_sort_live_events(live_events);
    if emit_empty || !sorted_live_events.is_empty() {
        event_rows.push(build_live_events_event(
            feed,
            &sorted_live_events,
            now,
            &warn_vec,
        )?);
    }

    for (track, routes, vts, track_remote_items) in tracks {
        event_rows.push(build_track_upserted_event(
            track, routes, vts, now, &warn_vec,
        )?);

        if emit_empty || !track_remote_items.is_empty() {
            event_rows.push(build_track_remote_items_event(
                track,
                track_remote_items,
                now,
                &warn_vec,
            )?);
        }
    }

    Ok(event_rows)
}

/// Emits events only for entities that differ from the stored DB state.
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors build_diff_events params"
)]
fn build_changed_events(
    conn: &Connection,
    feed: &Feed,
    remote_items: &[FeedRemoteItemRaw],
    podroll: &[FeedPodrollItem],
    source_contributor_claims: &[SourceContributorClaim],
    source_entity_ids: &[SourceEntityIdClaim],
    source_entity_links: &[SourceEntityLink],
    source_release_claims: &[SourceReleaseClaim],
    source_item_enclosures: &[SourceItemEnclosure],
    source_item_transcripts: &[SourceItemTranscript],
    source_platform_claims: &[SourcePlatformClaim],
    feed_routes: &[FeedPaymentRoute],
    feed_list_values: &[FeedListValueRaw],
    live_events: &[LiveEvent],
    tracks: &[TrackIngestBundle],
    now: i64,
    warnings: &[String],
    existing_feed: &Feed,
) -> Result<Vec<EventRow>, DbError> {
    let mut event_rows: Vec<EventRow> = Vec::new();
    let warn_vec: Vec<String> = warnings.to_vec();

    // --- Feed diff ---
    if feed_fields_changed(existing_feed, feed) {
        event_rows.push(build_feed_upserted_event(feed, now, &warn_vec)?);
    }

    // --- Feed routes diff ---
    let existing_routes = get_feed_payment_routes_for_feed(conn, &feed.feed_guid)?;
    // A change to an empty list also needs an event, so a community node
    // deletes the same rows. `ingest_transaction` replaces the rows at each
    // ingest.
    if feed_routes_changed(&existing_routes, feed_routes) {
        event_rows.push(build_feed_routes_event(feed, feed_routes, now, &warn_vec)?);
    }

    // --- Feed list value diff ---
    let existing_list_values = get_feed_list_value_raw_for_feed(conn, &feed.feed_guid)?;
    // ADR 0060 §4: a change to an empty block also needs an event, so a
    // community node deletes the same rows.
    if feed_list_values_changed(&existing_list_values, feed_list_values) {
        event_rows.push(build_feed_list_value_event(
            feed,
            feed_list_values,
            now,
            &warn_vec,
        )?);
    }

    // --- Feed remote-item diff ---
    let existing_remote_items = get_feed_remote_items_for_feed(conn, &feed.feed_guid)?;
    let existing_podroll = get_feed_podroll_for_feed(conn, &feed.feed_guid)?;
    // A change to an empty list also needs an event, as for the routes.
    if feed_remote_items_changed(&existing_remote_items, remote_items)
        || feed_podroll_changed(&existing_podroll, podroll)
    {
        event_rows.push(build_feed_remote_items_event(
            feed,
            remote_items,
            podroll,
            now,
            &warn_vec,
        )?);
    }

    // --- Staged contributor-claim diff ---
    let existing_source_contributor_claims =
        get_source_contributor_claims_for_feed(conn, &feed.feed_guid)?;
    if source_contributor_claims_changed(
        &existing_source_contributor_claims,
        source_contributor_claims,
    ) {
        event_rows.push(build_source_contributor_claims_event(
            feed,
            source_contributor_claims,
            now,
            &warn_vec,
        )?);
    }

    // --- Staged entity-ID diff ---
    let existing_source_entity_ids = get_source_entity_ids_for_feed(conn, &feed.feed_guid)?;
    if source_entity_ids_changed(&existing_source_entity_ids, source_entity_ids) {
        event_rows.push(build_source_entity_ids_event(
            feed,
            source_entity_ids,
            now,
            &warn_vec,
        )?);
    }

    // --- Staged entity-link diff ---
    let existing_source_entity_links = get_source_entity_links_for_feed(conn, &feed.feed_guid)?;
    if source_entity_links_changed(&existing_source_entity_links, source_entity_links) {
        event_rows.push(build_source_entity_links_event(
            feed,
            source_entity_links,
            now,
            &warn_vec,
        )?);
    }

    // --- Staged release-claim diff ---
    let existing_source_release_claims = get_source_release_claims_for_feed(conn, &feed.feed_guid)?;
    if source_release_claims_changed(&existing_source_release_claims, source_release_claims) {
        event_rows.push(build_source_release_claims_event(
            feed,
            source_release_claims,
            now,
            &warn_vec,
        )?);
    }

    // --- Staged item-enclosure diff ---
    let existing_source_item_enclosures =
        get_source_item_enclosures_for_feed(conn, &feed.feed_guid)?;
    if source_item_enclosures_changed(&existing_source_item_enclosures, source_item_enclosures) {
        event_rows.push(build_source_item_enclosures_event(
            feed,
            source_item_enclosures,
            now,
            &warn_vec,
        )?);
    }

    // --- Staged item-transcript diff ---
    let existing_source_item_transcripts =
        get_source_item_transcripts_for_feed(conn, &feed.feed_guid)?;
    if source_item_transcripts_changed(&existing_source_item_transcripts, source_item_transcripts) {
        event_rows.push(build_source_item_transcripts_event(
            feed,
            source_item_transcripts,
            now,
            &warn_vec,
        )?);
    }

    // --- Staged platform-claim diff ---
    let existing_source_platform_claims =
        get_source_platform_claims_for_feed(conn, &feed.feed_guid)?;
    if source_platform_claims_changed(&existing_source_platform_claims, source_platform_claims) {
        event_rows.push(build_source_platform_claims_event(
            feed,
            source_platform_claims,
            now,
            &warn_vec,
        )?);
    }

    // --- Live-event snapshot diff ---
    let mut existing_live_events = get_live_events_for_feed(conn, &feed.feed_guid)?;
    existing_live_events.sort_by(|a, b| a.live_item_guid.cmp(&b.live_item_guid));
    let sorted_live_events = dedupe_and_sort_live_events(live_events);
    if live_events_changed(&existing_live_events, &sorted_live_events) {
        event_rows.push(build_live_events_event(
            feed,
            &sorted_live_events,
            now,
            &warn_vec,
        )?);
    }

    // --- Track diff ---
    let existing_tracks = get_tracks_for_feed(conn, &feed.feed_guid)?;
    let existing_map: std::collections::HashMap<&str, &Track> = existing_tracks
        .iter()
        .map(|t| (t.track_guid.as_str(), t))
        .collect();

    for (track, routes, vts, track_remote_items) in tracks {
        let existing_track = existing_map.get(track.track_guid.as_str());
        let is_new_or_changed = match existing_track {
            None => true,
            Some(existing) if track_fields_changed(existing, track) => true,
            Some(_) => {
                let stored_routes =
                    get_payment_routes_for_feed_track(conn, &track.feed_guid, &track.track_guid)?;
                let stored_splits = get_value_time_splits_for_feed_track(
                    conn,
                    &track.feed_guid,
                    &track.track_guid,
                )?;
                track_payment_fields_changed(&stored_routes, routes, &stored_splits, vts)
            }
        };

        if is_new_or_changed {
            event_rows.push(build_track_upserted_event(
                track, routes, vts, now, &warn_vec,
            )?);

            // A changed track that empties its remote items also needs an
            // event, so a community node deletes the same rows.
            let emptied = existing_map.contains_key(track.track_guid.as_str())
                && !get_track_remote_items_for_feed_track(
                    conn,
                    &track.feed_guid,
                    &track.track_guid,
                )?
                .is_empty();
            if !track_remote_items.is_empty() || emptied {
                event_rows.push(build_track_remote_items_event(
                    track,
                    track_remote_items,
                    now,
                    &warn_vec,
                )?);
            }
        } else {
            // Track fields didn't change, but check if remote items changed
            let existing_remote_items =
                get_track_remote_items_for_feed_track(conn, &track.feed_guid, &track.track_guid)?;
            if track_remote_items_changed(&existing_remote_items, track_remote_items) {
                event_rows.push(build_track_remote_items_event(
                    track,
                    track_remote_items,
                    now,
                    &warn_vec,
                )?);
            }
        }
    }

    Ok(event_rows)
}

// --- private event builders (keep each under 50 lines) ---

fn build_feed_upserted_event(
    feed: &Feed,
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::FeedUpsertedPayload {
        feed: feed.clone(),
        reason: None,
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::FeedUpserted,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_feed_routes_event(
    feed: &Feed,
    routes: &[FeedPaymentRoute],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::FeedRoutesReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        routes: routes.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::FeedRoutesReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_feed_list_value_event(
    feed: &Feed,
    list_values: &[FeedListValueRaw],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::FeedListValueReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        list_values: list_values.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::FeedListValueReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_feed_remote_items_event(
    feed: &Feed,
    remote_items: &[FeedRemoteItemRaw],
    podroll: &[FeedPodrollItem],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::FeedRemoteItemsReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        remote_items: remote_items.to_vec(),
        podroll: Some(podroll.to_vec()),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::FeedRemoteItemsReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_track_remote_items_event(
    track: &Track,
    remote_items: &[TrackRemoteItemRaw],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::TrackRemoteItemsReplacedPayload {
        track_guid: track.track_guid.clone(),
        feed_guid: Some(track.feed_guid.clone()),
        remote_items: remote_items.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::TrackRemoteItemsReplaced,
        payload_json,
        subject_guid: track.track_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_live_events_event(
    feed: &Feed,
    live_events: &[LiveEvent],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::LiveEventsReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        live_events: live_events.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::LiveEventsReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_source_contributor_claims_event(
    feed: &Feed,
    claims: &[SourceContributorClaim],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::SourceContributorClaimsReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        claims: claims.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::SourceContributorClaimsReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_source_entity_ids_event(
    feed: &Feed,
    claims: &[SourceEntityIdClaim],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::SourceEntityIdsReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        claims: claims.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::SourceEntityIdsReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_source_entity_links_event(
    feed: &Feed,
    links: &[SourceEntityLink],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::SourceEntityLinksReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        links: links.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::SourceEntityLinksReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_source_release_claims_event(
    feed: &Feed,
    claims: &[SourceReleaseClaim],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::SourceReleaseClaimsReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        claims: claims.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::SourceReleaseClaimsReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_source_item_enclosures_event(
    feed: &Feed,
    enclosures: &[SourceItemEnclosure],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::SourceItemEnclosuresReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        enclosures: enclosures.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::SourceItemEnclosuresReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_source_item_transcripts_event(
    feed: &Feed,
    transcripts: &[SourceItemTranscript],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::SourceItemTranscriptsReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        transcripts: transcripts.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::SourceItemTranscriptsReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_source_platform_claims_event(
    feed: &Feed,
    claims: &[SourcePlatformClaim],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::SourcePlatformClaimsReplacedPayload {
        feed_guid: feed.feed_guid.clone(),
        claims: claims.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::SourcePlatformClaimsReplaced,
        payload_json,
        subject_guid: feed.feed_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

fn build_track_upserted_event(
    track: &Track,
    routes: &[PaymentRoute],
    vts: &[ValueTimeSplit],
    now: i64,
    warnings: &[String],
) -> Result<EventRow, DbError> {
    let payload = crate::event::TrackUpsertedPayload {
        track: track.clone(),
        routes: routes.to_vec(),
        value_time_splits: vts.to_vec(),
    };
    let payload_json = serde_json::to_string(&payload)?;
    Ok(EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: EventType::TrackUpserted,
        payload_json,
        subject_guid: track.track_guid.clone(),
        created_at: now,
        warnings: warnings.to_vec(),
    })
}

// ── insert_event ──────────────────────────────────────────────────────────────

/// Inserts a single event row, signs it with the DB-assigned `seq`, and
/// returns `(seq, signed_by, signature)`.
///
/// The event is inserted with a placeholder signature first so the
/// DB can assign a monotonic `seq`. The signature is then computed
/// over the full signing payload (including `seq`) and written back.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL insert, update, or JSON serialisation fails.
// Issue-SEQ-INTEGRITY — 2026-03-14
#[expect(
    clippy::too_many_arguments,
    reason = "all fields are required for a complete event row"
)]
pub fn insert_event(
    conn: &Connection,
    event_id: &str,
    event_type: &EventType,
    payload_json: &str,
    subject_guid: &str,
    signer: &NodeSigner,
    created_at: i64,
    warnings: &[String],
) -> Result<(i64, String, String), DbError> {
    let et_str = event_type_str(event_type)?;
    let warnings_json = serde_json::to_string(warnings)?;

    // Issue-SEQ-INTEGRITY — 2026-03-14
    // Insert with placeholder signature to get the DB-assigned seq.
    let sql = "INSERT INTO events \
        (event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at, warnings_json) \
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT COALESCE(MAX(seq),0)+1 FROM events), ?7, ?8) \
        RETURNING seq";

    let seq = conn.query_row(
        sql,
        params![
            event_id,
            et_str,
            payload_json,
            subject_guid,
            signer.pubkey_hex(),
            "",
            created_at,
            warnings_json
        ],
        |row| row.get::<_, i64>(0),
    )?;

    // Sign with the assigned seq and update the row.
    let (signed_by, signature) = signer.sign_event(
        event_id,
        event_type,
        payload_json,
        subject_guid,
        created_at,
        seq,
    );
    update_event_signature(conn, event_id, &signed_by, &signature)?;

    Ok((seq, signed_by, signature))
}

// ── update_event_signature ─────────────────────────────────────────────────

/// Updates the `signed_by` and `signature` columns for an existing event row.
///
/// Used by the primary after inserting an event to get the DB-assigned `seq`,
/// signing the event (including seq), and backfilling the real signature.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL update fails.
// Issue-SEQ-INTEGRITY — 2026-03-14
pub fn update_event_signature(
    conn: &Connection,
    event_id: &str,
    signed_by: &str,
    signature: &str,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE events SET signed_by = ?1, signature = ?2 WHERE event_id = ?3",
        params![signed_by, signature, event_id],
    )?;
    Ok(())
}

// ── upsert_feed_crawl_cache ───────────────────────────────────────────────────

/// Records the latest content hash and crawl timestamp for `feed_url`.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL upsert fails.
pub fn upsert_feed_crawl_cache(
    conn: &Connection,
    feed_url: &str,
    content_hash: &str,
    crawled_at: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO feed_crawl_cache (feed_url, content_hash, crawled_at) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(feed_url) DO UPDATE SET \
           content_hash = excluded.content_hash, \
           crawled_at   = excluded.crawled_at",
        params![feed_url, content_hash, crawled_at],
    )?;
    Ok(())
}

// ── feed_url_observations ─────────────────────────────────────────────────────

/// A record of which URL gave which `podcast:guid`, and when.
///
/// ADR 0049 Section 1. The node keeps one row per URL. A node may see the
/// same `podcast:guid` at more than one URL, so more than one row may name
/// the same `feed_guid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedUrlObservation {
    pub url: String,
    pub feed_guid: String,
    pub observed_at: i64,
}

/// Returns the stored observation for `url`, or `None` when the node has
/// never recorded that URL.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_feed_url_observation(
    conn: &Connection,
    url: &str,
) -> Result<Option<FeedUrlObservation>, DbError> {
    conn.prepare_cached(
        "SELECT url, feed_guid, observed_at FROM feed_url_observations WHERE url = ?1",
    )?
    .query_row(params![url], |row| {
        Ok(FeedUrlObservation {
            url: row.get(0)?,
            feed_guid: row.get(1)?,
            observed_at: row.get(2)?,
        })
    })
    .optional()
    .map_err(Into::into)
}

/// Records that `url` gave `feed_guid` at `now`, following the record rule of
/// ADR 0049 Section 1.
///
/// - No row for `url` yet: inserts one and returns `Some`.
/// - A row for `url` names a different `feed_guid`: replaces `feed_guid` and
///   `observed_at`, and returns `Some`.
/// - A row for `url` already names `feed_guid`: writes nothing and returns
///   `None`.
///
/// The caller emits a signed `FeedUrlObserved` event for each `Some`, so a
/// community node can derive the same table from the event log.
///
/// # Errors
///
/// Returns [`DbError`] if a query or write fails.
pub fn record_feed_url_observation(
    conn: &Connection,
    url: &str,
    feed_guid: &str,
    now: i64,
) -> Result<Option<FeedUrlObservation>, DbError> {
    match get_feed_url_observation(conn, url)? {
        None => {
            conn.execute(
                "INSERT INTO feed_url_observations (url, feed_guid, observed_at) \
                 VALUES (?1, ?2, ?3)",
                params![url, feed_guid, now],
            )?;
        }
        Some(row) if row.feed_guid == feed_guid => return Ok(None),
        Some(_) => {
            conn.execute(
                "UPDATE feed_url_observations SET feed_guid = ?1, observed_at = ?2 \
                 WHERE url = ?3",
                params![feed_guid, now, url],
            )?;
        }
    }
    Ok(Some(FeedUrlObservation {
        url: url.to_string(),
        feed_guid: feed_guid.to_string(),
        observed_at: now,
    }))
}

/// Writes the observation carried by a `FeedUrlObserved` event, upserting on
/// `url`.
///
/// The primary node already decided the row through
/// [`record_feed_url_observation`] and signed the event from its result. A
/// replica applying that event trusts it and does not re-run the record
/// rule.
///
/// # Errors
///
/// Returns [`DbError`] if the write fails.
pub fn upsert_feed_url_observation(
    conn: &Connection,
    url: &str,
    feed_guid: &str,
    observed_at: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO feed_url_observations (url, feed_guid, observed_at) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(url) DO UPDATE SET \
           feed_guid   = excluded.feed_guid, \
           observed_at = excluded.observed_at",
        params![url, feed_guid, observed_at],
    )?;
    Ok(())
}

// ── feed_blocks ────────────────────────────────────────────────────────────

pub use crate::model::{FeedBlock, FeedBlockKind};

/// Inserts `block` into `feed_blocks`, normalizing its value first.
///
/// Returns `true` only when a row was written. A pair of kind and normalized
/// value that already has a row (under any `block_id`) writes nothing and
/// returns `false`, because `UNIQUE (kind, value)` makes the insert a no-op.
///
/// ADR 0053 Section 1.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL insert fails.
pub fn insert_feed_block(conn: &Connection, block: &FeedBlock) -> Result<bool, DbError> {
    let value = block.kind.normalize(&block.value);
    let changed = conn.execute(
        "INSERT OR IGNORE INTO feed_blocks (block_id, kind, value, reason, blocked_at, allowed_group) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            block.block_id,
            block.kind.as_str(),
            value,
            block.reason,
            block.blocked_at,
            block.allowed_group
        ],
    )?;
    if changed > 0 && block.kind == FeedBlockKind::Url {
        // ADR 0058 Section 1: a new URL block clears each feed_copies row of
        // that URL, on the same connection, so the block also frees the
        // GUID's row limit.
        conn.execute("DELETE FROM feed_copies WHERE url = ?1", params![value])?;
    }
    Ok(changed > 0)
}

/// Deletes the `feed_blocks` row named by `block_id`.
///
/// Returns `true` only when a row was removed. Deleting a `block_id` that
/// does not exist returns `false` and does not fail, so a second
/// `FeedUnblocked` apply for the same block is a no-op.
///
/// ADR 0053 Section 1.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL delete fails.
pub fn delete_feed_block(conn: &Connection, block_id: &str) -> Result<bool, DbError> {
    let changed = conn.execute(
        "DELETE FROM feed_blocks WHERE block_id = ?1",
        params![block_id],
    )?;
    Ok(changed > 0)
}

fn feed_block_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FeedBlock> {
    let kind_str: String = row.get(1)?;
    let kind = match kind_str.as_str() {
        "guid" => FeedBlockKind::Guid,
        "url" => FeedBlockKind::Url,
        other => {
            tracing::warn!(
                kind = other,
                "db: invalid feed_blocks.kind in stored row, defaulting to url"
            );
            FeedBlockKind::Url
        }
    };
    Ok(FeedBlock {
        block_id: row.get(0)?,
        kind,
        value: row.get(2)?,
        reason: row.get(3)?,
        blocked_at: row.get(4)?,
        allowed_group: row.get(5)?,
    })
}

/// Returns every row of `feed_blocks`, in no particular order.
///
/// ADR 0053 Section 1.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn list_feed_blocks(conn: &Connection) -> Result<Vec<FeedBlock>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT block_id, kind, value, reason, blocked_at, allowed_group FROM feed_blocks",
    )?;
    let rows = stmt.query_map([], feed_block_from_row)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

/// Returns the `feed_blocks` row for `kind` and `value`, or `None` when no
/// row matches. `value` is normalized before the lookup.
///
/// ADR 0053 Section 1.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_feed_block_by_pair(
    conn: &Connection,
    kind: FeedBlockKind,
    value: &str,
) -> Result<Option<FeedBlock>, DbError> {
    let normalized = kind.normalize(value);
    conn.query_row(
        "SELECT block_id, kind, value, reason, blocked_at, allowed_group FROM feed_blocks \
         WHERE kind = ?1 AND value = ?2",
        params![kind.as_str(), normalized],
        feed_block_from_row,
    )
    .optional()
    .map_err(Into::into)
}

/// Returns the first `feed_blocks` row matching the identity and medium, or
/// `None` when no row matches.
///
/// The GUID is checked first, then each URL in order. An empty URL is skipped.
/// A row with no group matches each medium. A row with a group matches a
/// medium outside its group. With no feed body (`medium` is `None`), a URL row
/// with a group matches and a GUID row with a group does not.
///
/// ADR 0053 Section 1 and ADR 0113 section 2.
///
/// # Errors
///
/// Returns [`DbError`] if a query fails.
pub fn find_feed_block(
    conn: &Connection,
    feed_guid: Option<&str>,
    urls: &[&str],
    medium: Option<stophammer_parser::medium_group::MediumClass>,
) -> Result<Option<FeedBlock>, DbError> {
    if let Some(guid) = feed_guid
        && let Some(block) = get_feed_block_by_pair(conn, FeedBlockKind::Guid, guid)?
        && feed_block_matches_medium(&block, medium.as_ref())
    {
        return Ok(Some(block));
    }
    for url in urls {
        if url.is_empty() {
            continue;
        }
        if let Some(block) = get_feed_block_by_pair(conn, FeedBlockKind::Url, url)?
            && feed_block_matches_medium(&block, medium.as_ref())
        {
            return Ok(Some(block));
        }
    }
    Ok(None)
}

fn feed_block_matches_medium(
    block: &FeedBlock,
    medium: Option<&stophammer_parser::medium_group::MediumClass>,
) -> bool {
    let Some(allowed_group) = block.allowed_group.as_deref() else {
        return true;
    };
    match medium {
        None => block.kind == FeedBlockKind::Url,
        Some(stophammer_parser::medium_group::MediumClass::Group(group)) => {
            group.name() != allowed_group
        }
        Some(_) => true,
    }
}

// ── feed_copies (ADR 0058) ───────────────────────────────────────────────────

/// The most rows one feed GUID may hold in `feed_copies` (ADR 0058 Section
/// 1a). A new URL past this limit writes no row and no event.
pub const MAX_COPIES_PER_GUID: i64 = 20;

/// A row of `feed_copies`: the ADR 0058 Section 1 summary the node holds for
/// one pair of GUID and URL, and its resolution when one exists.
// CRIT-03 Debug derive — 2026-03-13
#[derive(Debug, Clone, PartialEq)]
pub struct FeedCopyRow {
    pub feed_guid: String,
    pub url: String,
    pub first_seen: i64,
    pub last_seen: Option<i64>,
    pub title: String,
    pub item_guids: Vec<String>,
    pub item_titles: Option<Vec<Option<String>>>,
    pub image_url: Option<String>,
    pub remote_items: Option<Vec<crate::model::CopyRemoteItem>>,
    /// ADR 0058 §1e, task 008.
    pub item_durations: Option<Vec<Option<i64>>>,
    /// ADR 0058 §1e, task 008.
    pub item_enclosure_urls: Option<Vec<Option<String>>>,
    /// ADR 0058 §1e, task 008.
    pub item_pub_dates: Option<Vec<Option<i64>>>,
    /// The channel `itunes:author` of the copy. ADR 0058 §1e, task 008.
    pub author: Option<String>,
    pub feed_recipients: Vec<RouteRecipient>,
    pub track_recipients: BTreeMap<String, Vec<RouteRecipient>>,
    pub summary_digest: String,
    pub remote_items_digest: Option<String>,
    pub resolution: Option<String>,
    pub resolution_reason: Option<String>,
    pub resolved_at: Option<i64>,
    pub resolved_digest: Option<String>,
    pub resolved_remote_items_digest: Option<String>,
}

/// The plain-column shape of a `feed_copies` row, before the JSON
/// columns are parsed into their typed form.
// ADR 0058 §1e, task 008: the last four columns are item_durations,
// item_enclosure_urls, item_pub_dates and author.
type RawFeedCopyRow = (
    String,
    String,
    i64,
    Option<i64>,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

const FEED_COPY_COLUMNS: &str = "feed_guid, url, first_seen, last_seen, title, item_guids, \
     feed_recipients, track_recipients, summary_digest, resolution, resolution_reason, \
     resolved_at, resolved_digest, item_titles, image_url, remote_items, remote_items_digest, \
     resolved_remote_items_digest, item_durations, item_enclosure_urls, item_pub_dates, author";

fn feed_copy_raw_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawFeedCopyRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
        row.get(14)?,
        row.get(15)?,
        row.get(16)?,
        row.get(17)?,
        row.get(18)?,
        row.get(19)?,
        row.get(20)?,
        row.get(21)?,
    ))
}

/// Parses the JSON columns of a raw `feed_copies` row.
///
/// # Errors
///
/// Returns [`DbError`] if a JSON column does not parse.
fn feed_copy_row_from_raw(raw: RawFeedCopyRow) -> Result<FeedCopyRow, DbError> {
    let (
        feed_guid,
        url,
        first_seen,
        last_seen,
        title,
        item_guids_json,
        feed_recipients_json,
        track_recipients_json,
        summary_digest,
        resolution,
        resolution_reason,
        resolved_at,
        resolved_digest,
        item_titles_json,
        image_url,
        remote_items_json,
        remote_items_digest,
        resolved_remote_items_digest,
        item_durations_json,
        item_enclosure_urls_json,
        item_pub_dates_json,
        author,
    ) = raw;
    let item_titles = if let Some(json) = item_titles_json {
        Some(serde_json::from_str(&json)?)
    } else {
        None
    };
    let remote_items = if let Some(json) = remote_items_json {
        Some(serde_json::from_str(&json)?)
    } else {
        None
    };
    let item_durations = if let Some(json) = item_durations_json {
        Some(serde_json::from_str(&json)?)
    } else {
        None
    };
    let item_enclosure_urls = if let Some(json) = item_enclosure_urls_json {
        Some(serde_json::from_str(&json)?)
    } else {
        None
    };
    let item_pub_dates = if let Some(json) = item_pub_dates_json {
        Some(serde_json::from_str(&json)?)
    } else {
        None
    };
    Ok(FeedCopyRow {
        feed_guid,
        url,
        first_seen,
        last_seen,
        title,
        item_guids: serde_json::from_str(&item_guids_json)?,
        item_titles,
        image_url,
        remote_items,
        item_durations,
        item_enclosure_urls,
        item_pub_dates,
        author,
        feed_recipients: serde_json::from_str(&feed_recipients_json)?,
        track_recipients: serde_json::from_str(&track_recipients_json)?,
        summary_digest,
        remote_items_digest,
        resolution,
        resolution_reason,
        resolved_at,
        resolved_digest,
        resolved_remote_items_digest,
    })
}

/// Returns the `feed_copies` row for `feed_guid` and `url`, or `None` when no
/// row matches.
///
/// ADR 0058 Section 1.
///
/// # Errors
///
/// Returns [`DbError`] if the query or a JSON column fails to parse.
pub fn get_feed_copy(
    conn: &Connection,
    feed_guid: &str,
    url: &str,
) -> Result<Option<FeedCopyRow>, DbError> {
    let raw: Option<RawFeedCopyRow> = conn
        .query_row(
            &format!(
                "SELECT {FEED_COPY_COLUMNS} FROM feed_copies WHERE feed_guid = ?1 AND url = ?2"
            ),
            params![feed_guid, url],
            feed_copy_raw_from_row,
        )
        .optional()?;
    raw.map(feed_copy_row_from_raw).transpose()
}

/// Returns every `feed_copies` row of `feed_guid`, ordered by `first_seen`.
///
/// ADR 0058 Section 1.
///
/// # Errors
///
/// Returns [`DbError`] if the query or a JSON column fails to parse.
pub fn list_feed_copies(conn: &Connection, feed_guid: &str) -> Result<Vec<FeedCopyRow>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {FEED_COPY_COLUMNS} FROM feed_copies WHERE feed_guid = ?1 ORDER BY first_seen"
    ))?;
    let raw_rows = stmt
        .query_map(params![feed_guid], feed_copy_raw_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    raw_rows
        .into_iter()
        .map(feed_copy_row_from_raw)
        .collect::<Result<Vec<_>, _>>()
}

/// Returns the number of `feed_copies` rows of `feed_guid`.
///
/// ADR 0058 Section 1a.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn count_feed_copies(conn: &Connection, feed_guid: &str) -> Result<i64, DbError> {
    conn.query_row(
        "SELECT COUNT(*) FROM feed_copies WHERE feed_guid = ?1",
        params![feed_guid],
        |row| row.get(0),
    )
    .map_err(Into::into)
}

/// Upserts the ADR 0058 Section 1 summary of `feed_guid` at `url`.
///
/// Inserting a new pair writes `first_seen`. A pair that already has a row
/// keeps its stored `first_seen`, `last_seen` and resolution columns: only
/// the summary columns and `summary_digest` are overwritten. Idempotent, and
/// used by both the apply step and the ingest path.
///
/// # Errors
///
/// Returns [`DbError`] if a JSON column fails to serialize or the write
/// fails.
pub fn upsert_feed_copy_summary(
    conn: &Connection,
    feed_guid: &str,
    url: &str,
    first_seen: i64,
    summary: &CopySummary,
    digest: &str,
    remote_items_digest: Option<&str>,
) -> Result<(), DbError> {
    let item_guids = serde_json::to_string(&summary.item_guids)?;
    let item_titles = summary
        .item_titles
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let remote_items = summary
        .remote_items
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let item_durations = summary
        .item_durations
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let item_enclosure_urls = summary
        .item_enclosure_urls
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let item_pub_dates = summary
        .item_pub_dates
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let feed_recipients = serde_json::to_string(&summary.feed_recipients)?;
    let track_recipients = serde_json::to_string(&summary.track_recipients)?;
    conn.execute(
        "INSERT INTO feed_copies \
         (feed_guid, url, first_seen, title, item_guids, feed_recipients, \
          track_recipients, summary_digest, item_titles, image_url, remote_items, \
          remote_items_digest, item_durations, item_enclosure_urls, item_pub_dates, author) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
         ON CONFLICT(feed_guid, url) DO UPDATE SET \
           title               = excluded.title, \
           item_guids          = excluded.item_guids, \
           feed_recipients     = excluded.feed_recipients, \
           track_recipients    = excluded.track_recipients, \
           summary_digest      = excluded.summary_digest, \
           item_titles         = excluded.item_titles, \
           image_url           = excluded.image_url, \
           remote_items        = excluded.remote_items, \
           remote_items_digest = excluded.remote_items_digest, \
           item_durations      = excluded.item_durations, \
           item_enclosure_urls = excluded.item_enclosure_urls, \
           item_pub_dates      = excluded.item_pub_dates, \
           author              = excluded.author",
        params![
            feed_guid,
            url,
            first_seen,
            summary.title,
            item_guids,
            feed_recipients,
            track_recipients,
            digest,
            item_titles,
            summary.image_url,
            remote_items,
            remote_items_digest,
            item_durations,
            item_enclosure_urls,
            item_pub_dates,
            summary.author
        ],
    )?;
    Ok(())
}

/// Sets `last_seen` on the `feed_copies` row of `feed_guid` and `url`.
///
/// Local to the primary ingest path. A community node never calls this.
///
/// ADR 0058 Section 1.
///
/// # Errors
///
/// Returns [`DbError`] if the write fails.
pub fn touch_feed_copy_last_seen(
    conn: &Connection,
    feed_guid: &str,
    url: &str,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE feed_copies SET last_seen = ?1 WHERE feed_guid = ?2 AND url = ?3",
        params![now, feed_guid, url],
    )?;
    Ok(())
}

/// Adds one to the `feed_copy_overflow` counter of `feed_guid`, creating the
/// row at `1` when none exists.
///
/// Local to the primary ingest path (ADR 0058 Section 1a).
///
/// # Errors
///
/// Returns [`DbError`] if the write fails.
pub fn increment_copy_overflow(conn: &Connection, feed_guid: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO feed_copy_overflow (feed_guid, count) VALUES (?1, 1) \
         ON CONFLICT(feed_guid) DO UPDATE SET count = count + 1",
        params![feed_guid],
    )?;
    Ok(())
}

/// Returns the `feed_copy_overflow` counter of `feed_guid`, or `0` when no
/// row exists.
///
/// ADR 0058 Section 1a.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_copy_overflow(conn: &Connection, feed_guid: &str) -> Result<i64, DbError> {
    conn.query_row(
        "SELECT count FROM feed_copy_overflow WHERE feed_guid = ?1",
        params![feed_guid],
        |row| row.get(0),
    )
    .optional()
    .map(|count: Option<i64>| count.unwrap_or(0))
    .map_err(Into::into)
}

/// Writes the resolution columns of the `feed_copies` row of `feed_guid` and
/// `url`: `resolution`, `resolution_reason`, `resolved_at` and
/// `resolved_digest`. Does nothing, and does not fail, when no such row
/// exists.
///
/// ADR 0058 Section 4.
///
/// # Errors
///
/// Returns [`DbError`] if the write fails.
#[expect(
    clippy::too_many_arguments,
    reason = "the function needs each argument: the resolution fields of section 4 (decision, reason, resolved_at, resolved_digest), plus the list digest of section 1d"
)]
pub fn set_feed_copy_resolution(
    conn: &Connection,
    feed_guid: &str,
    url: &str,
    decision: &str,
    reason: &str,
    resolved_at: i64,
    resolved_digest: &str,
    resolved_remote_items_digest: Option<&str>,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE feed_copies SET resolution = ?1, resolution_reason = ?2, \
         resolved_at = ?3, resolved_digest = ?4, resolved_remote_items_digest = ?5 \
         WHERE feed_guid = ?6 AND url = ?7",
        params![
            decision,
            reason,
            resolved_at,
            resolved_digest,
            resolved_remote_items_digest,
            feed_guid,
            url
        ],
    )?;
    Ok(())
}

/// The sortable identity of a [`RouteRecipient`], with no regard to the
/// order the recipient appeared in.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct RecipientKey {
    address: String,
    custom_key: Option<String>,
    custom_value: Option<String>,
    split: i64,
}

fn recipient_key(recipient: &RouteRecipient) -> RecipientKey {
    RecipientKey {
        address: recipient.address.clone(),
        custom_key: recipient.custom_key.clone(),
        custom_value: recipient.custom_value.clone(),
        split: recipient.split,
    }
}

/// True when `a` and `b` hold the same recipients, in any order.
fn recipient_sets_equal(a: &[RouteRecipient], b: &[RouteRecipient]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut a_sorted: Vec<RecipientKey> = a.iter().map(recipient_key).collect();
    let mut b_sorted: Vec<RecipientKey> = b.iter().map(recipient_key).collect();
    a_sorted.sort();
    b_sorted.sort();
    a_sorted == b_sorted
}

/// Compares one `feed_copies` row against the current record of
/// `feed_guid` (ADR 0058 Section 2, plan decision 7).
///
/// `differs_tracks` is true when the row's item GUIDs are not the same set
/// as the feed's current tracks. `differs_recipients` is true when the
/// feed-level recipient set differs, or when a track GUID that is in both
/// the row and the current tracks carries a different recipient set. A
/// track GUID that only one side names does not, by itself, make
/// `differs_recipients` true; `differs_tracks` already reports that case.
///
/// # Errors
///
/// Returns [`DbError`] if a query fails.
pub fn copy_differences(
    conn: &Connection,
    feed_guid: &str,
    row: &FeedCopyRow,
) -> Result<(bool, bool, bool), DbError> {
    let tracks = get_tracks_for_feed(conn, feed_guid)?;

    let current_item_guids: std::collections::HashSet<&str> =
        tracks.iter().map(|t| t.track_guid.as_str()).collect();
    let row_item_guids: std::collections::HashSet<&str> =
        row.item_guids.iter().map(String::as_str).collect();
    let differs_tracks = current_item_guids != row_item_guids;

    let current_feed_routes = get_feed_payment_routes_for_feed(conn, feed_guid)?;
    let current_feed_recipients = feed_recipient_set(&current_feed_routes);
    let mut differs_recipients =
        !recipient_sets_equal(&current_feed_recipients, &row.feed_recipients);

    if !differs_recipients {
        for track in &tracks {
            let Some(row_recipients) = row.track_recipients.get(&track.track_guid) else {
                continue;
            };
            let current_routes =
                get_payment_routes_for_feed_track(conn, feed_guid, &track.track_guid)?;
            let current_recipients = recipient_set(&current_routes);
            if !recipient_sets_equal(&current_recipients, row_recipients) {
                differs_recipients = true;
                break;
            }
        }
    }

    // ADR 0058 §1d and §2: compare the channel-level entries by the feed
    // that each one resolves to, never by the raw `feedGuid` alone.
    let differs_remote_items = if let Some(row_items) = &row.remote_items {
        let mut current_keys = std::collections::HashSet::new();
        for item in get_feed_remote_items_for_feed(conn, feed_guid)? {
            current_keys.insert(copy_entry_key(
                conn,
                &item.remote_feed_guid,
                item.remote_feed_url.as_deref(),
                item.remote_item_guid.as_deref(),
            )?);
        }
        let mut row_keys = std::collections::HashSet::new();
        for item in row_items {
            row_keys.insert(copy_entry_key(
                conn,
                &item.feed_guid,
                item.feed_url.as_deref(),
                item.item_guid.as_deref(),
            )?);
        }
        current_keys != row_keys
    } else {
        false
    };

    Ok((differs_tracks, differs_recipients, differs_remote_items))
}

/// The key of one channel-level entry for the comparison of ADR 0058 §2:
/// the resolved feed GUID and the `itemGuid`, or, when the entry does not
/// resolve, its raw `feedGuid`, `feedUrl` and `itemGuid`.
type CopyEntryKey = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn copy_entry_key(
    conn: &Connection,
    feed_guid: &str,
    feed_url: Option<&str>,
    item_guid: Option<&str>,
) -> Result<CopyEntryKey, DbError> {
    let item_guid = item_guid.map(str::to_string);
    Ok(
        match resolve_listed_feed(conn, feed_guid, feed_url)?.feed_guid() {
            Some(resolved) => (Some(resolved.to_string()), None, None, item_guid),
            None => (
                None,
                Some(feed_guid.to_string()),
                feed_url.map(str::to_string),
                item_guid,
            ),
        },
    )
}

/// True when the resolution of `row` holds: it names the current summary
/// digest, and it names no list digest or the current one (ADR 0058 §4 and
/// §1d). A resolution signed before §1d names no list digest.
#[must_use]
pub fn copy_resolution_holds(row: &FeedCopyRow) -> bool {
    row.resolved_digest
        .as_deref()
        .is_some_and(|digest| digest == row.summary_digest)
        && row
            .resolved_remote_items_digest
            .as_deref()
            .is_none_or(|digest| Some(digest) == row.remote_items_digest.as_deref())
}

/// True when `row` is an open copy of `feed_guid` (ADR 0058 Section 4, plan
/// decision 9): it differs from the current record, and no resolution holds
/// for its current summary and remote items list (ADR 0058 §1d).
/// `differs_tracks`, `differs_recipients`, and `differs_remote_items` come
/// from [`copy_differences`].
#[must_use]
pub fn is_open_copy(
    differs_tracks: bool,
    differs_recipients: bool,
    differs_remote_items: bool,
    row: &FeedCopyRow,
) -> bool {
    let differs = differs_tracks || differs_recipients || differs_remote_items;
    differs && !copy_resolution_holds(row)
}

/// Returns the number of open copies of `feed_guid`, and the newest
/// `first_seen` of an open copy, or `None` when it has none.
///
/// Short-circuits at `(0, None)` when the GUID has no `feed_copies` row, so
/// the common case of a feed with no copy costs one indexed `COUNT(*)`.
/// Otherwise it reads every row and applies [`copy_differences`] and
/// [`is_open_copy`] to each.
///
/// ADR 0058 Section 3.
///
/// # Errors
///
/// Returns [`DbError`] if a query fails.
pub fn open_copy_summary(
    conn: &Connection,
    feed_guid: &str,
) -> Result<(i64, Option<i64>), DbError> {
    if count_feed_copies(conn, feed_guid)? == 0 {
        return Ok((0, None));
    }

    let rows = list_feed_copies(conn, feed_guid)?;
    let mut count = 0i64;
    let mut newest_first_seen: Option<i64> = None;
    for row in &rows {
        let (differs_tracks, differs_recipients, differs_remote_items) =
            copy_differences(conn, feed_guid, row)?;
        if is_open_copy(
            differs_tracks,
            differs_recipients,
            differs_remote_items,
            row,
        ) {
            count += 1;
            newest_first_seen =
                Some(newest_first_seen.map_or(row.first_seen, |seen| seen.max(row.first_seen)));
        }
    }
    Ok((count, newest_first_seen))
}

/// Returns every distinct `feed_guid` that has at least one `feed_copies`
/// row, with the newest `first_seen` of its rows.
///
/// The rows come in descending order of `(newest first_seen, feed_guid)`.
/// The newest `first_seen` of all rows is the upper limit of the newest
/// `first_seen` of an open copy, so a caller can stop the costly comparison
/// of [`open_copy_summary`] early.
///
/// ADR 0058 Section 3.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn list_feed_copy_guids_by_newest(conn: &Connection) -> Result<Vec<(String, i64)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT feed_guid, MAX(first_seen) AS newest FROM feed_copies \
         GROUP BY feed_guid ORDER BY newest DESC, feed_guid DESC",
    )?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

// ── resolve_listed_feed ───────────────────────────────────────────────────────

/// The result of resolving a listed feed reference against the index.
///
/// A `podcast:remoteItem` names a `feedGuid` and, often, a `feedUrl`. The
/// named `feedGuid` can be wrong. ADR 0049 §3 gives the order this type
/// follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListedFeedResolution {
    /// The listed `feedGuid` is the GUID of an indexed feed.
    Guid {
        /// The listed `feedGuid`, unchanged.
        feed_guid: String,
    },
    /// The listed `feedGuid` is not indexed. A URL observation for the listed
    /// `feedUrl` names an indexed GUID.
    FeedUrl {
        /// The GUID that the observation names.
        feed_guid: String,
        /// The time of the observation.
        observed_at: i64,
    },
    /// The listed `feedGuid` is not indexed. No observation for the listed
    /// `feedUrl` names an indexed feed either.
    Unresolved,
}

impl ListedFeedResolution {
    /// Returns the resolved `feed_guid`, or `None` when unresolved.
    #[must_use]
    pub fn feed_guid(&self) -> Option<&str> {
        match self {
            Self::Guid { feed_guid } | Self::FeedUrl { feed_guid, .. } => Some(feed_guid),
            Self::Unresolved => None,
        }
    }

    /// Returns the wire value of this resolution: `"guid"`, `"feed_url"` or
    /// `"unresolved"`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Guid { .. } => "guid",
            Self::FeedUrl { .. } => "feed_url",
            Self::Unresolved => "unresolved",
        }
    }

    /// Returns the time of the URL observation for a `feed_url` resolution.
    /// Returns `None` for the other two kinds.
    #[must_use]
    pub fn observed_at(&self) -> Option<i64> {
        match self {
            Self::FeedUrl { observed_at, .. } => Some(*observed_at),
            Self::Guid { .. } | Self::Unresolved => None,
        }
    }
}

/// Returns whether `feed_guid` names a row in `feeds`.
fn feed_guid_is_indexed(conn: &Connection, feed_guid: &str) -> Result<bool, DbError> {
    conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_guid = ?1)")?
        .query_row(params![feed_guid], |row| row.get(0))
        .map_err(Into::into)
}

/// Returns the `feed_guid` and `created_at` of the indexed feed whose stored
/// `feed_url` equals `url`, or `None` when no feed is stored at that URL.
///
/// The comparison is exact. `feeds.feed_url` carries a `UNIQUE` constraint,
/// so this query matches at most one row.
fn feed_indexed_by_stored_url(
    conn: &Connection,
    url: &str,
) -> Result<Option<(String, i64)>, DbError> {
    conn.prepare_cached("SELECT feed_guid, created_at FROM feeds WHERE feed_url = ?1")?
        .query_row(params![url], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()
        .map_err(Into::into)
}

/// Reads the warnings of the newest content event of a feed (ADR 0129 §5).
///
/// An ingest writes its warnings on each content event. The first query
/// names the content event types that have the feed as their subject. It
/// does not read a different type, for two reasons. A URL observation after
/// a feed event must not hide the warnings of that ingest. A track event has
/// the track GUID as its subject, and a track of a different feed can have
/// the GUID of this feed. The second query reads the track events by their
/// parent feed.
///
/// `+seq` keeps each read on the index of its condition. Without it, the
/// planner can read `events` in `seq` sequence, which reads the full table
/// for a feed with no matching event.
///
/// # Errors
/// Returns an error if the database read fails.
pub(crate) fn newest_feed_warnings(
    conn: &Connection,
    guid: &str,
) -> Result<Option<(Vec<String>, i64)>, DbError> {
    let mut newest: Option<(i64, i64, String)> = None;
    for sql in [
        "SELECT seq, created_at, warnings_json FROM events WHERE subject_guid = ?1 \
         AND +event_type IN ('feed_upserted', 'feed_routes_replaced', \
         'feed_list_value_replaced', 'feed_remote_items_replaced', 'live_events_replaced', \
         'source_contributor_claims_replaced', 'source_entity_ids_replaced', \
         'source_entity_links_replaced', 'source_release_claims_replaced', \
         'source_item_enclosures_replaced', 'source_item_transcripts_replaced', \
         'source_platform_claims_replaced') \
         ORDER BY +seq DESC LIMIT 1",
        "SELECT seq, created_at, warnings_json FROM events WHERE event_type = 'track_upserted' AND json_extract(payload_json, '$.track.feed_guid') = ?1 ORDER BY +seq DESC LIMIT 1",
    ] {
        let row = conn
            .prepare_cached(sql)?
            .query_row([guid], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .optional()?;
        if let Some(row) = row
            && newest.as_ref().is_none_or(|old| row.0 > old.0)
        {
            newest = Some(row);
        }
    }
    newest
        .map(|(_, time, text)| {
            serde_json::from_str(&text)
                .map(|warnings| (warnings, time))
                .map_err(Into::into)
        })
        .transpose()
}

// ── source_gone_answers (ADR 0067 §2) ───────────────────────────────────────

/// A row of `source_gone_answers`: the count of a gone answer from the
/// stored source URL of `feed_guid` (ADR 0067 section 2).
#[derive(Debug, Clone)]
pub struct SourceGoneAnswer {
    pub feed_guid: String,
    pub source_url: String,
    pub first_gone_at: i64,
    pub last_gone_at: i64,
    pub last_status: i64,
    pub kind: String,
}

/// Returns the `feed_guid` of the indexed feed whose stored `feed_url`
/// equals `source_url`, or `None` when no feed is stored at that URL.
///
/// Only the exact stored source URL counts toward a gone-answer report (ADR
/// 0067 section 2, invariant 1).
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn feed_guid_for_source_url(
    conn: &Connection,
    source_url: &str,
) -> Result<Option<String>, DbError> {
    Ok(feed_indexed_by_stored_url(conn, source_url)?.map(|(feed_guid, _created_at)| feed_guid))
}

/// A row of `retired_source_holds` (ADR 0079 section 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetiredSourceHold {
    /// The GUID of the retired record, in lower case.
    pub feed_guid: String,
    /// The source URL of the record at the retire.
    pub source_url: String,
    /// The reason of the `FeedRetired` event.
    pub reason: String,
    /// The time of the retire.
    pub retired_at: i64,
    /// The time of the release, or `None` while the hold is active (ADR 0079
    /// section 3).
    pub released_at: Option<i64>,
}

/// Returns the `retired_source_holds` row of `feed_guid`, or `None` when the
/// GUID has no hold. The GUID is compared in lower case (ADR 0079 section 1).
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_retired_source_hold(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Option<RetiredSourceHold>, DbError> {
    Ok(conn
        .query_row(
            "SELECT feed_guid, source_url, reason, retired_at, released_at \
             FROM retired_source_holds WHERE feed_guid = ?1",
            params![feed_guid.to_lowercase()],
            |row| {
                Ok(RetiredSourceHold {
                    feed_guid: row.get(0)?,
                    source_url: row.get(1)?,
                    reason: row.get(2)?,
                    retired_at: row.get(3)?,
                    released_at: row.get(4)?,
                })
            },
        )
        .optional()?)
}

/// Releases the active hold of `feed_guid`: sets `released_at` and keeps the
/// row. The GUID is compared in lower case. Returns `true` when an active hold
/// changed, and `false` when the GUID has no row or its hold is already
/// released (ADR 0079 section 3).
///
/// # Errors
///
/// Returns [`DbError`] if the update fails.
pub fn release_retired_source_hold(
    conn: &Connection,
    feed_guid: &str,
    released_at: i64,
) -> Result<bool, DbError> {
    let changed = conn.execute(
        "UPDATE retired_source_holds SET released_at = ?2 \
         WHERE feed_guid = lower(?1) AND released_at IS NULL",
        params![feed_guid, released_at],
    )?;
    Ok(changed > 0)
}

/// The reasons of a retire that frees a GUID with no block (ADR 0079 section 1).
const HOLD_RETIRE_REASONS: [&str; 4] = [
    "podcast_block",
    "source_gone",
    "source_refused",
    "admin retired via API",
];

/// Writes a hold for each GUID that a retire with no block freed before the
/// hold existed (ADR 0079 section 4).
///
/// For each GUID, the last `feed_retired` event gives the reason and the time.
/// The held URL is `feed.feed_url` of the last `feed_upserted` event of the
/// GUID before that retire. A GUID gets no hold when it has a record, a GUID
/// block or a hold row, or when its reason is not in the list of section 1 of
/// ADR 0079. A released hold keeps its row, so a released GUID gets no new hold
/// (ADR 0079 section 3). A GUID with no earlier `feed_upserted` event gets no hold, and
/// the function logs a warning. A second call writes no row. The primary calls
/// this function at start. A community node does not.
///
/// Returns the number of holds written.
///
/// # Errors
///
/// Returns [`DbError`] if a query fails, or if the payload of a retire or of a
/// `feed_upserted` event does not parse. In that case the transaction writes
/// nothing.
pub fn fill_retired_source_holds(conn: &mut Connection) -> Result<usize, DbError> {
    #[derive(serde::Deserialize)]
    struct UpsertedFeed {
        feed_url: String,
    }
    #[derive(serde::Deserialize)]
    struct UpsertedPayload {
        feed: UpsertedFeed,
    }

    let started = std::time::Instant::now();
    let tx = conn.transaction()?;
    let retires: Vec<(String, i64, i64, String)> = {
        let mut stmt = tx.prepare(
            "SELECT e.subject_guid, e.seq, e.created_at, e.payload_json FROM events e \
             WHERE e.event_type = 'feed_retired' \
               AND e.seq = (SELECT MAX(r.seq) FROM events r \
                            WHERE r.event_type = 'feed_retired' \
                              AND r.subject_guid = e.subject_guid) \
             ORDER BY e.seq",
        )?;
        stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?
    };

    let mut written = 0_usize;
    for (guid, retire_seq, retired_at, payload_json) in retires {
        let reason =
            serde_json::from_str::<crate::event::FeedRetiredPayload>(&payload_json)?.reason;
        let Some(reason) = reason.filter(|r| HOLD_RETIRE_REASONS.contains(&r.as_str())) else {
            continue;
        };
        let lower = guid.to_lowercase();
        let blocked_or_present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM feeds WHERE feed_guid IN (?1, ?2)) \
                 OR EXISTS(SELECT 1 FROM feed_blocks WHERE kind = 'guid' AND value = ?2) \
                 OR EXISTS(SELECT 1 FROM retired_source_holds WHERE feed_guid = ?2)",
            params![guid, lower],
            |row| row.get(0),
        )?;
        if blocked_or_present {
            continue;
        }
        let upserted: Option<String> = tx
            .query_row(
                "SELECT payload_json FROM events \
                 WHERE event_type = 'feed_upserted' AND subject_guid = ?1 AND seq < ?2 \
                 ORDER BY seq DESC LIMIT 1",
                params![guid, retire_seq],
                |row| row.get(0),
            )
            .optional()?;
        let Some(upserted) = upserted else {
            tracing::warn!(
                feed_guid = %guid,
                "ADR 0079 §4: a retire has no earlier feed_upserted event, so the GUID gets no hold"
            );
            continue;
        };
        let source_url = serde_json::from_str::<UpsertedPayload>(&upserted)?
            .feed
            .feed_url;
        written += tx.execute(
            "INSERT OR IGNORE INTO retired_source_holds \
             (feed_guid, source_url, reason, retired_at) VALUES (?1, ?2, ?3, ?4)",
            params![lower, source_url, reason, retired_at],
        )?;
    }
    tx.commit()?;
    tracing::info!(
        written,
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "ADR 0079 §4: filled the holds of earlier retires"
    );
    Ok(written)
}

/// Returns the `source_gone_answers` row of `feed_guid`, or `None` when the
/// primary has not yet counted a gone answer for it.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_source_gone_answer(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Option<SourceGoneAnswer>, DbError> {
    conn.query_row(
        "SELECT feed_guid, source_url, first_gone_at, last_gone_at, last_status, kind \
         FROM source_gone_answers WHERE feed_guid = ?1",
        params![feed_guid],
        |row| {
            Ok(SourceGoneAnswer {
                feed_guid: row.get(0)?,
                source_url: row.get(1)?,
                first_gone_at: row.get(2)?,
                last_gone_at: row.get(3)?,
                last_status: row.get(4)?,
                kind: row.get(5)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// Records a counted gone answer for `feed_guid` (ADR 0067 section 2).
///
/// Writes a new row with `first_gone_at` and `last_gone_at` both set to
/// `now` when the record has no row yet. Otherwise updates `last_gone_at`
/// and `last_status` of the existing row; `first_gone_at` never changes once
/// written.
///
/// # Errors
///
/// Returns [`DbError`] if the statement fails.
pub fn record_source_gone_answer(
    conn: &Connection,
    feed_guid: &str,
    source_url: &str,
    now: i64,
    status: u16,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO source_gone_answers \
         (feed_guid, source_url, first_gone_at, last_gone_at, last_status, kind) \
         VALUES (?1, ?2, ?3, ?3, ?4, 'gone') \
         ON CONFLICT(feed_guid) DO UPDATE SET \
           first_gone_at = CASE WHEN kind != 'gone' THEN excluded.first_gone_at ELSE first_gone_at END, \
           kind = 'gone', \
           last_gone_at = excluded.last_gone_at, \
           last_status  = excluded.last_status",
        params![feed_guid, source_url, now, i64::from(status)],
    )?;
    Ok(())
}

/// Records a counted refusal of the held source URL (ADR 0110 section 10).
///
/// Keeps the first refusal time until an accepted body clears the row.
///
/// # Errors
///
/// Returns [`DbError`] if the statement fails.
pub fn record_source_refusal(
    conn: &Connection,
    feed_guid: &str,
    source_url: &str,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO source_gone_answers \
         (feed_guid, source_url, first_gone_at, last_gone_at, last_status, kind) \
         VALUES (?1, ?2, ?3, ?3, 0, 'refused') \
         ON CONFLICT(feed_guid) DO UPDATE SET \
           first_gone_at = CASE WHEN kind != 'refused' THEN excluded.first_gone_at ELSE first_gone_at END, \
           kind = 'refused', \
           source_url = excluded.source_url, \
           last_gone_at = excluded.last_gone_at",
        params![feed_guid, source_url, now],
    )?;
    Ok(())
}

/// Deletes the local answer timer for `feed_guid` (ADR 0067 section 2, ADR 0110 section 10.3).
///
/// # Errors
///
/// Returns [`DbError`] if the statement fails.
pub fn delete_source_answer(conn: &Connection, feed_guid: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM source_gone_answers WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    Ok(())
}

/// Resolves a listed feed reference to an indexed `feed_guid`, in the order
/// ADR 0049 §3 gives:
///
/// 1. `listed_feed_guid` is the GUID of an indexed feed:
///    [`ListedFeedResolution::Guid`].
/// 2. A URL observation for `listed_feed_url` names an indexed feed:
///    [`ListedFeedResolution::FeedUrl`], with the observation's `observed_at`.
/// 3. An indexed feed has `feeds.feed_url` equal to `listed_feed_url`:
///    [`ListedFeedResolution::FeedUrl`], with `observed_at` set to that
///    feed's `created_at`.
/// 4. None of the above: [`ListedFeedResolution::Unresolved`].
///
/// Step 3 exists for a new community node. Migration 0036 copied each stored
/// `feeds.feed_url` into `feed_url_observations` on the node that ran it, but
/// that copy is not an event. A new node never replays it, so without step 3
/// a new node would resolve a link that the primary node resolves.
///
/// This function never parses a URL. It never compares URL parts. It never
/// guesses. It only follows a `feedGuid` match, a stored observation, or a
/// stored `feed_url`.
///
/// # Errors
///
/// Returns [`DbError`] if a query fails.
pub fn resolve_listed_feed(
    conn: &Connection,
    listed_feed_guid: &str,
    listed_feed_url: Option<&str>,
) -> Result<ListedFeedResolution, DbError> {
    if feed_guid_is_indexed(conn, listed_feed_guid)? {
        return Ok(ListedFeedResolution::Guid {
            feed_guid: listed_feed_guid.to_string(),
        });
    }

    if let Some(url) = listed_feed_url {
        if let Some(observation) = get_feed_url_observation(conn, url)?
            && feed_guid_is_indexed(conn, &observation.feed_guid)?
        {
            return Ok(ListedFeedResolution::FeedUrl {
                feed_guid: observation.feed_guid,
                observed_at: observation.observed_at,
            });
        }

        if let Some((feed_guid, created_at)) = feed_indexed_by_stored_url(conn, url)? {
            return Ok(ListedFeedResolution::FeedUrl {
                feed_guid,
                observed_at: created_at,
            });
        }
    }

    Ok(ListedFeedResolution::Unresolved)
}

/// Gives the result of [`resolve_listed_feed`] when the caller already read the
/// feed `known_feed_guid` from the index.
///
/// Step 1 for that GUID needs no read, because the feed is indexed. Each other
/// GUID goes through [`resolve_listed_feed`].
///
/// # Errors
///
/// Returns [`DbError`] if a query fails.
pub fn resolve_listed_feed_with_known(
    conn: &Connection,
    known_feed_guid: &str,
    listed_feed_guid: &str,
    listed_feed_url: Option<&str>,
) -> Result<ListedFeedResolution, DbError> {
    if listed_feed_guid == known_feed_guid {
        return Ok(ListedFeedResolution::Guid {
            feed_guid: known_feed_guid.to_string(),
        });
    }
    resolve_listed_feed(conn, listed_feed_guid, listed_feed_url)
}

// ── publisher album release artists (ADR 0049 §7) ──────────────────────────

/// A remote item that can name a feed
#[derive(Debug)]
pub(crate) struct ListedFeedCandidate {
    pub feed_guid: String,
    pub track_guid: Option<String>,
    pub position: i64,
    pub medium: Option<String>,
    pub remote_feed_guid: String,
    pub remote_feed_url: Option<String>,
    pub rel: Option<String>,
    pub source: String,
}

/// Finds candidate items by GUID and by observed or stored URL
///
/// # Errors
/// Returns an error if the database read fails.
pub(crate) fn listed_feed_candidates(
    conn: &Connection,
    feed_guid: &str,
    include_tracks: bool,
) -> Result<Vec<ListedFeedCandidate>, DbError> {
    let mut items = std::collections::BTreeMap::new();
    let tables = if include_tracks {
        &[
            ("feed_remote_items_raw", "NULL"),
            ("track_remote_items_raw", "track_guid"),
        ][..]
    } else {
        &[("feed_remote_items_raw", "NULL")][..]
    };
    for &(table, track) in tables {
        for condition in [
            "remote_feed_guid = ?1",
            "remote_feed_url IN (SELECT url FROM feed_url_observations WHERE feed_guid = ?1 \
             UNION SELECT feed_url FROM feeds WHERE feed_guid = ?1)",
        ] {
            let sql = format!(
                "SELECT feed_guid, {track}, position, medium, remote_feed_guid, remote_feed_url, rel, source \
                 FROM {table} WHERE feed_guid IS NOT NULL AND {condition}"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map([feed_guid], |row| {
                Ok(ListedFeedCandidate {
                    feed_guid: row.get(0)?,
                    track_guid: row.get(1)?,
                    position: row.get(2)?,
                    medium: row.get(3)?,
                    remote_feed_guid: row.get(4)?,
                    remote_feed_url: row.get(5)?,
                    rel: row.get(6)?,
                    source: row.get(7)?,
                })
            })?;
            for row in rows {
                let item = row?;
                items.insert(
                    (
                        item.feed_guid.clone(),
                        item.track_guid.clone(),
                        item.position,
                    ),
                    item,
                );
            }
        }
    }
    Ok(items.into_values().collect())
}

/// Gives the time of the newest remote items event, or the feed creation
/// time (ADR 0129 §4).
///
/// The subject of a track event is the track GUID, and two feeds can hold
/// one track GUID. Thus the payload must name `feed`. An event that names no
/// feed is from before the payload had that field, and it is accepted. The
/// `+` keeps the read on `idx_events_subject`.
///
/// # Errors
/// Returns an error if the database read fails.
pub(crate) fn remote_items_seen_at(
    conn: &Connection,
    feed: &Feed,
    track_guid: Option<&str>,
) -> Result<i64, DbError> {
    let (subject, event_type) = track_guid.map_or(
        (feed.feed_guid.as_str(), "feed_remote_items_replaced"),
        |track| (track, "track_remote_items_replaced"),
    );
    let latest: Option<i64> = conn
        .prepare_cached(
            "SELECT created_at FROM events WHERE subject_guid = ?1 AND +event_type = ?2 \
             AND COALESCE(json_extract(payload_json, '$.feed_guid'), ?3) = ?3 \
             ORDER BY +seq DESC LIMIT 1",
        )?
        .query_row(params![subject, event_type, feed.feed_guid], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(latest.unwrap_or(feed.created_at))
}

/// One album's `release_artist`, given by [`get_publisher_album_release_artists`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublisherAlbumArtist {
    /// The `feed_guid` of the album.
    pub feed_guid: String,
    /// The album's stored `release_artist`.
    pub release_artist: String,
}

/// Returns the `release_artist` of each album of publisher feed
/// `publisher_feed_guid`, for the derived artist count of ADR 0049 §7.
///
/// An album is a music feed with a publisher link that [`resolve_listed_feed`]
/// resolves to `publisher_feed_guid`. A publisher link is a remote item with
/// `medium = "publisher"` and `source = "podcast_publisher"` (ADR 0069 §1a). This function
/// finds a candidate album in two steps, then confirms each one with
/// [`resolve_listed_feed`] so the result agrees with the `publisher` view:
///
/// 1. The GUID step. A remote item whose declared `remote_feed_guid` equals
///    `publisher_feed_guid`. This query uses `idx_feed_remote_items_guid`.
/// 2. The URL step. The URLs that name `publisher_feed_guid`: the observed
///    URLs, read with `idx_feed_url_observations_guid`, plus the feed's own
///    stored `feeds.feed_url` (task 004b, so a node with no observation still
///    finds the match), deduplicated. Each is matched against
///    `remote_feed_url` through `idx_feed_remote_items_url`.
///
/// Only an album with `release_artist_source = "itunes_author"` is included.
/// A candidate that the GUID step and the URL step both name is included
/// once. The order of the result is not defined; sort it before use.
///
/// # Errors
///
/// Returns [`DbError`] if a query fails.
pub fn get_publisher_album_release_artists(
    conn: &Connection,
    publisher_feed_guid: &str,
) -> Result<Vec<PublisherAlbumArtist>, DbError> {
    let mut candidate_feed_guids: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    for item in listed_feed_candidates(conn, publisher_feed_guid, false)? {
        if item.medium.as_deref() == Some("publisher")
            && item.source == "podcast_publisher"
            && resolve_listed_feed(
                conn,
                &item.remote_feed_guid,
                item.remote_feed_url.as_deref(),
            )?
            .feed_guid()
                == Some(publisher_feed_guid)
        {
            candidate_feed_guids.insert(item.feed_guid);
        }
    }

    let mut albums = Vec::new();
    for feed_guid in candidate_feed_guids {
        let Some(feed) = get_feed(conn, &feed_guid)? else {
            continue;
        };
        if feed.release_artist_source.as_deref() != Some("itunes_author") {
            continue;
        }
        if let Some(release_artist) = feed.release_artist {
            albums.push(PublisherAlbumArtist {
                feed_guid: feed.feed_guid,
                release_artist,
            });
        }
    }

    Ok(albums)
}

// ── named feed filter (ADR 0076 §2) ─────────────────────────────────────────

/// Returns the `feed_guid` of each feed with a remote item that names
/// `named_feed_guid`: `medium = "publisher"`, `source = "podcast_publisher"`
/// (ADR 0069 §1a), and a resolution equal to `named_feed_guid`.
///
/// The resolution follows [`resolve_listed_feed`], the function that builds
/// a `music_to_publisher` row of the `publisher` view. This result thus
/// agrees with the `named_feeds` entries of ADR 0071 §3. When the node holds
/// no feed for `named_feed_guid`, a declared `remote_feed_guid` equal to it
/// also matches: that is the `publisher_feed_guid` a `named_feeds` entry
/// gives for a feed the node does not hold (ADR 0076 §1, the row "The node
/// does not hold the named feed").
///
/// This mirrors the two-step search of
/// [`get_publisher_album_release_artists`]: the GUID step, then the URL step
/// over the URLs observed for `named_feed_guid`, each confirmed with
/// [`resolve_listed_feed`]. A feed that the GUID step names, and that the
/// URL step also names, counts one time. The order of the result is not
/// defined. Sort it before use.
///
/// # Errors
///
/// Returns [`DbError`] if a query fails.
pub fn get_feeds_naming_feed(
    conn: &Connection,
    named_feed_guid: &str,
) -> Result<Vec<String>, DbError> {
    let mut matched_feed_guids: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    // GUID step: SEARCH feed_remote_items_raw USING INDEX
    // idx_feed_remote_items_guid (remote_feed_guid=?).
    let mut guid_stmt = conn.prepare(
        "SELECT feed_guid, remote_feed_guid, remote_feed_url \
         FROM feed_remote_items_raw \
         WHERE medium = 'publisher' AND source = 'podcast_publisher' \
           AND remote_feed_guid = ?1",
    )?;
    let guid_candidates = guid_stmt.query_map(params![named_feed_guid], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;
    for candidate in guid_candidates {
        let (feed_guid, remote_feed_guid, remote_feed_url) = candidate?;
        let resolution = resolve_listed_feed(conn, &remote_feed_guid, remote_feed_url.as_deref())?;
        // Resolved to `named_feed_guid`, or not held at all: either way the
        // `publisher` view names `named_feed_guid` (ADR 0076 §1). Resolved
        // to a different held feed: that feed is named, not this one.
        let names_it = resolution
            .feed_guid()
            .is_none_or(|resolved| resolved == named_feed_guid);
        if names_it {
            matched_feed_guids.insert(feed_guid);
        }
    }

    // URL step: only when the node holds `named_feed_guid`. A feed the node
    // does not hold has no observed URL to search, and the GUID step above
    // already keeps a declared GUID that matches it literally.
    if let Some(feed) = get_feed(conn, named_feed_guid)? {
        let mut observed_urls: std::collections::HashSet<String> = {
            let mut stmt =
                conn.prepare("SELECT url FROM feed_url_observations WHERE feed_guid = ?1")?;
            stmt.query_map(params![named_feed_guid], |row| row.get(0))?
                .collect::<Result<_, _>>()?
        };
        observed_urls.insert(feed.feed_url);

        for url in &observed_urls {
            let mut url_stmt = conn.prepare(
                "SELECT feed_guid, remote_feed_guid, remote_feed_url \
                 FROM feed_remote_items_raw \
                 WHERE medium = 'publisher' AND source = 'podcast_publisher' \
                   AND remote_feed_url = ?1",
            )?;
            let url_candidates = url_stmt.query_map(params![url], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            for candidate in url_candidates {
                let (feed_guid, remote_feed_guid, remote_feed_url) = candidate?;
                let resolution =
                    resolve_listed_feed(conn, &remote_feed_guid, remote_feed_url.as_deref())?;
                if resolution.feed_guid() == Some(named_feed_guid) {
                    matched_feed_guids.insert(feed_guid);
                }
            }
        }
    }

    Ok(matched_feed_guids.into_iter().collect())
}

// ── publisher link statistics (ADR 0049 §8) ─────────────────────────────────

/// The counts [`get_publisher_link_stats`] returns, one per resolution kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublisherLinkStats {
    /// The number of listed publisher links. The sum of the three fields
    /// below.
    pub listed_links: i64,
    /// The number resolved by [`ListedFeedResolution::Guid`].
    pub resolved_by_guid: i64,
    /// The number resolved by [`ListedFeedResolution::FeedUrl`].
    pub resolved_by_feed_url: i64,
    /// The number that resolved to neither: [`ListedFeedResolution::Unresolved`].
    pub unresolved: i64,
}

/// Returns the resolution counts of the listed publisher links of one path,
/// for `GET /v1/publisher-links/stats` (ADR 0049 §8, ADR 0110 §7.6).
///
/// A listed link is a `feed_remote_items_raw` row of a feed with
/// `raw_medium = "publisher"`. The comparison is case-insensitive, in SQL,
/// the way [`crate::medium::is_publisher`] compares it in Rust. The link counts
/// only when its target feed is held and is in `group`, so `unresolved` is
/// always zero. The `medium` attribute of the item does not select it
/// (§7.4). The group comes from [`listed_feed_group`].
///
/// # Errors
///
/// Returns [`DbError`] if a query fails.
pub fn get_publisher_link_stats(
    conn: &Connection,
    group: stophammer_parser::medium_group::MediumGroup,
) -> Result<PublisherLinkStats, DbError> {
    let sql = format!(
        "SELECT COUNT(*), \
                COALESCE(SUM(EXISTS(SELECT 1 FROM feeds t WHERE t.feed_guid = r.remote_feed_guid)), 0) \
         FROM feed_remote_items_raw r \
         JOIN feeds f ON f.feed_guid = r.feed_guid \
         WHERE lower(f.raw_medium) = 'publisher' AND {} = ?1",
        listed_feed_group("r")
    );
    let (listed_links, resolved_by_guid): (i64, i64) = conn
        .prepare_cached(&sql)?
        .query_row(params![group.name()], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(PublisherLinkStats {
        listed_links,
        resolved_by_guid,
        resolved_by_feed_url: listed_links - resolved_by_guid,
        unresolved: 0,
    })
}

// ── get_events_since ──────────────────────────────────────────────────────────

/// Returns up to `limit` events with `seq > after_seq`, ordered ascending.
///
/// # Errors
///
/// Returns [`DbError`] if a SQL query fails or event JSON cannot be deserialised.
pub fn get_events_since(
    conn: &Connection,
    after_seq: i64,
    limit: i64,
) -> Result<Vec<Event>, DbError> {
    // Issue-NEGATIVE-LIMIT — 2026-03-15
    let safe_limit = limit.max(1);
    let mut stmt = conn.prepare(
        "SELECT event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at, warnings_json \
         FROM events WHERE seq > ?1 ORDER BY seq ASC LIMIT ?2",
    )?;

    let rows = stmt.query_map(params![after_seq, safe_limit], |row| {
        Ok((
            row.get::<_, String>(0)?, // event_id
            row.get::<_, String>(1)?, // event_type string
            row.get::<_, String>(2)?, // payload_json
            row.get::<_, String>(3)?, // subject_guid
            row.get::<_, String>(4)?, // signed_by
            row.get::<_, String>(5)?, // signature
            row.get::<_, i64>(6)?,    // seq
            row.get::<_, i64>(7)?,    // created_at
            row.get::<_, String>(8)?, // warnings_json
        ))
    })?;

    let mut events = Vec::new();
    for row in rows {
        let (
            event_id,
            et_str,
            payload_json,
            subject_guid,
            signed_by,
            signature,
            seq,
            created_at,
            warnings_json,
        ) = row?;

        let et_quoted = format!("\"{et_str}\"");
        let event_type: EventType = serde_json::from_str(&et_quoted)?;

        let tagged = format!(r#"{{"type":"{et_str}","data":{payload_json}}}"#);
        let payload: EventPayload = serde_json::from_str(&tagged)?;
        let warnings: Vec<String> = serde_json::from_str(&warnings_json)?;

        events.push(Event {
            event_id,
            event_type,
            payload,
            payload_json: payload_json.clone(),
            subject_guid,
            signed_by,
            signature,
            seq,
            created_at,
            warnings,
        });
    }

    Ok(events)
}

// ── get_route_history_events_for_feed ───────────────────────────────────────

/// Returns the events that can carry a route-history entry for `feed_guid`,
/// in `seq` ascending order (ADR 0053 Section 4).
///
/// Reads `feed_routes_replaced` and `routes_replaced` events whose payload
/// names `feed_guid`, and `track_upserted` events whose track belongs to
/// `feed_guid`. `feed_routes_replaced` is matched through the indexed
/// `subject_guid` column, which the event carries as its feed GUID. The
/// other two are matched with `json_extract` on `payload_json`, because
/// their `subject_guid` does not name the feed.
///
/// Parses each payload the way `apply.rs` does: re-tags `payload_json` with
/// `event_type` and deserializes the result as `EventPayload`.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails or an event payload cannot be
/// deserialised.
/// The route history read of one feed. The two `json_extract` expressions
/// must stay the same as in migration 0048, or `SQLite` stops using its
/// indexes and parses the payload of each event again.
const ROUTE_HISTORY_EVENTS_SQL: &str = "SELECT event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at, warnings_json \
     FROM events \
     WHERE (event_type = 'feed_routes_replaced' AND subject_guid = ?1) \
        OR (event_type = 'routes_replaced' AND json_extract(payload_json, '$.feed_guid') = ?1) \
        OR (event_type = 'track_upserted' AND json_extract(payload_json, '$.track.feed_guid') = ?1) \
     ORDER BY seq ASC";

pub fn get_route_history_events_for_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Vec<Event>, DbError> {
    let mut stmt = conn.prepare(ROUTE_HISTORY_EVENTS_SQL)?;

    let rows = stmt.query_map(params![feed_guid], |row| {
        Ok((
            row.get::<_, String>(0)?, // event_id
            row.get::<_, String>(1)?, // event_type string
            row.get::<_, String>(2)?, // payload_json
            row.get::<_, String>(3)?, // subject_guid
            row.get::<_, String>(4)?, // signed_by
            row.get::<_, String>(5)?, // signature
            row.get::<_, i64>(6)?,    // seq
            row.get::<_, i64>(7)?,    // created_at
            row.get::<_, String>(8)?, // warnings_json
        ))
    })?;

    let mut events = Vec::new();
    for row in rows {
        let (
            event_id,
            et_str,
            payload_json,
            subject_guid,
            signed_by,
            signature,
            seq,
            created_at,
            warnings_json,
        ) = row?;

        let et_quoted = format!("\"{et_str}\"");
        let event_type: EventType = serde_json::from_str(&et_quoted)?;

        let tagged = format!(r#"{{"type":"{et_str}","data":{payload_json}}}"#);
        let payload: EventPayload = serde_json::from_str(&tagged)?;
        let warnings: Vec<String> = serde_json::from_str(&warnings_json)?;

        events.push(Event {
            event_id,
            event_type,
            payload,
            subject_guid,
            signed_by,
            signature,
            seq,
            created_at,
            warnings,
            payload_json,
        });
    }

    Ok(events)
}

// ── get_event_refs_since ──────────────────────────────────────────────────────

// Finding-5 reconcile pagination — 2026-03-13
/// Returns lightweight `(event_id, seq)` references for events with `seq >= since_seq`,
/// bounded by `limit` to prevent unbounded memory usage.
///
/// Returns a tuple of `(refs, truncated)` where `truncated` is `true` when
/// more rows exist beyond the limit.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_event_refs_since(
    conn: &Connection,
    since_seq: i64,
    limit: i64,
) -> Result<(Vec<crate::sync::EventRef>, bool), DbError> {
    // Issue-NEGATIVE-LIMIT — 2026-03-15
    let limit = limit.max(1);
    // Fetch limit + 1 to detect truncation without a separate COUNT query.
    let fetch_limit = limit.saturating_add(1);
    let mut stmt =
        conn.prepare("SELECT event_id, seq FROM events WHERE seq >= ?1 ORDER BY seq ASC LIMIT ?2")?;

    let rows = stmt.query_map(params![since_seq, fetch_limit], |row| {
        Ok(crate::sync::EventRef {
            event_id: row.get(0)?,
            seq: row.get(1)?,
        })
    })?;

    let mut refs = Vec::new();
    for row in rows {
        refs.push(row?);
    }

    let truncated = i64::try_from(refs.len()).unwrap_or(i64::MAX) > limit;
    if truncated {
        refs.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    }

    Ok((refs, truncated))
}

// ── upsert_node_sync_state ────────────────────────────────────────────────────

/// Records or updates the last-seen sequence number for a peer node.
///
/// The cursor is monotonic: the stored `last_seq` can only increase.
/// `MAX(last_seq, excluded.last_seq)` prevents regression when events
/// are applied out of order (e.g. seq=15 then seq=10).
///
/// # Errors
///
/// Returns [`DbError`] if the SQL upsert fails.
// Issue-CURSOR-MONOTONIC — 2026-03-14
pub fn upsert_node_sync_state(
    conn: &Connection,
    node_pubkey: &str,
    last_seq: i64,
    last_seen_at: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO node_sync_state (node_pubkey, last_seq, last_seen_at) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(node_pubkey) DO UPDATE SET \
           last_seq     = MAX(last_seq, excluded.last_seq), \
           last_seen_at = excluded.last_seen_at",
        params![node_pubkey, last_seq, last_seen_at],
    )?;
    Ok(())
}

// ── peer_nodes ────────────────────────────────────────────────────────────────

/// Maximum consecutive push failures before a peer is considered unhealthy.
/// Used for both startup reload and runtime eviction.
// Issue-PEER-THRESHOLD — 2026-03-16
pub const MAX_PEER_FAILURES: i64 = 10;

/// A peer node registered for push fan-out.
#[derive(Debug)]
pub struct PeerNode {
    pub node_pubkey: String,
    pub node_url: String,
    pub discovered_at: i64,
    pub last_push_at: Option<i64>,
    pub consecutive_failures: i64,
}

/// Gives the push cache of the primary at start: the push URL of each peer
/// with fewer than `MAX_PEER_FAILURES` consecutive failures, by its public
/// key (ADR 0016).
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn push_subscribers_at_start(
    conn: &Connection,
) -> Result<std::collections::HashMap<String, String>, DbError> {
    Ok(get_push_peers(conn)?
        .into_iter()
        .map(|peer| (peer.node_pubkey, peer.node_url))
        .collect())
}

/// Returns all peers with `consecutive_failures < MAX_PEER_FAILURES`.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
// Issue-PEER-THRESHOLD — 2026-03-16
pub fn get_push_peers(conn: &Connection) -> Result<Vec<PeerNode>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT node_pubkey, node_url, discovered_at, last_push_at, consecutive_failures \
         FROM peer_nodes WHERE consecutive_failures < ?1",
    )?;

    let rows = stmt.query_map(rusqlite::params![MAX_PEER_FAILURES], |row| {
        Ok(PeerNode {
            node_pubkey: row.get(0)?,
            node_url: row.get(1)?,
            discovered_at: row.get(2)?,
            last_push_at: row.get(3)?,
            consecutive_failures: row.get(4)?,
        })
    })?;

    let mut peers = Vec::new();
    for row in rows {
        peers.push(row?);
    }
    Ok(peers)
}

/// Upserts a peer node record.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL upsert fails.
pub fn upsert_peer_node(
    conn: &Connection,
    node_pubkey: &str,
    node_url: &str,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO peer_nodes (node_pubkey, node_url, discovered_at) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(node_pubkey) DO UPDATE SET node_url = excluded.node_url",
        rusqlite::params![node_pubkey, node_url, now],
    )?;
    Ok(())
}

/// Records a successful push delivery.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL update fails.
pub fn record_push_success(conn: &Connection, node_pubkey: &str, now: i64) -> Result<(), DbError> {
    conn.execute(
        "UPDATE peer_nodes SET last_push_at = ?1, consecutive_failures = 0 \
         WHERE node_pubkey = ?2",
        rusqlite::params![now, node_pubkey],
    )?;
    Ok(())
}

/// Increments `consecutive_failures` by 1 for the given peer.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL update fails.
pub fn increment_peer_failures(conn: &Connection, node_pubkey: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE peer_nodes SET consecutive_failures = consecutive_failures + 1 \
         WHERE node_pubkey = ?1",
        rusqlite::params![node_pubkey],
    )?;
    Ok(())
}

/// Resets `consecutive_failures` to 0 for the given peer.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL update fails.
pub fn reset_peer_failures(conn: &Connection, node_pubkey: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE peer_nodes SET consecutive_failures = 0 WHERE node_pubkey = ?1",
        rusqlite::params![node_pubkey],
    )?;
    Ok(())
}

/// Inserts a single event row using `INSERT OR IGNORE`.
///
/// Returns `Some(seq)` if the event was newly inserted, or `None` if a row
/// with the same `event_id` already existed (idempotent community-side apply).
///
/// # Errors
///
/// Returns [`DbError`] if the SQL insert or JSON serialisation fails.
#[expect(
    clippy::too_many_arguments,
    reason = "all fields are required for a complete event row"
)]
pub fn insert_event_idempotent(
    conn: &Connection,
    event_id: &str,
    event_type: &crate::event::EventType,
    payload_json: &str,
    subject_guid: &str,
    signed_by: &str,
    signature: &str,
    created_at: i64,
    warnings: &[String],
) -> Result<Option<i64>, DbError> {
    // Issue-3 RETURNING seq — 2026-03-13
    let et_str = event_type_str(event_type)?;
    let warnings_json = serde_json::to_string(warnings)?;

    let sql = "INSERT OR IGNORE INTO events \
        (event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at, warnings_json) \
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT COALESCE(MAX(seq),0)+1 FROM events), ?7, ?8) \
        RETURNING seq";

    let seq: Option<i64> = conn
        .query_row(
            sql,
            rusqlite::params![
                event_id,
                et_str,
                payload_json,
                subject_guid,
                signed_by,
                signature,
                created_at,
                warnings_json
            ],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;

    Ok(seq)
}

// ── get_node_sync_cursor ──────────────────────────────────────────────────────

/// Returns the `last_seq` cursor stored for `node_pubkey`, or `0` if none exists.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_node_sync_cursor(conn: &Connection, node_pubkey: &str) -> Result<i64, DbError> {
    let seq: Option<i64> = conn
        .query_row(
            "SELECT last_seq FROM node_sync_state WHERE node_pubkey = ?1",
            params![node_pubkey],
            |row| row.get(0),
        )
        .optional()?;
    Ok(seq.unwrap_or(0))
}

// ── Tags ─────────────────────────────────────────────────────────────────────

// ── Relationships ────────────────────────────────────────────────────────────

// ── get_existing_feed ─────────────────────────────────────────────────────────

/// Looks up the feed row whose `feed_url` matches, returning `None` if absent.
///
/// # Errors
///
/// Returns [`DbError`] if the SQL query fails.
pub fn get_existing_feed(conn: &Connection, feed_url: &str) -> Result<Option<Feed>, DbError> {
    let result = conn.query_row(
        "SELECT feed_guid, feed_url, title, title_lower, description, image_url, \
         publisher, language, explicit, itunes_type, release_artist, release_artist_sort, release_date, \
         release_kind, episode_count, newest_item_at, oldest_item_at, created_at, updated_at, raw_medium, \
         last_build_date, release_artist_source \
         FROM feeds WHERE feed_url = ?1",
        params![feed_url],
        |row| {
            let explicit_i: i64 = row.get(8)?;
            Ok(Feed {
                feed_guid:        row.get(0)?,
                feed_url:         row.get(1)?,
                title:            row.get(2)?,
                title_lower:      row.get(3)?,
                description:      row.get(4)?,
                image_url:        row.get(5)?,
                publisher:        row.get(6)?,
                language:         row.get(7)?,
                explicit:         explicit_i != 0,
                itunes_type:      row.get(9)?,
                release_artist:   row.get(10)?,
                release_artist_sort: row.get(11)?,
                release_date:     row.get(12)?,
                release_kind:     row.get(13)?,
                episode_count:    row.get(14)?,
                newest_item_at:   row.get(15)?,
                oldest_item_at:   row.get(16)?,
                created_at:       row.get(17)?,
                updated_at:       row.get(18)?,
                raw_medium:       row.get(19)?,
                last_build_date:  row.get(20)?,
                release_artist_source: row.get(21)?,
            })
        },
    ).optional()?;

    Ok(result)
}

// ── classify_submission (ADR 0051 §2) ───────────────────────────────────────

/// The case of ADR 0051 section 2 for one submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmissionClass {
    /// `source_url` or `canonical_url` is the source URL of a record with a
    /// different GUID, and the case is not `GuidChange`.
    RecordConflict,
    /// `source_url` is the source URL of a record with a different GUID, no
    /// other record holds `canonical_url`, and no record has the declared
    /// GUID (ADR 0106 §8 step 3).
    GuidChange {
        /// The GUID of the record that holds `source_url`.
        held_guid: String,
    },
    /// The record with the declared GUID has `source_url` or `canonical_url`
    /// as its source URL.
    Update,
    /// A record has the declared GUID, and its source URL is a different URL.
    Mirror {
        /// The stored `feed_url` of the record with the declared GUID.
        source_url: String,
    },
    /// No record has the declared GUID.
    NewFeed,
}

/// Gives the case of ADR 0051 section 2 for one submission.
///
/// `feed_guid` is the declared GUID of the submission. `source_url` and
/// `canonical_url` are the two URLs the crawler reports for it. The function
/// applies the five cases of ADR 0051 section 2 in order and returns the
/// first case that matches: `RecordConflict`, `GuidChange`, `Update`,
/// `Mirror`, then `NewFeed`.
///
/// The URL comparison is exact string equality. This function applies no
/// normalization: it does not trim, lower-case, or reconcile a trailing
/// slash.
///
/// This function only reads. It writes no row and opens no transaction.
///
/// # Errors
///
/// Returns [`DbError`] if a SQL query fails.
pub fn classify_submission(
    conn: &Connection,
    feed_guid: &str,
    source_url: &str,
    canonical_url: &str,
) -> Result<SubmissionClass, DbError> {
    let held_url: Option<String> = conn
        .query_row(
            "SELECT feed_url FROM feeds WHERE feed_guid = ?1",
            params![feed_guid],
            |row| row.get(0),
        )
        .optional()?;

    // ADR 0106 §8 step 3: read each other record at the two URLs. Only the
    // record at `source_url` can change its GUID. Each other record gives
    // `RecordConflict`.
    let mut statement = conn.prepare(
        "SELECT feed_guid, feed_url FROM feeds WHERE feed_url IN (?2, ?3) AND feed_guid <> ?1",
    )?;
    let others = statement
        .query_map(params![feed_guid, source_url, canonical_url], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);

    if let Some((held_guid, held_at)) = others.first() {
        return Ok(
            if held_url.is_none() && others.len() == 1 && held_at == source_url {
                SubmissionClass::GuidChange {
                    held_guid: held_guid.clone(),
                }
            } else {
                SubmissionClass::RecordConflict
            },
        );
    }

    Ok(match held_url {
        Some(url) if url == source_url || url == canonical_url => SubmissionClass::Update,
        Some(url) => SubmissionClass::Mirror { source_url: url },
        None => SubmissionClass::NewFeed,
    })
}

// ── ingest_transaction ────────────────────────────────────────────────────────

// NOTE: The feed and track upsert SQL below duplicates the standalone
// `upsert_feed` and `upsert_track` functions. This is intentional: those
// functions take `&Connection`, but inside a transaction we must use the
// `&Transaction` handle so all writes participate in the same atomic commit.
/// Writes a complete feed ingest atomically and returns the new event `seq` values.
///
/// Upserts the feed (with feed payment routes), all tracks (with payment
/// routes and value-time splits), and inserts the supplied event rows — all
/// inside one `SQLite` transaction.
///
/// Tracks that existed in the DB for this feed but are absent from the new
/// crawl are removed: their search-index and quality rows are cleaned up,
/// the track row is cascade-deleted, and a signed `TrackRemoved` event is
/// emitted — all within the same transaction (Issue-STALE-TRACKS).
///
/// # Errors
///
/// Returns [`DbError`] if any SQL statement, JSON serialisation, or the
/// transaction commit fails.
// Issue-SEQ-INTEGRITY — 2026-03-14
// Issue-STALE-TRACKS — 2026-03-14
#[expect(
    clippy::too_many_lines,
    reason = "single atomic transaction — splitting would obscure the transactional boundary"
)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "takes ownership to make the transaction boundary clear at call sites"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "Issue-SEQ-INTEGRITY added signer param; grouping into a struct would obscure the call-site types"
)]
pub fn ingest_transaction(
    conn: &mut Connection,
    feed: Feed,
    remote_items: Vec<FeedRemoteItemRaw>,
    podroll: Vec<FeedPodrollItem>,
    source_contributor_claims: Vec<SourceContributorClaim>,
    source_entity_ids: Vec<SourceEntityIdClaim>,
    source_entity_links: Vec<SourceEntityLink>,
    source_release_claims: Vec<SourceReleaseClaim>,
    source_item_enclosures: Vec<SourceItemEnclosure>,
    source_item_transcripts: Vec<SourceItemTranscript>,
    source_platform_claims: Vec<SourcePlatformClaim>,
    feed_routes: Vec<FeedPaymentRoute>,
    feed_list_values: Vec<FeedListValueRaw>,
    live_events: Vec<LiveEvent>,
    tracks: Vec<TrackIngestBundle>,
    event_rows: Vec<EventRow>,
    feed_move: Option<FeedMoveWrite>,
    guid_change: Option<GuidChangeWrite>,
    signer: &NodeSigner,
) -> Result<Vec<(i64, String, String)>, DbError> {
    let source_contributor_claims = dedupe_source_contributor_claims(&source_contributor_claims);
    let source_entity_ids = dedupe_source_entity_ids(&source_entity_ids);
    let source_entity_links = dedupe_source_entity_links(&source_entity_links);
    let source_release_claims = dedupe_source_release_claims(&source_release_claims);
    let source_item_enclosures = dedupe_source_item_enclosures(&source_item_enclosures);
    let source_item_transcripts = dedupe_source_item_transcripts(&source_item_transcripts);
    let tx = conn.transaction()?;

    if let Some(change) = guid_change {
        change_feed_guid_sql(&tx, &change.old_guid, &change.new_guid)?;
        write_guid_supersession(
            &tx,
            &change.old_guid,
            &change.new_guid,
            &change.source_url,
            feed.updated_at,
        )?;
    }

    // 3. Upsert feed
    tx.execute(
        "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, description, image_url, \
         publisher, language, explicit, itunes_type, release_artist, release_artist_sort, release_date, \
         release_kind, episode_count, newest_item_at, oldest_item_at, created_at, updated_at, raw_medium, \
         last_build_date, release_artist_source, title_sort, feed_host, medium_group) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, \
         ?21, ?22, ?23, ?24, ?25) \
         ON CONFLICT(feed_guid) DO UPDATE SET \
           feed_url         = excluded.feed_url, \
           title            = excluded.title, \
           title_lower      = excluded.title_lower, \
           description      = excluded.description, \
           image_url        = excluded.image_url, \
           publisher        = excluded.publisher, \
           language         = excluded.language, \
           explicit         = excluded.explicit, \
           itunes_type      = excluded.itunes_type, \
           release_artist   = excluded.release_artist, \
           release_artist_sort = excluded.release_artist_sort, \
           release_date     = excluded.release_date, \
           release_kind     = excluded.release_kind, \
           episode_count    = excluded.episode_count, \
           newest_item_at   = excluded.newest_item_at, \
           oldest_item_at   = excluded.oldest_item_at, \
           updated_at       = excluded.updated_at, \
           raw_medium       = excluded.raw_medium, \
           last_build_date  = excluded.last_build_date, \
           release_artist_source = excluded.release_artist_source, \
           title_sort       = excluded.title_sort, \
           feed_host        = excluded.feed_host, \
           medium_group     = excluded.medium_group",
        params![
            feed.feed_guid,
            feed.feed_url,
            feed.title,
            feed.title_lower,
            feed.description,
            feed.image_url,
            feed.publisher,
            feed.language,
            i64::from(feed.explicit),
            feed.itunes_type,
            feed.release_artist,
            feed.release_artist_sort,
            feed.release_date,
            feed.release_kind,
            feed.episode_count,
            feed.newest_item_at,
            feed.oldest_item_at,
            feed.created_at,
            feed.updated_at,
            feed.raw_medium,
            feed.last_build_date,
            feed.release_artist_source,
            // ADR 0070 §1: derived from `title` at each write, not read
            // from `feed`. See the note in `upsert_feed`.
            order_key(&feed.title),
            // ADR 0080 §5: the host comes from `feed_url` at each write. `Feed`
            // carries no `feed_host` field.
            feed_host_of(&feed.feed_url),
            // ADR 0110 §5.2: the group comes from `raw_medium` at each write.
            // `Feed` carries no group field.
            medium_group_of(feed.raw_medium.as_deref()),
        ],
    )?;

    // 3a1. A record now holds this GUID, so no link goes from it.
    delete_guid_supersession_of_live_feed(&tx, &feed.feed_guid)?;

    // 3a2. ADR 0067 section 2: an ingest that writes a body for the record
    // clears its gone-answer count. The row is local to the primary and
    // makes no event, so this delete need not fan out.
    tx.execute(
        "DELETE FROM source_gone_answers WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;

    // 3a3. ADR 0079 §2 and §3: the admission of a GUID deletes its hold row,
    // active or released, in the same transaction.
    tx.execute(
        "DELETE FROM retired_source_holds WHERE feed_guid = ?1",
        params![feed.feed_guid.to_lowercase()],
    )?;

    // 3b. Replace feed-level payment routes
    tx.execute(
        "DELETE FROM feed_payment_routes WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for r in &feed_routes {
        let route_type = r.route_type.as_str();
        tx.execute(
            "INSERT INTO feed_payment_routes (feed_guid, recipient_name, route_type, address, \
             custom_key, custom_value, split, fee, value_type, value_method, block_index) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                r.feed_guid,
                r.recipient_name,
                route_type,
                r.address,
                r.custom_key.as_deref().unwrap_or(""),
                r.custom_value.as_deref().unwrap_or(""),
                r.split,
                i64::from(r.fee),
                r.value_type,
                r.value_method,
                r.block_index,
            ],
        )?;
    }

    // 3c. Replace feed-level raw remote-item refs
    tx.execute(
        "DELETE FROM feed_remote_items_raw WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for item in &remote_items {
        tx.execute(
            "INSERT INTO feed_remote_items_raw \
             (feed_guid, position, medium, remote_feed_guid, remote_feed_url, rel, source, \
             remote_item_guid, remote_item_title, role, group_name) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                &item.feed_guid,
                item.position,
                &item.medium,
                &item.remote_feed_guid,
                &item.remote_feed_url,
                &item.rel,
                &item.source,
                &item.remote_item_guid,
                &item.remote_item_title,
                &item.role,
                &item.group_name,
            ],
        )?;
    }

    replace_feed_podroll(&tx, &feed.feed_guid, &podroll)?;

    // 3c2. Replace feed list value block for musicL feeds (ADR 0060 §4)
    replace_feed_list_value_raw(&tx, &feed.feed_guid, &feed_list_values)?;

    // 3d. Replace live-event snapshot rows for this feed
    tx.execute(
        "DELETE FROM live_events WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for live_event in dedupe_live_events(&live_events) {
        insert_live_event(&tx, &live_event)?;
    }

    // 3e. Replace staged source contributor claims for this feed
    tx.execute(
        "DELETE FROM source_contributor_claims WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for claim in &source_contributor_claims {
        tx.execute(
            "INSERT INTO source_contributor_claims \
             (feed_guid, entity_type, entity_id, position, name, role, role_norm, group_name, href, img, npub, \
              source, extraction_path, observed_at, target_feed_guid, target_feed_url) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                &claim.feed_guid,
                &claim.entity_type,
                &claim.entity_id,
                claim.position,
                &claim.name,
                &claim.role,
                &claim.role_norm,
                &claim.group_name,
                &claim.href,
                &claim.img,
                &claim.npub,
                &claim.source,
                &claim.extraction_path,
                claim.observed_at,
                &claim.target_feed_guid,
                &claim.target_feed_url,
            ],
        )?;
    }

    // 3f. Replace staged source identity claims for this feed
    tx.execute(
        "DELETE FROM source_entity_ids WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for claim in &source_entity_ids {
        tx.execute(
            "INSERT INTO source_entity_ids \
             (feed_guid, entity_type, entity_id, position, scheme, value, source, extraction_path, observed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                &claim.feed_guid,
                &claim.entity_type,
                &claim.entity_id,
                claim.position,
                &claim.scheme,
                &claim.value,
                &claim.source,
                &claim.extraction_path,
                claim.observed_at,
            ],
        )?;
    }

    // 3g. Replace staged source entity links for this feed
    tx.execute(
        "DELETE FROM source_entity_links WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for link in &source_entity_links {
        tx.execute(
            "INSERT INTO source_entity_links \
             (feed_guid, entity_type, entity_id, position, link_type, url, source, extraction_path, observed_at, label) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                &link.feed_guid,
                &link.entity_type,
                &link.entity_id,
                link.position,
                &link.link_type,
                &link.url,
                &link.source,
                &link.extraction_path,
                link.observed_at,
                &link.label,
            ],
        )?;
    }

    // 3h. Replace staged release claims for this feed
    tx.execute(
        "DELETE FROM source_release_claims WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for claim in &source_release_claims {
        tx.execute(
            "INSERT INTO source_release_claims \
             (feed_guid, entity_type, entity_id, position, claim_type, claim_value, source, extraction_path, observed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                &claim.feed_guid,
                &claim.entity_type,
                &claim.entity_id,
                claim.position,
                &claim.claim_type,
                &claim.claim_value,
                &claim.source,
                &claim.extraction_path,
                claim.observed_at,
            ],
        )?;
    }

    // 3i. Replace staged item enclosures for this feed
    tx.execute(
        "DELETE FROM source_item_enclosures WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for enclosure in &source_item_enclosures {
        tx.execute(
            "INSERT INTO source_item_enclosures \
             (feed_guid, entity_type, entity_id, position, url, mime_type, bytes, rel, title, is_primary, source, extraction_path, observed_at, is_default, bitrate, height, lang, codecs, sources) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                &enclosure.feed_guid,
                &enclosure.entity_type,
                &enclosure.entity_id,
                enclosure.position,
                &enclosure.url,
                &enclosure.mime_type,
                enclosure.bytes,
                &enclosure.rel,
                &enclosure.title,
                enclosure.is_primary,
                &enclosure.source,
                &enclosure.extraction_path,
                enclosure.observed_at,
                enclosure.is_default,
                enclosure.bitrate,
                enclosure.height,
                &enclosure.lang,
                &enclosure.codecs,
                serde_json::to_string(&enclosure.sources)?,
            ],
        )?;
    }

    // 3j. Replace staged item transcripts for this feed
    tx.execute(
        "DELETE FROM source_item_transcripts WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for transcript in &source_item_transcripts {
        tx.execute(
            "INSERT INTO source_item_transcripts \
             (feed_guid, entity_type, entity_id, position, url, mime_type, language, rel, source, extraction_path, observed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                &transcript.feed_guid,
                &transcript.entity_type,
                &transcript.entity_id,
                transcript.position,
                &transcript.url,
                &transcript.mime_type,
                &transcript.language,
                &transcript.rel,
                &transcript.source,
                &transcript.extraction_path,
                transcript.observed_at,
            ],
        )?;
    }

    // 3k. Replace staged platform claims for this feed
    tx.execute(
        "DELETE FROM source_platform_claims WHERE feed_guid = ?1",
        params![feed.feed_guid],
    )?;
    for claim in &source_platform_claims {
        tx.execute(
            "INSERT INTO source_platform_claims \
             (feed_guid, platform_key, url, owner_name, source, extraction_path, observed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &claim.feed_guid,
                &claim.platform_key,
                &claim.url,
                &claim.owner_name,
                &claim.source,
                &claim.extraction_path,
                claim.observed_at,
            ],
        )?;
    }

    // 4a. Collect existing track GUIDs for this feed before upserting.
    // Issue-STALE-TRACKS — 2026-03-14
    let existing_guids: std::collections::HashSet<String> = {
        let mut stmt = tx.prepare("SELECT track_guid FROM tracks WHERE feed_guid = ?1")?;
        let rows = stmt.query_map(params![feed.feed_guid], |row| row.get::<_, String>(0))?;
        let mut set = std::collections::HashSet::new();
        for row in rows {
            set.insert(row?);
        }
        set
    };

    // 4. Tracks, routes, splits
    for (track, routes, splits, remote_items) in &tracks {
        tx.execute(
            "INSERT INTO tracks (track_guid, feed_guid, title, title_lower, pub_date, \
             duration_secs, image_url, publisher, language, enclosure_url, enclosure_type, enclosure_bytes, track_number, season, \
             explicit, description, track_artist, track_artist_sort, created_at, updated_at, title_sort, hidden, artist_key) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23) \
             ON CONFLICT(feed_guid, track_guid) DO UPDATE SET \
               title            = excluded.title, \
               title_lower      = excluded.title_lower, \
               pub_date         = excluded.pub_date, \
               duration_secs    = excluded.duration_secs, \
               image_url        = excluded.image_url, \
               publisher        = excluded.publisher, \
               language         = excluded.language, \
               enclosure_url    = excluded.enclosure_url, \
               enclosure_type   = excluded.enclosure_type, \
               enclosure_bytes  = excluded.enclosure_bytes, \
               track_number     = excluded.track_number, \
               season           = excluded.season, \
               explicit         = excluded.explicit, \
               description      = excluded.description, \
               track_artist     = excluded.track_artist, \
               track_artist_sort = excluded.track_artist_sort, \
               title_sort       = excluded.title_sort, \
               artist_key       = excluded.artist_key, \
               hidden           = excluded.hidden, \
               updated_at       = excluded.updated_at",
            params![
                track.track_guid,
                track.feed_guid,
                track.title,
                track.title_lower,
                track.pub_date,
                track.duration_secs,
                track.image_url,
                track.publisher,
                track.language,
                track.enclosure_url,
                track.enclosure_type,
                track.enclosure_bytes,
                track.track_number,
                track.season,
                i64::from(track.explicit),
                track.description,
                track.track_artist,
                track.track_artist_sort,
                track.created_at,
                track.updated_at,
                // ADR 0084 §8: derived from `title` at each write.
                order_key(&track.title),
                i64::from(track.hidden),
                // The key of `GET /v1/tracks?artist=`, derived from `track_artist`
                // at each write.
                track.track_artist.as_deref().map(order_key),
            ],
        )?;

        // replace payment routes
        tx.execute(
            "DELETE FROM payment_routes WHERE feed_guid = ?1 AND track_guid = ?2",
            params![track.feed_guid, track.track_guid],
        )?;
        for r in routes {
            let route_type = r.route_type.as_str();
            tx.execute(
                "INSERT INTO payment_routes (track_guid, feed_guid, recipient_name, route_type, address, \
                 custom_key, custom_value, split, fee, value_type, value_method, block_index) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    &track.track_guid,
                    &track.feed_guid,
                    r.recipient_name,
                    route_type,
                    r.address,
                    r.custom_key.as_deref().unwrap_or(""),
                    r.custom_value.as_deref().unwrap_or(""),
                    r.split,
                    i64::from(r.fee),
                    r.value_type,
                    r.value_method,
                    r.block_index,
                ],
            )?;
        }

        // replace value time splits, with their recipients (ADR 0073 §2)
        tx.execute(
            DELETE_FEED_TRACK_SPLIT_RECIPIENTS_SQL,
            params![track.feed_guid, track.track_guid],
        )?;
        tx.execute(
            "DELETE FROM value_time_splits WHERE source_track_guid = ?2 AND source_feed_guid = ?1",
            params![track.feed_guid, track.track_guid],
        )?;
        for s in splits {
            let split_feed_guid = if s.source_feed_guid.is_empty() {
                track.feed_guid.as_str()
            } else {
                s.source_feed_guid.as_str()
            };
            insert_value_time_split(&tx, split_feed_guid, &track.track_guid, s)?;
        }

        // replace track remote items
        tx.execute(
            "DELETE FROM track_remote_items_raw WHERE track_guid = ?2 AND (feed_guid = ?1 OR feed_guid IS NULL)",
            params![track.feed_guid, track.track_guid],
        )?;
        for item in remote_items {
            tx.execute(
                "INSERT INTO track_remote_items_raw \
                 (feed_guid, track_guid, position, medium, remote_feed_guid, remote_feed_url, rel, source) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    if item.feed_guid.is_empty() {
                        track.feed_guid.as_str()
                    } else {
                        item.feed_guid.as_str()
                    },
                    &track.track_guid,
                    item.position,
                    &item.medium,
                    &item.remote_feed_guid,
                    &item.remote_feed_url,
                    &item.rel,
                    &item.source,
                ],
            )?;
        }
    }

    // 4b. Remove stale tracks that are no longer in the new crawl.
    // Issue-STALE-TRACKS — 2026-03-14
    let new_guids: std::collections::HashSet<&str> = tracks
        .iter()
        .map(|(t, _, _, _)| t.track_guid.as_str())
        .collect();
    let mut removal_event_rows: Vec<EventRow> = Vec::new();
    for removed_guid in &existing_guids {
        if new_guids.contains(removed_guid.as_str()) {
            continue;
        }
        let track_opt = get_track_for_feed(&tx, &feed.feed_guid, removed_guid)?;
        if track_opt.is_some() {
            // Cascade-delete the track, its child rows and its index row
            // (ADR 0078 §3).
            delete_track_sql(&tx, &feed.feed_guid, removed_guid)?;
        }
        // Build a TrackRemoved event row.
        let payload = crate::event::TrackRemovedPayload {
            track_guid: removed_guid.clone(),
            feed_guid: feed.feed_guid.clone(),
        };
        let payload_json = serde_json::to_string(&payload)?;
        removal_event_rows.push(EventRow {
            event_id: uuid::Uuid::new_v4().to_string(),
            event_type: EventType::TrackRemoved,
            payload_json,
            subject_guid: removed_guid.clone(),
            created_at: feed.updated_at,
            warnings: vec![],
        });
    }

    // Combine original event rows with removal event rows.
    let mut all_event_rows = event_rows;
    all_event_rows.append(&mut removal_event_rows);

    // 5. Insert events, collect seqs, sign with assigned seq, update signatures
    // Issue-SEQ-INTEGRITY — 2026-03-14
    let mut seqs = Vec::new();
    for er in &all_event_rows {
        let et_str = event_type_str(&er.event_type)?;
        let warnings_json = serde_json::to_string(&er.warnings)?;
        let sql = "INSERT INTO events \
            (event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at, warnings_json) \
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT COALESCE(MAX(seq),0)+1 FROM events), ?7, ?8) \
            RETURNING seq";
        let seq = tx.query_row(
            sql,
            params![
                er.event_id,
                et_str,
                er.payload_json,
                er.subject_guid,
                signer.pubkey_hex(),
                "",
                er.created_at,
                warnings_json,
            ],
            |row| row.get::<_, i64>(0),
        )?;
        // Sign with the assigned seq and update the row.
        let (signed_by, signature) = signer.sign_event(
            &er.event_id,
            &er.event_type,
            &er.payload_json,
            &er.subject_guid,
            er.created_at,
            seq,
        );
        update_event_signature(&tx, &er.event_id, &signed_by, &signature)?;
        seqs.push((seq, signed_by, signature));
    }

    // 7. Rebuild search index + quality scores for the feed and all its tracks.
    // The retired resolver no longer handles this; inline it here so every
    // successful ingest leaves a fully-populated read model.
    sync_source_read_models_for_feed(&tx, &feed.feed_guid)?;

    // 7a. ADR 0083 section 4: a move stores its history in the same
    // transaction, so a crash cannot lose it.
    if let Some(mv) = &feed_move {
        write_feed_move(&tx, &feed.feed_guid, mv)?;
    }

    // 8. Commit
    tx.commit()?;

    Ok(seqs)
}

/// Returns a source feed by GUID, or `None` if it does not exist.
pub fn get_feed(conn: &Connection, feed_guid: &str) -> Result<Option<Feed>, DbError> {
    conn.prepare_cached(
        "SELECT feed_guid, feed_url, title, title_lower, description, \
         image_url, publisher, language, explicit, itunes_type, release_artist, release_artist_sort, \
         release_date, release_kind, episode_count, newest_item_at, oldest_item_at, created_at, updated_at, raw_medium, \
         last_build_date, release_artist_source \
         FROM feeds WHERE feed_guid = ?1",
    )?
    .query_row(params![feed_guid], |row| {
        Ok(Feed {
            feed_guid: row.get(0)?,
            feed_url: row.get(1)?,
            title: row.get(2)?,
            title_lower: row.get(3)?,
            description: row.get(4)?,
            image_url: row.get(5)?,
            publisher: row.get(6)?,
            language: row.get(7)?,
            explicit: row.get(8)?,
            itunes_type: row.get(9)?,
            release_artist: row.get(10)?,
            release_artist_sort: row.get(11)?,
            release_date: row.get(12)?,
            release_kind: row.get(13)?,
            episode_count: row.get(14)?,
            newest_item_at: row.get(15)?,
            oldest_item_at: row.get(16)?,
            created_at: row.get(17)?,
            updated_at: row.get(18)?,
            raw_medium: row.get(19)?,
            last_build_date: row.get(20)?,
            release_artist_source: row.get(21)?,
        })
    })
    .optional()
    .map_err(Into::into)
}

/// Reads the declared self link URL of one feed record (ADR 0052 §2).
///
/// Returns `None` when the record does not exist, or when its source body
/// has never declared a `self_feed` link.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_declared_self_url(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Option<String>, DbError> {
    conn.query_row(
        "SELECT declared_self_url FROM feeds WHERE feed_guid = ?1",
        params![feed_guid],
        |row| row.get(0),
    )
    .optional()
    .map(Option::flatten)
    .map_err(Into::into)
}

/// Sets the declared self link URL of one feed record (ADR 0052 §2).
///
/// Only an ingest in the update or new-feed case of ADR 0051 calls this
/// function; a mirror submission never writes the column.
///
/// # Errors
///
/// Returns [`DbError`] if the UPDATE statement fails.
pub fn set_declared_self_url(
    conn: &Connection,
    feed_guid: &str,
    declared_self_url: Option<&str>,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE feeds SET declared_self_url = ?2 WHERE feed_guid = ?1",
        params![feed_guid, declared_self_url],
    )?;
    Ok(())
}

/// Reads the `itunes:new-feed-url` value one feed record's source body has
/// declared (ADR 0052 §2, task 006).
///
/// Returns `None` when the record does not exist, or when its source body
/// has never declared the element.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_declared_new_feed_url(
    conn: &Connection,
    feed_guid: &str,
) -> Result<Option<String>, DbError> {
    conn.query_row(
        "SELECT declared_new_feed_url FROM feeds WHERE feed_guid = ?1",
        params![feed_guid],
        |row| row.get(0),
    )
    .optional()
    .map(Option::flatten)
    .map_err(Into::into)
}

/// Sets the declared `itunes:new-feed-url` value of one feed record, and its
/// `podcast:locked` facts (ADR 0052 §2, task 006).
///
/// Only an ingest in the update or new-feed case of ADR 0051 calls this
/// function; a mirror submission never writes these columns. `locked` and
/// `locked_owner` are stored only as source facts (ADR 0052 section 3): they
/// grant nothing in this index.
///
/// # Errors
///
/// Returns [`DbError`] if the UPDATE statement fails.
pub fn set_feed_move_declarations(
    conn: &Connection,
    feed_guid: &str,
    declared_new_feed_url: Option<&str>,
    locked: Option<bool>,
    locked_owner: Option<&str>,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE feeds SET declared_new_feed_url = ?2, podcast_locked = ?3, locked_owner = ?4 \
         WHERE feed_guid = ?1",
        params![feed_guid, declared_new_feed_url, locked, locked_owner],
    )?;
    Ok(())
}

/// Clears the declared `itunes:new-feed-url` value of one feed record (ADR
/// 0052 §2, task 006).
///
/// `relocate_feed` calls this beside [`set_declared_self_url`] so a
/// relocation clears both fields in the same transaction.
///
/// # Errors
///
/// Returns [`DbError`] if the UPDATE statement fails.
pub fn clear_declared_new_feed_url(conn: &Connection, feed_guid: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE feeds SET declared_new_feed_url = NULL WHERE feed_guid = ?1",
        params![feed_guid],
    )?;
    Ok(())
}

// ── feed_left_urls (ADR 0083 section 4) ─────────────────────────────────────

/// Returns the URLs that the record of `feed_guid` left by a move, in
/// ascending order (ADR 0083 section 4).
///
/// # Errors
///
/// Returns [`DbError`] if the SELECT statement fails.
pub fn get_left_urls(conn: &Connection, feed_guid: &str) -> Result<Vec<String>, DbError> {
    let mut stmt =
        conn.prepare("SELECT url FROM feed_left_urls WHERE feed_guid = ?1 ORDER BY url")?;
    let rows = stmt.query_map(params![feed_guid], |r| r.get::<_, String>(0))?;
    let mut urls = Vec::new();
    for row in rows {
        urls.push(row?);
    }
    Ok(urls)
}

/// Checks if a group admits a URL directly or through a recorded move.
pub fn medium_admission_allows(
    conn: &Connection,
    group: &str,
    feed_guid: &str,
    url: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM medium_admission_urls WHERE medium_group = ?1 AND url = ?2) \
         OR EXISTS(SELECT 1 FROM feed_left_urls WHERE feed_guid = ?3 AND url IN \
         (SELECT url FROM medium_admission_urls WHERE medium_group = ?1))",
        params![group, url, feed_guid],
        |row| row.get(0),
    )?)
}

/// Replaces one group's admission URLs and returns the inserted and deleted URLs.
pub fn replace_medium_admission_urls(
    conn: &mut Connection,
    group: &str,
    urls: &[String],
) -> Result<(Vec<String>, Vec<String>), DbError> {
    let tx = conn.transaction()?;
    let mut stmt = tx.prepare("SELECT url FROM medium_admission_urls WHERE medium_group = ?1")?;
    let existing = stmt
        .query_map(params![group], |row| row.get::<_, String>(0))?
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    drop(stmt);
    let requested: std::collections::BTreeSet<_> = urls.iter().cloned().collect();
    let added: Vec<_> = requested.difference(&existing).cloned().collect();
    let removed: Vec<_> = existing.difference(&requested).cloned().collect();
    tx.execute(
        "DELETE FROM medium_admission_urls WHERE medium_group = ?1",
        params![group],
    )?;
    for url in &requested {
        tx.execute(
            "INSERT INTO medium_admission_urls (medium_group, url) VALUES (?1, ?2)",
            params![group, url],
        )?;
    }
    tx.commit()?;
    Ok((added, removed))
}

/// Adds `url` to the left URLs of `feed_guid`. A URL that is already held
/// gives no second row (ADR 0083 section 4).
///
/// # Errors
///
/// Returns [`DbError`] if the INSERT statement fails.
pub fn add_left_url(conn: &Connection, feed_guid: &str, url: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR IGNORE INTO feed_left_urls (feed_guid, url) VALUES (?1, ?2)",
        params![feed_guid, url],
    )?;
    Ok(())
}

/// Removes `url` from the left URLs of `feed_guid`. The other rows stay
/// (ADR 0083 section 4).
///
/// # Errors
///
/// Returns [`DbError`] if the DELETE statement fails.
pub fn remove_left_url(conn: &Connection, feed_guid: &str, url: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM feed_left_urls WHERE feed_guid = ?1 AND url = ?2",
        params![feed_guid, url],
    )?;
    Ok(())
}

// ── feed_move_state (ADR 0083 sections 4 and 5) ─────────────────────────────

/// The move state of a record (ADR 0083 sections 4 and 5). A record with no
/// row has no arrival tag, a count of zero and no time of a last return.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveState {
    /// The tag of the body that moved the record to its source URL.
    pub arrival_tag: Option<String>,
    /// The count of returns, before the 30 day reset.
    pub return_count: i64,
    /// The time of the last return, in seconds since the epoch.
    pub last_return_at: Option<i64>,
}

/// A move that `ingest_transaction` stores with the ingest (ADR 0083 section
/// 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedMoveWrite {
    /// The source URL that the record leaves.
    pub old_url: String,
    /// The source URL that the record takes.
    pub new_url: String,
    /// The tag of the body at the new URL, or `None`.
    pub arrival_tag: Option<String>,
    /// For a return: the new count and the time of the return. `None` leaves
    /// both values as they are.
    pub return_values: Option<(i64, i64)>,
}

/// The GUID change that `ingest_transaction` applies with the feed body (ADR 0106 §1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuidChangeWrite {
    /// The GUID that the stored record holds (ADR 0106 §1).
    pub old_guid: String,
    /// The GUID that the feed body declares (ADR 0106 §1).
    pub new_guid: String,
    /// The source URL of the record (ADR 0106 §1).
    pub source_url: String,
}

/// The values of the return cooldown (ADR 0083 section 5). The operator can
/// set each value with a server variable (ADR 0096). ADR 0097 gives the
/// defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReturnCooldown {
    /// Seconds of the wait after the first return. Zero gives no wait.
    pub base_secs: i64,
    /// The limit of a wait, in seconds.
    pub limit_secs: i64,
    /// After this many seconds with no return, the count starts again.
    pub reset_secs: i64,
}

impl ReturnCooldown {
    /// The defaults of ADR 0097 section 1: 60 seconds, a limit of 1 hour, and
    /// a new count after 1 day.
    pub const DEFAULT: Self = Self {
        base_secs: 60,
        limit_secs: 3_600,
        reset_secs: 86_400,
    };
}

impl Default for ReturnCooldown {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The return cooldown of this node (ADR 0096). `main.rs` sets it one time,
/// at start. Before that call, and in tests, it has the ADR 0097 defaults.
static RETURN_COOLDOWN: OnceLock<ReturnCooldown> = OnceLock::new();

/// Sets the return cooldown of this node. Only the first call has an effect.
pub fn set_return_cooldown(cooldown: ReturnCooldown) {
    let _ = RETURN_COOLDOWN.set(cooldown);
}

/// Gives the return cooldown that [`set_return_cooldown`] set, or the ADR 0097
/// defaults before that call.
#[must_use]
pub fn return_cooldown() -> ReturnCooldown {
    RETURN_COOLDOWN.get().copied().unwrap_or_default()
}

/// The count of returns that counts at `now`: zero when `cooldown.reset_secs`
/// or more passed since the last return (ADR 0083 section 5).
#[must_use]
pub fn effective_return_count(
    count: i64,
    last_return_at: Option<i64>,
    now: i64,
    cooldown: ReturnCooldown,
) -> i64 {
    match last_return_at {
        Some(last) if count > 0 && now.saturating_sub(last) < cooldown.reset_secs => count,
        _ => 0,
    }
}

/// The end of the wait that follows the last return, or `None` when no wait
/// applies (ADR 0083 section 5). A count of zero, or `cooldown.reset_secs` with
/// no return, gives `None`. With an effective count `c` of 1 or more, the wait
/// is `base_secs * 2^(c - 1)` seconds with a limit of `limit_secs`. The caller
/// compares the result with the time now: a wait is active while `now` is less
/// than it. A `base_secs` of zero gives an end equal to the last return, so no
/// wait is active.
#[must_use]
pub fn return_cooldown_end(
    count: i64,
    last_return_at: Option<i64>,
    now: i64,
    cooldown: ReturnCooldown,
) -> Option<i64> {
    let effective = effective_return_count(count, last_return_at, now, cooldown);
    if effective < 1 {
        return None;
    }
    // The shift is capped so that the factor stays in range. The product
    // saturates and then stops at the limit.
    let shift = u32::try_from(effective - 1).unwrap_or(u32::MAX).min(62);
    let wait = cooldown
        .base_secs
        .saturating_mul(1_i64 << shift)
        .min(cooldown.limit_secs);
    last_return_at.map(|last| last.saturating_add(wait))
}

/// Returns the move state of `feed_guid`. A record with no row gives the
/// default state.
///
/// # Errors
///
/// Returns [`DbError`] if the SELECT statement fails.
pub fn get_move_state(conn: &Connection, feed_guid: &str) -> Result<MoveState, DbError> {
    let row = conn
        .query_row(
            "SELECT arrival_tag, return_count, last_return_at FROM feed_move_state \
             WHERE feed_guid = ?1",
            params![feed_guid],
            |r| {
                Ok(MoveState {
                    arrival_tag: r.get(0)?,
                    return_count: r.get(1)?,
                    last_return_at: r.get(2)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

/// The end of the active return wait of `feed_guid`, in Unix seconds, or
/// `None` when no wait is active at `now` (ADR 0097 section 3). A return to a
/// left URL before this time is refused. Only the primary stores the move
/// state, so a community node always gives `None`.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn return_wait_until(
    conn: &Connection,
    feed_guid: &str,
    now: i64,
) -> Result<Option<i64>, DbError> {
    let state = get_move_state(conn, feed_guid)?;
    Ok(return_cooldown_end(
        state.return_count,
        state.last_return_at,
        now,
        return_cooldown(),
    )
    .filter(|end| *end > now))
}

/// Clears the arrival tag of `feed_guid` when `tag` differs from it (ADR 0083
/// section 4). The source then changed its statement.
///
/// # Errors
///
/// Returns [`DbError`] if the UPDATE statement fails.
pub fn clear_arrival_tag_unless(
    conn: &Connection,
    feed_guid: &str,
    tag: Option<&str>,
) -> Result<(), DbError> {
    // ADR 0083 section 4: after a relocation, the first body from the new
    // source gives the arrival tag.
    conn.execute(
        "UPDATE feed_move_state SET \
         arrival_tag = CASE \
             WHEN arrival_pending = 1 THEN ?2 \
             WHEN arrival_tag IS ?2 THEN arrival_tag \
             ELSE NULL END, \
         arrival_pending = 0 \
         WHERE feed_guid = ?1",
        params![feed_guid, tag],
    )?;
    Ok(())
}

/// Stores a move: adds the old URL, removes the new URL and stores the arrival
/// tag. A return also stores the count and the time (ADR 0083 section 4).
fn write_feed_move(conn: &Connection, feed_guid: &str, mv: &FeedMoveWrite) -> Result<(), DbError> {
    add_left_url(conn, feed_guid, &mv.old_url)?;
    remove_left_url(conn, feed_guid, &mv.new_url)?;
    conn.execute(
        "INSERT INTO feed_move_state (feed_guid, arrival_tag) VALUES (?1, ?2) \
         ON CONFLICT(feed_guid) DO UPDATE SET arrival_tag = excluded.arrival_tag, \
         arrival_pending = 0",
        params![feed_guid, mv.arrival_tag],
    )?;
    if let Some((count, at)) = mv.return_values {
        conn.execute(
            "UPDATE feed_move_state SET return_count = ?2, last_return_at = ?3 \
             WHERE feed_guid = ?1",
            params![feed_guid, count, at],
        )?;
    }
    Ok(())
}

/// Stores an operator relocation: adds the old URL, removes the new URL,
/// clears the arrival tag, marks it as pending and sets the count of returns
/// to zero. Each other left URL stays (ADR 0083 section 4).
///
/// # Errors
///
/// Returns [`DbError`] if a statement fails.
pub fn write_relocation_state(
    conn: &Connection,
    feed_guid: &str,
    old_url: &str,
    new_url: &str,
) -> Result<(), DbError> {
    add_left_url(conn, feed_guid, old_url)?;
    remove_left_url(conn, feed_guid, new_url)?;
    conn.execute(
        "INSERT INTO feed_move_state (feed_guid, arrival_tag, return_count, arrival_pending) \
         VALUES (?1, NULL, 0, 1) \
         ON CONFLICT(feed_guid) DO UPDATE SET arrival_tag = NULL, return_count = 0, \
         arrival_pending = 1",
        params![feed_guid],
    )?;
    Ok(())
}

// ── feed_guid_supersessions (ADR 0052 section 5, task 007) ──────────────────

/// A row of `feed_guid_supersessions`: the link from a GUID a transition
/// retired to the GUID that replaced it. Navigation only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuidSupersessionRow {
    pub old_guid: String,
    pub new_guid: String,
    pub source_url: String,
    pub superseded_at: i64,
}

/// Writes a `feed_guid_supersessions` row linking `old_guid` to `new_guid`.
///
/// Idempotent (`INSERT OR IGNORE`): a signed `FeedGuidSuperseded` event
/// applies this the same way on every node, and a replayed event writes at
/// most one row, keeping the first `superseded_at` (ADR 0052 section 5).
///
/// # Errors
///
/// Returns [`DbError`] if the write fails.
pub fn insert_guid_supersession(
    conn: &Connection,
    old_guid: &str,
    new_guid: &str,
    source_url: &str,
    superseded_at: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR IGNORE INTO feed_guid_supersessions \
         (old_guid, new_guid, source_url, superseded_at) VALUES (?1, ?2, ?3, ?4)",
        params![old_guid, new_guid, source_url, superseded_at],
    )?;
    Ok(())
}

/// Writes the supersession link of a GUID change (ADR 0106 §3).
///
/// The link from `old_guid` to `new_guid` replaces each earlier link from
/// `old_guid`. A revert deletes the link from `new_guid`, so no link goes
/// from a GUID to the GUID that the record holds. Each earlier link to
/// `old_guid` changes to `new_guid`, so each link gives the GUID that the
/// record holds now.
///
/// # Errors
///
/// Returns [`DbError`] if a write fails.
pub(crate) fn write_guid_supersession(
    conn: &Connection,
    old_guid: &str,
    new_guid: &str,
    source_url: &str,
    superseded_at: i64,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM feed_guid_supersessions WHERE old_guid = ?1",
        params![new_guid],
    )?;
    conn.execute(
        "UPDATE feed_guid_supersessions SET new_guid = ?2 WHERE new_guid = ?1",
        params![old_guid, new_guid],
    )?;
    conn.execute(
        "INSERT INTO feed_guid_supersessions \
         (old_guid, new_guid, source_url, superseded_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(old_guid) DO UPDATE SET new_guid = excluded.new_guid, \
         source_url = excluded.source_url, superseded_at = excluded.superseded_at",
        params![old_guid, new_guid, source_url, superseded_at],
    )?;
    Ok(())
}

/// Deletes the link from `feed_guid`, because a record holds that GUID.
///
/// A live record has priority over a link (ADR 0106 §3 gives the link only
/// for an old GUID that no record holds). Each write of a feed row calls
/// this function. The primary and each community node thus delete the same
/// link.
///
/// # Errors
///
/// Returns [`DbError`] if the delete fails.
fn delete_guid_supersession_of_live_feed(
    conn: &Connection,
    feed_guid: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM feed_guid_supersessions WHERE old_guid = ?1",
        params![feed_guid],
    )?;
    Ok(())
}

/// Returns the `feed_guid_supersessions` row of `old_guid`, or `None`.
///
/// `GET /v1/feeds/{old_guid}` calls this to answer `404` with
/// `superseded_by` (ADR 0106 §3; earlier links follow ADR 0052 section 5).
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn get_guid_supersession(
    conn: &Connection,
    old_guid: &str,
) -> Result<Option<GuidSupersessionRow>, DbError> {
    conn.query_row(
        "SELECT old_guid, new_guid, source_url, superseded_at \
         FROM feed_guid_supersessions WHERE old_guid = ?1",
        params![old_guid],
        |row| {
            Ok(GuidSupersessionRow {
                old_guid: row.get(0)?,
                new_guid: row.get(1)?,
                source_url: row.get(2)?,
                superseded_at: row.get(3)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// Returns a source track by GUID, or `None` if it does not exist.
pub fn get_track(conn: &Connection, track_guid: &str) -> Result<Option<Track>, DbError> {
    get_track_by_guid(conn, track_guid)
}

/// Returns staged contributor claims for one entity.
pub fn get_source_contributor_claims_for_entity(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceContributorClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, name, role, role_norm, \
         group_name, href, img, npub, source, extraction_path, observed_at, target_feed_guid, target_feed_url \
         FROM source_contributor_claims \
         WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY position, name, id",
    )?;
    let rows = stmt.query_map(params![entity_type, entity_id], |row| {
        Ok(SourceContributorClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            name: row.get(5)?,
            role: row.get(6)?,
            role_norm: row.get(7)?,
            group_name: row.get(8)?,
            href: row.get(9)?,
            img: row.get(10)?,
            npub: row.get(11)?,
            source: row.get(12)?,
            extraction_path: row.get(13)?,
            observed_at: row.get(14)?,
            target_feed_guid: row.get(15)?,
            target_feed_url: row.get(16)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

pub fn get_effective_source_contributor_claims_for_track(
    conn: &Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Vec<SourceContributorClaim>, DbError> {
    let track_claims =
        get_source_contributor_claims_for_feed_entity(conn, feed_guid, "track", track_guid)?;
    if track_claims.is_empty() {
        get_source_contributor_claims_for_feed_entity(conn, feed_guid, "feed", feed_guid)
    } else {
        Ok(track_claims)
    }
}

pub fn get_source_contributor_claims_for_feed_entity(
    conn: &Connection,
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceContributorClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, name, role, role_norm, \
         group_name, href, img, npub, source, extraction_path, observed_at, target_feed_guid, target_feed_url \
         FROM source_contributor_claims \
         WHERE feed_guid = ?1 AND entity_type = ?2 AND entity_id = ?3 \
         ORDER BY position, name, id",
    )?;
    let rows = stmt.query_map(params![feed_guid, entity_type, entity_id], |row| {
        Ok(SourceContributorClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            name: row.get(5)?,
            role: row.get(6)?,
            role_norm: row.get(7)?,
            group_name: row.get(8)?,
            href: row.get(9)?,
            img: row.get(10)?,
            npub: row.get(11)?,
            source: row.get(12)?,
            extraction_path: row.get(13)?,
            observed_at: row.get(14)?,
            target_feed_guid: row.get(15)?,
            target_feed_url: row.get(16)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

/// Returns staged entity-ID claims for one entity.
pub fn get_source_entity_ids_for_entity(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceEntityIdClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, scheme, value, source, \
         extraction_path, observed_at \
         FROM source_entity_ids \
         WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY position, scheme, value, id",
    )?;
    let rows = stmt.query_map(params![entity_type, entity_id], |row| {
        Ok(SourceEntityIdClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            scheme: row.get(5)?,
            value: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

pub fn get_source_entity_ids_for_feed_entity(
    conn: &Connection,
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceEntityIdClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, scheme, value, source, \
         extraction_path, observed_at \
         FROM source_entity_ids \
         WHERE feed_guid = ?1 AND entity_type = ?2 AND entity_id = ?3 \
         ORDER BY position, scheme, value, id",
    )?;
    let rows = stmt.query_map(params![feed_guid, entity_type, entity_id], |row| {
        Ok(SourceEntityIdClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            scheme: row.get(5)?,
            value: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

/// Returns staged link claims for one entity.
pub fn get_source_entity_links_for_entity(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceEntityLink>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, link_type, url, source, \
         extraction_path, observed_at, label \
         FROM source_entity_links \
         WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY position, link_type, url, id",
    )?;
    let rows = stmt.query_map(params![entity_type, entity_id], |row| {
        Ok(SourceEntityLink {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            link_type: row.get(5)?,
            url: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
            label: row.get(10)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

pub fn get_source_entity_links_for_feed_entity(
    conn: &Connection,
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceEntityLink>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, link_type, url, source, \
         extraction_path, observed_at, label \
         FROM source_entity_links \
         WHERE feed_guid = ?1 AND entity_type = ?2 AND entity_id = ?3 \
         ORDER BY position, link_type, url, id",
    )?;
    let rows = stmt.query_map(params![feed_guid, entity_type, entity_id], |row| {
        Ok(SourceEntityLink {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            link_type: row.get(5)?,
            url: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
            label: row.get(10)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

/// Returns staged release claims for one entity.
pub fn get_source_release_claims_for_entity(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceReleaseClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, claim_type, claim_value, \
         source, extraction_path, observed_at \
         FROM source_release_claims \
         WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY claim_type, position, id",
    )?;
    let rows = stmt.query_map(params![entity_type, entity_id], |row| {
        Ok(SourceReleaseClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            claim_type: row.get(5)?,
            claim_value: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

pub fn get_source_release_claims_for_feed_entity(
    conn: &Connection,
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceReleaseClaim>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, claim_type, claim_value, \
         source, extraction_path, observed_at \
         FROM source_release_claims \
         WHERE feed_guid = ?1 AND entity_type = ?2 AND entity_id = ?3 \
         ORDER BY claim_type, position, id",
    )?;
    let rows = stmt.query_map(params![feed_guid, entity_type, entity_id], |row| {
        Ok(SourceReleaseClaim {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            claim_type: row.get(5)?,
            claim_value: row.get(6)?,
            source: row.get(7)?,
            extraction_path: row.get(8)?,
            observed_at: row.get(9)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

/// Returns staged enclosure variants for one entity.
pub fn get_source_item_enclosures_for_entity(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceItemEnclosure>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, url, mime_type, bytes, rel, \
         title, is_primary, source, extraction_path, observed_at, is_default, bitrate, height, lang, codecs, sources \
         FROM source_item_enclosures \
         WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY position, url, id",
    )?;
    let rows = stmt.query_map(params![entity_type, entity_id], |row| {
        Ok(SourceItemEnclosure {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            url: row.get(5)?,
            mime_type: row.get(6)?,
            bytes: row.get(7)?,
            rel: row.get(8)?,
            title: row.get(9)?,
            is_primary: row.get(10)?,
            source: row.get(11)?,
            extraction_path: row.get(12)?,
            observed_at: row.get(13)?,
            is_default: row.get(14)?,
            bitrate: row.get(15)?,
            height: row.get(16)?,
            lang: row.get(17)?,
            codecs: row.get(18)?,
            sources: enclosure_sources_column(row, 19)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

pub fn get_source_item_enclosures_for_feed_entity(
    conn: &Connection,
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceItemEnclosure>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, url, mime_type, bytes, rel, \
         title, is_primary, source, extraction_path, observed_at, is_default, bitrate, height, lang, codecs, sources \
         FROM source_item_enclosures \
         WHERE feed_guid = ?1 AND entity_type = ?2 AND entity_id = ?3 \
         ORDER BY position, url, id",
    )?;
    let rows = stmt.query_map(params![feed_guid, entity_type, entity_id], |row| {
        Ok(SourceItemEnclosure {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            url: row.get(5)?,
            mime_type: row.get(6)?,
            bytes: row.get(7)?,
            rel: row.get(8)?,
            title: row.get(9)?,
            is_primary: row.get(10)?,
            source: row.get(11)?,
            extraction_path: row.get(12)?,
            observed_at: row.get(13)?,
            is_default: row.get(14)?,
            bitrate: row.get(15)?,
            height: row.get(16)?,
            lang: row.get(17)?,
            codecs: row.get(18)?,
            sources: enclosure_sources_column(row, 19)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

pub fn get_source_item_transcripts_for_entity(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceItemTranscript>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, url, mime_type, language, rel, \
         source, extraction_path, observed_at \
         FROM source_item_transcripts \
         WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY position, url, id",
    )?;
    let rows = stmt.query_map(params![entity_type, entity_id], |row| {
        Ok(SourceItemTranscript {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            url: row.get(5)?,
            mime_type: row.get(6)?,
            language: row.get(7)?,
            rel: row.get(8)?,
            source: row.get(9)?,
            extraction_path: row.get(10)?,
            observed_at: row.get(11)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

pub fn get_source_item_transcripts_for_feed_entity(
    conn: &Connection,
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<SourceItemTranscript>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, feed_guid, entity_type, entity_id, position, url, mime_type, language, rel, \
         source, extraction_path, observed_at \
         FROM source_item_transcripts \
         WHERE feed_guid = ?1 AND entity_type = ?2 AND entity_id = ?3 \
         ORDER BY position, url, id",
    )?;
    let rows = stmt.query_map(params![feed_guid, entity_type, entity_id], |row| {
        Ok(SourceItemTranscript {
            id: row.get(0)?,
            feed_guid: row.get(1)?,
            entity_type: row.get(2)?,
            entity_id: row.get(3)?,
            position: row.get(4)?,
            url: row.get(5)?,
            mime_type: row.get(6)?,
            language: row.get(7)?,
            rel: row.get(8)?,
            source: row.get(9)?,
            extraction_path: row.get(10)?,
            observed_at: row.get(11)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(DbError::from)
}

#[cfg(test)]
mod tests {
    use super::{
        MIGRATIONS, ROUTE_HISTORY_EVENTS_SQL, effective_return_count, migrations_can_advance,
        return_cooldown_end,
    };

    /// musicindex.org request 8: the route history read parsed the payload of
    /// each `track_upserted` event. It must search the indexes of migration
    /// 0048 for both JSON branches.
    #[test]
    fn the_route_history_read_uses_the_payload_indexes() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let conn = super::open_db(dir.path().join("route-history-plan.db"));
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {ROUTE_HISTORY_EVENTS_SQL}"))
            .expect("prepare the plan")
            .query_map(["feed"], |row| row.get::<_, String>(3))
            .expect("read the plan")
            .collect::<Result<_, _>>()
            .expect("plan rows");
        for index in ["idx_events_routes_feed", "idx_events_track_feed"] {
            assert!(
                plan.iter().any(|step| step.contains(index)),
                "ADR 0053 §4 and migration 0048: the route history read must use {index}. \
                 Keep its json_extract expression the same as the index. Plan: {plan:?}"
            );
        }
    }

    #[test]
    fn a_newly_appended_migration_can_run_on_a_fresh_database() {
        assert!(
            migrations_can_advance(0, MIGRATIONS.len()),
            "a fresh database must run every migration"
        );
    }

    #[test]
    fn only_a_recorded_version_above_the_migration_count_is_reported() {
        let total = MIGRATIONS.len();
        let at_count = i64::try_from(total).expect("migration count fits i64");
        assert!(
            migrations_can_advance(at_count, total),
            "version {at_count} equals the migration count: each migration ran, so no error"
        );
        assert!(
            migrations_can_advance(at_count - 1, total),
            "one below the count leaves the newest entry to run"
        );
        assert!(
            !migrations_can_advance(at_count + 1, total),
            "a recorded version above the migration count skips the next appended entry"
        );
    }

    // ADR 0083 section 5: the cooldown of a return.
    // The values of ADR 0083 section 5. An operator can still set them
    // (ADR 0096), so the doubling and the limit are tested with them.
    const C: super::ReturnCooldown = super::ReturnCooldown {
        base_secs: 3_600,
        limit_secs: 604_800,
        reset_secs: 2_592_000,
    };

    // ADR 0096: the operator values replace the ADR 0083 values.
    #[test]
    fn return_cooldown_uses_the_operator_values() {
        let now = 10_000_000;
        let relaxed = super::ReturnCooldown {
            base_secs: 60,
            limit_secs: 3_600,
            reset_secs: 86_400,
        };
        assert_eq!(
            return_cooldown_end(1, Some(now), now, relaxed),
            Some(now + 60)
        );
        assert_eq!(
            return_cooldown_end(3, Some(now), now, relaxed),
            Some(now + 240)
        );
        assert_eq!(
            return_cooldown_end(40, Some(now), now, relaxed),
            Some(now + 3_600),
            "the operator limit applies"
        );
        assert_eq!(
            return_cooldown_end(5, Some(now), now + 86_400, relaxed),
            None,
            "the operator reset applies"
        );
        let off = super::ReturnCooldown {
            base_secs: 0,
            ..relaxed
        };
        assert!(
            return_cooldown_end(5, Some(now), now, off).is_none_or(|end| end <= now),
            "a base of zero gives no active wait"
        );
        let large = super::ReturnCooldown {
            base_secs: i64::MAX,
            limit_secs: i64::MAX,
            reset_secs: i64::MAX,
        };
        assert_eq!(
            return_cooldown_end(i64::MAX, Some(now), now, large),
            Some(i64::MAX),
            "large values must not overflow"
        );
        assert_eq!(
            super::return_cooldown(),
            super::ReturnCooldown {
                base_secs: 60,
                limit_secs: 3_600,
                reset_secs: 86_400,
            },
            "with no variable, the node uses the ADR 0097 defaults"
        );
    }
    #[test]
    fn return_cooldown_gives_the_end_of_the_wait() {
        let now = 10_000_000;
        assert_eq!(return_cooldown_end(0, Some(now), now, C), None, "count 0");
        assert_eq!(
            return_cooldown_end(1, Some(now), now, C),
            Some(now + 3600),
            "after the first return the wait is 1 hour"
        );
        assert_eq!(
            return_cooldown_end(2, Some(now), now, C),
            Some(now + 7200),
            "after the second return the wait is 2 hours"
        );
        assert_eq!(
            return_cooldown_end(3, Some(now), now, C),
            Some(now + 14_400),
            "the wait doubles"
        );
        assert_eq!(
            return_cooldown_end(40, Some(now), now, C),
            Some(now + 604_800),
            "the wait stops at 7 days"
        );
    }

    #[test]
    fn return_cooldown_does_not_overflow_on_a_large_count() {
        let now = 10_000_000;
        assert_eq!(
            return_cooldown_end(i64::MAX, Some(now), now, C),
            Some(now + 604_800),
            "a large count gives the limit"
        );
        assert_eq!(
            return_cooldown_end(1, Some(i64::MAX), i64::MAX, C),
            Some(i64::MAX),
            "a large time must not overflow"
        );
    }

    #[test]
    fn a_future_time_extends_the_wait_and_a_count_of_zero_ends_it() {
        let now = 1_000_000;
        let future = now + 30 * 86_400;
        assert_eq!(
            return_cooldown_end(1, Some(future), now, C),
            Some(future + 3_600),
            "a stored time in the future keeps the wait active past the limit"
        );
        assert_eq!(
            return_cooldown_end(0, Some(future), now, C),
            None,
            "a relocation sets the count to zero, so the wait ends"
        );
    }

    #[test]
    fn return_cooldown_resets_after_30_days() {
        let last = 1_000_000;
        assert_eq!(
            return_cooldown_end(5, Some(last), last + 2_592_000, C),
            None,
            "30 days with no return start the count again"
        );
        assert!(
            return_cooldown_end(5, Some(last), last + 2_591_999, C).is_some(),
            "29 days and 23 hours still count"
        );
        assert_eq!(
            return_cooldown_end(5, None, last, C),
            None,
            "no time, no wait"
        );
        assert_eq!(
            effective_return_count(5, Some(last), last + 2_592_000, C),
            0
        );
        assert_eq!(effective_return_count(5, Some(last), last + 10, C), 5);
    }
}
