//! Feed problems (ADR 0129).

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

const TOKEN: &str = "adr0129-token";

fn state() -> Arc<api::AppState> {
    let vars = HashMap::from([
        ("NODE_MEDIUMS".into(), "music,podcast".into()),
        ("VERIFIER_CHAIN_PODCAST".into(), "feed_guid".into()),
        ("VERIFIER_CHAIN_PUBLISHER".into(), "feed_guid".into()),
    ]);
    let settings = NodeMediums::from_vars(&vars).expect("valid group settings");
    let groups = Arc::new(NodeGroups::from_settings(&settings, TOKEN));
    let signer = Arc::new(common::temp_signer("adr0129-signer"));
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
        list_copies: stophammer::query::ListCopies::default(),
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

fn feed(guid: &str, medium: &str, url: &str, remote_items: Value) -> Value {
    let mut feed_data = json!({
        "feed_guid": guid,
        "title": format!("Task 129 {medium}"),
        "author_name": format!("Task 129 {medium} author"),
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

async fn get(state: &Arc<api::AppState>, uri: &str) -> (StatusCode, Value) {
    send(state, Method::GET, uri, Value::Null).await
}

fn guid(n: u32) -> String {
    format!("12900000-0000-4000-8000-{n:012}")
}

fn item(n: u32, publisher: bool, position: i64) -> Value {
    let mut value = json!({"position": position, "remote_feed_guid": guid(n), "rel": "label"});
    if publisher {
        value["medium"] = json!("publisher");
        value["publisher_reference"] = json!(true);
    }
    value
}

async fn put(state: &Arc<api::AppState>, n: u32, medium: &str, items: Value) {
    ingest(
        state,
        feed(
            &guid(n),
            medium,
            &format!("https://waiting.example/{n}.xml"),
            items,
        ),
    )
    .await;
}

async fn waiting(state: &Arc<api::AppState>, n: u32) -> Value {
    let (status, body) = get(state, &format!("/v1/feed-problems?guid={}", guid(n))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for row in body["data"].as_array().unwrap() {
        assert_eq!(row["kind"], "waiting_link");
        assert_eq!(row["feed_guid"], guid(n));
        assert!(row["waiting_link"].is_object());
        assert_eq!(row["warning"], Value::Null);
        assert_eq!(row["source_answer"], Value::Null);
    }
    body
}

async fn fixture() -> Arc<api::AppState> {
    let state = state();
    put(&state, 1, "music", json!([item(3, true, 0)])).await;
    put(&state, 2, "music", json!([])).await;
    put(&state, 3, "publisher", json!([item(2, false, 0)])).await;
    state
}

#[tokio::test]
async fn an_album_that_names_a_publisher_waits_on_the_publisher() {
    let state = fixture().await;
    let body = waiting(&state, 3).await;
    let rows = body["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["waiting_link"]["feed_guid"], guid(1));
    assert_eq!(rows[0]["waiting_link"]["direction"], "music_to_publisher");
    assert_eq!(rows[0]["waiting_link"]["track_guid"], Value::Null);
    assert_eq!(rows[0]["waiting_link"]["rel"], "label");
    assert_eq!(
        rows[0]["waiting_link"]["feed_url"],
        "https://waiting.example/1.xml"
    );
    assert_eq!(rows[0]["waiting_link"]["feed_title"], "Task 129 music");
    assert_eq!(rows[0]["waiting_link"]["feed_medium"], "music");
}

#[tokio::test]
async fn a_publisher_that_lists_an_album_waits_on_the_album() {
    let state = fixture().await;
    put(&state, 6, "music", json!([item(4, true, 0)])).await;
    put(
        &state,
        4,
        "publisher",
        json!([item(1, false, 0), item(5, false, 1)]),
    )
    .await;
    put(&state, 5, "musicL", json!([])).await;
    for (n, direction) in [(1, "publisher_to_music"), (5, "publisher_to_playlist")] {
        let body = waiting(&state, n).await;
        assert_eq!(body["data"].as_array().unwrap().len(), 1, "{body}");
        assert_eq!(body["data"][0]["waiting_link"]["feed_guid"], guid(4));
        assert_eq!(body["data"][0]["waiting_link"]["direction"], direction);
    }
}

#[tokio::test]
async fn a_link_with_two_sides_gives_no_row() {
    let state = fixture().await;
    let mut back = item(1, false, 0);
    back["rel"] = json!("artist");
    put(&state, 3, "publisher", json!([back])).await;
    assert_eq!(waiting(&state, 3).await["data"], json!([]));
    assert_eq!(waiting(&state, 1).await["data"], json!([]));
}

#[tokio::test]
async fn a_link_by_url_gives_a_row() {
    let state = fixture().await;
    let mut link = item(99, true, 0);
    link["remote_feed_url"] = json!("https://waiting.example/observed.xml");
    put(&state, 1, "music", json!([link])).await;
    {
        let conn = state.db.writer().lock().unwrap();
        conn.execute(
            "INSERT INTO feed_url_observations (url, feed_guid, observed_at) VALUES (?1, ?2, 1)",
            rusqlite::params!["https://waiting.example/observed.xml", guid(3)],
        )
        .unwrap();
    }
    assert_eq!(
        waiting(&state, 3).await["data"][0]["waiting_link"]["feed_guid"],
        guid(1)
    );
    // The resolver uses a held GUID before the URL.
    let mut link = item(2, true, 0);
    link["remote_feed_url"] = json!("https://waiting.example/3.xml");
    put(&state, 1, "music", json!([link])).await;
    assert_eq!(waiting(&state, 3).await["data"], json!([]));
    // The stored URL also works without an observation.
    let mut link = item(99, true, 0);
    link["remote_feed_url"] = json!("https://waiting.example/3.xml");
    put(&state, 1, "music", json!([link])).await;
    assert_eq!(
        waiting(&state, 3).await["data"][0]["waiting_link"]["feed_guid"],
        guid(1)
    );
}

async fn put_track(state: &Arc<api::AppState>) {
    let mut body = feed(
        &guid(1),
        "music",
        "https://waiting.example/1.xml",
        json!([]),
    );
    let mut link = item(3, true, 0);
    link.as_object_mut().unwrap().remove("publisher_reference");
    body["feed_data"]["tracks"] = json!([{
        "track_guid": "waiting-track", "title": "Track", "explicit": false,
        "enclosure_url": "https://waiting.example/track.mp3", "enclosure_type": "audio/mpeg",
        "enclosure_bytes": 100, "remote_items": [link]
    }]);
    ingest(state, body).await;
}

#[tokio::test]
async fn an_item_link_gives_its_track_guid() {
    let state = fixture().await;
    put_track(&state).await;
    let body = waiting(&state, 3).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1, "{body}");
    assert_eq!(
        body["data"][0]["waiting_link"]["track_guid"],
        "waiting-track"
    );
}

#[tokio::test]
async fn the_list_equals_the_one_sided_rows_of_the_publisher_views() {
    let state = fixture().await;
    put(
        &state,
        6,
        "music",
        json!([item(3, true, 0), item(4, true, 1)]),
    )
    .await;
    put(
        &state,
        4,
        "publisher",
        json!([item(1, false, 0), item(5, false, 1)]),
    )
    .await;
    put(&state, 5, "musicL", json!([item(3, true, 0)])).await;
    put(
        &state,
        6,
        "music",
        json!([item(3, true, 0), item(4, true, 1)]),
    )
    .await;
    put(&state, 7, "music", json!([item(3, false, 0)])).await;
    put(&state, 8, "music", json!([item(8, true, 0)])).await;
    for g in 1..=8 {
        let mut expected = std::collections::BTreeSet::new();
        for o in 1..=8 {
            if o == g {
                continue;
            }
            let (status, body) =
                get(&state, &format!("/v1/feeds/{}?include=publisher", guid(o))).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            for row in body["data"]["publisher"].as_array().unwrap() {
                if row["two_way_validated"] == false
                    && (row["publisher_feed_guid"] == guid(g) || row["music_feed_guid"] == guid(g))
                {
                    expected.insert((guid(o), row["direction"].as_str().unwrap().to_owned()));
                }
            }
        }
        let body = waiting(&state, g).await;
        let actual: std::collections::BTreeSet<_> = body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["waiting_link"]["feed_guid"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                    row["waiting_link"]["direction"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                )
            })
            .collect();
        assert_eq!(actual, expected, "feed {g}");
    }
}

#[tokio::test]
async fn two_items_of_one_feed_give_one_row() {
    let state = fixture().await;
    let mut second = item(3, true, 1);
    second["rel"] = json!("artist");
    put(&state, 1, "music", json!([second, item(3, true, 0)])).await;
    let body = waiting(&state, 3).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"][0]["waiting_link"]["rel"], "label");
}

#[tokio::test]
async fn seen_at_is_the_time_of_the_newest_link_event() {
    let state = fixture().await;
    put(
        &state,
        1,
        "music",
        json!([item(3, true, 0), item(3, true, 1)]),
    )
    .await;
    {
        let conn = state.db.writer().lock().unwrap();
        conn.execute(
            "UPDATE events SET created_at = 100 WHERE subject_guid = ?1",
            [guid(1)],
        )
        .unwrap();
        conn.execute("UPDATE events SET created_at = 200 WHERE subject_guid = ?1 AND seq = (SELECT MAX(seq) FROM events WHERE subject_guid = ?1 AND event_type = 'feed_remote_items_replaced')", [guid(1)]).unwrap();
    }
    assert_eq!(waiting(&state, 3).await["data"][0]["seen_at"], 200);
    {
        let conn = state.db.writer().lock().unwrap();
        conn.execute("DELETE FROM events WHERE subject_guid = ?1 AND event_type = 'feed_remote_items_replaced'", [guid(1)]).unwrap();
        conn.execute(
            "UPDATE feeds SET created_at = 50 WHERE feed_guid = ?1",
            [guid(1)],
        )
        .unwrap();
    }
    assert_eq!(waiting(&state, 3).await["data"][0]["seen_at"], 50);
    put_track(&state).await;
    {
        let conn = state.db.writer().lock().unwrap();
        conn.execute("UPDATE events SET created_at = 300 WHERE subject_guid = 'waiting-track' AND event_type = 'track_remote_items_replaced'", []).unwrap();
    }
    assert_eq!(waiting(&state, 3).await["data"][0]["seen_at"], 300);
}

#[tokio::test]
async fn pages_of_one_row_give_the_full_sequence() {
    let state = fixture().await;
    for n in [4, 5] {
        put(&state, n, "music", json!([item(3, true, 0)])).await;
    }
    {
        let conn = state.db.writer().lock().unwrap();
        conn.execute(
            "UPDATE events SET created_at = 100 WHERE event_type = 'feed_remote_items_replaced'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE events SET created_at = 200 WHERE subject_guid = ?1",
            [guid(5)],
        )
        .unwrap();
    }
    let full = waiting(&state, 3).await;
    assert_eq!(full["data"][0]["waiting_link"]["feed_guid"], guid(5));
    assert_eq!(full["data"][1]["waiting_link"]["feed_guid"], guid(1));
    assert_eq!(full["data"][2]["waiting_link"]["feed_guid"], guid(4));
    let mut rows = Vec::new();
    let mut uri = format!("/v1/feed-problems?guid={}&limit=1", guid(3));
    loop {
        let (status, page) = get(&state, &uri).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        rows.extend(page["data"].as_array().unwrap().iter().cloned());
        if page["pagination"]["has_more"] == false {
            break;
        }
        assert!(rows.len() <= 3);
        uri = format!(
            "/v1/feed-problems?guid={}&limit=1&cursor={}",
            guid(3),
            page["pagination"]["cursor"].as_str().unwrap()
        );
    }
    assert_eq!(json!(rows), full["data"]);
    for cursor in ["!", "YmFk", "eABhAABi"] {
        let (status, _) = get(
            &state,
            &format!("/v1/feed-problems?guid={}&cursor={cursor}", guid(3)),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn a_feed_that_is_not_in_the_path_gives_404() {
    let state = fixture().await;
    put(&state, 4, "podcast", json!([item(3, true, 0)])).await;
    for n in [4, 99] {
        let (status, _) = get(&state, &format!("/v1/feed-problems?guid={}", guid(n))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    assert_eq!(
        waiting(&state, 3).await["data"].as_array().unwrap().len(),
        1
    );
    let (status, body) = get(
        &state,
        &format!("/podcast/v1/feed-problems?guid={}", guid(3)),
    )
    .await;
    // The publisher has no podcast target, so it is not in this path.
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = get(
        &state,
        &format!("/podcast/v1/feed-problems?guid={}", guid(4)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn the_capabilities_name_the_route_and_the_kinds() {
    let state = fixture().await;
    let (status, body) = get(&state, "/v1/node/capabilities").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["feed_problem_kinds"],
        json!([
            "waiting_link",
            "non_web_url",
            "move_refused",
            "live_item_dropped",
            "video_enclosure",
            "ingest_warning",
            "source_gone",
            "source_refused",
            "incorrect_date"
        ])
    );
    assert!(
        body["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("feed_problems"))
    );
}

#[tokio::test]
async fn one_selector_is_required() {
    let state = fixture().await;
    for query in [
        "",
        "guid=a&url=https://waiting.example/1.xml",
        "guid=a&host=waiting.example",
        "url=https://waiting.example/1.xml&host=waiting.example",
        "guid=a&url=x&host=y",
    ] {
        assert_eq!(
            get(&state, &format!("/v1/feed-problems?{query}")).await.0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn a_url_finds_the_feed() {
    let state = fixture().await;
    {
        let conn = state.db.writer().lock().unwrap();
        conn.execute("INSERT INTO feed_url_observations (url, feed_guid, observed_at) VALUES ('https://old.example/3.xml', ?1, 1)", [guid(3)]).unwrap();
    }
    let expected = waiting(&state, 3).await;
    for url in [
        "https://waiting.example/3.xml",
        "http://waiting.example/3.xml",
        "https://old.example/3.xml",
    ] {
        let (status, body) = get(&state, &format!("/v1/feed-problems?url={url}")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"], expected["data"]);
        assert_eq!(body["data"][0]["feed_url"], "https://waiting.example/3.xml");
    }
    assert_eq!(
        get(&state, "/v1/feed-problems?url=bad").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&state, "/v1/feed-problems?url=https://absent.example/feed")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_host_gives_each_feed_of_the_host() {
    let state = state();
    for n in 1..=4 {
        let host = if n == 4 {
            "other.example"
        } else {
            "waiting.example"
        };
        ingest(
            &state,
            feed(
                &guid(n),
                "music",
                &format!("https://{host}/{n}.xml"),
                json!([]),
            ),
        )
        .await;
        let conn = state.db.writer().lock().unwrap();
        stophammer::db::record_source_gone_answer(
            &conn,
            &guid(n),
            &format!("https://{host}/{n}.xml"),
            100,
            404,
        )
        .unwrap();
    }
    let (_, full) = get(&state, "/v1/feed-problems?host=waiting.example").await;
    assert_eq!(full["data"].as_array().unwrap().len(), 3);
    for (i, row) in full["data"].as_array().unwrap().iter().enumerate() {
        assert_eq!(row["feed_guid"], guid(u32::try_from(i).unwrap() + 1));
    }
    assert_eq!(
        get(&state, "/v1/feed-problems?host=WAITING.EXAMPLE")
            .await
            .1["data"],
        full["data"]
    );
    let (status, empty) = get(&state, "/v1/feed-problems?host=absent.example").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["data"], json!([]));
    let mut uri = "/v1/feed-problems?host=waiting.example&limit=1".to_string();
    let mut rows = Vec::new();
    loop {
        let (status, page) = get(&state, &uri).await;
        assert_eq!(status, StatusCode::OK);
        rows.extend(page["data"].as_array().unwrap().iter().cloned());
        if page["pagination"]["has_more"] == false {
            break;
        }
        assert!(rows.len() < 4);
        uri = format!(
            "/v1/feed-problems?host=waiting.example&limit=1&cursor={}",
            page["pagination"]["cursor"].as_str().unwrap()
        );
    }
    assert_eq!(json!(rows), full["data"]);
}

#[tokio::test]
async fn a_counted_source_answer_gives_a_row() {
    let state = fixture().await;
    for (stored_kind, expected_kind, status) in [
        ("gone", "source_gone", 404),
        ("refused", "source_refused", 0),
    ] {
        {
            let conn = state.db.writer().lock().unwrap();
            conn.execute("INSERT OR REPLACE INTO source_gone_answers (feed_guid, source_url, first_gone_at, last_gone_at, last_status, kind) VALUES (?1, 'https://waiting.example/2.xml', 100, 200, ?2, ?3)", rusqlite::params![guid(2), status, stored_kind]).unwrap();
        }
        let (_, body) = get(&state, &format!("/v1/feed-problems?guid={}", guid(2))).await;
        let row = body["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == expected_kind)
            .unwrap();
        assert_eq!(row["seen_at"], 100);
        assert_eq!(row["source_answer"]["last_seen_at"], 200);
        assert_eq!(row["source_answer"]["status"], status);
        assert_eq!(row["source_answer"].get("error"), Some(&Value::Null));
        assert_eq!(row["waiting_link"], Value::Null);
        assert_eq!(row["warning"], Value::Null);
    }
}

#[tokio::test]
async fn the_newest_event_gives_the_warnings() {
    let state = state();
    let mut body = feed(
        &guid(1),
        "podcast",
        "https://waiting.example/1.xml",
        json!([]),
    );
    body["feed_data"]["image_url"] = json!("ftp://example.com/image");
    ingest(&state, body.clone()).await;
    let uri = format!("/podcast/v1/feed-problems?guid={}", guid(1));
    let (_, result) = get(&state, &uri).await;
    assert_eq!(result["data"][0]["kind"], "non_web_url", "{result}");
    assert_eq!(result["data"][0]["warning"]["field"], "image_url");
    body["content_hash"] = json!("track-change");
    body["feed_data"]["tracks"] =
        json!([{"track_guid":"warning-track", "title":"Track", "explicit":false}]);
    ingest(&state, body.clone()).await;
    let (_, result) = get(&state, &uri).await;
    assert_eq!(result["data"][0]["kind"], "non_web_url", "{result}");
    body["content_hash"] = json!("fixed-image");
    body["feed_data"]["image_url"] = json!("https://example.com/image");
    ingest(&state, body).await;
    assert_eq!(get(&state, &uri).await.1["data"], json!([]));
}

#[tokio::test]
async fn the_reads_use_their_indexes() {
    let state = fixture().await;
    let conn = state.db.writer().lock().unwrap();
    for (sql, index) in [
        (
            "SELECT seq, created_at, warnings_json FROM events WHERE event_type = 'track_upserted' AND json_extract(payload_json, '$.track.feed_guid') = ?1 ORDER BY +seq DESC LIMIT 1",
            "idx_events_track_feed",
        ),
        (
            "SELECT * FROM track_remote_items_raw WHERE remote_feed_url IN (SELECT url FROM feed_url_observations WHERE feed_guid = ?1 UNION SELECT feed_url FROM feeds WHERE feed_guid = ?1)",
            "idx_track_remote_items_url",
        ),
    ] {
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map([guid(3)], |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(plan.iter().any(|line| line.contains(index)), "{plan:?}");
    }
    let sql = format!(
        "EXPLAIN QUERY PLAN SELECT feed_guid FROM feeds WHERE feed_host = ?1 AND feed_guid >= ?2 AND {} ORDER BY feed_guid",
        stophammer::db::feed_path_condition("feeds", 3)
    );
    let plan: Vec<String> = conn
        .prepare(&sql)
        .unwrap()
        .query_map(["waiting.example", "", "music"], |row| row.get(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        plan.iter().any(|line| line.contains("idx_feeds_host_guid")),
        "{plan:?}"
    );
    assert!(
        !plan.iter().any(|line| line.contains("SCAN feeds")),
        "{plan:?}"
    );
}

#[tokio::test]
async fn a_refused_move_gives_a_row() {
    let state = state();
    let source = "https://waiting.example/1.xml";
    let target = "https://waiting.example/old.xml";
    let mut body = feed(&guid(1), "music", source, json!([]));
    ingest(&state, body.clone()).await;
    {
        let conn = state.db.writer().lock().unwrap();
        stophammer::db::add_left_url(&conn, &guid(1), target).unwrap();
        conn.execute("INSERT OR REPLACE INTO feed_move_state (feed_guid, return_count, last_return_at) VALUES (?1, 1, ?2)", rusqlite::params![guid(1), stophammer::db::unix_now()]).unwrap();
    }
    body["canonical_url"] = json!(target);
    body["redirects"] = json!([{"url": source, "status": 301}]);
    body["content_hash"] = json!("refused-move-change");
    body["feed_data"]["title"] = json!("Changed during cooldown");
    let (status, answer) = send(&state, Method::POST, "/ingest/feed", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accepted"], true, "{answer}");
    let (_, result) = get(&state, &format!("/v1/feed-problems?guid={}", guid(1))).await;
    let row = result["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "move_refused")
        .unwrap();
    assert_eq!(row["warning"]["target_url"], target);
    assert_eq!(row["feed_url"], source);
}

#[tokio::test]
async fn a_host_cursor_keeps_each_warning_of_one_feed() {
    let state = state();
    put(&state, 1, "music", json!([])).await;
    {
        let conn = state.db.writer().lock().unwrap();
        // The URL observation of the ingest is the newest event. It is not a
        // content event, so it must not hide these warnings (ADR 0129 §5
        // item 3).
        let newest: String = conn
            .query_row(
                "SELECT event_type FROM events ORDER BY seq DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(newest, "feed_url_observed");
        conn.execute(
            "UPDATE events SET warnings_json = ?1 WHERE event_type != 'feed_url_observed'",
            [json!([
                "unknown warning",
                "unknown warning",
                "non-web URL in image_url"
            ])
            .to_string()],
        )
        .unwrap();
    }
    let (_, full) = get(&state, "/v1/feed-problems?host=waiting.example").await;
    assert_eq!(full["data"].as_array().unwrap().len(), 3);
    assert_eq!(full["data"][0]["kind"], "ingest_warning");
    assert_eq!(full["data"][2]["kind"], "non_web_url");
    let mut uri = "/v1/feed-problems?host=waiting.example&limit=1".to_string();
    let mut rows = Vec::new();
    loop {
        let (status, page) = get(&state, &uri).await;
        assert_eq!(status, StatusCode::OK);
        rows.extend(page["data"].as_array().unwrap().iter().cloned());
        if page["pagination"]["has_more"] == false {
            break;
        }
        assert!(rows.len() <= 3);
        uri = format!(
            "/v1/feed-problems?host=waiting.example&limit=1&cursor={}",
            page["pagination"]["cursor"].as_str().unwrap()
        );
    }
    assert_eq!(json!(rows), full["data"]);
}

fn set_warnings(state: &Arc<api::AppState>, condition: &str, warnings: &Value) {
    let conn = state.db.writer().lock().unwrap();
    let changed = conn
        .execute(
            &format!(
                "UPDATE events SET warnings_json = ?1 WHERE seq = \
                 (SELECT MAX(seq) FROM events WHERE {condition})"
            ),
            [warnings.to_string()],
        )
        .unwrap();
    assert_eq!(changed, 1, "one event for: {condition}");
}

#[tokio::test]
async fn a_track_event_with_the_guid_of_the_feed_gives_no_warning() {
    let state = state();
    put(&state, 1, "music", json!([])).await;
    // A track of a podcast feed has the GUID of the music feed. Its event has
    // that GUID as its subject (ADR 0129 §5 item 3).
    let mut body = feed(
        &guid(2),
        "podcast",
        "https://waiting.example/2.xml",
        json!([]),
    );
    body["feed_data"]["tracks"] =
        json!([{"track_guid": guid(1), "title": "Track", "explicit": false}]);
    ingest(&state, body).await;
    set_warnings(
        &state,
        &format!(
            "subject_guid = '{}' AND event_type = 'track_upserted'",
            guid(1)
        ),
        &json!(["non-web URL in url"]),
    );
    let (status, result) = get(&state, &format!("/v1/feed-problems?guid={}", guid(1))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["data"], json!([]), "{result}");
    let (_, result) = get(
        &state,
        &format!("/podcast/v1/feed-problems?guid={}", guid(2)),
    )
    .await;
    assert_eq!(result["data"][0]["kind"], "non_web_url", "{result}");
}

#[tokio::test]
async fn a_track_link_time_comes_from_the_event_of_its_feed() {
    let state = fixture().await;
    put_track(&state).await;
    // A different feed holds a track with the same GUID, and its event is
    // newer (ADR 0129 §4).
    let mut body = feed(
        &guid(4),
        "music",
        "https://waiting.example/4.xml",
        json!([]),
    );
    body["feed_data"]["tracks"] = json!([{
        "track_guid": "waiting-track", "title": "Track", "explicit": false,
        "enclosure_url": "https://waiting.example/other.mp3", "enclosure_type": "audio/mpeg",
        "enclosure_bytes": 100, "remote_items": [item(2, false, 0)]
    }]);
    ingest(&state, body).await;
    {
        let conn = state.db.writer().lock().unwrap();
        let condition = "subject_guid = 'waiting-track' \
                         AND event_type = 'track_remote_items_replaced' \
                         AND json_extract(payload_json, '$.feed_guid') = ?2";
        for (time, feed_guid) in [(300, guid(1)), (900, guid(4))] {
            let changed = conn
                .execute(
                    &format!("UPDATE events SET created_at = ?1 WHERE {condition}"),
                    rusqlite::params![time, feed_guid],
                )
                .unwrap();
            assert_eq!(changed, 1, "one link event of {feed_guid}");
        }
    }
    let body = waiting(&state, 3).await;
    let row = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["waiting_link"]["track_guid"] == "waiting-track")
        .unwrap();
    assert_eq!(row["seen_at"], 300, "{body}");
}

#[tokio::test]
async fn a_refusal_after_a_gone_answer_gives_status_0() {
    let state = state();
    put(&state, 2, "music", json!([])).await;
    {
        let conn = state.db.writer().lock().unwrap();
        let url = "https://waiting.example/2.xml";
        stophammer::db::record_source_gone_answer(&conn, &guid(2), url, 100, 404).unwrap();
        stophammer::db::record_source_refusal(&conn, &guid(2), url, 200, Some("refused")).unwrap();
    }
    let (_, body) = get(&state, &format!("/v1/feed-problems?guid={}", guid(2))).await;
    let row = &body["data"][0];
    assert_eq!(row["kind"], "source_refused", "{body}");
    assert_eq!(row["source_answer"]["status"], 0);
}

#[tokio::test]
async fn a_refused_target_that_is_not_a_web_url_is_not_given() {
    let state = state();
    put(&state, 1, "music", json!([])).await;
    state
        .db
        .writer()
        .lock()
        .unwrap()
        .execute(
            "UPDATE events SET warnings_json = ?1 WHERE event_type != 'feed_url_observed'",
            [json!([
                "move to ftp://waiting.example/old refused: the record left that URL (ADR 0083)"
            ])
            .to_string()],
        )
        .unwrap();
    let (_, body) = get(&state, &format!("/v1/feed-problems?guid={}", guid(1))).await;
    let row = &body["data"][0];
    assert_eq!(row["kind"], "move_refused", "{body}");
    assert_eq!(row["warning"]["target_url"], Value::Null);
    assert!(!row["warning"]["text"].as_str().unwrap().contains("ftp://"));
}

#[tokio::test]
async fn a_host_request_stops_at_its_feed_limit_and_gives_a_cursor() {
    let state = state();
    // 502 feeds of one host. Only the last feed has a problem.
    for n in 1..=502 {
        put(&state, n, "music", json!([])).await;
    }
    state
        .db
        .writer()
        .lock()
        .unwrap()
        .execute(
            "UPDATE events SET warnings_json = ?1 \
             WHERE subject_guid = ?2 AND event_type != 'feed_url_observed'",
            [json!(["non-web URL in url"]).to_string(), guid(502)],
        )
        .unwrap();
    let (status, first) = get(&state, "/v1/feed-problems?host=waiting.example").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["data"], json!([]), "the first 500 feeds have no row");
    assert_eq!(first["pagination"]["has_more"], true);
    let cursor = first["pagination"]["cursor"].as_str().unwrap();
    let (_, second) = get(
        &state,
        &format!("/v1/feed-problems?host=waiting.example&cursor={cursor}"),
    )
    .await;
    assert_eq!(second["data"].as_array().unwrap().len(), 1, "{second}");
    assert_eq!(second["data"][0]["feed_guid"], guid(502));
    assert_eq!(second["pagination"]["has_more"], false);
    assert_eq!(second["pagination"]["cursor"], Value::Null);
}
