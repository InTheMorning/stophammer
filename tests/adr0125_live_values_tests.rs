//! ADR 0125: each live value stays in feed sequence.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Once, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use rusqlite::params;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0125-crawl-token";
const ADMIN: &str = "test-adr0064-admin-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    static HOSTS: Once = Once::new();
    HOSTS.call_once(|| {
        stophammer::live::set_confirming_relay_hosts(vec!["confirm.example.com".into()]);
    });
    let signer = Arc::new(common::temp_signer("test-adr0064-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, TOKEN.to_string());
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: ADMIN.into(),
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

async fn send(
    st: &Arc<stophammer::api::AppState>,
    method: &str,
    uri: &str,
    body: Option<&Value>,
) -> (http::StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("X-Admin-Token", ADMIN);
    let body = match body {
        Some(value) => {
            req = req.header("Content-Type", "application/json");
            Body::from(serde_json::to_vec(value).expect("serialize"))
        }
        None => Body::empty(),
    };
    let resp = stophammer::api::build_router(Arc::clone(st))
        .oneshot(req.body(body).expect("build request"))
        .await
        .expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

/// Ingests one version of a feed
async fn ingest(
    st: &Arc<stophammer::api::AppState>,
    guid: &str,
    url: &str,
    extra: &Value,
    version: u32,
) {
    let mut feed_data = json!({
        "feed_guid": guid,
        "title": format!("Feed {guid}"),
        "raw_medium": "music",
        "explicit": false,
        "author_name": "Some Artist",
    });
    for (key, value) in extra.as_object().expect("extra is an object") {
        feed_data[key] = value.clone();
    }
    let payload = json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": format!("hash-{guid}-{version}"),
        "feed_data": feed_data,
    });
    let (status, body) = send(st, "POST", "/ingest/feed", Some(&payload)).await;
    assert!(
        status.is_success(),
        "ADR 0125: accept ingest of {guid}, got {status}: {body}"
    );
}

/// One `podcast:liveItem` for an ingest payload. `uri` and `protocol` are the
/// `podcast:liveValue` relay link (ADR 0064 section 3).
fn live_item(guid: &str, status: &str, uri: Option<&str>, protocol: Option<&str>) -> Value {
    json!({
        "live_item_guid": guid,
        "title": format!("Live {guid}"),
        "status": status,
        "start_at": 1_700_000_000,
        "end_at": 1_700_003_600,
        "explicit": false,
        "live_value_uri": uri,
        "live_value_protocol": protocol,
    })
}

fn count_live_events_replaced(db: &Arc<Mutex<rusqlite::Connection>>, feed_guid: &str) -> i64 {
    let conn = db.lock().expect("lock");
    conn.query_row(
        "SELECT COUNT(*) FROM events WHERE event_type = 'live_events_replaced' \
         AND subject_guid = ?1",
        params![feed_guid],
        |row| row.get(0),
    )
    .expect("count live_events_replaced events")
}

fn live_rows(
    db: &Arc<Mutex<rusqlite::Connection>>,
    feed_guid: &str,
) -> Vec<stophammer::model::LiveEvent> {
    let conn = db.lock().expect("lock");
    stophammer::db::get_live_events_for_feed(&conn, feed_guid).expect("read live events")
}

fn two_values() -> Value {
    json!([
        {"uri": "https://other.example.com/event", "protocol": "socket.io"},
        {"uri": "https://confirm.example.com/event", "protocol": "musicindex"}
    ])
}

async fn ingest_values(st: &Arc<stophammer::api::AppState>, values: Value, version: u32) {
    let mut item = live_item(
        "item-a",
        "live",
        Some("https://other.example.com/event"),
        Some("socket.io"),
    );
    item["live_values"] = values;
    ingest(
        st,
        "feed-values",
        "https://values.example.com/feed.xml",
        &json!({"live_items": [item]}),
        version,
    )
    .await;
}

async fn read_rows(st: &Arc<stophammer::api::AppState>) -> Vec<Value> {
    let mut rows = Vec::new();
    for uri in ["/v1/feeds/feed-values", "/v1/live-items?view=all"] {
        let (status, body) = send(st, "GET", uri, None).await;
        assert!(
            status.is_success(),
            "ADR 0125: read live values from {uri}: {body}"
        );
        rows.push(if uri.starts_with("/v1/feeds/") {
            body["data"]["live_items"][0].clone()
        } else {
            body["data"][0].clone()
        });
    }
    rows
}

#[tokio::test]
async fn two_values_are_stored_emitted_and_read_in_sequence() {
    let db = common::test_db_arc();
    let st = state(Arc::clone(&db));
    let values = two_values();
    ingest_values(&st, values.clone(), 1).await;
    let rows = live_rows(&db, "feed-values");
    assert_eq!(
        serde_json::to_value(&rows[0].live_values).unwrap(),
        values,
        "ADR 0125: store each value in sequence"
    );
    let payload: String = db.lock().unwrap().query_row(
        "SELECT payload_json FROM events WHERE event_type = 'live_events_replaced' ORDER BY seq DESC LIMIT 1",
        [], |row| row.get(0)).unwrap();
    let payload: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(
        payload["live_events"][0]["live_values"], values,
        "ADR 0125: emit each value in LiveEventsReplaced"
    );
    for row in read_rows(&st).await {
        assert_eq!(
            row["live_values"], values,
            "ADR 0125: give each value on both reads"
        );
        assert_eq!(
            row["live_value_uri"], values[0]["uri"],
            "ADR 0125: keep the first URI"
        );
        assert_eq!(
            row["live_value_protocol"], values[0]["protocol"],
            "ADR 0125: keep the first protocol"
        );
    }
}

#[tokio::test]
async fn nine_values_keep_eight_and_give_one_warning() {
    let db = common::test_db_arc();
    let st = state(Arc::clone(&db));
    let values: Vec<Value> = (0..9)
        .map(|i| json!({"uri": format!("relay-{i}"), "protocol": "socket.io"}))
        .collect();
    let mut item = live_item("item-a", "live", Some("relay-0"), Some("socket.io"));
    item["live_values"] = json!(values);
    let payload = json!({"canonical_url": "https://values.example.com/feed.xml", "source_url": "https://values.example.com/feed.xml", "crawl_token": TOKEN,
        "http_status": 200, "content_hash": "nine-values", "feed_data": {
            "feed_guid": "feed-values", "title": "Values", "raw_medium": "music", "explicit": false,
            "live_items": [item] }});
    let (status, body) = send(&st, "POST", "/ingest/feed", Some(&payload)).await;
    assert!(status.is_success(), "ADR 0125: accept nine values: {body}");
    assert_eq!(
        serde_json::to_value(&live_rows(&db, "feed-values")[0].live_values).unwrap(),
        json!(values[..8]),
        "ADR 0125: keep the first eight values"
    );
    let warnings = body["warnings"].as_array().unwrap();
    assert_eq!(
        warnings
            .iter()
            .filter(|warning| warning
                .as_str()
                .is_some_and(|text| text.contains("item-a") && text.contains("ADR 0125 section 2")))
            .count(),
        1,
        "ADR 0125: give one warning that names the item and limit"
    );
}

#[tokio::test]
async fn only_a_second_value_change_emits_an_event() {
    let db = common::test_db_arc();
    let st = state(Arc::clone(&db));
    let mut values = two_values();
    ingest_values(&st, values.clone(), 1).await;
    let before = count_live_events_replaced(&db, "feed-values");
    values[1]["uri"] = json!("changed-second");
    ingest_values(&st, values, 2).await;
    assert_eq!(
        count_live_events_replaced(&db, "feed-values"),
        before + 1,
        "ADR 0125: emit an event when only the second value changes"
    );
}

#[tokio::test]
async fn reads_remove_an_unsafe_value() {
    let db = common::test_db_arc();
    let st = state(db);
    let mut values = two_values();
    values[1]["uri"] = json!("javascript:alert(1)");
    ingest_values(&st, values.clone(), 1).await;
    for row in read_rows(&st).await {
        assert_eq!(
            row["live_values"],
            json!([values[0]]),
            "ADR 0125: remove an unsafe URI from each read"
        );
    }
}

#[tokio::test]
async fn a_second_value_can_be_a_confirming_relay() {
    let db = common::test_db_arc();
    let st = state(db);
    ingest_values(&st, two_values(), 1).await;
    for row in read_rows(&st).await {
        assert_eq!(
            row["confirming_relay"], true,
            "ADR 0125: test the second value for a confirming relay"
        );
    }
    let (status, body) = send(&st, "GET", "/v1/live-items?view=now", None).await;
    assert!(status.is_success(), "ADR 0125: read the now view");
    assert_eq!(
        body["data"].as_array().unwrap().len(),
        1,
        "ADR 0125: use the second confirming relay in the now view"
    );
}

#[tokio::test]
async fn an_old_event_fills_one_value_without_changing_signed_text() {
    use stophammer::event::{Event, EventPayload, EventType, LiveEventsReplacedPayload};
    let db = common::test_db_arc();
    let st = state(Arc::clone(&db));
    ingest(
        &st,
        "feed-values",
        "https://values.example.com/feed.xml",
        &json!({}),
        1,
    )
    .await;
    let payload = json!({"feed_guid": "feed-values", "live_events": [{
        "live_item_guid": "old-item", "feed_guid": "feed-values", "title": "Old item",
        "content_link": null, "status": "live", "scheduled_start": null, "scheduled_end": null,
        "created_at": 1, "updated_at": 1, "live_value_uri": "old-relay", "live_value_protocol": "socket.io"
    }]});
    let raw = payload.to_string();
    let decoded: LiveEventsReplacedPayload = serde_json::from_value(payload).unwrap();
    let event = Event {
        event_id: "adr0125-old-event".into(),
        event_type: EventType::LiveEventsReplaced,
        payload: EventPayload::LiveEventsReplaced(decoded),
        subject_guid: "feed-values".into(),
        signed_by: "deadbeef".into(),
        signature: "cafebabe".into(),
        seq: 100,
        created_at: 1,
        warnings: vec![],
        payload_json: raw.clone(),
    };
    stophammer::apply::apply_single_event(&st.db, &event).expect("ADR 0125: apply the old event");
    assert_eq!(
        serde_json::to_value(&live_rows(&db, "feed-values")[0].live_values).unwrap(),
        json!([{"uri": "old-relay", "protocol": "socket.io"}]),
        "ADR 0125: fill the list of an old event"
    );
    let stored: String = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT payload_json FROM events WHERE event_id = ?1",
            [&event.event_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, raw, "ADR 0125: preserve the signed payload");
}

#[tokio::test]
async fn an_old_crawler_fills_one_value() {
    let db = common::test_db_arc();
    let st = state(Arc::clone(&db));
    ingest(
        &st,
        "feed-values",
        "https://values.example.com/feed.xml",
        &json!({"live_items": [
            live_item("old-item", "live", Some("old-relay"), None)
        ]}),
        1,
    )
    .await;
    assert_eq!(
        serde_json::to_value(&live_rows(&db, "feed-values")[0].live_values).unwrap(),
        json!([{"uri": "old-relay", "protocol": null}]),
        "ADR 0125: accept the old crawler fields"
    );
}

#[tokio::test]
async fn invalid_stored_json_is_a_database_error() {
    let db = common::test_db_arc();
    let st = state(Arc::clone(&db));
    ingest_values(&st, two_values(), 1).await;
    let conn = db.lock().unwrap();
    conn.execute("UPDATE live_events SET live_values = 'invalid'", [])
        .unwrap();
    assert!(
        stophammer::db::get_live_events_for_feed(&conn, "feed-values").is_err(),
        "ADR 0125: reject invalid stored JSON"
    );
}

#[test]
fn a_list_without_legacy_fields_has_a_relay_link() {
    let item: stophammer::ingest::IngestLiveItemData = serde_json::from_value(json!({
        "live_item_guid": "list-only", "title": "List only", "status": "live", "explicit": false,
        "live_values": [{"uri": "relay", "protocol": null}]
    }))
    .unwrap();
    assert!(
        stophammer::live::has_relay_link(&item),
        "ADR 0125: use a non-empty list for the relay link"
    );
}
