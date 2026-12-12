//! ADR 0110 task 006 part A: each group has its read path.
//!
//! The tests ingest feeds through `POST /ingest/feed`, so each row, each
//! search row and each copy row comes from the real write path.

mod common;
#[path = "support/route_source.rs"]
mod route_source;

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, RwLock},
};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use route_source::{Route, function_body, read_routes, routes_in};
use serde_json::{Value, json};
use stophammer::{
    api::{self, ROUTE_CLASSES, RouteClass},
    node_mediums::{NodeGroups, NodeMediums},
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0110-read-paths-token";
const SHARED_ARTIST: &str = "Crossname Artist";
const SHARED_OWNER: &str = "Crossname Owner";
const MUSIC_COPY_URL: &str = "https://mirror.example.test/music-copy.xml";
const PODCAST_COPY_URL: &str = "https://mirror.example.test/podcast-copy.xml";

/// One feed of the fixture: its GUID, its source URL, its medium, its title
/// and the GUID of its item, when it has one.
struct Fixture {
    guid: &'static str,
    url: &'static str,
    medium: &'static str,
    title: &'static str,
    item: Option<(&'static str, &'static str)>,
}

const MUSIC: Fixture = Fixture {
    guid: "10000000-0000-4000-8000-000000000001",
    url: "https://music.example.test/album.xml",
    medium: "music",
    title: "Crossname Album",
    item: Some(("music-track-guid", "Crossname Song")),
};
const MUSIC_LIST: Fixture = Fixture {
    guid: "10000000-0000-4000-8000-000000000002",
    url: "https://music.example.test/list.xml",
    medium: "musicL",
    title: "Crossname Playlist",
    item: None,
};
const PODCAST: Fixture = Fixture {
    guid: "10000000-0000-4000-8000-000000000003",
    url: "https://podcast.example.test/show.xml",
    medium: "podcast",
    title: "Crossname Show",
    item: Some(("podcast-episode-guid", "Crossname Episode")),
};
const PODCAST_LIST: Fixture = Fixture {
    guid: "10000000-0000-4000-8000-000000000004",
    url: "https://podcast.example.test/list.xml",
    medium: "podcastL",
    title: "Crossname Podlist",
    item: None,
};
const PUBLISHER: Fixture = Fixture {
    guid: "10000000-0000-4000-8000-000000000005",
    url: "https://publisher.example.test/artist.xml",
    medium: "publisher",
    title: "Crossname Publisher",
    item: None,
};
const PUBLISHER_TWO: Fixture = Fixture {
    guid: "10000000-0000-4000-8000-000000000006",
    url: "https://publisher.example.test/artist-two.xml",
    medium: "publisher",
    title: "Crossname Publisher Two",
    item: None,
};

const MUSIC_FEEDS: [&Fixture; 2] = [&MUSIC, &MUSIC_LIST];
const PODCAST_FEEDS: [&Fixture; 2] = [&PODCAST, &PODCAST_LIST];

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
    let signer = Arc::new(common::temp_signer("adr0110-read-paths-signer"));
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

async fn call(
    state: &Arc<api::AppState>,
    method: Method,
    uri: &str,
    body: Option<&Value>,
) -> (StatusCode, Value, String) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.map_or_else(Vec::new, |b| {
            serde_json::to_vec(b).expect("serialize")
        })))
        .expect("request");
    let response = api::build_router(Arc::clone(state))
        .oneshot(request)
        .await
        .expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        text,
    )
}

async fn get(state: &Arc<api::AppState>, uri: &str) -> (StatusCode, Value, String) {
    call(state, Method::GET, uri, None).await
}

fn payload(fixture: &Fixture, medium: &str, hash: &str) -> Value {
    let tracks: Vec<Value> = fixture
        .item
        .iter()
        .map(|(guid, title)| {
            json!({
                "track_guid": guid,
                "title": title,
                "author_name": SHARED_ARTIST,
                "pub_date": 1_700_000_000,
                "explicit": false
            })
        })
        .collect();
    let mut feed_data = json!({
        "feed_guid": fixture.guid,
        "title": fixture.title,
        "author_name": SHARED_ARTIST,
        "owner_name": SHARED_OWNER,
        "raw_medium": medium,
        "pub_date": 1_700_000_000,
        "explicit": false,
        "tracks": tracks,
        "remote_items": []
    });
    if medium == "music" {
        feed_data["feed_payment_routes"] = json!([{
            "recipient_name": "Test recipient",
            "route_type": "node",
            "address": "test-node-address",
            "split": 100,
            "fee": false
        }]);
    }
    json!({
        "canonical_url": fixture.url,
        "source_url": fixture.url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": hash,
        "feed_data": feed_data
    })
}

async fn ingest(state: &Arc<api::AppState>, fixture: &Fixture) {
    ingest_as(state, fixture, fixture.medium).await;
}

async fn ingest_as(state: &Arc<api::AppState>, fixture: &Fixture, medium: &str) {
    let body = payload(fixture, medium, &format!("hash-{}-{medium}", fixture.guid));
    let (status, answer, _) = call(state, Method::POST, "/ingest/feed", Some(&body)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "ingest of {}: {answer}",
        fixture.guid
    );
    assert_eq!(
        answer["accepted"], true,
        "ingest of {} must be accepted: {answer}",
        fixture.guid
    );
}

async fn call_readonly(state: &Arc<api::AppState>, uri: &str) -> (StatusCode, Value, String) {
    let response = api::build_readonly_router(Arc::clone(state))
        .oneshot(Request::get(uri).body(Body::empty()).expect("request"))
        .await
        .expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        text,
    )
}

/// Adds a copy row for a feed, as a mirror at another URL would.
fn add_copy_row(state: &api::AppState, feed_guid: &str, url: &str) {
    let writer = state.db.writer().lock().expect("lock database");
    writer
        .execute(
            "INSERT INTO feed_copies (feed_guid, url, first_seen, title, item_guids, \
             feed_recipients, track_recipients, summary_digest) \
             VALUES (?1, ?2, 1700000000, 'Copy title', '[]', '[]', '{}', 'digest')",
            rusqlite::params![feed_guid, url],
        )
        .expect("insert copy row");
}

async fn full_fixture() -> Arc<api::AppState> {
    let state = two_group_state();
    for fixture in MUSIC_FEEDS.iter().chain(PODCAST_FEEDS.iter()) {
        ingest(&state, fixture).await;
    }
    add_copy_row(
        &state,
        MUSIC.guid,
        "https://mirror.example.test/music-copy.xml",
    );
    add_copy_row(
        &state,
        PODCAST.guid,
        "https://mirror.example.test/podcast-copy.xml",
    );
    state
}

/// The strings that identify the rows of the feeds of one group.
fn marks(feeds: &[&Fixture], copy_url: &str) -> Vec<String> {
    let mut out = vec![copy_url.to_owned()];
    for feed in feeds {
        out.push(feed.guid.to_owned());
        out.push(feed.url.to_owned());
        out.push(feed.title.to_owned());
        if let Some((guid, title)) = feed.item {
            out.push(guid.to_owned());
            out.push(title.to_owned());
        }
    }
    out
}

fn assert_no_mark(body: &str, foreign: &[String], context: &str) {
    for mark in foreign {
        // An error body can repeat a GUID that the request itself names.
        if context.contains(mark.as_str()) {
            continue;
        }
        assert!(
            !body.contains(mark.as_str()),
            "ADR 0110 §6.2: {context} gave the row mark `{mark}` of another group.\nBody: {body}"
        );
    }
}

/// The templates of the `group` routes in the class table, without the `/v1`
/// prefix.
fn group_templates() -> BTreeSet<String> {
    ROUTE_CLASSES
        .iter()
        .filter(|(_, _, class)| *class == RouteClass::Group)
        .map(|(_, path, _)| path.strip_prefix("/v1").expect("group path").to_owned())
        .collect()
}

/// The calls of one path for one group: the route template that each call
/// covers, the URI after the prefix and the own marks that the body must hold
/// (empty when the call gives no own row).
fn calls_for(
    own: &[&Fixture],
    foreign: &[&Fixture],
    own_artist_key: &str,
    own_copy_url: &str,
) -> Vec<Call> {
    let mut calls = list_calls(own, own_artist_key);
    calls.extend(single_calls(own, foreign, own_copy_url));
    calls
}

/// The calls of the routes that list rows.
fn list_calls(own: &[&Fixture], own_artist_key: &str) -> Vec<Call> {
    let own_main = own[0];
    let (own_item, _) = own_main.item.expect("own main feed has an item");
    let owner = SHARED_OWNER.replace(' ', "%20");
    let artist = SHARED_ARTIST.replace(' ', "%20");
    let own_guid = own_main.guid;
    let own_host = own_main
        .url
        .trim_start_matches("https://")
        .split('/')
        .next()
        .expect("own main feed URL has a host");
    vec![
        Call::found("/feeds/recent", "/feeds/recent?medium=all", &[own_guid]),
        Call::found(
            "/feeds/recent",
            &format!(
                "/feeds/recent?medium={}&artist_key={own_artist_key}",
                own_main.medium
            ),
            &[own_guid],
        ),
        Call::found("/feeds/by-name", "/feeds/by-name?medium=all", &[own_guid]),
        Call::found(
            "/feeds/by-name",
            &format!(
                "/feeds/by-name?medium={}&artist_key={own_artist_key}",
                own_main.medium
            ),
            &[own_guid],
        ),
        Call::found(
            "/feeds/by-url",
            &format!("/feeds/by-url?url={}", own_main.url),
            &[own_guid],
        ),
        Call::found(
            "/feeds/playlist-publishers",
            "/feeds/playlist-publishers",
            &[],
        ),
        Call::found("/artist-names", "/artist-names", &[]),
        // ADR 0123 §2: the host list of a path gives the host of its own feed.
        Call::found("/hosts", "/hosts", &[own_host]),
        Call::found("/tracks", &format!("/tracks?artist={artist}"), &[own_item]),
        Call::found("/recent-tracks", "/recent-tracks", &[own_item]),
        Call::found("/search", "/search?q=Crossname", &[own_guid, own_item]),
        Call::found("/search", "/search?q=Crossname&type=track", &[own_item]),
        Call::found(
            "/search",
            &format!(
                "/search?q=Crossname&type=feed&medium={},{}",
                own[0].medium, own[1].medium
            ),
            &[own_guid],
        ),
        Call::found(
            "/search",
            "/search?q=Crossname&sort=name&type=feed",
            &[own_guid],
        ),
        Call::found(
            "/search",
            &format!(
                "/search?artist=Crossname&type=feed&medium={}",
                own_main.medium
            ),
            &[own_guid],
        ),
        Call::found(
            "/search",
            "/search?q=Crossname&sort=date&type=track",
            &[own_item],
        ),
        Call::found("/publishers", "/publishers?q=Crossname", &[]),
        Call::found(
            "/publishers/{publisher}",
            &format!("/publishers/{owner}"),
            &[own_guid, own_item],
        ),
        Call::found("/publisher-links/stats", "/publisher-links/stats", &[]),
        Call::found("/node/capabilities", "/node/capabilities", &[]),
        Call::found("/copies", "/copies", &[own_guid]),
        Call::found("/guid-changes", "/guid-changes", &[]),
        Call::found("/live-items", "/live-items", &[]),
    ]
}

/// The calls of the routes that read one feed, one track or one copy list.
fn single_calls(own: &[&Fixture], foreign: &[&Fixture], own_copy_url: &str) -> Vec<Call> {
    let own_main = own[0];
    let foreign_main = foreign[0];
    let (own_item, _) = own_main.item.expect("own main feed has an item");
    let (foreign_item, _) = foreign_main.item.expect("foreign main feed has an item");
    let own_guid = own_main.guid;
    let foreign_guid = foreign_main.guid;
    vec![
        Call::absent(
            "/feeds/by-url",
            &format!("/feeds/by-url?url={}", foreign_main.url),
        ),
        Call::found("/feeds/{guid}", &format!("/feeds/{own_guid}"), &[own_guid]),
        Call::found(
            "/feeds/{guid}/tracks/{track_guid}",
            &format!("/feeds/{own_guid}/tracks/{own_item}"),
            &[own_item],
        ),
        Call::found(
            "/feeds/{guid}/route-history",
            &format!("/feeds/{own_guid}/route-history"),
            &[],
        ),
        Call::found(
            "/feeds/{guid}/copies",
            &format!("/feeds/{own_guid}/copies"),
            &[own_copy_url],
        ),
        Call::found(
            "/feed-problems",
            &format!("/feed-problems?guid={own_guid}"),
            &[],
        ),
        Call::found(
            "/tracks/{guid}",
            &format!("/tracks/{own_item}"),
            &[own_item],
        ),
        Call::absent("/feeds/{guid}", &format!("/feeds/{foreign_guid}")),
        Call::absent(
            "/feeds/{guid}/tracks/{track_guid}",
            &format!("/feeds/{foreign_guid}/tracks/{foreign_item}"),
        ),
        Call::absent(
            "/feeds/{guid}/route-history",
            &format!("/feeds/{foreign_guid}/route-history"),
        ),
        Call::absent(
            "/feeds/{guid}/copies",
            &format!("/feeds/{foreign_guid}/copies"),
        ),
        Call::absent(
            "/feed-problems",
            &format!("/feed-problems?guid={foreign_guid}"),
        ),
        Call::absent("/tracks/{guid}", &format!("/tracks/{foreign_item}")),
    ]
}

struct Call {
    template: String,
    uri: String,
    /// `Some(marks)`: the status is 200 and the body holds each mark. `None`:
    /// the status is 404.
    own: Option<Vec<String>>,
}

impl Call {
    fn found(template: &str, uri: &str, own: &[&str]) -> Self {
        Self {
            template: template.to_owned(),
            uri: uri.to_owned(),
            own: Some(own.iter().map(|m| (*m).to_owned()).collect()),
        }
    }

    fn absent(template: &str, uri: &str) -> Self {
        Self {
            template: template.to_owned(),
            uri: uri.to_owned(),
            own: None,
        }
    }
}

/// The `key` of the `name` row of the shared artist on a path.
async fn artist_key(state: &Arc<api::AppState>, prefix: &str) -> String {
    let (status, body, _) = get(state, &format!("{prefix}/artist-names")).await;
    assert_eq!(status, StatusCode::OK, "{prefix}/artist-names");
    let key = body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["kind"] == "name")
        .and_then(|row| row["key"].as_str().map(str::to_owned))
        .unwrap_or_else(|| SHARED_ARTIST.to_lowercase());
    url::form_urlencoded::byte_serialize(key.as_bytes()).collect()
}

#[tokio::test]
async fn no_path_gives_a_row_of_another_group() {
    let state = full_fixture().await;
    let music_marks = marks(&MUSIC_FEEDS, MUSIC_COPY_URL);
    let podcast_marks = marks(&PODCAST_FEEDS, PODCAST_COPY_URL);
    let mut covered = BTreeSet::new();
    let paths = [
        (
            "/v1",
            &MUSIC_FEEDS,
            &PODCAST_FEEDS,
            &podcast_marks,
            MUSIC_COPY_URL,
        ),
        (
            "/music/v1",
            &MUSIC_FEEDS,
            &PODCAST_FEEDS,
            &podcast_marks,
            MUSIC_COPY_URL,
        ),
        (
            "/podcast/v1",
            &PODCAST_FEEDS,
            &MUSIC_FEEDS,
            &music_marks,
            PODCAST_COPY_URL,
        ),
    ];
    for (prefix, own, foreign, foreign_marks, own_copy) in paths {
        let own_item = own[0].item.expect("own item").0;
        let foreign_item = foreign[0].item.expect("foreign item").0;
        let uri = format!("{prefix}/track-batch");
        let request = json!({"tracks": [
            {"feed_guid": own[0].guid, "track_guid": own_item},
            {"feed_guid": foreign[0].guid, "track_guid": foreign_item}
        ]});
        let (status, answer, _) = call(&state, Method::POST, &uri, Some(&request)).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {answer}");
        assert_eq!(answer["data"][0]["track"]["track_guid"], own_item);
        assert_eq!(answer["data"][1]["track"], Value::Null);
        assert_no_mark(&answer["data"][0]["track"].to_string(), foreign_marks, &uri);
        covered.insert("/track-batch".to_owned());
        let key = artist_key(&state, prefix).await;
        for call_case in calls_for(own, foreign, &key, own_copy) {
            covered.insert(call_case.template.clone());
            let uri = format!("{prefix}{}", call_case.uri);
            let (status, _, body) = get(&state, &uri).await;
            let context = format!("GET {uri}");
            assert_no_mark(&body, foreign_marks, &context);
            match call_case.own {
                Some(own_marks) => {
                    assert_eq!(status, StatusCode::OK, "{context}: {body}");
                    for mark in own_marks {
                        assert!(
                            body.contains(&mark),
                            "{context} must give the own row mark `{mark}`.\nBody: {body}"
                        );
                    }
                }
                None => assert_eq!(status, StatusCode::NOT_FOUND, "{context}: {body}"),
            }
        }
    }
    assert_eq!(
        covered,
        group_templates(),
        "ADR 0110 §6.7: this test must call each `group` route of ROUTE_CLASSES on each path. \
         Add the call of the new route to `calls_for`."
    );
}

#[tokio::test]
async fn a_feed_read_gives_only_its_group() {
    let state = full_fixture().await;
    let (status, _, _) = get(&state, &format!("/v1/feeds/{}", PODCAST.guid)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body, _) = get(&state, &format!("/podcast/v1/feeds/{}", PODCAST.guid)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["feed_guid"], PODCAST.guid);
    let (status, _, _) = get(&state, &format!("/v1/feeds/{}", MUSIC.guid)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = get(&state, &format!("/music/v1/feeds/{}", MUSIC.guid)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = get(&state, &format!("/podcast/v1/feeds/{}", MUSIC.guid)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_music_node_serves_v1_and_music_v1() {
    let state = state(&[]);
    ingest(&state, &MUSIC).await;
    ingest(&state, &MUSIC_LIST).await;
    let guid = MUSIC.guid;
    let item = MUSIC.item.expect("item").0;
    let uris = [
        "/feeds/recent?medium=all".to_owned(),
        "/feeds/by-name?medium=all".to_owned(),
        "/artist-names".to_owned(),
        "/search?q=Crossname".to_owned(),
        "/tracks?artist=crossname%20artist".to_owned(),
        "/publishers?q=Crossname".to_owned(),
        format!("/feeds/{guid}"),
        format!("/feeds/{guid}/tracks/{item}"),
        format!("/tracks/{item}"),
        "/node/capabilities".to_owned(),
    ];
    for uri in uris {
        let (plain_status, mut plain, _) = get(&state, &format!("/v1{uri}")).await;
        let (music_status, mut music, _) = get(&state, &format!("/music/v1{uri}")).await;
        assert_eq!(plain_status, StatusCode::OK, "/v1{uri}");
        assert_eq!(music_status, plain_status, "/music/v1{uri}");
        // The response meta can hold a time. The rows are the claim.
        plain["meta"] = Value::Null;
        music["meta"] = Value::Null;
        assert_eq!(music, plain, "/music/v1{uri} must equal /v1{uri}");
    }
    for uri in ["/podcast/v1/feeds/recent", "/podcast/v1/search?q=a"] {
        let (status, _, _) = get(&state, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn a_medium_change_moves_the_rows_to_the_other_path() {
    let state = two_group_state();
    ingest(&state, &MUSIC).await;
    let item = MUSIC.item.expect("item").0;
    let (_, before, _) = get(&state, "/v1/feeds/recent?medium=all").await;
    assert_eq!(before["data"].as_array().expect("rows").len(), 1);
    let (status, _, _) = get(&state, &format!("/v1/tracks/{item}")).await;
    assert_eq!(status, StatusCode::OK);

    ingest_as(&state, &MUSIC, "podcast").await;

    for uri in [
        "/v1/feeds/recent?medium=all".to_owned(),
        "/v1/search?q=Crossname".to_owned(),
        format!("/v1/feeds/{}", MUSIC.guid),
        format!("/v1/tracks/{item}"),
        "/v1/tracks?artist=crossname%20artist".to_owned(),
    ] {
        let (_, _, body) = get(&state, &uri).await;
        assert_no_mark(&body, &[MUSIC.guid.to_owned(), item.to_owned()], &uri);
    }
    for (uri, mark) in [
        ("/podcast/v1/feeds/recent?medium=all".to_owned(), MUSIC.guid),
        (
            "/podcast/v1/search?q=Crossname&type=feed".to_owned(),
            MUSIC.guid,
        ),
        ("/podcast/v1/search?q=Crossname&type=track".to_owned(), item),
        (format!("/podcast/v1/feeds/{}", MUSIC.guid), MUSIC.guid),
        (format!("/podcast/v1/tracks/{item}"), item),
        (
            "/podcast/v1/tracks?artist=crossname%20artist".to_owned(),
            item,
        ),
    ] {
        let (status, _, body) = get(&state, &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert!(body.contains(mark), "{uri} must give `{mark}`: {body}");
    }
}

#[tokio::test]
async fn node_routes_give_the_groups_and_the_publisher_feeds() {
    let state = two_group_state();
    let mut music = payload(&MUSIC, "music", "music-names-publisher");
    music["feed_data"]["remote_items"] = json!([{
        "position": 0,
        "medium": "publisher",
        "remote_feed_guid": PUBLISHER.guid,
        "remote_feed_url": PUBLISHER.url
    }, {
        "position": 1,
        "medium": "publisher",
        "remote_feed_guid": PUBLISHER_TWO.guid,
        "remote_feed_url": PUBLISHER_TWO.url
    }]);
    let (status, answer, _) = call(&state, Method::POST, "/ingest/feed", Some(&music)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["accepted"], true, "{answer}");
    ingest(&state, &PUBLISHER).await;
    ingest(&state, &PUBLISHER_TWO).await;

    for (uri, expected_groups) in [
        ("/v1/node/capabilities", json!(["music", "podcast"])),
        ("/music/v1/node/capabilities", json!(["music", "podcast"])),
        ("/podcast/v1/node/capabilities", json!(["music", "podcast"])),
    ] {
        let (status, body, _) = get(&state, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(body["medium_groups"], expected_groups, "{uri}: {body}");
    }

    for readonly in [false, true] {
        let (status, body, text) = if readonly {
            call_readonly(&state, "/node/publisher-feeds").await
        } else {
            get(&state, "/node/publisher-feeds").await
        };
        assert_eq!(status, StatusCode::OK, "{text}");
        let rows = body["data"].as_array().expect("publisher rows");
        assert_eq!(rows.len(), 2, "{body}");
        assert!(
            rows.iter().any(|row| {
                row["feed_guid"] == PUBLISHER.guid && row["feed_url"] == PUBLISHER.url
            })
        );
        assert!(rows.iter().any(|row| {
            row["feed_guid"] == PUBLISHER_TWO.guid && row["feed_url"] == PUBLISHER_TWO.url
        }));
        for row in rows {
            assert!(row["updated_at"].as_i64().is_some(), "{body}");
            let keys: BTreeSet<_> = row
                .as_object()
                .expect("publisher row")
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(
                keys,
                BTreeSet::from(["feed_guid", "feed_url", "updated_at"])
            );
        }
    }

    let (_, first, _) = get(&state, "/node/publisher-feeds?limit=1").await;
    assert_eq!(first["data"].as_array().expect("page").len(), 1);
    assert_eq!(first["pagination"]["has_more"], true);
    let cursor = first["pagination"]["cursor"].as_str().expect("cursor");
    let (_, next, _) = get(
        &state,
        &format!("/node/publisher-feeds?limit=1&cursor={cursor}"),
    )
    .await;
    assert_eq!(next["data"].as_array().expect("next page").len(), 1);
    assert_eq!(next["pagination"]["has_more"], false);
}

fn feed_upsert_event(
    feed_guid: &str,
    raw_medium: &str,
    state: &api::AppState,
) -> stophammer::event::Event {
    use stophammer::event::{Event, EventPayload, EventType, FeedUpsertedPayload};
    let feed = stophammer::model::Feed {
        feed_guid: feed_guid.to_owned(),
        feed_url: format!("https://community.example.test/{feed_guid}.xml"),
        title: "Community podcast".into(),
        title_lower: "community podcast".into(),
        description: None,
        image_url: None,
        publisher: None,
        language: None,
        explicit: false,
        itunes_type: None,
        release_artist: None,
        release_artist_sort: None,
        release_date: None,
        release_kind: None,
        episode_count: 0,
        newest_item_at: None,
        oldest_item_at: None,
        created_at: 1_700_000_000,
        updated_at: 1_700_000_000,
        raw_medium: Some(raw_medium.to_owned()),
        last_build_date: None,
        release_artist_source: None,
    };
    let payload_json = serde_json::to_string(&FeedUpsertedPayload { feed, reason: None })
        .expect("serialize feed event");
    let (signed_by, signature) = state.signer.sign_event(
        "event-adr0110-community-podcast",
        &EventType::FeedUpserted,
        &payload_json,
        feed_guid,
        1_700_000_000,
        1,
    );
    Event {
        event_id: "event-adr0110-community-podcast".into(),
        event_type: EventType::FeedUpserted,
        payload: EventPayload::FeedUpserted(
            serde_json::from_str(&payload_json).expect("decode feed event"),
        ),
        payload_json,
        subject_guid: feed_guid.into(),
        signed_by,
        signature,
        seq: 1,
        created_at: 1_700_000_000,
        warnings: vec![],
    }
}

#[tokio::test]
async fn a_community_node_serves_a_new_group_after_a_restart() {
    use stophammer_parser::medium_group::{Admission, NodeMedium};

    let db = common::test_db_arc();
    let community = state_with_db(&[], Arc::clone(&db));
    let music_only = vec![NodeMedium {
        group: "music".into(),
        admission: Admission::Open,
    }];
    let both_groups = vec![
        NodeMedium {
            group: "music".into(),
            admission: Admission::Open,
        },
        NodeMedium {
            group: "podcast".into(),
            admission: Admission::Open,
        },
    ];
    {
        let mut writer = community.db.writer().lock().expect("lock database");
        stophammer::node_mediums::store(&mut writer, &music_only).expect("store old groups");
        stophammer::node_mediums::store(&mut writer, &both_groups).expect("primary adds podcast");
    }
    let event = feed_upsert_event("community-podcast-feed", "podcast", &community);
    stophammer::apply::apply_single_event(&community.db, &event).expect("apply podcast event");

    let (status, _, _) = call_readonly(&community, "/podcast/v1/feeds/recent").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let stored = {
        let conn = community.db.reader().expect("read stored groups");
        stophammer::node_mediums::read_stored(&conn).expect("read groups")
    };
    let restarted = state_with_groups(Arc::clone(&db), NodeGroups::from_stored(&stored));
    let (status, body, text) = call_readonly(&restarted, "/podcast/v1/feeds/recent").await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(body["data"][0]["feed_guid"], "community-podcast-feed");
}

// ── The route class table ────────────────────────────────────────────────────

fn class_of(method: &str, path: &str) -> Option<RouteClass> {
    ROUTE_CLASSES
        .iter()
        .find(|(m, p, _)| m.eq_ignore_ascii_case(method) && *p == path)
        .map(|(_, _, class)| *class)
}

fn assert_each_route_has_a_class(router_fn: &str, routes: &[Route]) {
    for (method, path) in routes {
        assert!(
            class_of(method, path).is_some(),
            "ADR 0110 §6.7: {method} {path} is in {router_fn} but has no class in ROUTE_CLASSES \
             (src/api.rs).\nAdd the route to the table as group, node or operator."
        );
    }
}

#[test]
fn each_route_has_a_class() {
    let mut primary = routes_in(&function_body("src/api.rs", "pub fn build_router("));
    primary.extend(read_routes());
    assert_each_route_has_a_class("build_router", &primary);
    // The table and the primary router hold the same routes, except for the
    // push route of the community router.
    let from_source: BTreeSet<Route> = primary.into_iter().collect();
    let from_table: BTreeSet<Route> = ROUTE_CLASSES
        .iter()
        .filter(|(method, path, _)| !(*method == "POST" && *path == "/sync/push"))
        .map(|(method, path, _)| (method.to_ascii_lowercase(), (*path).to_owned()))
        .collect();
    let stale: Vec<_> = from_table.difference(&from_source).collect();
    assert!(
        stale.is_empty(),
        "ADR 0110 §6.7 or ADR 0115 §4: ROUTE_CLASSES holds routes that build_router does not serve: {stale:?}.\n\
         Remove each stale row from the table in src/api.rs."
    );

    let readonly_body = function_body("src/api.rs", "pub fn build_readonly_router(");
    assert!(
        readonly_body.contains("query::read_routes("),
        "the readonly router must serve the read routes"
    );
    let mut readonly = routes_in(&readonly_body);
    readonly.extend(read_routes());
    assert_each_route_has_a_class("build_readonly_router", &readonly);
    for (method, path) in &readonly {
        assert_ne!(
            class_of(method, path),
            Some(RouteClass::Operator),
            "ADR 0110 §6.7: the readonly router serves the operator route {method} {path}.\n\
             A community node serves no operator route. Remove the route from \
             build_readonly_router."
        );
    }

    let push = routes_in(&function_body(
        "src/community.rs",
        "pub fn build_community_push_router(",
    ));
    assert_each_route_has_a_class("build_community_push_router", &push);
    for (method, path) in &push {
        assert_eq!(
            class_of(method, path),
            Some(RouteClass::Operator),
            "ADR 0110 §6.7: {method} {path} of the community push router is an operator route."
        );
    }
}

#[test]
fn openapi_lists_each_group_path() {
    for document in [
        serde_json::to_value(stophammer::openapi::primary_document()).expect("primary document"),
        serde_json::to_value(stophammer::openapi::readonly_document()).expect("readonly document"),
    ] {
        for (method, path, class) in ROUTE_CLASSES {
            let prefixes: &[&str] = match class {
                RouteClass::Group => &["/music", "/podcast"],
                RouteClass::MusicPath => &["/music"],
                RouteClass::Node | RouteClass::Operator => continue,
            };
            for prefix in prefixes {
                let group_path = path.replacen("/v1", &format!("{prefix}/v1"), 1);
                assert!(
                    document["paths"][&group_path]
                        .get(method.to_ascii_lowercase())
                        .is_some(),
                    "ADR 0110 §6.7 or ADR 0115 §4: {method} {group_path} is missing from the OpenAPI document"
                );
            }
            if *class == RouteClass::MusicPath {
                let podcast_path = path.replacen("/v1", "/podcast/v1", 1);
                assert!(
                    document["paths"][&podcast_path]
                        .get(method.to_ascii_lowercase())
                        .is_none(),
                    "ADR 0115 §4: {method} {podcast_path} must not appear in the OpenAPI document"
                );
            }
        }
    }
}
