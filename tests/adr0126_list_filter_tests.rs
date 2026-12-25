mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0126-crawl-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0126-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, TOKEN.to_string());
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-adr0126-admin-token".into(),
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
                .expect("ADR 0126: build the request"),
        )
        .await
        .expect("ADR 0126: send the request");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("ADR 0126: read the body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).expect("ADR 0126: decode JSON"),
    )
}

async fn get(st: &Arc<stophammer::api::AppState>, uri: &str) -> Value {
    let (status, body) = request(st, uri, None).await;
    assert_eq!(
        status,
        http::StatusCode::OK,
        "ADR 0126: accept {uri}: {body}"
    );
    body
}

// ADR 0126 items 53 to 62: test the shared filter through each list route.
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

fn link(guid: &str, medium: &str, rel: &str) -> Value {
    let host = if guid.ends_with('0') || guid.ends_with('2') || guid.ends_with('4') {
        "keep.example"
    } else {
        "drop.example"
    };
    json!({"position": 0, "medium": medium, "remote_feed_guid": guid,
        "remote_feed_url": format!("https://{host}/{guid}.xml"), "publisher_reference": medium == "publisher", "rel": rel})
}

fn rebuild(st: &Arc<stophammer::api::AppState>) {
    let conn = st.db.reader().expect("reader");
    st.list_copies
        .refresh_stale(&conn, stophammer_parser::medium_group::MediumGroup::Music)
        .expect("build copies");
}

async fn setup() -> Arc<stophammer::api::AppState> {
    let mut st = state(common::test_db_arc());
    Arc::get_mut(&mut st).expect("unique state").list_copies =
        stophammer::query::ListCopies::new(std::time::Duration::ZERO);
    let now = stophammer::db::unix_now();
    for i in 0..6 {
        let p = format!("p{i}");
        let l = format!("l{i}");
        let r = format!("r{i}");
        ingest(
            &st,
            &l,
            "musicL",
            json!({"remote_items": [link(&p, "publisher", "curator")]}),
        )
        .await;
        ingest(
            &st,
            &p,
            "publisher",
            json!({"remote_items": [link(&l, "musicL", "curator")]}),
        )
        .await;
        ingest(&st, &r, "music", json!({"live_items": [
            {"live_item_guid": "now", "title": "Live title", "status": "live", "start_at": now - 100, "end_at": now + 3600, "explicit": false},
            {"live_item_guid": "later", "title": "Future title", "status": "pending", "start_at": now + 86_400, "end_at": now + 172_800, "explicit": false}
        ]})).await;
    }
    rebuild(&st);
    st
}

const ROUTES: [&str; 5] = [
    "feeds/recent",
    "feeds/by-name",
    "feeds/playlist-publishers",
    "artist-names",
    "live-items",
];

fn rows(body: &Value) -> &[Value] {
    body["data"].as_array().expect("rows")
}
fn guid(row: &Value) -> &str {
    row["feed_guid"]
        .as_str()
        .or_else(|| row["feed"]["feed_guid"].as_str())
        .expect("feed GUID")
}

#[tokio::test]
async fn host_filters_fill_two_pages_on_each_route() {
    let st = setup().await;
    for route in ROUTES {
        for filter in ["host=keep.example", "not_host=drop.example"] {
            let uri = format!("/v1/{route}?limit=1&{filter}");
            let first = get(&st, &uri).await;
            assert_eq!(rows(&first).len(), 1, "{route}: {first}");
            let cursor = first["pagination"]["cursor"].as_str().expect("next page");
            let next = get(&st, &format!("{uri}&cursor={cursor}")).await;
            assert_eq!(rows(&next).len(), 1, "{route}: {next}");
            assert_ne!(rows(&first), rows(&next));
            for row in rows(&first).iter().chain(rows(&next)) {
                if route == "artist-names" && row["kind"] == "name" {
                    assert!(
                        row["name"]
                            .as_str()
                            .expect("name")
                            .ends_with(['0', '2', '4'])
                    );
                } else {
                    assert!(guid(row).ends_with(['0', '2', '4']), "{route}: {row}");
                }
            }
        }
    }
}

// ADR 0126 item 53 and ADR 0100 item 19: one request gives the releases with
// 0 tracks and with 2 or more tracks, and each page is full.
#[tokio::test]
async fn not_tracks_keeps_an_unknown_count_and_fills_each_page() {
    let st = setup().await;
    let track = |guid: &str| json!({"track_guid": guid, "title": "Song", "explicit": false});
    ingest(&st, "zero", "music", json!({"tracks": []})).await;
    ingest(
        &st,
        "two",
        "music",
        json!({"tracks": [track("a"), track("b")]}),
    )
    .await;
    for route in ["feeds/recent", "feeds/by-name"] {
        let uri = format!("/v1/{route}?kind=unknown,album,ep&not_tracks=1&limit=1");
        let first = get(&st, &uri).await;
        assert_eq!(rows(&first).len(), 1, "{route}: {first}");
        let cursor = first["pagination"]["cursor"].as_str().expect("next page");
        let next = get(&st, &format!("{uri}&cursor={cursor}")).await;
        assert_eq!(next["pagination"]["has_more"], false, "{route}: {next}");
        let mut guids: Vec<_> = rows(&first).iter().chain(rows(&next)).map(guid).collect();
        guids.sort_unstable();
        assert_eq!(guids, ["two", "zero"], "{route}");
    }
    let (status, body) = request(
        &st,
        &format!("/v1/feeds/recent?{}", ["not_tracks=1"; 11].join("&")),
        None,
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "invalid_filter");
}

#[tokio::test]
async fn text_filters_preserve_name_sequence_and_cursor() {
    let st = setup().await;
    for reverse in [false, true] {
        let uri = format!("/v1/feeds/by-name?title=Release&not_title=r1&limit=2&reverse={reverse}");
        let mut uri_next = uri.clone();
        let mut ids = Vec::new();
        loop {
            let body = get(&st, &uri_next).await;
            ids.extend(rows(&body).iter().map(|r| guid(r).to_owned()));
            if !body["pagination"]["has_more"].as_bool().expect("has_more") {
                break;
            }
            uri_next = format!(
                "{uri}&cursor={}",
                body["pagination"]["cursor"].as_str().expect("cursor")
            );
        }
        let mut expected = vec!["r0", "r2", "r3", "r4", "r5"];
        if reverse {
            expected.reverse();
        }
        assert_eq!(ids, expected);
    }
}

#[tokio::test]
async fn publisher_role_filters_use_the_full_role_set() {
    let st = setup().await;
    for route in [
        "feeds/recent?medium=publisher",
        "feeds/playlist-publishers?limit=20",
    ] {
        let body = get(
            &st,
            &format!("/v1/{route}&role=curator&not_host=drop.example"),
        )
        .await;
        assert_eq!(rows(&body).len(), 3);
        let body = get(&st, &format!("/v1/{route}&not_role=curator")).await;
        assert!(rows(&body).is_empty());
    }
}

#[tokio::test]
async fn artist_names_count_only_kept_releases() {
    let st = setup().await;
    ingest(
        &st,
        "a0",
        "music",
        json!({"author_name": "Shared", "tracks": [
        {"track_guid": "one", "title": "One", "pub_date": 2000, "explicit": false},
        {"track_guid": "two", "title": "Two", "pub_date": 3000, "explicit": false}]}),
    )
    .await;
    ingest(
        &st,
        "a1",
        "music",
        json!({"author_name": "Shared", "tracks": [
        {"track_guid": "three", "title": "Three", "pub_date": 9000, "explicit": false}]}),
    )
    .await;
    rebuild(&st);
    let body = get(&st, "/v1/artist-names?not_host=drop.example").await;
    let row = rows(&body)
        .iter()
        .find(|r| r["key"] == "shared")
        .expect("shared name");
    assert_eq!(row["release_count"], 1);
    assert_eq!(row["release_track_counts"], json!({"2": 1}));
    assert_eq!(row["newest_release_at"], 3000);
    assert!(!rows(&body).iter().any(|r| r["key"] == "artist r1"));
    let releases = get(
        &st,
        "/v1/feeds/recent?artist_key=shared&not_host=drop.example",
    )
    .await;
    assert_eq!(rows(&releases).len(), 1);
    assert_eq!(guid(&rows(&releases)[0]), "a0");
}

#[tokio::test]
async fn artist_publishers_filter_the_publisher_feed() {
    let st = setup().await;
    let body = get(&st, "/v1/artist-names?not_host=drop.example").await;
    let publishers = rows(&body)
        .iter()
        .filter(|r| r["kind"] == "publisher")
        .collect::<Vec<_>>();
    assert_eq!(publishers.len(), 3);
    assert!(
        publishers
            .iter()
            .all(|r| guid(r).ends_with(['0', '2', '4']))
    );
}

#[tokio::test]
async fn filtered_artist_dates_determine_pages() {
    let st = setup().await;
    for (id, artist, date) in [
        ("a0", "First", 2000),
        ("a1", "First", 9000),
        ("b0", "Second", 4000),
    ] {
        ingest(
            &st,
            id,
            "music",
            json!({"author_name": artist, "tracks": [
            {"track_guid": id, "title": "Song", "pub_date": date, "explicit": false}]}),
        )
        .await;
    }
    rebuild(&st);
    for reverse in [false, true] {
        let uri =
            format!("/v1/artist-names?sort=date&not_host=drop.example&limit=1&reverse={reverse}");
        let mut next = uri.clone();
        let mut ids = Vec::new();
        let mut dates = Vec::new();
        loop {
            let body = get(&st, &next).await;
            for row in rows(&body) {
                ids.push(row["key"].clone());
                if let Some(date) = row["newest_release_at"].as_i64() {
                    dates.push(date);
                }
            }
            if body["pagination"]["has_more"] == false {
                break;
            }
            next = format!(
                "{uri}&cursor={}",
                body["pagination"]["cursor"].as_str().expect("cursor")
            );
        }
        let unique = ids
            .iter()
            .map(Value::to_string)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(unique.len(), ids.len());
        assert!(
            dates
                .windows(2)
                .all(|p| if reverse { p[0] <= p[1] } else { p[0] >= p[1] })
        );
        assert_eq!(dates.iter().filter(|&&d| d == 2000).count(), 1);
    }
}

#[tokio::test]
async fn missing_index_rows_have_no_text() {
    let st = setup().await;
    {
        let conn = st.db.reader().expect("reader");
        conn.execute("DELETE FROM search_entities WHERE entity_id = 'r0'", [])
            .expect("remove index row");
    }
    for route in ["feeds/recent", "feeds/by-name"] {
        let excluded = get(&st, &format!("/v1/{route}?not_title=Release")).await;
        assert_eq!(rows(&excluded).len(), 1);
        assert_eq!(guid(&rows(&excluded)[0]), "r0");
        let positive = get(&st, &format!("/v1/{route}?title=Release")).await;
        assert!(!rows(&positive).iter().any(|r| guid(r) == "r0"));
    }
}

#[tokio::test]
async fn music_curator_role_keeps_a_playlist_publisher() {
    let st = setup().await;
    ingest(
        &st,
        "l0",
        "musicL",
        json!({"remote_items": [link("p0", "publisher", "artist")]}),
    )
    .await;
    ingest(
        &st,
        "m0",
        "music",
        json!({"remote_items": [link("p0", "publisher", "curator")]}),
    )
    .await;
    ingest(
        &st,
        "p0",
        "publisher",
        json!({"remote_items": [link("l0", "musicL", "artist"), link("m0", "music", "curator")]}),
    )
    .await;
    rebuild(&st);
    let body = get(&st, "/v1/feeds/playlist-publishers?role=curator").await;
    assert!(rows(&body).iter().any(|r| guid(r) == "p0"));
}

#[tokio::test]
async fn live_host_filters_apply_in_each_view_and_title_reads_the_feed() {
    let st = setup().await;
    for view in ["now", "upcoming", "all"] {
        let body = get(
            &st,
            &format!("/v1/live-items?view={view}&not_host=drop.example"),
        )
        .await;
        assert!(!rows(&body).is_empty());
        assert!(
            rows(&body)
                .iter()
                .all(|r| guid(r).ends_with(['0', '2', '4']))
        );
        let body = get(&st, &format!("/v1/live-items?view={view}&title=Release")).await;
        assert!(!rows(&body).is_empty());
        let body = get(&st, &format!("/v1/live-items?view={view}&title=Future")).await;
        assert!(rows(&body).is_empty());
    }
}

#[tokio::test]
async fn unsupported_and_invalid_filters_give_structured_errors() {
    let st = setup().await;
    let mut cases = Vec::new();
    for route in ROUTES {
        cases.push((format!("/v1/{route}?min_duration=1"), "unsupported_filter"));
    }
    for field in ["role=artist", "agreed_role_other_than=artist", "kind=album"] {
        cases.push((format!("/v1/artist-names?{field}"), "unsupported_filter"));
    }
    for spec in stophammer::query::SEARCH_FILTERS {
        for route in ["feeds/recent", "feeds/by-name"] {
            cases.push((
                format!("/v1/{route}?medium=all&{}=x", spec.name),
                if spec.name == "not_explicit" {
                    "invalid_filter"
                } else {
                    "unsupported_filter"
                },
            ));
        }
    }
    for route in ROUTES {
        for filter in ["host=https://bad", "title=one&title=two", "title=%22%22"] {
            cases.push((format!("/v1/{route}?{filter}"), "invalid_filter"));
        }
        cases.push((
            format!("/v1/{route}?{}", ["not_host=drop.example"; 11].join("&")),
            "invalid_filter",
        ));
    }
    for (uri, code) in cases {
        let (status, body) = request(&st, &uri, None).await;
        assert_eq!(status, 400, "{uri}: {body}");
        assert_eq!(body["code"], code, "{uri}: {body}");
        assert!(body["filter"].is_string());
    }
}

#[tokio::test]
async fn unknown_non_filter_parameters_keep_the_usual_list() {
    let st = setup().await;
    for route in ROUTES {
        let usual = get(&st, &format!("/v1/{route}")).await;
        let unknown = get(&st, &format!("/v1/{route}?future_parameter=yes")).await;
        assert_eq!(usual["data"], unknown["data"]);
        assert_eq!(usual["pagination"], unknown["pagination"]);
    }
}

#[tokio::test]
async fn capabilities_match_handler_acceptance_and_openapi() {
    let st = setup().await;
    let caps = get(&st, "/v1/node/capabilities").await;
    let values = [
        ("explicit", "true"),
        ("npub", "npub1example"),
        ("website", "https%3A%2F%2Fperson.example"),
        ("artist", "Artist"),
        ("title", "Release"),
        ("release", "Release"),
        ("kind", "unknown"),
        ("tracks", "1"),
        ("min_tracks", "0"),
        ("max_tracks", "9"),
        ("after", "1970-01-01"),
        ("before", "2030-01-01"),
        ("min_duration", "0"),
        ("max_duration", "9"),
        ("host", "keep.example"),
        ("role", "curator"),
        ("agreed_role_other_than", "artist"),
    ];
    let spec = serde_json::to_value(stophammer::openapi::readonly_document()).expect("OpenAPI");
    for route in ROUTES {
        let types: &[&str] = if route == "live-items" {
            &["feed"]
        } else if route == "feeds/playlist-publishers" {
            &["publisher"]
        } else {
            &["feed", "publisher"]
        };
        for row_type in types {
            let accepted = caps["list_filters"][route][row_type]
                .as_array()
                .expect("capability fields");
            for filter in stophammer::query::SEARCH_FILTERS {
                let base = filter.name.strip_prefix("not_").unwrap_or(filter.name);
                let value = if base == "q" {
                    "Release"
                } else {
                    values.iter().find(|(k, _)| *k == base).expect("value").1
                };
                let medium = if route.starts_with("feeds/") && route != "feeds/playlist-publishers"
                {
                    format!(
                        "medium={}&",
                        if *row_type == "publisher" {
                            "publisher"
                        } else {
                            "music"
                        }
                    )
                } else {
                    String::new()
                };
                let uri = format!("/v1/{route}?{medium}{}={value}", filter.name);
                let (status, body) = request(&st, &uri, None).await;
                assert_eq!(
                    status == 200,
                    accepted.contains(&json!(filter.name)),
                    "{uri}: {body}"
                );
                let params = spec["paths"][format!("/v1/{route}")]["get"]["parameters"]
                    .as_array()
                    .expect("parameters");
                assert!(params.iter().any(|p| p["name"] == filter.name));
            }
        }
    }
}

// ADR 0126 item 59: a release that left the default medium after the last
// build does not count in a filtered `name` row, as on the release list.
#[tokio::test]
async fn artist_names_skip_a_release_that_left_its_medium() {
    let st = setup().await;
    ingest(&st, "m0", "music", json!({"author_name": "Moved"})).await;
    rebuild(&st);
    ingest(
        &st,
        "m0",
        "musicL",
        json!({"author_name": "Moved", "title": "Moved list"}),
    )
    .await;
    let names = get(&st, "/v1/artist-names?host=keep.example").await;
    assert!(
        !rows(&names).iter().any(|r| r["key"] == "moved"),
        "ADR 0126 item 59: a release with another medium must not count: {names}"
    );
    let releases = get(&st, "/v1/feeds/recent?artist_key=moved&host=keep.example").await;
    assert!(rows(&releases).is_empty());
}

// A list gives two bodies with `400`. The document names the two, and each body
// has the required fields of its own schema.
#[tokio::test]
async fn the_400_schema_of_each_list_describes_each_400_body() {
    let st = setup().await;
    let spec = serde_json::to_value(stophammer::openapi::readonly_document()).expect("OpenAPI");
    let caps = get(&st, "/v1/node/capabilities").await;
    let routes = caps["list_filters"].as_object().expect("list filters");
    assert_eq!(routes.len(), 7);
    for route in routes.keys() {
        let schemas = &spec["paths"][format!("/v1/{route}")]["get"]["responses"]["400"]["content"]
            ["application/json"]["schema"]["anyOf"];
        let invalid_filter = if route == "tracks" {
            "not_explicit=no"
        } else {
            "tracks=no"
        };
        for (parameter, schema) in [
            (invalid_filter, "SearchFilterErrorBody"),
            ("cursor=no", "ErrorBody"),
        ] {
            let artist = if route == "tracks" {
                "artist=Artist&"
            } else {
                ""
            };
            let uri = format!("/v1/{route}?{artist}{parameter}");
            let (status, body) = request(&st, &uri, None).await;
            assert_eq!(status, 400, "{uri}: {body}");
            let reference = format!("#/components/schemas/{schema}");
            assert!(
                schemas
                    .as_array()
                    .is_some_and(|list| list.iter().any(|item| item["$ref"] == reference)),
                "ADR 0126 item 55: the 400 response of {route} must name {schema}"
            );
            let declared = &spec["components"]["schemas"][schema];
            for field in declared["required"].as_array().expect("required") {
                let name = field.as_str().expect("field name");
                assert!(body.get(name).is_some(), "{uri} has no {name}: {body}");
            }
            for name in body.as_object().expect("body").keys() {
                assert!(
                    declared["properties"].get(name).is_some(),
                    "{uri}: {schema} does not declare {name}"
                );
            }
        }
    }
}
