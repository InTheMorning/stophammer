//! ADR 0056 task 001: the public proof flow is gone.
//!
//! These tests check the removal through the router. Task 002 dropped
//! `proof_challenges` and `proof_tokens`. The two static checks below
//! that name these tables reflect that later state.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

const ADMIN_TOKEN: &str = "adr0056-test-admin-token";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn test_app_state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("adr0056-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(stophammer::verify::VerifierChain::new(
            "test-token".into(),
            vec![],
        )),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: ADMIN_TOKEN.into(),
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

/// Seeds one feed with one track and returns `(feed_guid, track_guid)`.
/// ADR 0034 §11: `feeds` and `tracks` carry no artist credit.
fn seed_feed_with_track(conn: &rusqlite::Connection) -> (&'static str, &'static str) {
    let now = common::now();
    conn.execute(
        "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, \
         description, explicit, episode_count, created_at, updated_at) \
         VALUES ('adr0056-feed', 'https://example.com/adr0056-feed.xml', 'ADR 0056 Feed', \
         'adr0056 feed', 'A test feed', 0, 0, ?1, ?1)",
        rusqlite::params![now],
    )
    .expect("insert feed");
    conn.execute(
        "INSERT INTO tracks (track_guid, feed_guid, title, title_lower, \
         description, explicit, created_at, updated_at) \
         VALUES ('adr0056-track', 'adr0056-feed', 'ADR 0056 Track', 'adr0056 track', \
         'A test track', 0, ?1, ?1)",
        rusqlite::params![now],
    )
    .expect("insert track");
    ("adr0056-feed", "adr0056-track")
}

fn feeds_row_count(conn: &rusqlite::Connection, feed_guid: &str) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM feeds WHERE feed_guid = ?1",
        rusqlite::params![feed_guid],
        |row| row.get(0),
    )
    .expect("count feeds")
}

fn tracks_row_count(conn: &rusqlite::Connection, track_guid: &str) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM tracks WHERE track_guid = ?1",
        rusqlite::params![track_guid],
        |row| row.get(0),
    )
    .expect("count tracks")
}

fn feed_url(conn: &rusqlite::Connection, feed_guid: &str) -> String {
    conn.query_row(
        "SELECT feed_url FROM feeds WHERE feed_guid = ?1",
        rusqlite::params![feed_guid],
        |row| row.get(0),
    )
    .expect("get feed_url")
}

fn json_body(body: &serde_json::Value) -> axum::body::Body {
    axum::body::Body::from(serde_json::to_vec(body).expect("serialize"))
}

// ---------------------------------------------------------------------------
// The two proof routes are gone.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn proofs_challenge_route_answers_404() {
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("POST")
        .uri("/v1/proofs/challenge")
        .header("Content-Type", "application/json")
        .body(json_body(&serde_json::json!({
            "feed_guid": "adr0056-feed",
            "scope": "feed:write",
            "requester_nonce": "at-least-16-chars-x"
        })))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(resp.status(), 404, "POST /v1/proofs/challenge must be gone");
}

#[tokio::test]
async fn proofs_assert_route_answers_404() {
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("POST")
        .uri("/v1/proofs/assert")
        .header("Content-Type", "application/json")
        .body(json_body(&serde_json::json!({
            "challenge_id": "nonexistent",
            "requester_nonce": "at-least-16-chars-x"
        })))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(resp.status(), 404, "POST /v1/proofs/assert must be gone");
}

// ---------------------------------------------------------------------------
// A bearer header alone answers 403 on each write route, and changes nothing.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn retire_feed_with_only_bearer_header_is_forbidden_and_changes_nothing() {
    let db = common::test_db_arc();
    {
        let conn = db.lock().expect("lock db");
        seed_feed_with_track(&conn);
    }
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("DELETE")
        .uri("/v1/feeds/adr0056-feed")
        .header("Authorization", "Bearer x")
        .body(axum::body::Body::empty())
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(
        resp.status(),
        403,
        "a bearer header alone must not retire a feed"
    );

    let conn = db.lock().expect("lock db");
    assert_eq!(
        feeds_row_count(&conn, "adr0056-feed"),
        1,
        "the feed must still exist"
    );
}

#[tokio::test]
async fn patch_feed_with_only_bearer_header_is_forbidden_and_changes_nothing() {
    let db = common::test_db_arc();
    {
        let conn = db.lock().expect("lock db");
        seed_feed_with_track(&conn);
    }
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("PATCH")
        .uri("/v1/feeds/adr0056-feed")
        .header("Content-Type", "application/json")
        .header("Authorization", "Bearer x")
        .body(json_body(
            &serde_json::json!({ "feed_url": "https://evil.example.com/feed.xml" }),
        ))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(
        resp.status(),
        403,
        "a bearer header alone must not patch a feed"
    );

    let conn = db.lock().expect("lock db");
    assert_eq!(
        feed_url(&conn, "adr0056-feed"),
        "https://example.com/adr0056-feed.xml",
        "the feed_url must be unchanged"
    );
}

#[tokio::test]
async fn remove_track_with_only_bearer_header_is_forbidden_and_changes_nothing() {
    let db = common::test_db_arc();
    {
        let conn = db.lock().expect("lock db");
        seed_feed_with_track(&conn);
    }
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("DELETE")
        .uri("/v1/feeds/adr0056-feed/tracks/adr0056-track")
        .header("Authorization", "Bearer x")
        .body(axum::body::Body::empty())
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(
        resp.status(),
        403,
        "a bearer header alone must not remove a track"
    );

    let conn = db.lock().expect("lock db");
    assert_eq!(
        tracks_row_count(&conn, "adr0056-track"),
        1,
        "the track must still exist"
    );
}

#[tokio::test]
async fn patch_track_with_only_bearer_header_is_forbidden_and_changes_nothing() {
    let db = common::test_db_arc();
    {
        let conn = db.lock().expect("lock db");
        seed_feed_with_track(&conn);
    }
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("PATCH")
        .uri("/v1/tracks/adr0056-track")
        .header("Content-Type", "application/json")
        .header("Authorization", "Bearer x")
        .body(json_body(
            &serde_json::json!({ "enclosure_url": "https://evil.example.com/track.mp3" }),
        ))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(
        resp.status(),
        403,
        "a bearer header alone must not patch a track"
    );
}

// ---------------------------------------------------------------------------
// The same four routes behave as before with the admin token.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn patch_feed_with_admin_token_still_succeeds() {
    let db = common::test_db_arc();
    {
        let conn = db.lock().expect("lock db");
        seed_feed_with_track(&conn);
    }
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("PATCH")
        .uri("/v1/feeds/adr0056-feed")
        .header("Content-Type", "application/json")
        .header("X-Admin-Token", ADMIN_TOKEN)
        .body(json_body(&serde_json::json!({
            "feed_url": "https://updated.example.com/feed.xml",
            "reason": "confirmed move to the new host"
        })))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(resp.status(), 204, "admin token must still patch a feed");

    let conn = db.lock().expect("lock db");
    assert_eq!(
        feed_url(&conn, "adr0056-feed"),
        "https://updated.example.com/feed.xml"
    );
}

#[tokio::test]
async fn patch_track_with_admin_token_still_succeeds() {
    let db = common::test_db_arc();
    {
        let conn = db.lock().expect("lock db");
        seed_feed_with_track(&conn);
    }
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("PATCH")
        .uri("/v1/tracks/adr0056-track")
        .header("Content-Type", "application/json")
        .header("X-Admin-Token", ADMIN_TOKEN)
        .body(json_body(
            &serde_json::json!({ "enclosure_url": "https://cdn.example.com/updated.mp3" }),
        ))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(resp.status(), 204, "admin token must still patch a track");
}

#[tokio::test]
async fn remove_track_with_admin_token_still_succeeds() {
    let db = common::test_db_arc();
    {
        let conn = db.lock().expect("lock db");
        seed_feed_with_track(&conn);
    }
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let req = Request::builder()
        .method("DELETE")
        .uri("/v1/feeds/adr0056-feed/tracks/adr0056-track")
        .header("X-Admin-Token", ADMIN_TOKEN)
        .body(axum::body::Body::empty())
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(resp.status(), 204, "admin token must still remove a track");

    let conn = db.lock().expect("lock db");
    assert_eq!(tracks_row_count(&conn, "adr0056-track"), 0);
}

// ADR 0056 task 002 dropped proof_challenges and proof_tokens. The retire
// path cannot write a row to a table that no longer exists. The test that
// checked this through Rust code is dropped with the tables (AGENTS.md
// "Delete Dead Things").

// ---------------------------------------------------------------------------
// Static checks
// ---------------------------------------------------------------------------

/// Recursively collects every `.rs` file under `src/`, as a list of
/// `(relative path, contents)` pairs.
fn src_rust_files() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).expect("read src dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let contents = std::fs::read_to_string(&path).expect("read source file");
                let rel = path
                    .strip_prefix(".")
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .to_string();
                out.push((rel, contents));
            }
        }
    }
    let mut out = Vec::new();
    walk(std::path::Path::new("src"), &mut out);
    out
}

/// ADR 0056 task 002 dropped both proof tables. `src/schema.sql` names
/// neither table any more. The only place either name still appears is the
/// historical migration text in `src/db.rs`'s `MIGRATIONS` array (ADR 0056
/// decision 4, task 002).
#[test]
fn proof_tables_are_gone_from_schema_and_named_only_in_historical_migrations() {
    for (path, contents) in src_rust_files() {
        if contents.contains("proof_challenges") || contents.contains("proof_tokens") {
            assert_eq!(
                path, "src/db.rs",
                "{path} names a proof table outside src/db.rs's migration array"
            );
        }
    }
    let schema = std::fs::read_to_string("src/schema.sql").expect("read schema.sql");
    assert!(
        !schema.contains("proof_challenges") && !schema.contains("proof_tokens"),
        "src/schema.sql must no longer declare either proof table"
    );
}

/// No source file under `src/` calls into a `proof` module: it is deleted.
#[test]
fn no_source_file_references_the_deleted_proof_module() {
    for (path, contents) in src_rust_files() {
        assert!(
            !contents.contains("proof::"),
            "{path} still references the deleted proof:: module"
        );
    }
}

/// The generated `OpenAPI` document carries no `/v1/proofs/` path.
#[tokio::test]
async fn openapi_document_has_no_proofs_path() {
    let db = common::test_db_arc();
    let state = test_app_state(Arc::clone(&db));
    let app = stophammer::api::build_router(state);

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/openapi.json")
                .body(axum::body::Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call handler");
    assert_eq!(resp.status(), 200);

    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&bytes).expect("parse openapi json");
    let paths = json["paths"]
        .as_object()
        .expect("paths object")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    assert!(
        paths.iter().all(|p| !p.contains("/v1/proofs/")),
        "openapi document still lists a /v1/proofs/ path: {paths:?}"
    );
}

// ---------------------------------------------------------------------------
// A write route answers 403 with no `WWW-Authenticate` header (ADR 0056 §2).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn each_write_route_refuses_with_no_www_authenticate_header() {
    let routes: [(&str, &str, Option<serde_json::Value>); 4] = [
        ("DELETE", "/v1/feeds/adr0056-feed", None),
        (
            "PATCH",
            "/v1/feeds/adr0056-feed",
            Some(serde_json::json!({ "feed_url": "https://evil.example.com/feed.xml" })),
        ),
        (
            "DELETE",
            "/v1/feeds/adr0056-feed/tracks/adr0056-track",
            None,
        ),
        (
            "PATCH",
            "/v1/tracks/adr0056-track",
            Some(serde_json::json!({ "enclosure_url": "https://evil.example.com/track.mp3" })),
        ),
    ];
    for (method, uri, body) in routes {
        for bearer in [false, true] {
            let db = common::test_db_arc();
            {
                let conn = db.lock().expect("lock db");
                seed_feed_with_track(&conn);
            }
            let app = stophammer::api::build_router(test_app_state(Arc::clone(&db)));

            let mut builder = Request::builder().method(method).uri(uri);
            if bearer {
                builder = builder.header("Authorization", "Bearer x");
            }
            let req = match &body {
                Some(body) => builder
                    .header("Content-Type", "application/json")
                    .body(json_body(body)),
                None => builder.body(axum::body::Body::empty()),
            }
            .expect("build request");

            let resp = app.oneshot(req).await.expect("call handler");
            assert_eq!(
                resp.status(),
                403,
                "ADR 0056 §2: {method} {uri} with bearer={bearer} must answer 403"
            );
            assert!(
                resp.headers().get("WWW-Authenticate").is_none(),
                "ADR 0056 §2: {method} {uri} with bearer={bearer} must send no WWW-Authenticate"
            );
        }
    }
}
