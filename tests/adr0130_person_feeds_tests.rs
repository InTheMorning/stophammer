//! ADR 0130: person feeds keep credit links.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Once, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use rusqlite::params;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0130-crawl-token";
const ADMIN: &str = "test-adr0064-admin-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    static HOSTS: Once = Once::new();
    HOSTS.call_once(|| {
        stophammer::live::set_confirming_relay_hosts(vec!["confirm.example.com".into()]);
    });
    let signer = Arc::new(common::temp_signer("test-adr0130-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, TOKEN.to_string());
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: ADMIN.into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(stophammer::api::SseRegistry::new()),
        skip_ssrf_validation: true,
        groups: Arc::default(),
        list_copies: stophammer::query::ListCopies::default(),
    })
}

async fn send(
    st: &Arc<stophammer::api::AppState>,
    method: &str,
    uri: &str,
    body: Option<&Value>,
) -> (http::StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("X-Admin-Token", ADMIN);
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
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

/// Ingests one version of a feed
async fn ingest(
    st: &Arc<stophammer::api::AppState>,
    guid: &str,
    url: &str,
    extra: &Value,
    version: u32,
) {
    let mut feed_data = json!({
        "feed_guid": guid,
        "title": format!("Feed {guid}"),
        "raw_medium": "music",
        "explicit": false,
        "author_name": "Some Artist",
    });
    for (key, value) in extra.as_object().expect("extra is an object") {
        feed_data[key] = value.clone();
    }
    let payload = json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": format!("hash-{guid}-{version}"),
        "feed_data": feed_data,
    });
    let (status, body) = send(st, "POST", "/ingest/feed", Some(&payload)).await;
    assert!(
        status.is_success() && body["accepted"] == true,
        "ADR 0130: accept ingest of {guid}, got {status}: {body}"
    );
}

const WORK: &str = "13000000-0000-4000-8000-000000000001";
const PERSON: &str = "13000000-0000-4000-8000-000000000002";
const OTHER: &str = "13000000-0000-4000-8000-000000000003";
const PUBLISHER: &str = "13000000-0000-4000-8000-000000000004";

fn setup() -> Arc<stophammer::api::AppState> {
    state(Arc::new(Mutex::new(common::test_db())))
}

fn credit(target: Option<&str>, role: Option<&str>) -> Value {
    json!({"position":0,"name":"Person Example","role":role,"feed_guid":target})
}

fn listing(work: &str, item: Option<&str>, role: Option<&str>, position: i64) -> Value {
    json!({"position":position,"remote_feed_guid":work,"item_guid":item,"role":role,"group_name":"music","medium":"music"})
}

fn track(guid: &str, people: &Value) -> Value {
    json!({"track_guid":guid,"title":guid,"enclosure_url":format!("https://example.com/{guid}.mp3"),"enclosure_type":"audio/mpeg","explicit":false,"persons":people})
}

async fn work(st: &Arc<stophammer::api::AppState>, people: Value, tracks: Value) {
    ingest(
        st,
        WORK,
        "https://example.com/work.xml",
        &json!({"persons":people,"tracks":tracks}),
        1,
    )
    .await;
}

async fn person(st: &Arc<stophammer::api::AppState>, rows: Value) {
    ingest(
        st,
        PERSON,
        "https://example.com/person.xml",
        &json!({"raw_medium":"person","title":"Person Example","remote_items":rows}),
        1,
    )
    .await;
}

async fn read(st: &Arc<stophammer::api::AppState>, uri: &str) -> Value {
    let (status, body) = send(st, "GET", uri, None).await;
    assert_eq!(status, http::StatusCode::OK, "{uri}: {body}");
    body
}

async fn contributors(st: &Arc<stophammer::api::AppState>) -> Value {
    read(st, &format!("/v1/feeds/{WORK}?include=source_contributors")).await["data"]["source_contributors"].clone()
}

#[tokio::test]
async fn admission_needs_a_held_work_or_a_publisher_credit() {
    let st = setup();
    let payload = json!({"source_url":"https://example.com/person.xml","canonical_url":"https://example.com/person.xml","crawl_token":TOKEN,"http_status":200,"content_hash":"unlisted","feed_data":{"feed_guid":PERSON,"title":"Person","explicit":false,"raw_medium":"person"}});
    let (status, body) = send(&st, "POST", "/ingest/feed", Some(&payload)).await;
    assert!(status.is_success());
    assert_eq!(body["accepted"], false);
    assert_eq!(body["reason"], "[person] person_not_named");
    work(&st, json!([credit(Some(PERSON), None)]), json!([])).await;
    person(&st, json!([])).await;
    let body = read(&st, &format!("/v1/feeds/{PERSON}?include=tracks")).await;
    assert!(body["data"]["tracks"].as_array().unwrap().is_empty());

    let st = setup();
    work(&st, json!([]), json!([])).await;
    {
        let conn = st.db.writer().lock().unwrap();
        conn.execute("INSERT INTO feed_remote_items_raw(feed_guid,position,medium,remote_feed_guid) VALUES (?1,0,'publisher',?2)", params![WORK,PUBLISHER]).unwrap();
    }
    ingest(
        &st,
        PUBLISHER,
        "https://example.com/publisher.xml",
        &json!({"raw_medium":"publisher","persons":[credit(Some(PERSON),None)]}),
        1,
    )
    .await;
    person(&st, json!([])).await;
    let body = read(&st, &format!("/v1/feeds/{PERSON}?include=credit_links")).await;
    assert!(
        body["data"]["credit_links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["work_feed_guid"] == PUBLISHER && row["half_a"].is_object()),
        "{body}"
    );
}

#[tokio::test]
async fn credit_states_preserve_role_agreement() {
    for (half_b_role, listed, target, state, agreement) in [
        (Some(" VocalS "), true, true, "confirmed", Some("agree")),
        (None, true, true, "role_from_release", Some("no_role")),
        (
            Some("guitar"),
            true,
            true,
            "role_from_release",
            Some("conflict"),
        ),
        (None, false, true, "claim", None),
        (None, false, false, "name", None),
    ] {
        let st = setup();
        work(
            &st,
            json!([credit(target.then_some(PERSON), Some("vocals"))]),
            json!([]),
        )
        .await;
        if target {
            person(
                &st,
                if listed {
                    json!([listing(WORK, None, half_b_role, 0)])
                } else {
                    json!([])
                },
            )
            .await;
        }
        let rows = contributors(&st).await;
        assert_eq!(rows[0]["link_state"], state);
        assert_eq!(rows[0]["role_agreement"], json!(agreement));
        if !target {
            for name in [
                "target_feed_guid",
                "target_feed_url",
                "target_resolution",
                "resolved_feed_guid",
                "target_medium",
                "half_b_scope",
            ] {
                assert!(rows[0][name].is_null(), "{name}");
            }
        }
    }
}

#[tokio::test]
async fn half_b_scope_matches_channel_and_item_credits() {
    for item_scope in [false, true] {
        let st = setup();
        let c = credit(Some(PERSON), Some("vocals"));
        work(
            &st,
            json!([c.clone()]),
            json!([
                track("song-one", &json!([c.clone()])),
                track("song-two", &json!([c]))
            ]),
        )
        .await;
        person(
            &st,
            json!([listing(
                WORK,
                item_scope.then_some("song-one"),
                Some("vocals"),
                0
            )]),
        )
        .await;
        let rows = contributors(&st).await;
        assert_eq!(
            rows[0]["link_state"],
            if item_scope { "claim" } else { "confirmed" }
        );
        for song in ["song-one", "song-two"] {
            let body = read(
                &st,
                &format!("/v1/feeds/{WORK}/tracks/{song}?include=source_contributors"),
            )
            .await;
            assert_eq!(
                body["data"]["source_contributors"][0]["link_state"],
                if !item_scope || song == "song-one" {
                    "confirmed"
                } else {
                    "claim"
                },
                "{body}"
            );
        }
    }
}

#[tokio::test]
async fn correct_url_resolves_an_incorrect_guid() {
    let st = setup();
    let mut c = credit(Some("incorrect-guid"), Some("vocals"));
    c["feed_url"] = json!("https://example.com/person.xml");
    work(&st, json!([c]), json!([])).await;
    person(&st, json!([listing(WORK, None, Some("vocals"), 0)])).await;
    let rows = contributors(&st).await;
    assert_eq!(rows[0]["target_resolution"], "feed_url");
    assert_eq!(rows[0]["resolved_feed_guid"], PERSON);
    assert_eq!(rows[0]["link_state"], "confirmed");
}

#[tokio::test]
async fn member_relation_is_on_both_entity_reads() {
    let st = setup();
    work(&st, json!([]), json!([])).await;
    {
        let conn = st.db.writer().lock().unwrap();
        conn.execute("INSERT INTO feed_remote_items_raw(feed_guid,position,medium,remote_feed_guid) VALUES (?1,0,'publisher',?2)", params![WORK,PUBLISHER]).unwrap();
    }
    ingest(
        &st,
        PUBLISHER,
        "https://example.com/publisher.xml",
        &json!({"raw_medium":" Publisher ","persons":[credit(Some(PERSON), None)],"remote_items":[listing(WORK,None,None,0)]}),
        1,
    )
    .await;
    let mut row = listing(PUBLISHER, None, None, 0);
    row["rel"] = json!("member");
    person(&st, json!([row])).await;
    for guid in [PUBLISHER, PERSON] {
        let body = read(&st, &format!("/v1/feeds/{guid}?include=credit_links")).await;
        let rows = body["data"]["credit_links"].as_array().unwrap();
        let pairs: Vec<_> = rows
            .iter()
            .filter(|row| row["work_feed_guid"] == PUBLISHER && row["entity_feed_guid"] == PERSON)
            .collect();
        assert_eq!(pairs.len(), 1, "{body}");
        let row = pairs[0];
        assert_eq!(row["work_feed_guid"], PUBLISHER);
        assert_eq!(row["entity_feed_guid"], PERSON);
        assert!(row["half_a"].is_object(), "{body}");
        assert!(row["half_b"].is_object(), "{body}");
        assert_eq!(row["half_b"]["rel"], "member");
        assert_eq!(row["rel"], "member");
        assert_eq!(row["link_state"], "role_from_release");
    }
}

#[tokio::test]
async fn person_value_block_does_not_change_work_routes() {
    let st = setup();
    let route = |address: &str| json!({"route_type":"lnaddress","address":address,"fee":false,"split":100,"value_type":"lightning","value_method":"keysend"});
    let mut explicit = track("explicit", &json!([]));
    explicit["payment_routes"] = json!([route("track@example.com")]);
    ingest(
        &st,
        WORK,
        "https://example.com/work.xml",
        &json!({"persons":[credit(Some(PERSON), None)],"feed_payment_routes":[route("work@example.com")],"tracks":[explicit,track("inherited", &json!([]))]}),
        1,
    )
    .await;
    let paths = [
        format!("/v1/feeds/{WORK}?include=payment_routes"),
        format!("/v1/feeds/{WORK}/tracks/explicit?include=payment_routes"),
        format!("/v1/feeds/{WORK}/tracks/inherited?include=payment_routes"),
    ];
    let mut before = Vec::new();
    for (path, address) in
        paths
            .iter()
            .zip(["work@example.com", "track@example.com", "work@example.com"])
    {
        let body = read(&st, path).await;
        let routes = body["data"]["payment_routes"].clone();
        assert_eq!(routes.as_array().unwrap().len(), 1, "{body}");
        assert_eq!(routes[0]["address"], address, "{body}");
        before.push(routes);
    }
    ingest(
        &st,
        PERSON,
        "https://example.com/person.xml",
        &json!({"raw_medium":"person","feed_payment_routes":[route("person@example.com")]}),
        1,
    )
    .await;
    let body = read(&st, &format!("/v1/feeds/{PERSON}?include=payment_routes")).await;
    assert_eq!(
        body["data"]["payment_routes"][0]["address"],
        "person@example.com"
    );
    for (path, expected) in paths.iter().zip(before) {
        let after = read(&st, path).await;
        assert_eq!(after["data"]["payment_routes"], expected, "{path}");
        assert!(
            after["data"]["payment_routes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|route| route["address"] != "person@example.com")
        );
    }
}

#[tokio::test]
async fn work_read_includes_both_halves_and_listing_only() {
    let st = setup();
    work(
        &st,
        json!([credit(Some(PERSON), Some("vocals"))]),
        json!([]),
    )
    .await;
    person(&st, json!([listing(WORK, None, Some("vocals"), 0)])).await;
    ingest(
        &st,
        WORK,
        "https://example.com/work.xml",
        &json!({"persons":[credit(Some(PERSON),Some("vocals")),credit(Some(OTHER),None)]}),
        2,
    )
    .await;
    ingest(
        &st,
        OTHER,
        "https://example.com/other.xml",
        &json!({"raw_medium":"person","remote_items":[listing(WORK,None,None,0)]}),
        1,
    )
    .await;
    ingest(
        &st,
        WORK,
        "https://example.com/work.xml",
        &json!({"persons":[credit(Some(PERSON),Some("vocals"))]}),
        3,
    )
    .await;
    let body = read(&st, &format!("/v1/feeds/{WORK}?include=credit_links")).await;
    let rows = body["data"]["credit_links"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{body}");
    assert!(
        rows.iter()
            .any(|r| r["entity_feed_guid"] == PERSON && r["link_state"] == "confirmed")
    );
    assert!(rows.iter().any(|r| r["entity_feed_guid"] == OTHER
        && r["link_state"] == "claim"
        && r["half_a"].is_null()));
}

#[tokio::test]
async fn person_search_filters_and_link_facts() {
    let st = setup();
    work(
        &st,
        json!([credit(Some(PERSON), Some("vocals"))]),
        json!([]),
    )
    .await;
    ingest(&st, OTHER, "https://example.com/other.xml", &json!({}), 1).await;
    ingest(&st,PERSON,"https://example.com/person.xml",&json!({"raw_medium":"person","title":"Person Example","entity_ids":[{"position":0,"scheme":"nostr_npub","value":"npub1example"}],"links":[{"position":0,"link_type":"website","url":"https://example.com/artist"}],"remote_items":[listing(WORK,None,Some("vocals"),0),listing(OTHER,None,None,1)]}),1).await;
    for filter in [
        "npub=npub1example",
        "website=http%3A%2F%2Fexample.com%2Fartist%2F",
        "q=Example",
        "q=Example&npub=npub1example",
    ] {
        let body = read(
            &st,
            &format!("/v1/search?type=person&{filter}&include=link_facts"),
        )
        .await;
        let rows = body["data"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{body}");
        assert_eq!(rows[0]["entity_type"], "person");
        assert_eq!(rows[0]["npubs"], json!(["npub1example"]));
        assert_eq!(rows[0]["websites"], json!(["https://example.com/artist"]));
        assert_eq!(rows[0]["two_way_link_count"], 1);
        assert_eq!(rows[0]["one_way_link_count"], 1);
    }
    for filter in ["npub=absent", "website=https%3A%2F%2Fabsent.example"] {
        let body = read(&st, &format!("/v1/search?type=person&{filter}")).await;
        assert!(body["data"].as_array().unwrap().is_empty());
    }
    let body = read(&st, "/v1/node/capabilities").await;
    assert!(body.to_string().contains("person_feeds"));
}

#[tokio::test]
async fn best_half_b_agreement_precedes_scope_and_scope_breaks_ties() {
    let st = setup();
    work(
        &st,
        json!([credit(Some(PERSON), Some("vocals"))]),
        json!([track(
            "song-one",
            &json!([credit(Some(PERSON), Some("vocals"))])
        )]),
    )
    .await;
    for (version, rows, agreement, scope) in [
        (
            1,
            json!([
                listing(WORK, Some("song-one"), Some("guitar"), 0),
                listing(WORK, None, Some("vocals"), 1)
            ]),
            "agree",
            "feed",
        ),
        (
            2,
            json!([
                listing(WORK, None, Some("guitar"), 0),
                listing(WORK, None, None, 1)
            ]),
            "no_role",
            "feed",
        ),
        (
            3,
            json!([
                listing(WORK, None, Some("vocals"), 0),
                listing(WORK, Some("song-one"), Some("vocals"), 1)
            ]),
            "agree",
            "item",
        ),
    ] {
        ingest(
            &st,
            PERSON,
            "https://example.com/person.xml",
            &json!({"raw_medium":"person","remote_items":rows}),
            version,
        )
        .await;
        let body = read(
            &st,
            &format!("/v1/feeds/{WORK}/tracks/song-one?include=source_contributors"),
        )
        .await;
        let c = &body["data"]["source_contributors"][0];
        assert_eq!(c["role_agreement"], agreement, "{body}");
        assert_eq!(c["half_b_scope"], scope, "{body}");
        let links = read(&st, &format!("/v1/feeds/{WORK}?include=credit_links")).await;
        assert_eq!(
            links["data"]["credit_links"].as_array().unwrap().len(),
            2,
            "{links}"
        );
    }
    let body = read(&st, "/v1/search?type=person&q=Feed&include=link_facts").await;
    assert_eq!(body["data"][0]["two_way_link_count"], 2, "{body}");
    assert_eq!(body["data"][0]["one_way_link_count"], 0, "{body}");
}

#[test]
fn openapi_has_person_credit_fields() {
    let doc = serde_json::to_value(stophammer::openapi::primary_document()).unwrap();
    for field in [
        "target_feed_guid",
        "target_feed_url",
        "target_resolution",
        "resolved_feed_guid",
        "target_medium",
        "role_agreement",
        "half_b_scope",
        "link_state",
    ] {
        assert!(
            doc["components"]["schemas"]["SourceContributorClaimResponse"]["properties"]
                .get(field)
                .is_some(),
            "{field}"
        );
    }
    assert!(
        doc["components"]["schemas"]["FeedResponse"]["properties"]
            .get("credit_links")
            .is_some()
    );
}

#[tokio::test]
async fn person_container_uses_payment_verifier_and_replays_its_fields() {
    let mut st = setup();
    let vars = HashMap::from([(
        "VERIFIER_CHAIN_PUBLISHER".into(),
        "feed_guid,v4v_payment".into(),
    )]);
    let settings = stophammer::node_mediums::NodeMediums::from_vars(&vars).unwrap();
    Arc::get_mut(&mut st).unwrap().groups = Arc::new(
        stophammer::node_mediums::NodeGroups::from_settings(&settings, TOKEN),
    );
    work(
        &st,
        json!([credit(Some(PERSON), Some("vocals"))]),
        json!([track("inherited", &json!([]))]),
    )
    .await;
    ingest(&st,PERSON,"https://example.com/person.xml",&json!({"raw_medium":" Person ","remote_items":[listing(WORK,Some("inherited"),Some("vocals"),0)],"tracks":[track("ignored",&json!([]))]}),1).await;
    let body = read(&st, &format!("/v1/feeds/{PERSON}?include=tracks")).await;
    assert!(body["data"]["tracks"].as_array().unwrap().is_empty());
    let links = read(&st, &format!("/v1/feeds/{PERSON}?include=credit_links")).await;
    assert!(
        links["data"]["credit_links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["item_guid"] == "inherited" && row["link_state"] == "confirmed"),
        "{links}"
    );
    let primary = read(
        &st,
        &format!("/v1/feeds/{WORK}/tracks/inherited?include=source_contributors"),
    )
    .await;
    assert_eq!(
        primary["data"]["source_contributors"][0]["link_state"],
        "confirmed"
    );
    let events = {
        let conn = st.db.reader().unwrap();
        stophammer::db::get_events_since(&conn, 0, 1000).unwrap()
    };
    let replica = setup();
    for event in events {
        stophammer::apply::apply_single_event(&replica.db, &event).unwrap();
    }
    let replay = read(
        &replica,
        &format!("/v1/feeds/{WORK}/tracks/inherited?include=source_contributors"),
    )
    .await;
    assert_eq!(
        primary["data"]["source_contributors"],
        replay["data"]["source_contributors"]
    );
    let remote = read(
        &replica,
        &format!("/v1/feeds/{PERSON}?include=remote_items"),
    )
    .await;
    assert_eq!(remote["data"]["remote_items"][0]["role"], "vocals");
    assert_eq!(remote["data"]["remote_items"][0]["group_name"], "music");
}

#[tokio::test]
async fn person_read_uses_the_group_of_the_credit() {
    let mut st = setup();
    let vars = HashMap::from([
        ("NODE_MEDIUMS".into(), "music,podcast".into()),
        ("VERIFIER_CHAIN_PODCAST".into(), "feed_guid".into()),
    ]);
    let settings = stophammer::node_mediums::NodeMediums::from_vars(&vars).unwrap();
    Arc::get_mut(&mut st).unwrap().groups = Arc::new(
        stophammer::node_mediums::NodeGroups::from_settings(&settings, TOKEN),
    );
    ingest(
        &st,
        WORK,
        "https://example.com/work.xml",
        &json!({"raw_medium":"podcast","persons":[credit(Some(PERSON),Some("vocals"))]}),
        1,
    )
    .await;
    person(&st, json!([listing(WORK, None, Some("vocals"), 0)])).await;
    let body = read(
        &st,
        &format!("/podcast/v1/feeds/{PERSON}?include=credit_links"),
    )
    .await;
    assert_eq!(body["data"]["credit_links"][0]["link_state"], "confirmed");
    let body = read(&st, "/podcast/v1/search?type=person&q=Example").await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    let body = read(&st, "/v1/search?type=person&q=Example").await;
    assert!(body["data"].as_array().unwrap().is_empty());
    let (status, _) = send(&st, "GET", &format!("/v1/feeds/{PERSON}"), None).await;
    assert_eq!(status, http::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn retirement_removes_person_search_rows_and_keeps_raw_credits() {
    let st = setup();
    work(
        &st,
        json!([credit(Some(PERSON), Some("vocals"))]),
        json!([]),
    )
    .await;
    person(&st, json!([listing(WORK, None, Some("vocals"), 0)])).await;
    {
        let mut conn = st.db.writer().lock().unwrap();
        let rowid = stophammer::search::rowid_for("person", PERSON);
        let before: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM search_entities WHERE rowid=?1",
                [rowid],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(before, 1);
        stophammer::db::delete_feed(&mut conn, PERSON).unwrap();
        for table in ["search_entities", "search_index"] {
            let remaining: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE rowid=?1"),
                    [rowid],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(remaining, 0, "{table}");
        }
    }
    let rows = contributors(&st).await;
    assert_eq!(rows[0]["target_feed_guid"], PERSON);
    assert_eq!(rows[0]["target_resolution"], "unresolved");
    assert_eq!(rows[0]["link_state"], "claim");
}

#[tokio::test]
async fn person_websites_keep_safe_source_values_and_omit_other_schemes() {
    let st = setup();
    work(&st, json!([credit(Some(PERSON), None)]), json!([])).await;
    let urls = [
        "https://artist.example/profile",
        "artist.example/profile",
        "javascript:alert(1)",
        "data:text/plain,example",
    ];
    let links: Vec<_> = urls
        .iter()
        .enumerate()
        .map(|(position, url)| json!({"position":position,"link_type":"website","url":url}))
        .collect();
    ingest(
        &st,
        PERSON,
        "https://example.com/person.xml",
        &json!({"raw_medium":"person","links":links}),
        1,
    )
    .await;
    let body = read(&st, "/v1/search?type=person&q=Feed").await;
    assert_eq!(
        body["data"][0]["websites"],
        json!([urls[0], urls[1]]),
        "{body}"
    );
    let conn = st.db.reader().unwrap();
    let stored = stophammer::db::get_source_entity_links_for_entity(&conn, "feed", PERSON).unwrap();
    for url in &urls[2..] {
        assert!(stored.iter().any(|link| link.url == *url));
    }
}

#[tokio::test]
async fn naming_url_keeps_person_readable_when_guid_resolves_to_another_feed() {
    for observed_url in [false, true] {
        let st = setup();
        ingest(&st, OTHER, "https://example.com/other.xml", &json!({}), 1).await;
        let mut c = credit(Some(OTHER), Some("vocals"));
        c["feed_url"] = json!("https://example.com/person.xml");
        work(&st, json!([c]), json!([])).await;
        person(&st, json!([])).await;
        if observed_url {
            let conn = st.db.writer().lock().unwrap();
            conn.execute("UPDATE feeds SET feed_url = 'https://example.com/new-person.xml' WHERE feed_guid = ?1", [PERSON]).unwrap();
        }
        let body = read(&st, &format!("/v1/feeds/{PERSON}")).await;
        assert_eq!(body["data"]["feed_guid"], PERSON);
        let body = read(&st, "/v1/search?type=person&q=Example").await;
        assert_eq!(body["data"].as_array().unwrap().len(), 1, "{body}");
        assert_eq!(body["data"][0]["entity_id"], PERSON);
        let rows = contributors(&st).await;
        assert_eq!(rows[0]["target_resolution"], "guid");
        assert_eq!(rows[0]["resolved_feed_guid"], OTHER);
    }
}

#[tokio::test]
async fn hidden_episode_credits_and_listings_do_not_change_person_links() {
    let mut st = setup();
    let settings = stophammer::node_mediums::NodeMediums::from_vars(&HashMap::from([
        ("NODE_MEDIUMS".into(), "music,podcast".into()),
        ("VERIFIER_CHAIN_PODCAST".into(), "feed_guid".into()),
    ]))
    .unwrap();
    Arc::get_mut(&mut st).unwrap().groups = Arc::new(
        stophammer::node_mediums::NodeGroups::from_settings(&settings, TOKEN),
    );
    let c = credit(Some(PERSON), Some("vocals"));
    ingest(
        &st,
        WORK,
        "https://example.com/work.xml",
        &json!({"raw_medium":"podcast","persons":[c.clone()],"tracks":[
            track("hidden-explicit", &json!([c.clone()])),
            track("hidden-inherited", &json!([])),
            track("visible", &json!([c]))
        ]}),
        1,
    )
    .await;
    person(
        &st,
        json!([
            listing(WORK, Some("hidden-explicit"), Some("vocals"), 0),
            listing(WORK, Some("hidden-inherited"), Some("vocals"), 1),
            listing(WORK, Some("visible"), Some("vocals"), 2)
        ]),
    )
    .await;
    let search = "/podcast/v1/search?type=person&q=Example&include=link_facts";
    let before = read(&st, search).await;
    assert_eq!(before["data"][0]["two_way_link_count"], 3, "{before}");
    {
        let conn = st.db.writer().lock().unwrap();
        conn.execute("UPDATE tracks SET hidden = 1 WHERE feed_guid = ?1 AND track_guid IN ('hidden-explicit', 'hidden-inherited')", [WORK]).unwrap();
    }
    for guid in [WORK, PERSON] {
        let body = read(
            &st,
            &format!("/podcast/v1/feeds/{guid}?include=credit_links"),
        )
        .await;
        let rows = body["data"]["credit_links"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{body}");
        assert!(
            rows.iter()
                .all(|row| row["item_guid"].is_null() || row["item_guid"] == "visible"),
            "{body}"
        );
        assert!(
            rows.iter()
                .any(|row| row["item_guid"] == "visible" && row["link_state"] == "confirmed"),
            "{body}"
        );
    }
    let after = read(&st, search).await;
    assert_eq!(after["data"][0]["two_way_link_count"], 1, "{after}");
    assert_eq!(after["data"][0]["one_way_link_count"], 0, "{after}");
}

// ADR 0126 items 54 and 55: a list applies a filter to the row type `feed`
// or `publisher`. A list of person feeds has neither row type, so it refuses
// each filter field.
#[tokio::test]
async fn a_list_of_person_feeds_refuses_each_filter_field() {
    let st = setup();
    work(
        &st,
        json!([credit(Some(PERSON), Some("vocals"))]),
        json!([]),
    )
    .await;
    ingest(&st,PERSON,"https://example.com/person.xml",&json!({"raw_medium":"person","title":"Person Example","entity_ids":[{"position":0,"scheme":"nostr_npub","value":"npub1example"}],"links":[{"position":0,"link_type":"website","url":"https://example.com/artist"}],"remote_items":[listing(WORK,None,Some("vocals"),0)]}),1).await;
    for route in ["feeds/recent", "feeds/by-name"] {
        let plain = read(&st, &format!("/v1/{route}?medium=person")).await;
        assert_eq!(
            plain["data"].as_array().unwrap().len(),
            1,
            "{route}: {plain}"
        );
        for filter in [
            "npub=npub1example",
            "website=https%3A%2F%2Fexample.com%2Fartist",
            "title=Person",
        ] {
            let uri = format!("/v1/{route}?medium=person&{filter}");
            let (status, body) = send(&st, "GET", &uri, None).await;
            assert_eq!(
                status,
                http::StatusCode::BAD_REQUEST,
                "{uri}: {body}. ADR 0126 item 55: fix list_filter_types in src/query.rs."
            );
            assert_eq!(body["code"], "unsupported_filter", "{uri}: {body}");
        }
    }
}
