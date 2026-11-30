use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use crate::common;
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

pub(super) const TOKEN: &str = "adr0115-podcast-plays-token";
pub(super) const MUSIC_FEED: &str = "11500000-0000-4000-8000-000000000001";
pub(super) const PODCAST_FEED: &str = "11500000-0000-4000-8000-000000000002";

pub(super) fn state(db: Arc<std::sync::Mutex<Connection>>) -> Arc<api::AppState> {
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

pub(super) async fn call(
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

pub(super) fn music_payload(feed_guid: &str, track_guids: &[&str]) -> Value {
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

pub(super) fn remote_split(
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

pub(super) fn podcast_payload(
    feed_guid: &str,
    tracks: Vec<Value>,
    live_items: Vec<Value>,
) -> Value {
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

pub(super) fn episode(guid: &str, pub_date: Option<i64>, splits: Vec<Value>) -> Value {
    json!({
        "track_guid": guid,
        "title": format!("Episode {guid}"),
        "pub_date": pub_date,
        "explicit": false,
        "value_time_splits": splits.into_iter().collect::<Vec<_>>()
    })
}

pub(super) async fn ingest(state: &Arc<api::AppState>, payload: Value) {
    let (status, answer) = call(state, Method::POST, "/ingest/feed", Some(payload), false).await;
    assert_eq!(status, StatusCode::OK, "ingest response: {answer}");
    assert_eq!(
        answer["accepted"], true,
        "ingest must be accepted: {answer}"
    );
}

pub(super) fn state_music_only(db: Arc<std::sync::Mutex<Connection>>) -> Arc<api::AppState> {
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

pub(super) async fn get(state: &Arc<api::AppState>, path: &str) -> (StatusCode, Value) {
    call(state, Method::GET, path, None, false).await
}

pub(super) async fn populated_state() -> (Arc<api::AppState>, Arc<std::sync::Mutex<Connection>>) {
    let db = common::test_db_arc();
    let state = state(Arc::clone(&db));
    ingest(
        &state,
        music_payload(MUSIC_FEED, &["song-a", "song-b", "song-c"]),
    )
    .await;
    (state, db)
}

pub(super) fn matching_splits(song: &str, count: usize) -> Vec<Value> {
    (0..count)
        .map(|index| {
            let seconds = f64::from(u32::try_from(index).expect("small split index")) * 60.0;
            remote_split(Some(MUSIC_FEED), Some(song), seconds)
        })
        .collect()
}
