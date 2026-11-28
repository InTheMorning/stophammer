//! ADR 0110 task 005: admission lists control feeds in a held group.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use stophammer::{
    api,
    node_mediums::{NodeGroups, NodeMediums},
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0110-admission-token";
const ADMIN: &str = "adr0110-admission-admin";
const GUID_ONE: &str = "00000000-0000-4000-8000-000000000001";
const GUID_TWO: &str = "00000000-0000-4000-8000-000000000002";
const OLD_URL: &str = "https://example.test/listed.xml";
const NEW_URL: &str = "https://example.test/moved.xml";
const OTHER_URL: &str = "https://example.test/other.xml";

fn make_state(admission: &str) -> Arc<api::AppState> {
    let vars = HashMap::from([
        ("NODE_MEDIUMS".into(), "music,podcast".into()),
        ("MEDIUM_ADMISSION_PODCAST".into(), admission.into()),
        ("VERIFIER_CHAIN_PODCAST".into(), "feed_guid".into()),
        ("VERIFIER_CHAIN_PUBLISHER".into(), "feed_guid".into()),
    ]);
    let settings = NodeMediums::from_vars(&vars).expect("valid group settings");
    let groups = Arc::new(NodeGroups::from_settings(&settings, TOKEN));
    let signer = Arc::new(common::temp_signer("adr0110-admission-signer"));
    let music_spec = verify::ChainSpec::parse_checked(verify::ChainSpec::DEFAULT)
        .expect("default music chain is valid");
    Arc::new(api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(common::test_db_arc()),
        chain: Arc::new(verify::build_chain(&music_spec, TOKEN.into())),
        groups,
        signer: Arc::clone(&signer),
        node_pubkey_hex: signer.pubkey_hex().to_string(),
        admin_token: ADMIN.into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(api::SseRegistry::new()),
        source_gone_hosts: vec![],
        artist_name_cache: stophammer::query::ArtistNameCache::default(),
        skip_ssrf_validation: true,
    })
}

async fn send(
    app: axum::Router,
    method: Method,
    uri: &str,
    token_header: Option<(&str, &str)>,
    body: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some((name, value)) = token_header {
        builder = builder.header(name, value);
    }
    let response = app
        .oneshot(
            builder
                .body(Body::from(
                    serde_json::to_vec(&body).expect("serialize body"),
                ))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("read response")
        .to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn feed(guid: &str, url: &str, medium: &str, hash: &str) -> Value {
    json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": hash,
        "feed_data": {
            "feed_guid": guid,
            "title": format!("Admission {guid}"),
            "raw_medium": medium,
            "explicit": false,
            "tracks": [],
            "remote_items": []
        }
    })
}

async fn put_urls(app: Arc<api::AppState>, urls: Value, token: &str) -> (StatusCode, Value) {
    send(
        api::build_router(app),
        Method::PUT,
        "/ingest/admission/podcast",
        None,
        json!({"crawl_token": token, "urls": urls}),
    )
    .await
}

#[tokio::test]
async fn a_list_group_admits_only_listed_urls() {
    let state = make_state("list");
    let payload = feed(GUID_ONE, OLD_URL, "podcast", "admission-one");
    let (status, body) = send(
        api::build_router(Arc::clone(&state)),
        Method::POST,
        "/ingest/feed",
        None,
        payload.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body["reason"]
            .as_str()
            .expect("refusal")
            .starts_with("[medium_group]")
    );

    let (status, body) = put_urls(Arc::clone(&state), json!([OLD_URL]), TOKEN).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["added"], json!([OLD_URL]));
    let (status, body) = send(
        api::build_router(state),
        Method::POST,
        "/ingest/feed",
        None,
        payload,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["accepted"], true);
}

#[tokio::test]
async fn only_a_recorded_move_keeps_the_admission() {
    let state = make_state("list");
    put_urls(Arc::clone(&state), json!([OLD_URL]), TOKEN).await;
    let (status, body) = send(
        api::build_router(Arc::clone(&state)),
        Method::POST,
        "/ingest/feed",
        None,
        feed(GUID_ONE, OLD_URL, "podcast", "move-start"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["accepted"], true);

    let mut spoof = feed(GUID_ONE, OTHER_URL, "podcast", "move-spoof");
    spoof["canonical_url"] = json!(OTHER_URL);
    let (status, body) = send(
        api::build_router(Arc::clone(&state)),
        Method::POST,
        "/ingest/feed",
        None,
        spoof,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body["reason"]
            .as_str()
            .expect("refusal")
            .starts_with("[medium_group]")
    );

    let mut moved = feed(GUID_ONE, NEW_URL, "podcast", "move-accepted");
    moved["source_url"] = json!(OLD_URL);
    moved["redirects"] = json!([{ "url": OLD_URL, "status": 301 }]);
    let (status, body) = send(
        api::build_router(state),
        Method::POST,
        "/ingest/feed",
        None,
        moved,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["accepted"], true);
}

#[tokio::test]
async fn a_publisher_feed_skips_the_list() {
    let state = make_state("list");
    let mut music = feed(GUID_TWO, OTHER_URL, "music", "publisher-music");
    music["feed_data"]["feed_payment_routes"] = json!([{
        "recipient_name": "Test",
        "route_type": "node",
        "address": "test-address",
        "split": 100,
        "fee": false
    }]);
    music["feed_data"]["remote_items"] = json!([{
        "position": 0,
        "medium": "publisher",
        "remote_feed_guid": GUID_ONE,
        "remote_feed_url": OTHER_URL
    }]);
    let (status, body) = send(
        api::build_router(Arc::clone(&state)),
        Method::POST,
        "/ingest/feed",
        None,
        music,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["accepted"], true);

    let publisher = feed(GUID_ONE, OTHER_URL, "publisher", "publisher-feed");
    let (status, body) = send(
        api::build_router(state),
        Method::POST,
        "/ingest/feed",
        None,
        publisher,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["accepted"], true);
}

#[tokio::test]
async fn the_admission_route() {
    let state = make_state("list");
    assert_eq!(
        put_urls(Arc::clone(&state), json!([OLD_URL, OTHER_URL]), TOKEN)
            .await
            .0,
        StatusCode::OK
    );
    let (status, body) = put_urls(Arc::clone(&state), json!([OTHER_URL, NEW_URL]), TOKEN).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["added"], json!([NEW_URL]));
    assert_eq!(body["removed"], json!([OLD_URL]));

    let (status, _) = put_urls(Arc::clone(&state), json!([]), TOKEN).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = send(
        api::build_router(Arc::clone(&state)),
        Method::PUT,
        "/ingest/admission/podcast",
        None,
        json!({"crawl_token": TOKEN, "urls": [OTHER_URL, NEW_URL]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["added"], json!([]));

    assert_eq!(
        put_urls(Arc::clone(&state), json!([OLD_URL]), "wrong")
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let open = make_state("open");
    assert_eq!(
        put_urls(open, json!([OLD_URL]), TOKEN).await.0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn the_unlisted_route() {
    let state = make_state("list");
    put_urls(Arc::clone(&state), json!([OLD_URL, OTHER_URL]), TOKEN).await;
    for (guid, url, hash) in [
        (GUID_ONE, OTHER_URL, "unlisted-seed"),
        (GUID_TWO, OLD_URL, "moved-seed"),
    ] {
        let (status, body) = send(
            api::build_router(Arc::clone(&state)),
            Method::POST,
            "/ingest/feed",
            None,
            feed(guid, url, "podcast", hash),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["accepted"], true);
    }
    let mut moved = feed(GUID_TWO, NEW_URL, "podcast", "moved-after-seed");
    moved["source_url"] = json!(OLD_URL);
    moved["redirects"] = json!([{ "url": OLD_URL, "status": 301 }]);
    let (status, body) = send(
        api::build_router(Arc::clone(&state)),
        Method::POST,
        "/ingest/feed",
        None,
        moved,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["accepted"], true);

    put_urls(Arc::clone(&state), json!([OLD_URL]), TOKEN).await;
    let (status, body) = send(
        api::build_router(Arc::clone(&state)),
        Method::GET,
        "/v1/admission/podcast/unlisted",
        Some(("X-Admin-Token", ADMIN)),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().expect("feed rows").len(), 1);
    assert_eq!(body[0]["feed_guid"], GUID_ONE);
    assert_eq!(body[0]["source_url"], OTHER_URL);
    assert!(body[0]["title"].as_str().is_some());
    assert!(body[0]["updated_at"].as_i64().is_some());

    let (status, _) = send(
        api::build_router(state),
        Method::GET,
        "/v1/admission/podcast/unlisted",
        None,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_community_router_has_no_admission_route() {
    let state = make_state("list");
    let response = api::build_readonly_router(Arc::clone(&state))
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/ingest/admission/podcast")
                .body(Body::from("{}"))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let doc = serde_json::to_value(stophammer::openapi::readonly_document())
        .expect("readonly OpenAPI document");
    assert!(doc["paths"].get("/ingest/admission/{group}").is_none());
    assert!(doc["paths"].get("/v1/admission/{group}/unlisted").is_none());
}
