// Issue-WRITE-AMP: an ingest writes an event only for a layer that changed.
//
// Audit of 2026-12-22: the compare of a claim layer read the stored rows and
// the new rows by position, and the two lists had different sequences. A
// layer with no change then counted as changed.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

fn test_app_state_with_crawl_token(
    db: Arc<Mutex<rusqlite::Connection>>,
    crawl_token: &str,
) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-write-amp-claims-signer"));
    let pubkey = signer.pubkey_hex().to_string();

    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, crawl_token.to_string());

    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-admin-token".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(stophammer::api::SseRegistry::new()),
        skip_ssrf_validation: true,
        groups: Arc::default(),
        list_copies: stophammer::query::ListCopies::default(),
    })
}

async fn body_json(resp: axum::response::Response) -> serde_json::Value {
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("parse json")
}

async fn ingest(app: axum::Router, payload: &serde_json::Value) {
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ingest/feed")
                .header("Content-Type", "application/json")
                .body(Body::from(serde_json::to_vec(payload).expect("serialize")))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = resp.status();
    let body = body_json(resp).await;
    assert!(
        status.is_success(),
        "ingest must succeed, got {status}: {body}"
    );
}

/// A feed with each text field and two tracks. The track GUIDs are not in
/// alphabetical sequence, so the body order and the stored order differ.
fn payload(crawl_token: &str, content_hash: &str) -> serde_json::Value {
    let track = |guid: &str, title: &str| {
        serde_json::json!({
            "track_guid": guid,
            "title": title,
            "pub_date": 1_672_732_800,
            "description": "A track text",
            "language": "en",
            "image_url": "https://example.com/track.jpg",
            "enclosure_url": format!("https://example.com/{guid}.mp3"),
            "enclosure_type": "audio/mpeg",
            "explicit": false,
            "payment_routes": [],
            "value_time_splits": []
        })
    };
    serde_json::json!({
        "canonical_url": "https://example.com/write-amp-claims.xml",
        "source_url": "https://example.com/write-amp-claims.xml",
        "crawl_token": crawl_token,
        "http_status": 200,
        "content_hash": content_hash,
        "feed_data": {
            "feed_guid": "write-amp-claims",
            "title": "Claim Layers Album",
            "description": "A feed text",
            "language": "en",
            "image_url": "https://example.com/cover.jpg",
            "author_name": "Mara Quell",
            "raw_medium": "music",
            "explicit": false,
            "pub_date": 1_672_732_800,
            "last_build_date": 1_790_071_200,
            "tracks": [track("zz-track", "Second Name"), track("aa-track", "First Name")]
        }
    })
}

fn event_counts(db: &Arc<Mutex<rusqlite::Connection>>) -> Vec<(String, i64)> {
    let conn = db.lock().expect("lock db");
    let mut stmt = conn
        .prepare("SELECT event_type, COUNT(*) FROM events GROUP BY event_type ORDER BY event_type")
        .expect("prepare");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

#[tokio::test]
async fn a_second_ingest_of_the_same_feed_data_writes_no_event() {
    let crawl_token = "write-amp-claims-token";
    let db = common::test_db_arc();
    let state = test_app_state_with_crawl_token(Arc::clone(&db), crawl_token);

    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &payload(crawl_token, "hash-1"),
    )
    .await;
    let first = event_counts(&db);
    assert!(!first.is_empty(), "the first ingest writes events");

    // The content hash changes, as it does for a body with a new build
    // time, so the node compares each layer.
    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &payload(crawl_token, "hash-2"),
    )
    .await;

    assert_eq!(
        event_counts(&db),
        first,
        "Issue-WRITE-AMP: a layer with no change writes no event"
    );
}
