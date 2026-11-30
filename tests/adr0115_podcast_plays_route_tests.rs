mod common;
#[path = "support/podcast_plays.rs"]
mod podcast_plays_support;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use axum::body::Body;
use http::{Request, StatusCode};
use podcast_plays_support::*;
use serde_json::json;
use stophammer::{api, node_mediums::NodeGroups};
use tower::ServiceExt;

const PODCAST_FEED_TWO: &str = "11500000-0000-4000-8000-000000000003";

async fn get_readonly(state: &Arc<api::AppState>, path: &str) -> StatusCode {
    let request = Request::builder()
        .method("GET")
        .uri(path)
        .body(Body::empty())
        .expect("request");
    api::build_readonly_router(Arc::clone(state))
        .oneshot(request)
        .await
        .expect("response")
        .status()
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
