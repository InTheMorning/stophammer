mod common;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use rusqlite::Connection;
use serde_json::{Value, json};
use stophammer::{
    api,
    node_mediums::{NodeGroups, NodeMediums},
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0115-podcast-plays-token";
const MUSIC_FEED: &str = "11500000-0000-4000-8000-000000000001";
const PODCAST_FEED: &str = "11500000-0000-4000-8000-000000000002";
const PODCAST_FEED_TWO: &str = "11500000-0000-4000-8000-000000000003";

fn state(db: Arc<std::sync::Mutex<Connection>>) -> Arc<api::AppState> {
    let vars = HashMap::from([
        ("NODE_MEDIUMS".to_owned(), "music,podcast".to_owned()),
        ("VERIFIER_CHAIN_PODCAST".to_owned(), "feed_guid".to_owned()),
    ]);
    let settings = NodeMediums::from_vars(&vars).expect("valid medium settings");
    let groups = NodeGroups::from_settings(&settings, TOKEN);
    let signer = Arc::new(common::temp_signer("adr0115-podcast-plays-signer"));
    let spec = verify::ChainSpec::parse_checked(verify::ChainSpec::DEFAULT)
        .expect("valid default music chain");
    Arc::new(api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(verify::build_chain(&spec, TOKEN.into())),
        groups: Arc::new(groups),
        node_pubkey_hex: signer.pubkey_hex().to_owned(),
        signer,
        admin_token: "admin".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(api::PushQueue::default()),
        sse_registry: Arc::new(api::SseRegistry::new()),
        source_gone_hosts: vec![],
        artist_name_cache: stophammer::query::ArtistNameCache::default(),
        skip_ssrf_validation: true,
    })
}

async fn call(
    state: &Arc<api::AppState>,
    method: Method,
    uri: &str,
    body: Option<Value>,
    admin: bool,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if admin {
        builder = builder.header("X-Admin-Token", "admin");
    }
    let request = builder
        .body(Body::from(body.map_or_else(Vec::new, |value| {
            serde_json::to_vec(&value).expect("serialize request")
        })))
        .expect("request");
    let response = api::build_router(Arc::clone(state))
        .oneshot(request)
        .await
        .expect("router response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("response body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn music_payload(feed_guid: &str, track_guids: &[&str]) -> Value {
    let tracks: Vec<Value> = track_guids
        .iter()
        .enumerate()
        .map(|(index, guid)| {
            json!({
                "track_guid": guid,
                "title": format!("Song {guid}"),
                "pub_date": 1_700_000_000 + i64::try_from(index).expect("small index"),
                "explicit": false
            })
        })
        .collect();
    json!({
        "canonical_url": format!("https://{feed_guid}.example.test/music.xml"),
        "source_url": format!("https://{feed_guid}.example.test/music.xml"),
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": format!("{feed_guid}-music-hash"),
        "feed_data": {
            "feed_guid": feed_guid,
            "title": format!("Music {feed_guid}"),
            "raw_medium": "music",
            "author_name": "Test Artist",
            "explicit": false,
            "feed_payment_routes": [{
                "recipient_name": "Test recipient",
                "route_type": "node",
                "address": "test-node-address",
                "split": 100,
                "fee": false
            }],
            "tracks": tracks.into_iter().collect::<Vec<_>>(),
            "remote_items": [],
            "live_items": []
        }
    })
}

fn remote_split(
    remote_feed_guid: Option<&str>,
    remote_item_guid: Option<&str>,
    start: f64,
) -> Value {
    json!({
        "form": "remote",
        "start_time_secs": start,
        "remote_feed_guid": remote_feed_guid,
        "remote_item_guid": remote_item_guid
    })
}

fn podcast_payload(feed_guid: &str, tracks: Vec<Value>, live_items: Vec<Value>) -> Value {
    json!({
        "canonical_url": format!("https://{feed_guid}.example.test/podcast.xml"),
        "source_url": format!("https://{feed_guid}.example.test/podcast.xml"),
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": format!("{feed_guid}-podcast-hash"),
        "feed_data": {
            "feed_guid": feed_guid,
            "title": format!("Podcast {feed_guid}"),
            "raw_medium": "podcast",
            "author_name": "Test Show",
            "explicit": false,
            "tracks": tracks.into_iter().collect::<Vec<_>>(),
            "remote_items": [],
            "live_items": live_items.into_iter().collect::<Vec<_>>()
        }
    })
}

fn episode(guid: &str, pub_date: Option<i64>, splits: Vec<Value>) -> Value {
    json!({
        "track_guid": guid,
        "title": format!("Episode {guid}"),
        "pub_date": pub_date,
        "explicit": false,
        "value_time_splits": splits.into_iter().collect::<Vec<_>>()
    })
}

async fn ingest(state: &Arc<api::AppState>, payload: Value) {
    let (status, answer) = call(state, Method::POST, "/ingest/feed", Some(payload), false).await;
    assert_eq!(status, StatusCode::OK, "ingest response: {answer}");
    assert_eq!(
        answer["accepted"], true,
        "ingest must be accepted: {answer}"
    );
}

fn state_music_only(db: Arc<std::sync::Mutex<Connection>>) -> Arc<api::AppState> {
    let vars = HashMap::from([("NODE_MEDIUMS".to_owned(), "music".to_owned())]);
    let settings = NodeMediums::from_vars(&vars).expect("valid medium settings");
    let groups = NodeGroups::from_settings(&settings, TOKEN);
    let signer = Arc::new(common::temp_signer("adr0115-podcast-route-music-signer"));
    let spec =
        verify::ChainSpec::parse_checked(verify::ChainSpec::DEFAULT).expect("valid music chain");
    Arc::new(api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(verify::build_chain(&spec, TOKEN.into())),
        groups: Arc::new(groups),
        node_pubkey_hex: signer.pubkey_hex().to_owned(),
        signer,
        admin_token: "admin".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(api::PushQueue::default()),
        sse_registry: Arc::new(api::SseRegistry::new()),
        source_gone_hosts: vec![],
        artist_name_cache: stophammer::query::ArtistNameCache::default(),
        skip_ssrf_validation: true,
    })
}

async fn get(state: &Arc<api::AppState>, path: &str) -> (StatusCode, Value) {
    call(state, Method::GET, path, None, false).await
}

async fn get_readonly(state: &Arc<api::AppState>, path: &str) -> StatusCode {
    let request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .body(Body::empty())
        .expect("request");
    api::build_readonly_router(Arc::clone(state))
        .oneshot(request)
        .await
        .expect("response")
        .status()
}

async fn populated_state() -> (Arc<api::AppState>, Arc<std::sync::Mutex<Connection>>) {
    let db = common::test_db_arc();
    let state = state(Arc::clone(&db));
    ingest(
        &state,
        music_payload(MUSIC_FEED, &["song-a", "song-b", "song-c", "filler"]),
    )
    .await;
    (state, db)
}

fn matching_splits(song: &str, count: usize) -> Vec<Value> {
    (0..count)
        .map(|index| {
            let seconds = f64::from(u32::try_from(index).expect("small split index")) * 60.0;
            remote_split(Some(MUSIC_FEED), Some(song), seconds)
        })
        .collect()
}

#[tokio::test]
async fn criterion_1_route_returns_rows_counts_and_fields() {
    let (state, _) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode(
                "episode-one",
                Some(100),
                matching_splits("song-a", 2),
            )],
            vec![],
        ),
    )
    .await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED_TWO,
            vec![episode(
                "episode-two",
                Some(90),
                matching_splits("song-a", 1),
            )],
            vec![],
        ),
    )
    .await;
    let (status, body) = get(
        &state,
        &format!("/v1/feeds/{MUSIC_FEED}/tracks/song-a/podcast-plays"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["podcast_play_count"], 2);
    assert_eq!(body["podcast_count"], 2);
    assert_eq!(body["data"][0]["feed_guid"], PODCAST_FEED);
    assert_eq!(body["data"][0]["track_guid"], "episode-one");
    assert_eq!(body["data"][0]["entry_count"], 2);
    assert_eq!(body["data"].as_array().unwrap().len(), 2);
    assert_eq!(body["data"][0]["first_start_time_secs"], 0);
    let row = &body["data"][0];
    assert!(row["feed_guid"].is_string());
    assert!(row["feed_title"].is_string());
    assert!(row["feed_image_url"].is_null() || row["feed_image_url"].is_string());
    assert!(row["track_guid"].is_string());
    assert!(row["title"].is_string());
    assert!(row["pub_date"].is_number() || row["pub_date"].is_null());
    assert!(row["entry_count"].is_i64());
    assert!(row["first_start_time_secs"].is_i64());
}

#[tokio::test]
async fn criterion_2_limit_pages_three_plays_in_sequence() {
    let (state, _) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![
                episode("episode-a", Some(100), matching_splits("song-a", 1)),
                episode("episode-b", Some(200), matching_splits("song-a", 1)),
                episode("episode-c", Some(300), matching_splits("song-a", 1)),
            ],
            vec![],
        ),
    )
    .await;
    let path = format!("/v1/feeds/{MUSIC_FEED}/tracks/song-a/podcast-plays?limit=1");
    let (first_status, first) = get(&state, &path).await;
    assert_eq!(first_status, StatusCode::OK);
    assert_eq!(first["data"].as_array().unwrap().len(), 1);
    let cursor = first["pagination"]["cursor"].as_str().unwrap();
    let (second_status, second) = get(&state, &format!("{path}&cursor={cursor}")).await;
    assert_eq!(second_status, StatusCode::OK);
    let cursor = second["pagination"]["cursor"].as_str().unwrap();
    let (last_status, last) = get(&state, &format!("{path}&cursor={cursor}")).await;
    assert_eq!(last_status, StatusCode::OK);
    assert_eq!(last["data"][0]["track_guid"], "episode-a");
    assert_eq!(second["data"][0]["track_guid"], "episode-b");
    assert_eq!(first["data"][0]["track_guid"], "episode-c");
    assert_eq!(last["pagination"]["has_more"], false);
    let (bad_cursor_status, _) = get(&state, &format!("{path}&cursor=invalid!")).await;
    assert_eq!(bad_cursor_status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn criterion_3_not_found_empty_and_episode_guid_cases() {
    let (state, _) = populated_state().await;
    let path = format!("/v1/feeds/{MUSIC_FEED}/tracks/");
    let (status, _) = get(&state, &format!("{path}missing/podcast-plays")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = get(&state, &format!("{path}song-b/podcast-plays")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"], json!([]));
    assert_eq!(body["podcast_play_count"], 0);
    assert_eq!(body["podcast_count"], 0);
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode("episode-x", Some(1), vec![])],
            vec![],
        ),
    )
    .await;
    let (status, _) = get(&state, &format!("{path}episode-x/podcast-plays")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn criterion_4_route_is_present_only_on_music_paths() {
    let (state, _) = populated_state().await;
    let suffix = format!("/feeds/{MUSIC_FEED}/tracks/song-a/podcast-plays");
    assert_eq!(get(&state, &format!("/v1{suffix}")).await.0, StatusCode::OK);
    assert_eq!(
        get(&state, &format!("/music/v1{suffix}")).await.0,
        StatusCode::OK
    );
    assert_eq!(
        get(&state, &format!("/podcast/v1{suffix}")).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn criterion_5_music_only_has_no_route_or_capability() {
    let (_state, db) = populated_state().await;
    let music = state_music_only(db);
    let path = format!("/v1/feeds/{MUSIC_FEED}/tracks/song-a/podcast-plays");
    assert_eq!(get(&music, &path).await.0, StatusCode::NOT_FOUND);
    let (_, caps) = get(&music, "/v1/node/capabilities").await;
    assert!(
        !caps["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("podcast_plays"))
    );
}

#[tokio::test]
async fn criterion_6_capability_is_only_on_music_path() {
    let (state, _) = populated_state().await;
    let (_, music_caps) = get(&state, "/v1/node/capabilities").await;
    assert!(
        music_caps["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("podcast_plays"))
    );
    let (_, podcast_caps) = get(&state, "/podcast/v1/node/capabilities").await;
    assert!(
        !podcast_caps["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("podcast_plays"))
    );
}

#[tokio::test]
async fn criterion_7_community_route_uses_stored_groups_after_restart() {
    use stophammer_parser::medium_group::{Admission, NodeMedium};
    let (state, _db) = populated_state().await;
    let stored = vec![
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
        let mut writer = state.db.writer().lock().unwrap();
        stophammer::node_mediums::store(&mut writer, &stored).unwrap();
    }
    let restarted = {
        let conn = state.db.reader().unwrap();
        let values = stophammer::node_mediums::read_stored(&conn).unwrap();
        let groups = NodeGroups::from_stored(&values);
        // Rebuild the state with the stored group set.
        let signer = Arc::new(common::temp_signer("adr0115-community-route"));
        Arc::new(api::AppState {
            db: state.db.clone(),
            chain: Arc::clone(&state.chain),
            groups: Arc::new(groups),
            node_pubkey_hex: signer.pubkey_hex().to_owned(),
            signer,
            admin_token: "admin".into(),
            sync_token: None,
            push_client: reqwest::Client::new(),
            push_subscribers: Arc::new(RwLock::new(HashMap::new())),
            push_queue: Arc::new(api::PushQueue::default()),
            sse_registry: Arc::new(api::SseRegistry::new()),
            source_gone_hosts: vec![],
            artist_name_cache: stophammer::query::ArtistNameCache::default(),
            skip_ssrf_validation: true,
        })
    };
    let path = format!("/v1/feeds/{MUSIC_FEED}/tracks/song-a/podcast-plays");
    assert_eq!(get_readonly(&restarted, &path).await, StatusCode::OK);
    let music_only = vec![NodeMedium {
        group: "music".into(),
        admission: Admission::Open,
    }];
    {
        let mut writer = state.db.writer().lock().unwrap();
        stophammer::node_mediums::store(&mut writer, &music_only).unwrap();
    }
    let stored_only_music = {
        let conn = state.db.reader().unwrap();
        let values = stophammer::node_mediums::read_stored(&conn).unwrap();
        let groups = NodeGroups::from_stored(&values);
        let signer = Arc::new(common::temp_signer("adr0115-community-music-only"));
        Arc::new(api::AppState {
            db: state.db.clone(),
            chain: Arc::clone(&state.chain),
            groups: Arc::new(groups),
            node_pubkey_hex: signer.pubkey_hex().to_owned(),
            signer,
            admin_token: "admin".into(),
            sync_token: None,
            push_client: reqwest::Client::new(),
            push_subscribers: Arc::new(RwLock::new(HashMap::new())),
            push_queue: Arc::new(api::PushQueue::default()),
            sse_registry: Arc::new(api::SseRegistry::new()),
            source_gone_hosts: vec![],
            artist_name_cache: stophammer::query::ArtistNameCache::default(),
            skip_ssrf_validation: true,
        })
    };
    assert_eq!(
        get_readonly(&stored_only_music, &path).await,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn criterion_8_openapi_has_music_route_only() {
    let doc = serde_json::to_value(stophammer::openapi::primary_document()).unwrap();
    assert!(doc["paths"]["/v1/feeds/{guid}/tracks/{track_guid}/podcast-plays"].is_object());
    assert!(doc["paths"]["/music/v1/feeds/{guid}/tracks/{track_guid}/podcast-plays"].is_object());
    assert!(doc["paths"]["/podcast/v1/feeds/{guid}/tracks/{track_guid}/podcast-plays"].is_null());
}
