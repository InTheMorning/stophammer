// Rust guideline compliant (M-APP-ERROR, M-MODULE-DOCS) — 2026-03-09

//! Community node mode: syncs events from a primary node and serves a
//! read-only API with a push-receive endpoint.
//!
//! On startup the community node:
//! 1. Registers its push URL with the primary (`POST /sync/register`). The
//!    primary is the only peer bootstrap (ADR 0075).
//! 2. Restores its `last_seq` cursor from the local DB.
//! 3. Runs a poll-loop fallback: polls the primary only when no push has
//!    been received for `push_timeout_secs` (default 90s).
//!
//! The push handler (`POST /sync/push`) is served on the same port and
//! updates `last_push_at` so the poll-loop stays quiet while pushes arrive.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    routing::post,
};

use stophammer_parser::medium_group::{NodeMedium, node_mediums_or_default};

use crate::{apply, db, db_pool, node_mediums, signing, sync};

/// Seconds between two iterations of the fallback poll loop when
/// `POLL_INTERVAL_SECS` is unset or not a number (ADR 0016).
pub const DEFAULT_POLL_INTERVAL_SECS: u64 = 300;

/// Seconds with no push before the fallback poll runs, when
/// `PUSH_TIMEOUT_SECS` is unset or not a number (ADR 0016).
pub const DEFAULT_PUSH_TIMEOUT_SECS: i64 = 90;

/// Parses an optional environment value, and gives `default` when the value
/// is absent or does not parse.
#[must_use]
pub fn parse_or_default<T: std::str::FromStr>(value: Option<&str>, default: T) -> T {
    value.and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Seconds between retry attempts when polling for the primary's pubkey.
///
/// The primary may still be starting when the community node boots.
/// 2 seconds is short enough for fast startup but long enough to avoid
/// hammering a booting primary.
const RETRY_BACKOFF_SECS: u64 = 2;

/// Maximum number of events accepted in a single `POST /sync/push` request.
pub const MAX_PUSH_EVENTS: usize = 1_000;

/// Maximum request body size (bytes) for the push endpoint.
pub const MAX_PUSH_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Maximum pages to drain in a single catch-up burst before yielding to a
/// sleep cycle. Prevents a runaway drain loop when the primary is
/// misbehaving or the node is astronomically behind.
// Issue-CATCHUP-DRAIN — 2026-03-15
const MAX_DRAIN_PAGES: u32 = 100;

// ── CommunityConfig ──────────────────────────────────────────────────────────

/// Runtime configuration for a community (read-only replica) node.
///
/// This struct has four fields. The M-DESIGN-FOR-AI guideline recommends a
/// builder pattern for types with four or more constructor parameters, but
/// that applies to library APIs consumed by external callers. Here the struct
/// is constructed exactly once in `main.rs` from environment variables; a
/// builder would add boilerplate with no safety or usability benefit for an
/// application binary. Plain struct initialisation is the idiomatic choice.
// CRIT-03 Debug derive — 2026-03-13
#[derive(Debug)]
pub struct CommunityConfig {
    /// Base URL of the primary node, e.g. `"http://primary.example.com:8008"`.
    pub primary_url: String,
    /// This node's public address, e.g. `"http://mynode.example.com:8008"`.
    pub node_address: String,
    /// Seconds between poll-loop iterations. Default: 300.
    pub poll_interval_secs: u64,
    /// Seconds of silence before the fallback poll fires. Default: 90.
    pub push_timeout_secs: i64,
}

// ── CommunityState ───────────────────────────────────────────────────────────

/// Shared state for the push-receive endpoint.
// CRIT-03 Debug derive — 2026-03-13
#[derive(Debug)]
pub struct CommunityState {
    /// Local database handle (WAL pool: writer + readers).
    // Issue-WAL-POOL — 2026-03-14
    pub db: db_pool::DbPool,
    /// Hex-encoded ed25519 public key of the authoritative primary node.
    pub primary_pubkey_hex: String,
    /// Unix timestamp (seconds) of the last successfully received push.
    /// Stored as i64 with `Relaxed` ordering (monotonic read, no cross-thread
    /// happens-before needed — a stale read at most delays one poll cycle).
    pub last_push_at: Arc<AtomicI64>,
    /// Issue-SSE-PUBLISH — 2026-03-14: SSE registry shared with the readonly
    /// router so that events applied via push are published to SSE clients.
    pub sse_registry: Option<Arc<crate::api::SseRegistry>>,
}

#[derive(Clone, Debug)]
struct SyncAuth {
    sync_token: Option<String>,
}

/// Loads the dedicated sync token from the environment.
#[must_use]
pub fn load_sync_auth_from_env() -> Option<String> {
    std::env::var("SYNC_TOKEN").ok().filter(|s| !s.is_empty())
}

impl SyncAuth {
    fn from_env() -> Self {
        Self {
            sync_token: load_sync_auth_from_env(),
        }
    }

    fn apply(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(ref token) = self.sync_token {
            request.header("X-Sync-Token", token.as_str())
        } else {
            request
        }
    }

    fn log_registration_mode(&self) {
        if self.sync_token.is_some() {
            return;
        }
        tracing::warn!(
            "SYNC_TOKEN env var is not set — \
             sync/register, sync/events, sync/peers, and sync/reconcile requests to the primary will be rejected with 403."
        );
    }
}

// ── run_community_sync ───────────────────────────────────────────────────────

/// Spawn the background sync task. Returns immediately; the task runs until
/// the process exits.
///
/// `signer` holds the ed25519 key of this node, used in the primary
/// registration.
///
#[allow(
    clippy::too_many_lines,
    reason = "community sync keeps startup, registration, cursor bootstrap, and poll loop together"
)]
pub async fn run_community_sync(
    config: CommunityConfig,
    db: db_pool::DbPool,
    signer: Arc<signing::NodeSigner>,
    last_push_at: Arc<AtomicI64>,
    sse_registry: Option<Arc<crate::api::SseRegistry>>,
) {
    let sync_auth = SyncAuth::from_env();
    let client = match reqwest::Client::builder()
        .user_agent(crate::USER_AGENT)
        .timeout(Duration::from_secs(30))
        .build()
    {
        Ok(client) => client,
        Err(err) => {
            tracing::error!(error = %err, "community: failed to build reqwest client");
            return;
        }
    };

    // 1. Register push endpoint with the primary.
    register_with_primary(
        &client,
        &config.primary_url,
        Arc::clone(&signer),
        &config.node_address,
        &sync_auth,
    )
    .await;

    // 2. Load persisted cursor.
    // Mutex safety compliant — 2026-03-12
    // Issue-CURSOR-IDENTITY — 2026-03-14
    // Issue-WAL-POOL — 2026-03-14: use reader for cursor lookups
    let initial_seq = db.reader().map_or_else(|_| {
        tracing::error!("community: db reader pool error; starting from seq 0");
        0
    }, |conn| match db::get_node_sync_cursor(&conn, apply::SYNC_CURSOR_KEY) {
        Ok(seq) => seq,
        Err(e) => {
            tracing::error!(error = %e, "community: failed to read sync cursor; starting from 0");
            0
        }
    });

    let mut last_seq = initial_seq;
    tracing::info!(primary = %config.primary_url, cursor = last_seq, "community: sync started");

    // 3. Poll-loop fallback with catch-up drain.
    //
    // Issue-CATCHUP-DRAIN — 2026-03-15: the inner drain loop fetches all
    // available pages before sleeping, so a node thousands of events behind
    // converges in seconds rather than sleeping between every page.
    //
    // Yield strategy (M-YIELD-POINTS): each iteration contains at least one
    // async await that surrenders control to the runtime:
    //   - `poll_once` issues an HTTP request via reqwest (I/O yield).
    //   - `apply::apply_events` dispatches each DB write via `spawn_blocking`.
    //   - `tokio::time::sleep` at the bottom yields for the configured interval.
    loop {
        let now_secs = db::unix_now();

        let secs_since_push = now_secs - last_push_at.load(Ordering::Relaxed);
        if secs_since_push > config.push_timeout_secs {
            tracing::info!(
                seconds_since_push = secs_since_push,
                "community: fallback poll triggered"
            );

            // Issue-CATCHUP-DRAIN — 2026-03-15: drain all available pages (fast catch-up)
            let mut pages_drained: u32 = 0;
            loop {
                match poll_once(&client, &config.primary_url, last_seq, &sync_auth).await {
                    Err(e) => {
                        tracing::error!(error = %e, "community: poll error");
                        break; // exit drain loop on error, sleep then retry
                    }
                    Ok(response) => {
                        let has_more = response.has_more;
                        let next_seq = response.next_seq;
                        let fetched = response.events.len();

                        if fetched > 0 {
                            // Issue-CURSOR-IDENTITY — 2026-03-14
                            let summary = apply::apply_events(
                                db.clone(),
                                response.events,
                                sse_registry.as_ref(),
                            )
                            .await;
                            if summary.applied > 0 {
                                // Advance last_seq from the primary's seq values.
                                // Mutex safety compliant — 2026-03-12
                                // Issue-CURSOR-IDENTITY — 2026-03-14
                                // Issue-WAL-POOL — 2026-03-14: use reader for cursor lookup
                                let new_seq = db.reader().map_or_else(
                                    |_| {
                                        tracing::error!(
                                            cursor = last_seq,
                                            "community: db reader pool error; keeping cursor"
                                        );
                                        last_seq
                                    },
                                    |conn| {
                                        db::get_node_sync_cursor(&conn, apply::SYNC_CURSOR_KEY)
                                            .unwrap_or(last_seq)
                                    },
                                );
                                if new_seq > last_seq {
                                    last_seq = new_seq;
                                }
                                tracing::info!(
                                    applied = summary.applied,
                                    fetched,
                                    cursor = last_seq,
                                    "community: poll applied events"
                                );
                            } else if next_seq > last_seq {
                                // All events were duplicates but the primary
                                // reports a higher cursor — advance to avoid
                                // re-fetching the same page forever.
                                last_seq = next_seq;
                            }
                        } else if next_seq > last_seq {
                            last_seq = next_seq;
                        }

                        pages_drained += 1;

                        if !has_more {
                            break; // caught up, exit drain loop
                        }

                        // Issue-CATCHUP-DRAIN — 2026-03-15: guard against runaway drain
                        if pages_drained >= MAX_DRAIN_PAGES {
                            tracing::warn!(
                                pages = pages_drained,
                                cursor = last_seq,
                                "community: max drain pages reached, yielding to sleep"
                            );
                            break;
                        }

                        // continue inner loop immediately — no sleep
                    }
                }
            }
        }

        // Sleep only when caught up or after error
        // Issue-CATCHUP-DRAIN — 2026-03-15
        tokio::time::sleep(Duration::from_secs(config.poll_interval_secs)).await;
    }
}

// ── Issue-4 HTTPS pubkey discovery — 2026-03-13 ─────────────────────────────

/// Validates that `primary_url` uses HTTPS for pubkey auto-discovery.
///
/// Returns `Ok(())` if the URL scheme is `https`, or if the URL is `http`
/// but `ALLOW_INSECURE_PUBKEY_DISCOVERY=true` is set (local dev/docker).
///
/// # Errors
///
/// Returns a human-readable error string if the URL is plain HTTP and the
/// escape-hatch env var is not set.
pub fn require_https_for_discovery(primary_url: &str) -> Result<(), String> {
    if primary_url.starts_with("https://") {
        return Ok(());
    }

    if primary_url.starts_with("http://") {
        tracing::warn!(
            url = %primary_url,
            "PRIMARY_PUBKEY auto-discovery URL uses plain HTTP — vulnerable to MITM"
        );

        let allowed =
            std::env::var("ALLOW_INSECURE_PUBKEY_DISCOVERY").is_ok_and(|v| v == "true" || v == "1");

        if !allowed {
            return Err("FATAL: PRIMARY_PUBKEY auto-discovery requires HTTPS. \
                 Set PRIMARY_PUBKEY env var explicitly, use an HTTPS primary URL, \
                 or set ALLOW_INSECURE_PUBKEY_DISCOVERY=true for local development."
                .to_string());
        }
    }

    Ok(())
}

// ── fetch_primary_pubkey ─────────────────────────────────────────────────────

/// Fetches the primary node's pubkey from `GET {primary_url}/node/info`.
///
/// Retries up to `max_attempts` times with a 2-second delay — the primary
/// may still be starting when the community node boots. Returns `None` if
/// all attempts fail (caller falls back to the configured value).
pub async fn fetch_primary_pubkey(
    client: &reqwest::Client,
    primary_url: &str,
    max_attempts: u32,
) -> Option<String> {
    let info = fetch_primary_node_info(client, primary_url, max_attempts).await;
    if info.is_none() {
        tracing::warn!(
            url = %format!("{primary_url}/node/info"),
            "community: could not fetch primary pubkey; using configured value"
        );
    }
    info.map(|info| info.node_pubkey)
}

/// The fields of `GET /node/info` that a community node reads.
#[derive(serde::Deserialize)]
struct PrimaryNodeInfo {
    node_pubkey: String,
    /// ADR 0110 section 8.1. A primary of an earlier release gives no field.
    #[serde(default)]
    mediums: Option<Vec<NodeMedium>>,
}

/// Reads `GET {primary_url}/node/info` with the retry of
/// [`fetch_primary_pubkey`].
async fn fetch_primary_node_info(
    client: &reqwest::Client,
    primary_url: &str,
    max_attempts: u32,
) -> Option<PrimaryNodeInfo> {
    let url = format!("{primary_url}/node/info");
    for attempt in 1..=max_attempts {
        match client.get(&url).send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(info) = resp.json::<PrimaryNodeInfo>().await {
                    return Some(info);
                }
            }
            _ => {}
        }
        if attempt < max_attempts {
            tracing::info!(
                attempt,
                max_attempts,
                "community: waiting for primary node/info"
            );
            tokio::time::sleep(Duration::from_secs(RETRY_BACKOFF_SECS)).await;
        }
    }
    None
}

/// Reads the groups of the primary and stores them (ADR 0110 section 2.3).
///
/// `primary_url` is the base URL of the primary. An answer with no `mediums`
/// gives the default of ADR 0110 section 8.2. When the read fails and a set is
/// stored, this function logs a warning and gives the stored set.
///
/// # Errors
///
/// Returns a message that names ADR 0110 section 2.3 when the read fails and
/// no set is stored, or when the database fails.
pub async fn sync_primary_mediums(
    client: &reqwest::Client,
    primary_url: &str,
    max_attempts: u32,
    db: &db_pool::DbPool,
) -> Result<Vec<NodeMedium>, String> {
    let fetched = fetch_primary_node_info(client, primary_url, max_attempts).await;
    let mut conn = db
        .writer()
        .lock()
        .map_err(|_poison| "db mutex poisoned at startup".to_string())?;
    if let Some(info) = fetched {
        let mediums = node_mediums_or_default(info.mediums);
        node_mediums::store(&mut conn, &mediums)
            .map_err(|err| format!("cannot store the groups of the primary: {err}"))?;
        return Ok(mediums);
    }
    let stored = node_mediums::read_stored(&conn)
        .map_err(|err| format!("cannot read the stored groups: {err}"))?;
    if stored.is_empty() {
        return Err(format!(
            "ADR 0110 §2.3: cannot read the groups of the primary at {primary_url}/node/info, \
             and no set is stored. Start the primary, then start this node."
        ));
    }
    tracing::warn!(
        url = %format!("{primary_url}/node/info"),
        "ADR 0110 §2.3: could not read the groups of the primary; using the stored set"
    );
    Ok(stored)
}

// ── register_with_primary ────────────────────────────────────────────────────

// CS-03 authenticated register — 2026-03-12
/// Announces this node's push URL to the primary via `POST /sync/register`.
///
/// Errors are logged and swallowed — the poll-loop fallback handles catch-up
/// when the primary is unreachable at startup.
async fn register_with_primary(
    client: &reqwest::Client,
    primary_url: &str,
    signer: Arc<signing::NodeSigner>,
    node_address: &str,
    sync_auth: &SyncAuth,
) {
    let url = format!("{primary_url}/sync/register");
    let signed_at = db::unix_now();
    let node_pubkey = signer.pubkey_hex().to_string();
    let node_url = format!("{}/sync/push", node_address.trim_end_matches('/'));
    let signing_payload = sync::RegisterSigningPayload {
        node_pubkey: &node_pubkey,
        node_url: &node_url,
        signed_at,
    };
    let signature = match signer.sign_json(&signing_payload) {
        Ok(sig) => Some(sig),
        Err(e) => {
            tracing::error!(error = %e, "community: failed to sign sync/register payload");
            None
        }
    };
    let body = sync::RegisterRequest {
        node_pubkey,
        node_url,
        signed_at: Some(signed_at),
        signature,
    };

    sync_auth.log_registration_mode();
    let request = sync_auth.apply(client.post(&url).json(&body));

    match request.send().await {
        Ok(resp) if resp.status().is_success() => {
            tracing::info!(primary = %primary_url, "community: registered push endpoint with primary");
        }
        Ok(resp) => {
            tracing::warn!(
                primary = %primary_url, status = %resp.status(),
                "community: primary registration returned non-success; ignored"
            );
        }
        Err(e) => {
            tracing::warn!(error = %e, "community: primary registration failed (ignoring)");
        }
    }
}

// ── poll_once ────────────────────────────────────────────────────────────────

async fn poll_once(
    client: &reqwest::Client,
    primary_url: &str,
    after_seq: i64,
    sync_auth: &SyncAuth,
) -> Result<crate::sync::SyncEventsResponse, String> {
    let url = format!("{primary_url}/sync/events?after_seq={after_seq}&limit=500");

    let resp = sync_auth
        .apply(client.get(&url))
        .send()
        .await
        .map_err(|e| format!("GET {url}: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(format!("GET {url} returned HTTP {status}"));
    }

    resp.json::<crate::sync::SyncEventsResponse>()
        .await
        .map_err(|e| format!("failed to deserialise sync response: {e}"))
}

// ── build_community_push_router ──────────────────────────────────────────────

/// Builds the router for the community push endpoint.
///
/// Merged into the read-only router in `main.rs` so that community nodes
/// serve both `GET /sync/events` (via readonly router) and `POST /sync/push`.
pub fn build_community_push_router(state: Arc<CommunityState>) -> Router {
    Router::new()
        .route("/sync/push", post(handle_sync_push))
        .layer(DefaultBodyLimit::max(MAX_PUSH_BODY_BYTES))
        .with_state(state)
}

// ── POST /sync/push ──────────────────────────────────────────────────────────

// Flow: verify each event signature → apply idempotently → update last_push_at
// → return counts.
async fn handle_sync_push(
    State(state): State<Arc<CommunityState>>,
    Json(req): Json<sync::PushRequest>,
) -> Result<Json<sync::PushResponse>, StatusCode> {
    // Availability: reject oversized push batches to prevent resource exhaustion.
    if req.events.len() > MAX_PUSH_EVENTS {
        return Err(StatusCode::BAD_REQUEST);
    }

    let cursor = match state.db.reader() {
        Ok(conn) => match db::get_node_sync_cursor(&conn, apply::SYNC_CURSOR_KEY) {
            Ok(cursor) => cursor,
            Err(error) => {
                tracing::error!(error = %error, "push: failed to read sync cursor");
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
        },
        Err(error) => {
            tracing::error!(error = %error, "push: failed to read sync cursor");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    if req.prev_seq.is_some_and(|prev_seq| prev_seq > cursor) {
        return Err(StatusCode::CONFLICT);
    }

    let now = db::unix_now();

    // Filter to events signed by the known primary pubkey before applying.
    // Events with unexpected signers are counted as rejected.
    let mut pre_rejected = 0usize;
    let trusted: Vec<crate::event::Event> = req
        .events
        .into_iter()
        .filter(|ev| {
            if ev.signed_by == state.primary_pubkey_hex {
                true
            } else {
                tracing::warn!(
                    event_id = %ev.event_id, signed_by = %ev.signed_by,
                    expected = %state.primary_pubkey_hex,
                    "push: event signed by unknown key"
                );
                pre_rejected += 1;
                false
            }
        })
        .collect();

    // Signature verification + DB apply happens inside apply_events.
    // Issue-CURSOR-IDENTITY — 2026-03-14: cursor is keyed on a fixed
    // constant, consistent with the poll-loop fallback.
    // Issue-SSE-PUBLISH — 2026-03-14: pass SSE registry so applied events
    // are published to community-node SSE clients.
    let summary = apply::apply_events(state.db.clone(), trusted, state.sse_registry.as_ref()).await;

    if summary.applied > 0 || summary.duplicate > 0 {
        state.last_push_at.store(now, Ordering::Relaxed);
    }

    if summary.applied > 0 || summary.rejected > 0 || pre_rejected > 0 {
        tracing::info!(
            applied = summary.applied,
            duplicate = summary.duplicate,
            rejected = summary.rejected + pre_rejected,
            "push: batch processed"
        );
    }

    Ok(Json(sync::PushResponse {
        applied: summary.applied,
        rejected: summary.rejected + pre_rejected,
        duplicate: summary.duplicate,
    }))
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_POLL_INTERVAL_SECS, DEFAULT_PUSH_TIMEOUT_SECS, SyncAuth, parse_or_default,
    };

    #[test]
    fn the_poll_defaults_are_the_values_of_adr_0016() {
        assert_eq!(
            DEFAULT_PUSH_TIMEOUT_SECS, 90,
            "ADR 0016: the fallback poll runs after 90 seconds with no push"
        );
        assert_eq!(
            DEFAULT_POLL_INTERVAL_SECS, 300,
            "ADR 0016: the poll loop sleeps 300 seconds between iterations"
        );
    }

    #[test]
    fn an_absent_or_bad_value_gives_the_default() {
        assert_eq!(parse_or_default(None, DEFAULT_POLL_INTERVAL_SECS), 300);
        assert_eq!(parse_or_default(Some("x"), DEFAULT_PUSH_TIMEOUT_SECS), 90);
        assert_eq!(parse_or_default(Some("15"), DEFAULT_PUSH_TIMEOUT_SECS), 15);
    }

    fn headers_of(auth: &SyncAuth) -> reqwest::header::HeaderMap {
        let client = reqwest::Client::new();
        auth.apply(client.get("http://primary.invalid/sync/events"))
            .build()
            .expect("build request")
            .headers()
            .clone()
    }

    #[test]
    fn a_configured_sync_token_is_sent_as_the_only_credential() {
        let headers = headers_of(&SyncAuth {
            sync_token: Some("sync-secret".to_string()),
        });
        assert_eq!(
            headers.get("X-Sync-Token").map(|v| v.to_str().ok()),
            Some(Some("sync-secret")),
            "ADR 0028: a community node sends SYNC_TOKEN as X-Sync-Token"
        );
        assert_eq!(
            headers.len(),
            1,
            "ADR 0028: the sync token is the only credential"
        );
    }

    #[test]
    fn no_sync_token_sends_no_credential() {
        let headers = headers_of(&SyncAuth { sync_token: None });
        assert!(
            headers.is_empty(),
            "ADR 0028: with no SYNC_TOKEN, a community node sends no credential"
        );
    }
}
