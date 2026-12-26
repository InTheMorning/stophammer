mod common;

use std::sync::{Arc, Mutex};

use axum::{Router, body::Body};
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use stophammer::{
    api::{AppState, build_readonly_router, build_router},
    apply, db,
    event::{Event, EventPayload},
    model::ValueTimeSplit,
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0136-crawl-token";
const ADMIN_TOKEN: &str = "adr0136-admin-token";
const FEED_GUID: &str = "adr0136-feed";
const TRACK_GUID: &str = "adr0136-episode";
const FEED_URL: &str = "https://a.example/adr0136.xml";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<AppState> {
    let signer = Arc::new(common::temp_signer("adr0136-signer"));
    Arc::new(AppState {
        db: common::wrap_pool(db),
        chain: Arc::new(verify::build_chain(
            &verify::ChainSpec {
                names: vec!["content_hash".to_owned()],
            },
            TOKEN.to_owned(),
        )),
        node_pubkey_hex: signer.pubkey_hex().to_owned(),
        signer,
        admin_token: ADMIN_TOKEN.to_owned(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::default(),
        push_queue: Arc::default(),
        sse_registry: Arc::default(),
        skip_ssrf_validation: true,
        groups: Arc::default(),
        list_copies: stophammer::query::ListCopies::default(),
    })
}

fn remote_split(start: f64, remote_item_guid: &str) -> Value {
    json!({
        "form": "remote",
        "start_time_secs": start,
        "duration_secs": 30,
        "remote_feed_guid": "remote-feed",
        "remote_item_guid": remote_item_guid
    })
}

fn track(title: &str, splits: &Value) -> Value {
    json!({
        "track_guid": TRACK_GUID,
        "title": title,
        "pub_date": 1_700_000_000,
        "duration_secs": 400,
        "explicit": false,
        "value_time_splits": splits
    })
}

fn submission(splits: &Value) -> Value {
    json!({
        "canonical_url": FEED_URL,
        "source_url": FEED_URL,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": "adr0136-body-1",
        "feed_data": {
            "feed_guid": FEED_GUID,
            "title": "ADR 0136 Feed",
            "raw_medium": "music",
            "explicit": false,
            "author_name": "Some Artist",
            "tracks": [track("Episode", splits)]
        }
    })
}

fn titles(entries: &Value) -> Value {
    json!([{ "track_guid": TRACK_GUID, "titles": entries }])
}

fn one_title(position: usize, title: &str) -> Value {
    titles(&json!([{ "position": position, "title": title }]))
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    payload: Option<&Value>,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("Content-Type", "application/json")
        .header("X-Admin-Token", ADMIN_TOKEN)
        .body(payload.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .expect("build request");
    let response = app.clone().oneshot(request).await.expect("send request");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("parse response")
    };
    (status, body)
}

async fn ingest(app: &Router, payload: &Value) {
    let (status, body) = call(app, Method::POST, "/ingest/feed", Some(payload)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["accepted"], true, "{body}");
    assert_eq!(body["no_change"], false, "{body}");
}

async fn read_track(app: &Router, feed_guid: &str) -> Value {
    let uri = format!(
        "/v1/feeds/{feed_guid}/tracks/{TRACK_GUID}?include=value_time_splits,local_value_time_splits"
    );
    let (status, body) = call(app, Method::GET, &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["data"].clone()
}

fn events(db: &Mutex<rusqlite::Connection>) -> Vec<Event> {
    db::get_events_since(&db.lock().expect("lock database"), 0, 10_000).expect("read events")
}

fn upserts(events: &[Event]) -> Vec<&stophammer::event::TrackUpsertedPayload> {
    events
        .iter()
        .filter_map(|event| match &event.payload {
            EventPayload::TrackUpserted(payload) => Some(payload),
            _ => None,
        })
        .collect()
}

fn stored_splits(db: &Mutex<rusqlite::Connection>, feed_guid: &str) -> Vec<ValueTimeSplit> {
    db::get_value_time_splits_for_feed_track(
        &db.lock().expect("lock database"),
        feed_guid,
        TRACK_GUID,
    )
    .expect("read stored splits")
}

#[tokio::test]
async fn the_read_gives_the_chapter_title_at_its_position() {
    let app = build_router(state(common::test_db_arc()));
    let mut request = submission(&json!([
        remote_split(0.0, "first"),
        remote_split(10.25, "second")
    ]));
    request["chapter_titles"] = one_title(1, "  Second song  ");
    ingest(&app, &request).await;

    let data = read_track(&app, FEED_GUID).await;
    let rows = data["value_time_splits"].as_array().expect("split list");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["position"], 0);
    assert_eq!(rows[0].get("chapter_title"), Some(&Value::Null));
    assert_eq!(rows[1]["position"], 1);
    assert_eq!(rows[1]["chapter_title"], "Second song");
    assert_eq!(rows[1].get("remote_track_title"), Some(&Value::Null));
}

#[tokio::test]
async fn unknown_chapters_keep_the_title_when_the_split_moves() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let target = remote_split(10.25, "target");
    let mut request = submission(&json!([target]));
    request["chapter_titles"] = one_title(0, "Stored title");
    ingest(&app, &request).await;

    let mut request = submission(&json!([target]));
    request["content_hash"] = json!("adr0136-body-2");
    request["feed_data"]["tracks"][0]["title"] = json!("Edited episode");
    ingest(&app, &request).await;
    assert_eq!(
        stored_splits(&db, FEED_GUID)[0].chapter_title.as_deref(),
        Some("Stored title")
    );

    request["content_hash"] = json!("adr0136-body-3");
    request["feed_data"]["tracks"][0]["value_time_splits"] =
        json!([remote_split(0.0, "first"), target]);
    ingest(&app, &request).await;
    let splits = stored_splits(&db, FEED_GUID);
    assert_eq!(splits[0].chapter_title, None);
    assert_eq!(splits[1].position, 1);
    assert_eq!(splits[1].chapter_title.as_deref(), Some("Stored title"));

    request["content_hash"] = json!("adr0136-body-4");
    request["feed_data"]["tracks"][0]["value_time_splits"][1]["remote_item_guid"] =
        json!("different");
    ingest(&app, &request).await;
    assert_eq!(stored_splits(&db, FEED_GUID)[1].chapter_title, None);
}

#[tokio::test]
async fn equal_splits_keep_their_own_titles() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let split = remote_split(10.0, "target");
    let mut request = submission(&json!([split, split, split]));
    request["chapter_titles"] = titles(&json!([
        { "position": 1, "title": "Second title" },
        { "position": 2, "title": "Third title" },
    ]));
    ingest(&app, &request).await;
    let before = events(&db).len();

    request
        .as_object_mut()
        .expect("request object")
        .remove("chapter_titles");
    request["force_reingest"] = json!(true);
    ingest(&app, &request).await;
    let stored: Vec<_> = stored_splits(&db, FEED_GUID)
        .into_iter()
        .map(|split| split.chapter_title)
        .collect();
    assert_eq!(
        stored,
        [
            None,
            Some("Second title".into()),
            Some("Third title".into())
        ]
    );
    assert_eq!(events(&db).len(), before);
}

#[tokio::test]
async fn a_change_of_only_the_rel_of_a_remote_item_writes_an_event() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let mut request = submission(&json!([]));
    request["feed_data"]["tracks"][0]["remote_items"] = json!([{
        "position": 0,
        "remote_feed_guid": "remote-feed",
        "rel": "first"
    }]);
    ingest(&app, &request).await;
    let before = events(&db).len();

    request["force_reingest"] = json!(true);
    request["feed_data"]["tracks"][0]["remote_items"][0]["rel"] = json!("second");
    ingest(&app, &request).await;
    let after = events(&db);
    let changed: Vec<_> = after[before..]
        .iter()
        .filter_map(|event| match &event.payload {
            EventPayload::TrackRemoteItemsReplaced(payload) => Some(payload),
            _ => None,
        })
        .collect();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].remote_items[0].rel.as_deref(), Some("second"));
}

#[tokio::test]
async fn empty_chapters_remove_the_title() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let mut request = submission(&json!([remote_split(10.0, "target")]));
    request["chapter_titles"] = one_title(0, "Stored title");
    ingest(&app, &request).await;
    assert_eq!(
        stored_splits(&db, FEED_GUID)[0].chapter_title.as_deref(),
        Some("Stored title")
    );

    request["force_reingest"] = json!(true);
    request["chapter_titles"] = titles(&json!([]));
    ingest(&app, &request).await;
    assert_eq!(stored_splits(&db, FEED_GUID)[0].chapter_title, None);
}

#[tokio::test]
async fn a_title_change_writes_one_event_and_an_equal_ingest_writes_none() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let mut request = submission(&json!([remote_split(10.0, "target")]));
    request["chapter_titles"] = one_title(0, "First title");
    ingest(&app, &request).await;
    let before = events(&db).len();

    request["force_reingest"] = json!(true);
    request["chapter_titles"] = one_title(0, "New title");
    ingest(&app, &request).await;
    let updated = events(&db);
    assert_eq!(updated.len(), before + 1);
    let changed = upserts(&updated[before..]);
    assert_eq!(changed.len(), 1);
    assert_eq!(
        changed[0].value_time_splits[0].chapter_title.as_deref(),
        Some("New title")
    );
    assert_eq!(
        stored_splits(&db, FEED_GUID)[0].chapter_title.as_deref(),
        Some("New title")
    );

    ingest(&app, &request).await;
    assert_eq!(events(&db).len(), updated.len());
}

#[tokio::test]
async fn title_length_is_measured_in_characters_after_trimming() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let limit = "é".repeat(500);
    let mut request = submission(&json!([
        remote_split(0.0, "first"),
        remote_split(10.0, "second"),
        remote_split(20.0, "third"),
    ]));
    request["chapter_titles"] = titles(&json!([
        { "position": 0, "title": "   " },
        { "position": 1, "title": "é".repeat(501) },
        { "position": 2, "title": format!(" {limit} ") },
    ]));
    ingest(&app, &request).await;

    let splits = stored_splits(&db, FEED_GUID);
    assert_eq!(splits[0].chapter_title, None);
    assert_eq!(splits[1].chapter_title, None);
    assert_eq!(splits[2].chapter_title.as_deref(), Some(limit.as_str()));
}

#[tokio::test]
async fn titles_for_local_splits_and_unknown_positions_or_tracks_are_ignored() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let mut request = submission(&json!([
        {
            "form": "local",
            "start_time_secs": 0.0,
            "recipients": [{ "route_type": "node", "address": "02-alice", "split": 100, "fee": false }]
        },
        remote_split(10.0, "target"),
    ]));
    request["chapter_titles"] = titles(&json!([
        { "position": 0, "title": "Local title" },
        { "position": 2, "title": "Unknown position" },
    ]));
    request["chapter_titles"]
        .as_array_mut()
        .expect("episode list")
        .push(json!({
            "track_guid": "unknown",
            "titles": [{ "position": 1, "title": "Unknown track" }]
        }));
    ingest(&app, &request).await;

    let splits = stored_splits(&db, FEED_GUID);
    assert_eq!(splits.len(), 2);
    assert!(splits.iter().all(|split| split.chapter_title.is_none()));
    let data = read_track(&app, FEED_GUID).await;
    assert!(data["local_value_time_splits"][0].is_object());
    assert!(
        data["local_value_time_splits"][0]
            .get("chapter_title")
            .is_none()
    );
}

#[tokio::test]
async fn the_community_read_gives_null_from_an_old_payload_and_the_title_from_a_new_payload() {
    let primary = common::test_db_arc();
    let app = build_router(state(Arc::clone(&primary)));
    let mut request = submission(&json!([remote_split(10.0, "target")]));
    ingest(&app, &request).await;

    let replica = state(common::test_db_arc());
    let read_app = build_readonly_router(Arc::clone(&replica));
    let initial = events(&primary);
    for event in &initial {
        if matches!(event.payload, EventPayload::TrackUpserted(_)) {
            let signed: Value = serde_json::from_str(&event.payload_json).expect("parse event");
            assert!(
                signed["value_time_splits"][0]
                    .get("chapter_title")
                    .is_none()
            );
        }
        apply::apply_single_event(&replica.db, event).expect("apply initial event");
    }
    let data = read_track(&read_app, FEED_GUID).await;
    assert_eq!(
        data["value_time_splits"][0].get("chapter_title"),
        Some(&Value::Null)
    );

    request["force_reingest"] = json!(true);
    request["chapter_titles"] = one_title(0, "Replicated title");
    ingest(&app, &request).await;
    for event in &events(&primary)[initial.len()..] {
        apply::apply_single_event(&replica.db, event).expect("apply title event");
    }
    let data = read_track(&read_app, FEED_GUID).await;
    assert_eq!(
        data["value_time_splits"][0]["chapter_title"],
        "Replicated title"
    );
}

#[tokio::test]
async fn a_feed_guid_change_keeps_the_title() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let splits = json!([remote_split(10.0, "target")]);
    let mut request = submission(&splits);
    request["chapter_titles"] = one_title(0, "Stored title");
    ingest(&app, &request).await;
    let before = events(&db).len();

    let mut request = submission(&splits);
    let new_guid = "adr0136-new-feed";
    request["feed_data"]["feed_guid"] = json!(new_guid);
    request["content_hash"] = json!("adr0136-body-2");
    ingest(&app, &request).await;
    assert_eq!(
        stored_splits(&db, new_guid)[0].chapter_title.as_deref(),
        Some("Stored title")
    );

    let after = events(&db);
    let changed = upserts(&after[before..]);
    assert_eq!(changed.len(), 1);
    let split = &changed[0].value_time_splits[0];
    assert_eq!(split.source_feed_guid, new_guid);
    assert_eq!(split.chapter_title.as_deref(), Some("Stored title"));
}

#[tokio::test]
async fn only_the_last_item_with_a_repeated_guid_has_a_track_event() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let mut request = submission(&json!([]));
    request["feed_data"]["tracks"] = json!([
        track("First item", &json!([remote_split(0.0, "first")])),
        track("Last item", &json!([remote_split(10.0, "last")])),
    ]);
    request["chapter_titles"] = one_title(0, "Last item chapter");
    ingest(&app, &request).await;

    let initial = events(&db);
    let changed = upserts(&initial);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].track.title, "Last item");
    let splits = stored_splits(&db, FEED_GUID);
    assert_eq!(splits.len(), 1);
    assert_eq!(splits[0].remote_item_guid.as_deref(), Some("last"));
    assert_eq!(
        splits[0].chapter_title.as_deref(),
        Some("Last item chapter")
    );
    assert_eq!(
        changed[0].value_time_splits[0].remote_item_guid,
        splits[0].remote_item_guid
    );
    assert_eq!(
        changed[0].value_time_splits[0].chapter_title,
        splits[0].chapter_title
    );

    request["force_reingest"] = json!(true);
    ingest(&app, &request).await;
    assert_eq!(events(&db).len(), initial.len());
}

#[tokio::test]
async fn an_enclosure_patch_keeps_the_title_in_the_track_event() {
    let db = common::test_db_arc();
    let app = build_router(state(Arc::clone(&db)));
    let mut request = submission(&json!([remote_split(10.0, "target")]));
    request["chapter_titles"] = one_title(0, "Stored title");
    ingest(&app, &request).await;
    let before = events(&db).len();

    let enclosure = "https://cdn.example.com/new.mp3";
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/tracks/{TRACK_GUID}"),
        Some(&json!({ "enclosure_url": enclosure })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let after = events(&db);
    let changed = upserts(&after[before..]);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].track.enclosure_url.as_deref(), Some(enclosure));
    assert_eq!(
        changed[0].value_time_splits[0].chapter_title.as_deref(),
        Some("Stored title")
    );
}
