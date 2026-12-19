// ADR 0120: a live item row gives its stream.
//
// `GET /v1/feeds/{guid}` gives `live_items`, and `GET /v1/live-items` gives
// the rows of every public feed. Each row gives `enclosure_url`,
// `enclosure_type` and `alternate_enclosures` from the stored enclosure rows
// of the live item. These tests ingest live items with and without an
// enclosure, then read them back through both routes.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0120-live-item-stream-crawl-token";
const ADMIN: &str = "test-adr0120-live-item-stream-admin-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0120-live-item-stream-signer"));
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

/// Posts one ingest and returns its status and JSON body.
async fn post_ingest(
    st: &Arc<stophammer::api::AppState>,
    guid: &str,
    url: &str,
    feed_extra: &Value,
    version: u32,
) -> (http::StatusCode, Value) {
    let mut feed_data = json!({
        "feed_guid": guid,
        "title": format!("Feed {guid}"),
        "raw_medium": "music",
        "explicit": false,
        "author_name": "Some Artist",
        "tracks": [],
        "live_items": [],
    });
    for (key, value) in feed_extra.as_object().expect("feed_extra is an object") {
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
    let req = Request::builder()
        .method("POST")
        .uri("/ingest/feed")
        .header("Content-Type", "application/json")
        .body(Body::from(serde_json::to_vec(&payload).expect("serialize")))
        .expect("build request");
    let resp = stophammer::api::build_router(Arc::clone(st))
        .oneshot(req)
        .await
        .expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body)
}

/// Ingests one feed and asserts it was accepted.
async fn ingest_ok(st: &Arc<stophammer::api::AppState>, guid: &str, url: &str, feed_extra: &Value) {
    let (status, body) = post_ingest(st, guid, url, feed_extra, 1).await;
    assert!(
        status.is_success() && body["accepted"] == true,
        "ingest of {guid} must be accepted, got {status}: {body}"
    );
}

/// Gets a feed by GUID and returns its JSON body.
async fn get_feed(st: &Arc<stophammer::api::AppState>, guid: &str) -> Value {
    let req = Request::builder()
        .method("GET")
        .uri(format!("/v1/feeds/{guid}"))
        .body(Body::empty())
        .expect("build request");
    let resp = stophammer::api::build_router(Arc::clone(st))
        .oneshot(req)
        .await
        .expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let body: Value = serde_json::from_slice(&bytes).expect("the response is JSON");
    assert!(status.is_success(), "GET /v1/feeds/{guid} failed: {body}");
    body
}

/// One `live_items` row of a feed read, by `live_item_guid`.
fn live_item_row<'a>(feed_body: &'a Value, live_item_guid: &str) -> &'a Value {
    feed_body["data"]["live_items"]
        .as_array()
        .expect("live_items is an array")
        .iter()
        .find(|row| row["live_item_guid"] == live_item_guid)
        .unwrap_or_else(|| panic!("no live_items row {live_item_guid} in {feed_body}"))
}

/// Calls `GET /v1/live-items` with the given raw query string (no leading
/// `?`) and returns its status and JSON body.
async fn get_live_items(
    st: &Arc<stophammer::api::AppState>,
    query: &str,
) -> (http::StatusCode, Value) {
    let uri = if query.is_empty() {
        "/v1/live-items".to_string()
    } else {
        format!("/v1/live-items?{query}")
    };
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .expect("build request");
    let resp = stophammer::api::build_router(Arc::clone(st))
        .oneshot(req)
        .await
        .expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body)
}

/// One row of `GET /v1/live-items?view=all`, by `feed_guid` and
/// `live_item_guid`.
fn list_row<'a>(body: &'a Value, feed_guid: &str, live_item_guid: &str) -> &'a Value {
    body["data"]
        .as_array()
        .expect("data is an array")
        .iter()
        .find(|row| row["feed_guid"] == feed_guid && row["live_item_guid"] == live_item_guid)
        .unwrap_or_else(|| panic!("no row ({feed_guid}, {live_item_guid}) in {body}"))
}

/// One `<podcast:liveItem>` for an ingest payload, with its enclosures.
fn live_item(guid: &str, enclosure: &Value, alternates: &Value) -> Value {
    json!({
        "live_item_guid": guid,
        "title": format!("Live {guid}"),
        "status": "pending",
        "start_at": 1_800_000_000,
        "end_at": null,
        "explicit": false,
        "enclosure_url": enclosure["url"],
        "enclosure_type": enclosure["type"],
        "enclosure_bytes": enclosure["bytes"],
        "alternate_enclosures": alternates,
    })
}

fn alternate(position: i64, url: &str, mime_type: &str, title: &str) -> Value {
    json!({
        "position": position,
        "url": url,
        "mime_type": mime_type,
        "bytes": null,
        "rel": null,
        "title": title,
        "extraction_path": format!("live_item.podcast:alternateEnclosure[{}]", position - 1),
    })
}

/// Asserts the three stream fields of one row.
fn assert_stream(row: &Value, url: &Value, mime_type: &Value, alternates: &Value) {
    assert_eq!(&row["enclosure_url"], url, "enclosure_url, got {row}");
    assert_eq!(
        &row["enclosure_type"], mime_type,
        "enclosure_type, got {row}"
    );
    assert_eq!(
        &row["alternate_enclosures"], alternates,
        "alternate_enclosures, got {row}"
    );
}

// ADR 0120 §1 and §2: a live item with an enclosure and two alternate
// enclosures gives its stream and the alternates, in feed order, in the feed
// read and in the list route.
#[tokio::test]
async fn a_live_item_gives_its_stream_and_its_alternates_in_both_reads() {
    let st = state(common::test_db_arc());
    let guid = "feed-live-item-stream";
    let live_item_guid = "live-stream";
    let alternates = json!([
        alternate(1, "https://stream.example/live.aac", "audio/aac", "AAC"),
        alternate(
            2,
            "https://stream.example/live.m3u8",
            "application/x-mpegURL",
            "HLS"
        ),
    ]);

    ingest_ok(
        &st,
        guid,
        "https://l.example/live-item-stream.xml",
        &json!({
            "live_items": [live_item(
                live_item_guid,
                &json!({"url": "https://stream.example/live.mp3", "type": "audio/mpeg", "bytes": 0}),
                &alternates,
            )]
        }),
    )
    .await;

    let expected_alternates = json!([
        {
            "position": 1,
            "url": "https://stream.example/live.aac",
            "mime_type": "audio/aac",
            "bytes": null,
            "rel": null,
            "title": "AAC",
            "is_default": false,
            "bitrate": null,
            "height": null,
            "lang": null,
            "codecs": null,
            "sources": [],
            "extraction_path": "live_item.podcast:alternateEnclosure[0]"
        },
        {
            "position": 2,
            "url": "https://stream.example/live.m3u8",
            "mime_type": "application/x-mpegURL",
            "bytes": null,
            "rel": null,
            "title": "HLS",
            "is_default": false,
            "bitrate": null,
            "height": null,
            "lang": null,
            "codecs": null,
            "sources": [],
            "extraction_path": "live_item.podcast:alternateEnclosure[1]"
        }
    ]);

    let feed = get_feed(&st, guid).await;
    assert_stream(
        live_item_row(&feed, live_item_guid),
        &json!("https://stream.example/live.mp3"),
        &json!("audio/mpeg"),
        &expected_alternates,
    );

    let (status, body) = get_live_items(&st, "view=all").await;
    assert!(status.is_success(), "GET /v1/live-items failed: {body}");
    assert_stream(
        list_row(&body, guid, live_item_guid),
        &json!("https://stream.example/live.mp3"),
        &json!("audio/mpeg"),
        &expected_alternates,
    );
}

// ADR 0120 §1: a live item with no enclosure gives null stream fields and an
// empty alternate list.
#[tokio::test]
async fn a_live_item_with_no_enclosure_gives_null_stream_fields() {
    let st = state(common::test_db_arc());
    let guid = "feed-live-item-no-stream";
    let live_item_guid = "live-no-stream";

    ingest_ok(
        &st,
        guid,
        "https://l.example/live-item-no-stream.xml",
        &json!({ "live_items": [live_item(live_item_guid, &json!({}), &json!([]))] }),
    )
    .await;

    let feed = get_feed(&st, guid).await;
    assert_stream(
        live_item_row(&feed, live_item_guid),
        &Value::Null,
        &Value::Null,
        &json!([]),
    );

    let (status, body) = get_live_items(&st, "view=all").await;
    assert!(status.is_success(), "GET /v1/live-items failed: {body}");
    assert_stream(
        list_row(&body, guid, live_item_guid),
        &Value::Null,
        &Value::Null,
        &json!([]),
    );
}

// ADR 0120 §1 and §2, ADR 0054 §4: a stored URL that is not a web URL gives
// a null `enclosure_url`, and the read leaves out such an alternate.
#[tokio::test]
async fn a_stream_url_that_is_not_a_web_url_is_not_given() {
    let st = state(common::test_db_arc());
    let guid = "feed-live-item-stream-not-web";
    let live_item_guid = "live-stream-not-web";

    ingest_ok(
        &st,
        guid,
        "https://l.example/live-item-stream-not-web.xml",
        &json!({
            "live_items": [live_item(
                live_item_guid,
                &json!({"url": "rtmp://stream.example/live", "type": "audio/mpeg"}),
                &json!([
                    alternate(1, "rtsp://stream.example/live", "audio/aac", "RTSP"),
                    alternate(2, "https://stream.example/live.ogg", "audio/ogg", "Ogg"),
                ]),
            )]
        }),
    )
    .await;

    let feed = get_feed(&st, guid).await;
    let row = live_item_row(&feed, live_item_guid);
    assert_eq!(row["enclosure_url"], Value::Null, "got {row}");
    assert_eq!(row["enclosure_type"], json!("audio/mpeg"), "got {row}");
    let urls: Vec<&Value> = row["alternate_enclosures"]
        .as_array()
        .expect("alternate_enclosures is an array")
        .iter()
        .map(|entry| &entry["url"])
        .collect();
    assert_eq!(
        urls,
        vec![&json!("https://stream.example/live.ogg")],
        "got {row}"
    );
}

// ADR 0120 §3: two feeds with the same live_item_guid each give their own
// stream.
#[tokio::test]
async fn two_feeds_with_the_same_live_item_guid_each_give_their_own_stream() {
    let st = state(common::test_db_arc());
    let shared_guid = "live-stream-shared";
    for (feed, url) in [
        ("feed-live-item-stream-a", "https://a.example/live.mp3"),
        ("feed-live-item-stream-b", "https://b.example/live.mp3"),
    ] {
        ingest_ok(
            &st,
            feed,
            &format!("https://l.example/{feed}.xml"),
            &json!({
                "live_items": [live_item(
                    shared_guid,
                    &json!({"url": url, "type": "audio/mpeg"}),
                    &json!([]),
                )]
            }),
        )
        .await;
    }

    let (status, body) = get_live_items(&st, "view=all").await;
    assert!(status.is_success(), "GET /v1/live-items failed: {body}");
    for (feed, url) in [
        ("feed-live-item-stream-a", "https://a.example/live.mp3"),
        ("feed-live-item-stream-b", "https://b.example/live.mp3"),
    ] {
        let feed_body = get_feed(&st, feed).await;
        assert_eq!(
            live_item_row(&feed_body, shared_guid)["enclosure_url"],
            json!(url),
            "the feed read of {feed}"
        );
        assert_eq!(
            list_row(&body, feed, shared_guid)["enclosure_url"],
            json!(url),
            "the list row of {feed}"
        );
    }
}
