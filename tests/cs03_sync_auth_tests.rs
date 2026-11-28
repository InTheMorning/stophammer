// CS-03 authenticated register — 2026-03-12
//
// POST /sync/register must require dedicated X-Sync-Token authentication.
// Without it, any unauthenticated client can register as a push peer.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn test_app_state_with_token(
    db: Arc<Mutex<rusqlite::Connection>>,
    admin_token: &str,
    sync_token: Option<&str>,
) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-cs03-sync-auth"));
    let pubkey = signer.pubkey_hex().to_string();
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(stophammer::verify::VerifierChain::new(
            "test-token".into(),
            vec![],
        )),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: admin_token.into(),
        sync_token: sync_token.map(String::from),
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

async fn register_request_body() -> (MockServer, serde_json::Value) {
    let signer = common::temp_signer("test-cs03-sync-auth-body");
    let mock_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/node/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "node_pubkey": signer.pubkey_hex()
        })))
        .mount(&mock_server)
        .await;
    let body =
        common::signed_sync_register_body(&signer, &format!("{}/sync/push", mock_server.uri()));
    (mock_server, body)
}

// ── Test: POST /sync/register without auth returns 403 ──────────────────────

#[tokio::test]
async fn sync_register_without_auth_returns_403() {
    let db = common::test_db_arc();
    let state = test_app_state_with_token(
        Arc::clone(&db),
        "my-secret-admin-token",
        Some("my-secret-sync-token"),
    );
    let app = stophammer::api::build_router(state);

    let (_mock_server, body) = register_request_body().await;
    let req = Request::builder()
        .method("POST")
        .uri("/sync/register")
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(
            serde_json::to_vec(&body).expect("serialize"),
        ))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(
        resp.status(),
        403,
        "POST /sync/register without X-Sync-Token must return 403"
    );
}

// ── Test: POST /sync/register with valid token returns 200 ──────────────────

#[tokio::test]
async fn sync_register_with_valid_token_returns_200() {
    let db = common::test_db_arc();
    let state = test_app_state_with_token(
        Arc::clone(&db),
        "my-secret-admin-token",
        Some("my-secret-sync-token"),
    );
    let app = stophammer::api::build_router(state);

    let (_mock_server, body) = register_request_body().await;
    let req = Request::builder()
        .method("POST")
        .uri("/sync/register")
        .header("Content-Type", "application/json")
        .header("X-Sync-Token", "my-secret-sync-token")
        .body(axum::body::Body::from(
            serde_json::to_vec(&body).expect("serialize"),
        ))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(
        resp.status(),
        200,
        "POST /sync/register with valid X-Sync-Token must return 200"
    );

    // Verify the response body indicates success
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&bytes).expect("parse json");
    assert_eq!(json["ok"], true);
}

// ── Test: POST /sync/register with invalid token returns 403 ────────────────

#[tokio::test]
async fn sync_register_with_invalid_token_returns_403() {
    let db = common::test_db_arc();
    let state = test_app_state_with_token(
        Arc::clone(&db),
        "my-secret-admin-token",
        Some("my-secret-sync-token"),
    );
    let app = stophammer::api::build_router(state);

    let (_mock_server, body) = register_request_body().await;
    let req = Request::builder()
        .method("POST")
        .uri("/sync/register")
        .header("Content-Type", "application/json")
        .header("X-Sync-Token", "wrong-token")
        .body(axum::body::Body::from(
            serde_json::to_vec(&body).expect("serialize"),
        ))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(
        resp.status(),
        403,
        "POST /sync/register with wrong X-Sync-Token must return 403"
    );
}

// ── Test: POST /sync/register with empty admin_token on server returns 403 ──

#[tokio::test]
async fn sync_register_misconfigured_server_returns_403() {
    let db = common::test_db_arc();
    // Server has no admin_token configured (empty string)
    let state = test_app_state_with_token(Arc::clone(&db), "", None);
    let app = stophammer::api::build_router(state);

    let (_mock_server, body) = register_request_body().await;
    let req = Request::builder()
        .method("POST")
        .uri("/sync/register")
        .header("Content-Type", "application/json")
        .header("X-Sync-Token", "any-token")
        .body(axum::body::Body::from(
            serde_json::to_vec(&body).expect("serialize"),
        ))
        .expect("build request");

    let resp = app.oneshot(req).await.expect("call handler");
    assert_eq!(
        resp.status(),
        403,
        "POST /sync/register with unconfigured SYNC_TOKEN must return 403 (misconfigured)"
    );
}
