mod common;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};
use stophammer::apply::apply_single_event;
use stophammer::db::{self, FeedBlockKind};
use stophammer::event::{Event, EventPayload, EventType, FeedBlockedPayload};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use stophammer::{
    api,
    node_mediums::{NodeGroups, NodeMediums},
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0113-block-token";
const GUID: &str = "30000000-0000-4000-8000-000000000011";
const URL: &str = "https://adr0113.example.test/feed.xml";

async fn admin_request(
    state: &Arc<api::AppState>,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = api::build_router(Arc::clone(state))
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("X-Admin-Token", "admin")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&body).expect("serialize request"),
                ))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read response")
        .to_bytes();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).expect("parse response")
        },
    )
}

#[tokio::test]
async fn post_blocks_stores_an_allowed_group() {
    let state = ingest_state();
    let (status, row) = admin_request(
        &state,
        Method::POST,
        "/v1/blocks",
        json!({"kind":"guid","value":GUID,"reason":"test","allowed_group":"podcast"}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "ADR 0113: POST must accept a valid group; fix the create block route"
    );
    assert_eq!(
        row["allowed_group"], "podcast",
        "ADR 0113: the answer must carry its group; fix block response construction"
    );
    let (status, listing) = admin_request(&state, Method::GET, "/v1/blocks", Value::Null).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "ADR 0113: block listing must succeed; fix list route auth"
    );
    assert_eq!(
        listing["blocks"][0]["allowed_group"], "podcast",
        "ADR 0113: GET must carry the stored group; fix block listing"
    );
}

#[tokio::test]
async fn post_blocks_refuses_an_unknown_group() {
    let state = ingest_state();
    let (status, _) = admin_request(
        &state,
        Method::POST,
        "/v1/blocks",
        json!({"kind":"guid","value":GUID,"reason":"test","allowed_group":"video"}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "ADR 0113: an unknown group must fail; validate allowed_group"
    );
}

fn ingest_state() -> Arc<api::AppState> {
    let signer = Arc::new(common::temp_signer("adr0113-block-group"));
    let chain = verify::build_chain(&verify::ChainSpec { names: vec![] }, TOKEN.into());
    let settings = NodeMediums::from_vars(&HashMap::new()).expect("valid group settings");
    let groups = Arc::new(NodeGroups::from_settings(&settings, TOKEN));
    Arc::new(api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(common::test_db_arc()),
        chain: Arc::new(chain),
        groups,
        signer: Arc::clone(&signer),
        node_pubkey_hex: signer.pubkey_hex().to_string(),
        admin_token: "admin".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(api::SseRegistry::new()),
        source_gone_hosts: vec![],
        artist_name_cache: stophammer::query::ArtistNameCache::default(),
        skip_ssrf_validation: true,
    })
}

fn payload(guid: &str, url: &str, medium: &str, hash: &str) -> Value {
    json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": hash,
        "feed_data": {
            "feed_guid": guid,
            "title": "ADR 0113 group test",
            "raw_medium": medium,
            "explicit": false,
            "feed_payment_routes": [],
            "remote_items": [],
            "tracks": []
        }
    })
}

async fn send(state: &Arc<api::AppState>, value: Value) -> Value {
    let response = api::build_router(Arc::clone(state))
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/ingest/feed")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&value).expect("serialize ingest"),
                ))
                .expect("build ingest request"),
        )
        .await
        .expect("send ingest request");
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "ADR 0113: the ingest test request must reach the handler; fix the request setup"
    );
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read response")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("parse response")
}

fn insert_block(state: &Arc<api::AppState>, kind: FeedBlockKind, value: &str, group: Option<&str>) {
    let conn = state.db.writer().lock().expect("lock database");
    assert!(
        db::insert_feed_block(
            &conn,
            &stophammer::model::FeedBlock {
                block_id: format!("block-{value}"),
                kind,
                value: value.into(),
                reason: "ADR 0113 test".into(),
                blocked_at: common::now(),
                allowed_group: group.map(str::to_owned),
            }
        )
        .expect("insert ADR 0113 block"),
        "ADR 0113: the block fixture must be inserted; fix the test database setup"
    );
}

#[tokio::test]
async fn a_row_for_music_passes_music_and_musicl() {
    let state = ingest_state();
    insert_block(&state, FeedBlockKind::Guid, GUID, Some("music"));
    for (medium, hash) in [("music", "music"), ("musicL", "musicl")] {
        let answer = send(&state, payload(GUID, URL, medium, hash)).await;
        assert_ne!(
            answer["reason"], "blocked",
            "ADR 0113: an allowed group must pass; fix block medium matching"
        );
    }
}

#[tokio::test]
async fn a_row_for_music_refuses_podcast_and_video() {
    let state = ingest_state();
    insert_block(&state, FeedBlockKind::Guid, GUID, Some("music"));
    for (medium, hash) in [("podcast", "podcast"), ("video", "video")] {
        let answer = send(&state, payload(GUID, URL, medium, hash)).await;
        assert_eq!(
            answer["reason"], "blocked",
            "ADR 0113: an outside group must be blocked; fix block medium matching"
        );
    }
}

#[tokio::test]
async fn a_row_with_no_group_refuses_each_medium() {
    let state = ingest_state();
    insert_block(&state, FeedBlockKind::Guid, GUID, None);
    let answer = send(&state, payload(GUID, URL, "music", "music")).await;
    assert_eq!(
        answer["reason"], "blocked",
        "ADR 0113: a block without a group must still refuse; fix the legacy match rule"
    );
}

#[tokio::test]
async fn a_held_feed_retires_after_two_group_refusals() {
    let state = ingest_state();
    let seeded = send(&state, payload(GUID, URL, "music", "seed")).await;
    assert_eq!(
        seeded["accepted"], true,
        "ADR 0113: the feed must be held before refusal; fix the test setup"
    );
    insert_block(&state, FeedBlockKind::Guid, GUID, Some("podcast"));
    let first = send(&state, payload(GUID, URL, "music", "refusal-one")).await;
    assert_eq!(
        first["reason"], "blocked",
        "ADR 0113: an outside group must be refused; fix the group block"
    );
    assert_eq!(
        first["retire_pending"], true,
        "ADR 0113: a group refusal must be counted; use the counted refusal path"
    );
    {
        let conn = state.db.writer().lock().expect("lock database");
        conn.execute("UPDATE source_gone_answers SET first_gone_at = ?1 WHERE feed_guid = ?2 AND kind = 'refused'", rusqlite::params![db::unix_now() - 24 * 60 * 60, GUID]).expect("backdate first refusal");
    }
    let second = send(&state, payload(GUID, URL, "music", "refusal-two")).await;
    assert_eq!(
        second["reason"], "blocked",
        "ADR 0113: the second group refusal must remain blocked; fix block matching"
    );
    assert!(
        second.get("retire_pending").is_none(),
        "ADR 0113: the second refusal must retire; fix the 24-hour count"
    );
    let conn = state.db.writer().lock().expect("lock database");
    let feeds: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
            [GUID],
            |row| row.get(0),
        )
        .expect("count feeds");
    let blocks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM feed_blocks WHERE block_id = ?1",
            [format!("block-{GUID}")],
            |row| row.get(0),
        )
        .expect("count block rows");
    let reason: String = conn
        .query_row(
            "SELECT reason FROM retired_source_holds WHERE feed_guid = ?1",
            [GUID],
            |row| row.get(0),
        )
        .expect("read retired hold");
    assert_eq!(
        feeds, 0,
        "ADR 0113: the second counted refusal must retire the held feed; fix refusal counting"
    );
    assert_eq!(
        blocks, 1,
        "ADR 0113: retirement must keep the group block row; fix block preservation"
    );
    assert_eq!(
        reason, "source_refused",
        "ADR 0113: counted group refusals must retire as source_refused; fix the refusal path"
    );
}

#[tokio::test]
async fn a_gone_report_matches_a_url_row_with_a_group() {
    let state = ingest_state();
    insert_block(&state, FeedBlockKind::Url, URL, Some("music"));
    let mut request = payload(GUID, URL, "music", "gone");
    request["feed_data"] = Value::Null;
    request["http_status"] = json!(404);
    let answer = send(&state, request).await;
    assert_eq!(
        answer["reason"], "blocked",
        "ADR 0113: a bodyless URL match must refuse; fix URL group matching"
    );
}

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

/// Ingests the test feed so that a retirement has a feed to retire.
async fn seed_feed(state: &Arc<api::AppState>) {
    let seeded = send(state, payload(GUID, URL, "music", "seed")).await;
    assert_eq!(
        seeded["accepted"], true,
        "ADR 0113: the retirement test needs a feed; fix the ingest fixture"
    );
}

#[tokio::test]
async fn a_retirement_writes_two_rows_with_the_group() {
    let state = ingest_state();
    seed_feed(&state).await;
    let (status, _) = admin_request(
        &state,
        Method::DELETE,
        &format!("/v1/feeds/{GUID}?block_except_group=podcast"),
        Value::Null,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "ADR 0113: a retirement with block_except_group must succeed; fix RetireParams"
    );
    let conn = state.db.writer().lock().expect("lock database");
    let rows = db::list_feed_blocks(&conn).expect("list block rows");
    assert_eq!(
        rows.len(),
        2,
        "ADR 0113: a retirement writes a GUID row and a URL row; fix handle_retire_feed"
    );
    for row in &rows {
        assert_eq!(
            row.allowed_group.as_deref(),
            Some("podcast"),
            "ADR 0113: each retirement row holds block_except_group; fix handle_retire_feed"
        );
    }
    let mut stmt = conn
        .prepare("SELECT payload_json FROM events WHERE event_type = 'feed_blocked'")
        .expect("prepare event query");
    let payloads: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .expect("query events")
        .collect::<Result<_, _>>()
        .expect("read events");
    assert_eq!(
        payloads.len(),
        2,
        "ADR 0113: a retirement signs one FeedBlocked event for each row; fix handle_retire_feed"
    );
    for payload_json in &payloads {
        let payload: FeedBlockedPayload =
            serde_json::from_str(payload_json).expect("read FeedBlocked payload");
        assert_eq!(
            payload.allowed_group.as_deref(),
            Some("podcast"),
            "ADR 0113: each FeedBlocked event carries the group; copy the row group into the event"
        );
    }
}

#[tokio::test]
async fn block_except_group_needs_a_block() {
    let state = ingest_state();
    seed_feed(&state).await;
    let (status, _) = admin_request(
        &state,
        Method::DELETE,
        &format!("/v1/feeds/{GUID}?block=false&block_except_group=podcast"),
        Value::Null,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "ADR 0113 §4: block_except_group with block=false must get 400; fix RetireParams"
    );
    let conn = state.db.writer().lock().expect("lock database");
    let feeds: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
            [GUID],
            |row| row.get(0),
        )
        .expect("count feeds");
    assert_eq!(
        feeds, 1,
        "ADR 0113 §4: a refused retirement must not retire the feed; check the query first"
    );
}
