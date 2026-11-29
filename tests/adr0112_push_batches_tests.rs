mod common;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::body::Body;
use http::Request;
use rusqlite::params;
use serde_json::Value;
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn event(seq: i64, size: usize) -> stophammer::event::Event {
    let track = stophammer::model::Track {
        track_guid: format!("track-{seq}"),
        feed_guid: "podcast-guid".into(),
        title: format!("Track {seq}"),
        title_lower: format!("track {seq}"),
        pub_date: None,
        duration_secs: None,
        enclosure_url: Some(format!("https://example.com/{seq}.mp3")),
        enclosure_type: Some("audio/mpeg".into()),
        enclosure_bytes: None,
        track_number: Some(seq),
        season: None,
        image_url: None,
        publisher: None,
        language: None,
        explicit: false,
        description: Some("x".repeat(size)),
        track_artist: Some("Artist".into()),
        track_artist_sort: None,
        hidden: false,
        created_at: 1,
        updated_at: 1,
    };
    let payload = stophammer::event::TrackUpsertedPayload {
        track,
        routes: vec![],
        value_time_splits: vec![],
    };
    let payload_json = serde_json::to_string(&payload).expect("serialize music event payload");
    stophammer::event::Event {
        event_id: format!("evt-{seq}"),
        event_type: stophammer::event::EventType::TrackUpserted,
        payload: stophammer::event::EventPayload::TrackUpserted(payload),
        subject_guid: "podcast-guid".into(),
        signed_by: "primary-key".into(),
        signature: "signature".into(),
        seq,
        created_at: 1,
        warnings: vec![],
        payload_json,
    }
}

fn seed_peer(db: &std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>, key: &str, url: &str) {
    let conn = db.lock().expect("lock test database");
    let now = stophammer::db::unix_now();
    conn.execute(
        "INSERT INTO peer_nodes (node_pubkey, node_url, discovered_at, consecutive_failures, last_push_at) VALUES (?1, ?2, ?3, 0, ?3)",
        params![key, url, now],
    )
    .expect("seed peer");
}

fn queue_events(
    db: &std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>,
    url: &str,
    events: &[stophammer::event::Event],
) {
    let pool = common::wrap_pool(Arc::clone(db));
    let subscribers = Arc::new(RwLock::new(HashMap::from([("peer".into(), url.into())])));
    seed_peer(db, "peer", url);
    Arc::new(stophammer::api::PushQueue::default()).enqueue(
        &pool,
        &reqwest::Client::new(),
        &subscribers,
        events,
    );
}

async fn requests(server: &MockServer, expected: usize) -> Vec<wiremock::Request> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let received = server.received_requests().await.expect("read requests");
            if received.len() >= expected {
                return received;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("push requests arrived")
}

async fn requests_with_events(
    server: &MockServer,
    expected_events: usize,
) -> Vec<wiremock::Request> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let received = server.received_requests().await.expect("read requests");
            let event_count = received
                .iter()
                .map(|request| {
                    let body: Value = serde_json::from_slice(&request.body).expect("push JSON");
                    body["events"].as_array().expect("event list").len()
                })
                .sum::<usize>();
            if event_count >= expected_events {
                return received;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("push batches arrived")
}

#[tokio::test]
async fn a_long_podcast_pushes_in_batches() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sync/push"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "applied": 1, "rejected": 0, "duplicate": 0
        })))
        .mount(&server)
        .await;
    let db = common::test_db_arc();
    let events = (1..=5_000).map(|seq| event(seq, 1_600)).collect::<Vec<_>>();
    queue_events(&db, &format!("{}/sync/push", server.uri()), &events);
    let requests = requests_with_events(&server, 5_000).await;
    let mut total = 0;
    let mut total_bytes = 0;
    for request in requests {
        assert!(request.body.len() <= stophammer::community::MAX_PUSH_BODY_BYTES);
        total_bytes += request.body.len();
        let body: Value = serde_json::from_slice(&request.body).expect("push JSON");
        let events = body["events"].as_array().expect("event list");
        assert!(events.len() <= stophammer::community::MAX_PUSH_EVENTS);
        total += events.len();
    }
    assert_eq!(total, 5_000);
    assert!(total_bytes >= 16 * 1024 * 1024);
    let failures: i64 = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT consecutive_failures FROM peer_nodes WHERE node_pubkey = 'peer'",
            [],
            |row| row.get(0),
        )
        .expect("peer failures");
    assert_eq!(failures, 0);
}

#[tokio::test]
async fn two_writes_push_in_sequence() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sync/push"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "applied": 1, "rejected": 0, "duplicate": 0
        })))
        .mount(&server)
        .await;
    let db = common::test_db_arc();
    let pool = common::wrap_pool(Arc::clone(&db));
    let url = format!("{}/sync/push", server.uri());
    seed_peer(&db, "peer", &url);
    let subscribers = Arc::new(RwLock::new(HashMap::from([("peer".into(), url)])));
    let queue = Arc::new(stophammer::api::PushQueue::default());
    let client = reqwest::Client::new();
    let first = vec![event(1, 1)];
    let second = vec![event(2, 1)];
    queue.enqueue(&pool, &client, &subscribers, &first);
    queue.enqueue(&pool, &client, &subscribers, &second);
    let requests = requests(&server, 2).await;
    let seqs = requests
        .into_iter()
        .map(|request| {
            let body: Value = serde_json::from_slice(&request.body).expect("push JSON");
            body["events"][0]["seq"].as_i64().expect("event seq")
        })
        .collect::<Vec<_>>();
    assert_eq!(seqs, vec![1, 2]);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the test checks push refusal and poll recovery in one scenario"
)]
async fn a_gap_gets_409_and_the_poll_fills_it() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sync/push"))
        .respond_with(ResponseTemplate::new(409))
        .expect(1)
        .mount(&server)
        .await;
    let db = common::test_db_arc();
    let events = vec![event(2, 1)];
    queue_events(&db, &format!("{}/sync/push", server.uri()), &events);
    let _ = requests(&server, 1).await;
    let failures: i64 = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT consecutive_failures FROM peer_nodes WHERE node_pubkey = 'peer'",
            [],
            |row| row.get(0),
        )
        .expect("peer failures");
    assert_eq!(failures, 0);

    let pool = common::wrap_pool(Arc::clone(&db));
    let state = Arc::new(stophammer::community::CommunityState {
        db: pool,
        primary_pubkey_hex: "primary-key".into(),
        last_push_at: Arc::new(std::sync::atomic::AtomicI64::new(0)),
        sse_registry: None,
    });
    let app = stophammer::community::build_community_push_router(state);
    let response = app
        .clone()
        .oneshot(
            Request::post("/sync/push")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"prev_seq":1,"events":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), http::StatusCode::CONFLICT);
    let response = app
        .clone()
        .oneshot(
            Request::post("/sync/push")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"prev_seq":0,"events":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), http::StatusCode::OK);
    let response = app
        .clone()
        .oneshot(
            Request::post("/sync/push")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"events":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), http::StatusCode::OK);
    db.lock().unwrap().execute(
        "INSERT OR REPLACE INTO node_sync_state (node_pubkey, last_seq, last_seen_at) VALUES ('primary_sync_cursor', 1, 1)",
        [],
    ).unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::post("/sync/push")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"prev_seq":0,"events":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), http::StatusCode::OK);
    db.lock()
        .unwrap()
        .execute(
            "DELETE FROM node_sync_state WHERE node_pubkey = 'primary_sync_cursor'",
            [],
        )
        .unwrap();

    let signer = common::temp_signer("adr0112-gap-poll");
    let payload = stophammer::event::FeedRetiredPayload {
        feed_guid: "podcast-guid".into(),
        reason: None,
    };
    let payload_json = serde_json::to_string(&payload).unwrap();
    let (signed_by, signature) = signer.sign_event(
        "event-2",
        &stophammer::event::EventType::FeedRetired,
        &payload_json,
        "podcast-guid",
        1_700_000_000,
        2,
    );
    let event = stophammer::event::Event {
        event_id: "event-2".into(),
        event_type: stophammer::event::EventType::FeedRetired,
        payload: stophammer::event::EventPayload::FeedRetired(payload),
        subject_guid: "podcast-guid".into(),
        signed_by,
        signature,
        seq: 2,
        created_at: 1_700_000_000,
        warnings: vec![],
        payload_json,
    };
    Mock::given(method("POST"))
        .and(path("/sync/register"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/sync/events"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "events": [event], "has_more": false, "next_seq": 2
        })))
        .mount(&server)
        .await;
    let config = stophammer::community::CommunityConfig {
        primary_url: server.uri(),
        node_address: "http://localhost:9999".into(),
        poll_interval_secs: 1,
        push_timeout_secs: 0,
    };
    let poll_db = common::wrap_pool(Arc::clone(&db));
    let poll_signer = Arc::new(common::temp_signer("adr0112-gap-community"));
    let last_push_at = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let poll_task = tokio::spawn(stophammer::community::run_community_sync(
        config,
        poll_db,
        poll_signer,
        last_push_at,
        None,
    ));
    tokio::time::sleep(Duration::from_millis(300)).await;
    poll_task.abort();
    let _ = poll_task.await;
    let cursor: i64 = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT last_seq FROM node_sync_state WHERE node_pubkey = 'primary_sync_cursor'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cursor, 2);
}

#[tokio::test]
async fn a_large_event_comes_through_the_poll() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/sync/push"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "applied": 1, "rejected": 0, "duplicate": 0
        })))
        .mount(&server)
        .await;
    let db = common::test_db_arc();
    let signer = common::temp_signer("adr0112-large-event");
    let payload = stophammer::event::FeedRetiredPayload {
        feed_guid: "large-feed-guid".into(),
        reason: Some("x".repeat(1_100_000)),
    };
    let payload_json = serde_json::to_string(&payload).unwrap();
    let created_at = 1_700_000_000;
    let (signed_by, signature) = signer.sign_event(
        "large-event",
        &stophammer::event::EventType::FeedRetired,
        &payload_json,
        "large-feed-guid",
        created_at,
        1,
    );
    let events = vec![stophammer::event::Event {
        event_id: "large-event".into(),
        event_type: stophammer::event::EventType::FeedRetired,
        payload: stophammer::event::EventPayload::FeedRetired(payload),
        subject_guid: "large-feed-guid".into(),
        signed_by,
        signature,
        seq: 1,
        created_at,
        warnings: vec![],
        payload_json,
    }];
    queue_events(&db, &format!("{}/sync/push", server.uri()), &events);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server.received_requests().await.unwrap().is_empty());

    Mock::given(method("POST"))
        .and(path("/sync/register"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/sync/events"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "events": [events[0]], "has_more": false, "next_seq": 1
        })))
        .mount(&server)
        .await;
    let config = stophammer::community::CommunityConfig {
        primary_url: server.uri(),
        node_address: "http://localhost:9999".into(),
        poll_interval_secs: 1,
        push_timeout_secs: 0,
    };
    let pool = common::wrap_pool(Arc::clone(&db));
    let community_signer = Arc::new(common::temp_signer("adr0112-large-community"));
    let last_push_at = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let poll_task = tokio::spawn(stophammer::community::run_community_sync(
        config,
        pool,
        community_signer,
        last_push_at,
        None,
    ));
    tokio::time::sleep(Duration::from_millis(300)).await;
    poll_task.abort();
    let _ = poll_task.await;
    let cursor: i64 = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT last_seq FROM node_sync_state WHERE node_pubkey = 'primary_sync_cursor'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cursor, 1);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the test builds signed feed and track events for the batch apply"
)]
async fn a_batch_rebuilds_the_search_one_time() {
    use stophammer::event::{EventPayload, EventType, FeedUpsertedPayload, TrackUpsertedPayload};
    use stophammer::model::{Feed, Track};

    fn signed_event<T: serde::Serialize>(
        signer: &stophammer::signing::NodeSigner,
        event_id: &str,
        event_type: EventType,
        payload: EventPayload,
        payload_value: &T,
        subject_guid: &str,
        seq: i64,
    ) -> stophammer::event::Event {
        let payload_json = serde_json::to_string(payload_value).unwrap();
        let created_at = 1_700_000_000;
        let (signed_by, signature) = signer.sign_event(
            event_id,
            &event_type,
            &payload_json,
            subject_guid,
            created_at,
            seq,
        );
        stophammer::event::Event {
            event_id: event_id.into(),
            event_type,
            payload,
            subject_guid: subject_guid.into(),
            signed_by,
            signature,
            seq,
            created_at,
            warnings: vec![],
            payload_json,
        }
    }

    let db = common::test_db_pool_memory();
    {
        let conn = db.writer().lock().unwrap();
        conn.execute_batch(
            "CREATE TABLE feed_rebuilds (count INTEGER NOT NULL);
             INSERT INTO feed_rebuilds VALUES (0);
             CREATE TRIGGER count_feed_rebuilds AFTER INSERT ON search_entities
             WHEN NEW.entity_type = 'feed' BEGIN
               UPDATE feed_rebuilds SET count = count + 1;
             END;",
        )
        .unwrap();
    }
    let signer = common::temp_signer("adr0112-batch-rebuild");
    let feed = Feed {
        feed_guid: "podcast-guid".into(),
        feed_url: "https://example.com/podcast.xml".into(),
        title: "Podcast".into(),
        title_lower: "podcast".into(),
        description: None,
        image_url: None,
        publisher: None,
        language: None,
        explicit: false,
        itunes_type: None,
        release_artist: Some("Artist".into()),
        release_artist_sort: None,
        release_date: None,
        release_kind: None,
        episode_count: 5,
        newest_item_at: None,
        oldest_item_at: None,
        created_at: 1_700_000_000,
        updated_at: 1_700_000_000,
        raw_medium: Some("music".into()),
        last_build_date: None,
        release_artist_source: None,
    };
    let mut renamed_feed = feed.clone();
    renamed_feed.title = "Podcast renamed".into();
    renamed_feed.title_lower = "podcast renamed".into();
    let feed_payload = FeedUpsertedPayload { feed, reason: None };
    let mut events = vec![signed_event(
        &signer,
        "feed-event",
        EventType::FeedUpserted,
        EventPayload::FeedUpserted(feed_payload.clone()),
        &feed_payload,
        "podcast-guid",
        1,
    )];
    for seq in 2..=6 {
        let track = Track {
            track_guid: format!("track-{seq}"),
            feed_guid: "podcast-guid".into(),
            title: format!("Track {seq}"),
            title_lower: format!("track {seq}"),
            pub_date: None,
            duration_secs: None,
            enclosure_url: None,
            enclosure_type: None,
            enclosure_bytes: None,
            track_number: Some(seq - 1),
            season: None,
            image_url: None,
            publisher: None,
            language: None,
            explicit: false,
            description: None,
            track_artist: Some("Artist".into()),
            track_artist_sort: None,
            hidden: false,
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
        };
        let payload = TrackUpsertedPayload {
            track,
            routes: vec![],
            value_time_splits: vec![],
        };
        events.push(signed_event(
            &signer,
            &format!("track-event-{seq}"),
            EventType::TrackUpserted,
            EventPayload::TrackUpserted(payload.clone()),
            &payload,
            "podcast-guid",
            seq,
        ));
    }
    let summary = stophammer::apply::apply_events(db.clone(), events, None).await;
    assert_eq!(summary.applied, 6);
    assert_eq!(summary.rejected, 0);
    let conn = db.reader().unwrap();
    let rebuilds: i64 = conn
        .query_row("SELECT count FROM feed_rebuilds", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rebuilds, 1);
    drop(conn);

    // A batch with only a feed event also rebuilds the search rows of its
    // feed one time.
    let renamed_payload = FeedUpsertedPayload {
        feed: renamed_feed,
        reason: None,
    };
    let feed_only = vec![signed_event(
        &signer,
        "feed-event-renamed",
        EventType::FeedUpserted,
        EventPayload::FeedUpserted(renamed_payload.clone()),
        &renamed_payload,
        "podcast-guid",
        7,
    )];
    let summary = stophammer::apply::apply_events(db.clone(), feed_only, None).await;
    assert_eq!(summary.applied, 1);
    let conn = db.reader().unwrap();
    let rebuilds: i64 = conn
        .query_row("SELECT count FROM feed_rebuilds", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rebuilds, 2, "a feed event alone must rebuild its feed");
}
