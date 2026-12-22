// ADR 0053 §1: a block on a redirect hop rejects the submission.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
};

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use stophammer::{api, db, db_pool::DbPool, query, verify};
use tower::ServiceExt;

const ADMIN_TOKEN: &str = "adr0053-ingest-guard-admin";
const CRAWL_TOKEN: &str = "adr0053-ingest-guard-crawler";
const FEED_GUID: &str = "adr0053-ingest-guard-feed";
const SOURCE: &str = "https://feeds.example/source.xml";
const DESTINATION: &str = "https://feeds.example/destination.xml";

fn test_app_state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<api::AppState> {
    let signer = Arc::new(common::temp_signer("adr0053-ingest-guard"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = verify::ChainSpec {
        names: vec!["content_hash".to_string()],
    };
    let chain = verify::build_chain(&spec, CRAWL_TOKEN.to_string());

    Arc::new(api::AppState {
        db: DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: ADMIN_TOKEN.to_string(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(api::PushQueue::default()),
        sse_registry: Arc::new(api::SseRegistry::new()),
        skip_ssrf_validation: true,
        groups: Arc::default(),
        list_copies: query::ListCopies::default(),
    })
}

fn ingest_payload(source_url: &str, canonical_url: &str, content_hash: &str) -> Value {
    json!({
        "source_url": source_url,
        "canonical_url": canonical_url,
        "crawl_token": CRAWL_TOKEN,
        "http_status": 200,
        "content_hash": content_hash,
        "feed_data": {
            "feed_guid": FEED_GUID,
            "title": "Original Title",
            "raw_medium": "music",
            "explicit": false,
            "tracks": [{
                "track_guid": "track-01",
                "title": "Track One",
                "explicit": false
            }]
        }
    })
}

async fn post(app: axum::Router, uri: &str, payload: &Value) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("Content-Type", "application/json");
    if uri == "/v1/blocks" {
        request = request.header("X-Admin-Token", ADMIN_TOKEN);
    }
    let response = app
        .oneshot(
            request
                .body(Body::from(serde_json::to_vec(payload).expect("serialize")))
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
    (status, serde_json::from_slice(&bytes).expect("parse JSON"))
}

#[tokio::test]
async fn a_block_on_an_intermediate_redirect_hop_rejects_ingest() {
    let db = common::test_db_arc();
    let app = api::build_router(test_app_state(Arc::clone(&db)));
    let blocked_url = "https://feeds.example/intermediate.xml";
    let (status, body) = post(
        app.clone(),
        "/v1/blocks",
        &json!({"kind": "url", "value": blocked_url, "reason": "Test block"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let mut payload = ingest_payload(SOURCE, DESTINATION, "redirect-body");
    payload["redirects"] = json!([
        {"url": SOURCE, "status": 301},
        {"url": blocked_url, "status": 308}
    ]);
    let (status, body) = post(app, "/ingest/feed", &payload).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["accepted"], false, "{body}");
    assert_eq!(body["reason"], "blocked", "{body}");
    assert_eq!(body["events_emitted"], json!([]), "{body}");
    let conn = db.lock().expect("lock database");
    assert!(db::get_feed(&conn, FEED_GUID).expect("read feed").is_none());
}
