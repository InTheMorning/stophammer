mod common;

use rusqlite::params;

// ---------------------------------------------------------------------------
// Helper: insert a feed or a track. ADR 0034 §11: `feeds` and `tracks` carry
// no artist credit.
// ---------------------------------------------------------------------------

/// Insert a minimal feed and return its `feed_guid`.
fn insert_feed(conn: &rusqlite::Connection, guid: &str) -> String {
    let now = common::now();
    conn.execute(
        "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        params![
            guid,
            format!("https://example.com/{guid}"),
            "Test Feed",
            "test feed",
            now,
        ],
    )
    .unwrap();
    guid.to_string()
}

/// Insert a minimal track and return its `track_guid`.
fn insert_track(conn: &rusqlite::Connection, track_guid: &str, feed_guid: &str) -> String {
    let now = common::now();
    conn.execute(
        "INSERT INTO tracks (track_guid, feed_guid, title, title_lower, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        params![track_guid, feed_guid, "Test Track", "test track", now],
    )
    .unwrap();
    track_guid.to_string()
}

// ---------------------------------------------------------------------------
// ADR 0034 §11 — 2026-09-28: `artists` and `artist_credit_name` are dropped,
// and a feed no longer joins to an artist through a credit. The test
// `artist_with_no_feeds` read that join and is removed with it.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 2. Feed with no tracks
// ---------------------------------------------------------------------------

#[test]
fn feed_with_no_tracks() {
    let conn = common::test_db();
    insert_feed(&conn, "feed-empty");

    let track_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tracks WHERE feed_guid = 'feed-empty'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(track_count, 0);

    // LEFT JOIN from feed to tracks returns the feed with NULL track fields.
    let mut stmt = conn
        .prepare(
            "SELECT f.feed_guid, t.track_guid
             FROM feeds f
             LEFT JOIN tracks t ON t.feed_guid = f.feed_guid
             WHERE f.feed_guid = 'feed-empty'",
        )
        .unwrap();
    let results: Vec<(String, Option<String>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, "feed-empty");
    assert!(
        results[0].1.is_none(),
        "track_guid should be NULL for feed with no tracks"
    );
}

// ---------------------------------------------------------------------------
// 3. Duplicate event idempotent (INSERT OR IGNORE)
// ---------------------------------------------------------------------------

#[test]
fn duplicate_event_idempotent() {
    let conn = common::test_db();
    let now = common::now();

    // Insert first event.
    conn.execute(
        "INSERT INTO events (event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at)
         VALUES ('evt-dup-reg', 'feed.created', '{\"title\":\"original\"}', 'feed-001', 'node-a', 'sig-a', 1, ?1)",
        params![now],
    )
    .unwrap();

    // Insert same event_id with INSERT OR IGNORE — should be a no-op.
    conn.execute(
        "INSERT OR IGNORE INTO events (event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at)
         VALUES ('evt-dup-reg', 'feed.updated', '{\"title\":\"modified\"}', 'feed-001', 'node-a', 'sig-b', 2, ?1)",
        params![now],
    )
    .unwrap();

    // Only one event should exist.
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE event_id = 'evt-dup-reg'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);

    // Original payload should be preserved (not overwritten by the second insert).
    let payload: String = conn
        .query_row(
            "SELECT payload_json FROM events WHERE event_id = 'evt-dup-reg'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(payload, "{\"title\":\"original\"}");

    // Seq should remain 1.
    let seq: i64 = conn
        .query_row(
            "SELECT seq FROM events WHERE event_id = 'evt-dup-reg'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(seq, 1);
}

// ---------------------------------------------------------------------------
// ADR 0034 §11 — 2026-09-28: `artist_credit` is dropped from the current
// schema. `artist_credit_display_name_duplicates_rejected_for_null_scope`
// tested its unique index; `tests/db_tests.rs`'s
// `migrations_dedup_legacy_null_scoped_artist_credits` still covers that
// index's history by replaying the historical migration files. The
// current-schema copy of the test is removed with the table.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 5. Feed payment routes replaced
// ---------------------------------------------------------------------------

#[test]
fn feed_payment_routes_replaced() {
    let conn = common::test_db();
    let fg = insert_feed(&conn, "feed-fpr-reg");

    // Insert initial routes.
    conn.execute(
        "INSERT INTO feed_payment_routes (feed_guid, recipient_name, route_type, address, split)
         VALUES (?1, 'Original Host', 'keysend', 'node-original', 80)",
        params![&fg],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO feed_payment_routes (feed_guid, recipient_name, route_type, address, split)
         VALUES (?1, 'Original App', 'keysend', 'node-app-original', 20)",
        params![&fg],
    )
    .unwrap();

    let initial_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM feed_payment_routes WHERE feed_guid = ?1",
            params![&fg],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(initial_count, 2);

    // Replace: delete all, then insert new set.
    conn.execute(
        "DELETE FROM feed_payment_routes WHERE feed_guid = ?1",
        params![&fg],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO feed_payment_routes (feed_guid, recipient_name, route_type, address, split)
         VALUES (?1, 'New Host', 'keysend', 'node-new-host', 90)",
        params![&fg],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO feed_payment_routes (feed_guid, recipient_name, route_type, address, split)
         VALUES (?1, 'New App', 'keysend', 'node-new-app', 10)",
        params![&fg],
    )
    .unwrap();

    // Verify old routes are gone.
    let old_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM feed_payment_routes WHERE feed_guid = ?1 AND recipient_name LIKE 'Original%'",
            params![&fg],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(old_count, 0, "old routes should be deleted");

    // Verify new routes are present.
    let mut stmt = conn
        .prepare(
            "SELECT recipient_name, address, split FROM feed_payment_routes WHERE feed_guid = ?1 ORDER BY split DESC",
        )
        .unwrap();
    let routes: Vec<(String, String, i64)> = stmt
        .query_map(params![&fg], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(routes.len(), 2);
    assert_eq!(routes[0].0, "New Host");
    assert_eq!(routes[0].1, "node-new-host");
    assert_eq!(routes[0].2, 90);
    assert_eq!(routes[1].0, "New App");
    assert_eq!(routes[1].1, "node-new-app");
    assert_eq!(routes[1].2, 10);
}

// ---------------------------------------------------------------------------
// 6. Value time splits ordering
// ---------------------------------------------------------------------------

#[test]
fn value_time_splits_ordering() {
    let conn = common::test_db();
    let now = common::now();

    let fg = insert_feed(&conn, "feed-vts-ord");
    let tg = insert_track(&conn, "track-vts-ord", &fg);

    // Insert VTS entries with non-sequential start_time_secs (out of order).
    let times = [120, 0, 60, 240, 180];
    for (i, &start) in times.iter().enumerate() {
        conn.execute(
            "INSERT INTO value_time_splits (source_feed_guid, source_track_guid, start_time_secs, duration_secs, remote_feed_guid, remote_item_guid, form, created_at)
             VALUES (?6, ?1, ?2, 60, ?3, ?4, 'remote', ?5)",
            params![&tg, start, format!("remote-feed-{i}"), format!("remote-item-{i}"), now, fg],
        )
        .unwrap();
    }

    // Query ordered by start_time_secs.
    let mut stmt = conn
        .prepare(
            "SELECT start_time_secs FROM value_time_splits
             WHERE source_track_guid = ?1
             ORDER BY start_time_secs ASC",
        )
        .unwrap();
    let ordered: Vec<f64> = stmt
        .query_map(params![&tg], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();

    assert_eq!(ordered, vec![0.0, 60.0, 120.0, 180.0, 240.0]);
}

// ---------------------------------------------------------------------------
// ADR 0034 §11 — 2026-09-28: `external_ids` is dropped from the current
// schema. `external_id_cross_entity` tested that table directly and is
// removed with it.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 9. Large batch insert (100 feeds)
// ---------------------------------------------------------------------------

#[test]
fn large_batch_insert() {
    let conn = common::test_db();
    let now = common::now();

    // Insert 100 feeds in a loop. ADR 0034 §11: `feeds` carries no artist
    // credit.
    for i in 0..100 {
        let guid = format!("feed-batch-{i:04}");
        conn.execute(
            "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![
                &guid,
                format!("https://example.com/batch/{i}"),
                format!("Batch Album {i}"),
                format!("batch album {i}"),
                now,
            ],
        )
        .unwrap();
    }

    // Verify all 100 are queryable.
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM feeds WHERE feed_guid LIKE 'feed-batch-%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 100);

    // Spot-check a few by index.
    let first: String = conn
        .query_row(
            "SELECT title FROM feeds WHERE feed_guid = 'feed-batch-0000'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(first, "Batch Album 0");

    let last: String = conn
        .query_row(
            "SELECT title FROM feeds WHERE feed_guid = 'feed-batch-0099'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(last, "Batch Album 99");

    let middle: String = conn
        .query_row(
            "SELECT title FROM feeds WHERE feed_guid = 'feed-batch-0050'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(middle, "Batch Album 50");
}

// ---------------------------------------------------------------------------
// 10. Event seq monotonic
// ---------------------------------------------------------------------------

#[test]
fn event_seq_monotonic() {
    let conn = common::test_db();
    let now = common::now();

    // Insert 5 events with explicit seq values.
    for i in 1..=5 {
        conn.execute(
            "INSERT INTO events (event_id, event_type, payload_json, subject_guid, signed_by, signature, seq, created_at)
             VALUES (?1, 'feed.created', '{}', ?2, 'node-mono', 'sig-mono', ?3, ?4)",
            params![format!("evt-mono-{i}"), format!("feed-mono-{i}"), i, now],
        )
        .unwrap();
    }

    // Verify seq values are strictly monotonic (1, 2, 3, 4, 5).
    let mut stmt = conn
        .prepare("SELECT seq FROM events WHERE event_id LIKE 'evt-mono-%' ORDER BY seq ASC")
        .unwrap();
    let seqs: Vec<i64> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(seqs, vec![1, 2, 3, 4, 5]);

    // Verify strict monotonicity: each seq is exactly one greater than the previous.
    for window in seqs.windows(2) {
        assert_eq!(
            window[1] - window[0],
            1,
            "seq values should increase by exactly 1: got {} -> {}",
            window[0],
            window[1]
        );
    }
}
