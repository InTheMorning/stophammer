mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0128-crawl-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0128-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, TOKEN.to_string());
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-adr0128-admin-token".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(stophammer::api::SseRegistry::new()),
        skip_ssrf_validation: true,
        groups: {
            let vars = HashMap::from([
                ("NODE_MEDIUMS".to_owned(), "music,podcast".to_owned()),
                ("VERIFIER_CHAIN_PODCAST".to_owned(), "feed_guid".to_owned()),
            ]);
            let settings =
                stophammer::node_mediums::NodeMediums::from_vars(&vars).expect("settings");
            Arc::new(stophammer::node_mediums::NodeGroups::from_settings(
                &settings, TOKEN,
            ))
        },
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
                .expect("ADR 0128: build the request"),
        )
        .await
        .expect("ADR 0128: send the request");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("ADR 0128: read the body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"error": String::from_utf8_lossy(&bytes)})),
    )
}

async fn get(st: &Arc<stophammer::api::AppState>, uri: &str) -> Value {
    let (status, body) = request(st, uri, None).await;
    assert_eq!(
        status,
        http::StatusCode::OK,
        "ADR 0128: accept {uri}: {body}"
    );
    body
}

async fn ingest(st: &Arc<stophammer::api::AppState>, guid: &str, medium: &str, extra: Value) {
    let host = if guid.ends_with('0') || guid.ends_with('2') || guid.ends_with('4') {
        "keep.example"
    } else {
        "drop.example"
    };
    let url = format!("https://{host}/{guid}.xml");
    let mut feed = json!({"feed_guid": guid, "title": format!("Release {guid}"), "raw_medium": medium,
        "author_name": format!("Artist {guid}"), "explicit": false,
        "tracks": [{"track_guid": format!("t-{guid}"), "title": "Song", "pub_date": 1000, "explicit": false}]});
    for (key, value) in extra.as_object().expect("extra fields") {
        feed[key] = value.clone();
    }
    if let Some(items) = feed.get_mut("remote_items").and_then(Value::as_array_mut) {
        for (position, item) in items.iter_mut().enumerate() {
            item["position"] = json!(position);
        }
    }
    let hash = format!("{guid}-{feed}");
    let payload = json!({"canonical_url": url, "source_url": url, "crawl_token": TOKEN,
        "http_status": 200, "content_hash": hash, "feed_data": feed});
    let (status, body) = request(st, "/ingest/feed", Some(payload)).await;
    assert!(
        status.is_success() && body["accepted"] == true,
        "ingest {guid}: {body}"
    );
}

fn track(guid: &str, date: Option<i64>) -> Value {
    json!({"track_guid": guid, "title": format!("Song {guid}"), "pub_date": date,
        "author_name": "Singer", "duration_secs": 100, "explicit": false})
}

async fn feed(st: &Arc<stophammer::api::AppState>, guid: &str, tracks: Value) {
    ingest(st, guid, "music", json!({"tracks": tracks})).await;
}

fn keys(body: &Value) -> Vec<(String, String)> {
    body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            (
                row["feed_guid"].as_str().expect("feed").to_owned(),
                row["track_guid"]
                    .as_str()
                    .or_else(|| row["entity_id"].as_str())
                    .expect("track")
                    .to_owned(),
            )
        })
        .collect()
}

async fn pages(st: &Arc<stophammer::api::AppState>, uri: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    let mut next = uri.to_owned();
    loop {
        let body = get(st, &next).await;
        result.extend(keys(&body));
        assert!(result.len() < 100, "pagination must end");
        if body["pagination"]["has_more"] == false {
            break;
        }
        let cursor = body["pagination"]["cursor"].as_str().expect("cursor");
        next = format!("{uri}&cursor={cursor}");
    }
    result
}

#[tokio::test]
async fn the_newest_track_comes_first() {
    let st = state(common::test_db_arc());
    feed(
        &st,
        "r0",
        json!([
            track("future", Some(9_000_000_000)),
            track("old", Some(1)),
            track("none", None),
            track("new", Some(2))
        ]),
    )
    .await;
    st.db.reader().expect("reader").execute(
        "UPDATE tracks SET created_at = CASE track_guid WHEN 'old' THEN 400 WHEN 'none' THEN 300 WHEN 'new' THEN 200 ELSE 100 END", []
    ).expect("set ingest times");
    let body = get(&st, "/v1/recent-tracks").await;
    assert_eq!(
        keys(&body)
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>(),
        ["future", "new", "old", "none"]
    );
}

#[tokio::test]
async fn equal_dates_have_one_sequence() {
    let st = state(common::test_db_arc());
    for guid in ["r0", "r1"] {
        feed(
            &st,
            guid,
            json!([
                track("same", Some(100)),
                track("z", Some(100)),
                track("none", None)
            ]),
        )
        .await;
    }
    let all = keys(&get(&st, "/v1/recent-tracks").await);
    assert_eq!(
        all,
        [
            ("r1", "z"),
            ("r1", "same"),
            ("r0", "z"),
            ("r0", "same"),
            ("r1", "none"),
            ("r0", "none")
        ]
        .map(|(f, t)| (f.to_owned(), t.to_owned()))
    );
    assert_eq!(pages(&st, "/v1/recent-tracks?limit=1").await, all);
    for cursor in ["bad", "MTAwAG9uZQ=="] {
        assert_eq!(
            request(&st, &format!("/v1/recent-tracks?cursor={cursor}"), None)
                .await
                .0,
            http::StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn the_release_limit_applies_to_the_full_list() {
    let st = state(common::test_db_arc());
    for guid in ["r0", "r1"] {
        feed(
            &st,
            guid,
            json!([
                track("old", Some(1)),
                track("second", Some(2)),
                track("new", Some(3))
            ]),
        )
        .await;
    }
    let all = pages(&st, "/v1/recent-tracks?max_per_release=2&limit=1").await;
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|(_, t)| t != "old"));
    assert_eq!(
        all.iter().collect::<std::collections::BTreeSet<_>>().len(),
        4
    );
    for max in ["0", "201", "-1", "text"] {
        assert_eq!(
            request(
                &st,
                &format!("/v1/recent-tracks?max_per_release={max}"),
                None
            )
            .await
            .0,
            http::StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn the_filter_applies_before_the_release_limit() {
    let st = state(common::test_db_arc());
    let mut newest = track("new", Some(3));
    newest["explicit"] = json!(true);
    feed(
        &st,
        "r0",
        json!([track("old", Some(1)), track("second", Some(2)), newest]),
    )
    .await;
    for filter in [
        "not_title=new",
        "not_explicit=true",
        "title=Song&not_title=new",
        "max_duration=100&not_title=new",
    ] {
        let all = pages(
            &st,
            &format!("/v1/recent-tracks?max_per_release=2&limit=1&{filter}"),
        )
        .await;
        assert_eq!(
            all,
            [
                ("r0".to_owned(), "second".to_owned()),
                ("r0".to_owned(), "old".to_owned())
            ]
        );
    }
}

#[tokio::test]
async fn each_filter_field_selects_tracks() {
    let st = state(common::test_db_arc());
    feed(
        &st,
        "r0",
        json!([track("alpha", Some(1_700_000_000)), track("beta", Some(1))]),
    )
    .await;
    ingest(
        &st,
        "r1",
        "music",
        json!({"author_name":"Other", "tracks":[{
        "track_guid":"gamma", "title":"Song gamma", "author_name":"Other", "pub_date":1,
        "duration_secs":200, "explicit":true}]}),
    )
    .await;
    let cases = [
        ("artist", "Singer"),
        ("not_artist", "Singer"),
        ("not_explicit", "true"),
        ("title", "alpha"),
        ("not_title", "alpha"),
        ("release", "r0"),
        ("not_release", "r0"),
        ("not_q", "alpha"),
        ("kind", "unknown"),
        ("kind", "album"),
        ("tracks", "2"),
        ("min_tracks", "2"),
        ("max_tracks", "1"),
        ("not_tracks", "1"),
        ("after", "2020-01-01"),
        ("before", "2020-01-01"),
        ("min_duration", "150"),
        ("max_duration", "150"),
        ("host", "keep.example"),
        ("not_host", "drop.example"),
    ];
    let fields: std::collections::BTreeSet<_> = cases.iter().map(|(field, _)| *field).collect();
    let caps = get(&st, "/v1/node/capabilities").await;
    assert_eq!(
        caps["list_filters"]["recent-tracks"]["track"]
            .as_array()
            .expect("fields")
            .len(),
        fields.len()
    );
    for (field, value) in cases {
        let a = get(&st, &format!("/v1/recent-tracks?{field}={value}")).await;
        let b = get(
            &st,
            &format!("/v1/search?type=track&q=Song&{field}={value}"),
        )
        .await;
        let mut a = keys(&a);
        let mut b = keys(&b);
        a.sort();
        b.sort();
        assert_eq!(a, b, "{field}");
    }
    assert!(keys(&get(&st, "/v1/recent-tracks?kind=album").await).is_empty());
    assert_eq!(
        keys(&get(&st, "/v1/recent-tracks?after=2020-01-01").await),
        [("r0".to_owned(), "alpha".to_owned())]
    );
    for field in ["role", "not_role"] {
        let (status, body) =
            request(&st, &format!("/v1/recent-tracks?{field}=curator"), None).await;
        assert_eq!(status, http::StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "unsupported_filter");
        assert_eq!(body["filter"], field);
    }
}

#[tokio::test]
async fn a_track_with_no_index_row_keeps_its_value_fields() {
    let st = state(common::test_db_arc());
    feed(&st, "r0", json!([track("alpha", Some(1_700_000_000))])).await;
    st.db
        .reader()
        .expect("reader")
        .execute("DELETE FROM search_entities WHERE entity_type='track'", [])
        .expect("delete index rows");
    for filter in [
        "",
        "not_title=Song",
        "not_artist=Singer",
        "not_release=Release",
        "not_q=Song",
        "after=2020-01-01",
        "before=2030-01-01",
        "min_duration=50",
        "max_duration=150",
        "host=keep.example",
        "kind=unknown",
        "tracks=1",
    ] {
        assert_eq!(
            keys(&get(&st, &format!("/v1/recent-tracks?{filter}")).await).len(),
            1,
            "{filter}"
        );
    }
    for filter in [
        "artist=Singer",
        "title=Song",
        "release=Release",
        "after=2030-01-01",
    ] {
        assert!(
            keys(&get(&st, &format!("/v1/recent-tracks?{filter}")).await).is_empty(),
            "{filter}"
        );
    }
}

#[tokio::test]
async fn hidden_tracks_and_other_groups_are_absent() {
    let st = state(common::test_db_arc());
    feed(
        &st,
        "r0",
        json!([track("hidden", Some(3)), track("visible", Some(2))]),
    )
    .await;
    ingest(
        &st,
        "12800000-0000-4000-8000-000000000001",
        "podcast",
        json!({"tracks":[track("hidden",Some(3)),track("visible",Some(2))]}),
    )
    .await;
    st.db
        .reader()
        .expect("reader")
        .execute("UPDATE tracks SET hidden=1 WHERE track_guid='hidden'", [])
        .expect("hide");
    for (path, guid) in [
        ("/v1/recent-tracks", "r0"),
        ("/music/v1/recent-tracks", "r0"),
        (
            "/podcast/v1/recent-tracks",
            "12800000-0000-4000-8000-000000000001",
        ),
    ] {
        assert_eq!(
            keys(&get(&st, &format!("{path}?max_per_release=1")).await),
            [(guid.to_owned(), "visible".to_owned())]
        );
    }
}

#[tokio::test]
async fn the_row_is_the_row_of_the_artist_list() {
    let st = state(common::test_db_arc());
    feed(&st, "r0", json!([track("alpha", Some(100))])).await;
    for include in std::iter::once("").chain(stophammer::query::TRACK_LIST_INCLUDES.iter().copied())
    {
        let a = get(&st, &format!("/v1/recent-tracks?include={include}")).await;
        let b = get(&st, &format!("/v1/tracks?artist=Singer&include={include}")).await;
        assert_eq!(a["data"], b["data"], "{include}");
        if include == "podcast_plays" {
            assert_eq!(a["data"][0]["podcast_play_count"], 0);
        }
    }
}

#[tokio::test]
async fn the_read_uses_the_date_index() {
    use base64::Engine;
    use stophammer_parser::medium_group::MediumGroup;
    let st = state(common::test_db_arc());
    feed(&st, "r0", json!([track("alpha", Some(100))])).await;
    let conn = st.db.reader().expect("reader");
    let cursor = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("100\0r0\0alpha");
    for cursor in [None, Some(cursor)] {
        for max in [None, Some(2)] {
            let (sql, values) = stophammer::query::recent_tracks_sql_for_test(
                MediumGroup::Music,
                cursor.clone(),
                max,
                &stophammer::search::SearchFilters::default(),
            )
            .expect("SQL");
            let plan = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .expect("plan")
                .query_map(rusqlite::params_from_iter(values), |row| {
                    row.get::<_, String>(3)
                })
                .expect("rows")
                .collect::<Result<Vec<_>, _>>()
                .expect("plan rows")
                .join("\n");
            assert!(
                plan.contains("SEARCH t USING INDEX idx_tracks_recent"),
                "{plan}"
            );
            assert!(!plan.contains("SCAN t"), "{plan}");
            // The limit of a release reads its tracks in sequence, with no sort.
            assert_eq!(
                plan.contains("idx_tracks_release_recent (feed_guid=?)"),
                max.is_some(),
                "{plan}"
            );
            assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        }
    }
    let filters = stophammer::search::SearchFilters {
        include: vec![stophammer::search::TextFilter {
            field: stophammer::search::TextField::Title,
            phrases: vec!["alpha".to_owned()],
        }],
        ..Default::default()
    };
    let (sql, values) =
        stophammer::query::recent_tracks_sql_for_test(MediumGroup::Music, None, Some(2), &filters)
            .expect("text SQL");
    let plan = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("text plan")
        .query_map(rusqlite::params_from_iter(values), |row| {
            row.get::<_, String>(3)
        })
        .expect("rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("plan rows")
        .join("\n");
    assert!(plan.starts_with("SEARCH e "), "{plan}");
    assert!(!plan.contains("idx_tracks_recent"), "{plan}");
}

// The route compares the order key of the name (ADR 0090 §2), so the letter
// case, the letters of `fold_letter`, an accent and a run of spaces do not
// change the match.
#[tokio::test]
async fn the_artist_list_finds_a_name_by_its_order_key() {
    let st = state(common::test_db_arc());
    let mut song = track("alpha", Some(100));
    song["author_name"] = json!("Øystein Berge");
    feed(&st, "r0", json!([song])).await;
    for (artist, count) in [
        ("%C3%98ystein%20Berge", 1),
        ("%C3%98YSTEIN%20berge", 1),
        ("%C3%B8ystein%20berge", 1),
        ("oystein%20berge", 1),
        ("Oystein%20%20Berge", 1),
        ("oystein", 0),
        ("oystein%20berg", 0),
    ] {
        let page = get(&st, &format!("/v1/tracks?artist={artist}")).await;
        assert_eq!(
            page["data"].as_array().expect("data").len(),
            count,
            "{artist}: GET /v1/tracks compares model::order_key of `artist` with \
             tracks.artist_key. Fix handle_artist_tracks in src/query.rs."
        );
    }
}

// A database of an earlier version has no key. The repair of `open_db` fills
// it.
#[test]
fn a_track_with_no_artist_key_gets_it_at_the_next_open() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("key.db");
    let path = path.to_str().expect("path");
    {
        let conn = stophammer::db::open_db(path);
        conn.execute_batch(
            "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, created_at, updated_at) \
             VALUES ('f1', 'https://example.com/f1.xml', 'F', 'f', 1, 1);
             INSERT INTO tracks (track_guid, feed_guid, title, title_lower, track_artist, \
             created_at, updated_at) VALUES ('t1', 'f1', 'T', 't', 'Øystein  Berge', 1, 1);
             INSERT INTO tracks (track_guid, feed_guid, title, title_lower, created_at, \
             updated_at) VALUES ('t2', 'f1', 'T', 't', 1, 1);",
        )
        .expect("rows of an earlier version");
    }
    let conn = stophammer::db::open_db(path);
    let keys: Vec<Option<String>> = conn
        .prepare("SELECT artist_key FROM tracks ORDER BY track_guid")
        .expect("prepare")
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(keys, vec![Some("oystein berge".to_string()), None]);
}

#[tokio::test]
async fn the_artist_list_reads_its_index_in_sequence() {
    let st = state(common::test_db_arc());
    feed(&st, "r0", json!([track("alpha", Some(100))])).await;
    let conn = st.db.reader().expect("reader");
    for (after_cursor, search) in [
        (
            false,
            "SEARCH t USING INDEX idx_tracks_artist_key_created (artist_key=?)",
        ),
        (
            true,
            "SEARCH t USING INDEX idx_tracks_artist_key_created (artist_key=? AND (created_at,track_guid)<(?,?))",
        ),
    ] {
        let sql = stophammer::query::artist_tracks_sql_for_test(after_cursor);
        let mut values: Vec<rusqlite::types::Value> = vec![
            "singer".to_owned().into(),
            "music".to_owned().into(),
            51.into(),
        ];
        if after_cursor {
            values.extend([100.into(), "alpha".to_owned().into()]);
        }
        let plan = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("plan")
            .query_map(rusqlite::params_from_iter(values), |row| {
                row.get::<_, String>(3)
            })
            .expect("rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("plan rows")
            .join("\n");
        assert!(
            plan.starts_with(search) && !plan.contains("SCAN") && !plan.contains("TEMP B-TREE"),
            "migration 0079: the SQL of GET /v1/tracks?artist= must agree with \
             idx_tracks_artist_key_created, or each request reads all tracks:\n{plan}"
        );
    }
}

#[tokio::test]
async fn the_capabilities_name_the_list() {
    let st = state(common::test_db_arc());
    let caps = get(&st, "/v1/node/capabilities").await;
    assert!(
        caps["capabilities"]
            .as_array()
            .expect("caps")
            .contains(&json!("recent_tracks"))
    );
    assert_eq!(
        caps["list_filters"]["recent-tracks"]["track"],
        caps["search_filters"]["track"]
    );
    let spec = serde_json::to_value(stophammer::openapi::readonly_document()).expect("spec");
    let params = spec["paths"]["/v1/recent-tracks"]["get"]["parameters"]
        .as_array()
        .expect("parameters");
    for name in ["limit", "cursor", "include", "max_per_release"] {
        assert!(params.iter().any(|p| p["name"] == name), "{name}");
    }
    for field in stophammer::query::SEARCH_FILTERS {
        assert!(
            params.iter().any(|p| p["name"] == field.name),
            "{}",
            field.name
        );
    }
}

// A client reads each error body as JSON. The axum extractor gave a text
// body for a query string that the handler cannot read.
#[tokio::test]
async fn a_query_string_that_a_route_cannot_read_gives_a_json_error_body() {
    let st = state(common::test_db_arc());
    for uri in [
        "/v1/recent-tracks?limit=abc",
        "/v1/tracks?artist=a&limit=abc",
        "/v1/tracks",
    ] {
        let response = stophammer::api::build_router(Arc::clone(&st))
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("build the request"),
            )
            .await
            .expect("send the request");
        assert_eq!(response.status(), http::StatusCode::BAD_REQUEST, "{uri}");
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("read the body")
            .to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            panic!(
                "{uri}: the body {:?} is not JSON. Use api::Query, not \
                 axum::extract::Query, in the handler.",
                String::from_utf8_lossy(&bytes)
            )
        });
        assert!(body["error"].is_string(), "{uri}: {body}");
    }
}
