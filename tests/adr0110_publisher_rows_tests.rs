//! ADR 0110 task 007: publisher rows follow their target feeds.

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

const TOKEN: &str = "adr0110-task007-token";
const MUSIC_GUID: &str = "20000000-0000-4000-8000-000000000001";
const PODCAST_GUID: &str = "20000000-0000-4000-8000-000000000002";
const PUBLISHER_GUID: &str = "20000000-0000-4000-8000-000000000003";
const LATE_GUID: &str = "20000000-0000-4000-8000-000000000005";
const LATE_MUSIC_GUID: &str = "20000000-0000-4000-8000-000000000006";
const PODCAST_PUBLISHER_GUID: &str = "20000000-0000-4000-8000-000000000007";
const UNLISTED_MUSIC_GUID: &str = "20000000-0000-4000-8000-000000000008";
const MUSIC_URL: &str = "https://task007.example.test/music.xml";
const PODCAST_URL: &str = "https://task007.example.test/podcast.xml";
const PUBLISHER_URL: &str = "https://task007.example.test/publisher.xml";

fn state() -> Arc<api::AppState> {
    let vars = HashMap::from([
        ("NODE_MEDIUMS".into(), "music,podcast".into()),
        ("VERIFIER_CHAIN_PODCAST".into(), "feed_guid".into()),
        ("VERIFIER_CHAIN_PUBLISHER".into(), "feed_guid".into()),
    ]);
    let settings = NodeMediums::from_vars(&vars).expect("valid group settings");
    let groups = Arc::new(NodeGroups::from_settings(&settings, TOKEN));
    let signer = Arc::new(common::temp_signer("adr0110-task007-signer"));
    let spec =
        verify::ChainSpec::parse_checked(verify::ChainSpec::DEFAULT).expect("valid music chain");
    Arc::new(api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(common::test_db_arc()),
        chain: Arc::new(verify::build_chain(&spec, TOKEN.into())),
        groups,
        signer: Arc::clone(&signer),
        node_pubkey_hex: signer.pubkey_hex().to_string(),
        admin_token: "admin".into(),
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
    state: &Arc<api::AppState>,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = api::build_router(Arc::clone(state))
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&body).expect("serialize request"),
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

async fn retire(state: &Arc<api::AppState>, guid: &str) -> StatusCode {
    let response = api::build_router(Arc::clone(state))
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/v1/feeds/{guid}?block=false"))
                .header("x-admin-token", "admin")
                .body(Body::empty())
                .expect("build retire request"),
        )
        .await
        .expect("send retire request");
    response.status()
}

fn publisher_event_count(state: &Arc<api::AppState>) -> i64 {
    let conn = state.db.writer().lock().expect("lock test database");
    conn.query_row(
        "SELECT COUNT(*) FROM events WHERE subject_guid = ?1",
        [PUBLISHER_GUID],
        |row| row.get(0),
    )
    .expect("count publisher events")
}

fn feed(guid: &str, medium: &str, url: &str, remote_items: Value) -> Value {
    let mut feed_data = json!({
        "feed_guid": guid,
        "title": format!("Task 007 {medium}"),
        "author_name": format!("Task 007 {medium} author"),
        "raw_medium": medium,
        "explicit": false,
        "tracks": [],
        "remote_items": [],
        "live_items": []
    });
    let content_hash = format!("hash-{guid}-{remote_items}");
    feed_data["remote_items"] = remote_items;
    if medium == "music" {
        feed_data["feed_payment_routes"] = json!([{
            "recipient_name": "Test",
            "route_type": "node",
            "address": "test-address",
            "split": 100,
            "fee": false
        }]);
    }
    json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": content_hash,
        "feed_data": feed_data
    })
}

async fn ingest(state: &Arc<api::AppState>, body: Value) {
    let (status, answer) = send(state, Method::POST, "/ingest/feed", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accepted"], true, "{answer}");
}

/// A music feed that names `publisher_guid` as its publisher (ADR 0110 §7.2a).
fn music_naming(guid: &str, url: &str, publisher_guid: &str, publisher_url: &str) -> Value {
    feed(
        guid,
        "music",
        url,
        json!([{
            "position": 0,
            "medium": "publisher",
            "remote_feed_guid": publisher_guid,
            "remote_feed_url": publisher_url,
            "publisher_reference": true
        }]),
    )
}

/// One item of a publisher feed, with no `medium` attribute.
fn bare_item(position: i64, guid: &str, url: &str) -> Value {
    json!({
        "position": position,
        "remote_feed_guid": guid,
        "remote_feed_url": url
    })
}

async fn get(state: &Arc<api::AppState>, uri: &str) -> (StatusCode, Value) {
    send(state, Method::GET, uri, Value::Null).await
}

fn rows_of<'a>(body: &'a Value, field: &str) -> &'a Vec<Value> {
    body["data"][field]
        .as_array()
        .unwrap_or_else(|| panic!("{field} must be a list: {body}"))
}

/// True when a row of `data` is the feed `guid`: a feed row gives `feed_guid`
/// and a search row gives `entity_id`. A row that only names the GUID, such as
/// `publisher_feed_guid` of a music feed, does not count.
fn has_row(body: &Value, guid: &str) -> bool {
    body["data"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|row| row["feed_guid"] == guid || row["entity_id"] == guid)
    })
}

#[tokio::test]
async fn an_item_with_no_attribute_gets_the_group_of_its_target() {
    let state = state();
    ingest(
        &state,
        music_naming(MUSIC_GUID, MUSIC_URL, PUBLISHER_GUID, PUBLISHER_URL),
    )
    .await;
    ingest(
        &state,
        feed(
            PUBLISHER_GUID,
            "publisher",
            PUBLISHER_URL,
            json!([bare_item(0, MUSIC_GUID, MUSIC_URL)]),
        ),
    )
    .await;

    let (status, body) = get(
        &state,
        &format!("/v1/feeds/{PUBLISHER_GUID}?include=publisher"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = rows_of(&body, "publisher");
    assert_eq!(rows.len(), 1, "{body}");
    assert_eq!(rows[0]["direction"], "publisher_to_music", "{body}");
    assert_eq!(rows[0]["remote_feed_guid"], MUSIC_GUID, "{body}");
}

#[tokio::test]
async fn an_unresolved_item_is_in_no_path() {
    let state = state();
    ingest(
        &state,
        music_naming(MUSIC_GUID, MUSIC_URL, PUBLISHER_GUID, PUBLISHER_URL),
    )
    .await;
    ingest(
        &state,
        feed(PODCAST_GUID, "podcast", PODCAST_URL, json!([])),
    )
    .await;
    ingest(
        &state,
        feed(
            PUBLISHER_GUID,
            "publisher",
            PUBLISHER_URL,
            json!([
                bare_item(0, MUSIC_GUID, MUSIC_URL),
                bare_item(1, PODCAST_GUID, PODCAST_URL),
                {
                    "position": 2,
                    "medium": "music",
                    "remote_feed_guid": "unheld-target",
                    "remote_feed_url": "https://task007.example.test/unheld.xml"
                }
            ]),
        ),
    )
    .await;

    for path in ["/v1", "/podcast/v1"] {
        let (status, body) = get(
            &state,
            &format!("{path}/feeds/{PUBLISHER_GUID}?include=publisher,remote_items,podroll"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert_eq!(rows_of(&body, "publisher").len(), 1, "{path}: {body}");
        assert_eq!(rows_of(&body, "remote_items").len(), 1, "{path}: {body}");
        assert!(
            !body.to_string().contains("unheld-target"),
            "{path}: {body}"
        );
        let (status, counts) = get(&state, &format!("{path}/publisher-links/stats")).await;
        assert_eq!(status, StatusCode::OK, "{path}: {counts}");
        assert_eq!(counts["data"]["listed_links"], 1, "{path}: {counts}");
        assert_eq!(counts["data"]["unresolved"], 0, "{path}: {counts}");
    }
}

#[tokio::test]
async fn a_publisher_row_gives_the_items_of_its_path() {
    let state = state();
    // The music feed and the podcast feed both name the publisher feed, so
    // each of them can confirm its own link.
    ingest(
        &state,
        music_naming(MUSIC_GUID, MUSIC_URL, PUBLISHER_GUID, PUBLISHER_URL),
    )
    .await;
    ingest(
        &state,
        feed(
            PODCAST_GUID,
            "podcast",
            PODCAST_URL,
            json!([{
                "position": 0,
                "medium": "publisher",
                "remote_feed_guid": PUBLISHER_GUID,
                "remote_feed_url": PUBLISHER_URL,
                "publisher_reference": true
            }]),
        ),
    )
    .await;
    // A music feed names a second publisher feed, which lists only podcasts.
    ingest(
        &state,
        music_naming(
            UNLISTED_MUSIC_GUID,
            "https://task007.example.test/unlisted-music.xml",
            PODCAST_PUBLISHER_GUID,
            "https://task007.example.test/podcast-publisher.xml",
        ),
    )
    .await;
    ingest(
        &state,
        feed(
            PUBLISHER_GUID,
            "publisher",
            PUBLISHER_URL,
            json!([
                bare_item(0, MUSIC_GUID, MUSIC_URL),
                // The attribute disagrees with the target feed.
                {
                    "position": 1,
                    "medium": "music",
                    "remote_feed_guid": PODCAST_GUID,
                    "remote_feed_url": PODCAST_URL
                }
            ]),
        ),
    )
    .await;
    ingest(
        &state,
        feed(
            PODCAST_PUBLISHER_GUID,
            "publisher",
            "https://task007.example.test/podcast-publisher.xml",
            json!([bare_item(0, PODCAST_GUID, PODCAST_URL)]),
        ),
    )
    .await;

    for (path, own, other) in [
        ("/v1", MUSIC_GUID, PODCAST_GUID),
        ("/podcast/v1", PODCAST_GUID, MUSIC_GUID),
    ] {
        assert_items_of_path(&state, path, own, other).await;
    }
    assert_podcast_only_publisher(&state).await;
}

/// The publisher feed lists `own` and `other`. The path `path` gives the
/// items of its own group, and its counts count only those items.
async fn assert_items_of_path(state: &Arc<api::AppState>, path: &str, own: &str, other: &str) {
    let (own_author, other_author) = if own == MUSIC_GUID {
        ("Task 007 music author", "Task 007 podcast author")
    } else {
        ("Task 007 podcast author", "Task 007 music author")
    };
    let (status, body) = get(
        state,
        &format!("{path}/feeds/{PUBLISHER_GUID}?include=publisher,remote_items"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    let rows = rows_of(&body, "publisher");
    assert_eq!(rows.len(), 1, "{path}: {body}");
    assert_eq!(rows[0]["remote_feed_guid"], own, "{path}: {body}");
    let items = rows_of(&body, "remote_items");
    assert_eq!(items.len(), 1, "{path}: {body}");
    assert_eq!(items[0]["remote_feed_guid"], own, "{path}: {body}");
    // Each count counts only the items of the path.
    assert_eq!(
        body["data"]["confirmed_release_artists"],
        json!([own_author]),
        "{path}: {body}"
    );
    assert_eq!(
        body["data"]["distinct_release_artist_count"], 1,
        "{path}: {body}"
    );
    assert!(!body.to_string().contains(other), "{path}: {body}");
    assert!(!body.to_string().contains(other_author), "{path}: {body}");

    let (status, counts) = get(state, &format!("{path}/publisher-links/stats")).await;
    assert_eq!(status, StatusCode::OK, "{path}: {counts}");
    let expected = if path == "/v1" { 1 } else { 2 };
    assert_eq!(counts["data"]["listed_links"], expected, "{path}: {counts}");

    let (status, list) = get(state, &format!("{path}/feeds/recent?medium=all")).await;
    assert_eq!(status, StatusCode::OK, "{path}: {list}");
    assert!(has_row(&list, PUBLISHER_GUID), "{path}: {list}");
}

/// The publisher feed that lists only podcasts is in the podcast path and not
/// in the music path.
async fn assert_podcast_only_publisher(state: &Arc<api::AppState>) {
    // The publisher feed that lists only podcasts is not in the music path.
    let (status, _) = get(state, &format!("/v1/feeds/{PODCAST_PUBLISHER_GUID}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, list) = get(state, "/v1/feeds/recent?medium=all").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(!has_row(&list, PODCAST_PUBLISHER_GUID), "{list}");
    let (status, search) = get(state, "/v1/search?type=publisher&q=Task%20007").await;
    assert_eq!(status, StatusCode::OK, "{search}");
    assert!(has_row(&search, PUBLISHER_GUID), "{search}");
    assert!(!has_row(&search, PODCAST_PUBLISHER_GUID), "{search}");
    // It is in the podcast path.
    let (status, _) = get(
        state,
        &format!("/podcast/v1/feeds/{PODCAST_PUBLISHER_GUID}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, search) = get(state, "/podcast/v1/search?type=publisher&q=Task%20007").await;
    assert_eq!(status, StatusCode::OK, "{search}");
    assert!(has_row(&search, PODCAST_PUBLISHER_GUID), "{search}");
}

#[tokio::test]
async fn a_publisher_feed_with_no_target_is_in_no_path() {
    let state = state();
    ingest(
        &state,
        music_naming(MUSIC_GUID, MUSIC_URL, PUBLISHER_GUID, PUBLISHER_URL),
    )
    .await;
    ingest(
        &state,
        feed(
            PUBLISHER_GUID,
            "publisher",
            PUBLISHER_URL,
            json!([{
                "position": 0,
                "medium": "music",
                "remote_feed_guid": "unheld-target",
                "remote_feed_url": "https://task007.example.test/unheld.xml"
            }]),
        ),
    )
    .await;

    for path in ["/v1", "/podcast/v1"] {
        let (status, _) = get(&state, &format!("{path}/feeds/{PUBLISHER_GUID}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        let (status, list) = get(&state, &format!("{path}/feeds/recent?medium=all")).await;
        assert_eq!(status, StatusCode::OK, "{path}: {list}");
        assert!(!has_row(&list, PUBLISHER_GUID), "{path}: {list}");
        let (status, search) = get(&state, &format!("{path}/search?type=publisher&q=Task")).await;
        assert_eq!(status, StatusCode::OK, "{path}: {search}");
        assert!(!has_row(&search, PUBLISHER_GUID), "{path}: {search}");
    }
    // The node still holds the feed, so the crawler finds it.
    let (status, held) = get(&state, "/node/publisher-feeds").await;
    assert_eq!(status, StatusCode::OK, "{held}");
    assert!(has_row(&held, PUBLISHER_GUID), "{held}");
    // The music feed keeps the GUID and the URL of its publisher feed
    // (ADR 0110 §7.11).
    let (status, music) = get(&state, &format!("/v1/feeds/{MUSIC_GUID}?include=publisher")).await;
    assert_eq!(status, StatusCode::OK, "{music}");
    let rows = rows_of(&music, "publisher");
    assert_eq!(rows.len(), 1, "{music}");
    assert_eq!(rows[0]["publisher_feed_guid"], PUBLISHER_GUID, "{music}");
    assert_eq!(rows[0]["publisher_feed_url"], PUBLISHER_URL, "{music}");
    // The feed is in no path, so the row gives no summary of it.
    assert_eq!(rows[0]["remote_feed_title"], Value::Null, "{music}");
}

#[tokio::test]
async fn the_publisher_row_follows_its_targets() {
    let state = state();
    ingest(
        &state,
        music_naming(MUSIC_GUID, MUSIC_URL, PUBLISHER_GUID, PUBLISHER_URL),
    )
    .await;
    // The publisher feed arrives before both of its targets.
    ingest(
        &state,
        feed(
            PUBLISHER_GUID,
            "publisher",
            PUBLISHER_URL,
            json!([
                bare_item(
                    0,
                    LATE_MUSIC_GUID,
                    "https://task007.example.test/late-music.xml"
                ),
                bare_item(1, LATE_GUID, "https://task007.example.test/late.xml")
            ]),
        ),
    )
    .await;
    for path in ["/v1", "/podcast/v1"] {
        let (status, _) = get(&state, &format!("{path}/feeds/{PUBLISHER_GUID}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }

    let events_before = publisher_event_count(&state);
    ingest(
        &state,
        feed(
            LATE_MUSIC_GUID,
            "music",
            "https://task007.example.test/late-music.xml",
            json!([]),
        ),
    )
    .await;
    ingest(
        &state,
        feed(
            LATE_GUID,
            "podcast",
            "https://task007.example.test/late.xml",
            json!([]),
        ),
    )
    .await;
    assert_eq!(publisher_event_count(&state), events_before);
    for (path, target) in [("/v1", LATE_MUSIC_GUID), ("/podcast/v1", LATE_GUID)] {
        let (status, body) = get(
            &state,
            &format!("{path}/feeds/{PUBLISHER_GUID}?include=publisher"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        let rows = rows_of(&body, "publisher");
        assert_eq!(rows.len(), 1, "{path}: {body}");
        assert_eq!(rows[0]["remote_feed_guid"], target, "{path}: {body}");
    }

    assert_eq!(
        retire(&state, LATE_MUSIC_GUID).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(retire(&state, LATE_GUID).await, StatusCode::NO_CONTENT);
    assert_eq!(publisher_event_count(&state), events_before);
    for path in ["/v1", "/podcast/v1"] {
        let (status, _) = get(&state, &format!("{path}/feeds/{PUBLISHER_GUID}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_back_link_is_confirmed_by_the_target_feed() {
    let state = state();
    // Both music feeds name the publisher feed. The publisher feed lists only
    // the first one, and its item has no attribute.
    ingest(
        &state,
        music_naming(MUSIC_GUID, MUSIC_URL, PUBLISHER_GUID, PUBLISHER_URL),
    )
    .await;
    ingest(
        &state,
        music_naming(
            UNLISTED_MUSIC_GUID,
            "https://task007.example.test/unlisted-music.xml",
            PUBLISHER_GUID,
            PUBLISHER_URL,
        ),
    )
    .await;
    ingest(
        &state,
        feed(
            PUBLISHER_GUID,
            "publisher",
            PUBLISHER_URL,
            json!([bare_item(0, MUSIC_GUID, MUSIC_URL)]),
        ),
    )
    .await;

    let (status, listed) = get(&state, &format!("/v1/feeds/{MUSIC_GUID}?include=publisher")).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let rows = rows_of(&listed, "publisher");
    assert_eq!(rows.len(), 1, "{listed}");
    assert_eq!(rows[0]["direction"], "music_to_publisher", "{listed}");
    assert_eq!(rows[0]["two_way_validated"], true, "{listed}");

    let (status, unlisted) = get(
        &state,
        &format!("/v1/feeds/{UNLISTED_MUSIC_GUID}?include=publisher"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{unlisted}");
    let rows = rows_of(&unlisted, "publisher");
    assert_eq!(rows.len(), 1, "{unlisted}");
    assert_eq!(rows[0]["two_way_validated"], false, "{unlisted}");
}

#[tokio::test]
async fn the_sql_join_gives_the_target_that_the_resolver_gives() {
    let state = state();
    ingest(
        &state,
        music_naming(MUSIC_GUID, MUSIC_URL, PUBLISHER_GUID, PUBLISHER_URL),
    )
    .await;
    ingest(
        &state,
        feed(PODCAST_GUID, "podcast", PODCAST_URL, json!([])),
    )
    .await;
    ingest(
        &state,
        feed(
            PUBLISHER_GUID,
            "publisher",
            PUBLISHER_URL,
            json!([bare_item(0, MUSIC_GUID, MUSIC_URL)]),
        ),
    )
    .await;
    let conn = state.db.writer().lock().expect("lock test database");
    // An observed URL of the podcast feed, which is not its stored URL.
    conn.execute(
        "INSERT INTO feed_url_observations (url, feed_guid, observed_at) VALUES (?1, ?2, 1)",
        rusqlite::params!["https://task007.example.test/observed.xml", PODCAST_GUID],
    )
    .expect("insert observation");
    let cases: [(&str, Option<&str>, Option<&str>); 6] = [
        (MUSIC_GUID, None, Some("music")),
        ("unknown", Some(PODCAST_URL), Some("podcast")),
        (
            "unknown",
            Some("https://task007.example.test/observed.xml"),
            Some("podcast"),
        ),
        // The GUID wins over a URL of another feed.
        (MUSIC_GUID, Some(PODCAST_URL), Some("music")),
        (
            "unknown",
            Some("https://task007.example.test/none.xml"),
            None,
        ),
        // A publisher target has no group.
        (PUBLISHER_GUID, None, None),
    ];
    for (guid, url, expected) in cases {
        let resolved = stophammer::db::resolve_listed_feed(&conn, guid, url).expect("resolve");
        let by_resolver = resolved
            .feed_guid()
            .map(|target| stophammer::db::get_feed(&conn, target).expect("read feed"))
            .and_then(|feed| feed.and_then(|feed| feed.raw_medium))
            .and_then(|medium| stophammer::db::medium_group_of(Some(&medium)).map(str::to_owned));
        let by_join = stophammer::db::listed_item_group(&conn, guid, url).expect("join");
        assert_eq!(by_join, by_resolver, "{guid} {url:?}");
        assert_eq!(by_join.as_deref(), expected, "{guid} {url:?}");
    }
}
