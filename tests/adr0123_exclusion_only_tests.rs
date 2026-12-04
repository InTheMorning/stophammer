//! ADR 0123: a search with only exclusions runs (§1), and `GET /v1/hosts`
//! lists the hosts of a group (§2).

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use http::Request;
use tower::ServiceExt;

fn app(db: Arc<Mutex<rusqlite::Connection>>) -> axum::Router {
    let signer = Arc::new(common::temp_signer("test-adr0123"));
    let pubkey = signer.pubkey_hex().to_string();
    stophammer::api::build_router(Arc::new(stophammer::api::AppState {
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
        skip_ssrf_validation: true,
        groups: Arc::default(),
        list_copies: stophammer::query::ListCopies::default(),
    }))
}

/// Sends `GET <uri>` and returns the status and the JSON body.
async fn get(db: &Arc<Mutex<rusqlite::Connection>>, uri: &str) -> (u16, serde_json::Value) {
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .body(axum::body::Body::empty())
        .expect("build request");
    let resp = app(Arc::clone(db))
        .oneshot(req)
        .await
        .expect("call handler");
    let status = resp.status().as_u16();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("read body");
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned())
    });
    (status, body)
}

/// The `entity_id` values of a `200` search response, in response order.
async fn ids(db: &Arc<Mutex<rusqlite::Connection>>, uri: &str) -> Vec<String> {
    let (status, body) = get(db, uri).await;
    assert_eq!(status, 200, "{uri} must give 200, got {body}");
    body["data"]
        .as_array()
        .expect("data array")
        .iter()
        .map(|row| row["entity_id"].as_str().expect("entity_id").to_owned())
        .collect()
}

/// The `(host, feed_count)` pairs of a `200` host list response.
fn host_rows(body: &serde_json::Value) -> Vec<(String, i64)> {
    body["data"]
        .as_array()
        .expect("data array")
        .iter()
        .map(|row| {
            (
                row["host"].as_str().expect("host").to_owned(),
                row["feed_count"].as_i64().expect("feed_count"),
            )
        })
        .collect()
}

/// A feed id, its host, its date and the index type (`None`: not indexed).
type SeedRow = (
    &'static str,
    &'static str,
    Option<i64>,
    Option<&'static str>,
);

/// The rows of the tests.
///
/// | Feed | Host | Date | Index type |
/// |---|---|---|---|
/// | `fa` | `a.com` | 300 | feed |
/// | `fb` | `x.com` | 200 | feed |
/// | `fc` | `sub.x.com` | 100 | feed |
/// | `fd` | none | none | feed |
/// | `px` | `x.com` | none | publisher |
/// | `fn` | `x.com` | 400 | none |
fn seeded() -> Arc<Mutex<rusqlite::Connection>> {
    let db = common::test_db_arc();
    {
        let conn = db.lock().expect("lock");
        let rows: [SeedRow; 6] = [
            ("fa", "a.com", Some(300), Some("feed")),
            ("fb", "x.com", Some(200), Some("feed")),
            ("fc", "sub.x.com", Some(100), Some("feed")),
            ("fd", "", None, Some("feed")),
            ("px", "x.com", None, Some("publisher")),
            ("fn", "x.com", Some(400), None),
        ];
        for (feed, host, date, indexed) in rows {
            // ADR 0110 §7.6: a publisher feed has no group. `fn` has no
            // medium and so no group.
            let is_publisher = indexed == Some("publisher");
            let raw_medium = is_publisher.then_some("publisher");
            let group = (!is_publisher && feed != "fn").then_some("music");
            let url = if host.is_empty() {
                "not a url".to_owned()
            } else {
                format!("https://{host}/{feed}")
            };
            conn.execute(
                "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, feed_host, \
                 newest_item_at, raw_medium, medium_group, created_at, updated_at) \
                 VALUES (?1, ?2, ?1, ?1, ?3, ?4, ?5, ?6, 1, 1)",
                rusqlite::params![feed, url, host, date, raw_medium, group],
            )
            .expect("insert feed");
            if is_publisher {
                common::list_target_raw(&conn, feed, "fa");
            }
            if let Some(kind) = indexed {
                stophammer::search::populate_search_index(&conn, kind, feed, feed, feed, "common")
                    .expect("populate");
            }
        }
    }
    db
}

#[tokio::test]
async fn a_request_with_only_exclusions_gives_rows_newest_first() {
    let db = seeded();
    assert_eq!(
        ids(&db, "/v1/search?type=feed&not_host=x.com").await,
        vec!["fa", "fd"],
        "ADR 0123 §1: not_host removes x.com and its subdomain, and a feed \
         with no host stays, after each dated row"
    );
    assert_eq!(
        ids(&db, "/v1/search?type=feed&not_title=fa").await,
        vec!["fb", "fc", "fd"],
        "ADR 0123 §1: a text exclusion alone runs, newest first"
    );
    assert_eq!(
        ids(&db, "/v1/search?type=feed&medium=music&not_host=x.com").await,
        vec!["fa", "fd"],
        "ADR 0123 §1: medium with an exclusion runs"
    );
}

#[tokio::test]
async fn relevance_with_only_exclusions_gives_relevance_needs_word() {
    let db = seeded();
    let (status, body) = get(&db, "/v1/search?type=feed&not_host=x.com&sort=relevance").await;
    assert_eq!(status, 400, "ADR 0123 §1: got {body}");
    assert_eq!(body["code"], "relevance_needs_word", "got {body}");
}

#[tokio::test]
async fn a_request_with_no_term_or_only_medium_gives_missing_positive_term() {
    let db = seeded();
    for uri in [
        "/v1/search",
        "/v1/search?type=feed",
        "/v1/search?type=feed&medium=music",
    ] {
        let (status, body) = get(&db, uri).await;
        assert_eq!(status, 400, "{uri}: got {body}");
        assert_eq!(
            body["code"], "missing_positive_term",
            "ADR 0123 §1: {uri} has no word, no positive filter and no exclusion, got {body}"
        );
    }
}

#[tokio::test]
async fn the_capabilities_name_both_additions() {
    let db = seeded();
    let (status, body) = get(&db, "/v1/node/capabilities").await;
    assert_eq!(status, 200, "got {body}");
    let names: Vec<&str> = body["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    for name in ["search_exclusion_only", "host_list"] {
        assert!(
            names.contains(&name),
            "ADR 0123: {name} missing, got {names:?}"
        );
    }
}

#[tokio::test]
async fn the_host_list_gives_each_host_once_in_host_order() {
    let db = seeded();
    let (status, body) = get(&db, "/v1/hosts").await;
    assert_eq!(status, 200, "got {body}");
    assert_eq!(
        host_rows(&body),
        vec![
            ("a.com".to_owned(), 1),
            ("sub.x.com".to_owned(), 1),
            ("x.com".to_owned(), 2),
        ],
        "ADR 0123 §2: an exact host count, a publisher feed counts, and a feed \
         with no host or no index row does not"
    );
    assert_eq!(body["pagination"]["has_more"], false, "got {body}");
}

#[tokio::test]
async fn from_starts_the_host_list_in_lower_case() {
    let db = seeded();
    let (status, body) = get(&db, "/v1/hosts?from=S").await;
    assert_eq!(status, 200, "got {body}");
    assert_eq!(
        host_rows(&body)
            .into_iter()
            .map(|(host, _)| host)
            .collect::<Vec<_>>(),
        vec!["sub.x.com", "x.com"],
        "ADR 0123 §2: from starts at the first host equal to or after it"
    );
}

#[tokio::test]
async fn the_cursor_pages_the_host_list() {
    let db = seeded();
    let mut hosts = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..10 {
        let mut uri = "/v1/hosts?limit=1&from=zzz".to_owned();
        if let Some(c) = &cursor {
            uri.push_str("&cursor=");
            uri.push_str(c);
        } else {
            uri = "/v1/hosts?limit=1".to_owned();
        }
        let (status, body) = get(&db, &uri).await;
        assert_eq!(status, 200, "{uri}: got {body}");
        hosts.extend(host_rows(&body).into_iter().map(|(host, _)| host));
        match body["pagination"]["cursor"].as_str() {
            Some(next) if body["pagination"]["has_more"] == true => {
                cursor = Some(next.to_owned());
            }
            _ => break,
        }
    }
    assert_eq!(
        hosts,
        vec!["a.com", "sub.x.com", "x.com"],
        "ADR 0123 §2: the cursor gives each host once, and a request with \
         cursor ignores from"
    );
}
