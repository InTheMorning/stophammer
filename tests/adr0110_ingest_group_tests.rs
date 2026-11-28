//! ADR 0110 task 003: the ingest handler selects a group chain and limits.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use rusqlite::Connection;
use serde_json::{Value, json};
use stophammer::{
    api,
    node_mediums::{NodeGroups, NodeMediums},
    verify,
};
use stophammer_parser::medium_group::MediumGroup;
use tower::ServiceExt;

const TOKEN: &str = "adr0110-ingest-group-token";

fn state(with_podcast: bool) -> Arc<api::AppState> {
    let signer = Arc::new(common::temp_signer("adr0110-ingest-group-signer"));
    let spec = verify::ChainSpec::parse_checked(verify::ChainSpec::DEFAULT)
        .expect("default music chain is valid");
    let chain = Arc::new(verify::build_chain(&spec, TOKEN.into()));
    let groups = if with_podcast {
        let vars = HashMap::from([
            ("NODE_MEDIUMS".into(), "music,podcast".into()),
            ("VERIFIER_CHAIN_PODCAST".into(), "feed_guid".into()),
        ]);
        let settings = NodeMediums::from_vars(&vars).expect("valid group settings");
        Arc::new(NodeGroups::from_settings(&settings, TOKEN))
    } else {
        Arc::new(NodeGroups::default())
    };
    Arc::new(api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(common::test_db_arc()),
        chain,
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

async fn send_body(
    state: Arc<api::AppState>,
    method: http::Method,
    uri: &str,
    body: Vec<u8>,
) -> (http::StatusCode, Vec<u8>) {
    let response = api::build_router(state)
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec();
    (status, body)
}

async fn send(state: Arc<api::AppState>, payload: Value) -> (http::StatusCode, Value) {
    let (status, body) = send_body(
        state,
        http::Method::POST,
        "/ingest/feed",
        serde_json::to_vec(&payload).expect("serialize"),
    )
    .await;
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn feed_payload(medium: Option<&str>) -> Value {
    json!({
        "canonical_url": "https://example.test/feed.xml",
        "source_url": "https://example.test/feed.xml",
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": "group-test-hash",
        "feed_data": {
            "feed_guid": "00000000-0000-0000-0000-000000000001",
            "title": "Group test",
            "raw_medium": medium,
            "explicit": false,
            "tracks": [],
            "remote_items": []
        }
    })
}

fn music_payload() -> Value {
    let mut payload = feed_payload(Some("music"));
    payload["feed_data"]["feed_payment_routes"] = json!([{
        "recipient_name": "Test recipient",
        "route_type": "node",
        "address": "test-node-address",
        "split": 100,
        "fee": false
    }]);
    payload
}

fn track_payload(guid: &str) -> Value {
    json!({
        "track_guid": guid,
        "title": "Group test track",
        "explicit": false
    })
}

fn ingest_body(mut payload: Value, track_count: usize, padding_bytes: usize) -> Vec<u8> {
    let group_offset = if payload["feed_data"]["raw_medium"] == "podcast" {
        100_000
    } else {
        200_000
    };
    payload["content_hash"] = json!(format!("limits-{track_count}-{padding_bytes}"));
    payload["feed_data"]["feed_guid"] = json!(format!(
        "00000000-0000-0000-0000-{:012}",
        group_offset + track_count
    ));
    payload["feed_data"]["tracks"] = Value::Array(
        (0..track_count)
            .map(|index| track_payload(&format!("track-{index}")))
            .collect(),
    );
    payload["padding"] = Value::String("x".repeat(padding_bytes));
    serde_json::to_vec(&payload).expect("serialize")
}

#[tokio::test]
async fn the_podcast_group_has_its_limits() {
    let state = state(true);

    let accepted_podcast_body = ingest_body(feed_payload(Some("podcast")), 501, 3 * 1024 * 1024);
    let (status, _) = send_body(
        Arc::clone(&state),
        http::Method::POST,
        "/ingest/feed",
        accepted_podcast_body,
    )
    .await;
    assert_eq!(status, http::StatusCode::OK);

    let oversized_podcast_item_count = ingest_body(feed_payload(Some("podcast")), 5_001, 0);
    let (status, _) = send_body(
        Arc::clone(&state),
        http::Method::POST,
        "/ingest/feed",
        oversized_podcast_item_count,
    )
    .await;
    assert_eq!(status, http::StatusCode::BAD_REQUEST);

    let oversized_podcast = ingest_body(feed_payload(Some("podcast")), 0, 16 * 1024 * 1024);
    let (status, _) = send_body(
        Arc::clone(&state),
        http::Method::POST,
        "/ingest/feed",
        oversized_podcast,
    )
    .await;
    assert_eq!(status, http::StatusCode::PAYLOAD_TOO_LARGE);

    let oversized_music = ingest_body(music_payload(), 0, 2 * 1024 * 1024);
    let (status, _) = send_body(
        Arc::clone(&state),
        http::Method::POST,
        "/ingest/feed",
        oversized_music,
    )
    .await;
    assert_eq!(status, http::StatusCode::PAYLOAD_TOO_LARGE);

    let music_with_501_items = ingest_body(music_payload(), 501, 0);
    let (status, _) = send_body(
        state,
        http::Method::POST,
        "/ingest/feed",
        music_with_501_items,
    )
    .await;
    assert_eq!(status, http::StatusCode::BAD_REQUEST);
}

fn row_count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0))
        .expect("count rows")
}

fn feed_count(state: &api::AppState) -> i64 {
    let writer = state.db.writer().lock().expect("lock database");
    row_count(&writer, "SELECT COUNT(*) FROM feeds")
}

fn track_count(state: &api::AppState, guid: &str) -> i64 {
    let writer = state.db.writer().lock().expect("lock database");
    writer
        .query_row(
            "SELECT COUNT(*) FROM tracks WHERE feed_guid = ?1",
            [guid],
            |row| row.get(0),
        )
        .expect("count tracks")
}

fn medium_group(state: &api::AppState, guid: &str) -> Option<String> {
    let writer = state.db.writer().lock().expect("lock database");
    writer
        .query_row(
            "SELECT medium_group FROM feeds WHERE feed_guid = ?1",
            [guid],
            |row| row.get(0),
        )
        .expect("read feed group")
}

#[tokio::test]
async fn a_music_node_refuses_a_podcast() {
    let state = state(false);
    let chain = format!("{:?}", state.chain);
    assert!(chain.contains("medium_music"));
    assert!(chain.contains("v4v_payment"));

    let (music_status, music_body) = send(Arc::clone(&state), music_payload()).await;
    assert_eq!(music_status, http::StatusCode::OK);
    assert_eq!(music_body["accepted"], true);

    let before = feed_count(&state);
    let (status, body) = send(Arc::clone(&state), feed_payload(Some("podcast"))).await;
    assert_eq!(status, http::StatusCode::OK);
    assert!(
        body["reason"]
            .as_str()
            .expect("reason")
            .starts_with("[medium_group]")
    );
    assert_eq!(feed_count(&state), before);
}

#[tokio::test]
async fn a_feed_of_no_group_is_refused() {
    let state = state(true);
    let before = feed_count(&state);
    for medium in [None, Some("video")] {
        let (status, body) = send(Arc::clone(&state), feed_payload(medium)).await;
        assert_eq!(status, http::StatusCode::OK);
        assert!(
            body["reason"]
                .as_str()
                .expect("reason")
                .starts_with("[medium_group]")
        );
        assert_eq!(feed_count(&state), before);
    }
}

#[tokio::test]
async fn a_podcast_runs_its_own_chain() {
    let state = state(true);
    let music_chain = format!("{:?}", state.chain);
    assert!(music_chain.contains("medium_music"));
    assert!(music_chain.contains("v4v_payment"));

    let (status, body) = send(state, feed_payload(Some("podcast"))).await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(body["accepted"], true);
}

#[tokio::test]
async fn each_group_applies_its_limits() {
    let mut too_many = music_payload();
    too_many["feed_data"]["tracks"] = Value::Array(
        (0..501)
            .map(|index| track_payload(&format!("track-{index}")))
            .collect(),
    );
    let (status, _) = send(state(false), too_many).await;
    assert_eq!(status, http::StatusCode::BAD_REQUEST);

    let mut large = music_payload();
    large["feed_data"]["title"] = Value::String("x".repeat(2 * 1024 * 1024));
    let (status, _) = send(state(true), large).await;
    assert_eq!(status, http::StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn other_routes_keep_the_body_limit() {
    let body = vec![b' '; 3 * 1024 * 1024];
    let (status, _) = send_body(state(true), http::Method::POST, "/sync/register", body).await;
    assert_eq!(status, http::StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn a_medium_change_moves_the_feed_to_its_group() {
    let state = state(true);
    let guid = "00000000-0000-0000-0000-000000000001";
    let mut music = music_payload();
    music["feed_data"]["tracks"] = json!([track_payload("track-one")]);
    let (status, body) = send(Arc::clone(&state), music).await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(body["accepted"], true);
    assert_eq!(medium_group(&state, guid).as_deref(), Some("music"));
    let before = track_count(&state, guid);
    assert_eq!(before, 1);

    let mut podcast = feed_payload(Some("podcast"));
    podcast["content_hash"] = json!("group-test-hash-podcast");
    podcast["feed_data"]["tracks"] = json!([track_payload("track-one")]);
    let (status, body) = send(Arc::clone(&state), podcast).await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(body["accepted"], true);
    assert_eq!(medium_group(&state, guid).as_deref(), Some("podcast"));
    assert_eq!(track_count(&state, guid), before);
}

#[test]
fn the_default_groups_hold_music_only() {
    let groups = NodeGroups::default();
    assert!(groups.holds(MediumGroup::Music));
    assert!(!groups.holds(MediumGroup::Podcast));
}
