use rusqlite::Connection;
use std::sync::{Arc, Mutex};

/// Opens an in-memory `SQLite` database with the stophammer schema applied.
/// Uses `open_db(":memory:")` so that the migration system is exercised
/// identically to production.
pub fn test_db() -> Connection {
    stophammer::db::open_db(":memory:")
}

/// Returns the DB as an `Arc<Mutex<Connection>>` matching the legacy `db::Db` type.
#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn test_db_arc() -> Arc<Mutex<Connection>> {
    Arc::new(Mutex::new(test_db()))
}

/// Returns a `DbPool` backed by a temporary file.
///
/// The returned `TempDir` must be kept alive for the lifetime of the pool —
/// dropping it removes the underlying database file.
// Issue-WAL-POOL — 2026-03-14
#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn test_db_pool() -> (stophammer::db_pool::DbPool, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("failed to create temp dir");
    let db_path = dir.path().join("test.db");
    let pool = stophammer::db_pool::DbPool::open(&db_path).expect("failed to open test db pool");
    (pool, dir)
}

/// Returns a `DbPool` wrapping an in-memory writer connection (test-util mode).
///
/// Both reads and writes go through the single writer. Use this when tests
/// need to seed data via raw SQL on a `Connection` reference.
// Issue-WAL-POOL — 2026-03-14
#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn test_db_pool_memory() -> stophammer::db_pool::DbPool {
    stophammer::db_pool::DbPool::from_writer_only(test_db_arc())
}

/// Wraps an `Arc<Mutex<Connection>>` into a `DbPool` for test compatibility.
// Issue-WAL-POOL — 2026-03-14
#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn wrap_pool(db: Arc<Mutex<rusqlite::Connection>>) -> stophammer::db_pool::DbPool {
    stophammer::db_pool::DbPool::from_writer_only(db)
}

// SP-05 epoch guard — 2026-03-12
/// Returns current unix timestamp as i64.
#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn now() -> i64 {
    stophammer::db::unix_now()
}

/// Builds a signed `POST /sync/register` request body for test callers.
#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn signed_sync_register_body(
    signer: &stophammer::signing::NodeSigner,
    node_url: &str,
) -> serde_json::Value {
    signed_sync_register_body_with_signed_at(signer, node_url, stophammer::db::unix_now())
}

#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn signed_sync_register_body_with_signed_at(
    signer: &stophammer::signing::NodeSigner,
    node_url: &str,
    signed_at: i64,
) -> serde_json::Value {
    let node_pubkey = signer.pubkey_hex().to_string();
    let payload = stophammer::sync::RegisterSigningPayload {
        node_pubkey: &node_pubkey,
        node_url,
        signed_at,
    };
    let signature = signer
        .sign_json(&payload)
        .expect("failed to sign sync/register payload");

    serde_json::json!({
        "node_pubkey": node_pubkey,
        "node_url": node_url,
        "signed_at": signed_at,
        "signature": signature
    })
}

/// Returns a signer backed by a unique temporary key path.
#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn temp_signer(label: &str) -> stophammer::signing::NodeSigner {
    let dir = tempfile::tempdir().expect("failed to create temp signer dir");
    let key_path = dir.path().join(format!("{label}.key"));
    stophammer::signing::NodeSigner::load_or_create(&key_path).expect("create signer")
}

/// Reads a stored ADR 0049 real-feed fixture.
///
/// Reads `tests/fixtures/adr0049/<name>.feed_data.json` from disk and parses
/// it as JSON. Never fetches over the network. `tests/fixtures/adr0049/
/// SOURCES.md` records the URL, fetch time, HTTP status, and SHA-256 that
/// produced each fixture, and the parser commit that read it.
// ADR 0049 Task 002 — 2026-09-23
#[allow(
    dead_code,
    reason = "shared test helper is used selectively across integration tests"
)]
pub fn adr0049_feed_data(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/adr0049")
        .join(format!("{name}.feed_data.json"));
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read fixture {}: {err}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("failed to parse fixture {}: {err}", path.display()))
}

#[allow(dead_code, reason = "used by publisher ingest tests")]
pub fn test_groups_with_publisher_chain() -> Arc<stophammer::node_mediums::NodeGroups> {
    let settings =
        stophammer::node_mediums::NodeMediums::from_vars(&std::collections::HashMap::from([(
            "VERIFIER_CHAIN_PUBLISHER".to_owned(),
            "content_hash".to_owned(),
        )]))
        .expect("valid publisher test chain");
    Arc::new(stophammer::node_mediums::NodeGroups::from_settings(
        &settings,
        "publisher-test-chain-token",
    ))
}

#[allow(dead_code, reason = "used by publisher ingest tests")]
/// Ingests a held music feed that names the publisher feed `guid` (ADR 0110
/// §7.2a). It gives the GUID and the URL of that music feed. The music feed is a
/// held target that the publisher feed can list (ADR 0110 §7.6).
pub async fn name_publisher_with_music_feed(
    app: &axum::Router,
    token: &str,
    guid: &str,
    url: &str,
) -> (String, String) {
    use axum::body::Body;
    use http::Request;
    use http_body_util::BodyExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tower::ServiceExt;

    static NEXT_FEED: AtomicU64 = AtomicU64::new(1);
    let number = NEXT_FEED.fetch_add(1, Ordering::Relaxed);
    let music_guid = format!("00000000-0000-4000-8000-{number:012x}");
    let music_url = format!("https://example.test/publisher-reference-{number}.xml");
    let payload = serde_json::json!({
        "canonical_url": music_url,
        "source_url": music_url,
        "crawl_token": token,
        "http_status": 200,
        "content_hash": format!("publisher-reference-{number}"),
        "feed_data": {
            "feed_guid": music_guid,
            "title": "Publisher reference test feed",
            "raw_medium": "music",
            "explicit": false,
            "feed_payment_routes": [{
                "recipient_name": "Test",
                "route_type": "node",
                "address": "test-address",
                "split": 100,
                "fee": false
            }],
            "remote_items": [{
                "position": 0,
                "medium": "publisher",
                "remote_feed_guid": guid,
                "remote_feed_url": url
            }],
            "tracks": [],
            "live_items": []
        }
    });
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ingest/feed")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&payload).expect("serialize payload"),
                ))
                .expect("build request"),
        )
        .await
        .expect("send naming feed");
    let status = response.status();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("read response")
        .to_bytes();
    let body: serde_json::Value = serde_json::from_slice(&body).expect("parse response");
    assert_eq!(status, http::StatusCode::OK);
    assert_eq!(body["accepted"], true, "{body}");
    (music_guid, music_url)
}

/// Names the publisher feed of `payload` with a held music feed, and gives
/// that feed as a remote item that the publisher feed can list. It gives
/// `None` when `payload` is not a publisher feed.
#[allow(dead_code, reason = "used by publisher ingest tests")]
pub async fn name_publisher_from_payload(
    app: &axum::Router,
    payload: &serde_json::Value,
) -> Option<serde_json::Value> {
    if payload["feed_data"]["raw_medium"] != "publisher" {
        return None;
    }
    let token = payload["crawl_token"].as_str().expect("crawl token");
    let guid = payload["feed_data"]["feed_guid"]
        .as_str()
        .expect("feed GUID");
    let url = payload["source_url"].as_str().expect("source URL");
    let (music_guid, music_url) = name_publisher_with_music_feed(app, token, guid, url).await;
    Some(serde_json::json!({
        "position": 0,
        "remote_feed_guid": music_guid,
        "remote_feed_url": music_url
    }))
}

/// Gives the publisher feed in `payload` the held target `item`, when the feed
/// lists no item. A feed that lists an item keeps its own list. `item` is the
/// value of [`name_publisher_from_payload`].
#[allow(dead_code, reason = "used by publisher ingest tests")]
pub fn list_target(payload: &mut serde_json::Value, item: Option<serde_json::Value>) {
    let Some(item) = item else { return };
    let feed_data = &mut payload["feed_data"];
    let lists_none = feed_data["remote_items"]
        .as_array()
        .is_none_or(Vec::is_empty);
    if lists_none {
        feed_data["remote_items"] = serde_json::json!([item]);
    }
}

/// Names the publisher feed of `payload` with a held music feed (ADR 0110
/// §7.2a), and gives back a copy of `payload` that lists that feed as its
/// target when the feed lists no item (ADR 0110 §7.6). A payload that is not a
/// publisher feed comes back unchanged.
#[allow(dead_code, reason = "used by publisher ingest tests")]
pub async fn with_publisher_target(
    app: &axum::Router,
    payload: &serde_json::Value,
) -> serde_json::Value {
    let item = name_publisher_from_payload(app, payload).await;
    let mut payload = payload.clone();
    list_target(&mut payload, item);
    payload
}

/// Raw SQL fixture. Gives the publisher feed `publisher_guid` one remote item
/// with the held feed `target_guid` as its target, so that the publisher feed
/// is in the path of that feed (ADR 0110 §7.6).
#[allow(dead_code, reason = "used by raw SQL fixtures")]
pub fn list_target_raw(conn: &Connection, publisher_guid: &str, target_guid: &str) {
    conn.execute(
        "INSERT INTO feed_remote_items_raw \
         (feed_guid, position, medium, remote_feed_guid, remote_feed_url, source) \
         VALUES (?1, 0, NULL, ?2, NULL, 'test')",
        rusqlite::params![publisher_guid, target_guid],
    )
    .expect("list the target of the publisher feed");
}
