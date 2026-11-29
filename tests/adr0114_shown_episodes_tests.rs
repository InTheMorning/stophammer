//! ADR 0114 §4: hidden episode storage and event serialization.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use axum::body::Body;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use stophammer::model::Track;
use stophammer::{
    api,
    node_mediums::{NodeGroups, NodeMediums},
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0114-shown-episodes-token";
const MUSIC_FEED: &str = "11400000-0000-4000-8000-000000000001";
const PODCAST_FEED: &str = "11400000-0000-4000-8000-000000000002";
const MUSIC_COUNT: usize = 24;
const SHOWN_COUNT: usize = 8;
const TOTAL_COUNT: usize = 13;

fn state(db: Arc<std::sync::Mutex<rusqlite::Connection>>) -> Arc<api::AppState> {
    let vars = HashMap::from([
        ("NODE_MEDIUMS".to_owned(), "music,podcast".to_owned()),
        (
            "VERIFIER_CHAIN_PODCAST".to_owned(),
            "feed_guid,music_podcast".to_owned(),
        ),
    ]);
    let settings = NodeMediums::from_vars(&vars).expect("valid medium settings");
    let groups = NodeGroups::from_settings(&settings, TOKEN);
    let signer = Arc::new(common::temp_signer("adr0114-shown-episodes-signer"));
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
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.map_or_else(Vec::new, |value| {
            serde_json::to_vec(&value).expect("serialize")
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

fn music_payload() -> Value {
    let tracks: Vec<Value> = (0..MUSIC_COUNT)
        .map(|index| {
            json!({
                "track_guid": format!("adr0114-song-{index}"),
                "title": format!("Library Song {index}"),
            "pub_date": 1_700_000_000 + i64::try_from(index).expect("small music track index"),
                "explicit": false
            })
        })
        .collect();
    json!({
        "canonical_url": "https://adr0114.example.test/music.xml",
        "source_url": "https://adr0114.example.test/music.xml",
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": "adr0114-music-hash",
        "feed_data": {
            "feed_guid": MUSIC_FEED,
            "title": "ADR 0114 Music Library",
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
            "tracks": tracks,
            "remote_items": []
        }
    })
}

fn podcast_payload(round: u8) -> Value {
    let tracks: Vec<Value> = (0..TOTAL_COUNT)
        .map(|episode| {
            let song_count = if episode < SHOWN_COUNT {
                if round == 1 && episode > 0 { 2 } else { 3 }
            } else {
                0
            };
            let splits: Vec<Value> = (0..song_count)
                .map(|song| {
                    let song_index = episode * 3 + song;
                    json!({
                        "start_time_secs": f64::from(
                            u32::try_from(song * 60).expect("small song position"),
                        ),
                        "remote_feed_guid": MUSIC_FEED,
                        "remote_item_guid": format!("adr0114-song-{song_index}")
                    })
                })
                .collect();
            json!({
                "track_guid": format!("adr0114-episode-{episode}"),
                "title": format!("Signal Episode {episode}"),
                "pub_date": 1_710_000_000
                    + i64::try_from(episode).expect("small episode index"),
                "explicit": false,
                "value_time_splits": splits
            })
        })
        .collect();
    json!({
        "canonical_url": "https://adr0114.example.test/podcast.xml",
        "source_url": "https://adr0114.example.test/podcast.xml",
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": format!("adr0114-podcast-round-{round}"),
        "feed_data": {
            "feed_guid": PODCAST_FEED,
            "title": "ADR 0114 Podcast",
            "raw_medium": "podcast",
            "author_name": "Test Show",
            "explicit": false,
            "tracks": tracks,
            "remote_items": []
        }
    })
}

async fn ingest(state: &Arc<api::AppState>, payload: Value) {
    let (status, answer) = call(state, Method::POST, "/ingest/feed", Some(payload)).await;
    assert_eq!(status, StatusCode::OK, "ingest response: {answer}");
    assert_eq!(
        answer["accepted"], true,
        "ingest must be accepted: {answer}"
    );
}

async fn populated_state() -> (
    Arc<api::AppState>,
    Arc<std::sync::Mutex<rusqlite::Connection>>,
) {
    let db = common::test_db_arc();
    let state = state(Arc::clone(&db));
    ingest(&state, music_payload()).await;
    ingest(&state, podcast_payload(1)).await;
    (state, db)
}

fn track_events(db: &Arc<std::sync::Mutex<rusqlite::Connection>>) -> Vec<stophammer::event::Event> {
    let conn = db.lock().expect("lock primary database");
    stophammer::db::get_events_since(&conn, 0, 10_000).expect("read primary events")
}

#[test]
fn migration_adds_hidden_with_a_visible_default() {
    let conn = common::test_db();
    let default_value: Option<i64> = conn
        .query_row(
            "SELECT dflt_value FROM pragma_table_info('tracks') WHERE name = 'hidden'",
            [],
            |row| {
                row.get::<_, Option<String>>(0)
                    .map(|value| value.and_then(|text| text.parse().ok()))
            },
        )
        .optional()
        .expect("read hidden column default")
        .flatten();

    assert_eq!(default_value, Some(0));
}

#[test]
fn false_hidden_is_omitted_and_true_hidden_is_signed_as_data() {
    let track = Track {
        track_guid: "episode-guid".into(),
        feed_guid: "feed-guid".into(),
        title: "Episode".into(),
        title_lower: "episode".into(),
        pub_date: None,
        duration_secs: None,
        enclosure_url: None,
        enclosure_type: None,
        enclosure_bytes: None,
        track_number: None,
        season: None,
        image_url: None,
        publisher: None,
        language: None,
        explicit: false,
        description: None,
        track_artist: None,
        track_artist_sort: None,
        hidden: false,
        created_at: 1,
        updated_at: 1,
    };
    let visible = serde_json::to_value(&track).expect("serialize visible track");
    assert_eq!(visible.get("hidden"), None);
    assert_eq!(
        serde_json::from_value::<Track>(visible).expect("read old track"),
        track
    );

    let mut hidden = track;
    hidden.hidden = true;
    let payload = serde_json::to_value(hidden).expect("serialize hidden track");
    assert_eq!(
        payload,
        json!({
            "track_guid": "episode-guid",
            "feed_guid": "feed-guid",
            "title": "Episode",
            "title_lower": "episode",
            "pub_date": null,
            "duration_secs": null,
            "enclosure_url": null,
            "enclosure_type": null,
            "enclosure_bytes": null,
            "track_number": null,
            "season": null,
            "image_url": null,
            "publisher": null,
            "language": null,
            "explicit": false,
            "description": null,
            "track_artist": null,
            "track_artist_sort": null,
            "hidden": true,
            "created_at": 1,
            "updated_at": 1
        })
    );
}

#[tokio::test]
async fn episodes_only_ingest_marks_hidden_tracks_in_signed_payloads() {
    let (state, db) = populated_state().await;
    let hidden: i64 = db
        .lock()
        .expect("lock primary database")
        .query_row(
            "SELECT COUNT(*) FROM tracks WHERE feed_guid = ?1 AND hidden = 1",
            [PODCAST_FEED],
            |row| row.get(0),
        )
        .expect("count hidden tracks");
    assert_eq!(
        hidden,
        i64::try_from(TOTAL_COUNT - 1).expect("small track count"),
        "only the first episode is shown"
    );

    let events = track_events(&db);
    let track_payloads: Vec<_> = events
        .iter()
        .filter_map(|event| match &event.payload {
            stophammer::event::EventPayload::TrackUpserted(payload)
                if payload.track.feed_guid == PODCAST_FEED =>
            {
                Some((payload.track.track_guid.as_str(), &event.payload_json))
            }
            _ => None,
        })
        .collect();
    assert_eq!(track_payloads.len(), TOTAL_COUNT);
    for (guid, payload_json) in track_payloads {
        let payload: Value = serde_json::from_str(payload_json).expect("event payload JSON");
        assert_eq!(payload["track"]["track_guid"], guid);
        let expected_hidden = guid != "adr0114-episode-0";
        if expected_hidden {
            assert_eq!(payload["track"]["hidden"], true, "{guid}");
        } else {
            assert!(payload["track"].get("hidden").is_none(), "{guid}");
        }
    }
    drop(state);
}

#[tokio::test]
async fn newly_known_songs_emit_only_hidden_changes_and_replay_on_a_second_node() {
    let (state, db_a) = populated_state().await;
    let initial_events = track_events(&db_a);
    let after_seq = initial_events
        .iter()
        .map(|event| event.seq)
        .max()
        .unwrap_or(0);
    ingest(&state, podcast_payload(2)).await;

    let conn_a = db_a.lock().expect("lock primary database");
    let mut statement = conn_a
        .prepare("SELECT track_guid, hidden FROM tracks WHERE feed_guid = ?1 ORDER BY track_guid")
        .expect("prepare hidden state query");
    let primary_hidden: Vec<(String, i64)> = statement
        .query_map([PODCAST_FEED], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("read primary hidden state")
        .collect::<Result<_, _>>()
        .expect("collect primary hidden state");
    drop(statement);
    drop(conn_a);

    let events = {
        let conn = db_a.lock().expect("lock primary database");
        stophammer::db::get_events_since(&conn, after_seq, 10_000).expect("read changed events")
    };
    let changed_tracks: Vec<_> = events
        .iter()
        .filter_map(|event| match &event.payload {
            stophammer::event::EventPayload::TrackUpserted(payload)
                if payload.track.feed_guid == PODCAST_FEED =>
            {
                Some(payload)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        changed_tracks.len(),
        SHOWN_COUNT - 1,
        "only episodes that became shown change"
    );
    for payload in &changed_tracks {
        assert!(
            !payload.track.hidden,
            "{} became shown",
            payload.track.track_guid
        );
        let signed: Value = serde_json::from_str(
            &events
                .iter()
                .find(|event| event.subject_guid == payload.track.track_guid)
                .expect("matching event")
                .payload_json,
        )
        .expect("signed payload JSON");
        assert!(
            signed["track"].get("hidden").is_none(),
            "false is omitted from the signed track payload"
        );
    }

    let db_b = common::test_db_arc();
    let pool_b = common::wrap_pool(Arc::clone(&db_b));
    for event in track_events(&db_a) {
        let result = stophammer::apply::apply_single_event(&pool_b, &event);
        assert!(
            result.is_ok(),
            "event {:?} applies: {result:?}",
            event.event_type
        );
    }
    let conn_b = db_b.lock().expect("lock replica database");
    let replica_hidden: Vec<(String, i64)> = conn_b
        .prepare("SELECT track_guid, hidden FROM tracks WHERE feed_guid = ?1 ORDER BY track_guid")
        .expect("prepare replica hidden state")
        .query_map([PODCAST_FEED], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("read replica hidden state")
        .collect::<Result<_, _>>()
        .expect("collect replica hidden state");
    assert_eq!(replica_hidden, primary_hidden);
}

#[tokio::test]
async fn podcast_track_routes_hide_hidden_episodes_and_count_only_shown_episodes() {
    let (state, _) = populated_state().await;
    ingest(&state, podcast_payload(2)).await;

    let (status, feed) = call(
        &state,
        Method::GET,
        &format!("/podcast/v1/feeds/{PODCAST_FEED}?include=tracks"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "feed read: {feed}");
    assert_eq!(feed["data"]["episode_count"], SHOWN_COUNT);
    let tracks = feed["data"]["tracks"].as_array().expect("included tracks");
    assert_eq!(tracks.len(), SHOWN_COUNT);
    assert!(tracks.iter().all(|track| {
        track["track_guid"]
            .as_str()
            .and_then(|guid| guid.strip_prefix("adr0114-episode-"))
            .and_then(|episode| episode.parse::<usize>().ok())
            .is_some_and(|episode| episode < SHOWN_COUNT)
    }));

    let hidden_guid = format!("adr0114-episode-{SHOWN_COUNT}");
    for uri in [
        format!("/podcast/v1/feeds/{PODCAST_FEED}/tracks/{hidden_guid}"),
        format!("/podcast/v1/tracks/{hidden_guid}"),
    ] {
        let (status, body) = call(&state, Method::GET, &uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
    }
    let shown_guid = "adr0114-episode-0";
    for uri in [
        format!("/podcast/v1/feeds/{PODCAST_FEED}/tracks/{shown_guid}"),
        format!("/podcast/v1/tracks/{shown_guid}"),
    ] {
        let (status, body) = call(&state, Method::GET, &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert_eq!(body["data"]["track_guid"], shown_guid);
    }
}

#[tokio::test]
async fn podcast_search_orders_filter_hidden_before_limit_and_cursor() {
    let (state, _) = populated_state().await;
    ingest(&state, podcast_payload(2)).await;
    let orders = [
        "/podcast/v1/search?q=Signal&type=track&limit=2",
        "/podcast/v1/search?type=track&title=Signal&limit=2",
        "/podcast/v1/search?q=Signal&type=track&sort=name&limit=2",
    ];
    for uri in orders {
        let (status, first) = call(&state, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {first}");
        let first_rows = first["data"].as_array().expect("first page");
        assert_eq!(first_rows.len(), 2, "{uri}: first page is full");
        assert_eq!(first["pagination"]["has_more"], true, "{uri}");
        let cursor = first["pagination"]["cursor"].as_str().expect("next cursor");
        let next_uri = format!("{uri}&cursor={cursor}");
        let (status, next) = call(&state, Method::GET, &next_uri, None).await;
        assert_eq!(status, StatusCode::OK, "{next_uri}: {next}");
        let next_rows = next["data"].as_array().expect("next page");
        assert_eq!(next_rows.len(), 2, "{next_uri}: next page is full");
        assert_eq!(next["pagination"]["has_more"], true, "{next_uri}");
        for row in first_rows.iter().chain(next_rows) {
            let guid = row["entity_id"].as_str().expect("track result GUID");
            assert!(
                guid.strip_prefix("adr0114-episode-")
                    .and_then(|episode| episode.parse::<usize>().ok())
                    .is_some_and(|episode| episode < SHOWN_COUNT),
                "{uri} returned hidden or foreign track {guid}"
            );
        }
    }
}
