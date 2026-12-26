mod common;

use rusqlite::Connection;
use std::sync::{Arc, Mutex};
use stophammer::event::{Event, EventPayload, EventType, RoutesReplacedPayload};
use stophammer::model::{PaymentRoute, RouteType, ValueTimeSplit, ValueTimeSplitForm};

fn seed_pair(conn: &Connection) {
    for feed in ["feed-a", "feed-b"] {
        conn.execute(
            "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, created_at, updated_at) VALUES (?1, ?2, ?1, ?1, 1, 1)",
            rusqlite::params![feed, format!("https://{feed}.example/feed.xml")],
        ).expect("ADR 0039: seed feed for scoped route and VTS checks");
        conn.execute(
            "INSERT INTO tracks (track_guid, feed_guid, title, title_lower, created_at, updated_at) VALUES ('shared-item', ?1, 'Item', 'item', 1, 1)",
            [feed],
        ).expect("ADR 0039: seed same item GUID in each feed");
    }
}

fn route(feed: &str, address: &str) -> PaymentRoute {
    PaymentRoute {
        id: None,
        track_guid: "shared-item".into(),
        feed_guid: feed.into(),
        recipient_name: None,
        route_type: RouteType::Node,
        address: address.into(),
        custom_key: None,
        custom_value: None,
        split: 100,
        fee: false,
        value_type: None,
        value_method: None,
        block_index: None,
    }
}

fn split(feed: &str, address: &str) -> ValueTimeSplit {
    use stophammer::model::ValueTimeSplitRecipient;
    ValueTimeSplit {
        id: None,
        source_feed_guid: feed.into(),
        source_track_guid: "shared-item".into(),
        position: 0,
        form: ValueTimeSplitForm::Local,
        start_time_secs: 0.0,
        duration_secs: None,
        remote_feed_guid: None,
        remote_item_guid: None,
        remote_start_time_secs: None,
        remote_percentage: None,
        chapter_title: None,
        recipients: vec![ValueTimeSplitRecipient {
            recipient_name: None,
            route_type: RouteType::Node,
            address: address.into(),
            custom_key: None,
            custom_value: None,
            split: 100,
            fee: false,
            value_type: None,
            value_method: None,
            block_index: None,
        }],
        created_at: 1,
        value_type: None,
        value_method: None,
        block_index: None,
    }
}

#[test]
fn a_routes_replaced_event_with_no_feed_guid_is_refused() {
    let conn = common::test_db();
    seed_pair(&conn);
    for (feed, address) in [("feed-a", "a-old"), ("feed-b", "b-old")] {
        stophammer::db::replace_payment_routes_for_feed_track(
            &conn,
            feed,
            "shared-item",
            &[route(feed, address)],
        )
        .expect("ADR 0039: seed feed-scoped routes");
    }
    let pool = common::wrap_pool(Arc::new(Mutex::new(conn)));
    let payload = EventPayload::RoutesReplaced(RoutesReplacedPayload {
        track_guid: "shared-item".into(),
        feed_guid: None,
        routes: vec![],
    });
    let payload_json = serde_json::to_string(&RoutesReplacedPayload {
        track_guid: "shared-item".into(),
        feed_guid: None,
        routes: vec![],
    })
    .expect("serialize payload");
    let event = Event {
        event_id: "adr0039-no-feed".into(),
        event_type: EventType::RoutesReplaced,
        payload,
        subject_guid: "shared-item".into(),
        signed_by: String::new(),
        signature: String::new(),
        seq: 1,
        created_at: 1,
        warnings: vec![],
        payload_json,
    };
    let result = stophammer::apply::apply_single_event(&pool, &event);
    let error = result.expect_err("ADR 0039: reject a route replace without a feed");
    assert!(
        error
            .to_string()
            .contains("ADR 0039: a RoutesReplaced event must name its feed_guid."),
        "ADR 0039: the apply must refuse with the feed_guid error of src/apply.rs, got: {error}"
    );
    let conn = pool.writer().lock().expect("lock test database");
    for (feed, address) in [("feed-a", "a-old"), ("feed-b", "b-old")] {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM payment_routes WHERE feed_guid=?1 AND address=?2",
                [feed, address],
                |row| row.get(0),
            )
            .expect("count routes");
        assert_eq!(count, 1, "ADR 0039: refusal keeps routes of each feed");
    }
}

#[test]
fn the_vts_rows_of_one_feed_stay_when_the_other_feed_replaces_its_rows() {
    let conn = common::test_db();
    seed_pair(&conn);
    for (feed, address) in [("feed-a", "a-old"), ("feed-b", "b-old")] {
        stophammer::db::replace_value_time_splits_for_feed_track(
            &conn,
            feed,
            "shared-item",
            &[split(feed, address)],
        )
        .expect("ADR 0039: seed feed-scoped VTS rows");
    }
    stophammer::db::replace_value_time_splits_for_feed_track(
        &conn,
        "feed-a",
        "shared-item",
        &[split("feed-a", "a-new")],
    )
    .expect("replace feed A VTS rows");
    let preserved: (String, String) = conn.query_row(
        "SELECT v.source_feed_guid, r.address FROM value_time_splits v JOIN value_time_split_recipients r ON r.split_id=v.id WHERE v.source_feed_guid='feed-b'",
        [], |row| Ok((row.get(0)?, row.get(1)?)),
    ).expect("read feed B split and recipient");
    assert_eq!(
        preserved,
        ("feed-b".into(), "b-old".into()),
        "ADR 0039: replacing feed A keeps feed B VTS rows and recipients"
    );
}

fn database_at_0071() -> Connection {
    let conn = Connection::open_in_memory().expect("open database");
    let mut paths: Vec<_> = std::fs::read_dir("migrations")
        .expect("read migrations")
        .map(|entry| entry.expect("read migration entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sql"))
        .collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .expect("migration name");
        if name > "0071_source_gone_answer_kind.sql" {
            break;
        }
        let sql = std::fs::read_to_string(path).expect("read migration");
        let foreign_keys_off = sql.lines().next() == Some("-- stophammer: foreign_keys=off");
        if foreign_keys_off {
            conn.execute_batch("PRAGMA foreign_keys=OFF")
                .expect("disable foreign keys");
        }
        conn.execute_batch(&sql)
            .expect("apply migration through 0071");
        if foreign_keys_off {
            conn.execute_batch("PRAGMA foreign_keys=ON")
                .expect("enable foreign keys");
        }
    }
    conn.execute_batch("\
        INSERT INTO feeds (feed_guid, feed_url, title, title_lower, created_at, updated_at) VALUES\
        ('feed-one', 'https://one.example/feed', 'One', 'one', 1, 1),\
        ('feed-two', 'https://two.example/feed', 'Two', 'two', 1, 1),\
        ('feed-three', 'https://three.example/feed', 'Three', 'three', 1, 1);\
        INSERT INTO tracks (track_guid, feed_guid, title, title_lower, created_at, updated_at) VALUES\
        ('single-item', 'feed-one', 'Item', 'item', 1, 1),\
        ('shared-item', 'feed-two', 'Item', 'item', 1, 1),\
        ('shared-item', 'feed-three', 'Item', 'item', 1, 1);")
        .expect("seed legacy tracks");
    conn.execute_batch("\
        INSERT INTO value_time_splits (id, source_feed_guid, source_track_guid, form, start_time_secs, created_at) VALUES\
        (71, NULL, 'single-item', 'local', 0, 1),\
        (72, NULL, 'shared-item', 'local', 0, 1);\
        INSERT INTO value_time_split_recipients (id, split_id, position, route_type, address, split) VALUES\
        (171, 71, 0, 'node', 'single-recipient', 100),\
        (172, 72, 0, 'node', 'shared-recipient', 100);")
        .expect("seed legacy splits and recipients");
    conn
}

fn run_migration_0072(conn: &Connection) {
    conn.execute_batch("PRAGMA foreign_keys=OFF")
        .expect("disable foreign keys");
    conn.execute_batch(include_str!(
        "../migrations/0072_vts_source_feed_not_null.sql"
    ))
    .expect("apply migration 0072");
    conn.execute_batch("PRAGMA foreign_keys=ON")
        .expect("enable foreign keys");
}

#[test]
fn migration_0072_keeps_the_split_ids_and_recipients() {
    let conn = database_at_0071();
    conn.execute("DELETE FROM value_time_splits WHERE id=72", [])
        .expect("remove ambiguous row for this check");
    run_migration_0072(&conn);
    let row: (i64, String, i64) = conn.query_row(
        "SELECT v.id, v.source_feed_guid, r.split_id FROM value_time_splits v JOIN value_time_split_recipients r ON r.split_id=v.id",
        [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).expect("read migrated split and recipient");
    assert_eq!(
        row,
        (71, "feed-one".into(), 71),
        "ADR 0039: migration keeps the split ID and recipient link"
    );
    let insert = conn.execute("INSERT INTO value_time_splits (source_feed_guid, source_track_guid, form, start_time_secs, created_at) VALUES (NULL, 'single-item', 'local', 0, 1)", []);
    assert!(
        insert.is_err(),
        "ADR 0039: migration rejects a NULL source feed"
    );
}

#[test]
fn migration_0072_resolves_a_null_source_feed() {
    let conn = database_at_0071();
    run_migration_0072(&conn);
    let resolved: String = conn
        .query_row(
            "SELECT source_feed_guid FROM value_time_splits WHERE id=71",
            [],
            |row| row.get(0),
        )
        .expect("read resolved row");
    assert_eq!(
        resolved, "feed-one",
        "ADR 0039: migration assigns the only matching feed"
    );
    let rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM value_time_splits WHERE id=72",
            [],
            |row| row.get(0),
        )
        .expect("count ambiguous split");
    let recipients: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM value_time_split_recipients WHERE split_id=72",
            [],
            |row| row.get(0),
        )
        .expect("count ambiguous recipients");
    assert_eq!(
        (rows, recipients),
        (0, 0),
        "ADR 0039: migration deletes ambiguous rows and recipients"
    );
}
