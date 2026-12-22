//! ADR 0127: one request reads tracks through the shared track read function.

mod common;

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};
use stophammer::{
    api,
    node_mediums::{NodeGroups, NodeMediums},
    query, verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0127-token";
const FIRST: &str = "12700000-0000-4000-8000-000000000001";
const SECOND: &str = "12700000-0000-4000-8000-000000000002";
const PODCAST: &str = "12700000-0000-4000-8000-000000000003";

fn state(vars: &[(&str, &str)]) -> Arc<api::AppState> {
    state_with_db(vars, common::test_db_arc())
}

fn state_with_db(
    vars: &[(&str, &str)],
    db: Arc<std::sync::Mutex<rusqlite::Connection>>,
) -> Arc<api::AppState> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    let settings = NodeMediums::from_vars(&vars).expect("valid group settings");
    state_with_groups(db, NodeGroups::from_settings(&settings, TOKEN))
}

fn state_with_groups(
    db: Arc<std::sync::Mutex<rusqlite::Connection>>,
    groups: NodeGroups,
) -> Arc<api::AppState> {
    let signer = Arc::new(common::temp_signer("adr0127-signer"));
    let spec = verify::ChainSpec::parse_checked(verify::ChainSpec::DEFAULT)
        .expect("default music chain is valid");
    Arc::new(api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(verify::build_chain(&spec, TOKEN.into())),
        groups: Arc::new(groups),
        signer: Arc::clone(&signer),
        node_pubkey_hex: signer.pubkey_hex().to_string(),
        admin_token: "admin".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(api::SseRegistry::new()),
        list_copies: stophammer::query::ListCopies::default(),
        skip_ssrf_validation: true,
    })
}

fn two_group_state() -> Arc<api::AppState> {
    state(&[
        ("NODE_MEDIUMS", "music,podcast"),
        ("VERIFIER_CHAIN_PODCAST", "feed_guid"),
    ])
}

async fn send(app: axum::Router, method: Method, uri: &str, body: &str) -> (StatusCode, Value) {
    let response = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_owned()))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).expect("JSON response"),
    )
}

async fn batch(state: &Arc<api::AppState>, path: &str, pairs: Value) -> (StatusCode, Value) {
    send(
        api::build_router(Arc::clone(state)),
        Method::POST,
        path,
        &json!({"tracks": pairs}).to_string(),
    )
    .await
}

fn pair(feed: &str, track: &str) -> Value {
    json!({"feed_guid": feed, "track_guid": track})
}

async fn ingest(state: &Arc<api::AppState>, guid: &str, url: &str, medium: &str, tracks: &[&str]) {
    let tracks: Vec<_> = tracks
        .iter()
        .map(|guid| {
            json!({
                "track_guid": guid, "title": format!("Title {guid}"),
                "author_name": "Batch Artist", "pub_date": 1_700_000_000,
                "explicit": false,
                "payment_routes": [{"recipient_name": "Artist", "route_type": "node",
                    "address": "node-address", "split": 100, "fee": false}]
            })
        })
        .collect();
    let body = json!({
        "canonical_url": url, "source_url": url, "crawl_token": TOKEN,
        "http_status": 200, "content_hash": format!("hash-{guid}"),
        "feed_data": {"feed_guid": guid, "title": format!("Feed {guid}"),
            "raw_medium": medium, "explicit": false, "tracks": tracks,
            "feed_payment_routes": [{"recipient_name": "Artist", "route_type": "node",
                "address": "node-address", "split": 100, "fee": false}]}
    });
    let (status, answer) = send(
        api::build_router(Arc::clone(state)),
        Method::POST,
        "/ingest/feed",
        &body.to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accepted"], true, "{answer}");
}

async fn fixture() -> Arc<api::AppState> {
    let state = two_group_state();
    ingest(
        &state,
        FIRST,
        "https://batch.test/first.xml",
        "music",
        &["first", "second"],
    )
    .await;
    ingest(
        &state,
        SECOND,
        "https://batch.test/second.xml",
        "music",
        &["third"],
    )
    .await;
    ingest(
        &state,
        PODCAST,
        "https://batch.test/podcast.xml",
        "podcast",
        &["foreign-episode"],
    )
    .await;
    state
}

#[tokio::test]
async fn each_result_is_the_object_of_the_single_route() {
    let state = fixture().await;
    let pairs = [
        (SECOND, "third"),
        (FIRST, "second"),
        (FIRST, "first"),
        (FIRST, "second"),
    ];
    for include in [
        String::new(),
        format!("?include={}", query::TRACK_INCLUDES.join(",")),
    ] {
        let requested: Vec<_> = pairs
            .iter()
            .map(|(feed, track)| pair(feed, track))
            .collect();
        let (status, answer) = batch(
            &state,
            &format!("/v1/track-batch{include}"),
            json!(requested),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(
            answer["data"].as_array().expect("results").len(),
            pairs.len()
        );
        assert_eq!(
            answer["pagination"],
            json!({"cursor": null, "has_more": false})
        );
        for (index, (feed, track)) in pairs.iter().enumerate() {
            let (status, single) = send(
                api::build_router(Arc::clone(&state)),
                Method::GET,
                &format!("/v1/feeds/{feed}/tracks/{track}{include}"),
                "",
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{single}");
            assert_eq!(answer["data"][index]["track"], single["data"]);
            assert_eq!(answer["data"][index]["feed_guid"], *feed);
            assert_eq!(answer["data"][index]["track_guid"], *track);
            assert_eq!(answer["data"][index]["superseded_by"], Value::Null);
            assert_eq!(answer["data"][index].as_object().expect("result").len(), 4);
        }
    }
}

#[tokio::test]
async fn an_unknown_pair_gives_a_null_track() {
    let state = fixture().await;
    let (status, answer) = batch(
        &state,
        "/v1/track-batch",
        json!([
            pair("unknown", "first"),
            pair(FIRST, "unknown"),
            pair(FIRST, "first")
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for index in 0..2 {
        let row = answer["data"][index].as_object().expect("result");
        assert_eq!(row.get("track"), Some(&Value::Null));
        assert_eq!(row.get("superseded_by"), Some(&Value::Null));
    }
    assert!(answer["data"][2]["track"].is_object());
}

#[tokio::test]
async fn a_list_above_the_limit_gives_400() {
    let state = fixture().await;
    for (count, expected) in [(101, StatusCode::BAD_REQUEST), (100, StatusCode::OK)] {
        let (status, answer) = batch(
            &state,
            "/v1/track-batch",
            json!(vec![pair(FIRST, "first"); count]),
        )
        .await;
        assert_eq!(status, expected, "{answer}");
        if count == 101 {
            assert!(answer["error"].as_str().expect("error").contains("100"));
            assert!(answer.get("data").is_none());
            let schemas = &serde_json::to_value(stophammer::openapi::primary_document())
                .expect("the document")["components"]["schemas"];
            assert_eq!(
                schemas["TrackBatchRequest"]["properties"]["tracks"]["maxItems"],
                query::TRACK_BATCH_LIMIT,
                "ADR 0127 §2: the document and the handler must give one limit"
            );
        } else {
            assert_eq!(answer["data"].as_array().expect("results").len(), count);
        }
    }
}

#[tokio::test]
async fn a_body_larger_than_two_mib_gives_400_and_no_results() {
    let mut body = String::from(r#"{"tracks":[]}"#).into_bytes();
    body.resize(2 * 1024 * 1024 + 1, b' ');
    let body = String::from_utf8(body).expect("valid JSON text");
    let (status, answer) = send(
        api::build_router(two_group_state()),
        Method::POST,
        "/v1/track-batch",
        &body,
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert!(answer["error"].is_string(), "{answer}");
    assert!(answer.get("data").is_none(), "{answer}");
}

#[tokio::test]
async fn an_old_feed_guid_gives_superseded_by() {
    let state = fixture().await;
    let new_guid = "12700000-0000-4000-8000-000000000004";
    ingest(
        &state,
        new_guid,
        "https://batch.test/first.xml",
        "music",
        &["first", "second"],
    )
    .await;
    let (status, answer) = batch(&state, "/v1/track-batch", json!([pair(FIRST, "first")])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        answer["data"][0],
        json!({"feed_guid": FIRST, "track_guid": "first",
        "track": null, "superseded_by": new_guid})
    );
}

#[tokio::test]
async fn an_empty_list_gives_an_empty_answer() {
    let (status, answer) = batch(&two_group_state(), "/v1/track-batch", json!([])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["data"], json!([]));
    assert_eq!(
        answer["pagination"],
        json!({"cursor": null, "has_more": false})
    );
}

#[tokio::test]
async fn a_body_with_another_form_gives_400() {
    let state = two_group_state();
    for body in [
        "",
        "{",
        "null",
        "[]",
        "{}",
        "{\"tracks\":null}",
        "{\"tracks\":[{}]}",
        "{\"tracks\":[{\"feed_guid\":1,\"track_guid\":\"a\"}]}",
        "{\"tracks\":[[\"feed\",\"track\"]]}",
        "[[]]",
    ] {
        let (status, answer) = send(
            api::build_router(Arc::clone(&state)),
            Method::POST,
            "/v1/track-batch",
            body,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert!(answer["error"].is_string(), "{answer}");
    }
}

#[tokio::test]
async fn a_path_gives_no_track_of_another_group() {
    let state = fixture().await;
    for (prefix, own, foreign) in [
        (
            "/v1",
            pair(FIRST, "first"),
            pair(PODCAST, "foreign-episode"),
        ),
        (
            "/music/v1",
            pair(FIRST, "first"),
            pair(PODCAST, "foreign-episode"),
        ),
        (
            "/podcast/v1",
            pair(PODCAST, "foreign-episode"),
            pair(FIRST, "first"),
        ),
    ] {
        let foreign_title = format!("Title {}", foreign["track_guid"].as_str().expect("GUID"));
        let (status, answer) = batch(
            &state,
            &format!("{prefix}/track-batch"),
            json!([own, foreign]),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(answer["data"][0]["track"].is_object(), "{answer}");
        assert_eq!(answer["data"][1]["track"], Value::Null);
        assert_eq!(answer["data"][1]["superseded_by"], Value::Null);
        assert!(!answer.to_string().contains(&foreign_title), "{answer}");
    }
}

#[tokio::test]
async fn the_route_is_on_the_read_only_router() {
    let state = fixture().await;
    for prefix in ["/v1", "/music/v1", "/podcast/v1"] {
        let requested = if prefix == "/podcast/v1" {
            pair(PODCAST, "foreign-episode")
        } else {
            pair(FIRST, "first")
        };
        let (status, answer) = send(
            api::build_readonly_router(Arc::clone(&state)),
            Method::POST,
            &format!("{prefix}/track-batch"),
            &json!({"tracks": [requested]}).to_string(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(answer["data"][0]["track"].is_object());
    }
}

#[tokio::test]
async fn the_capabilities_list_track_batch() {
    let state = two_group_state();
    for prefix in ["/v1", "/music/v1", "/podcast/v1"] {
        let (status, answer) = send(
            api::build_router(Arc::clone(&state)),
            Method::GET,
            &format!("{prefix}/node/capabilities"),
            "",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            answer["capabilities"]
                .as_array()
                .expect("capabilities")
                .contains(&json!("track_batch"))
        );
    }
}
