mod common;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::{Router, body::Body};
use http::{Request, StatusCode};
use stophammer::api;
use stophammer::request_timing::{RequestTimes, apply_request_timing, request_key, timing_config};
use tower::ServiceExt;

fn router() -> Router {
    let signer = Arc::new(common::temp_signer("request-timing"));
    let pubkey = signer.pubkey_hex().to_owned();
    api::build_router(Arc::new(api::AppState {
        db: common::test_db_pool_memory(),
        chain: Arc::new(stophammer::verify::VerifierChain::new(
            "test-token".into(),
            vec![],
        )),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: String::new(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::default(),
        sse_registry: Arc::new(api::SseRegistry::new()),
        skip_ssrf_validation: true,
        groups: Arc::default(),
        list_copies: stophammer::query::ListCopies::default(),
    }))
}

async fn get(router: &Router, path: &str) -> StatusCode {
    router
        .clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn feed_route_is_counted_under_its_pattern() {
    let times = Arc::new(RequestTimes::new(None));
    let app = apply_request_timing(router(), Arc::clone(&times));
    let guid = "d4f26705-9d15-5b03-ac39-83da0c3bba59";
    assert_eq!(
        get(&app, &format!("/v1/feeds/{guid}")).await,
        StatusCode::NOT_FOUND
    );
    let summary = times.take_summary();
    assert_eq!(summary.len(), 1);
    assert_eq!(summary[0].key, "GET /v1/feeds/{guid}");
    assert!(!summary[0].key.contains(guid));
    assert_eq!(summary[0].count, 1);
}

#[tokio::test]
async fn unknown_paths_make_one_key() {
    let times = Arc::new(RequestTimes::new(None));
    let app = apply_request_timing(router(), Arc::clone(&times));
    for index in 0..1000 {
        assert_eq!(
            get(&app, &format!("/unknown-{index}")).await,
            StatusCode::NOT_FOUND
        );
    }
    let summary = times.take_summary();
    assert_eq!(summary.len(), 1);
    assert_eq!(summary[0].key, "unmatched");
    assert_eq!(summary[0].count, 1000);
}

#[tokio::test]
async fn unknown_methods_make_one_key() {
    let times = Arc::new(RequestTimes::new(None));
    let app = apply_request_timing(router(), Arc::clone(&times));
    for index in 0..100 {
        let request = Request::builder()
            .method(format!("SECRET{index}").as_str())
            .uri("/v1/search")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
    let summary = times.take_summary();
    assert_eq!(summary.len(), 1);
    assert_eq!(summary[0].key, "OTHER /v1/search");
    assert_eq!(summary[0].count, 100);
}

#[tokio::test]
async fn log_line_has_no_query_ip_or_raw_path() {
    let times = Arc::new(RequestTimes::new(None));
    let app = apply_request_timing(router(), Arc::clone(&times));
    let response = app
        .oneshot(
            Request::builder()
                .uri("/v1/search?q=secretword")
                .header("x-forwarded-for", "203.0.113.7")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let summary = times.take_summary();
    assert_eq!(summary.len(), 1);
    assert_eq!(summary[0].key, "GET /v1/search");
    let line = summary[0].log_line();
    for secret in ["secretword", "203.0.113.7", "?", "/v1/search?"] {
        assert!(!line.contains(secret), "{line}");
    }
}

#[test]
fn buckets_and_percentiles_agree_with_known_times() {
    let times = RequestTimes::new(None);
    for (count, ms) in [(50, 3), (45, 15), (4, 300), (1, 7000)] {
        for _ in 0..count {
            times.record("GET /test", StatusCode::OK, Duration::from_millis(ms));
        }
    }
    let summary = times.take_summary().remove(0);
    assert_eq!(
        (summary.p50_ms, summary.p95_ms, summary.p99_ms),
        (5, 20, 500)
    );
    assert_eq!(summary.max_ms, 7000);
    assert_eq!(summary.mean_ms, 91);
    assert_eq!(summary.count, 100);
}

#[tokio::test]
async fn rate_limit_429_is_counted_as_4xx() {
    let times = Arc::new(RequestTimes::new(None));
    let app = api::apply_rate_limit_layer(router(), Arc::new(api::build_rate_limiter(1, 1)), false);
    let app = apply_request_timing(app, Arc::clone(&times));
    assert_eq!(get(&app, "/node/info").await, StatusCode::OK);
    assert_eq!(get(&app, "/node/info").await, StatusCode::TOO_MANY_REQUESTS);
    let summary = times.take_summary();
    assert_eq!(summary.len(), 1);
    assert_eq!(summary[0].key, "GET /node/info");
    assert_eq!(summary[0].count, 2);
    assert_eq!(summary[0].status_2xx, 1);
    assert_eq!(summary[0].status_4xx, 1);
}

#[test]
fn summary_sets_numbers_to_zero() {
    let times = RequestTimes::new(None);
    times.record("GET /test", StatusCode::OK, Duration::from_millis(1));
    assert_eq!(times.take_summary().len(), 1);
    assert!(times.take_summary().is_empty());
    times.record("GET /test", StatusCode::FOUND, Duration::from_micros(1200));
    let summary = times.take_summary().remove(0);
    assert_eq!(summary.count, 1);
    assert_eq!(summary.status_2xx, 0);
    assert_eq!(summary.status_3xx, 1);
    assert_eq!(summary.mean_ms, 2);
    assert_eq!(summary.max_ms, 2);
    assert_eq!(summary.p99_ms, 2);
}

#[tokio::test]
async fn health_has_no_key() {
    let request = Request::builder()
        .uri("/health?check=1")
        .body(Body::empty())
        .unwrap();
    assert_eq!(request_key(&request), None);
    let times = Arc::new(RequestTimes::new(None));
    let app = apply_request_timing(router(), Arc::clone(&times));
    assert_eq!(get(&app, "/health").await, StatusCode::OK);
    assert!(times.take_summary().is_empty());
}

#[test]
fn timing_config_uses_defaults_when_variables_are_absent() {
    if std::env::var_os("REQUEST_TIMING_DEFAULTS_CHILD").is_some() {
        assert_eq!(
            timing_config(),
            (
                Some(Duration::from_secs(600)),
                Some(Duration::from_millis(500))
            )
        );
        return;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "timing_config_uses_defaults_when_variables_are_absent",
        ])
        .env("REQUEST_TIMING_DEFAULTS_CHILD", "1")
        .env_remove("REQUEST_TIMING_INTERVAL_SECS")
        .env_remove("SLOW_REQUEST_MS")
        .status()
        .unwrap();
    assert!(status.success());
}
