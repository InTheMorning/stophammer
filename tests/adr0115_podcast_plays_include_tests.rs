mod common;
#[path = "support/podcast_plays.rs"]
mod podcast_plays_support;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use axum::body::Body;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use podcast_plays_support::*;
use serde_json::{Value, json};
use stophammer::podcast_plays;
use stophammer::{api, node_mediums::NodeGroups};
use stophammer_parser::medium_group::{Admission, NodeMedium};
use tower::ServiceExt;

fn assert_no_counts(row: &Value) {
    assert!(!row.as_object().unwrap().contains_key("podcast_play_count"));
    assert!(!row.as_object().unwrap().contains_key("podcast_count"));
}

fn assert_counts(row: &Value, expected: i32) {
    assert_eq!(row["podcast_play_count"], expected);
    assert_eq!(row["podcast_count"], expected);
}

async fn get_community(state: &Arc<api::AppState>, path: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("GET")
        .uri(path)
        .body(Body::empty())
        .expect("request");
    let response = api::build_readonly_router(Arc::clone(state))
        .oneshot(request)
        .await
        .expect("response");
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

#[tokio::test]
async fn include_adds_counts_to_single_and_list_track_reads() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode(
                "episode-include",
                Some(100),
                matching_splits("song-a", 2),
            )],
            vec![],
        ),
    )
    .await;
    db.lock()
        .unwrap()
        .execute(
            "UPDATE tracks SET track_artist = 'Test Artist' WHERE track_guid = 'song-a'",
            [],
        )
        .unwrap();

    for path in [
        "/v1/tracks/song-a?include=podcast_plays",
        "/v1/feeds/11500000-0000-4000-8000-000000000001/tracks/song-a?include=podcast_plays",
    ] {
        let (status, body) = get(&state, path).await;
        assert_eq!(status, StatusCode::OK);
        assert_counts(&body["data"], 1);
    }

    podcast_plays::reset_play_counts_for_calls();
    let (status, body) = get(
        &state,
        "/v1/feeds/11500000-0000-4000-8000-000000000001?include=tracks,podcast_plays",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(podcast_plays::play_counts_for_calls(), 1);
    let songs = body["data"]["tracks"].as_array().unwrap();
    assert_eq!(songs.len(), 3);
    for row in songs {
        assert_counts(row, i32::from(row["track_guid"] == "song-a"));
    }

    podcast_plays::reset_play_counts_for_calls();
    let (status, body) = get(
        &state,
        "/v1/tracks?artist=Test%20Artist&include=podcast_plays",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(podcast_plays::play_counts_for_calls(), 1);
    let rows = body["data"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_counts(row, i32::from(row["track_guid"] == "song-a"));
    }
}

#[tokio::test]
async fn reads_omit_count_keys_when_the_request_has_no_include() {
    let (state, _) = populated_state().await;
    let (status, body) = get(
        &state,
        "/v1/feeds/11500000-0000-4000-8000-000000000001?include=tracks",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for row in body["data"]["tracks"].as_array().unwrap() {
        assert_no_counts(row);
    }

    let (status, body) = get(&state, "/v1/tracks?artist=Test%20Artist").await;
    assert_eq!(status, StatusCode::OK);
    for row in body["data"].as_array().unwrap() {
        assert_no_counts(row);
    }
    let (status, body) = get(&state, "/v1/tracks/song-a").await;
    assert_eq!(status, StatusCode::OK);
    assert_no_counts(&body["data"]);
}

#[tokio::test]
async fn include_is_omitted_without_podcast_permission() {
    let (state, db) = populated_state().await;
    ingest(
        &state,
        podcast_payload(
            PODCAST_FEED,
            vec![episode("episode-podcast", Some(1), vec![])],
            vec![],
        ),
    )
    .await;
    let music_only = state_music_only(db);
    let (status, body) = get(&music_only, "/v1/tracks/song-a?include=podcast_plays").await;
    assert_eq!(status, StatusCode::OK);
    assert_no_counts(&body["data"]);
    let (_, caps) = get(&music_only, "/v1/node/capabilities").await;
    for key in ["feed", "track", "track_list"] {
        assert!(
            !caps["include_params"][key]
                .as_array()
                .unwrap()
                .contains(&json!("podcast_plays"))
        );
    }

    let (_, caps) = get(&state, "/v1/node/capabilities").await;
    for key in ["feed", "track", "track_list"] {
        assert!(
            caps["include_params"][key]
                .as_array()
                .unwrap()
                .contains(&json!("podcast_plays"))
        );
    }

    let (_, caps) = get(&state, "/podcast/v1/node/capabilities").await;
    for key in ["feed", "track", "track_list"] {
        assert!(
            !caps["include_params"][key]
                .as_array()
                .unwrap()
                .contains(&json!("podcast_plays"))
        );
    }
    let (status, body) = get(
        &state,
        "/podcast/v1/tracks/episode-podcast?include=podcast_plays",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_no_counts(&body["data"]);
}

#[tokio::test]
async fn community_music_only_node_omits_play_include() {
    let (state, _db) = populated_state().await;
    let stored = [NodeMedium {
        group: "music".into(),
        admission: Admission::Open,
    }];
    {
        let mut writer = state.db.writer().lock().unwrap();
        stophammer::node_mediums::store(&mut writer, &stored).unwrap();
    }
    let community = {
        let conn = state.db.reader().unwrap();
        let values = stophammer::node_mediums::read_stored(&conn).unwrap();
        let groups = NodeGroups::from_stored(&values);
        let signer = Arc::new(common::temp_signer("adr0115-community-include-music"));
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
    let (status, body) = get_community(&community, "/v1/tracks/song-a?include=podcast_plays").await;
    assert_eq!(status, StatusCode::OK);
    assert_no_counts(&body["data"]);

    let (status, caps) = get_community(&community, "/v1/node/capabilities").await;
    assert_eq!(status, StatusCode::OK);
    for key in ["feed", "track", "track_list"] {
        assert!(
            !caps["include_params"][key]
                .as_array()
                .unwrap()
                .contains(&json!("podcast_plays"))
        );
    }
}
