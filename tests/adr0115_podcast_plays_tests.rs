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
    podcast_plays::{PlayCursor, play_counts, play_counts_for, plays_page},
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0115-podcast-plays-token";
const MUSIC_FEED: &str = "11500000-0000-4000-8000-000000000001";
const PODCAST_FEED: &str = "11500000-0000-4000-8000-000000000002";
const ARRIVING_FEED: &str = "11500000-0000-4000-8000-000000000004";

fn state(db: Arc<std::sync::Mutex<Connection>>) -> Arc<api::AppState> {
    let vars = HashMap::from([
        ("NODE_MEDIUMS".to_owned(), "music,podcast".to_owned()),
        (
            "VERIFIER_CHAIN_PODCAST".to_owned(),
            "feed_guid,music_podcast".to_owned(),
        ),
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

fn live_item(guid: &str) -> Value {
    json!({
        "live_item_guid": guid,
        "status": "live",
        "title": "Live",
        "explicit": false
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

fn counts(
    db: &Arc<std::sync::Mutex<Connection>>,
    feed_guid: &str,
    track_guid: &str,
) -> stophammer::podcast_plays::PlayCounts {
    let conn = db.lock().expect("lock primary database");
    play_counts(&conn, feed_guid, track_guid).expect("read play counts")
}

#[tokio::test]
async fn criterion_1_three_matching_entries_are_one_play() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode(
                "episode-a",
                Some(100),
                matching_splits("song-a", 3),
            )],
            vec![],
        ),
    )
    .await;

    let conn = db.lock().expect("lock primary database");
    let (rows, cursor) = plays_page(&conn, MUSIC_FEED, "song-a", None, 10).expect("read page");
    assert_eq!(cursor, None);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entry_count, 3);
    assert_eq!(rows[0].first_start_time_secs, 0);
    drop(conn);
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_play_count, 1);
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_count, 1);
}

#[tokio::test]
async fn criterion_2_unknown_feed_matches_only_a_unique_item_guid() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode(
                "episode-a",
                Some(100),
                (0..3)
                    .map(|i| remote_split(Some("unknown-feed"), Some("song-a"), f64::from(i)))
                    .collect(),
            )],
            vec![],
        ),
    )
    .await;
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_play_count, 1);

    let duplicate_feed = "11500000-0000-4000-8000-000000000003";
    ingest(&state, music_payload(duplicate_feed, &["song-a"])).await;
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_play_count, 0);
}

#[tokio::test]
async fn criterion_3_held_podcast_feed_guid_blocks_the_unique_match() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode(
                "episode-a",
                Some(100),
                (0..3)
                    .map(|i| remote_split(Some(PODCAST_FEED), Some("song-a"), f64::from(i)))
                    .collect(),
            )],
            vec![],
        ),
    )
    .await;
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_play_count, 0);
}

#[tokio::test]
async fn criterion_4_null_empty_and_local_splits_do_not_match() {
    let (state, db) = populated_state().await;
    let mut splits = vec![
        remote_split(Some("unknown-feed"), None, 1.0),
        remote_split(Some("unknown-feed"), Some(""), 2.0),
        json!({
            "form": "local",
            "start_time_secs": 3.0,
            "recipients": [{
                "recipient_name": "Test", "route_type": "node", "address": "test",
                "split": 100, "fee": false
            }]
        }),
    ];
    splits.extend(matching_splits("filler", 3));
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode("episode-a", Some(100), splits)],
            vec![],
        ),
    )
    .await;
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_play_count, 0);
    let conn = db.lock().expect("lock primary database");
    let values: Vec<(String, Option<String>)> = conn
        .prepare("SELECT form, remote_item_guid FROM value_time_splits WHERE source_feed_guid = ?1 ORDER BY position")
        .expect("prepare stored split read")
        .query_map([PODCAST_FEED], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query stored splits")
        .collect::<rusqlite::Result<_>>()
        .expect("collect stored splits");
    assert_eq!(
        values[..3],
        [
            ("remote".to_owned(), None),
            ("remote".to_owned(), Some(String::new())),
            ("local".to_owned(), None),
        ]
    );
}

#[tokio::test]
async fn criterion_5_episode_with_live_item_guid_remains_a_play() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode(
                "shared-guid",
                Some(100),
                matching_splits("song-a", 3),
            )],
            vec![live_item("shared-guid")],
        ),
    )
    .await;
    let conn = db.lock().expect("lock primary database");
    let (rows, _) = plays_page(&conn, MUSIC_FEED, "song-a", None, 10).expect("read page");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].track_guid, "shared-guid");
    assert_eq!(rows[0].entry_count, 3);
}

#[tokio::test]
async fn criterion_6_hidden_episode_gives_no_row_or_count() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode(
                "episode-a",
                Some(100),
                matching_splits("song-a", 3),
            )],
            vec![],
        ),
    )
    .await;
    db.lock()
        .expect("lock primary database")
        .execute(
            "UPDATE tracks SET hidden = 1 WHERE feed_guid = ?1 AND track_guid = ?2",
            [PODCAST_FEED, "episode-a"],
        )
        .expect("hide episode");
    let conn = db.lock().expect("lock primary database");
    let (rows, _) = plays_page(&conn, MUSIC_FEED, "song-a", None, 10).expect("read page");
    assert!(rows.is_empty());
    drop(conn);
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_play_count, 0);
}

#[tokio::test]
async fn criterion_7_retirement_restores_match_and_named_feed_uses_first_condition() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode(
                "episode-a",
                Some(100),
                (0..3)
                    .map(|i| remote_split(Some(ARRIVING_FEED), Some("song-a"), f64::from(i)))
                    .collect(),
            )],
            vec![],
        ),
    )
    .await;
    let duplicate_feed = "11500000-0000-4000-8000-000000000003";
    ingest(&state, music_payload(duplicate_feed, &["song-a"])).await;
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_play_count, 0);

    let (status, answer) = call(
        &state,
        Method::DELETE,
        &format!("/v1/feeds/{duplicate_feed}?block=false"),
        None,
        true,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "retire response: {answer}");
    assert_eq!(counts(&db, MUSIC_FEED, "song-a").podcast_play_count, 1);

    ingest(&state, music_payload(ARRIVING_FEED, &["song-a"])).await;
    assert_eq!(counts(&db, ARRIVING_FEED, "song-a").podcast_play_count, 1);
}

#[tokio::test]
async fn criterion_8_cursors_order_dates_and_set_counts_match_single_counts() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![
                episode("dated-b", Some(100), matching_splits("song-a", 3)),
                episode("dated-a", Some(100), matching_splits("song-a", 3)),
                episode("null-b", None, matching_splits("song-a", 3)),
                episode("null-a", None, matching_splits("song-a", 3)),
                episode("other-song", Some(100), matching_splits("song-b", 3)),
            ],
            vec![],
        ),
    )
    .await;
    let conn = db.lock().expect("lock primary database");
    let mut after: Option<PlayCursor> = None;
    let mut seen = Vec::new();
    loop {
        let (rows, cursor) =
            plays_page(&conn, MUSIC_FEED, "song-a", after.as_ref(), 1).expect("read one-row page");
        if rows.is_empty() {
            assert_eq!(cursor, None);
            break;
        }
        seen.push(rows[0].track_guid.clone());
        after = cursor;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(seen, ["dated-a", "dated-b", "null-a", "null-b"]);

    let songs = [
        (MUSIC_FEED.to_owned(), "song-a".to_owned()),
        (MUSIC_FEED.to_owned(), "song-b".to_owned()),
        (MUSIC_FEED.to_owned(), "song-c".to_owned()),
    ];
    let set = play_counts_for(&conn, &songs).expect("read set counts");
    for song in songs {
        assert_eq!(
            set[&song],
            play_counts(&conn, &song.0, &song.1).expect("read one count")
        );
    }
    assert_eq!(
        set[&(MUSIC_FEED.to_owned(), "song-c".to_owned())].podcast_play_count,
        0
    );
}
