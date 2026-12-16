//! ADR 0131 §1: `GET /v1/node/capabilities` names the source of the running
//! build. The operator offers the source to each network user under AGPL-3.0
//! section 13.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

const TOKEN: &str = "adr0131-crawl-token";

fn state() -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0131-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, TOKEN.to_string());
    let settings =
        stophammer::node_mediums::NodeMediums::from_vars(&HashMap::new()).expect("settings");
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(common::test_db_arc()),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-adr0131-admin-token".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(stophammer::api::SseRegistry::new()),
        skip_ssrf_validation: true,
        groups: Arc::new(stophammer::node_mediums::NodeGroups::from_settings(
            &settings, TOKEN,
        )),
        list_copies: stophammer::query::ListCopies::default(),
    })
}

async fn capabilities(router: axum::Router) -> Value {
    let response = router
        .oneshot(
            Request::builder()
                .uri("/v1/node/capabilities")
                .body(Body::empty())
                .expect("ADR 0131: build the request"),
        )
        .await
        .expect("ADR 0131: send the request");
    assert_eq!(response.status(), http::StatusCode::OK);
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("ADR 0131: read the body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("ADR 0131: JSON body")
}

fn assert_source(caps: &Value) {
    let source = &caps["source"];
    assert_eq!(
        source["url"], "https://github.com/InTheMorning/stophammer",
        "ADR 0131 §1: the capabilities must give the source URL. \
         Keep `source` in CapabilitiesResponse and `repository` in Cargo.toml."
    );
    assert_eq!(source["license"], "AGPL-3.0-only", "ADR 0131 §1");
    assert_eq!(
        source["version"],
        env!("CARGO_PKG_VERSION"),
        "ADR 0131 §1: `version` is the crate version of the running build."
    );
    assert_eq!(
        source["git_revision"],
        stophammer::BUILD_INFO
            .git_revision
            .map_or(Value::Null, Value::from),
        "ADR 0131 §1: `git_revision` is the build revision, or null."
    );
}

#[tokio::test]
async fn the_primary_capabilities_name_the_source() {
    let caps = capabilities(stophammer::api::build_router(state())).await;
    assert_source(&caps);
}

#[tokio::test]
async fn the_community_capabilities_name_the_source() {
    let caps = capabilities(stophammer::api::build_readonly_router(state())).await;
    assert_source(&caps);
}

#[test]
fn the_api_description_names_the_source() {
    let spec = serde_json::to_value(stophammer::openapi::readonly_document()).expect("spec");
    let get = &spec["paths"]["/v1/node/capabilities"]["get"];
    let example = &get["responses"]["200"]["content"]["application/json"]["example"];
    assert_eq!(
        example["source"]["url"], "https://github.com/InTheMorning/stophammer",
        "ADR 0131 §2: the API description gives `source` in its example."
    );
    assert!(
        get["description"]
            .as_str()
            .is_some_and(|text| text.contains("ADR 0131")),
        "ADR 0131 §2: the API description names `source`."
    );
}
