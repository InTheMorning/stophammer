mod common;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, RwLock};

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use stophammer::api::{AppState, PushQueue, SseRegistry, build_router};
use stophammer::node_mediums::{NodeGroups, NodeMediums};
use stophammer::query::ListCopies;
use stophammer::verify::{ChainSpec, build_chain};
use stophammer_parser::medium_group::MediumGroup;
use tower::ServiceExt;

const TOKEN: &str = "adr0135-crawl-token";
const PERSON_CLEAN: &str = "13500000-0000-4000-8000-000000000001";
const PERSON_EXPLICIT: &str = "13500000-0000-4000-8000-000000000002";

struct Fixture {
    state: Arc<AppState>,
    router: Router,
}

impl Fixture {
    fn new() -> Self {
        let signer = Arc::new(common::temp_signer("test-adr0135"));
        let settings = NodeMediums::from_vars(&HashMap::from([
            ("NODE_MEDIUMS".into(), "music,podcast".into()),
            ("VERIFIER_CHAIN_PODCAST".into(), "content_hash".into()),
            ("VERIFIER_CHAIN_PUBLISHER".into(), "content_hash".into()),
        ]))
        .expect("group settings");
        let state = Arc::new(AppState {
            db: common::test_db_pool_memory(),
            node_pubkey_hex: signer.pubkey_hex().to_string(),
            signer,
            chain: Arc::new(build_chain(&ChainSpec { names: vec![] }, TOKEN.to_owned())),
            admin_token: "test-adr0135-admin-token".into(),
            sync_token: None,
            push_client: reqwest::Client::new(),
            push_subscribers: Arc::new(RwLock::new(HashMap::new())),
            push_queue: Arc::new(PushQueue::default()),
            sse_registry: Arc::new(SseRegistry::new()),
            skip_ssrf_validation: true,
            groups: Arc::new(NodeGroups::from_settings(&settings, TOKEN)),
            list_copies: ListCopies::new(std::time::Duration::ZERO),
        });
        let router = build_router(Arc::clone(&state));
        Self { state, router }
    }

    async fn request(&self, uri: &str, payload: Option<Value>) -> (StatusCode, Value) {
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(if payload.is_some() { "POST" } else { "GET" })
                    .uri(uri)
                    .header("Content-Type", "application/json")
                    .body(payload.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                    .expect("build request"),
            )
            .await
            .expect("send request");
        let status = response.status();
        let bytes = response.into_body().collect().await.expect("read body");
        (
            status,
            serde_json::from_slice(&bytes.to_bytes()).expect("read JSON"),
        )
    }

    async fn get(&self, uri: &str) -> Value {
        let (status, body) = self.request(uri, None).await;
        assert_eq!(status, 200, "{uri}: {body}");
        body["data"].clone()
    }

    async fn ingest(&self, guid: &str, medium: &str, extra: Value) {
        let url = format!("https://feeds.example/{guid}.xml");
        let mut feed = json!({
            "feed_guid": guid,
            "title": format!("Signal {guid}"),
            "raw_medium": medium,
            "author_name": "Shared Artist",
            "explicit": false,
            "image_url": image(guid),
        });
        for (key, value) in extra.as_object().expect("feed fields") {
            feed[key] = value.clone();
        }
        let payload = json!({
            "canonical_url": url,
            "source_url": url,
            "crawl_token": TOKEN,
            "http_status": 200,
            "content_hash": format!("hash-{guid}"),
            "feed_data": feed,
        });
        let (status, body) = self.request("/ingest/feed", Some(payload)).await;
        assert!(
            status.is_success() && body["accepted"] == true,
            "{guid}: {body}"
        );
    }

    fn rebuild(&self) {
        let conn = self.state.db.reader().expect("reader");
        self.state
            .list_copies
            .refresh_stale(&conn, MediumGroup::Music)
            .expect("build copies");
    }
}

fn image(guid: &str) -> String {
    format!("https://images.example/{guid}.jpg")
}

fn track(guid: &str, explicit: bool) -> Value {
    json!({
        "track_guid": guid,
        "title": format!("Signal {guid}"),
        "pub_date": 1000,
        "explicit": explicit,
        "author_name": "Track Artist",
    })
}

fn remote(position: usize, feed: &str, medium: &str, item: Option<&str>) -> Value {
    json!({
        "position": position,
        "remote_feed_guid": feed,
        "remote_feed_url": format!("https://feeds.example/{feed}.xml"),
        "item_guid": item,
        "medium": medium,
        "publisher_reference": medium == "publisher",
    })
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().expect("rows")
}

fn row<'a>(data: &'a Value, key: &str, id: &str) -> &'a Value {
    rows(data)
        .iter()
        .find(|row| row[key] == id)
        .unwrap_or_else(|| panic!("missing {key} {id}: {data}"))
}

async fn add_releases(fixture: &Fixture) {
    for (guid, artist, explicit) in [
        ("a", "Shared Artist", false),
        ("b", "Second Artist", false),
        ("c", "Third Artist", false),
        ("d", "Fourth Artist", false),
        ("x", "Shared Artist", true),
        ("y", "Explicit Artist", true),
    ] {
        fixture
            .ingest(
                guid,
                "music",
                json!({
                    "author_name": artist,
                    "explicit": explicit,
                    "persons": [
                        {"position": 0, "name": "Clean Person", "feed_guid": PERSON_CLEAN},
                        {"position": 1, "name": "Explicit Person", "feed_guid": PERSON_EXPLICIT},
                    ],
                    "tracks": [track("shared-song", false), track("marked-song", true)],
                    "live_items": [{
                        "live_item_guid": "broadcast",
                        "title": "Broadcast",
                        "status": "live",
                        "start_at": 1000,
                        "end_at": 2000,
                        "explicit": false,
                    }],
                }),
            )
            .await;
    }
}

#[tokio::test]
async fn track_flags_inherit_from_the_feed_without_changing_the_stored_flags() {
    let fixture = Fixture::new();
    add_releases(&fixture).await;
    for (feed_guid, track_guid, inherited, declared) in [
        ("x", "shared-song", true, false),
        ("a", "marked-song", true, true),
        ("a", "shared-song", false, false),
    ] {
        let track = fixture
            .get(&format!("/v1/feeds/{feed_guid}/tracks/{track_guid}"))
            .await;
        assert_eq!(track["explicit"], inherited, "{track}");
        assert_eq!(track["declared_explicit"], declared, "{track}");
    }
    for (feed_guid, explicit) in [("a", false), ("x", true)] {
        let feed = fixture
            .get(&format!("/v1/feeds/{feed_guid}?include=tracks"))
            .await;
        assert_eq!(feed["explicit"], explicit, "{feed}");
        assert_eq!(feed["declared_explicit"], explicit, "{feed}");
        assert_eq!(
            row(&feed["tracks"], "track_guid", "shared-song")["explicit"],
            explicit
        );
        assert_eq!(
            row(&feed["tracks"], "track_guid", "marked-song")["explicit"],
            true
        );
        assert_eq!(feed["live_items"][0]["explicit"], explicit);
    }
    let live = fixture.get("/v1/live-items?view=all").await;
    assert_eq!(row(&live, "feed_guid", "x")["explicit"], true);
    assert_eq!(row(&live, "feed_guid", "a")["explicit"], false);

    let tracks = fixture
        .get("/v1/tracks?artist=Track+Artist&title=ignored")
        .await;
    let flags: BTreeMap<_, _> = rows(&tracks)
        .iter()
        .map(|track| {
            (
                (
                    track["feed_guid"].as_str().unwrap(),
                    track["track_guid"].as_str().unwrap(),
                ),
                &track["explicit"],
            )
        })
        .collect();
    assert_eq!(flags.len(), 12);
    assert_eq!(flags[&("x", "shared-song")], true);
    assert_eq!(flags[&("a", "shared-song")], false);
}

#[tokio::test]
async fn remote_flags_use_the_named_record_and_its_group() {
    let fixture = Fixture::new();
    add_releases(&fixture).await;
    fixture
        .ingest("other-group", "podcast", json!({"explicit": true}))
        .await;
    fixture
        .ingest(
            "playlist",
            "musicL",
            json!({
                "remote_items": [
                    remote(0, "a", "music", Some("marked-song")),
                    remote(1, "a", "music", Some("shared-song")),
                    remote(2, "x", "music", Some("shared-song")),
                    remote(3, "x", "music", Some("missing")),
                    remote(4, "x", "music", None),
                    remote(5, "a", "music", None),
                    remote(6, "missing", "music", None),
                    remote(7, "other-group", "podcast", None),
                ],
            }),
        )
        .await;
    fixture
        .ingest(
            "unlinked-release",
            "music",
            json!({
                "remote_items": [remote(0, "missing-publisher", "publisher", None)]
            }),
        )
        .await;
    let unlinked = fixture
        .get("/v1/feeds/unlinked-release?include=publisher")
        .await;
    let link = row(
        &unlinked["publisher"],
        "remote_feed_guid",
        "missing-publisher",
    );
    assert_eq!(link.get("remote_explicit"), Some(&Value::Null));
    let playlist = fixture.get("/v1/feeds/playlist?include=remote_items").await;
    let flags: Vec<_> = rows(&playlist["remote_items"])
        .iter()
        .map(|item| item.get("remote_explicit").expect("remote flag").as_bool())
        .collect();
    assert_eq!(
        flags,
        [
            Some(true),
            Some(false),
            Some(true),
            None,
            Some(true),
            Some(false),
            None,
            None
        ]
    );
}

#[tokio::test]
async fn search_rows_give_the_effective_flags_for_each_type() {
    let fixture = Fixture::new();
    add_releases(&fixture).await;
    for (publisher, explicit) in [("pub-clean", false), ("pub-explicit", true)] {
        let release = format!("release-{publisher}");
        fixture
            .ingest(
                &release,
                "music",
                json!({
                    "remote_items": [remote(0, publisher, "publisher", None)]
                }),
            )
            .await;
        fixture
            .ingest(
                publisher,
                "publisher",
                json!({
                    "explicit": explicit,
                    "remote_items": [remote(0, &release, "music", None)]
                }),
            )
            .await;
    }
    for (person, explicit) in [(PERSON_CLEAN, false), (PERSON_EXPLICIT, true)] {
        fixture
            .ingest(person, "person", json!({"explicit": explicit}))
            .await;
    }
    for (kind, clean, explicit) in [
        ("feed", "a", "x"),
        ("track", "shared-song", "marked-song"),
        ("publisher", "pub-clean", "pub-explicit"),
        ("person", PERSON_CLEAN, PERSON_EXPLICIT),
    ] {
        let uri = format!("/v1/search?type={kind}&q=Signal&limit=100");
        let data = fixture.get(&uri).await;
        for (id, expected) in [(clean, false), (explicit, true)] {
            let hit = rows(&data)
                .iter()
                .find(|hit| hit["entity_id"] == id && (kind != "track" || hit["feed_guid"] == "a"))
                .expect("search hit");
            assert_eq!(hit["explicit"], expected, "{hit}");
        }
        let filtered = fixture.get(&format!("{uri}&not_explicit=true")).await;
        assert!(!rows(&filtered).is_empty());
        assert!(rows(&filtered).iter().all(|hit| hit["explicit"] == false));
    }
    for route in ["feeds/recent", "feeds/by-name"] {
        let people = fixture
            .get(&format!("/v1/{route}?medium=person&not_explicit=true"))
            .await;
        assert_eq!(rows(&people).len(), 1, "{people}");
        assert_eq!(people[0]["feed_guid"], PERSON_CLEAN);
        let all = fixture
            .get(&format!("/v1/{route}?medium=all&not_explicit=true"))
            .await;
        assert!(
            rows(&all)
                .iter()
                .any(|row| row["feed_guid"] == PERSON_CLEAN)
        );
        assert!(rows(&all).iter().all(|row| row["explicit"] == false));
        let (status, body) = fixture
            .request(&format!("/v1/{route}?medium=all&title=x"), None)
            .await;
        assert_eq!(status, 400);
        assert_eq!(body["code"], "unsupported_filter");
    }
}

#[tokio::test]
async fn a_search_hit_with_no_record_gives_a_null_flag() {
    let fixture = Fixture::new();
    fixture.ingest("gone", "music", json!({})).await;
    {
        let conn = fixture.state.db.reader().expect("reader");
        conn.execute("DELETE FROM feeds WHERE feed_guid = 'gone'", [])
            .expect("remove the record");
    }
    let data = fixture.get("/v1/search?type=feed&q=Signal").await;
    let hit = row(&data, "entity_id", "gone");
    assert_eq!(hit.get("explicit"), Some(&Value::Null));
}

#[tokio::test]
async fn cover_images_skip_explicit_releases_with_and_without_the_filter() {
    let fixture = Fixture::new();
    add_releases(&fixture).await;
    for (release, explicit) in [("linked-clean", false), ("linked-explicit", true)] {
        fixture
            .ingest(
                release,
                "music",
                json!({
                    "author_name": "Linked Artist",
                    "explicit": explicit,
                    "remote_items": [remote(0, "publisher", "publisher", None)],
                    "tracks": [track("linked-song", false)],
                }),
            )
            .await;
    }
    fixture
        .ingest(
            "publisher",
            "publisher",
            json!({
                "remote_items": [
                    remote(0, "linked-explicit", "music", None),
                    remote(1, "linked-clean", "music", None),
                ]
            }),
        )
        .await;
    fixture.rebuild();
    let publisher = fixture.get("/v1/feeds/publisher?include=publisher").await;
    let links = &publisher["publisher"];
    assert_eq!(
        row(links, "remote_feed_guid", "linked-explicit")["remote_explicit"],
        true
    );
    assert_eq!(
        row(links, "remote_feed_guid", "linked-clean")["remote_explicit"],
        false
    );

    for filter in ["", "&not_explicit=true"] {
        let publishers = fixture
            .get(&format!(
                "/v1/search?type=publisher&q=Signal&include=link_facts{filter}"
            ))
            .await;
        assert_eq!(
            publishers[0]["cover_image_urls"],
            json!([image("linked-clean")])
        );
        let artists = fixture
            .get(&format!("/v1/artist-names?include=link_facts{filter}"))
            .await;
        let shared = row(&artists, "key", "shared artist");
        assert_eq!(shared["cover_image_urls"], json!([image("a")]));
        assert_eq!(
            shared["release_count"],
            if filter.is_empty() { 2 } else { 1 }
        );
        assert_eq!(
            row(&artists, "feed_guid", "publisher")["cover_image_urls"],
            json!([image("linked-clean")])
        );
    }
}

#[tokio::test]
async fn filtering_fills_pages_and_keeps_each_expected_row_once() {
    const CLEAN_FEEDS: [&str; 4] = ["a", "b", "c", "d"];
    let fixture = Fixture::new();
    add_releases(&fixture).await;
    fixture.rebuild();
    fixture
        .state
        .db
        .reader()
        .expect("reader")
        .execute("UPDATE tracks SET created_at = 1000", [])
        .expect("give tracks the same time");
    for (path, key, expected) in [
        (
            "search?q=Signal&type=feed&sort=relevance",
            "entity_id",
            CLEAN_FEEDS,
        ),
        (
            "search?q=Signal&type=track&sort=name",
            "feed_guid",
            CLEAN_FEEDS,
        ),
        (
            "search?q=Signal&type=track&sort=date",
            "feed_guid",
            CLEAN_FEEDS,
        ),
        (
            "search?q=Signal&type=feed&sort=name&reverse=true",
            "entity_id",
            CLEAN_FEEDS,
        ),
        (
            "search?q=Signal&type=track&sort=date&reverse=true",
            "feed_guid",
            CLEAN_FEEDS,
        ),
        ("feeds/recent?medium=music", "feed_guid", CLEAN_FEEDS),
        ("feeds/by-name?medium=music", "feed_guid", CLEAN_FEEDS),
        ("tracks?artist=Track+Artist", "feed_guid", CLEAN_FEEDS),
        ("recent-tracks?max_per_release=1", "feed_guid", CLEAN_FEEDS),
        ("live-items?view=all", "feed_guid", ["a", "b", "c", "d"]),
        (
            "artist-names?sort=date",
            "key",
            [
                "shared artist",
                "second artist",
                "third artist",
                "fourth artist",
            ],
        ),
    ] {
        let uri = format!("/v1/{path}&limit=2&not_explicit=true");
        let mut next = uri.clone();
        let mut seen = BTreeSet::new();
        for has_more in [true, false] {
            let (status, body) = fixture.request(&next, None).await;
            assert_eq!(status, 200, "{next}: {body}");
            assert_eq!(rows(&body["data"]).len(), 2, "{next}: {body}");
            assert_eq!(body["pagination"]["has_more"], has_more, "{body}");
            for item in rows(&body["data"]) {
                if key == "key" {
                    assert_eq!(item["release_count"], 1);
                } else {
                    assert_eq!(item["explicit"], false, "{item}");
                }
                assert!(
                    seen.insert(item[key].as_str().unwrap().to_owned()),
                    "{next}: {item}"
                );
            }
            if has_more {
                next = format!(
                    "{uri}&cursor={}",
                    body["pagination"]["cursor"].as_str().expect("cursor")
                );
            } else {
                assert_eq!(body["pagination"]["cursor"], Value::Null);
            }
        }
        assert_eq!(
            seen,
            expected.into_iter().map(str::to_owned).collect(),
            "{uri}"
        );
    }
}

#[tokio::test]
async fn filter_validation_and_capabilities_agree() {
    let fixture = Fixture::new();
    for route in [
        "search?q=Signal",
        "feeds/recent?medium=all",
        "tracks?artist=Artist",
    ] {
        for value in ["false", "1", "", "true&not_explicit=true"] {
            let (status, body) = fixture
                .request(&format!("/v1/{route}&not_explicit={value}"), None)
                .await;
            assert_eq!(status, 400, "{route}: {body}");
            assert_eq!(body["code"], "invalid_filter");
            assert_eq!(body["filter"], "not_explicit");
        }
    }
    let (status, body) = fixture.request("/v1/search?not_explicit=true", None).await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "missing_positive_term");
    let exclusions = ["not_q=absent"; 10].join("&");
    let (status, body) = fixture
        .request(&format!("/v1/search?{exclusions}&not_explicit=true"), None)
        .await;
    assert_eq!(status, 200, "{body}");

    let (status, caps) = fixture.request("/v1/node/capabilities", None).await;
    assert_eq!(status, 200);
    for kind in ["feed", "track", "publisher", "person"] {
        assert!(rows(&caps["search_filters"][kind]).contains(&json!("not_explicit")));
    }
    let lists = caps["list_filters"].as_object().expect("list filters");
    for row_types in lists.values() {
        for fields in row_types.as_object().expect("row types").values() {
            assert!(rows(fields).contains(&json!("not_explicit")));
        }
    }
    assert_eq!(lists["tracks"], json!({"track": ["not_explicit"]}));
}

#[tokio::test]
async fn publisher_rows_of_lists_give_the_flag_of_the_publisher_feed() {
    let fixture = Fixture::new();
    for (publisher, explicit) in [("pub-clean", false), ("pub-explicit", true)] {
        let confirmed = format!("confirmed-{publisher}");
        let unconfirmed = format!("unconfirmed-{publisher}");
        for playlist in [&confirmed, &unconfirmed] {
            fixture
                .ingest(
                    playlist,
                    "musicL",
                    json!({"remote_items": [remote(0, publisher, "publisher", None)]}),
                )
                .await;
        }
        fixture
            .ingest(
                publisher,
                "publisher",
                json!({
                    "explicit": explicit,
                    "remote_items": [remote(0, &confirmed, "musicL", None)],
                }),
            )
            .await;
    }
    fixture
        .ingest(
            "no-publisher-feed",
            "musicL",
            json!({"remote_items": [remote(0, "missing", "publisher", None)]}),
        )
        .await;
    fixture.ingest("release", "music", json!({})).await;
    fixture.rebuild();

    for route in ["feeds/recent", "feeds/by-name"] {
        let playlists = fixture.get(&format!("/v1/{route}?medium=musicL")).await;
        for (publisher, explicit) in [("pub-clean", false), ("pub-explicit", true)] {
            for state in ["confirmed", "unconfirmed"] {
                let playlist = row(&playlists, "feed_guid", &format!("{state}-{publisher}"));
                let named = &playlist[format!("{state}_publisher")];
                assert_eq!(named["feed_guid"], publisher, "{playlist}");
                assert_eq!(named["explicit"], explicit, "{playlist}");
            }
        }
        let playlist = row(&playlists, "feed_guid", "no-publisher-feed");
        assert_eq!(
            playlist["unconfirmed_publisher"].get("explicit"),
            Some(&Value::Null)
        );
    }

    for include in ["", "?include=link_facts"] {
        let artists = fixture.get(&format!("/v1/artist-names{include}")).await;
        assert_eq!(row(&artists, "key", "pub-clean")["explicit"], false);
        assert_eq!(row(&artists, "key", "pub-explicit")["explicit"], true);
        let name = row(&artists, "kind", "name");
        assert_eq!(name.get("explicit"), Some(&Value::Null));
    }
}
