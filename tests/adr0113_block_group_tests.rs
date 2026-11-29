mod common;

use stophammer::apply::apply_single_event;
use stophammer::db::{self, FeedBlockKind};
use stophammer::event::{Event, EventPayload, EventType, FeedBlockedPayload};

#[test]
fn a_community_node_stores_the_allowed_group() {
    let pool = common::test_db_pool_memory();
    let payload = FeedBlockedPayload {
        block_id: "adr0113-block".into(),
        kind: FeedBlockKind::Guid,
        value: "adr0113-guid".into(),
        reason: "test".into(),
        blocked_at: common::now(),
        allowed_group: Some("music".into()),
    };
    let payload_json = serde_json::to_string(&payload).expect("serialize FeedBlockedPayload");
    let event = Event {
        event_id: "adr0113-event".into(),
        event_type: EventType::FeedBlocked,
        payload: EventPayload::FeedBlocked(payload),
        subject_guid: "adr0113-block".into(),
        signed_by: "node".into(),
        signature: "signature".into(),
        seq: 1,
        created_at: common::now(),
        warnings: vec![],
        payload_json,
    };

    apply_single_event(&pool, &event).expect("apply ADR 0113 FeedBlocked event");
    let conn = pool.writer();
    let conn = conn.lock().expect("lock test database");
    let rows = db::list_feed_blocks(&conn).expect("list block rows");
    assert_eq!(
        rows[0].allowed_group.as_deref(),
        Some("music"),
        "ADR 0113: applying a FeedBlocked event must store allowed_group; fix the FeedBlocked apply path"
    );
}

#[test]
fn a_feed_blocked_payload_with_no_group_keeps_its_json() {
    let payload = FeedBlockedPayload {
        block_id: "b".into(),
        kind: FeedBlockKind::Guid,
        value: "g".into(),
        reason: "r".into(),
        blocked_at: 1,
        allowed_group: None,
    };
    let actual = serde_json::to_string(&payload).expect("serialize payload");
    assert_eq!(
        actual, r#"{"block_id":"b","kind":"guid","value":"g","reason":"r","blocked_at":1}"#,
        "ADR 0113: a missing group must preserve the prior JSON; fix the serde field attributes"
    );
}

#[test]
fn a_payload_of_an_earlier_node_reads_with_no_group() {
    let payload: FeedBlockedPayload = serde_json::from_str(
        r#"{"block_id":"b","kind":"guid","value":"g","reason":"r","blocked_at":1}"#,
    )
    .expect("read earlier payload");
    assert_eq!(
        payload.allowed_group, None,
        "ADR 0113: an earlier payload must read with no group; add the serde default"
    );
}

#[test]
fn the_migration_refuses_an_unknown_group() {
    let conn = common::test_db();
    let result = conn.execute(
        "INSERT INTO feed_blocks (block_id, kind, value, reason, blocked_at, allowed_group) VALUES ('b', 'guid', 'g', 'r', 1, 'video')",
        [],
    );
    assert!(
        result.is_err(),
        "ADR 0113: the migration must reject an unknown group; fix the allowed_group CHECK constraint"
    );
}
