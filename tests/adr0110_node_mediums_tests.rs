//! ADR 0110 task 002: the node reads its medium groups and keeps the group of
//! each feed.

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use stophammer::node_mediums::{self, NodeMediums};
use stophammer_parser::medium_group::{Admission, NodeMedium};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "adr0110-node-mediums-token";

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect()
}

fn summary(mediums: &NodeMediums) -> Vec<(String, String)> {
    mediums
        .to_node_mediums()
        .into_iter()
        .map(|medium| (medium.group, medium.admission.as_str().to_string()))
        .collect()
}

fn pair(group: &str, admission: &str) -> (String, String) {
    (group.to_string(), admission.to_string())
}

#[test]
fn node_mediums_parse_the_environment() {
    let none = NodeMediums::from_vars(&HashMap::new()).expect("no variables");
    assert_eq!(summary(&none), vec![pair("music", "open")]);

    let both = NodeMediums::from_vars(&vars(&[
        ("NODE_MEDIUMS", "music,podcast"),
        ("MEDIUM_ADMISSION_PODCAST", "list"),
        ("VERIFIER_CHAIN_PODCAST", "feed_guid"),
    ]))
    .expect("two groups");
    assert_eq!(
        summary(&both),
        vec![pair("music", "open"), pair("podcast", "list")]
    );
    assert_eq!(both.groups[1].chain.as_deref(), Some("feed_guid"));
}

#[test]
fn open_podcast_group_needs_music_podcast_and_gets_the_default_chain() {
    let short_chain = NodeMediums::from_vars(&vars(&[
        ("NODE_MEDIUMS", "music,podcast"),
        ("VERIFIER_CHAIN_PODCAST", "feed_guid"),
    ]))
    .expect("from_vars does not run the check of ADR 0114 §1.4");
    let error = short_chain
        .check_music_podcast()
        .expect_err("open podcast group needs music_podcast");
    assert_eq!(
        error,
        "ADR 0114 §1.4: the open group podcast needs music_podcast in VERIFIER_CHAIN_PODCAST. Add music_podcast to the chain."
    );

    let listed = NodeMediums::from_vars(&vars(&[
        ("NODE_MEDIUMS", "music,podcast"),
        ("MEDIUM_ADMISSION_PODCAST", "list"),
        ("VERIFIER_CHAIN_PODCAST", "feed_guid"),
    ]))
    .expect("list group");
    listed
        .check_music_podcast()
        .expect("the check applies only to an open group");

    let settings = NodeMediums::from_vars(&vars(&[("NODE_MEDIUMS", "music,podcast")]))
        .expect("default podcast chain");
    settings
        .check_music_podcast()
        .expect("the default chain names music_podcast");
    assert_eq!(
        settings.groups[1].chain.as_deref(),
        Some("content_hash,feed_guid,podcast_support,music_podcast,enclosure_type")
    );
}

#[test]
fn publisher_chain_defaults_and_checks_its_verifiers() {
    let defaults = NodeMediums::from_vars(&HashMap::new()).expect("default settings");
    assert_eq!(defaults.publisher_chain, None);

    let settings = NodeMediums::from_vars(&vars(&[("VERIFIER_CHAIN_PUBLISHER", "feed_guid")]))
        .expect("publisher chain");
    assert_eq!(settings.publisher_chain.as_deref(), Some("feed_guid"));

    let error = NodeMediums::from_vars(&vars(&[("VERIFIER_CHAIN_PUBLISHER", "unknown")]))
        .expect_err("unknown publisher verifier must stop start");
    assert!(error.contains("VERIFIER_CHAIN_PUBLISHER"));
}

/// A label, the variables and the section that the error must name.
type BadCase<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);

#[test]
fn node_mediums_refuse_each_bad_value() {
    let cases: Vec<BadCase> = vec![
        (
            "an unknown group",
            vec![("NODE_MEDIUMS", "music,video")],
            "ADR 0110 §2.1",
        ),
        (
            "a repeated group",
            vec![("NODE_MEDIUMS", "music,music")],
            "ADR 0110 §2.1",
        ),
        (
            "an empty list",
            vec![("NODE_MEDIUMS", " , ")],
            "ADR 0110 §2.1",
        ),
        (
            "VERIFIER_CHAIN_MUSIC",
            vec![("VERIFIER_CHAIN_MUSIC", "content_hash")],
            "ADR 0110 §4.6",
        ),
        (
            "an admission of a group the node does not hold",
            vec![
                ("NODE_MEDIUMS", "music"),
                ("MEDIUM_ADMISSION_PODCAST", "list"),
            ],
            "ADR 0110 §4.6",
        ),
        (
            "a chain of an unknown group name",
            vec![("VERIFIER_CHAIN_VIDEO", "content_hash")],
            "ADR 0110 §4.6",
        ),
        (
            "an admission value that is not known",
            vec![("MEDIUM_ADMISSION_MUSIC", "rule")],
            "ADR 0110 §3.1",
        ),
        (
            "a chain with an unknown verifier",
            vec![
                ("NODE_MEDIUMS", "music,podcast"),
                ("VERIFIER_CHAIN_PODCAST", "no_such_verifier"),
            ],
            "ADR 0110 §4.6",
        ),
    ];
    for (label, pairs, section) in cases {
        let err = NodeMediums::from_vars(&vars(&pairs))
            .expect_err(&format!("{label} must give an error"));
        assert!(
            err.contains(section),
            "{label}: the error must name {section}, got: {err}"
        );
    }
}

fn feed(guid: &str, raw_medium: Option<&str>) -> stophammer::model::Feed {
    stophammer::model::Feed {
        feed_guid: guid.into(),
        feed_url: format!("https://example.com/{guid}.xml"),
        title: format!("Feed {guid}"),
        title_lower: format!("feed {guid}"),
        description: None,
        image_url: None,
        publisher: None,
        language: None,
        explicit: false,
        itunes_type: None,
        release_artist: None,
        release_artist_sort: None,
        release_date: None,
        release_kind: None,
        episode_count: 0,
        newest_item_at: None,
        oldest_item_at: None,
        created_at: 1_000_000,
        updated_at: 1_000_000,
        raw_medium: raw_medium.map(str::to_string),
        last_build_date: None,
        release_artist_source: None,
    }
}

fn medium_group_of_feed(conn: &Connection, guid: &str) -> Option<String> {
    conn.query_row(
        "SELECT medium_group FROM feeds WHERE feed_guid = ?1",
        params![guid],
        |row| row.get(0),
    )
    .expect("read medium_group")
}

#[test]
fn a_removed_group_with_a_feed_stops_the_start() {
    let mut conn = common::test_db();
    let both = NodeMediums::from_vars(&vars(&[
        ("NODE_MEDIUMS", "music,podcast"),
        ("VERIFIER_CHAIN_PODCAST", "feed_guid"),
    ]))
    .expect("two groups");
    let music_only = NodeMediums::from_vars(&HashMap::new()).expect("music only");

    node_mediums::check_and_store(&mut conn, &both).expect("first start writes the set");
    assert_eq!(node_mediums::read_stored(&conn).expect("read").len(), 2);

    stophammer::db::upsert_feed(&conn, &feed("podcast-feed", Some("podcast"))).expect("feed");
    let err = node_mediums::check_and_store(&mut conn, &music_only)
        .expect_err("a podcast feed blocks the removal");
    assert!(err.contains("ADR 0110 §2.2"), "got: {err}");
    assert_eq!(
        node_mediums::read_stored(&conn).expect("read").len(),
        2,
        "a refused start keeps the stored set"
    );

    conn.execute("DELETE FROM feeds", []).expect("delete feeds");
    node_mediums::check_and_store(&mut conn, &music_only).expect("no feed, so the start writes");
    let stored = node_mediums::read_stored(&conn).expect("read");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].group, "music");
}

fn migration_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir("migrations")
        .expect("read migrations directory")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sql"))
        .collect();
    paths.sort();
    paths
}

#[test]
fn the_migration_fills_the_medium_group() {
    let conn = Connection::open_in_memory().expect("open");
    for path in migration_paths() {
        let name = path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .expect("name")
            .to_string();
        if name.as_str() >= "0068_medium_groups.sql" {
            continue;
        }
        // The runner turns foreign keys off for some migrations. The fixture
        // has no rows at that point, so the plain batch is enough.
        conn.execute_batch(&std::fs::read_to_string(&path).expect("read"))
            .expect("apply migration");
    }
    let sql_0068 = std::fs::read_to_string("migrations/0068_medium_groups.sql").expect("read 0068");
    for (guid, medium) in [
        ("f-music", Some("music")),
        ("f-musicl", Some("musicL")),
        ("f-podcast", Some("podcast")),
        ("f-publisher", Some("publisher")),
        ("f-upper", Some("MUSIC")),
    ] {
        conn.execute(
            "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, created_at, updated_at, raw_medium) \
             VALUES (?1, ?2, 't', 't', 1, 1, ?3)",
            params![guid, format!("https://example.com/{guid}"), medium],
        )
        .expect("insert feed");
    }
    conn.execute_batch(&sql_0068).expect("apply 0068");

    assert_eq!(
        medium_group_of_feed(&conn, "f-music").as_deref(),
        Some("music")
    );
    assert_eq!(
        medium_group_of_feed(&conn, "f-musicl").as_deref(),
        Some("music")
    );
    assert_eq!(
        medium_group_of_feed(&conn, "f-podcast").as_deref(),
        Some("podcast")
    );
    assert_eq!(medium_group_of_feed(&conn, "f-publisher"), None);
    assert_eq!(
        medium_group_of_feed(&conn, "f-upper").as_deref(),
        Some("music")
    );
}

fn state(db: Arc<std::sync::Mutex<Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("adr0110-node-mediums-signer"));
    let chain = stophammer::verify::build_chain(
        &stophammer::verify::ChainSpec { names: vec![] },
        TOKEN.to_string(),
    );
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        node_pubkey_hex: signer.pubkey_hex().to_string(),
        signer,
        admin_token: "adr0110-admin".into(),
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

#[tokio::test]
async fn a_feed_write_sets_the_medium_group() {
    let db = common::test_db_arc();
    let st = state(Arc::clone(&db));

    // Ingest of a music feed.
    let url = "https://example.com/ingested-music.xml";
    let payload = json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": "adr0110-ingest-1",
        "feed_data": {
            "feed_guid": "ingested-music",
            "title": "Ingested Music",
            "raw_medium": "music",
            "explicit": false,
            "tracks": [],
            "remote_items": []
        }
    });
    let response = stophammer::api::build_router(Arc::clone(&st))
        .oneshot(
            Request::post("/ingest/feed")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&payload).expect("json")))
                .expect("request"),
        )
        .await
        .expect("response");
    assert!(
        response.status().is_success(),
        "ingest: {}",
        response.status()
    );
    {
        let conn = db.lock().expect("lock");
        assert_eq!(
            medium_group_of_feed(&conn, "ingested-music").as_deref(),
            Some("music")
        );
    }

    // Apply of a podcast `FeedUpserted` on a community database.
    let (pool, _dir) = common::test_db_pool();
    let signer = common::temp_signer("adr0110-apply-signer");
    let podcast = feed("applied-podcast", Some("podcast"));
    let payload_json = serde_json::to_string(&stophammer::event::FeedUpsertedPayload {
        feed: podcast.clone(),
        reason: None,
    })
    .expect("payload");
    let (signed_by, signature) = signer.sign_event(
        "evt-adr0110-podcast",
        &stophammer::event::EventType::FeedUpserted,
        &payload_json,
        "applied-podcast",
        1_000_000,
        1,
    );
    let event = stophammer::event::Event {
        event_id: "evt-adr0110-podcast".into(),
        event_type: stophammer::event::EventType::FeedUpserted,
        payload: stophammer::event::EventPayload::FeedUpserted(
            stophammer::event::FeedUpsertedPayload {
                feed: podcast,
                reason: None,
            },
        ),
        payload_json,
        subject_guid: "applied-podcast".into(),
        signed_by,
        signature,
        seq: 1,
        created_at: 1_000_000,
        warnings: vec![],
    };
    stophammer::apply::apply_single_event(&pool, &event).expect("apply");
    let reader = pool.reader().expect("reader");
    assert_eq!(
        medium_group_of_feed(&reader, "applied-podcast").as_deref(),
        Some("podcast")
    );
}

async fn get_node_info(st: &Arc<stophammer::api::AppState>) -> Value {
    let response = stophammer::api::build_router(Arc::clone(st))
        .oneshot(
            Request::get("/node/info")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert!(response.status().is_success());
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("json")
}

#[tokio::test]
async fn node_info_gives_the_mediums() {
    let db = common::test_db_arc();
    let st = state(Arc::clone(&db));

    // A node that never stored a set answers with the default of §8.2.
    let info = get_node_info(&st).await;
    assert_eq!(
        info["mediums"],
        json!([{"group": "music", "admission": "open"}])
    );

    let mediums = NodeMediums::from_vars(&vars(&[
        ("NODE_MEDIUMS", "podcast,music"),
        ("MEDIUM_ADMISSION_PODCAST", "list"),
        ("VERIFIER_CHAIN_PODCAST", "feed_guid"),
    ]))
    .expect("groups");
    {
        let mut conn = db.lock().expect("lock");
        node_mediums::check_and_store(&mut conn, &mediums).expect("store");
    }
    let info = get_node_info(&st).await;
    assert_eq!(
        info["mediums"],
        json!([
            {"group": "podcast", "admission": "list"},
            {"group": "music", "admission": "open"}
        ])
    );
}

fn pool_with_file() -> (stophammer::db_pool::DbPool, tempfile::TempDir) {
    common::test_db_pool()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .expect("client")
}

fn stored(pool: &stophammer::db_pool::DbPool) -> Vec<NodeMedium> {
    let conn = pool.reader().expect("reader");
    node_mediums::read_stored(&conn).expect("read")
}

fn spawn_community(
    dir: &std::path::Path,
    primary_url: &str,
    extra: &[(&str, &str)],
) -> std::process::Child {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_stophammer"));
    command
        .env("NODE_MODE", "community")
        .env("DB_PATH", dir.join("community.db"))
        .env("KEY_PATH", dir.join("signing.key"))
        .env("BIND", "127.0.0.1:0")
        .env("PRIMARY_URL", primary_url)
        .env("NODE_ADDRESS", "http://127.0.0.1:1")
        .env_remove("NODE_MEDIUMS")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (name, value) in extra {
        command.env(name, value);
    }
    command.spawn().expect("spawn the node")
}

#[tokio::test]
async fn community_node_reads_the_groups_of_its_primary() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/node/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "node_pubkey": "ab",
            "mediums": [
                {"group": "music", "admission": "open"},
                {"group": "podcast", "admission": "list"}
            ]
        })))
        .mount(&server)
        .await;

    // A read stores the set.
    let (pool, _dir) = pool_with_file();
    let read = stophammer::community::sync_primary_mediums(&client(), &server.uri(), 1, &pool)
        .await
        .expect("read");
    assert_eq!(read.len(), 2);
    assert_eq!(stored(&pool), read);

    // A failed read with a stored set uses the set.
    let used =
        stophammer::community::sync_primary_mediums(&client(), "http://127.0.0.1:1", 1, &pool)
            .await
            .expect("stored set");
    assert_eq!(used, read);

    // A failed read with no stored set stops the start.
    let (empty_pool, _dir2) = pool_with_file();
    let err = stophammer::community::sync_primary_mediums(
        &client(),
        "http://127.0.0.1:1",
        1,
        &empty_pool,
    )
    .await
    .expect_err("no stored set");
    assert!(err.contains("ADR 0110 §2.3"), "got: {err}");

    // An answer with no `mediums` gives the default of §8.2.
    let old = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/node/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"node_pubkey": "ab"})))
        .mount(&old)
        .await;
    let (old_pool, _dir3) = pool_with_file();
    let default = stophammer::community::sync_primary_mediums(&client(), &old.uri(), 1, &old_pool)
        .await
        .expect("default");
    assert_eq!(
        default,
        vec![NodeMedium {
            group: "music".into(),
            admission: Admission::Open
        }]
    );

    // NODE_MEDIUMS on a community node stops the start.
    let dir = tempfile::tempdir().expect("dir");
    let child = spawn_community(dir.path(), &server.uri(), &[("NODE_MEDIUMS", "music")]);
    let output = tokio::task::spawn_blocking(move || child.wait_with_output())
        .await
        .expect("join")
        .expect("output");
    assert!(!output.status.success(), "the node must stop");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(text.contains("ADR 0110 §2.3"), "got: {text}");

    // With PRIMARY_PUBKEY set, the node still reads `mediums` before it runs.
    let dir = tempfile::tempdir().expect("dir");
    let mut child = spawn_community(
        dir.path(),
        &server.uri(),
        &[("PRIMARY_PUBKEY", "00".repeat(32).as_str())],
    );
    let db_path = dir.path().join("community.db");
    let mut found = Vec::new();
    for _ in 0..100 {
        if db_path.exists()
            && let Ok(conn) =
                Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            && let Ok(rows) = node_mediums::read_stored(&conn)
            && !rows.is_empty()
        {
            found = rows;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(found, read, "the node must store the groups of its primary");
}

/// ADR 0110 §4.6: `ChainSpec::parse_checked` accepts only the names that
/// `build_chain` builds. If this test fails, a verifier was added to or removed
/// from `build_chain` without the same change to `ChainSpec::KNOWN_VERIFIERS`.
/// Change the two lists together in `src/verify.rs`.
#[test]
fn each_known_verifier_builds() {
    for name in stophammer::verify::ChainSpec::KNOWN_VERIFIERS {
        let spec = stophammer::verify::ChainSpec::parse_checked(name)
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        let chain = stophammer::verify::build_chain(&spec, "token".to_string());
        let shown = format!("{chain:?}");
        assert!(
            shown.contains(&format!("\"{name}\"")),
            "ADR 0110 §4.6: build_chain skipped {name}. Add {name} to build_chain \
             in src/verify.rs, or remove it from ChainSpec::KNOWN_VERIFIERS: {shown}"
        );
    }
}
