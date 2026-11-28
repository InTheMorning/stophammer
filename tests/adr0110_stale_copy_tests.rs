//! ADR 0110 task 008: stale held feeds retire after counted refusals.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use rusqlite::Connection;
use serde_json::{Value, json};
use stophammer::{
    api,
    node_mediums::{NodeGroups, NodeMediums},
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0110-stale-copy-token";
const GUID: &str = "30000000-0000-4000-8000-000000000001";
const URL: &str = "https://stale.example.test/feed.xml";
const MUSIC_GUID: &str = "30000000-0000-4000-8000-000000000002";
const MUSIC_URL: &str = "https://stale.example.test/music.xml";
const PUBLISHER_GUID: &str = "30000000-0000-4000-8000-000000000003";
const PUBLISHER_URL: &str = "https://stale.example.test/publisher.xml";

fn state(chain_names: &[&str]) -> Arc<api::AppState> {
    let signer = Arc::new(common::temp_signer("adr0110-stale-copy"));
    let chain = verify::build_chain(
        &verify::ChainSpec {
            names: chain_names.iter().map(|name| (*name).to_owned()).collect(),
        },
        TOKEN.into(),
    );
    let vars = HashMap::from([("VERIFIER_CHAIN_PUBLISHER".into(), "feed_guid".into())]);
    let settings = NodeMediums::from_vars(&vars).expect("valid group settings");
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

async fn send(state: &Arc<api::AppState>, payload: Value) -> (StatusCode, Value) {
    let response = api::build_router(Arc::clone(state))
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/ingest/feed")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&payload).expect("serialize payload"),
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
        .expect("read body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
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
            "title": "Stale copy test",
            "raw_medium": medium,
            "explicit": false,
            "feed_payment_routes": [{
                "recipient_name": "Test recipient",
                "route_type": "node",
                "address": "test-node-address",
                "split": 100,
                "fee": false
            }],
            "remote_items": [],
            "tracks": []
        }
    })
}

fn row_count(conn: &Connection, query: &str, guid: &str) -> i64 {
    conn.query_row(query, [guid], |row| row.get(0))
        .expect("count rows")
}

async fn seed_music_async(state: &Arc<api::AppState>) {
    let (status, body) = send(state, payload(GUID, URL, "music", "seed")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["accepted"], true, "{body}");
}

async fn refuse_music(state: &Arc<api::AppState>, hash: &str) -> Value {
    let mut request = payload(GUID, URL, "music", hash);
    request["feed_data"]["feed_payment_routes"] = json!([]);
    let (status, body) = send(state, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["reason"]
            .as_str()
            .unwrap_or_default()
            .starts_with("[v4v_payment]"),
        "{body}"
    );
    body
}

fn backdate_refusal(state: &Arc<api::AppState>, guid: &str) {
    let conn = state.db.writer().lock().expect("lock database");
    conn.execute(
        "UPDATE source_gone_answers SET first_gone_at = ?1 WHERE feed_guid = ?2 AND kind = 'refused'",
        rusqlite::params![stophammer::db::unix_now() - 24 * 60 * 60, guid],
    ).expect("backdate first refusal");
}

#[tokio::test]
async fn two_refusals_a_day_apart_retire_the_feed() {
    let node = state(&["content_hash", "v4v_payment"]);
    seed_music_async(&node).await;
    let first = refuse_music(&node, "missing-routes-one").await;
    assert_eq!(first["retire_pending"], true, "{first}");
    let second = refuse_music(&node, "missing-routes-two").await;
    assert_eq!(second["retire_pending"], true, "{second}");
    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
            GUID
        ),
        1
    );
    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM feed_payment_routes WHERE feed_guid = ?1",
            GUID
        ),
        1
    );

    backdate_refusal(&node, GUID);
    let last = refuse_music(&node, "missing-routes-three").await;
    assert!(last.get("retire_pending").is_none(), "{last}");
    assert_eq!(
        last["events_emitted"].as_array().map(Vec::len),
        Some(1),
        "{last}"
    );
    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
            GUID
        ),
        0
    );
    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM feed_blocks WHERE block_id = ?1",
            GUID
        ),
        0
    );
    let conn = node.db.writer().lock().unwrap();
    let hold_reason: String = conn
        .query_row(
            "SELECT reason FROM retired_source_holds WHERE feed_guid = ?1",
            [GUID],
            |row| row.get(0),
        )
        .expect("read hold");
    assert_eq!(hold_reason, "source_refused");
    let event_reason: String = conn.query_row(
        "SELECT json_extract(payload_json, '$.reason') FROM events WHERE event_type = 'feed_retired' AND subject_guid = ?1",
        [GUID], |row| row.get(0),
    ).expect("read retire event reason");
    assert_eq!(event_reason, "source_refused");
}

#[tokio::test]
async fn only_counted_refusals_count() {
    let node = state(&["content_hash", "v4v_payment"]);
    seed_music_async(&node).await;

    let mut wrong_token = payload(GUID, URL, "music", "wrong-token");
    wrong_token["crawl_token"] = json!("wrong");
    let (_, wrong_token_answer) = send(&node, wrong_token).await;
    assert_eq!(wrong_token_answer["retire_pending"], Value::Null);

    let mut other_url = payload(
        GUID,
        "https://other.example.test/feed.xml",
        "music",
        "other-url",
    );
    other_url["feed_data"]["feed_payment_routes"] = json!([]);
    let (_, other_url_answer) = send(&node, other_url).await;
    assert_eq!(other_url_answer["retire_pending"], Value::Null);

    let mut too_large = payload(GUID, URL, "music", "too-large");
    too_large["feed_data"]["title"] = json!("x".repeat(3 * 1024 * 1024));
    let (status, _) = send(&node, too_large).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM source_gone_answers WHERE feed_guid = ?1",
            GUID
        ),
        0
    );
}

#[tokio::test]
async fn an_accepted_ingest_clears_the_count() {
    let node = state(&["content_hash", "v4v_payment"]);
    seed_music_async(&node).await;
    let first = refuse_music(&node, "missing-routes-one").await;
    assert_eq!(first["retire_pending"], true);
    backdate_refusal(&node, GUID);

    let (status, accepted) = send(&node, payload(GUID, URL, "music", "accepted-again")).await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    assert_eq!(accepted["accepted"], true, "{accepted}");
    assert_eq!(accepted["retire_pending"], Value::Null);

    let next = refuse_music(&node, "missing-routes-after-accept").await;
    assert_eq!(next["retire_pending"], true, "{next}");
    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
            GUID
        ),
        1
    );
    let first_at: i64 = node.db.writer().lock().unwrap().query_row(
        "SELECT first_gone_at FROM source_gone_answers WHERE feed_guid = ?1 AND kind = 'refused'",
        [GUID], |row| row.get(0),
    ).expect("read fresh refusal time");
    assert!(stophammer::db::unix_now() - first_at < 60);
}

#[tokio::test]
async fn a_no_change_answer_clears_the_count() {
    let node = state(&["content_hash", "v4v_payment"]);
    seed_music_async(&node).await;
    refuse_music(&node, "missing-routes-before-no-change").await;
    backdate_refusal(&node, GUID);

    let (status, unchanged) = send(&node, payload(GUID, URL, "music", "seed")).await;
    assert_eq!(status, StatusCode::OK, "{unchanged}");
    assert_eq!(unchanged["no_change"], true, "{unchanged}");
    assert!(unchanged.get("retire_pending").is_none(), "{unchanged}");
    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM source_gone_answers WHERE feed_guid = ?1",
            GUID
        ),
        0
    );

    let next = refuse_music(&node, "missing-routes-after-no-change").await;
    assert_eq!(next["retire_pending"], true, "{next}");
    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
            GUID
        ),
        1
    );
}

fn remote_publisher() -> Value {
    json!({
        "position": 0,
        "medium": "publisher",
        "remote_feed_guid": PUBLISHER_GUID,
        "remote_feed_url": PUBLISHER_URL,
        "rel": null
    })
}

#[tokio::test]
async fn an_unnamed_publisher_feed_retires() {
    let node = state(&["feed_guid"]);
    let mut music = payload(MUSIC_GUID, MUSIC_URL, "music", "music-names-publisher");
    music["feed_data"]["remote_items"] = json!([remote_publisher()]);
    let (status, answer) = send(&node, music).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accepted"], true, "{answer}");

    let (status, answer) = send(
        &node,
        payload(PUBLISHER_GUID, PUBLISHER_URL, "publisher", "publisher-seed"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accepted"], true, "{answer}");

    let (status, answer) = send(
        &node,
        payload(MUSIC_GUID, MUSIC_URL, "music", "music-removes-publisher"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accepted"], true, "{answer}");

    let first = send(
        &node,
        payload(
            PUBLISHER_GUID,
            PUBLISHER_URL,
            "publisher",
            "publisher-first-refusal",
        ),
    )
    .await
    .1;
    assert_eq!(
        first["reason"], "[publisher] publisher_not_named",
        "{first}"
    );
    assert_eq!(first["retire_pending"], true, "{first}");
    backdate_refusal(&node, PUBLISHER_GUID);
    let last = send(
        &node,
        payload(
            PUBLISHER_GUID,
            PUBLISHER_URL,
            "publisher",
            "publisher-second-refusal",
        ),
    )
    .await
    .1;
    assert_eq!(last["reason"], "[publisher] publisher_not_named", "{last}");
    assert_eq!(
        last["events_emitted"].as_array().unwrap().len(),
        1,
        "{last}"
    );
    assert_eq!(
        row_count(
            &node.db.writer().lock().unwrap(),
            "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
            PUBLISHER_GUID
        ),
        0
    );
}

#[tokio::test]
async fn a_counted_refusal_tells_the_crawler() {
    let node = state(&["content_hash", "v4v_payment"]);
    seed_music_async(&node).await;
    let counted = refuse_music(&node, "counted").await;
    assert_eq!(counted["retire_pending"], true, "{counted}");

    let mut wrong_token = payload(GUID, URL, "music", "wrong-token-field");
    wrong_token["crawl_token"] = json!("wrong");
    let (_, other) = send(&node, wrong_token).await;
    assert!(other.get("retire_pending").is_none(), "{other}");

    let accepted = send(&node, payload(GUID, URL, "music", "accepted-field"))
        .await
        .1;
    assert!(accepted.get("retire_pending").is_none(), "{accepted}");
}

#[tokio::test]
async fn a_community_node_applies_the_refusal_retire() {
    let primary = state(&["content_hash", "v4v_payment"]);
    seed_music_async(&primary).await;
    refuse_music(&primary, "refusal-before-community").await;
    backdate_refusal(&primary, GUID);
    refuse_music(&primary, "refusal-retires-for-community").await;

    let events = {
        let conn = primary.db.writer().lock().expect("lock primary database");
        stophammer::db::get_events_since(&conn, 0, 10_000).expect("read primary events")
    };
    let replica = stophammer::db_pool::DbPool::from_writer_only(common::test_db_arc());
    for event in &events {
        stophammer::apply::apply_single_event(&replica, event).expect("apply primary event");
    }
    let conn = replica.writer().lock().expect("lock replica database");
    assert_eq!(
        row_count(
            &conn,
            "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
            GUID
        ),
        0
    );
    assert_eq!(
        row_count(
            &conn,
            "SELECT COUNT(*) FROM retired_source_holds WHERE feed_guid = ?1",
            GUID
        ),
        0
    );
}
