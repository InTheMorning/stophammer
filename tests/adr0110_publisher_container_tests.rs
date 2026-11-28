//! ADR 0110 task 004: publisher feeds pass as named containers.

mod common;

use std::{collections::HashMap, sync::Arc};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use stophammer::{api, node_mediums::NodeGroups, verify};
use tower::ServiceExt;

const TOKEN: &str = "adr0110-publisher-token";
const PUBLISHER_GUID: &str = "00000000-0000-4000-8000-000000000020";
const PUBLISHER_URL: &str = "https://example.test/publisher.xml";

fn state(publisher_chain: Option<&str>, both_groups: bool) -> Arc<api::AppState> {
    let signer = Arc::new(common::temp_signer("adr0110-publisher-container"));
    let music_chain = verify::build_chain(
        &verify::ChainSpec {
            names: vec!["feed_guid".into()],
        },
        TOKEN.into(),
    );
    let mut vars = HashMap::new();
    if both_groups {
        vars.insert("NODE_MEDIUMS".to_owned(), "music,podcast".to_owned());
        vars.insert("VERIFIER_CHAIN_PODCAST".to_owned(), "feed_guid".to_owned());
    }
    if let Some(chain) = publisher_chain {
        vars.insert("VERIFIER_CHAIN_PUBLISHER".to_owned(), chain.to_owned());
    }
    let settings = stophammer::node_mediums::NodeMediums::from_vars(&vars)
        .expect("valid node medium settings");
    let groups = Arc::new(NodeGroups::from_settings(&settings, TOKEN));
    Arc::new(api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(common::test_db_arc()),
        chain: Arc::new(music_chain),
        groups,
        signer: Arc::clone(&signer),
        node_pubkey_hex: signer.pubkey_hex().to_string(),
        admin_token: "admin".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::default(),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(api::SseRegistry::new()),
        source_gone_hosts: vec![],
        artist_name_cache: stophammer::query::ArtistNameCache::default(),
        skip_ssrf_validation: true,
    })
}

fn payload(guid: &str, url: &str, medium: &str, remote_items: &[Value]) -> Value {
    json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": format!("hash-{guid}"),
        "feed_data": {
            "feed_guid": guid,
            "title": "Container test feed",
            "raw_medium": medium,
            "explicit": false,
            "feed_payment_routes": [],
            "remote_items": remote_items,
            "tracks": [],
            "live_items": [],
            "persons": [],
            "entity_ids": [],
            "links": []
        }
    })
}

fn remote_item(medium: &str, guid: &str, url: &str) -> Value {
    json!({
        "position": 0,
        "medium": medium,
        "remote_feed_guid": guid,
        "remote_feed_url": url,
        "rel": null
    })
}

async fn send(state: Arc<api::AppState>, payload: Value) -> (http::StatusCode, Value) {
    let response = api::build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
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
        .expect("read response")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn name_publisher(state: &Arc<api::AppState>, by_url: bool) {
    let reference = remote_item(
        "publisher",
        if by_url {
            "unmatched-guid"
        } else {
            PUBLISHER_GUID
        },
        PUBLISHER_URL,
    );
    let (status, result) = send(
        Arc::clone(state),
        payload(
            "00000000-0000-4000-8000-000000000010",
            "https://example.test/music.xml",
            "music",
            &[reference],
        ),
    )
    .await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(result["accepted"], true, "{result}");
}

#[tokio::test]
async fn a_named_publisher_feed_is_accepted() {
    let by_guid = state(None, false);
    name_publisher(&by_guid, false).await;
    let (status, result) = send(
        Arc::clone(&by_guid),
        payload(PUBLISHER_GUID, PUBLISHER_URL, "publisher", &[]),
    )
    .await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(result["accepted"], true, "{result}");

    let by_url = state(None, false);
    name_publisher(&by_url, true).await;
    let (status, result) = send(
        by_url,
        payload(
            "00000000-0000-4000-8000-000000000021",
            PUBLISHER_URL,
            "publisher",
            &[remote_item(
                "music",
                "unresolved-music-guid",
                "https://example.test/unresolved.xml",
            )],
        ),
    )
    .await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(result["accepted"], true, "{result}");
}

#[tokio::test]
async fn an_unnamed_publisher_feed_is_refused() {
    let podcast_only = state(None, true);
    let (status, result) = send(
        Arc::clone(&podcast_only),
        payload(
            "00000000-0000-4000-8000-000000000011",
            "https://example.test/podcast.xml",
            "podcast",
            &[remote_item("publisher", PUBLISHER_GUID, PUBLISHER_URL)],
        ),
    )
    .await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(result["accepted"], true, "{result}");
    assert_unnamed(&podcast_only).await;

    let music_lists_target = state(None, false);
    let (status, result) = send(
        Arc::clone(&music_lists_target),
        payload(
            "00000000-0000-4000-8000-000000000012",
            "https://example.test/music.xml",
            "music",
            &[remote_item(
                "music",
                PUBLISHER_GUID,
                "https://example.test/other.xml",
            )],
        ),
    )
    .await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(result["accepted"], true, "{result}");
    assert_unnamed(&music_lists_target).await;

    assert_unnamed(&state(None, false)).await;
}

async fn assert_unnamed(state: &Arc<api::AppState>) {
    let (status, result) = send(
        Arc::clone(state),
        payload(PUBLISHER_GUID, PUBLISHER_URL, "publisher", &[]),
    )
    .await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(result["accepted"], false, "{result}");
    assert_eq!(result["reason"], "[publisher] publisher_not_named");
}

#[tokio::test]
async fn publisher_limits() {
    let node = state(None, false);
    name_publisher(&node, false).await;
    let items: Vec<Value> = (0..1_001)
        .map(|index| {
            remote_item(
                "music",
                &format!("target-{index}"),
                &format!("https://example.test/{index}.xml"),
            )
        })
        .collect();
    let (status, result) = send(
        Arc::clone(&node),
        payload(PUBLISHER_GUID, PUBLISHER_URL, "publisher", &items),
    )
    .await;
    assert_eq!(status, http::StatusCode::BAD_REQUEST);
    assert!(
        result["error"]
            .as_str()
            .unwrap_or_default()
            .starts_with("[publisher]")
    );

    // Task 011 adds the [publisher] reason check when the podcast route limit grows.
    let mut large = payload(PUBLISHER_GUID, PUBLISHER_URL, "publisher", &[]);
    large["feed_data"]["description"] = Value::String("x".repeat(3 * 1024 * 1024));
    let response = api::build_router(node)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ingest/feed")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&large).expect("serialize large body"),
                ))
                .expect("build large request"),
        )
        .await
        .expect("send large request");
    assert_eq!(response.status(), http::StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn a_publisher_feed_keeps_no_track() {
    let node = state(None, false);
    name_publisher(&node, false).await;
    let mut input = payload(PUBLISHER_GUID, PUBLISHER_URL, "publisher", &[]);
    input["feed_data"]["tracks"] = json!([{
        "track_guid":"publisher-local-track",
        "title":"Local track",
        "explicit":false
    }]);
    input["feed_data"]["live_items"] = json!([{
        "live_item_guid":"publisher-live-item",
        "title":"Live item",
        "status":"live",
        "explicit":false
    }]);
    let (status, result) = send(Arc::clone(&node), input).await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(result["accepted"], true, "{result}");
    let conn = node.db.reader().expect("reader");
    let tracks: i64 = conn
        .query_row(
            "SELECT count(*) FROM tracks WHERE track_guid='publisher-local-track'",
            [],
            |row| row.get(0),
        )
        .expect("count tracks");
    let live: i64 = conn
        .query_row(
            "SELECT count(*) FROM live_events WHERE live_item_guid='publisher-live-item'",
            [],
            |row| row.get(0),
        )
        .expect("count live items");
    assert_eq!(tracks, 0);
    assert_eq!(live, 0);
}

#[tokio::test]
async fn a_publisher_feed_runs_its_own_chain() {
    let node = state(Some("feed_guid,v4v_payment"), false);
    name_publisher(&node, false).await;
    let (status, result) = send(
        node,
        payload(PUBLISHER_GUID, PUBLISHER_URL, "publisher", &[]),
    )
    .await;
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(result["accepted"], false, "{result}");
    assert!(
        result["reason"]
            .as_str()
            .unwrap_or_default()
            .starts_with("[v4v_payment]")
    );
}
