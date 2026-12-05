mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0124-crawl-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0124-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, TOKEN.to_string());
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-adr0124-admin-token".into(),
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
    uri: &str,
    payload: Option<Value>,
) -> (http::StatusCode, Value) {
    let response = stophammer::api::build_router(Arc::clone(st))
        .oneshot(
            Request::builder()
                .method(if payload.is_some() { "POST" } else { "GET" })
                .uri(uri)
                .header("Content-Type", "application/json")
                .body(payload.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                .expect("ADR 0124: build the request"),
        )
        .await
        .expect("ADR 0124: send the request");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("ADR 0124: read the body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).expect("ADR 0124: decode JSON"),
    )
}

async fn get(st: &Arc<stophammer::api::AppState>, uri: &str) -> Value {
    let (status, body) = request(st, uri, None).await;
    assert_eq!(
        status,
        http::StatusCode::OK,
        "ADR 0124: accept {uri}: {body}"
    );
    body
}

async fn ingest(st: &Arc<stophammer::api::AppState>, guid: &str, medium: &str, items: Value) {
    let url = format!("https://example.com/{guid}.xml");
    let payload = json!({
        "canonical_url": url, "source_url": url, "crawl_token": TOKEN,
        "http_status": 200, "content_hash": format!("hash-{guid}"),
        "feed_data": {
            "feed_guid": guid, "title": format!("Feed {guid}"),
            "raw_medium": medium, "explicit": false,
            "author_name": format!("Artist {guid}"), "remote_items": items,
        }
    });
    let payload =
        common::with_publisher_target(&stophammer::api::build_router(Arc::clone(st)), &payload)
            .await;
    let (status, body) = request(st, "/ingest/feed", Some(payload)).await;
    assert!(status.is_success(), "ADR 0124: ingest {guid}: {body}");
    assert_eq!(
        body["accepted"], true,
        "ADR 0124: admit the test feed {guid}: {body}"
    );
}

fn link(guid: &str, medium: &str, rel: Option<&str>) -> Value {
    let mut row = json!({
        "position": 0, "medium": medium, "remote_feed_guid": guid,
        "remote_feed_url": format!("https://example.com/{guid}.xml"),
        "publisher_reference": medium == "publisher",
    });
    if let Some(rel) = rel {
        row["rel"] = json!(rel);
    }
    row
}

async fn add_link(
    st: &Arc<stophammer::api::AppState>,
    guid: &str,
    medium: &str,
    publisher_rel: &str,
    other_rel: Option<&str>,
    confirmed: bool,
) {
    let target = format!("target-{guid}");
    let back = if confirmed {
        json!([link(guid, "publisher", other_rel)])
    } else {
        json!([])
    };
    ingest(st, &target, medium, back).await;
    ingest(
        st,
        guid,
        "publisher",
        json!([link(&target, medium, Some(publisher_rel))]),
    )
    .await;
}

async fn setup() -> Arc<stophammer::api::AppState> {
    let st = state(common::test_db_arc());
    add_link(&st, "label-a", "music", " LABEL ", None, true).await;
    add_link(&st, "label-b", "music", "label", None, true).await;
    add_link(&st, "artist", "music", "artist", None, true).await;
    add_link(&st, "music-curator", "music", "curator", None, true).await;
    add_link(&st, "custom", "music", "producer", Some("producer"), true).await;
    add_link(&st, "curator", "musicL", "curator", Some("curator"), true).await;
    add_link(
        &st,
        "playlist-artist",
        "musicL",
        "artist",
        Some("artist"),
        true,
    )
    .await;
    add_link(&st, "one-side", "musicL", "curator", None, true).await;
    add_link(&st, "one-way", "musicL", "curator", Some("curator"), false).await;
    add_link(&st, "conflict", "musicL", "curator", Some("artist"), true).await;
    // Two tokens: equal sets agree, and sets that differ in one token
    // conflict, also when the two sets hold `curator`.
    add_link(
        &st,
        "multi-agreed",
        "musicL",
        "Curator, label",
        Some("label curator"),
        true,
    )
    .await;
    add_link(
        &st,
        "multi-conflict",
        "musicL",
        "curator, label",
        Some("curator, artist"),
        true,
    )
    .await;
    ingest(&st, "empty", "publisher", json!([])).await;
    st
}

fn ids(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .expect("ADR 0124: return data")
        .iter()
        .map(|row| {
            row["entity_id"]
                .as_str()
                .expect("ADR 0124: return entity_id")
                .to_owned()
        })
        .collect()
}

#[tokio::test]
async fn a_role_filter_keeps_only_the_feeds_with_the_token() {
    let st = setup().await;
    for suffix in [
        "",
        "&q=Feed",
        "&sort=name",
        "&sort=date",
        "&q=Feed&sort=name",
        "&q=Feed&sort=date&reverse=true",
    ] {
        let body = get(
            &st,
            &format!("/v1/search?type=publisher&role=label{suffix}"),
        )
        .await;
        let mut found = ids(&body);
        found.sort();
        assert_eq!(
            found,
            ["label-a", "label-b"],
            "ADR 0124: filter each SQL form: {body}"
        );
    }
    let first = get(
        &st,
        "/v1/search?type=publisher&role=%20LABEL%20&sort=name&limit=1",
    )
    .await;
    assert_eq!(
        ids(&first),
        ["label-a"],
        "ADR 0124: normalize the token and fill page one"
    );
    assert_eq!(
        first["pagination"]["has_more"], true,
        "ADR 0124: retain the next match"
    );
    let cursor = first["pagination"]["cursor"]
        .as_str()
        .expect("ADR 0124: return a cursor");
    let second = get(
        &st,
        &format!("/v1/search?type=publisher&role=label&sort=name&limit=1&cursor={cursor}"),
    )
    .await;
    assert_eq!(
        ids(&second),
        ["label-b"],
        "ADR 0124: apply the filter before pagination"
    );
    assert_eq!(
        second["pagination"]["has_more"], false,
        "ADR 0124: finish the filtered list"
    );
    let unknown = get(&st, "/v1/search?type=publisher&role=unknown").await;
    assert!(
        ids(&unknown).is_empty(),
        "ADR 0124: an empty GUID array matches no feed"
    );
}

#[tokio::test]
async fn curator_needs_a_playlist_link_that_agrees_on_curator() {
    let st = setup().await;
    let body = get(&st, "/v1/search?type=publisher&role=curator&sort=name").await;
    assert_eq!(
        ids(&body),
        ["curator", "multi-agreed", "music-curator"],
        "ADR 0124: require playlist agreement and retain stated_rels"
    );
    let artist = get(&st, "/v1/search?type=publisher&role=artist").await;
    assert_eq!(
        ids(&artist),
        ["artist"],
        "ADR 0124: playlist artist links add no role token"
    );
}

#[tokio::test]
async fn not_role_removes_the_token_and_keeps_a_feed_with_no_role() {
    let st = setup().await;
    for suffix in [
        "",
        "&q=Feed",
        "&sort=name",
        "&sort=date",
        "&q=Feed&sort=name",
        "&q=Feed&sort=date",
    ] {
        let body = get(
            &st,
            &format!("/v1/search?type=publisher&not_role=label{suffix}"),
        )
        .await;
        let found = ids(&body);
        assert!(
            found.contains(&"empty".to_owned()),
            "ADR 0124: keep feeds with no role for {suffix}: {body}"
        );
        assert_eq!(
            found.len(),
            11,
            "ADR 0124: retain every other publisher: {body}"
        );
        assert!(
            !found.iter().any(|guid| guid.starts_with("label-")),
            "ADR 0124: remove each label"
        );
    }
    let union = get(
        &st,
        "/v1/search?type=publisher&not_role=label&not_role=label&not_role=curator",
    )
    .await;
    assert_eq!(
        ids(&union).len(),
        8,
        "ADR 0124: remove the union without duplicate GUIDs"
    );
    let both = get(&st, "/v1/search?type=publisher&role=label&not_role=label").await;
    assert!(
        ids(&both).is_empty(),
        "ADR 0124: combine positive and negative conditions"
    );
}

async fn error(st: &Arc<stophammer::api::AppState>, query: &str, code: &str) {
    let (status, body) = request(st, &format!("/v1/search?{query}"), None).await;
    assert_eq!(
        status,
        http::StatusCode::BAD_REQUEST,
        "ADR 0124: reject {query}: {body}"
    );
    assert_eq!(
        body["code"], code,
        "ADR 0124: return the filter error code: {body}"
    );
}

#[tokio::test]
async fn a_role_filter_on_another_type_is_unsupported() {
    let st = state(common::test_db_arc());
    for name in ["role", "not_role"] {
        for prefix in ["", "type=feed&", "type=track&"] {
            error(&st, &format!("{prefix}{name}=label"), "unsupported_filter").await;
        }
    }
}

#[tokio::test]
async fn a_role_value_must_be_one_token() {
    let st = state(common::test_db_arc());
    for query in [
        "role=",
        "role=label,artist",
        "role=label&role=label",
        "not_role=",
        "not_role=label%20artist",
    ] {
        error(&st, &format!("type=publisher&{query}"), "invalid_filter").await;
    }
}

#[tokio::test]
async fn eleven_exclusions_with_not_role_give_the_limit_error() {
    let st = state(common::test_db_arc());
    let mut query = "type=publisher&not_role=label".to_owned();
    for _ in 0..10 {
        query.push_str("&not_title=other");
    }
    error(&st, &query, "invalid_filter").await;
    error(
        &st,
        &format!("type=publisher{}", "&not_role=label".repeat(11)),
        "invalid_filter",
    )
    .await;
    let ten = get(
        &st,
        &format!("/v1/search?type=publisher{}", "&not_role=label".repeat(10)),
    )
    .await;
    assert!(ids(&ten).is_empty(), "ADR 0124: accept ten exclusions");
}

#[tokio::test]
async fn the_capabilities_name_the_role_filter() {
    let st = state(common::test_db_arc());
    let body = get(&st, "/v1/node/capabilities").await;
    assert!(
        body["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("search_role_filter")),
        "ADR 0124: declare the capability"
    );
    for kind in ["publisher", "feed", "track"] {
        for name in ["role", "not_role"] {
            assert_eq!(
                body["search_filters"][kind]
                    .as_array()
                    .unwrap()
                    .contains(&json!(name)),
                kind == "publisher",
                "ADR 0124: declare roles only for publisher"
            );
        }
    }
    let spec = get(&st, "/openapi.json").await;
    for name in ["role", "not_role"] {
        assert!(
            spec["paths"]["/v1/search"]["get"]["parameters"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == name),
            "ADR 0124: declare {name} in OpenAPI"
        );
    }
}

#[tokio::test]
async fn the_role_set_matches_the_publisher_view() {
    let st = setup().await;
    let facts = get(&st, "/v1/feeds/recent?medium=publisher&include=link_facts").await;
    for token in ["label", "artist", "curator", "producer", "unknown"] {
        let body = get(&st, &format!("/v1/search?type=publisher&role={token}")).await;
        let found = ids(&body);
        for guid in [
            "label-a",
            "label-b",
            "artist",
            "music-curator",
            "custom",
            "curator",
            "playlist-artist",
            "one-side",
            "one-way",
            "conflict",
            "multi-agreed",
            "multi-conflict",
            "empty",
        ] {
            let view = get(&st, &format!("/v1/feeds/{guid}?include=publisher")).await;
            let data = &view["data"];
            let facts_row = facts["data"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["feed_guid"] == guid)
                .expect("ADR 0124: return publisher facts");
            let stated = facts_row["stated_rels"]
                .as_array()
                .is_some_and(|roles| roles.contains(&json!(token)));
            let curator = token == "curator"
                && data["publisher"].as_array().unwrap().iter().any(|row| {
                    row["direction"] == "publisher_to_playlist"
                        && row["two_way_validated"] == true
                        && row["role_agreement"] == "both"
                        && row["publisher_rel"].as_str().is_some_and(|rel| {
                            rel.to_lowercase()
                                .split(|c: char| c == ',' || c.is_whitespace())
                                .any(|t| t == "curator")
                        })
                });
            assert_eq!(
                found.iter().any(|id| id == guid),
                stated || curator,
                "ADR 0124: use the publisher view role set for {guid}, {token}: {view}"
            );
        }
    }
}
