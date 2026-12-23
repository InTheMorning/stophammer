// Issue-WRITE-AMP: an ingest writes an event only for a layer that changed.
//
// Audit of 2026-12-22: the compare of a claim layer read the stored rows and
// the new rows by position, and the two lists had different sequences. A
// layer with no change then counted as changed.
//
// ADR 0116 owns the rule for the seven source layers. The tests at the end of
// this file guard its Decision items 1 to 3.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use stophammer::event::EventType;
use tower::ServiceExt;

fn test_app_state_with_crawl_token(
    db: Arc<Mutex<rusqlite::Connection>>,
    crawl_token: &str,
) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-write-amp-claims-signer"));
    let pubkey = signer.pubkey_hex().to_string();

    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, crawl_token.to_string());

    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-admin-token".into(),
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

async fn body_json(resp: axum::response::Response) -> serde_json::Value {
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("parse json")
}

async fn ingest(app: axum::Router, payload: &serde_json::Value) {
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ingest/feed")
                .header("Content-Type", "application/json")
                .body(Body::from(serde_json::to_vec(payload).expect("serialize")))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = resp.status();
    let body = body_json(resp).await;
    assert!(
        status.is_success(),
        "ingest must succeed, got {status}: {body}"
    );
}

/// A feed with each text field and two tracks. The track GUIDs are not in
/// alphabetical sequence, so the body order and the stored order differ.
fn payload(crawl_token: &str, content_hash: &str) -> serde_json::Value {
    let track = |guid: &str, title: &str| {
        serde_json::json!({
            "track_guid": guid,
            "title": title,
            "pub_date": 1_672_732_800,
            "description": "A track text",
            "language": "en",
            "image_url": "https://example.com/track.jpg",
            "enclosure_url": format!("https://example.com/{guid}.mp3"),
            "enclosure_type": "audio/mpeg",
            "explicit": false,
            "payment_routes": [],
            "value_time_splits": []
        })
    };
    serde_json::json!({
        "canonical_url": "https://example.com/write-amp-claims.xml",
        "source_url": "https://example.com/write-amp-claims.xml",
        "crawl_token": crawl_token,
        "http_status": 200,
        "content_hash": content_hash,
        "feed_data": {
            "feed_guid": "write-amp-claims",
            "title": "Claim Layers Album",
            "description": "A feed text",
            "language": "en",
            "image_url": "https://example.com/cover.jpg",
            "author_name": "Mara Quell",
            "raw_medium": "music",
            "explicit": false,
            "pub_date": 1_672_732_800,
            "last_build_date": 1_790_071_200,
            "tracks": [track("zz-track", "Second Name"), track("aa-track", "First Name")]
        }
    })
}

fn event_counts(db: &Arc<Mutex<rusqlite::Connection>>) -> Vec<(String, i64)> {
    let conn = db.lock().expect("lock db");
    let mut stmt = conn
        .prepare("SELECT event_type, COUNT(*) FROM events GROUP BY event_type ORDER BY event_type")
        .expect("prepare");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

#[tokio::test]
async fn a_second_ingest_of_the_same_feed_data_writes_no_event() {
    let crawl_token = "write-amp-claims-token";
    let db = common::test_db_arc();
    let state = test_app_state_with_crawl_token(Arc::clone(&db), crawl_token);

    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &payload(crawl_token, "hash-1"),
    )
    .await;
    let first = event_counts(&db);
    assert!(!first.is_empty(), "the first ingest writes events");

    // The content hash changes, as it does for a body with a new build
    // time, so the node compares each layer.
    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &payload(crawl_token, "hash-2"),
    )
    .await;

    assert_eq!(
        event_counts(&db),
        first,
        "Issue-WRITE-AMP: a layer with no change writes no event"
    );
}

/// The replace event and the table of each source layer (ADR 0116 item 3).
const SOURCE_LAYERS: [(EventType, &str); 7] = [
    (
        EventType::SourceContributorClaimsReplaced,
        "source_contributor_claims",
    ),
    (EventType::SourceEntityIdsReplaced, "source_entity_ids"),
    (EventType::SourceEntityLinksReplaced, "source_entity_links"),
    (
        EventType::SourceReleaseClaimsReplaced,
        "source_release_claims",
    ),
    (
        EventType::SourceItemEnclosuresReplaced,
        "source_item_enclosures",
    ),
    (
        EventType::SourceItemTranscriptsReplaced,
        "source_item_transcripts",
    ),
    (
        EventType::SourcePlatformClaimsReplaced,
        "source_platform_claims",
    ),
];

/// Tells if ADR 0116 applies to an event type.
///
/// The match has no wildcard, so a new event type does not compile until its
/// author decides. Add a new source layer to `SOURCE_LAYERS`. Name an
/// exception in ADR 0116 item 3.
const fn is_source_layer(event_type: &EventType) -> bool {
    match event_type {
        EventType::SourceContributorClaimsReplaced
        | EventType::SourceEntityIdsReplaced
        | EventType::SourceEntityLinksReplaced
        | EventType::SourceReleaseClaimsReplaced
        | EventType::SourceItemEnclosuresReplaced
        | EventType::SourceItemTranscriptsReplaced
        | EventType::SourcePlatformClaimsReplaced => true,
        // First the exceptions of ADR 0116 item 3, which are replace events
        // with no `observed_at`. Then the types that are not replace events.
        EventType::RoutesReplaced
        | EventType::FeedRoutesReplaced
        | EventType::FeedRemoteItemsReplaced
        | EventType::TrackRemoteItemsReplaced
        | EventType::FeedListValueReplaced
        | EventType::LiveEventsReplaced
        | EventType::FeedUpserted
        | EventType::FeedRetired
        | EventType::TrackUpserted
        | EventType::TrackRemoved
        | EventType::ArtistUpserted
        | EventType::ArtistCreditCreated
        | EventType::FeedUrlObserved
        | EventType::FeedBlocked
        | EventType::FeedUnblocked
        | EventType::FeedCopyObserved
        | EventType::FeedCopyResolved
        | EventType::FeedGuidChanged
        | EventType::FeedGuidChangeObserved
        | EventType::FeedGuidChangeDecided
        | EventType::FeedGuidSuperseded => false,
    }
}

fn event_name(event_type: &EventType) -> String {
    serde_json::to_value(event_type)
        .expect("serialize event type")
        .as_str()
        .expect("event type is a string")
        .to_string()
}

/// A feed with rows in each source layer. The canonical URL is also the self
/// link, so two platform claims have the same platform and URL.
fn all_layers_payload(crawl_token: &str, content_hash: &str) -> serde_json::Value {
    let url = "https://wavlake.com/feed/music/write-amp-claims";
    let mut body = payload(crawl_token, content_hash);
    body["canonical_url"] = url.into();
    body["source_url"] = url.into();
    let feed = &mut body["feed_data"];
    feed["owner_name"] = "Wavlake".into();
    feed["persons"] = serde_json::json!([
        {"position": 0, "name": "Mara Quell", "role": "Vocals", "group_name": "Music",
         "href": null, "img": null},
        {"position": 1, "name": "Abel Finch", "role": "Drums", "group_name": "Music",
         "href": null, "img": null}
    ]);
    feed["entity_ids"] = serde_json::json!([
        {"position": 0, "scheme": "nostr_npub", "value": "npub1zz"},
        {"position": 1, "scheme": "nostr_npub", "value": "npub1aa"}
    ]);
    feed["links"] = serde_json::json!([
        {"position": 0, "link_type": "website", "url": "https://example.com/album",
         "extraction_path": "feed.link"},
        {"position": 1, "link_type": "self_feed", "url": url,
         "extraction_path": "feed.atom:link[@rel='self']"}
    ]);
    for track in feed["tracks"].as_array_mut().expect("tracks") {
        let guid = track["track_guid"].as_str().expect("guid").to_string();
        track["alternate_enclosures"] = serde_json::json!([
            {"position": 1, "url": format!("https://example.com/{guid}.flac"),
             "mime_type": "audio/flac", "bytes": 10, "rel": null, "title": "Lossless",
             "extraction_path": "track.podcast:alternateEnclosure[0]"}
        ]);
        track["transcripts"] = serde_json::json!([
            {"position": 0, "url": format!("https://example.com/{guid}.vtt"),
             "mime_type": "text/vtt", "language": "en", "rel": null}
        ]);
    }
    body
}

/// Each row of each source layer, with `observed_at` and without the row ID.
fn source_rows(conn: &rusqlite::Connection) -> Vec<(&'static str, Vec<String>)> {
    SOURCE_LAYERS
        .iter()
        .map(|(_, table)| {
            let mut stmt = conn
                .prepare(&format!("SELECT * FROM {table}"))
                .expect("prepare");
            let names: Vec<String> = stmt.column_names().map(ToString::to_string).collect();
            let mut rows: Vec<String> = stmt
                .query_map([], |row| {
                    names
                        .iter()
                        .enumerate()
                        .filter(|(_, name)| *name != "id")
                        .map(|(i, name)| Ok(format!("{name}={:?}", row.get_ref(i)?)))
                        .collect::<Result<Vec<_>, _>>()
                        .map(|columns: Vec<String>| columns.join(" "))
                })
                .expect("query")
                .collect::<Result<_, _>>()
                .expect("rows");
            rows.sort();
            (*table, rows)
        })
        .collect()
}

fn layer_event_count(db: &Arc<Mutex<rusqlite::Connection>>, event_type: &EventType) -> i64 {
    db.lock()
        .expect("lock db")
        .query_row(
            "SELECT COUNT(*) FROM events WHERE event_type = ?1",
            [event_name(event_type)],
            |row| row.get(0),
        )
        .expect("count events")
}

#[test]
fn the_list_of_source_layers_is_complete() {
    for (event_type, table) in &SOURCE_LAYERS {
        assert!(is_source_layer(event_type), "ADR 0116 item 3: {table}");
    }
    let conn = common::test_db();
    let mut stmt = conn
        .prepare(
            "SELECT m.name FROM sqlite_master m JOIN pragma_table_info(m.name) c \
             WHERE m.type = 'table' AND m.name LIKE 'source\\_%' ESCAPE '\\' \
             AND c.name = 'observed_at' ORDER BY m.name",
        )
        .expect("prepare");
    let tables: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    let mut listed: Vec<&str> = SOURCE_LAYERS.iter().map(|(_, table)| *table).collect();
    listed.sort_unstable();
    assert_eq!(
        tables, listed,
        "ADR 0116 item 3: add the new source layer to SOURCE_LAYERS, or name its exception"
    );
}

/// ADR 0116 items 1 and 2, for each source layer.
#[tokio::test]
async fn an_equal_layer_writes_no_event_and_keeps_its_rows() {
    let crawl_token = "write-amp-claims-token";
    let db = common::test_db_arc();
    let state = test_app_state_with_crawl_token(Arc::clone(&db), crawl_token);

    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &all_layers_payload(crawl_token, "hash-1"),
    )
    .await;
    for (event_type, table) in &SOURCE_LAYERS {
        assert_eq!(
            layer_event_count(&db, event_type),
            1,
            "first event: {table}"
        );
    }
    let first_events = event_counts(&db);
    let first_rows = source_rows(&db.lock().expect("lock db"));

    // `observed_at` has a resolution of one second.
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &all_layers_payload(crawl_token, "hash-2"),
    )
    .await;

    assert_eq!(
        event_counts(&db),
        first_events,
        "ADR 0116 item 1: an equal layer writes no event"
    );
    assert_eq!(
        source_rows(&db.lock().expect("lock db")),
        first_rows,
        "ADR 0116 item 2: an equal layer keeps its rows and their observed_at"
    );
}

/// ADR 0116 items 1 and 2: a changed layer writes one more event, and a
/// community node gets the rows of the primary.
#[tokio::test]
async fn a_changed_layer_writes_an_event_and_a_community_node_gets_the_same_rows() {
    let crawl_token = "write-amp-claims-token";
    // Each change touches one layer, and the platform change touches two.
    let changes: [(&str, serde_json::Value, &[&str]); 7] = [
        (
            "/feed_data/persons/0/name",
            "Mara Q.".into(),
            &["source_contributor_claims"],
        ),
        (
            "/feed_data/entity_ids/0/value",
            "npub1new".into(),
            &["source_entity_ids"],
        ),
        (
            "/feed_data/links/0/url",
            "https://example.com/new".into(),
            &["source_entity_links"],
        ),
        (
            "/feed_data/last_build_date",
            1_790_071_300.into(),
            &["source_release_claims"],
        ),
        (
            "/feed_data/tracks/0/alternate_enclosures/0/bytes",
            11.into(),
            &["source_item_enclosures"],
        ),
        (
            "/feed_data/tracks/0/transcripts/0/language",
            "de".into(),
            &["source_item_transcripts"],
        ),
        (
            "/feed_data/links/0/url",
            "https://fountain.fm/show/1".into(),
            &["source_entity_links", "source_platform_claims"],
        ),
    ];

    // The cases run at the same time, because each one waits for one second.
    let mut cases = tokio::task::JoinSet::new();
    for (pointer, value, changed_tables) in changes {
        cases.spawn(async move {
            let db = common::test_db_arc();
            let state = test_app_state_with_crawl_token(Arc::clone(&db), crawl_token);
            ingest(
                stophammer::api::build_router(Arc::clone(&state)),
                &all_layers_payload(crawl_token, "hash-1"),
            )
            .await;
            tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
            let mut second_body = all_layers_payload(crawl_token, "hash-2");
            *second_body.pointer_mut(pointer).expect("payload field") = value;
            ingest(
                stophammer::api::build_router(Arc::clone(&state)),
                &second_body,
            )
            .await;

            for (event_type, table) in &SOURCE_LAYERS {
                assert_eq!(
                    layer_event_count(&db, event_type),
                    if changed_tables.contains(table) { 2 } else { 1 },
                    "ADR 0116 item 1: events of {table} after a change of {pointer}"
                );
            }

            let (events, primary_rows) = {
                let conn = db.lock().expect("lock db");
                (
                    stophammer::db::get_events_since(&conn, 0, 1_000).expect("read events"),
                    source_rows(&conn),
                )
            };
            let community = common::test_db_arc();
            let summary = stophammer::apply::apply_events(
                stophammer::db_pool::DbPool::from_writer_only(Arc::clone(&community)),
                events,
                None,
            )
            .await;
            assert_eq!(summary.rejected, 0, "the community node applies each event");
            assert_eq!(
                source_rows(&community.lock().expect("lock db")),
                primary_rows,
                "ADR 0116 item 2: the community rows after a change of {pointer}"
            );
        });
    }
    while let Some(case) = cases.join_next().await {
        case.expect("each case passes");
    }
}

/// ADR 0116 item 1: `role_norm` is in the payload, so a new value of the node
/// writes an event. Item 2 would keep the old value without it.
#[tokio::test]
async fn a_changed_normal_role_writes_an_event() {
    let crawl_token = "write-amp-claims-token";
    let db = common::test_db_arc();
    let state = test_app_state_with_crawl_token(Arc::clone(&db), crawl_token);
    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &all_layers_payload(crawl_token, "hash-1"),
    )
    .await;
    db.lock()
        .expect("lock db")
        .execute(
            "UPDATE source_contributor_claims SET role_norm = 'earlier rule'",
            [],
        )
        .expect("write an earlier normal role");
    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &all_layers_payload(crawl_token, "hash-2"),
    )
    .await;

    assert_eq!(
        layer_event_count(&db, &EventType::SourceContributorClaimsReplaced),
        2,
        "ADR 0116 item 1: a changed role_norm writes an event"
    );
    let earlier: i64 = db
        .lock()
        .expect("lock db")
        .query_row(
            "SELECT COUNT(*) FROM source_contributor_claims WHERE role_norm = 'earlier rule'",
            [],
            |row| row.get(0),
        )
        .expect("count rows");
    assert_eq!(earlier, 0, "the event also replaces the rows");
}

// ── ADR 0134: the removal of the repeated events ─────────────────────────────

const REPLAY_TOKEN: &str = "write-amp-claims-token";
const REPLAY_FEED: &str = "write-amp-claims";

fn sign_event(
    conn: &rusqlite::Connection,
    signer: &stophammer::signing::NodeSigner,
    event_type: &EventType,
    payload: &serde_json::Value,
    subject: &str,
) -> i64 {
    stophammer::db::insert_event(
        conn,
        &uuid::Uuid::new_v4().to_string(),
        event_type,
        &payload.to_string(),
        subject,
        signer,
        common::now(),
        &[],
    )
    .expect("insert event")
    .0
}

/// Writes one more event for each source layer, as a node before ADR 0116 did:
/// a new `observed_at`, and the rows in the opposite sequence.
fn repeat_each_layer(
    conn: &rusqlite::Connection,
    signer: &stophammer::signing::NodeSigner,
    observed_at: i64,
) -> Vec<i64> {
    SOURCE_LAYERS
        .iter()
        .map(|(event_type, table)| {
            let newest: String = conn
                .query_row(
                    "SELECT payload_json FROM events WHERE event_type = ?1 \
                     ORDER BY seq DESC LIMIT 1",
                    [event_name(event_type)],
                    |row| row.get(0),
                )
                .expect("newest payload");
            let mut payload: serde_json::Value = serde_json::from_str(&newest).expect("payload");
            for rows in payload
                .as_object_mut()
                .expect("object")
                .values_mut()
                .filter_map(serde_json::Value::as_array_mut)
            {
                rows.reverse();
                for row in rows {
                    row["observed_at"] = observed_at.into();
                }
            }
            conn.execute(
                &format!("UPDATE {table} SET observed_at = ?1"),
                [observed_at],
            )
            .expect("write the rows of the primary");
            sign_event(conn, signer, event_type, &payload, REPLAY_FEED)
        })
        .collect()
}

/// A primary with three equal events of each layer, then a changed entity ID,
/// then two more events of each layer.
async fn primary_with_repeated_events() -> (
    Arc<Mutex<rusqlite::Connection>>,
    Arc<stophammer::api::AppState>,
    [Vec<i64>; 4],
) {
    let db = common::test_db_arc();
    let state = test_app_state_with_crawl_token(Arc::clone(&db), REPLAY_TOKEN);
    ingest(
        stophammer::api::build_router(Arc::clone(&state)),
        &all_layers_payload(REPLAY_TOKEN, "hash-1"),
    )
    .await;
    let (second, third) = {
        let conn = db.lock().expect("lock db");
        (
            repeat_each_layer(&conn, &state.signer, 2_000),
            repeat_each_layer(&conn, &state.signer, 3_000),
        )
    };
    let mut changed = all_layers_payload(REPLAY_TOKEN, "hash-2");
    changed["feed_data"]["entity_ids"][0]["value"] = "npub1new".into();
    ingest(stophammer::api::build_router(Arc::clone(&state)), &changed).await;
    let (fourth, fifth) = {
        let conn = db.lock().expect("lock db");
        (
            repeat_each_layer(&conn, &state.signer, 4_000),
            repeat_each_layer(&conn, &state.signer, 5_000),
        )
    };
    (db, state, [second, third, fourth, fifth])
}

fn all_events(db: &Arc<Mutex<rusqlite::Connection>>) -> Vec<stophammer::event::Event> {
    stophammer::db::get_events_since(&db.lock().expect("lock db"), 0, 10_000).expect("events")
}

fn remove_repeated(db: &Arc<Mutex<rusqlite::Connection>>) -> usize {
    stophammer::event_log::remove_repeated_events(&mut db.lock().expect("lock db"))
        .expect("remove the repeated events")
}

async fn apply(
    community: &Arc<Mutex<rusqlite::Connection>>,
    events: Vec<stophammer::event::Event>,
) {
    let summary = stophammer::apply::apply_events(
        stophammer::db_pool::DbPool::from_writer_only(Arc::clone(community)),
        events,
        None,
    )
    .await;
    assert_eq!(summary.rejected, 0, "the community node applies each event");
}

#[tokio::test]
async fn the_removal_keeps_the_last_event_of_each_group() {
    let (db, state, [_, third, _, fifth]) = primary_with_repeated_events().await;
    let full = all_events(&db);
    let changed_ids_seq = full
        .iter()
        .filter(|event| event.event_type == EventType::SourceEntityIdsReplaced)
        .nth(3)
        .expect("the changed entity IDs")
        .seq;

    let removed = remove_repeated(&db);

    // Six layers have one group of five events. The entity IDs have a group
    // of three events and a group of three events.
    assert_eq!(removed, 6 * 4 + 2 + 2, "ADR 0134 §1");
    let kept = all_events(&db);
    let mut expected = fifth.clone();
    let ids_layer = SOURCE_LAYERS
        .iter()
        .position(|(event_type, _)| *event_type == EventType::SourceEntityIdsReplaced)
        .expect("entity IDs");
    expected.push(third[ids_layer]);
    expected.sort_unstable();
    assert_eq!(
        kept.iter()
            .filter(|event| is_source_layer(&event.event_type))
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        expected,
        "ADR 0134 §1: the last event of each group stays"
    );
    assert!(changed_ids_seq > third[ids_layer]);
    let other = |events: &[stophammer::event::Event]| {
        events
            .iter()
            .filter(|event| !is_source_layer(&event.event_type))
            .map(|event| (event.seq, event.signature.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(other(&kept), other(&full), "no other event changes");
    assert_eq!(remove_repeated(&db), 0, "a second removal finds no event");

    let highest = full.last().expect("events").seq;
    let next = sign_event(
        &db.lock().expect("lock db"),
        &state.signer,
        &EventType::FeedRetired,
        &serde_json::json!({"feed_guid": "other", "reason": null}),
        "other",
    );
    assert_eq!(next, highest + 1, "ADR 0134 §2: no seq is used again");
}

#[test]
fn a_retired_feed_and_a_changed_guid_end_a_group() {
    let signer = common::temp_signer("adr-0134-group-limits");
    let claims = |guid: &str, observed_at: i64| {
        serde_json::json!({"feed_guid": guid, "claims": [
            {"feed_guid": guid, "scheme": "s", "value": "v", "observed_at": observed_at}
        ]})
    };
    let change = serde_json::json!({
        "source_url": "https://example.com/f", "old_guid": "old", "new_guid": "new"
    });
    let retire = serde_json::json!({"feed_guid": "old", "reason": null});
    // The limit, its payload, its subject, and the subject of the two claims.
    let cases = [
        (Some((EventType::FeedRetired, &retire, "old")), "old", 0),
        (Some((EventType::FeedGuidChanged, &change, "new")), "old", 0),
        (Some((EventType::FeedGuidChanged, &change, "new")), "new", 0),
        // An event of a different subject is no limit.
        (Some((EventType::FeedRetired, &retire, "old")), "new", 1),
        (None, "old", 1),
    ];
    for (limit, subject, expected) in cases {
        let mut conn = common::test_db();
        let claim_event = EventType::SourceEntityIdsReplaced;
        sign_event(&conn, &signer, &claim_event, &claims(subject, 1), subject);
        let name = format!("{limit:?} for {subject}");
        if let Some((event_type, payload, limit_subject)) = limit {
            sign_event(&conn, &signer, &event_type, payload, limit_subject);
        }
        sign_event(&conn, &signer, &claim_event, &claims(subject, 2), subject);
        assert_eq!(
            stophammer::event_log::remove_repeated_events(&mut conn).expect("remove"),
            expected,
            "ADR 0134 §1 item 2: {name}"
        );
    }
}

#[tokio::test]
async fn a_node_gets_the_rows_of_the_primary_from_the_short_log() {
    let (db, _state, [second, _, fourth, _]) = primary_with_repeated_events().await;
    let full = all_events(&db);
    let primary_rows = source_rows(&db.lock().expect("lock db"));
    remove_repeated(&db);
    let short = all_events(&db);
    assert!(short.len() < full.len());

    for (name, events) in [("full", &full), ("short", &short)] {
        let community = common::test_db_arc();
        apply(&community, events.clone()).await;
        assert_eq!(
            source_rows(&community.lock().expect("lock db")),
            primary_rows,
            "ADR 0134 §3: the rows from the {name} log, with observed_at"
        );
    }

    // Each cursor is in the middle of a group.
    for cursor in second.iter().chain(&fourth) {
        let community = common::test_db_arc();
        let (applied, _): (Vec<_>, Vec<_>) =
            full.iter().cloned().partition(|event| event.seq <= *cursor);
        apply(&community, applied).await;
        let rest = short
            .iter()
            .filter(|event| event.seq > *cursor)
            .cloned()
            .collect();
        apply(&community, rest).await;
        assert_eq!(
            source_rows(&community.lock().expect("lock db")),
            primary_rows,
            "ADR 0134 §2 item 3: the rows of a node with the cursor {cursor}"
        );
    }
}

/// A database file with the log of [`primary_with_repeated_events`].
async fn database_file(dir: &std::path::Path) -> std::path::PathBuf {
    let (db, _state, _) = primary_with_repeated_events().await;
    let path = dir.join("node.db");
    db.lock()
        .expect("lock db")
        .execute("VACUUM INTO ?1", [path.to_str().expect("UTF-8 path")])
        .expect("write the database file");
    path
}

fn file_names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn the_command_writes_a_new_file_and_keeps_the_old_one() {
    let dir = tempfile::tempdir().expect("temp folder");
    let source = database_file(dir.path()).await;
    let target = dir.path().join("node.db.vacuum");
    let events = |path: &std::path::Path| -> i64 {
        rusqlite::Connection::open(path)
            .expect("open")
            .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
            .expect("count")
    };
    let before = events(&source);

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_stophammer"))
        .arg("remove-repeated-events")
        .args([&source, &target])
        .output()
        .expect("run the command");

    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{output:?}");
    assert!(text.contains("removed 28,"), "{text}");
    assert!(text.contains("checks of the new file: ok"), "{text}");
    assert_eq!(
        file_names(dir.path()),
        ["node.db", "node.db.vacuum"],
        "the command leaves no copy and no side file"
    );
    assert_eq!(events(&source), before, "the old file keeps its events");
    assert_eq!(events(&target), before - 28);

    // The new file exists now, so a second run stops and does not change it.
    let error = stophammer::event_log::write_reduced_database(&source, &target)
        .expect_err("the target exists");
    assert!(error.to_string().contains("exists"), "{error}");
    assert_eq!(events(&target), before - 28);
}

#[tokio::test]
async fn the_command_refuses_a_database_that_a_process_uses() {
    let dir = tempfile::tempdir().expect("temp folder");
    let source = database_file(dir.path()).await;
    let target = dir.path().join("node.db.vacuum");
    let user = rusqlite::Connection::open(&source).expect("open");
    user.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
        .expect("WAL mode");
    let _: i64 = user
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("read");

    let error = stophammer::event_log::write_reduced_database(&source, &target)
        .expect_err("a process uses the database");
    assert!(error.to_string().contains("locked"), "{error}");
    assert!(!target.exists(), "no new file");
}

/// A process that stops with no close leaves a `-wal` and a `-shm` file.
#[tokio::test]
async fn the_command_accepts_the_side_files_of_a_stopped_process() {
    let dir = tempfile::tempdir().expect("temp folder");
    let origin = database_file(dir.path()).await;
    let user = rusqlite::Connection::open(&origin).expect("open");
    user.execute_batch(
        "PRAGMA journal_mode = WAL; \
         INSERT INTO feed_crawl_cache (feed_url, content_hash, crawled_at) VALUES ('u', 'h', 1);",
    )
    .expect("write to the -wal file");
    // A copy of the files of an open database is the state after a kill.
    let stopped = tempfile::tempdir().expect("temp folder");
    for name in ["node.db", "node.db-wal", "node.db-shm"] {
        std::fs::copy(dir.path().join(name), stopped.path().join(name)).expect("copy");
    }
    let source = stopped.path().join("node.db");
    let target = stopped.path().join("node.db.vacuum");

    let report = stophammer::event_log::write_reduced_database(&source, &target)
        .expect("no process uses the database");

    assert_eq!(report.removed, 28);
    assert_eq!(file_names(stopped.path()), ["node.db", "node.db.vacuum"]);
    let rows: i64 = rusqlite::Connection::open(&target)
        .expect("open")
        .query_row(
            "SELECT COUNT(*) FROM feed_crawl_cache WHERE feed_url = 'u'",
            [],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(rows, 1, "the new file holds the write of the -wal file");
}
