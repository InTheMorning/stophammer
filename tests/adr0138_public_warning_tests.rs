//! Public date warnings and refusal text (ADR 0138).

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use axum::{Router, body::Body};
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use stophammer::{
    api,
    node_mediums::{NodeGroups, NodeMediums},
    verify,
};
use tower::ServiceExt;

const TOKEN: &str = "adr0138-token";
const URL: &str = "https://dates.example.test/feed.xml";
const GUID: &str = "02590ff9-ef6f-4ae1-b26f-0c0d095f01a9";

fn router() -> Router {
    let signer = Arc::new(common::temp_signer("adr0138"));
    let settings = NodeMediums::from_vars(&HashMap::from([(
        "VERIFIER_CHAIN_PUBLISHER".into(),
        "feed_guid".into(),
    )]))
    .unwrap();
    let spec = verify::ChainSpec::parse_checked(verify::ChainSpec::DEFAULT).unwrap();
    api::build_router(Arc::new(api::AppState {
        db: common::test_db_pool_memory(),
        chain: Arc::new(verify::build_chain(&spec, TOKEN.into())),
        groups: Arc::new(NodeGroups::from_settings(&settings, TOKEN)),
        signer: Arc::clone(&signer),
        node_pubkey_hex: signer.pubkey_hex().into(),
        admin_token: "admin".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(api::PushQueue::default()),
        sse_registry: Arc::new(api::SseRegistry::new()),
        list_copies: stophammer::query::ListCopies::default(),
        skip_ssrf_validation: true,
    }))
}

async fn request(app: &Router, method: Method, uri: &str, body: Value) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn ingest(app: &Router, body: Value) -> Value {
    request(app, Method::POST, "/ingest/feed", body).await
}

async fn problems(app: &Router) -> Vec<Value> {
    let body = request(
        app,
        Method::GET,
        &format!("/v1/feed-problems?guid={GUID}"),
        Value::Null,
    )
    .await;
    body["data"].as_array().unwrap().clone()
}

fn feed() -> Value {
    json!({
        "source_url": URL,
        "canonical_url": URL,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": "seed",
        "feed_data": {
            "feed_guid": GUID,
            "raw_medium": "music",
            "title": "Test feed",
            "explicit": false,
            "feed_payment_routes": [{
                "recipient_name": "Test recipient",
                "route_type": "node",
                "address": "test-address",
                "split": 100,
                "fee": false
            }]
        }
    })
}

fn source_report(status: u16) -> Value {
    json!({
        "source_url": URL,
        "canonical_url": URL,
        "crawl_token": TOKEN,
        "http_status": status,
        "content_hash": "",
        "feed_data": null
    })
}

#[tokio::test]
async fn date_warnings_identify_the_channel_track_and_live_item() {
    let app = router();
    let tricky_guid =
        r#"item": "TEXT" has no time zone, the index read the time as UTC (ADR 0138)"#;
    let date = "Sun, 1 Jan 2027 12:00:00";
    let mut payload = feed();
    payload["feed_data"]["date_warnings"] = json!([{
        "field": "lastBuildDate", "fault": "incorrect_weekday", "text": date
    }]);
    payload["feed_data"]["tracks"] = json!([
        {
            "track_guid": tricky_guid, "title": "Earlier track", "explicit": false,
            "date_warnings": [{"field": "pubDate", "fault": "unreadable", "text": date}]
        },
        {
            "track_guid": tricky_guid, "title": "Track", "explicit": false,
            "date_warnings": [{"field": "pubDate", "fault": "missing_time_zone", "text": date}]
        }
    ]);
    payload["feed_data"]["live_items"] = json!([
        {
            "live_item_guid": tricky_guid, "title": "Live item", "explicit": false, "status": "pending",
            "date_warnings": [{"field": "pubDate", "fault": "future_fault", "text": date}]
        },
        {
            "live_item_guid": "dropped", "title": "Dropped", "explicit": false, "status": "unknown",
            "date_warnings": [{"field": "pubDate", "fault": "unreadable", "text": date}]
        }
    ]);
    let answer = ingest(&app, payload).await;
    assert_eq!(answer["accepted"], true, "{answer}");
    let rows = problems(&app).await;
    let date_rows: Vec<_> = rows
        .iter()
        .filter(|row| row["kind"] == "incorrect_date")
        .collect();
    assert_eq!(date_rows.len(), 3, "{rows:?}");
    for (reason, field, track, live) in [
        (
            "incorrect_weekday",
            "lastBuildDate",
            Value::Null,
            Value::Null,
        ),
        (
            "missing_time_zone",
            "pubDate",
            json!(tricky_guid),
            Value::Null,
        ),
        ("future_fault", "pubDate", Value::Null, json!(tricky_guid)),
    ] {
        let row = date_rows
            .iter()
            .find(|row| row["warning"]["reason"] == reason)
            .unwrap();
        let warning = &row["warning"];
        assert_eq!(row["feed_guid"], GUID);
        assert_eq!(warning["field"], field);
        assert_eq!(warning.get("track_guid"), Some(&track));
        assert_eq!(warning.get("live_item_guid"), Some(&live));
        let text = warning["text"].as_str().unwrap();
        assert!(text.contains(date), "{text}");
        if reason == "missing_time_zone" {
            assert!(
                text.ends_with("the index read the time as UTC (ADR 0138)"),
                "{text}"
            );
        }
    }
}

#[tokio::test]
async fn twenty_five_date_warnings_give_twenty_rows_and_a_count() {
    let app = router();
    let mut payload = feed();
    payload["feed_data"]["date_warnings"] = json!(
        (0..25)
            .map(|i| json!({
                "field": "pubDate", "fault": "unreadable", "text": format!("date {i}")
            }))
            .collect::<Vec<_>>()
    );
    let answer = ingest(&app, payload).await;
    assert_eq!(answer["accepted"], true, "{answer}");
    let rows = problems(&app).await;
    assert_eq!(rows.len(), 21, "{rows:?}");
    assert_eq!(
        rows.iter()
            .filter(|row| row["kind"] == "incorrect_date")
            .count(),
        20
    );
    assert!(rows.iter().any(|row| {
        row["kind"] == "ingest_warning"
            && row["warning"]["text"] == "Omitted 5 additional date warnings (ADR 0138)"
    }));
}

#[tokio::test]
async fn an_older_crawler_can_omit_date_warnings() {
    let app = router();
    let mut payload = feed();
    payload["feed_data"]["tracks"] = json!([{
        "track_guid": "track", "title": "Track", "explicit": false
    }]);
    payload["feed_data"]["live_items"] = json!([{
        "live_item_guid": "live", "title": "Live", "explicit": false, "status": "pending"
    }]);
    let answer = ingest(&app, payload).await;
    assert_eq!(answer["accepted"], true, "{answer}");
    assert!(problems(&app).await.is_empty());
}

#[tokio::test]
async fn a_parser_refusal_gives_its_error_until_a_gone_answer() {
    let app = router();
    assert_eq!(ingest(&app, feed()).await["accepted"], true);

    let error = "malformed XML: unknown entity reference 'x' at 1:227";
    let mut report = source_report(200);
    report["parse_error"] = json!(error);
    let refusal = ingest(&app, report.clone()).await;
    assert_eq!(refusal["retire_pending"], true, "{refusal}");
    let rows = problems(&app).await;
    assert_eq!(rows[0]["kind"], "source_refused");
    assert_eq!(rows[0]["source_answer"]["error"], error);

    let expected = "é".repeat(500);
    report["parse_error"] = json!(format!("{expected}é"));
    assert_eq!(ingest(&app, report).await["retire_pending"], true);
    assert_eq!(problems(&app).await[0]["source_answer"]["error"], expected);

    let gone = ingest(&app, source_report(404)).await;
    assert_eq!(gone["reason"], "source_gone_observed", "{gone}");
    let rows = problems(&app).await;
    assert_eq!(rows[0]["kind"], "source_gone");
    assert_eq!(rows[0]["source_answer"].get("error"), Some(&Value::Null));
}

#[tokio::test]
async fn a_counted_admission_refusal_gives_the_nodes_reason() {
    let app = router();
    assert_eq!(ingest(&app, feed()).await["accepted"], true);

    let mut payload = feed();
    payload["content_hash"] = json!("refused");
    payload["feed_data"]["raw_medium"] = json!("video");
    let refusal = ingest(&app, payload).await;
    assert_eq!(refusal["retire_pending"], true, "{refusal}");
    assert!(
        refusal["reason"]
            .as_str()
            .unwrap()
            .starts_with("[medium_group]")
    );
    let rows = problems(&app).await;
    assert_eq!(rows[0]["kind"], "source_refused");
    assert_eq!(rows[0]["source_answer"]["error"], refusal["reason"]);
}
