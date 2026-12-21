// ADR 0133: the filter `agreed_role_other_than` keeps a publisher feed whose
// `agreed_roles` (ADR 0126 item 14) holds a minimum of one token that is not
// the value. The search and the publisher lists take it. The artist list
// refuses it, as it refuses `role`.

mod common;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0133-agreed-role-filter-crawl-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0133-agreed-role-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, TOKEN.to_string());
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-adr0133-agreed-role-admin-token".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(stophammer::api::SseRegistry::new()),
        skip_ssrf_validation: true,
        groups: common::test_groups_with_publisher_chain(),
        list_copies: stophammer::query::ListCopies::default(),
    })
}

async fn request(
    st: &Arc<stophammer::api::AppState>,
    method: &str,
    uri: &str,
    body: Option<&Value>,
) -> (http::StatusCode, Value) {
    if method == "POST"
        && uri == "/ingest/feed"
        && let Some(payload) = body
    {
        common::name_publisher_from_payload(
            &stophammer::api::build_router(Arc::clone(st)),
            payload,
        )
        .await;
    }
    let mut req = Request::builder().method(method).uri(uri);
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
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn get(st: &Arc<stophammer::api::AppState>, uri: &str) -> Value {
    let (status, body) = request(st, "GET", uri, None).await;
    assert!(status.is_success(), "ADR 0133: {uri} gave {status}: {body}");
    body
}

async fn ingest(st: &Arc<stophammer::api::AppState>, guid: &str, medium: &str, items: Value) {
    let url = format!("https://example.com/{guid}.xml");
    let payload = json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": format!("hash-{guid}"),
        "feed_data": {
            "feed_guid": guid,
            "title": format!("Backstage {guid}"),
            "raw_medium": medium,
            "explicit": false,
            "author_name": format!("Artist {guid}"),
            "remote_items": items,
            "tracks": []
        }
    });
    let (status, body) = request(st, "POST", "/ingest/feed", Some(&payload)).await;
    assert!(status.is_success(), "ingest {guid} gave {status}: {body}");
}

/// An item of an album that names `publisher` with `rel`.
fn names(publisher: &str, rel: &str) -> Value {
    json!({
        "position": 0,
        "medium": "publisher",
        "remote_feed_guid": publisher,
        "remote_feed_url": format!("https://example.com/{publisher}.xml"),
        "publisher_reference": true,
        "rel": rel,
    })
}

/// An item of a publisher feed that lists `album` with `rel`.
fn lists(album: &str, rel: &str) -> Value {
    json!({
        "position": 0,
        "medium": "music",
        "remote_feed_guid": album,
        "remote_feed_url": format!("https://example.com/{album}.xml"),
        "rel": rel,
    })
}

/// Four publisher feeds, each with one album:
///
/// - `pub-label`: the two sides give `label`. Agreed roles `["label"]`.
/// - `pub-both`: the two sides give `artist label`. Agreed roles
///   `["artist", "label"]`.
/// - `pub-artist`: the two sides give `artist`. Agreed roles `["artist"]`.
/// - `pub-claim`: the feed gives `label`, and the album names no publisher.
///   No confirmed link, so no agreed role.
async fn stored() -> Arc<stophammer::api::AppState> {
    let st = state(common::test_db_arc());
    for (publisher, rel) in [
        ("pub-label", "label"),
        ("pub-both", "artist label"),
        ("pub-artist", "artist"),
    ] {
        let album = format!("album-{publisher}");
        ingest(&st, &album, "music", json!([names(publisher, rel)])).await;
        ingest(&st, publisher, "publisher", json!([lists(&album, rel)])).await;
    }
    ingest(&st, "album-pub-claim", "music", json!([])).await;
    ingest(
        &st,
        "pub-claim",
        "publisher",
        json!([lists("album-pub-claim", "label")]),
    )
    .await;
    st
}

fn guids(body: &Value, key: &str) -> BTreeSet<String> {
    body["data"]
        .as_array()
        .expect("data is an array")
        .iter()
        .filter_map(|row| row[key].as_str().map(str::to_owned))
        .collect()
}

fn expected() -> BTreeSet<String> {
    ["pub-both", "pub-label"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn the_search_keeps_the_feeds_with_an_agreed_role_that_is_not_the_value() {
    let st = stored().await;
    let body = get(
        &st,
        "/v1/search?type=publisher&q=Backstage&agreed_role_other_than=artist&include=link_facts",
    )
    .await;
    assert_eq!(
        guids(&body, "entity_id"),
        expected(),
        "ADR 0133 §1: keep agreed label and agreed artist with label, remove agreed artist only and no agreed role: {body}"
    );
    let all = get(
        &st,
        "/v1/search?type=publisher&q=Backstage&include=link_facts",
    )
    .await;
    assert_eq!(
        guids(&all, "entity_id").len(),
        4,
        "the four publisher feeds match the text: {all}"
    );
}

#[tokio::test]
async fn a_search_with_only_the_field_runs() {
    let st = stored().await;
    let body = get(
        &st,
        "/v1/search?type=publisher&agreed_role_other_than=artist",
    )
    .await;
    assert_eq!(
        guids(&body, "entity_id"),
        expected(),
        "ADR 0133 §2: the field is a positive filter, so a search with no q runs: {body}"
    );
}

#[tokio::test]
async fn the_field_intersects_with_role() {
    let st = stored().await;
    let body = get(
        &st,
        "/v1/search?type=publisher&role=artist&agreed_role_other_than=artist",
    )
    .await;
    assert_eq!(
        guids(&body, "entity_id"),
        BTreeSet::from(["pub-both".to_owned()]),
        "ADR 0133 §2: a row must agree with each field: {body}"
    );
}

#[tokio::test]
async fn the_publisher_lists_keep_the_same_feeds_as_the_search() {
    let st = stored().await;
    for route in ["feeds/recent", "feeds/by-name"] {
        let body = get(
            &st,
            &format!("/v1/{route}?medium=publisher&agreed_role_other_than=artist&limit=50"),
        )
        .await;
        assert_eq!(
            guids(&body, "feed_guid"),
            expected(),
            "ADR 0133 §2: {route} keeps the feeds of the search: {body}"
        );
    }
}

#[tokio::test]
async fn wrong_uses_give_structured_errors() {
    let st = stored().await;
    for (uri, code) in [
        (
            "/v1/search?type=feed&q=Backstage&agreed_role_other_than=artist",
            "unsupported_filter",
        ),
        (
            "/v1/artist-names?agreed_role_other_than=artist",
            "unsupported_filter",
        ),
        (
            "/v1/search?type=publisher&agreed_role_other_than=label%20artist",
            "invalid_filter",
        ),
        (
            "/v1/search?type=publisher&agreed_role_other_than=artist&agreed_role_other_than=label",
            "invalid_filter",
        ),
    ] {
        let (status, body) = request(&st, "GET", uri, None).await;
        assert_eq!(status, http::StatusCode::BAD_REQUEST, "{uri}: {body}");
        assert_eq!(body["code"], code, "ADR 0133 §1 and §2: {uri}: {body}");
    }
}

#[tokio::test]
async fn the_capabilities_list_the_field_for_publisher_only() {
    let st = state(common::test_db_arc());
    let caps = get(&st, "/v1/node/capabilities").await;
    for kind in ["publisher", "feed", "track"] {
        let listed = caps["search_filters"][kind]
            .as_array()
            .expect("search_filters of the kind")
            .contains(&json!("agreed_role_other_than"));
        assert_eq!(listed, kind == "publisher", "ADR 0133 §2: {kind}: {caps}");
    }
    let listed = caps["list_filters"]["feeds/by-name"]["publisher"]
        .as_array()
        .expect("list_filters of the publisher rows")
        .contains(&json!("agreed_role_other_than"));
    assert!(listed, "ADR 0133 §2: list_filters: {caps}");
}
