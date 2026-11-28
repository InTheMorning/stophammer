// ADR 0053 task 006: the route-history read and its replay guarantee.
//
// `GET /v1/feeds/{guid}/route-history` reads the signed event log and reports
// each change of the payment recipients of a feed and its tracks. This
// mirrors the fixture style of tests/adr0053_blocks_api_tests.rs: a minimal
// verifier chain (content_hash only) so a synthetic feed ingests without
// needing the full default chain.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

fn test_app_state(
    db: Arc<Mutex<rusqlite::Connection>>,
    crawl_token: &str,
) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0053-route-history-signer"));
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
        admin_token: "adr0053-route-history-admin-token".to_string(),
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

/// A minimal synthetic music feed with one feed-level route and one track
/// that carries its own route.
fn feed_data_with_feed_route(
    feed_guid: &str,
    title: &str,
    track_guid: &str,
    feed_route_name: &str,
    feed_route_address: &str,
    feed_route_split: i64,
    track_route_address: &str,
) -> serde_json::Value {
    serde_json::json!({
        "feed_guid": feed_guid,
        "title": title,
        "raw_medium": "music",
        "explicit": false,
        "feed_payment_routes": [{
            "recipient_name": feed_route_name,
            "route_type": "lnaddress",
            "address": feed_route_address,
            "custom_key": null,
            "custom_value": null,
            "split": feed_route_split,
            "fee": false
        }],
        "tracks": [{
            "track_guid": track_guid,
            "title": "Track One",
            "explicit": false,
            "payment_routes": [{
                "recipient_name": "Track Artist",
                "route_type": "lnaddress",
                "address": track_route_address,
                "custom_key": null,
                "custom_value": null,
                "split": 100,
                "fee": false
            }]
        }]
    })
}

fn ingest_payload(
    canonical_url: &str,
    source_url: &str,
    crawl_token: &str,
    content_hash: &str,
    feed_data: &serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "canonical_url": canonical_url,
        "source_url": source_url,
        "crawl_token": crawl_token,
        "http_status": 200,
        "content_hash": content_hash,
        "feed_data": feed_data,
    })
}

async fn body_json(resp: axum::response::Response) -> serde_json::Value {
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    if bytes.is_empty() {
        return serde_json::Value::Null;
    }
    serde_json::from_slice(&bytes).expect("parse json")
}

async fn send(
    app: axum::Router,
    method: &str,
    uri: &str,
    body: Option<&serde_json::Value>,
) -> (http::StatusCode, serde_json::Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let request = if let Some(body) = body {
        builder = builder.header("Content-Type", "application/json");
        builder
            .body(Body::from(serde_json::to_vec(body).expect("serialize")))
            .expect("build request")
    } else {
        builder.body(Body::empty()).expect("build request")
    };
    let resp = app.oneshot(request).await.expect("send request");
    let status = resp.status();
    let body = body_json(resp).await;
    (status, body)
}

async fn ingest(
    app: axum::Router,
    payload: &serde_json::Value,
) -> (http::StatusCode, serde_json::Value) {
    send(app, "POST", "/ingest/feed", Some(payload)).await
}

// ---------------------------------------------------------------------------
// The read (ADR 0053 section 4, task file "Acceptance Criteria")
// ---------------------------------------------------------------------------

/// A feed with a feed route and one track with its own route, then an
/// update of the feed route to a new address. The history has three
/// entries: the first feed set, the first track set, and the feed change.
#[tokio::test]
async fn the_history_has_the_first_sets_then_a_feed_route_change() {
    let crawl_token = "adr0053-route-history-token-1";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), crawl_token);
    let app = stophammer::api::build_router(state);

    let feed_guid = "adr0053-route-history-feed-1";
    let track_guid = format!("{feed_guid}-track-01");
    let canonical_url = "https://example.com/adr0053-route-history-1.xml";

    let v1 = feed_data_with_feed_route(
        feed_guid,
        "Route History Feed",
        &track_guid,
        "Artist",
        "a@ln.example",
        100,
        "t@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-hash-1", &v1),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the first ingest must succeed: {body:?}"
    );

    let v2 = feed_data_with_feed_route(
        feed_guid,
        "Route History Feed",
        &track_guid,
        "Artist",
        "b@ln.example",
        100,
        "t@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-hash-2", &v2),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the second ingest must succeed: {body:?}"
    );

    let (status, body) = send(
        app,
        "GET",
        &format!("/v1/feeds/{feed_guid}/route-history"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let entries = body["data"].as_array().expect("data array");
    assert_eq!(
        entries.len(),
        3,
        "the history must have three entries: {entries:?}"
    );

    assert_eq!(entries[0]["subject"], "feed");
    assert_eq!(entries[0]["track_guid"], serde_json::Value::Null);
    assert_eq!(entries[0]["old_recipients"], serde_json::Value::Null);
    assert_eq!(
        entries[0]["new_recipients"],
        serde_json::json!([{ "address": "a@ln.example", "split": 100 }])
    );

    assert_eq!(entries[1]["subject"], "track");
    assert_eq!(entries[1]["track_guid"], track_guid);
    assert_eq!(entries[1]["old_recipients"], serde_json::Value::Null);
    assert_eq!(
        entries[1]["new_recipients"],
        serde_json::json!([{ "address": "t@ln.example", "split": 100 }])
    );

    assert_eq!(entries[2]["subject"], "feed");
    assert_eq!(
        entries[2]["old_recipients"],
        serde_json::json!([{ "address": "a@ln.example", "split": 100 }])
    );
    assert_eq!(
        entries[2]["new_recipients"],
        serde_json::json!([{ "address": "b@ln.example", "split": 100 }])
    );

    let seqs: Vec<i64> = entries
        .iter()
        .map(|e| e["seq"].as_i64().expect("seq is an integer"))
        .collect();
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]),
        "seq must strictly increase: {seqs:?}"
    );
}

/// An update that changes only the feed route's recipient name adds no new
/// entry: the recipient set (address, split) did not change.
#[tokio::test]
async fn a_route_name_only_change_adds_no_new_entry() {
    let crawl_token = "adr0053-route-history-token-2";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), crawl_token);
    let app = stophammer::api::build_router(state);

    let feed_guid = "adr0053-route-history-feed-2";
    let track_guid = format!("{feed_guid}-track-01");
    let canonical_url = "https://example.com/adr0053-route-history-2.xml";

    let v1 = feed_data_with_feed_route(
        feed_guid,
        "Name Change Feed",
        &track_guid,
        "Artist",
        "c@ln.example",
        100,
        "t2@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-hash-3", &v1),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the first ingest must succeed: {body:?}"
    );

    // Same address and split; only the recipient name changes.
    let v2 = feed_data_with_feed_route(
        feed_guid,
        "Name Change Feed",
        &track_guid,
        "New Artist Name",
        "c@ln.example",
        100,
        "t2@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-hash-4", &v2),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the second ingest must succeed: {body:?}"
    );

    let (status, body) = send(
        app,
        "GET",
        &format!("/v1/feeds/{feed_guid}/route-history"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let entries = body["data"].as_array().expect("data array");
    assert_eq!(
        entries.len(),
        2,
        "a route-name-only change must add no entry: {entries:?}"
    );
}

/// An update that changes only the feed route's split adds a new entry.
#[tokio::test]
async fn a_route_split_only_change_adds_a_new_entry() {
    let crawl_token = "adr0053-route-history-token-3";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), crawl_token);
    let app = stophammer::api::build_router(state);

    let feed_guid = "adr0053-route-history-feed-3";
    let track_guid = format!("{feed_guid}-track-01");
    let canonical_url = "https://example.com/adr0053-route-history-3.xml";

    let v1 = feed_data_with_feed_route(
        feed_guid,
        "Split Change Feed",
        &track_guid,
        "Artist",
        "d@ln.example",
        100,
        "t3@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-hash-5", &v1),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the first ingest must succeed: {body:?}"
    );

    // Same address and name; only the split changes.
    let v2 = feed_data_with_feed_route(
        feed_guid,
        "Split Change Feed",
        &track_guid,
        "Artist",
        "d@ln.example",
        90,
        "t3@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-hash-6", &v2),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the second ingest must succeed: {body:?}"
    );

    let (status, body) = send(
        app,
        "GET",
        &format!("/v1/feeds/{feed_guid}/route-history"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let entries = body["data"].as_array().expect("data array");
    assert_eq!(
        entries.len(),
        3,
        "a split-only change must add a new entry: {entries:?}"
    );
    assert_eq!(
        entries[2]["old_recipients"],
        serde_json::json!([{ "address": "d@ln.example", "split": 100 }])
    );
    assert_eq!(
        entries[2]["new_recipients"],
        serde_json::json!([{ "address": "d@ln.example", "split": 90 }])
    );
}

/// A GUID with no route-naming event answers 404.
#[tokio::test]
async fn a_guid_with_no_events_answers_404() {
    let db = common::test_db_arc();
    let state = test_app_state(db, "adr0053-route-history-token-4");
    let app = stophammer::api::build_router(state);

    let (status, body) = send(
        app,
        "GET",
        "/v1/feeds/adr0053-route-history-missing-feed/route-history",
        None,
    )
    .await;
    assert_eq!(
        status, 404,
        "a guid with no route-history events must answer 404: {body:?}"
    );
}

/// The same history read from a second database that applied the first
/// database's events matches the first database's answer.
#[tokio::test]
async fn the_same_history_from_a_replica_database_matches() {
    let crawl_token = "adr0053-route-history-token-5";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), crawl_token);
    let app = stophammer::api::build_router(state);

    let feed_guid = "adr0053-route-history-feed-5";
    let track_guid = format!("{feed_guid}-track-01");
    let canonical_url = "https://example.com/adr0053-route-history-5.xml";

    let v1 = feed_data_with_feed_route(
        feed_guid,
        "Replica Feed",
        &track_guid,
        "Artist",
        "e@ln.example",
        100,
        "t5@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-hash-7", &v1),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the first ingest must succeed: {body:?}"
    );

    let v2 = feed_data_with_feed_route(
        feed_guid,
        "Replica Feed",
        &track_guid,
        "Artist",
        "f@ln.example",
        100,
        "t5@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-hash-8", &v2),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the second ingest must succeed: {body:?}"
    );

    let (status, primary_history) = send(
        app,
        "GET",
        &format!("/v1/feeds/{feed_guid}/route-history"),
        None,
    )
    .await;
    assert_eq!(status, 200);

    // Replay every event of the primary database onto a second database, in
    // seq order, the way a community node applies a push (ADR 0053 §4 plan
    // decision, "the signed events are never removed, so a route history
    // from the events is complete").
    let events = {
        let conn = db.lock().expect("lock primary db");
        stophammer::db::get_events_since(&conn, 0, 10_000).expect("read primary events")
    };
    assert!(!events.is_empty(), "the primary must have recorded events");

    let replica_db = common::test_db_arc();
    let replica_pool = stophammer::db_pool::DbPool::from_writer_only(Arc::clone(&replica_db));
    for ev in &events {
        stophammer::apply::apply_single_event(&replica_pool, ev).expect("apply event to replica");
    }

    let replica_state = test_app_state(replica_db, crawl_token);
    let replica_app = stophammer::api::build_router(replica_state);
    let (status, replica_history) = send(
        replica_app,
        "GET",
        &format!("/v1/feeds/{feed_guid}/route-history"),
        None,
    )
    .await;
    assert_eq!(status, 200);

    assert_eq!(
        primary_history["data"], replica_history["data"],
        "the route history must be equal from the replica database"
    );
}

/// An update that changes only the keysend custom value of the feed route
/// adds a new entry. A shared keysend node names the account in the custom
/// record, so the payment goes to a different recipient (ADR 0053 Section 4).
#[tokio::test]
async fn a_keysend_custom_value_only_change_adds_a_new_entry() {
    let crawl_token = "adr0053-route-history-token-custom";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), crawl_token);
    let app = stophammer::api::build_router(state);

    let feed_guid = "adr0053-route-history-feed-custom";
    let track_guid = format!("{feed_guid}-track-01");
    let canonical_url = "https://example.com/adr0053-route-history-custom.xml";
    let node = "02682b7c86f474d082fa9d274c3751291225448468691784c6f112187de975a8c2";

    let with_custom_value = |value: &str| {
        let mut data = feed_data_with_feed_route(
            feed_guid,
            "Keysend Feed",
            &track_guid,
            "Artist",
            node,
            100,
            "t@ln.example",
        );
        let route = &mut data["feed_payment_routes"][0];
        route["route_type"] = serde_json::json!("keysend");
        route["custom_key"] = serde_json::json!("906608");
        route["custom_value"] = serde_json::json!(value);
        data
    };

    for (hash, value) in [
        ("rh-custom-1", "01IMQkt4BFzAiSynxcQQqd"),
        ("rh-custom-2", "attacker"),
    ] {
        let (status, body) = ingest(
            app.clone(),
            &ingest_payload(
                canonical_url,
                canonical_url,
                crawl_token,
                hash,
                &with_custom_value(value),
            ),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["accepted"], true, "the ingest must succeed: {body:?}");
    }

    let (status, body) = send(
        app,
        "GET",
        &format!("/v1/feeds/{feed_guid}/route-history"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let feed_entries: Vec<_> = body["data"]
        .as_array()
        .expect("data array")
        .iter()
        .filter(|entry| entry["subject"] == "feed")
        .collect();
    assert_eq!(
        feed_entries.len(),
        2,
        "a custom-value-only change must add a feed entry: {feed_entries:?}"
    );
    assert_eq!(
        feed_entries[1]["old_recipients"][0]["custom_value"], "01IMQkt4BFzAiSynxcQQqd",
        "the old set must carry the old custom value"
    );
    assert_eq!(
        feed_entries[1]["new_recipients"][0]["custom_value"], "attacker",
        "the new set must carry the new custom value"
    );
}

// ---------------------------------------------------------------------------
// The warn log (ADR 0053 section 4)
// ---------------------------------------------------------------------------

/// The text of each `warn` event in this test binary. The ingest writes in a
/// blocking task, so the subscriber is global. Each test reads only the lines
/// of its own feed GUID.
fn captured_warnings() -> Arc<Mutex<Vec<u8>>> {
    static BUFFER: std::sync::OnceLock<Arc<Mutex<Vec<u8>>>> = std::sync::OnceLock::new();
    Arc::clone(BUFFER.get_or_init(|| {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer_buffer = Arc::clone(&buffer);
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .with_writer(move || CaptureWriter(Arc::clone(&writer_buffer)))
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other global subscriber in this test binary");
        buffer
    }))
}

struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("capture lock").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn warning_lines_for(buffer: &Arc<Mutex<Vec<u8>>>, feed_guid: &str) -> Vec<String> {
    let bytes = buffer.lock().expect("capture lock").clone();
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter(|line| line.contains(feed_guid))
        .map(str::to_owned)
        .collect()
}

/// A change of the feed recipients and of the track recipients each logs one
/// `warn` line with the feed GUID. The first ingest logs nothing.
#[tokio::test]
async fn a_recipient_change_logs_a_warning_with_the_feed_guid() {
    let buffer = captured_warnings();
    let crawl_token = "adr0053-route-history-token-log-1";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), crawl_token);
    let app = stophammer::api::build_router(state);

    let feed_guid = "adr0053-route-history-log-feed-1";
    let track_guid = format!("{feed_guid}-track-01");
    let canonical_url = "https://example.com/adr0053-route-history-log-1.xml";

    let v1 = feed_data_with_feed_route(
        feed_guid,
        "Route Log Feed",
        &track_guid,
        "Artist",
        "a@ln.example",
        100,
        "t@ln.example",
    );
    let (status, body) = ingest(
        app.clone(),
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-log-1", &v1),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the first ingest must succeed: {body:?}"
    );
    assert!(
        warning_lines_for(&buffer, feed_guid).is_empty(),
        "ADR 0053 section 4: a new feed has no old set, so it logs nothing"
    );

    let v2 = feed_data_with_feed_route(
        feed_guid,
        "Route Log Feed",
        &track_guid,
        "Artist",
        "b@ln.example",
        100,
        "u@ln.example",
    );
    let (status, body) = ingest(
        app,
        &ingest_payload(canonical_url, canonical_url, crawl_token, "rh-log-2", &v2),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["accepted"], true,
        "the second ingest must succeed: {body:?}"
    );

    let lines = warning_lines_for(&buffer, feed_guid);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("WARN") && line.contains("feed payment recipients changed")),
        "ADR 0053 section 4: a feed recipient change logs at warn with the feed GUID: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("WARN")
            && line.contains("track payment recipients changed")
            && line.contains(&track_guid)),
        "ADR 0053 section 4: a track recipient change logs at warn with the feed GUID: {lines:?}"
    );
}

/// A change of the recipient name only is not a change of recipients, so it
/// logs nothing.
#[tokio::test]
async fn a_name_only_change_logs_no_warning() {
    let buffer = captured_warnings();
    let crawl_token = "adr0053-route-history-token-log-2";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), crawl_token);
    let app = stophammer::api::build_router(state);

    let feed_guid = "adr0053-route-history-log-feed-2";
    let track_guid = format!("{feed_guid}-track-01");
    let canonical_url = "https://example.com/adr0053-route-history-log-2.xml";

    for (name, hash) in [("Artist", "rh-log-3"), ("Renamed Artist", "rh-log-4")] {
        let data = feed_data_with_feed_route(
            feed_guid,
            "Route Log Feed",
            &track_guid,
            name,
            "a@ln.example",
            100,
            "t@ln.example",
        );
        let (status, body) = ingest(
            app.clone(),
            &ingest_payload(canonical_url, canonical_url, crawl_token, hash, &data),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["accepted"], true, "the ingest must succeed: {body:?}");
    }

    let lines = warning_lines_for(&buffer, feed_guid);
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("payment recipients changed")),
        "ADR 0053 section 4: a name-only change is not a recipient change: {lines:?}"
    );
}

/// ADR 0053 section 4 and ADR 0106 §2: a GUID change compares the recipients
/// with the record under its stored GUID, so a change of recipients logs.
#[tokio::test]
async fn a_guid_change_with_new_recipients_logs_a_warning() {
    let buffer = captured_warnings();
    let crawl_token = "adr0053-route-history-token-log-3";
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db), crawl_token);
    let app = stophammer::api::build_router(state);

    let old_guid = "adr0053-route-history-log-feed-3-old";
    let new_guid = "adr0053-route-history-log-feed-3-new";
    let track_guid = "adr0053-route-history-log-3-track-01";
    let canonical_url = "https://example.com/adr0053-route-history-log-3.xml";

    for (guid, feed_address, track_address, hash) in [
        (old_guid, "a@ln.example", "t@ln.example", "rh-log-5"),
        (new_guid, "b@ln.example", "u@ln.example", "rh-log-6"),
    ] {
        let data = feed_data_with_feed_route(
            guid,
            "Route Log Feed",
            track_guid,
            "Artist",
            feed_address,
            100,
            track_address,
        );
        let (status, body) = ingest(
            app.clone(),
            &ingest_payload(canonical_url, canonical_url, crawl_token, hash, &data),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["accepted"], true, "the ingest must succeed: {body:?}");
    }

    let lines = warning_lines_for(&buffer, new_guid);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("feed payment recipients changed")),
        "ADR 0053 section 4: the GUID change must log the feed recipient change: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("track payment recipients changed")
                && line.contains(track_guid)),
        "ADR 0053 section 4: the GUID change must log the track recipient change: {lines:?}"
    );
}
