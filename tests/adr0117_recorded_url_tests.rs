// ADR 0117: the node records the source URL of a delivery through a `302` or
// `307` hop. A new record, the URL observation, the copy row and the crawl
// cache use that URL. The target of a temporary redirect is delivery only
// (ADR 0052 §2), and it can be a signed URL that expires.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

/// `SRC` is the URL that the crawler requests. `TMP1` and `TMP2` are two
/// signed targets of a temporary redirect from `SRC`, one for each crawl.
const SRC: &str = "https://bandsite.example/feed.xml";
const TMP1: &str = "https://bucket.example/feed.xml?X-Amz-Signature=one";
const TMP2: &str = "https://bucket.example/feed.xml?X-Amz-Signature=two";
/// `PERM` is the target of a permanent redirect from `SRC`.
const PERM: &str = "https://newhost.example/feed.xml";
/// `MIRROR` is a second URL that serves the GUID of a record at `SRC`.
const MIRROR: &str = "https://mirror.example/feed.xml";

fn test_app_state(
    db: Arc<Mutex<rusqlite::Connection>>,
    crawl_token: &str,
) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0117-recorded-url-signer"));
    let pubkey = signer.pubkey_hex().to_string();

    let spec = stophammer::verify::ChainSpec {
        names: vec!["content_hash".to_string()],
    };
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
        source_gone_hosts: Vec::new(),
        skip_ssrf_validation: true,
        groups: Arc::default(),
        artist_name_cache: stophammer::query::ArtistNameCache::default(),
    })
}

fn feed_data(feed_guid: &str, title: &str) -> serde_json::Value {
    serde_json::json!({
        "feed_guid": feed_guid,
        "title": title,
        "raw_medium": "music",
        "explicit": false,
        "tracks": [{
            "track_guid": format!("{feed_guid}-track-01"),
            "title": "Track One",
            "explicit": false
        }]
    })
}

fn payload(
    canonical_url: &str,
    source_url: &str,
    crawl_token: &str,
    content_hash: &str,
    feed_data: &serde_json::Value,
    redirect_status: Option<u16>,
) -> serde_json::Value {
    let redirects: Vec<serde_json::Value> = redirect_status
        .map(|status| serde_json::json!({ "url": source_url, "status": status }))
        .into_iter()
        .collect();
    serde_json::json!({
        "canonical_url": canonical_url,
        "source_url": source_url,
        "crawl_token": crawl_token,
        "http_status": 200,
        "content_hash": content_hash,
        "redirects": redirects,
        "feed_data": feed_data,
    })
}

async fn ingest(
    state: &Arc<stophammer::api::AppState>,
    payload: &serde_json::Value,
) -> serde_json::Value {
    let resp = stophammer::api::build_router(Arc::clone(state))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ingest/feed")
                .header("Content-Type", "application/json")
                .body(Body::from(serde_json::to_vec(payload).expect("serialize")))
                .expect("build request"),
        )
        .await
        .expect("call handler");
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("parse json")
}

fn stored_feed_url(db: &Arc<Mutex<rusqlite::Connection>>, feed_guid: &str) -> String {
    let conn = db.lock().expect("lock");
    stophammer::db::get_feed(&conn, feed_guid)
        .expect("read feed")
        .expect("feed exists")
        .feed_url
}

fn observed_urls(db: &Arc<Mutex<rusqlite::Connection>>, feed_guid: &str) -> Vec<String> {
    let conn = db.lock().expect("lock");
    let mut stmt = conn
        .prepare("SELECT url FROM feed_url_observations WHERE feed_guid = ?1 ORDER BY url")
        .expect("prepare");
    stmt.query_map([feed_guid], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn copy_urls(db: &Arc<Mutex<rusqlite::Connection>>, feed_guid: &str) -> Vec<String> {
    let conn = db.lock().expect("lock");
    let mut stmt = conn
        .prepare("SELECT url FROM feed_copies WHERE feed_guid = ?1 ORDER BY url")
        .expect("prepare");
    stmt.query_map([feed_guid], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

/// ADR 0117 §1: a new feed through a `302` hop records the source URL. The
/// target has no observation.
#[tokio::test]
async fn a_new_feed_through_a_302_hop_records_only_the_source_url() {
    let token = "adr0117-new-302";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), token);
    let guid = "adr0117-new-302-guid";

    let resp = ingest(
        &state,
        &payload(TMP1, SRC, token, "h1", &feed_data(guid, "T"), Some(302)),
    )
    .await;

    assert_eq!(
        resp["accepted"], true,
        "the feed must be accepted: {resp:?}"
    );
    assert_eq!(
        stored_feed_url(&db, guid),
        SRC,
        "ADR 0117 §1: feed_url must be the source URL"
    );
    assert_eq!(
        observed_urls(&db, guid),
        vec![SRC.to_string()],
        "ADR 0117 §1: a 302 target must not get a URL observation"
    );
}

/// ADR 0117 §1: a `303` hop is temporary. Bandzoogle answers `303` to a
/// signed S3 URL.
#[tokio::test]
async fn a_new_feed_through_a_303_hop_records_the_source_url() {
    let token = "adr0117-new-303";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), token);
    let guid = "adr0117-new-303-guid";

    ingest(
        &state,
        &payload(TMP1, SRC, token, "h1", &feed_data(guid, "T"), Some(303)),
    )
    .await;

    assert_eq!(
        stored_feed_url(&db, guid),
        SRC,
        "ADR 0117 §1: a 303 hop is temporary"
    );
    assert_eq!(observed_urls(&db, guid), vec![SRC.to_string()]);
}

/// ADR 0117 §1: a `307` hop is also temporary.
#[tokio::test]
async fn a_new_feed_through_a_307_hop_records_the_source_url() {
    let token = "adr0117-new-307";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), token);
    let guid = "adr0117-new-307-guid";

    ingest(
        &state,
        &payload(TMP1, SRC, token, "h1", &feed_data(guid, "T"), Some(307)),
    )
    .await;

    assert_eq!(
        stored_feed_url(&db, guid),
        SRC,
        "ADR 0117 §1: a 307 hop is temporary"
    );
    assert_eq!(observed_urls(&db, guid), vec![SRC.to_string()]);
}

/// ADR 0117 §1: a new feed through a `301` hop records the target, and the
/// source URL keeps its observation.
#[tokio::test]
async fn a_new_feed_through_a_301_hop_records_the_target() {
    let token = "adr0117-new-301";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), token);
    let guid = "adr0117-new-301-guid";

    ingest(
        &state,
        &payload(PERM, SRC, token, "h1", &feed_data(guid, "T"), Some(301)),
    )
    .await;

    assert_eq!(
        stored_feed_url(&db, guid),
        PERM,
        "ADR 0117 §1: a 301 target is the feed_url"
    );
    assert_eq!(
        observed_urls(&db, guid),
        vec![SRC.to_string(), PERM.to_string()],
        "ADR 0117 §1: both URLs of a permanent delivery are observed"
    );
}

/// ADR 0117 §2: the same body through a new signed target is no change,
/// because the crawl cache keeps the hash under the source URL.
#[tokio::test]
async fn the_same_body_through_a_new_signed_target_is_no_change() {
    let token = "adr0117-no-change";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), token);
    let guid = "adr0117-no-change-guid";
    let data = feed_data(guid, "T");

    ingest(
        &state,
        &payload(TMP1, SRC, token, "same-hash", &data, Some(302)),
    )
    .await;
    let resp = ingest(
        &state,
        &payload(TMP2, SRC, token, "same-hash", &data, Some(302)),
    )
    .await;

    assert_eq!(
        resp["no_change"], true,
        "ADR 0117 §2: the second crawl of the same body must be no change: {resp:?}"
    );
    assert_eq!(observed_urls(&db, guid), vec![SRC.to_string()]);
}

/// ADR 0117 §1: a mirror delivery through a `302` hop records a copy row for
/// the mirror URL, not for the signed target.
#[tokio::test]
async fn a_mirror_through_a_302_hop_records_the_mirror_url_as_the_copy() {
    let token = "adr0117-mirror-302";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), token);
    let guid = "adr0117-mirror-302-guid";

    ingest(
        &state,
        &payload(SRC, SRC, token, "h-src", &feed_data(guid, "Source"), None),
    )
    .await;
    let resp = ingest(
        &state,
        &payload(
            TMP1,
            MIRROR,
            token,
            "h-mirror",
            &feed_data(guid, "Mirror"),
            Some(302),
        ),
    )
    .await;

    assert_eq!(
        stored_feed_url(&db, guid),
        SRC,
        "a mirror must not change the record: {resp:?}"
    );
    let copies = copy_urls(&db, guid);
    assert!(
        !copies.iter().any(|url| url == TMP1),
        "ADR 0117 §1: the signed target must not be a copy row: {copies:?}"
    );
    assert!(
        copies.iter().any(|url| url == MIRROR),
        "ADR 0117 §1: the mirror URL must be the copy row: {copies:?}"
    );
    assert!(
        !observed_urls(&db, guid).iter().any(|url| url == TMP1),
        "ADR 0117 §1: the signed target must not get a URL observation"
    );
}
