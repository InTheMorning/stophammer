//! Stophammer binary entry point.
//!
//! Selects primary or community mode based on the `NODE_MODE` environment
//! variable, initialises the database, signing key, and rate limiter, then
//! serves the appropriate Axum router over plain HTTP or ACME-provisioned TLS.

use mimalloc::MiMalloc;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

use std::process::ExitCode;

use stophammer::{
    api, blocks, community, db, db_pool, event_log, live, node_mediums, query, request_timing,
    signing, tls, verify,
};

#[tokio::main]
async fn main() -> ExitCode {
    // musicindex ADR 0083 R-VERSION-2: `--version` prints one line and stops.
    // It is command output, not a log line, so it goes to stdout.
    if std::env::args().skip(1).any(|arg| arg == "--version") {
        use std::io::Write as _;
        let line = stophammer::BUILD_INFO.version_line();
        return match writeln!(std::io::stdout(), "{line}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    // SAFETY: Startup has not used SQLite or started tasks that use it.
    let sqlite_config = unsafe { db::disable_sqlite_memory_counter() };
    // ADR 0134 §5: the removal of the repeated events is a command, not a node.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args
        .first()
        .is_some_and(|arg| arg == REMOVE_REPEATED_EVENTS)
    {
        // The counter costs only speed, so the command does not report an error.
        return remove_repeated_events(&args[1..]);
    }
    init_tracing();
    if let Err(error) = sqlite_config {
        tracing::warn!(%error, "SQLite kept its memory counter, so parallel reads are slower");
    }
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "startup failed");
            ExitCode::FAILURE
        }
    }
}

/// The command of ADR 0134. The operations guide searches the binary for this
/// name before the step, because an earlier binary starts a node instead.
const REMOVE_REPEATED_EVENTS: &str = "remove-repeated-events";

/// Writes a copy of a database without its repeated events (ADR 0134 §5).
fn remove_repeated_events(paths: &[std::ffi::OsString]) -> ExitCode {
    use std::io::Write as _;
    let [source, target] = paths else {
        let _ = writeln!(
            std::io::stderr(),
            "usage: stophammer {REMOVE_REPEATED_EVENTS} DATABASE NEW_FILE"
        );
        return ExitCode::from(2);
    };
    let written = match event_log::write_reduced_database(source.as_ref(), target.as_ref()) {
        Ok(report) => writeln!(
            std::io::stdout(),
            "events before {}, removed {}, highest seq {}\n\
             database {} bytes, new file {} bytes, -wal file of the copy {} bytes\n\
             checks of the new file: ok",
            report.events_before,
            report.removed,
            report.highest_seq,
            report.bytes_before,
            report.bytes_after,
            report.wal_bytes,
        ),
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "STOP: {err}");
            return ExitCode::FAILURE;
        }
    };
    if written.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

type StartupError = Box<dyn std::error::Error + Send + Sync>;

fn startup_error(msg: impl Into<String>) -> StartupError {
    Box::new(std::io::Error::other(msg.into()))
}

/// Reads `CONFIRMING_RELAY_HOSTS` for ADR 0064 section 3.
///
/// Splits the value on commas, trims each part, and drops an empty part.
/// Gives an empty list when the variable is not set.
fn confirming_relay_hosts_from_env() -> Vec<String> {
    std::env::var("CONFIRMING_RELAY_HOSTS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

/// Reads the return cooldown of ADR 0096 from three server variables.
///
/// Each variable gives a count of seconds. A variable that is not set keeps
/// its ADR 0097 default. A value that is not a whole number of zero or more
/// keeps its ADR 0097 default and gives a warning.
fn return_cooldown_from_env() -> db::ReturnCooldown {
    let read = |name: &str, default: i64| -> i64 {
        let Ok(raw) = std::env::var(name) else {
            return default;
        };
        match raw.trim().parse::<i64>() {
            Ok(value) if value >= 0 => value,
            _ => {
                tracing::warn!(
                    variable = name,
                    value = %raw,
                    default,
                    "ADR 0096: the value is not a whole number of zero or more; the node uses the ADR 0097 default"
                );
                default
            }
        }
    };
    let defaults = db::ReturnCooldown::DEFAULT;
    db::ReturnCooldown {
        base_secs: read("MOVE_RETURN_WAIT_SECS", defaults.base_secs),
        limit_secs: read("MOVE_RETURN_WAIT_LIMIT_SECS", defaults.limit_secs),
        reset_secs: read("MOVE_RETURN_COUNT_RESET_SECS", defaults.reset_secs),
    }
}

fn init_tracing() {
    // FG-01 structured logging — 2026-03-13
    let (env_filter, invalid_filter_error) =
        match tracing_subscriber::EnvFilter::try_from_default_env() {
            Ok(filter) => (filter, None),
            Err(err) => (
                tracing_subscriber::EnvFilter::new("stophammer=info"),
                Some(err),
            ),
        };
    tracing_subscriber::fmt().with_env_filter(env_filter).init();
    if let Some(err) = invalid_filter_error {
        tracing::warn!(error = %err, "invalid RUST_LOG, defaulting to stophammer=info");
    }
}

async fn run() -> Result<(), StartupError> {
    let db_path =
        std::env::var("DB_PATH").unwrap_or_else(|_| stophammer::db::DEFAULT_DB_PATH.into());
    let key_path = std::env::var("KEY_PATH").unwrap_or_else(|_| "signing.key".into());
    let bind_addr = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8008".into());
    let node_mode = std::env::var("NODE_MODE").unwrap_or_else(|_| "primary".into());

    // ADR 0064 section 3: read the confirming relay hosts before either
    // start path runs, so a primary and a community node agree on the list.
    live::set_confirming_relay_hosts(confirming_relay_hosts_from_env());

    // ADR 0096: the operator sets the return cooldown of ADR 0083 section 5.
    let return_cooldown = return_cooldown_from_env();
    tracing::info!(?return_cooldown, "return cooldown of a feed move");
    db::set_return_cooldown(return_cooldown);

    // Issue-WAL-POOL — 2026-03-14: use DbPool (writer + reader pool) instead of
    // single Arc<Mutex<Connection>>.
    let open_started = std::time::Instant::now();
    let pool = db_pool::DbPool::open(std::path::Path::new(&db_path))
        .map_err(|err| startup_error(format!("failed to open database pool: {err}")))?;
    tracing::info!(
        elapsed_ms = open_started.elapsed().as_millis(),
        "opened the database and ran the migrations"
    );
    spawn_optimize_task(pool.clone());
    let signer = signing::NodeSigner::load_or_create(&key_path)
        .map_err(|err| startup_error(format!("failed to load signing key: {err}")))?;
    let pubkey = signer.pubkey_hex().to_string();

    match node_mode.as_str() {
        "community" => run_community(pool, signer, pubkey, bind_addr).await,
        _ => run_primary(pool, signer, pubkey, bind_addr).await,
    }
}

// ── Primary mode ─────────────────────────────────────────────────────────────

/// The interval between two runs of `PRAGMA optimize` on the writer.
const OPTIMIZE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// Runs `PRAGMA optimize` on the writer after the start and then at each
/// [`OPTIMIZE_INTERVAL`], so that the planner statistics follow the rows
/// that the crawls add. The first run does not delay the start.
fn spawn_optimize_task(pool: db_pool::DbPool) {
    drop(tokio::spawn(async move {
        let mut tick = tokio::time::interval(OPTIMIZE_INTERVAL);
        let mut first = true;
        loop {
            // The first tick completes at once.
            tick.tick().await;
            let pool = pool.clone();
            let started = std::time::Instant::now();
            let result = tokio::task::spawn_blocking(move || {
                let conn = pool
                    .writer()
                    .lock()
                    .map_err(|_poison| db::DbError::Poisoned)?;
                db::optimize(&conn, first)
            })
            .await;
            let elapsed_ms = started.elapsed().as_millis();
            match result {
                Ok(Ok(())) => tracing::info!(elapsed_ms, first, "PRAGMA optimize ran"),
                Ok(Err(err)) => tracing::warn!(error = %err, "PRAGMA optimize failed"),
                Err(err) => tracing::warn!(error = %err, "PRAGMA optimize task failed"),
            }
            first = false;
        }
    }));
}

/// The interval at which the list copy task reads the highest `seq` of the
/// event log (ADR 0119 §3).
const LIST_COPY_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Starts the task of ADR 0119 §3. At the start it builds each list copy of
/// each held group. Then, each second, it builds each stale copy again, so
/// that no client read waits for a build.
fn spawn_list_copy_task(state: std::sync::Arc<api::AppState>) {
    drop(tokio::spawn(async move {
        let mut tick = tokio::time::interval(LIST_COPY_POLL_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // The first tick completes at once.
            tick.tick().await;
            let state = std::sync::Arc::clone(&state);
            let result = tokio::task::spawn_blocking(move || {
                let conn = state.db.reader().map_err(|err| err.to_string())?;
                for group in state.groups.held_groups() {
                    state
                        .list_copies
                        .refresh_stale(&conn, group)
                        .map_err(|err| err.message)?;
                }
                Ok::<(), String>(())
            })
            .await;
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(error, "list copy build failed"),
                Err(err) => tracing::warn!(error = %err, "list copy task failed"),
            }
        }
    }));
}

async fn run_primary(
    db: db_pool::DbPool,
    signer: signing::NodeSigner,
    pubkey: String,
    bind_addr: String,
) -> Result<(), StartupError> {
    let crawl_token = std::env::var("CRAWL_TOKEN")
        .map_err(|err| startup_error(format!("CRAWL_TOKEN env var required: {err}")))?;
    // ADR 0051 section 4: the node must not start with no real crawl token.
    verify::require_crawl_token(&crawl_token).map_err(startup_error)?;
    let admin_token = std::env::var("ADMIN_TOKEN").unwrap_or_default();
    let sync_token = community::load_sync_auth_from_env();
    if sync_token.is_none() {
        tracing::warn!(
            "SYNC_TOKEN env var is not set — sync/events, sync/peers, sync/register, and sync/reconcile will return 403 on this primary."
        );
    }
    let chain = verify::build_chain(&verify::ChainSpec::from_env(), crawl_token.clone());

    // ADR 0110 sections 2 and 4: read the group set, check it against the
    // stored set and store it. The node does not start on a wrong value.
    let node_mediums = node_mediums::NodeMediums::from_env().map_err(startup_error)?;
    {
        let mut conn = db
            .writer()
            .lock()
            .map_err(|_poison| startup_error("db mutex poisoned at startup"))?;
        node_mediums::check_and_store(&mut conn, &node_mediums).map_err(startup_error)?;
    }
    tracing::info!(
        mediums = ?node_mediums.to_node_mediums(),
        "medium groups of this node"
    );

    // Seed push_subscribers from DB at startup.
    // Issue-WAL-POOL — 2026-03-14: use writer for startup reads (pool not yet shared)
    let push_subscribers = {
        let conn = db
            .writer()
            .lock()
            .map_err(|_poison| startup_error("db mutex poisoned at startup"))?;
        let map = db::push_subscribers_at_start(&conn).unwrap_or_else(|err| {
            tracing::error!(
                error = %err,
                "could not read the push peers at start; the push cache stays empty until each \
                 peer registers again (ADR 0016)"
            );
            std::collections::HashMap::new()
        });
        drop(conn);
        std::sync::Arc::new(std::sync::RwLock::new(map))
    };

    // ADR 0053 section 2: seed durable block rows from the environment
    // before the router starts. A community node does not seed.
    {
        let mut conn = db
            .writer()
            .lock()
            .map_err(|_poison| startup_error("db mutex poisoned at startup"))?;
        let entries = blocks::blocks_from_env();
        let seeded = blocks::seed_blocks(&mut conn, &entries, &signer, db::unix_now())
            .map_err(|err| startup_error(format!("failed to seed feed blocks: {err}")))?;
        tracing::info!(seeded, "seeded feed blocks from environment");
        // ADR 0079 §4: write a hold for each GUID that an earlier retire freed.
        db::fill_retired_source_holds(&mut conn)
            .map_err(|err| startup_error(format!("failed to fill retired source holds: {err}")))?;
    }

    let push_client = reqwest::Client::builder()
        .user_agent(stophammer::USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|err| startup_error(format!("failed to build push HTTP client: {err}")))?;

    let state = std::sync::Arc::new(api::AppState {
        db,
        chain: std::sync::Arc::new(chain),
        signer: std::sync::Arc::new(signer),
        node_pubkey_hex: pubkey,
        admin_token,
        // Finding-3 separate sync token — 2026-03-13
        sync_token,
        push_client,
        push_subscribers,
        push_queue: std::sync::Arc::new(api::PushQueue::default()),
        sse_registry: std::sync::Arc::new(api::SseRegistry::new()),
        list_copies: query::ListCopies::default(),
        #[cfg(feature = "test-util")]
        skip_ssrf_validation: false,
        groups: std::sync::Arc::new(node_mediums::NodeGroups::from_settings(
            &node_mediums,
            &crawl_token,
        )),
    });

    spawn_list_copy_task(std::sync::Arc::clone(&state));
    let router = api::build_router(state);
    serve_with_optional_tls(router, &bind_addr).await
}

// ── Community mode ───────────────────────────────────────────────────────────

/// Reads the groups of the primary and stores them (ADR 0110 section 2.3).
/// Returns the set, which the read paths of the node follow (section 2.4).
async fn read_primary_mediums(
    primary_url: &str,
    db: &db_pool::DbPool,
) -> Result<Vec<stophammer_parser::medium_group::NodeMedium>, StartupError> {
    let client = reqwest::Client::builder()
        .user_agent(stophammer::USER_AGENT)
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|err| startup_error(format!("failed to build mediums client: {err}")))?;
    let mediums = community::sync_primary_mediums(&client, primary_url, 10, db)
        .await
        .map_err(startup_error)?;
    tracing::info!(?mediums, "medium groups of the primary");
    Ok(mediums)
}

#[expect(clippy::too_many_lines, reason = "AppState now includes the group set")]
async fn run_community(
    db: db_pool::DbPool,
    signer: signing::NodeSigner,
    pubkey: String,
    bind_addr: String,
) -> Result<(), StartupError> {
    // ADR 0110 section 2.3: a community node copies the groups of its primary.
    if std::env::var_os("NODE_MEDIUMS").is_some() {
        return Err(startup_error(
            "ADR 0110 §2.3: NODE_MEDIUMS is set on a community node. A community node \
             reads the groups of its primary. Remove NODE_MEDIUMS.",
        ));
    }
    let signer = std::sync::Arc::new(signer);
    let primary_url = std::env::var("PRIMARY_URL").map_err(|err| {
        startup_error(format!(
            "PRIMARY_URL env var required in community mode: {err}"
        ))
    })?;
    let node_address = std::env::var("NODE_ADDRESS").map_err(|err| {
        startup_error(format!(
            "NODE_ADDRESS env var required in community mode: {err}"
        ))
    })?;
    let poll_interval_secs = community::parse_or_default(
        std::env::var("POLL_INTERVAL_SECS").ok().as_deref(),
        community::DEFAULT_POLL_INTERVAL_SECS,
    );
    let push_timeout_secs = community::parse_or_default(
        std::env::var("PUSH_TIMEOUT_SECS").ok().as_deref(),
        community::DEFAULT_PUSH_TIMEOUT_SECS,
    );
    let sync_token = community::load_sync_auth_from_env();
    let admin_token = std::env::var("ADMIN_TOKEN").unwrap_or_default();

    // Shared atomic timestamp updated by the push handler.
    let last_push_at = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));

    // Auto-discover the primary's signing pubkey if PRIMARY_PUBKEY is not
    // explicitly configured. Fetches GET {PRIMARY_URL}/node/info with retries
    // so the community node works without any manual key distribution.
    let primary_pubkey_hex = if let Ok(pk) = std::env::var("PRIMARY_PUBKEY") {
        pk
    } else {
        // Issue-4 HTTPS pubkey discovery — 2026-03-13
        community::require_https_for_discovery(&primary_url).map_err(|err| {
            startup_error(format!("HTTPS required for pubkey auto-discovery: {err}"))
        })?;

        let discovery_client = reqwest::Client::builder()
            .user_agent(stophammer::USER_AGENT)
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .map_err(|err| startup_error(format!("failed to build discovery client: {err}")))?;
        // SP-06 startup guard — 2026-03-12
        community::fetch_primary_pubkey(&discovery_client, &primary_url, 10)
            .await
            .ok_or_else(|| {
                startup_error(format!(
                    "cannot determine primary node public key. set PRIMARY_PUBKEY or ensure the primary is reachable at {primary_url}"
                ))
            })?
    };

    // ADR 0110 section 2.3: read the groups of the primary before the first
    // apply. This read does not depend on PRIMARY_PUBKEY.
    let primary_mediums = read_primary_mediums(&primary_url, &db).await?;

    // Issue-SSE-PUBLISH — 2026-03-14: share a single SSE registry between the
    // readonly router and the community push handler so pushed events are
    // visible to SSE clients.
    let shared_sse_registry = std::sync::Arc::new(api::SseRegistry::new());

    let community_state = std::sync::Arc::new(community::CommunityState {
        db: db.clone(),
        primary_pubkey_hex: primary_pubkey_hex.clone(),
        last_push_at: std::sync::Arc::clone(&last_push_at),
        sse_registry: Some(std::sync::Arc::clone(&shared_sse_registry)),
    });

    let config = community::CommunityConfig {
        primary_url,
        node_address,
        poll_interval_secs,
        push_timeout_secs,
    };

    // Fire-and-forget sync task.
    let db_for_sync = db.clone();
    let signer_for_sync = std::sync::Arc::clone(&signer);
    let lpa_for_sync = std::sync::Arc::clone(&last_push_at);
    let sse_for_sync = Some(std::sync::Arc::clone(&shared_sse_registry));
    drop(tokio::spawn(community::run_community_sync(
        config,
        db_for_sync,
        signer_for_sync,
        lpa_for_sync,
        sse_for_sync,
    )));

    // Build merged router: readonly events API + push receiver. A community
    // node never serves POST /ingest/feed, so this chain is never queried,
    // but VerifierChain::new still requires a non-empty token (ADR 0051
    // section 4).
    let dummy_chain = verify::VerifierChain::new("community-node-unused-token".into(), vec![]);
    let push_client = reqwest::Client::builder()
        .user_agent(stophammer::USER_AGENT)
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|err| startup_error(format!("failed to build push HTTP client: {err}")))?;
    let readonly_state = std::sync::Arc::new(api::AppState {
        db,
        chain: std::sync::Arc::new(dummy_chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token,
        // Finding-3 separate sync token — 2026-03-13
        sync_token,
        push_client,
        push_subscribers: std::sync::Arc::new(std::sync::RwLock::new(
            std::collections::HashMap::new(),
        )),
        push_queue: std::sync::Arc::new(api::PushQueue::default()),
        sse_registry: shared_sse_registry,
        // A community node never serves POST /ingest/feed, so this list is
        // never read.
        list_copies: query::ListCopies::default(),
        #[cfg(feature = "test-util")]
        skip_ssrf_validation: false,
        groups: std::sync::Arc::new(node_mediums::NodeGroups::from_stored(&primary_mediums)),
    });

    spawn_list_copy_task(std::sync::Arc::clone(&readonly_state));
    let router = api::build_readonly_router(readonly_state)
        .merge(community::build_community_push_router(community_state));

    serve_with_optional_tls(router, &bind_addr).await
}

// ── SP-03 rate limiting middleware — 2026-03-13 ─────────────────────────────

/// Configures the rate limit and starts the task that removes idle keys
///
/// The serving layer applies the rate limit through `api::apply_rate_limit_layer`.
fn apply_rate_limit(router: axum::Router) -> axum::Router {
    use std::sync::Arc;

    let (rps, burst) = api::rate_limit_config();
    let limiter = Arc::new(api::build_rate_limiter(rps, burst));
    let trust_proxy = std::env::var("TRUST_PROXY")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);

    // Finding-SEC-2026-10-21 rate-limit key growth — 2026-10-21
    let sweeper = Arc::clone(&limiter);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(api::RATE_LIMIT_SWEEP_INTERVAL);
        loop {
            tick.tick().await;
            sweeper.retain_recent();
            sweeper.shrink_to_fit();
        }
    });

    api::apply_rate_limit_layer(router, limiter, trust_proxy)
}

// ── TLS / plain HTTP decision ────────────────────────────────────────────────

async fn serve_with_optional_tls(
    router: axum::Router,
    bind_addr: &str,
) -> Result<(), StartupError> {
    // SP-03 rate limiting — 2026-03-13
    let router = apply_rate_limit(router);
    let (interval, slow_limit) = request_timing::timing_config();
    let router = if let Some(interval) = interval {
        let times = std::sync::Arc::new(request_timing::RequestTimes::new(slow_limit));
        request_timing::spawn_summary_task(std::sync::Arc::clone(&times), interval);
        request_timing::apply_request_timing(router, times)
    } else {
        router
    };

    if let Ok(tls_domain) = std::env::var("TLS_DOMAIN") {
        let acme_email = std::env::var("TLS_ACME_EMAIL").map_err(|err| {
            startup_error(format!(
                "TLS_ACME_EMAIL required when TLS_DOMAIN is set: {err}"
            ))
        })?;
        let cert_path = std::env::var("TLS_CERT_PATH").unwrap_or_else(|_| "./tls/cert.pem".into());
        let key_path = std::env::var("TLS_KEY_PATH").unwrap_or_else(|_| "./tls/key.pem".into());
        let staging = std::env::var("TLS_ACME_STAGING")
            .map(|v| v == "true")
            .unwrap_or(false);

        let acme_account_path = std::env::var("TLS_ACME_ACCOUNT_PATH")
            .unwrap_or_else(|_| "./tls/acme-account.json".into());

        let acme_directory_url = std::env::var("TLS_ACME_DIRECTORY_URL")
            .ok()
            .filter(|s| !s.is_empty());

        let config = tls::TlsConfig {
            domain: tls_domain,
            acme_email,
            cert_path: cert_path.clone().into(),
            key_path: key_path.clone().into(),
            acme_account_path: acme_account_path.into(),
            staging,
            acme_directory_url,
        };

        if tls::cert_needs_renewal(&config.cert_path) {
            tls::provision_certificate(&config).await.map_err(|err| {
                startup_error(format!(
                    "ACME provisioning failed — cannot start in TLS mode: {err}"
                ))
            })?;
        }
        let rustls_config =
            axum_server::tls_rustls::RustlsConfig::from_pem_file(&cert_path, &key_path)
                .await
                .map_err(|err| startup_error(format!("failed to load TLS cert/key: {err}")))?;
        tls::spawn_renewal_task(config, rustls_config.clone());

        let addr: std::net::SocketAddr = bind_addr.parse().map_err(|err| {
            startup_error(format!(
                "BIND must be a valid socket address ({bind_addr}): {err}"
            ))
        })?;

        // Issue-15 expect messages — 2026-03-13
        tracing::info!(bind = %bind_addr, "stophammer listening (HTTPS)");
        axum_server::bind_rustls(addr, rustls_config)
            .serve(router.into_make_service_with_connect_info::<std::net::SocketAddr>())
            .await
            .map_err(|err| {
                startup_error(format!("failed to bind/serve HTTPS on {bind_addr}: {err}"))
            })?;
    } else {
        // Plain HTTP fallback.
        tracing::warn!(
            "TLS_DOMAIN not set — node is serving plain HTTP. The admin token, the sync token, and the crawl token are transmitted unencrypted. Set TLS_DOMAIN and TLS_ACME_EMAIL for production use."
        );

        // Issue-15 expect messages — 2026-03-13
        let listener = tokio::net::TcpListener::bind(bind_addr)
            .await
            .map_err(|err| {
                startup_error(format!("failed to bind/serve HTTP on {bind_addr}: {err}"))
            })?;
        tracing::info!(bind = %bind_addr, "stophammer listening (plain HTTP)");
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .map_err(|err| startup_error(format!("failed to bind/serve HTTP on {bind_addr}: {err}")))?;
    }
    Ok(())
}
