//! ADR 0121: parser refusal reports count toward held-feed retirement.

mod common;

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
};
use tower::ServiceExt;

const TOKEN: &str = "adr0121-token";
const URL: &str = "https://not-a-feed.example.test/feed.xml";
const GUID: &str = "adr0121-feed-guid";
const DAY: i64 = 24 * 60 * 60;

fn setup() -> (Arc<Mutex<rusqlite::Connection>>, axum::Router) {
    let db = common::test_db_arc();
    let signer = Arc::new(common::temp_signer("adr0121-report"));
    let chain = stophammer::verify::build_chain(&stophammer_chain(), TOKEN.into());
    let groups = Arc::new(stophammer_groups(TOKEN));
    let state = stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(Arc::clone(&db)),
        chain: Arc::new(chain),
        groups,
        signer: Arc::clone(&signer),
        node_pubkey_hex: signer.pubkey_hex().to_string(),
        admin_token: "admin".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(stophammer::api::SseRegistry::new()),
        source_gone_hosts: vec![],
        list_copies: stophammer::query::ListCopies::default(),
        skip_ssrf_validation: true,
    };
    (db, stophammer::api::build_router(Arc::new(state)))
}

fn stophammer_chain() -> stophammer::verify::ChainSpec {
    stophammer::verify::ChainSpec {
        names: vec!["content_hash".into(), "v4v_payment".into()],
    }
}

fn stophammer_groups(token: &str) -> stophammer::node_mediums::NodeGroups {
    let vars = HashMap::from([("VERIFIER_CHAIN_PUBLISHER".into(), "feed_guid".into())]);
    let settings = stophammer::node_mediums::NodeMediums::from_vars(&vars).unwrap();
    stophammer::node_mediums::NodeGroups::from_settings(&settings, token)
}

async fn send(app: &axum::Router, payload: Value) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ingest/feed")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn feed_payload() -> Value {
    json!({"canonical_url":URL,"source_url":URL,"crawl_token":TOKEN,"http_status":200,
      "content_hash":"seed","feed_data":{"feed_guid":GUID,"title":"Test feed","raw_medium":"music",
      "explicit":false,"feed_payment_routes":[{"recipient_name":"Test recipient","route_type":"node","address":"test-node-address","split":100,"fee":false}],
      "tracks":[{"track_guid":"track-1","title":"Track","explicit":false}]}})
}

fn report(canonical: &str, status: u16) -> Value {
    json!({"canonical_url":canonical,"source_url":URL,"crawl_token":TOKEN,"http_status":status,
      "content_hash":"","feed_data":null,"parse_error":"missing podcast:guid","redirects":[]})
}

async fn seed(app: &axum::Router) {
    let body = send(app, feed_payload()).await;
    assert_eq!(body["accepted"], true, "ADR 0121: seed held feed");
}
fn backdate(db: &Arc<Mutex<rusqlite::Connection>>, secs: i64) {
    db.lock()
        .unwrap()
        .execute(
            "UPDATE source_gone_answers SET first_gone_at=?1 WHERE feed_guid=?2 AND kind='refused'",
            rusqlite::params![stophammer::db::unix_now() - secs, GUID],
        )
        .unwrap();
}

#[tokio::test]
async fn a_first_report_for_a_held_source_url_is_counted() {
    let (db, app) = setup();
    seed(&app).await;
    let answer = send(&app, report(URL, 200)).await;
    assert_eq!(
        answer["reason"], "source_not_a_feed",
        "ADR 0121 fix: count parser report"
    );
    assert_eq!(
        answer["retire_pending"], true,
        "ADR 0121 fix: mark pending retire"
    );
    let conn = db.lock().unwrap();
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM feeds WHERE feed_guid=?1",
            [GUID],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1,
        "ADR 0121 fix: keep first-report feed"
    );
    assert_eq!(
        conn.query_row(
            "SELECT kind FROM source_gone_answers WHERE feed_guid=?1",
            [GUID],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "refused",
        "ADR 0121 fix: share refusal counter"
    );
}

#[tokio::test]
async fn a_report_after_a_redirect_is_counted() {
    let (db, app) = setup();
    seed(&app).await;
    let mut request = report("https://not-a-feed.example.test/final.xml", 200);
    request["redirects"] = json!([{"url":URL,"status":301}]);
    let answer = send(&app, request).await;
    assert_eq!(
        answer["reason"], "source_not_a_feed",
        "ADR 0121 fix: count redirected report"
    );
    assert_eq!(
        answer["retire_pending"], true,
        "ADR 0121 fix: mark redirected report pending"
    );
    assert_eq!(
        db.lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM source_gone_answers WHERE feed_guid=?1",
                [GUID],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1,
        "ADR 0121 fix: redirect does not prevent count"
    );
}

#[tokio::test]
async fn a_second_report_24_hours_later_retires_the_feed() {
    let (db, app) = setup();
    seed(&app).await;
    let _ = send(&app, report(URL, 200)).await;
    backdate(&db, DAY);
    let answer = send(&app, report(URL, 200)).await;
    assert_eq!(
        answer["reason"], "source_not_a_feed",
        "ADR 0121 fix: retire after 24 hours"
    );
    let conn = db.lock().unwrap();
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM feeds WHERE feed_guid=?1",
            [GUID],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0,
        "ADR 0121 fix: remove retired feed"
    );
    let event: String = conn
        .query_row(
            "SELECT payload_json FROM events WHERE event_type='feed_retired'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        event.contains("source_not_a_feed"),
        "ADR 0121 fix: event has report reason"
    );
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM feed_blocks", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0,
        "ADR 0121 fix: write no block"
    );
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM retired_source_holds WHERE feed_guid=?1",
            [GUID],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1,
        "ADR 0121 fix: hold retired GUID"
    );
}

#[tokio::test]
async fn a_second_report_before_24_hours_does_not_retire() {
    let (db, app) = setup();
    seed(&app).await;
    let _ = send(&app, report(URL, 200)).await;
    backdate(&db, DAY - 1);
    let answer = send(&app, report(URL, 200)).await;
    assert_eq!(
        answer["retire_pending"], true,
        "ADR 0121 fix: retain pending status before 24 hours"
    );
    assert_eq!(
        db.lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM feeds WHERE feed_guid=?1",
                [GUID],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1,
        "ADR 0121 fix: do not retire early"
    );
}

#[tokio::test]
async fn a_report_for_a_url_that_is_not_held_changes_nothing() {
    let (_, app) = setup();
    let answer = send(&app, report(URL, 200)).await;
    assert_eq!(
        answer["reason"], "source_not_a_feed_ignored",
        "ADR 0121 fix: ignore unknown source URL"
    );
}

#[tokio::test]
async fn a_refusal_and_a_report_add_to_the_same_count() {
    let (db, app) = setup();
    seed(&app).await;
    let mut refusal = feed_payload();
    refusal["content_hash"] = json!("refused");
    refusal["feed_data"]["feed_payment_routes"] = json!([]);
    let _ = send(&app, refusal).await;
    backdate(&db, DAY);
    let answer = send(&app, report(URL, 200)).await;
    assert_eq!(
        answer["reason"], "source_not_a_feed",
        "ADR 0121 fix: refusal shares count and retires"
    );
    assert_eq!(
        db.lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM feeds WHERE feed_guid=?1",
                [GUID],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0,
        "ADR 0121 fix: shared count retires feed"
    );
}

#[tokio::test]
async fn a_404_report_keeps_the_rule_of_adr_0067() {
    let (_, app) = setup();
    let answer = send(&app, report(URL, 404)).await;
    assert_eq!(
        answer["reason"], "source_gone_ignored",
        "ADR 0121 fix: 404 stays under ADR 0067"
    );
}
