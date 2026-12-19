mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0132-live-item-stream-crawl-token";
const ADMIN: &str = "test-adr0132-live-item-stream-admin-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0132-live-item-stream-signer"));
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

async fn get(st: &Arc<stophammer::api::AppState>, uri: &str) -> Value {
    let response = stophammer::api::build_router(Arc::clone(st))
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert!(response.status().is_success());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn alternate() -> Value {
    json!({
        "position": 0, "url": "https://a.example/x.mp3",
        "sources": [
            {"uri": "ipfs://abc", "content_type": "audio/mpeg"},
            {"uri": "https://a.example/x.mp3", "content_type": null}
        ],
        "mime_type": "audio/mpeg", "bytes": 100, "rel": null,
        "title": "Standard", "is_default": true, "bitrate": 128_000,
        "height": null, "lang": "en", "codecs": null,
        "extraction_path": "entity.podcast:alternateEnclosure"
    })
}

fn feed_extra(alternate: &Value) -> Value {
    json!({
        "tracks": [{
            "track_guid": "source-song", "title": "Song", "explicit": false,
            "enclosure_url": "https://a.example/main.mp3",
            "enclosure_type": "audio/mpeg", "alternate_enclosures": [alternate]
        }],
        "live_items": [{
            "live_item_guid": "source-live", "title": "Live", "status": "pending",
            "start_at": 1_800_000_000, "explicit": false,
            "enclosure_url": "https://a.example/live.mp3",
            "alternate_enclosures": [alternate]
        }]
    })
}

fn assert_fields(row: &Value, expected: &Value) {
    for field in [
        "is_default",
        "bitrate",
        "height",
        "lang",
        "codecs",
        "sources",
    ] {
        assert_eq!(row.get(field), expected.get(field), "field {field}: {row}");
    }
}

#[tokio::test]
async fn track_and_live_reads_give_alternate_fields_and_only_web_sources() {
    let st = state(common::test_db_arc());
    let (status, body) = post_ingest(
        &st,
        "source-feed",
        "https://a.example/feed.xml",
        &feed_extra(&alternate()),
        1,
    )
    .await;
    assert!(
        status.is_success() && body["accepted"] == true,
        "{status}: {body}"
    );
    let mut expected = alternate();
    expected["sources"] = json!([{"uri": "https://a.example/x.mp3", "content_type": null}]);
    let track = get(&st, "/v1/tracks/source-song?include=source_enclosures").await;
    assert_fields(&track["data"]["source_enclosures"][1], &expected);
    let feed = get(&st, "/v1/feeds/source-feed").await;
    assert_fields(
        &feed["data"]["live_items"][0]["alternate_enclosures"][0],
        &expected,
    );
    let list = get(&st, "/v1/live-items?view=all").await;
    assert_fields(&list["data"][0]["alternate_enclosures"][0], &expected);
    let conn = st.db.writer().lock().unwrap();
    let stored = stophammer::db::get_source_item_enclosures_for_feed(&conn, "source-feed").unwrap();
    for row in stored.iter().filter(|row| !row.is_primary) {
        assert_eq!(
            serde_json::to_value(&row.sources).unwrap(),
            alternate()["sources"]
        );
    }
}

#[tokio::test]
async fn earlier_ingest_gets_empty_fields() {
    let st = state(common::test_db_arc());
    let alternate = json!({"position": 0, "url": "https://a.example/x.mp3"});
    let (status, body) = post_ingest(
        &st,
        "source-feed",
        "https://a.example/feed.xml",
        &feed_extra(&alternate),
        1,
    )
    .await;
    assert!(
        status.is_success() && body["accepted"] == true,
        "{status}: {body}"
    );
    let expected = json!({"is_default": false, "bitrate": null, "height": null, "lang": null, "codecs": null, "sources": []});
    let track = get(&st, "/v1/tracks/source-song?include=source_enclosures").await;
    for row in track["data"]["source_enclosures"].as_array().unwrap() {
        assert_fields(row, &expected);
    }
    let feed = get(&st, "/v1/feeds/source-feed").await;
    assert_fields(
        &feed["data"]["live_items"][0]["alternate_enclosures"][0],
        &expected,
    );
}

#[tokio::test]
async fn bitrate_change_writes_an_enclosure_event() {
    let st = state(common::test_db_arc());
    let mut alternate = alternate();
    for version in 1..=3 {
        if version == 3 {
            alternate["bitrate"] = json!(192_000);
        }
        let mut extra = feed_extra(&alternate);
        extra["live_items"] = json!([]);
        let (status, body) = post_ingest(
            &st,
            "source-feed",
            "https://a.example/feed.xml",
            &extra,
            version,
        )
        .await;
        assert!(
            status.is_success() && body["accepted"] == true,
            "{status}: {body}"
        );
        let conn = st.db.writer().lock().unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM events WHERE event_type = 'source_item_enclosures_replaced'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, if version == 3 { 2 } else { 1 });
    }
}

#[test]
fn earlier_enclosure_event_applies_with_empty_fields() {
    let conn = common::test_db();
    conn.execute("INSERT INTO feeds (feed_guid, feed_url, title, title_lower, created_at, updated_at) VALUES ('source-feed', 'https://a.example/feed.xml', 'Source', 'source', 1, 1)", []).unwrap();
    let payload: stophammer::event::SourceItemEnclosuresReplacedPayload = serde_json::from_value(json!({
        "feed_guid": "source-feed", "enclosures": [{
            "id": null, "feed_guid": "source-feed", "entity_type": "track", "entity_id": "song", "position": 0,
            "url": "https://a.example/x.mp3", "mime_type": null, "bytes": null, "rel": null, "title": null,
            "is_primary": false, "source": "podcast_alternate_enclosure", "extraction_path": "entity.podcast:alternateEnclosure", "observed_at": 1
        }]
    })).unwrap();
    let payload_json = serde_json::to_string(&payload).unwrap();
    let event = stophammer::event::Event {
        event_id: "earlier-source-event".into(),
        event_type: stophammer::event::EventType::SourceItemEnclosuresReplaced,
        payload: stophammer::event::EventPayload::SourceItemEnclosuresReplaced(payload),
        subject_guid: "source-feed".into(),
        signed_by: "test-key".into(),
        signature: "test-signature".into(),
        seq: 1,
        created_at: 1,
        warnings: vec![],
        payload_json,
    };
    let db = Arc::new(Mutex::new(conn));
    stophammer::apply::apply_single_event(&common::wrap_pool(Arc::clone(&db)), &event).unwrap();
    let conn = db.lock().unwrap();
    let rows = stophammer::db::get_source_item_enclosures_for_feed(&conn, "source-feed").unwrap();
    assert!(!rows[0].is_default);
    assert_eq!(rows[0].bitrate, None);
    assert_eq!(rows[0].height, None);
    assert_eq!(rows[0].lang, None);
    assert_eq!(rows[0].codecs, None);
    assert!(rows[0].sources.is_empty());
}

#[tokio::test]
async fn web_sources_keep_their_sequence_and_content_types() {
    let st = state(common::test_db_arc());
    let mut alternate = alternate();
    alternate["height"] = json!(720);
    alternate["codecs"] = json!("mp4a.40.2");
    alternate["sources"] = json!([
        {"uri": "https://b.example/audio", "content_type": "audio/aac"},
        {"uri": "ipfs://abc", "content_type": "audio/mpeg"},
        {"uri": "http://a.example/audio"}
    ]);
    let (status, body) = post_ingest(
        &st,
        "source-feed",
        "https://a.example/feed.xml",
        &feed_extra(&alternate),
        1,
    )
    .await;
    assert!(
        status.is_success() && body["accepted"] == true,
        "{status}: {body}"
    );
    alternate["sources"] = json!([
        {"uri": "https://b.example/audio", "content_type": "audio/aac"},
        {"uri": "http://a.example/audio", "content_type": null}
    ]);
    let track = get(&st, "/v1/tracks/source-song?include=source_enclosures").await;
    assert_fields(&track["data"]["source_enclosures"][1], &alternate);
    let list = get(&st, "/v1/live-items?view=all").await;
    assert_fields(&list["data"][0]["alternate_enclosures"][0], &alternate);
}

/// The example of `default="true"` in the namespace document: the alternate
/// names the enclosure file and gives a second source for it (ADR 0132 §2).
#[tokio::test]
async fn a_default_alternate_at_the_enclosure_url_stays() {
    let st = state(common::test_db_arc());
    let mut default_alternate = alternate();
    default_alternate["url"] = json!("https://a.example/main.mp3");
    default_alternate["sources"] = json!([
        {"uri": "https://a.example/main.mp3", "content_type": null},
        {"uri": "ipfs://main", "content_type": null}
    ]);
    let mut extra = feed_extra(&default_alternate);
    extra["live_items"][0]["enclosure_url"] = json!("https://a.example/main.mp3");
    let (status, body) =
        post_ingest(&st, "source-feed", "https://a.example/feed.xml", &extra, 1).await;
    assert!(
        status.is_success() && body["accepted"] == true,
        "{status}: {body}"
    );

    let track = get(&st, "/v1/tracks/source-song?include=source_enclosures").await;
    let enclosures = track["data"]["source_enclosures"]
        .as_array()
        .expect("source_enclosures is a list");
    assert_eq!(enclosures.len(), 2, "{enclosures:?}");
    assert_eq!(enclosures[0]["is_primary"], true);
    assert_eq!(enclosures[1]["is_primary"], false);
    assert_eq!(enclosures[1]["url"], "https://a.example/main.mp3");
    assert_eq!(enclosures[1]["is_default"], true);

    let feed = get(&st, "/v1/feeds/source-feed").await;
    let live_alternate = &feed["data"]["live_items"][0]["alternate_enclosures"][0];
    assert_eq!(live_alternate["url"], "https://a.example/main.mp3");
    assert_eq!(live_alternate["is_default"], true);

    let conn = st.db.writer().lock().unwrap();
    let stored = stophammer::db::get_source_item_enclosures_for_feed(&conn, "source-feed").unwrap();
    let alternates: Vec<_> = stored.iter().filter(|row| !row.is_primary).collect();
    assert_eq!(
        alternates.len(),
        2,
        "one alternate for the track and one for the live item"
    );
    for row in alternates {
        assert_eq!(row.sources.len(), 2, "the stored row keeps the ipfs source");
    }
}
