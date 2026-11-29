mod common;

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use tower::ServiceExt;

const ASSERTION_PREFIX: &str = "ADR 0039: two feeds can have one item GUID.";

fn test_app_state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0039-shared-item-guid"));
    let pubkey = signer.pubkey_hex().to_string();
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(stophammer::verify::VerifierChain::new(
            "test-token".into(),
            vec![],
        )),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-admin-token".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(stophammer::api::SseRegistry::new()),
        source_gone_hosts: Vec::new(),
        skip_ssrf_validation: true,
        groups: Arc::default(),
        artist_name_cache: stophammer::query::ArtistNameCache::default(),
    })
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read response body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("parse response JSON")
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "ADR 0039 regression checks the shared item GUID routes together"
)]
async fn two_feeds_with_one_item_guid_keep_two_rows() {
    let db = common::test_db_arc();
    let app = stophammer::api::build_router(test_app_state(Arc::clone(&db)));
    let crawl_token = "test-token";

    for (feed_guid, title) in [("feed-a", "Track A"), ("feed-b", "Track B")] {
        let url = format!("https://example.com/{feed_guid}.xml");
        let payload = serde_json::json!({
            "canonical_url": url,
            "source_url": url,
            "crawl_token": crawl_token,
            "http_status": 200,
            "content_hash": feed_guid,
            "feed_data": {
                "feed_guid": feed_guid,
                "title": format!("Feed {feed_guid}"),
                "raw_medium": "music",
                "explicit": false,
                "tracks": [{
                    "track_guid": "shared-item",
                    "title": title,
                    "enclosure_url": format!("https://example.com/{feed_guid}.mp3"),
                    "enclosure_type": "audio/mpeg",
                    "enclosure_bytes": 123,
                    "explicit": false
                }]
            }
        });
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/ingest/feed")
                    .header("Content-Type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&payload).expect("serialize payload"),
                    ))
                    .expect("build ingest request"),
            )
            .await
            .expect("send ingest request");
        assert_eq!(
            response.status(),
            http::StatusCode::OK,
            "{ASSERTION_PREFIX} Fix feed ingest if it rejects the second feed."
        );
    }

    {
        let conn = db.lock().expect("lock test database");
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT feed_guid, title FROM tracks WHERE track_guid = ?1 ORDER BY feed_guid")
            .expect("prepare track query")
            .query_map(["shared-item"], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query tracks")
            .collect::<Result<_, _>>()
            .expect("read tracks");
        assert_eq!(
            rows,
            vec![
                ("feed-a".to_string(), "Track A".to_string()),
                ("feed-b".to_string(), "Track B".to_string())
            ],
            "{ASSERTION_PREFIX} Fix track storage to keep one row per feed."
        );
    }

    let expected_candidates = serde_json::json!([
        {"feed_guid": "feed-a", "href": "/v1/feeds/feed-a/tracks/shared-item"},
        {"feed_guid": "feed-b", "href": "/v1/feeds/feed-b/tracks/shared-item"}
    ]);
    let get_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/tracks/shared-item")
                .body(Body::empty())
                .expect("build unscoped GET request"),
        )
        .await
        .expect("send unscoped GET request");
    assert_eq!(
        get_response.status(),
        http::StatusCode::CONFLICT,
        "{ASSERTION_PREFIX} Fix the unscoped GET route to report ambiguity."
    );
    let get_body = response_json(get_response).await;
    assert_eq!(
        get_body["code"], "ambiguous_track_guid",
        "{ASSERTION_PREFIX} Fix the unscoped GET conflict code."
    );
    assert_eq!(
        get_body["track_guid"], "shared-item",
        "{ASSERTION_PREFIX} Fix the unscoped GET conflict GUID."
    );
    assert_eq!(
        get_body["candidates"], expected_candidates,
        "{ASSERTION_PREFIX} Fix the unscoped GET candidate feeds and hrefs."
    );

    let patch_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri("/v1/tracks/shared-item")
                .header("Content-Type", "application/json")
                .header("X-Admin-Token", "test-admin-token")
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "enclosure_url": "https://changed.example.com/shared-item.mp3"
                    }))
                    .expect("serialize patch body"),
                ))
                .expect("build unscoped PATCH request"),
        )
        .await
        .expect("send unscoped PATCH request");
    assert_eq!(
        patch_response.status(),
        http::StatusCode::CONFLICT,
        "{ASSERTION_PREFIX} Fix the unscoped PATCH route to report ambiguity."
    );
    let patch_body = response_json(patch_response).await;
    assert_eq!(
        patch_body, get_body,
        "{ASSERTION_PREFIX} Fix PATCH to return the same ambiguity body as GET."
    );

    {
        let conn = db.lock().expect("lock test database");
        let rows: Vec<(String, String, String)> = conn
            .prepare(
                "SELECT feed_guid, title, enclosure_url FROM tracks \
                 WHERE track_guid = ?1 ORDER BY feed_guid",
            )
            .expect("prepare unchanged-track query")
            .query_map(["shared-item"], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .expect("query unchanged tracks")
            .collect::<Result<_, _>>()
            .expect("read unchanged tracks");
        assert_eq!(
            rows.len(),
            2,
            "{ASSERTION_PREFIX} Fix PATCH if it removes a track row."
        );
        assert!(
            rows.iter()
                .all(|(_, _, enclosure_url)| { !enclosure_url.contains("changed.example.com") }),
            "{ASSERTION_PREFIX} Fix PATCH if it changes either ambiguous track."
        );
    }

    for (feed_guid, expected_title) in [("feed-a", "Track A"), ("feed-b", "Track B")] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/v1/feeds/{feed_guid}/tracks/shared-item"))
                    .body(Body::empty())
                    .expect("build scoped GET request"),
            )
            .await
            .expect("send scoped GET request");
        assert_eq!(
            response.status(),
            http::StatusCode::OK,
            "{ASSERTION_PREFIX} Fix the feed-scoped GET route for {feed_guid}."
        );
        let body = response_json(response).await;
        assert_eq!(
            body["data"]["title"], expected_title,
            "{ASSERTION_PREFIX} Fix the feed-scoped GET title for {feed_guid}."
        );
    }
}
