#![expect(
    clippy::significant_drop_tightening,
    reason = "MutexGuard<Connection> must be held for the full spawn_blocking scope"
)]

//! Axum HTTP router, handlers, and shared application state.
//!
//! Exposes three routes:
//! - `POST /ingest/feed` — crawler submission endpoint; validates via
//!   [`verify::VerifierChain`] and writes atomically via [`db::ingest_transaction`].
//! - `GET /sync/events` — paginated event log for community nodes.
//! - `POST /sync/reconcile` — negentropy-style diff for nodes rejoining after downtime.
//!
//! All blocking database operations are run in [`tokio::task::spawn_blocking`]
//! to avoid stalling the async executor. Join errors are converted to
//! [`ApiError`] with HTTP 500 rather than panicking.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequestParts, Path, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, patch, post, put},
};
use governor::{Quota, RateLimiter, clock::DefaultClock, state::keyed::DefaultKeyedStateStore};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tower_http::cors::{Any, CorsLayer};
use utoipa::ToSchema;

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{
    db, db_pool, event, ingest, live, medium, model, node_mediums, query, signing, sync, verify,
};

// ── FG-02 SSE artist follow — 2026-03-13 ─────────────────────────────────
// ADR 0034 §11: the registry keys each channel by feed GUID, not by artist.

/// Broadcast channel capacity per feed channel.
const SSE_CHANNEL_CAPACITY: usize = 256;

/// Maximum number of recent events kept per feed for Last-Event-ID replay.
const SSE_RING_BUFFER_SIZE: usize = 100;

/// Maximum number of unique feed entries in the SSE registry.
/// Prevents unbounded memory growth from attackers creating channels for
/// fabricated feed GUIDs. 10,000 is generous for any legitimate deployment.
const MAX_SSE_REGISTRY_FEEDS: usize = 10_000;

/// Maximum number of concurrent SSE connections across the server.
/// Each SSE connection holds a long-lived tokio task polling at 100ms intervals.
/// Without a cap, an attacker can exhaust server resources with persistent connections.
const MAX_SSE_CONNECTIONS: usize = 1_000;

/// CORS preflight cache duration in seconds (1 hour).
///
/// Browsers cache the `Access-Control-Max-Age` header for this long before
/// re-issuing an OPTIONS preflight. One hour reduces preflight traffic while
/// keeping clients reasonably up-to-date with any policy changes.
const CORS_MAX_AGE_SECS: u64 = 3600;

/// Warn when a primary ingest request takes at least as long as the crawler's
/// default ingest timeout, so operators can correlate crawler-side
/// `ingest_error` logs with slow handler completions.
const INGEST_SLOW_WARNING_SECS: u64 = 10;

/// A single SSE frame delivered to subscribers following a feed (ADR 0034
/// §11).
#[derive(Clone, Debug, Serialize)]
pub struct SseFrame {
    /// Event type, e.g. `"track_upserted"`, `"feed_upserted"`.
    pub event_type: String,
    /// The subject entity GUID (`track_guid`, `feed_guid`, etc.).
    pub subject_guid: String,
    /// Full event payload as JSON.
    pub payload: serde_json::Value,
    /// Monotonically increasing sequence number (primary key in `events` table).
    /// Used as the SSE `id:` field for unambiguous `Last-Event-ID` replay.
    pub seq: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AmbiguousTrackGuidCandidate {
    pub feed_guid: String,
    pub href: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AmbiguousTrackGuidBody {
    pub error: String,
    pub code: &'static str,
    pub track_guid: String,
    pub candidates: Vec<AmbiguousTrackGuidCandidate>,
}

/// The `400` body of `GET /v1/search` for a filter (ADR 0080 §4).
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchFilterErrorBody {
    pub error: String,
    /// `unsupported_filter`, `invalid_filter`, `missing_positive_term`,
    /// `unsupported_sort`, `relevance_needs_word` or `relevance_cannot_reverse`
    /// (ADR 0084 §5).
    pub code: &'static str,
    /// The name of the parameter. Absent for `missing_positive_term`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
}

/// Makes the `400` response of ADR 0080 §4.
#[must_use]
pub fn search_filter_error_response(
    code: &'static str,
    filter: Option<&str>,
    error: impl Into<String>,
) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(SearchFilterErrorBody {
            error: error.into(),
            code,
            filter: filter.map(str::to_owned),
        }),
    )
        .into_response()
}

#[must_use]
pub fn canonical_track_href(feed_guid: &str, track_guid: &str) -> String {
    format!("/v1/feeds/{feed_guid}/tracks/{track_guid}")
}

#[must_use]
pub fn ambiguous_track_guid_body(
    track_guid: &str,
    candidates: Vec<AmbiguousTrackGuidCandidate>,
) -> AmbiguousTrackGuidBody {
    AmbiguousTrackGuidBody {
        error: format!(
            "track_guid {track_guid} is ambiguous; retry with the canonical feed-scoped route"
        ),
        code: "ambiguous_track_guid",
        track_guid: track_guid.to_string(),
        candidates,
    }
}

#[must_use]
pub fn ambiguous_track_guid_response(
    track_guid: &str,
    candidates: Vec<AmbiguousTrackGuidCandidate>,
) -> Response {
    (
        StatusCode::CONFLICT,
        Json(ambiguous_track_guid_body(track_guid, candidates)),
    )
        .into_response()
}

#[derive(Debug)]
struct SignedEventRow {
    row: db::EventRow,
    seq: i64,
    signed_by: String,
    signature: String,
}

type IngestBlockingOutput = (
    ingest::IngestResponse,
    Vec<event::Event>,
    Vec<(String, SseFrame)>,
);

fn refused_medium_group(reason: &str) -> IngestBlockingOutput {
    (
        ingest::IngestResponse {
            accepted: false,
            no_change: false,
            reason: Some(reason.to_owned()),
            events_emitted: vec![],
            warnings: vec![],
            retire_pending: None,
            source_url: None,
        },
        vec![],
        vec![],
    )
}

fn refused_publisher(reason: &str) -> IngestBlockingOutput {
    refused_medium_group(&format!("[publisher] {reason}"))
}

/// Outcome of the read-only verification phase of `handle_ingest_feed`.
///
/// The reader connection that produces this value is dropped before any of
/// the three outcomes is handled, so a `NoChange` outcome is free to acquire
/// the writer lock for the URL-observation step of ADR 0049 Section 1.
enum ReadPhaseOutcome {
    /// The verifier chain passed; carries the accumulated warnings.
    Verified(Vec<String>),
    /// The content hash matched the last crawl; the feed body is unchanged.
    NoChange,
    /// A verifier refused the submission; carries the rejection reason.
    Rejected(String),
    /// A refusal that can count for retirement after the reader is released.
    CountedRefusal(IngestBlockingOutput),
}

/// Registry managing per-feed broadcast channels and ring buffers for SSE.
///
/// ADR 0034 §11: the registry keys each channel by feed GUID, not by artist.
// CRIT-03 Debug — 2026-03-13
pub struct SseRegistry {
    /// `feed_guid` -> broadcast sender for that feed's events.
    senders: std::sync::RwLock<HashMap<String, tokio::sync::broadcast::Sender<SseFrame>>>,
    /// `feed_guid` -> ring buffer of recent events for `Last-Event-ID` replay.
    ring_buffers: std::sync::RwLock<HashMap<String, std::collections::VecDeque<SseFrame>>>,
    /// Current number of active SSE connections (for connection cap enforcement).
    active_connections: std::sync::atomic::AtomicUsize,
}

impl std::fmt::Debug for SseRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SseRegistry")
            .field("feed_count", &self.feed_count())
            .field(
                "active_connections",
                &self
                    .active_connections
                    .load(std::sync::atomic::Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

impl SseRegistry {
    /// Creates a new empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            senders: std::sync::RwLock::new(HashMap::new()),
            ring_buffers: std::sync::RwLock::new(HashMap::new()),
            active_connections: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Returns the current number of active SSE connections.
    #[must_use]
    pub fn active_connections(&self) -> usize {
        self.active_connections
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Attempts to acquire an SSE connection slot. Returns `true` if the
    /// connection is allowed, `false` if the maximum has been reached.
    // Issue #23 atomic TOCTOU fix — 2026-03-13
    pub fn try_acquire_connection(&self) -> bool {
        self.active_connections
            .fetch_update(
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
                |current| (current < MAX_SSE_CONNECTIONS).then(|| current + 1),
            )
            .is_ok()
    }

    /// Releases an SSE connection slot when a client disconnects.
    pub fn release_connection(&self) {
        self.active_connections
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Returns the number of unique feed entries in the registry.
    #[must_use]
    pub fn feed_count(&self) -> usize {
        self.senders.read().map_or(0, |g| g.len())
    }

    /// Returns a broadcast receiver for the given feed. Creates the channel
    /// lazily if it does not yet exist. Returns `None` if the registry is full
    /// and the feed is not already tracked.
    pub fn subscribe(&self, feed_guid: &str) -> Option<tokio::sync::broadcast::Receiver<SseFrame>> {
        // Try read-lock first (fast path for existing channels).
        {
            if let Ok(guard) = self.senders.read()
                && let Some(tx) = guard.get(feed_guid)
            {
                return Some(tx.subscribe());
            }
        }
        // Slow path: create channel under write lock.
        let mut guard = self
            .senders
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Check if another thread created it while we waited for the write lock.
        if let Some(tx) = guard.get(feed_guid) {
            return Some(tx.subscribe());
        }
        // Enforce registry size limit before creating a new entry.
        if guard.len() >= MAX_SSE_REGISTRY_FEEDS {
            return None;
        }
        let (tx, _) = tokio::sync::broadcast::channel(SSE_CHANNEL_CAPACITY);
        let rx = tx.subscribe();
        guard.insert(feed_guid.to_string(), tx);
        Some(rx)
    }

    /// Publishes a frame to the broadcast channel for `feed_guid` and appends
    /// it to the ring buffer.
    pub fn publish(&self, feed_guid: &str, frame: SseFrame) {
        // Try read-lock first (fast path for existing channels).
        let sent = {
            if let Ok(guard) = self.senders.read()
                && let Some(tx) = guard.get(feed_guid)
            {
                let _ = tx.send(frame.clone());
                true
            } else {
                false
            }
        };

        // Slow path: create channel if it did not exist and send.
        // Publish always creates channels (these are real events from ingest),
        // but is also bounded by MAX_SSE_REGISTRY_FEEDS.
        if !sent {
            let mut guard = self
                .senders
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(tx) = guard.get(feed_guid) {
                let _ = tx.send(frame.clone());
            } else if guard.len() < MAX_SSE_REGISTRY_FEEDS {
                let (tx, _) = tokio::sync::broadcast::channel(SSE_CHANNEL_CAPACITY);
                let _ = tx.send(frame.clone());
                guard.insert(feed_guid.to_string(), tx);
            } else {
                tracing::warn!(
                    feed_guid,
                    "SSE registry full ({MAX_SSE_REGISTRY_FEEDS} feeds); dropping event"
                );
                return;
            }
        }

        // Append to ring buffer.
        let mut rb_guard = self
            .ring_buffers
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Also enforce the same limit on ring buffers.
        if !rb_guard.contains_key(feed_guid) && rb_guard.len() >= MAX_SSE_REGISTRY_FEEDS {
            return;
        }
        let buf = rb_guard
            .entry(feed_guid.to_string())
            .or_insert_with(|| std::collections::VecDeque::with_capacity(SSE_RING_BUFFER_SIZE));
        if buf.len() >= SSE_RING_BUFFER_SIZE {
            buf.pop_front();
        }
        buf.push_back(frame);
    }

    /// Returns cloned recent events for replay (bounded by `SSE_RING_BUFFER_SIZE`).
    #[must_use]
    pub fn recent_events(&self, feed_guid: &str) -> Vec<SseFrame> {
        let guard = self
            .ring_buffers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(feed_guid)
            .map(|buf| buf.iter().cloned().collect())
            .unwrap_or_default()
    }
}

impl Default for SseRegistry {
    fn default() -> Self {
        Self::new()
    }
}

// ── Issue-SSE-PUBLISH helpers — 2026-03-14 ────────────────────────────────

/// Returns the feed GUID that names the SSE channel for `ev`, or `None` if
/// the event names no feed GUID.
///
/// ADR 0034 §11: the registry keys each channel by feed GUID. `FeedUpserted`
/// and `TrackUpserted` name their feed through the nested `feed` or `track`;
/// every other payload names it, if at all, through its own `feed_guid`
/// field. An event that names no feed GUID (`ArtistUpserted`,
/// `ArtistCreditCreated`, a feed block or unblock, or a GUID-change record)
/// goes to no channel.
fn feed_guid_for_event(ev: &event::Event) -> Option<String> {
    match &ev.payload {
        event::EventPayload::FeedUpserted(p) => Some(p.feed.feed_guid.clone()),
        event::EventPayload::TrackUpserted(p) => Some(p.track.feed_guid.clone()),
        event::EventPayload::FeedRetired(p) => Some(p.feed_guid.clone()),
        event::EventPayload::TrackRemoved(p) => Some(p.feed_guid.clone()),
        event::EventPayload::RoutesReplaced(p) => p.feed_guid.clone(),
        event::EventPayload::FeedRoutesReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::FeedRemoteItemsReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::TrackRemoteItemsReplaced(p) => p.feed_guid.clone(),
        event::EventPayload::FeedListValueReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::LiveEventsReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::SourceContributorClaimsReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::SourceEntityIdsReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::SourceEntityLinksReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::SourceReleaseClaimsReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::SourceItemEnclosuresReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::SourceItemTranscriptsReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::SourcePlatformClaimsReplaced(p) => Some(p.feed_guid.clone()),
        event::EventPayload::FeedUrlObserved(p) => Some(p.feed_guid.clone()),
        event::EventPayload::FeedCopyObserved(p) => Some(p.feed_guid.clone()),
        event::EventPayload::FeedCopyResolved(p) => Some(p.feed_guid.clone()),
        event::EventPayload::FeedGuidChanged(p) => Some(p.new_guid.clone()),
        // ArtistUpserted, ArtistCreditCreated: no feed in the payload.
        // FeedBlocked, FeedUnblocked: keyed by block_id, not a feed GUID.
        // FeedGuidChangeObserved, FeedGuidChangeDecided, FeedGuidSuperseded:
        // keyed by old_guid/new_guid/source_url, not a feed_guid field.
        event::EventPayload::ArtistUpserted(_)
        | event::EventPayload::ArtistCreditCreated(_)
        | event::EventPayload::FeedBlocked(_)
        | event::EventPayload::FeedUnblocked(_)
        | event::EventPayload::FeedGuidChangeObserved(_)
        | event::EventPayload::FeedGuidChangeDecided(_)
        | event::EventPayload::FeedGuidSuperseded(_) => None,
    }
}

fn live_sse_payload(
    feed_guid: &str,
    live_event: &model::LiveEvent,
    status: &str,
) -> serde_json::Value {
    serde_json::json!({
        "feed_guid": feed_guid,
        "live_item_guid": live_event.live_item_guid,
        "title": live_event.title,
        "content_link": live_event.content_link,
        "status": status,
        "scheduled_start": live_event.scheduled_start,
        "scheduled_end": live_event.scheduled_end,
    })
}

/// Build SSE frames describing live-event start/end transitions for a feed.
///
/// This diffs the old and new live-event snapshots. ADR 0064 section 1: the
/// index makes no track from a live item, so `live_event_ended` no longer
/// needs a promoted `TrackUpserted` event. It fires when a row that was
/// `pending` or `live` is now `ended`, or when it leaves the snapshot.
///
/// ADR 0034 §11: each frame is keyed by `feed_guid`, the feed the live item
/// belongs to. The function reads no artist.
#[must_use]
pub fn build_live_sse_frames_for_feed(
    feed_guid: &str,
    old_live_events: &[model::LiveEvent],
    new_live_events: &[model::LiveEvent],
    events: &[event::Event],
) -> Vec<(String, SseFrame)> {
    let live_snapshot_seq = events
        .iter()
        .filter_map(|ev| match &ev.payload {
            event::EventPayload::LiveEventsReplaced(p) if p.feed_guid == feed_guid => Some(ev.seq),
            _ => None,
        })
        .max();

    let old_by_guid: HashMap<&str, &model::LiveEvent> = old_live_events
        .iter()
        .map(|live_event| (live_event.live_item_guid.as_str(), live_event))
        .collect();
    let new_by_guid: HashMap<&str, &model::LiveEvent> = new_live_events
        .iter()
        .map(|live_event| (live_event.live_item_guid.as_str(), live_event))
        .collect();

    let mut frames: Vec<(String, SseFrame)> = Vec::new();

    if let Some(seq) = live_snapshot_seq {
        for live_event in new_live_events
            .iter()
            .filter(|live_event| live_event.status == "live")
        {
            let was_live = old_by_guid
                .get(live_event.live_item_guid.as_str())
                .is_some_and(|old_live_event| old_live_event.status == "live");
            if was_live {
                continue;
            }
            let frame = SseFrame {
                event_type: "live_event_started".to_string(),
                subject_guid: live_event.live_item_guid.clone(),
                payload: live_sse_payload(feed_guid, live_event, "live"),
                seq,
            };
            frames.push((feed_guid.to_string(), frame));
        }
    }

    let Some(seq) = live_snapshot_seq else {
        return frames;
    };
    for old_live_event in old_live_events {
        if !matches!(old_live_event.status.as_str(), "pending" | "live") {
            continue;
        }
        let now_ended = new_by_guid
            .get(old_live_event.live_item_guid.as_str())
            .is_none_or(|new_live_event| new_live_event.status == "ended");
        if !now_ended {
            continue;
        }
        let frame = SseFrame {
            event_type: "live_event_ended".to_string(),
            subject_guid: old_live_event.live_item_guid.clone(),
            payload: live_sse_payload(feed_guid, old_live_event, "ended"),
            seq,
        };
        frames.push((feed_guid.to_string(), frame));
    }

    frames
}

pub fn publish_sse_frames(registry: &SseRegistry, frames: &[(String, SseFrame)]) {
    for (feed_guid, frame) in frames {
        registry.publish(feed_guid, frame.clone());
    }
}

/// Fire-and-forget SSE publish for a batch of events.
///
/// For each event, resolves the feed GUID that names its channel (ADR 0034
/// §11) and publishes an `SseFrame` there. An event that names no feed GUID
/// is not published. Errors are logged but never propagated — SSE is
/// best-effort and must not fail the mutation.
// Issue-SSE-PUBLISH — 2026-03-14
pub fn publish_events_to_sse(registry: &SseRegistry, events: &[event::Event]) {
    for ev in events {
        let Some(feed_guid) = feed_guid_for_event(ev) else {
            continue;
        };
        let frame = SseFrame {
            event_type: serde_json::to_string(&ev.event_type)
                .unwrap_or_default()
                .trim_matches('"')
                .to_string(),
            subject_guid: ev.subject_guid.clone(),
            payload: serde_json::to_value(&ev.payload).unwrap_or(serde_json::Value::Null),
            seq: ev.seq,
        };
        registry.publish(&feed_guid, frame);
    }
}

// ── SP-03 rate limiting — 2026-03-13 ─────────────────────────────────────

/// Reads `RATE_LIMIT_RPS` and `RATE_LIMIT_BURST` from the environment, falling
/// back to 50 / 100 respectively.
#[must_use]
pub fn rate_limit_config() -> (u32, u32) {
    let rps: u32 = std::env::var("RATE_LIMIT_RPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(50);
    let burst: u32 = std::env::var("RATE_LIMIT_BURST")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
    (rps, burst)
}

/// Per-IP token-bucket rate limiter keyed by `String` (IP address).
pub type IpRateLimiter = RateLimiter<String, DefaultKeyedStateStore<String>, DefaultClock>;

/// Builds a keyed (per-IP) governor rate limiter with the given `rps` and `burst`.
///
/// The caller owns the limiter and should apply it in the serving layer
/// (e.g. main.rs) rather than inside `build_router`, so that `tower::ServiceExt::oneshot`
/// tests are not affected.
///
/// # Panics
///
/// Panics if internal `NonZeroU32` fallback constants are zero (impossible in
/// practice — the fallbacks are hard-coded to 50 and 100).
#[must_use]
pub fn build_rate_limiter(rps: u32, burst: u32) -> IpRateLimiter {
    let quota = Quota::per_second(
        NonZeroU32::new(rps).unwrap_or(NonZeroU32::new(50).expect("50 is nonzero")),
    )
    .allow_burst(NonZeroU32::new(burst).unwrap_or(NonZeroU32::new(100).expect("100 is nonzero")));
    RateLimiter::keyed(quota)
}

/// Applies the rate limit to each request except the health check
///
/// # Panics
///
/// Panics if the static rate limit response is invalid.
pub fn apply_rate_limit_layer(
    router: Router,
    limiter: Arc<IpRateLimiter>,
    trust_proxy: bool,
) -> Router {
    router.layer(axum::middleware::from_fn(
        move |request: axum::http::Request<axum::body::Body>, next: axum::middleware::Next| {
            let limiter = Arc::clone(&limiter);
            async move {
                // The health check bypasses the rate limit.
                if request.uri().path() == "/health" {
                    return next.run(request).await;
                }

                let peer = request
                    .extensions()
                    .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                    .map(|ci| ci.0.ip());
                let ip = rate_limit_key(request.headers(), peer, trust_proxy);

                match limiter.check_key(&ip) {
                    Ok(()) => next.run(request).await,
                    Err(_) => axum::http::Response::builder()
                        .status(axum::http::StatusCode::TOO_MANY_REQUESTS)
                        .header("content-type", "application/json")
                        .body(axum::body::Body::from(r#"{"error":"rate limit exceeded"}"#))
                        .expect("static response is valid"),
                }
            }
        },
    ))
}

/// Interval at which the serving layer removes idle keys from the limiter.
pub const RATE_LIMIT_SWEEP_INTERVAL: Duration = Duration::from_secs(60);

/// Returns the rate-limit key of one request.
///
/// With `trust_proxy`, the key comes from `X-Real-IP`. The reverse proxy
/// writes that header from the address of its own peer, so a client cannot
/// set it. The first value of `X-Forwarded-For` comes from the client, and
/// this function never reads it. A missing or unparseable `X-Real-IP` falls
/// back to the TCP peer.
///
/// An IPv6 address is reduced to its /64 prefix, because one host usually
/// holds a full /64 and can change its address in it for each request.
///
/// Finding-SEC-2026-10-21 rate-limit key spoofing — 2026-10-21
#[must_use]
pub fn rate_limit_key(
    headers: &HeaderMap,
    peer: Option<std::net::IpAddr>,
    trust_proxy: bool,
) -> String {
    let forwarded = trust_proxy
        .then(|| headers.get("x-real-ip"))
        .flatten()
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<std::net::IpAddr>().ok());

    match forwarded.or(peer) {
        Some(std::net::IpAddr::V6(v6)) => {
            let prefix = u128::from(v6) & !((1u128 << 64) - 1);
            format!("{}/64", std::net::Ipv6Addr::from(prefix))
        }
        Some(ip @ std::net::IpAddr::V4(_)) => ip.to_string(),
        None => "unknown".to_string(),
    }
}

// ── Availability limits ────────────────────────────────────────────────────

/// Maximum request body size (bytes). Applied globally via `DefaultBodyLimit`.
/// 2 MiB is sufficient for the largest legitimate ingest payload (a feed with
/// ~200 tracks and payment routes). Larger payloads are rejected with 413.
const MAX_BODY_BYTES: usize = node_mediums::GROUP_INGEST_LIMITS[0].1.body_bytes;

/// Maximum ingest body of a publisher feed (ADR 0110 section 7.2).
const PUBLISHER_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Maximum remote items of a publisher feed (ADR 0110 section 7.2).
const PUBLISHER_MAX_REMOTE_ITEMS: usize = 1_000;

/// Maximum number of `have` event refs in a `POST /sync/reconcile` request.
const MAX_RECONCILE_HAVE: usize = 10_000;

// Finding-5 reconcile pagination — 2026-03-13
/// Maximum number of event refs loaded by `get_event_refs_since` during reconcile.
/// Prevents unbounded memory usage when a node is far behind.
const MAX_RECONCILE_REFS: i64 = 50_000;

/// Maximum number of full events returned in a single reconcile response.
const MAX_RECONCILE_EVENTS: i64 = 10_000;

/// Maximum allowed wall-clock skew for signed sync/register requests.
///
/// Limits replay lifetime for captured registration payloads while tolerating
/// modest clock skew between nodes.
const SYNC_REGISTER_MAX_SKEW_SECS: i64 = 600;

// ── AppState ────────────────────────────────────────────────────────────────

/// Shared application state injected into every Axum handler.
// CRIT-03 Debug derive — 2026-03-13
#[derive(Debug)]
pub struct AppState {
    /// `SQLite` WAL connection pool (writer singleton + reader pool).
    // Issue-WAL-POOL — 2026-03-14
    pub db: db_pool::DbPool,
    /// Ordered chain of verifiers that must all pass before an ingest is accepted.
    pub chain: Arc<verify::VerifierChain>,
    /// Held medium groups and their verifier chains.
    pub groups: Arc<node_mediums::NodeGroups>,
    /// Signs event payloads with this node's ed25519 key.
    pub signer: Arc<signing::NodeSigner>,
    /// Hex-encoded ed25519 public key identifying this node in the network.
    pub node_pubkey_hex: String,
    /// Token required in `X-Admin-Token` for admin endpoints.
    pub admin_token: String,
    /// Optional dedicated token for sync endpoints (`X-Sync-Token` header).
    /// When `Some`, only this token is accepted for sync reads and writes.
    /// When `None`, sync endpoints reject requests with 403.
    pub sync_token: Option<String>,
    /// HTTP client used for push fan-out to peer community nodes.
    pub push_client: reqwest::Client,
    /// In-memory cache of active push peers: pubkey → push URL.
    pub push_subscribers: Arc<RwLock<HashMap<String, String>>>,
    /// Ordered event queues for peer push delivery.
    pub push_queue: Arc<PushQueue>,
    /// FG-02 SSE artist follow — 2026-03-13
    /// Registry for SSE per-artist broadcast channels and replay buffers.
    pub sse_registry: Arc<SseRegistry>,
    /// ADR 0119: the lists that the node keeps in memory.
    pub list_copies: query::ListCopies,
    /// When true, skip SSRF validation of a peer's `node_url` during
    /// `sync/register`. Only intended for test environments where mock
    /// servers use localhost.
    // CRIT-02 feature-gate — 2026-03-13
    #[cfg(feature = "test-util")]
    pub skip_ssrf_validation: bool,
}

/// Keeps one ordered push channel for each community peer.
#[derive(Debug)]
pub struct PushQueue {
    senders: std::sync::Mutex<
        HashMap<String, tokio::sync::mpsc::UnboundedSender<Arc<Vec<event::Event>>>>,
    >,
    concurrency: Arc<tokio::sync::Semaphore>,
}

impl Default for PushQueue {
    fn default() -> Self {
        Self {
            senders: std::sync::Mutex::default(),
            concurrency: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PUSHES)),
        }
    }
}

impl PushQueue {
    /// Queues one event-log write for each current peer.
    pub fn enqueue(
        &self,
        db: &db_pool::DbPool,
        client: &reqwest::Client,
        subscribers: &Arc<RwLock<HashMap<String, String>>>,
        events: &[event::Event],
    ) {
        let peers = if let Ok(guard) = subscribers.read() {
            guard.keys().cloned().collect::<Vec<_>>()
        } else {
            tracing::error!("fanout: push_subscribers RwLock poisoned; skipping fan-out");
            return;
        };
        let events = Arc::new(events.to_vec());
        for pubkey in peers {
            let Ok(mut senders) = self.senders.lock() else {
                tracing::error!(peer = %pubkey, "fanout: push queue lock poisoned");
                return;
            };
            if let Some(sender) = senders.get(&pubkey) {
                if sender.send(Arc::clone(&events)).is_ok() {
                    continue;
                }
                senders.remove(&pubkey);
            }
            let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
            senders.insert(pubkey.clone(), sender.clone());
            let db = db.clone();
            let client = client.clone();
            let subscribers = Arc::clone(subscribers);
            let concurrency = Arc::clone(&self.concurrency);
            tokio::spawn(async move {
                while let Some(write_events) = receiver.recv().await {
                    let Ok(_permit) = Arc::clone(&concurrency).acquire_owned().await else {
                        return;
                    };
                    push_peer_batches(&db, &client, &subscribers, &pubkey, &write_events).await;
                }
            });
            let _ = sender.send(Arc::clone(&events));
        }
    }
}

/// Maps the ingest splits of one track to the stored splits (ADR 0073 §2).
///
/// Each split keeps its stated values. `position` is the index of the split
/// in the ingest list. This function drops a split that breaks its form: a
/// remote split with no non-empty `remote_feed_guid` or with a recipient, or
/// a local split with no recipient or with a non-empty remote GUID (ADR
/// 0073 §1 and §2). It logs one warning for each dropped split. The other
/// splits of the track stay.
fn build_value_time_splits(
    feed_guid: &str,
    track_guid: &str,
    splits: &[ingest::IngestValueTimeSplit],
    now: i64,
) -> Vec<model::ValueTimeSplit> {
    let mut out = Vec::with_capacity(splits.len());
    for (index, v) in splits.iter().enumerate() {
        // ADR 0073 §1: a split with children of the two forms is not
        // permitted, so each form also requires the absence of the other.
        let non_empty = |value: Option<&str>| value.is_some_and(|text| !text.trim().is_empty());
        let valid = match v.form {
            model::ValueTimeSplitForm::Remote => {
                non_empty(v.remote_feed_guid.as_deref()) && v.recipients.is_empty()
            }
            model::ValueTimeSplitForm::Local => {
                !v.recipients.is_empty()
                    && !non_empty(v.remote_feed_guid.as_deref())
                    && !non_empty(v.remote_item_guid.as_deref())
            }
        };
        if !valid {
            tracing::warn!(
                feed_guid,
                track_guid,
                position = index,
                form = v.form.as_str(),
                "ADR 0073 §2: value time split dropped, because it breaks its form"
            );
            continue;
        }
        let recipients = v
            .recipients
            .iter()
            .map(|r| model::ValueTimeSplitRecipient {
                recipient_name: r.recipient_name.clone(),
                route_type: r.route_type.clone(),
                address: r.address.clone(),
                custom_key: r.custom_key.clone(),
                custom_value: r.custom_value.clone(),
                split: r.split,
                fee: r.fee,
                value_type: r.value_type.clone(),
                value_method: r.value_method.clone(),
                block_index: r.block_index,
            })
            .collect();
        out.push(model::ValueTimeSplit {
            id: None,
            source_feed_guid: feed_guid.to_string(),
            source_track_guid: track_guid.to_string(),
            position: i64::try_from(index).unwrap_or(i64::MAX),
            form: v.form,
            start_time_secs: v.start_time_secs,
            duration_secs: v.duration_secs,
            remote_feed_guid: v.remote_feed_guid.clone(),
            remote_item_guid: v.remote_item_guid.clone(),
            remote_start_time_secs: v.remote_start_time_secs,
            remote_percentage: v.remote_percentage,
            chapter_title: None,
            recipients,
            created_at: now,
            value_type: v.value_type.clone(),
            value_method: v.value_method.clone(),
            block_index: v.block_index,
        });
    }
    out
}

/// Sets the title of each remote split from the submission or the store (ADR 0136 §5).
///
/// Two stored splits can have the same start time and GUIDs. Each stored split
/// gives its title to one split only, in source order.
fn set_split_chapter_titles(
    splits: &mut [model::ValueTimeSplit],
    titles: Option<&[ingest::IngestChapterTitle]>,
    stored_splits: &[model::ValueTimeSplit],
) {
    let mut unused: Vec<&model::ValueTimeSplit> = stored_splits
        .iter()
        .filter(|stored| stored.form == model::ValueTimeSplitForm::Remote)
        .collect();
    for split in splits
        .iter_mut()
        .filter(|split| split.form == model::ValueTimeSplitForm::Remote)
    {
        split.chapter_title = if let Some(titles) = titles {
            titles
                .iter()
                .find(|entry| Some(entry.position) == usize::try_from(split.position).ok())
                .map(|entry| entry.title.trim())
                .filter(|title| !title.is_empty() && title.chars().take(501).count() <= 500)
                .map(str::to_owned)
        } else {
            unused
                .iter()
                .position(|stored| {
                    // SQLite stores negative zero as zero.
                    (stored.start_time_secs + 0.0).to_bits()
                        == (split.start_time_secs + 0.0).to_bits()
                        && (&stored.remote_feed_guid, &stored.remote_item_guid)
                            == (&split.remote_feed_guid, &split.remote_item_guid)
                })
                .and_then(|index| unused.remove(index).chapter_title.clone())
        };
    }
}

fn build_source_contributor_claims(
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
    persons: &[ingest::IngestPerson],
    now: i64,
) -> Vec<model::SourceContributorClaim> {
    persons
        .iter()
        .enumerate()
        .map(|(position, person)| {
            #[expect(
                clippy::cast_possible_wrap,
                reason = "contributor counts are bounded by feed size"
            )]
            let position = position as i64;
            model::SourceContributorClaim {
                id: None,
                feed_guid: feed_guid.to_string(),
                entity_type: entity_type.to_string(),
                entity_id: entity_id.to_string(),
                // Preserve contributor order but normalize positions to a
                // unique per-entity sequence so malformed feeds with repeated
                // incoming positions do not violate staging-table constraints.
                position,
                name: person.name.clone(),
                role: person.role.clone(),
                role_norm: normalize_role(person.role.as_deref()),
                group_name: person.group_name.clone(),
                href: person.href.clone(),
                img: person.img.clone(),
                npub: person.npub.clone(),
                target_feed_guid: person.feed_guid.clone(),
                target_feed_url: person.feed_url.clone(),
                source: "podcast_person".to_string(),
                extraction_path: format!("{entity_type}.podcast:person"),
                observed_at: now,
            }
        })
        .collect()
}

pub(crate) fn normalize_role(role: Option<&str>) -> Option<String> {
    let role = role?.trim();
    if role.is_empty() {
        return None;
    }

    Some(
        role.split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Gives the feed release artist and the name of the source that gave it.
///
/// The order is: a non-empty trimmed `itunes:author`, giving
/// `"itunes_author"`; else a non-empty trimmed `itunes:owner` name that does
/// not name a platform, giving `"itunes_owner"`; else the placeholder
/// `"Unknown Artist"`, giving `"placeholder"`. ADR 0049 §5 owns this rule.
fn derive_release_artist(feed_data: &ingest::IngestFeedData) -> (String, &'static str) {
    if let Some(author_name) = non_empty_trimmed(feed_data.author_name.as_deref()) {
        return (author_name.to_string(), "itunes_author");
    }

    if let Some(owner_name) = non_empty_trimmed(feed_data.owner_name.as_deref())
        && !is_platform_owner_name(owner_name)
    {
        return (owner_name.to_string(), "itunes_owner");
    }

    ("Unknown Artist".to_string(), "placeholder")
}

/// Gives the feed `publisher_text`: the trimmed `itunes:owner` name, or
/// `None`. ADR 0049 §5 owns this rule.
fn derive_publisher_name(feed_data: &ingest::IngestFeedData) -> Option<String> {
    non_empty_trimmed(feed_data.owner_name.as_deref()).map(str::to_string)
}

fn event_type_tag(event_type: &event::EventType) -> Result<String, ApiError> {
    let tag = serde_json::to_string(event_type).map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("failed to serialize event type for fan-out: {e}"),
        www_authenticate: None,
    })?;
    Ok(tag.trim_matches('"').to_string())
}

fn signed_row_to_event(signed: SignedEventRow) -> Result<event::Event, ApiError> {
    let et_str = event_type_tag(&signed.row.event_type)?;
    let tagged = format!(
        r#"{{"type":"{et_str}","data":{}}}"#,
        signed.row.payload_json
    );
    let payload = serde_json::from_str::<event::EventPayload>(&tagged).map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("failed to deserialize event payload for fan-out: {e}"),
        www_authenticate: None,
    })?;
    Ok(event::Event {
        event_id: signed.row.event_id,
        event_type: signed.row.event_type,
        payload,
        subject_guid: signed.row.subject_guid,
        signed_by: signed.signed_by,
        signature: signed.signature,
        seq: signed.seq,
        created_at: signed.row.created_at,
        warnings: signed.row.warnings,
        payload_json: signed.row.payload_json,
    })
}

fn sign_event_row(
    conn: &rusqlite::Connection,
    row: db::EventRow,
    signer: &signing::NodeSigner,
) -> Result<SignedEventRow, ApiError> {
    let (seq, signed_by, signature) = db::insert_event(
        conn,
        &row.event_id,
        &row.event_type,
        &row.payload_json,
        &row.subject_guid,
        signer,
        row.created_at,
        &row.warnings,
    )
    .map_err(ApiError::from)?;
    Ok(SignedEventRow {
        row,
        seq,
        signed_by,
        signature,
    })
}

fn feed_url_observed_event_row(
    observation: &db::FeedUrlObservation,
) -> Result<db::EventRow, ApiError> {
    let payload = event::FeedUrlObservedPayload {
        url: observation.url.clone(),
        feed_guid: observation.feed_guid.clone(),
        observed_at: observation.observed_at,
    };
    let payload_json = serde_json::to_string(&payload).map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("failed to serialize FeedUrlObserved payload: {e}"),
        www_authenticate: None,
    })?;
    Ok(db::EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: event::EventType::FeedUrlObserved,
        payload_json,
        subject_guid: observation.feed_guid.clone(),
        created_at: observation.observed_at,
        warnings: vec![],
    })
}

/// Records which URL gave `feed_guid`, and signs one `FeedUrlObserved` event
/// for each URL whose observation changed (ADR 0049 Section 1).
///
/// Records `canonical_url`, and `source_url` too when it differs from
/// `canonical_url`. Runs in its own transaction, after the main ingest
/// transaction commits.
fn record_feed_url_observations_for_ingest(
    conn: &mut rusqlite::Connection,
    canonical_url: &str,
    source_url: &str,
    feed_guid: &str,
    now: i64,
    signer: &signing::NodeSigner,
) -> Result<Vec<SignedEventRow>, ApiError> {
    let mut urls = vec![canonical_url];
    if source_url != canonical_url {
        urls.push(source_url);
    }

    let tx = conn.transaction().map_err(db::DbError::from)?;
    let mut signed_rows = Vec::new();
    for url in urls {
        if let Some(observation) = db::record_feed_url_observation(&tx, url, feed_guid, now)? {
            signed_rows.push(sign_event_row(
                &tx,
                feed_url_observed_event_row(&observation)?,
                signer,
            )?);
        }
    }
    tx.commit().map_err(db::DbError::from)?;
    Ok(signed_rows)
}

/// Builds the `FeedCopyObserved` event row for one summary of `feed_guid` at
/// `url` (ADR 0058 sections 1 and 1a).
fn feed_copy_observed_event_row(
    feed_guid: &str,
    url: &str,
    first_seen: i64,
    summary: &model::CopySummary,
    digest: &str,
    now: i64,
) -> Result<db::EventRow, ApiError> {
    let payload = event::FeedCopyObservedPayload {
        feed_guid: feed_guid.to_string(),
        url: url.to_string(),
        first_seen,
        title: summary.title.clone(),
        item_guids: summary.item_guids.clone(),
        item_titles: summary.item_titles.clone(),
        image_url: summary.image_url.clone(),
        remote_items: summary.remote_items.clone(),
        item_durations: summary.item_durations.clone(),
        item_enclosure_urls: summary.item_enclosure_urls.clone(),
        item_pub_dates: summary.item_pub_dates.clone(),
        author: summary.author.clone(),
        feed_recipients: summary.feed_recipients.clone(),
        track_recipients: summary.track_recipients.clone(),
        summary_digest: digest.to_string(),
    };
    let payload_json = serde_json::to_string(&payload).map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("failed to serialize FeedCopyObserved payload: {e}"),
        www_authenticate: None,
    })?;
    Ok(db::EventRow {
        event_id: uuid::Uuid::new_v4().to_string(),
        event_type: event::EventType::FeedCopyObserved,
        payload_json,
        subject_guid: feed_guid.to_string(),
        created_at: now,
        warnings: vec![],
    })
}

/// Records the ADR 0058 sections 1 and 1a summary of a mirror body at `url`
/// for `feed_guid`. Signs one `FeedCopyObserved` event for a new or a
/// changed summary.
///
/// A row that exists gets a new `last_seen`. The digest decides the rest:
/// the same digest signs no event, and a changed digest writes the new
/// summary and signs one event, with the row's own `first_seen`. When no row
/// exists and the GUID already holds `MAX_COPIES_PER_GUID` rows, the call
/// writes no row and no event, and adds one to the overflow count instead.
///
/// Runs in its own transaction. Returns the signed event, when the call
/// signs one, or an empty list.
fn record_feed_copy_for_ingest(
    conn: &mut rusqlite::Connection,
    feed_guid: &str,
    url: &str,
    feed_data: &ingest::IngestFeedData,
    now: i64,
    signer: &signing::NodeSigner,
) -> Result<Vec<SignedEventRow>, ApiError> {
    let summary = model::copy_summary(feed_data);
    let digest = model::summary_digest(&summary);
    let remote_items_digest = model::remote_items_digest(&summary);

    let tx = conn.transaction().map_err(db::DbError::from)?;
    let existing = db::get_feed_copy(&tx, feed_guid, url)?;

    let signed_row = match existing {
        Some(row) => {
            db::touch_feed_copy_last_seen(&tx, feed_guid, url, now)?;
            let digest_changed = digest != row.summary_digest;
            let title_changed = summary.title != row.title;
            let item_titles_changed = summary.item_titles != row.item_titles;
            let image_changed = summary.image_url != row.image_url;
            let remote_items_changed = remote_items_digest != row.remote_items_digest;
            let item_durations_changed = summary.item_durations != row.item_durations;
            let item_enclosure_urls_changed =
                summary.item_enclosure_urls != row.item_enclosure_urls;
            let item_pub_dates_changed = summary.item_pub_dates != row.item_pub_dates;
            let author_changed = summary.author != row.author;

            if digest_changed
                || title_changed
                || item_titles_changed
                || image_changed
                || remote_items_changed
                || item_durations_changed
                || item_enclosure_urls_changed
                || item_pub_dates_changed
                || author_changed
            {
                db::upsert_feed_copy_summary(
                    &tx,
                    feed_guid,
                    url,
                    row.first_seen,
                    &summary,
                    &digest,
                    remote_items_digest.as_deref(),
                )?;
                Some(sign_event_row(
                    &tx,
                    feed_copy_observed_event_row(
                        feed_guid,
                        url,
                        row.first_seen,
                        &summary,
                        &digest,
                        now,
                    )?,
                    signer,
                )?)
            } else {
                None
            }
        }
        None => {
            if db::count_feed_copies(&tx, feed_guid)? >= db::MAX_COPIES_PER_GUID {
                db::increment_copy_overflow(&tx, feed_guid)?;
                None
            } else {
                db::upsert_feed_copy_summary(
                    &tx,
                    feed_guid,
                    url,
                    now,
                    &summary,
                    &digest,
                    remote_items_digest.as_deref(),
                )?;
                db::touch_feed_copy_last_seen(&tx, feed_guid, url, now)?;
                Some(sign_event_row(
                    &tx,
                    feed_copy_observed_event_row(feed_guid, url, now, &summary, &digest, now)?,
                    signer,
                )?)
            }
        }
    };

    tx.commit().map_err(db::DbError::from)?;
    Ok(signed_row.into_iter().collect())
}

/// Logs one rejection reason of ADR 0051 section 2.
///
/// `source_url` and `canonical_url` are the two URLs the crawler reported
/// for this submission, unchanged by the classification. `reason` is one of
/// `source_conflict` or `record_conflict`.
fn log_submission_classification(
    feed_guid: &str,
    canonical_url: &str,
    source_url: &str,
    reason: &str,
) {
    tracing::info!(
        feed_guid,
        canonical_url,
        source_url,
        reason,
        "ADR 0051 section 2: submission classified"
    );
}

fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    let value = value?.trim();
    if value.is_empty() { None } else { Some(value) }
}

fn is_platform_owner_name(name: &str) -> bool {
    classify_platform_owner(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::{
        build_source_contributor_claims, build_source_entity_links, build_source_platform_claims,
        derive_release_artist, normalize_role,
    };
    use crate::ingest::{IngestFeedData, IngestLink, IngestPerson};

    #[test]
    fn normalize_role_lowercases_and_collapses_whitespace() {
        assert_eq!(normalize_role(None), None);
        assert_eq!(normalize_role(Some("   ")), None);
        assert_eq!(
            normalize_role(Some("  Music   Contributor  ")).as_deref(),
            Some("music contributor")
        );
        assert_eq!(normalize_role(Some("Host")).as_deref(), Some("host"));
    }

    #[test]
    fn source_link_claims_preserve_payload_extraction_paths() {
        let links = vec![IngestLink {
            position: 0,
            link_type: "website".into(),
            url: "https://example.com/artist".into(),
            extraction_path: "feed.atom:link[@rel='alternate']".into(),
            label: None,
        }];

        let claims = build_source_entity_links("feed-1", "feed", "feed-1", &links, 123);
        assert_eq!(claims.len(), 1);
        assert_eq!(
            claims[0].extraction_path,
            "feed.atom:link[@rel='alternate']"
        );
    }

    #[test]
    fn source_contributor_claims_normalize_duplicate_input_positions() {
        let persons = vec![
            IngestPerson {
                feed_guid: None,
                feed_url: None,
                position: 0,
                name: "Alice".into(),
                role: Some("Vocals".into()),
                group_name: None,
                href: None,
                img: None,
                npub: Some("npub1alice".into()),
            },
            IngestPerson {
                feed_guid: None,
                feed_url: None,
                position: 0,
                name: "Bob".into(),
                role: Some("Guitar".into()),
                group_name: None,
                href: None,
                img: None,
                npub: None,
            },
        ];

        let claims = build_source_contributor_claims("feed-1", "feed", "feed-1", &persons, 123);
        assert_eq!(claims.len(), 2);
        assert_eq!(claims[0].position, 0);
        assert_eq!(claims[0].npub.as_deref(), Some("npub1alice"));
        assert_eq!(claims[1].position, 1);
    }

    fn empty_feed() -> IngestFeedData {
        IngestFeedData {
            feed_guid: "feed-guid".into(),
            title: "Release Title".into(),
            description: None,
            image_url: None,
            language: None,
            explicit: false,
            itunes_type: None,
            raw_medium: Some("music".into()),
            last_build_date: None,
            new_feed_url: None,
            locked: None,
            locked_owner: None,
            author_name: None,
            owner_name: None,
            pub_date: None,
            remote_items: vec![],
            podroll: vec![],
            persons: vec![],
            entity_ids: vec![],
            links: vec![],
            feed_payment_routes: vec![],
            blocks: vec![],
            live_items: vec![],
            tracks: vec![],
        }
    }

    #[test]
    fn derive_release_artist_prefers_author_name() {
        let mut feed = empty_feed();
        feed.author_name = Some("Real Artist".into());
        feed.owner_name = Some("Wavlake".into());
        feed.links.push(IngestLink {
            position: 0,
            link_type: "website".into(),
            url: "https://wavlake.com/dj-omegaman".into(),
            extraction_path: "feed.link".into(),
            label: None,
        });

        assert_eq!(
            derive_release_artist(&feed),
            ("Real Artist".to_string(), "itunes_author")
        );
    }

    #[test]
    fn derive_release_artist_falls_back_to_non_platform_owner_name() {
        let mut feed = empty_feed();
        feed.owner_name = Some("  Indie Collective  ".into());

        assert_eq!(
            derive_release_artist(&feed),
            ("Indie Collective".to_string(), "itunes_owner")
        );
    }

    #[test]
    fn derive_release_artist_owner_wavlake_with_no_author_gives_placeholder() {
        let mut feed = empty_feed();
        feed.owner_name = Some("Wavlake".into());

        assert_eq!(
            derive_release_artist(&feed),
            ("Unknown Artist".to_string(), "placeholder")
        );
    }

    #[test]
    fn derive_release_artist_gives_placeholder_when_no_author_or_owner() {
        let feed = empty_feed();

        assert_eq!(
            derive_release_artist(&feed),
            ("Unknown Artist".to_string(), "placeholder")
        );
    }

    #[test]
    fn source_platform_claims_capture_canonical_url_link_and_owner() {
        let mut feed = empty_feed();
        feed.owner_name = Some("Wavlake".into());
        feed.links.push(IngestLink {
            position: 0,
            link_type: "website".into(),
            url: "https://wavlake.com/dj-omegaman".into(),
            extraction_path: "feed.link".into(),
            label: None,
        });

        let claims = build_source_platform_claims(
            "feed-guid",
            "https://wavlake.com/feed/music/abc123",
            feed.owner_name.as_deref(),
            &feed.links,
            123,
        );

        assert_eq!(claims.len(), 3);
        assert!(claims.iter().any(|claim| {
            claim.platform_key == "wavlake"
                && claim.url.as_deref() == Some("https://wavlake.com/feed/music/abc123")
                && claim.extraction_path == "request.canonical_url"
        }));
        assert!(claims.iter().any(|claim| {
            claim.platform_key == "wavlake"
                && claim.url.as_deref() == Some("https://wavlake.com/dj-omegaman")
                && claim.extraction_path == "feed.link"
        }));
        assert!(claims.iter().any(|claim| {
            claim.platform_key == "wavlake"
                && claim.owner_name.as_deref() == Some("Wavlake")
                && claim.extraction_path == "feed.owner_name"
        }));
    }
}

fn build_source_entity_id_claims(
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
    entity_ids: &[ingest::IngestEntityId],
    now: i64,
) -> Vec<model::SourceEntityIdClaim> {
    let mut seen = HashSet::new();
    entity_ids
        .iter()
        .filter(|claim| seen.insert((claim.scheme.clone(), claim.value.clone())))
        .map(|claim| model::SourceEntityIdClaim {
            id: None,
            feed_guid: feed_guid.to_string(),
            entity_type: entity_type.to_string(),
            entity_id: entity_id.to_string(),
            position: claim.position,
            scheme: claim.scheme.clone(),
            value: claim.value.clone(),
            source: "podcast_txt".to_string(),
            extraction_path: format!("{entity_type}.podcast:txt"),
            observed_at: now,
        })
        .collect()
}

fn build_source_entity_links(
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
    links: &[ingest::IngestLink],
    now: i64,
) -> Vec<model::SourceEntityLink> {
    let mut seen = HashSet::new();
    links
        .iter()
        .filter(|link| seen.insert((link.link_type.clone(), link.url.clone())))
        .map(|link| {
            let extraction_path = if link.extraction_path.trim().is_empty() {
                match link.link_type.as_str() {
                    "self_feed" => "feed.atom:link[@rel='self']",
                    "website" => "feed.link[*]",
                    "web_page" => "entity.link[*]",
                    "content_link" => "live_item.podcast:contentLink",
                    _ => "entity.link",
                }
                .to_string()
            } else {
                link.extraction_path.clone()
            };
            model::SourceEntityLink {
                id: None,
                feed_guid: feed_guid.to_string(),
                entity_type: entity_type.to_string(),
                entity_id: entity_id.to_string(),
                position: link.position,
                link_type: link.link_type.clone(),
                url: link.url.clone(),
                source: if link.link_type == "funding" {
                    "podcast_funding"
                } else {
                    "rss_link"
                }
                .to_string(),
                extraction_path,
                observed_at: now,
                label: link.label.clone(),
            }
        })
        .collect()
}

#[expect(
    clippy::too_many_arguments,
    reason = "staged source enclosures are built from primary plus alternate fields"
)]
fn build_source_item_enclosures(
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
    primary_url: Option<&str>,
    primary_mime_type: Option<&str>,
    primary_bytes: Option<i64>,
    alternate_enclosures: &[ingest::IngestAlternateEnclosure],
    now: i64,
) -> Vec<model::SourceItemEnclosure> {
    let mut out = Vec::new();

    if let Some(url) = primary_url.map(str::trim).filter(|value| !value.is_empty()) {
        out.push(model::SourceItemEnclosure {
            id: None,
            feed_guid: feed_guid.to_string(),
            entity_type: entity_type.to_string(),
            entity_id: entity_id.to_string(),
            position: 0,
            url: url.to_string(),
            mime_type: primary_mime_type.map(str::to_string),
            bytes: primary_bytes,
            rel: None,
            title: None,
            is_default: false,
            bitrate: None,
            height: None,
            lang: None,
            codecs: None,
            sources: Vec::new(),
            is_primary: true,
            source: "rss_enclosure".to_string(),
            extraction_path: format!("{entity_type}.enclosure"),
            observed_at: now,
        });
    }

    // ADR 0132 §2: an alternate with the URL of the enclosure or of another
    // alternate stays. A `default` alternate often names the enclosure file
    // and gives more sources for it.
    for enclosure in alternate_enclosures {
        let url = enclosure.url.trim();
        if url.is_empty() {
            continue;
        }
        out.push(model::SourceItemEnclosure {
            id: None,
            feed_guid: feed_guid.to_string(),
            entity_type: entity_type.to_string(),
            entity_id: entity_id.to_string(),
            position: i64::try_from(out.len()).unwrap_or(i64::MAX),
            url: url.to_string(),
            mime_type: enclosure.mime_type.clone(),
            bytes: enclosure.bytes,
            rel: enclosure.rel.clone(),
            title: enclosure.title.clone(),
            is_default: enclosure.is_default,
            bitrate: enclosure.bitrate,
            height: enclosure.height,
            lang: enclosure.lang.clone(),
            codecs: enclosure.codecs.clone(),
            sources: enclosure
                .sources
                .iter()
                .map(|source| model::SourceItemEnclosureSource {
                    uri: source.uri.clone(),
                    content_type: source.content_type.clone(),
                })
                .collect(),
            is_primary: false,
            source: "podcast_alternate_enclosure".to_string(),
            extraction_path: if enclosure.extraction_path.trim().is_empty() {
                format!("{entity_type}.podcast:alternateEnclosure")
            } else {
                enclosure.extraction_path.clone()
            },
            observed_at: now,
        });
    }

    out
}

fn build_source_item_transcripts(
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
    transcripts: &[ingest::IngestTranscript],
    now: i64,
) -> Vec<model::SourceItemTranscript> {
    let mut out = Vec::new();
    for transcript in transcripts {
        let url = transcript.url.trim();
        if url.is_empty() {
            continue;
        }
        out.push(model::SourceItemTranscript {
            id: None,
            feed_guid: feed_guid.to_string(),
            entity_type: entity_type.to_string(),
            entity_id: entity_id.to_string(),
            position: i64::try_from(out.len()).unwrap_or(i64::MAX),
            url: url.to_string(),
            mime_type: transcript.mime_type.clone(),
            language: transcript.language.clone(),
            rel: transcript.rel.clone(),
            source: "podcast_transcript".to_string(),
            extraction_path: format!("{entity_type}.podcast:transcript"),
            observed_at: now,
        });
    }
    out
}

fn build_source_platform_claims(
    feed_guid: &str,
    canonical_url: &str,
    owner_name: Option<&str>,
    links: &[ingest::IngestLink],
    now: i64,
) -> Vec<model::SourcePlatformClaim> {
    let mut seen = HashSet::new();
    let mut claims = Vec::new();

    if let Some(platform_key) = classify_platform_url(canonical_url) {
        let url = canonical_url.trim().to_string();
        seen.insert((
            platform_key.to_string(),
            Some(url.clone()),
            None::<String>,
            "request.canonical_url".to_string(),
        ));
        claims.push(model::SourcePlatformClaim {
            id: None,
            feed_guid: feed_guid.to_string(),
            platform_key: platform_key.to_string(),
            url: Some(url),
            owner_name: None,
            source: "platform_classifier".to_string(),
            extraction_path: "request.canonical_url".to_string(),
            observed_at: now,
        });
    }

    for link in links {
        let Some(platform_key) = classify_platform_url(&link.url) else {
            continue;
        };
        let url = link.url.trim().to_string();
        let extraction_path = if link.extraction_path.trim().is_empty() {
            "feed.link".to_string()
        } else {
            link.extraction_path.clone()
        };
        if !seen.insert((
            platform_key.to_string(),
            Some(url.clone()),
            None::<String>,
            extraction_path.clone(),
        )) {
            continue;
        }
        claims.push(model::SourcePlatformClaim {
            id: None,
            feed_guid: feed_guid.to_string(),
            platform_key: platform_key.to_string(),
            url: Some(url),
            owner_name: None,
            source: "platform_classifier".to_string(),
            extraction_path,
            observed_at: now,
        });
    }

    if let Some(owner_name) = non_empty_trimmed(owner_name)
        && let Some(platform_key) = classify_platform_owner(owner_name)
    {
        let owner_name = owner_name.to_string();
        if seen.insert((
            platform_key.to_string(),
            None::<String>,
            Some(owner_name.clone()),
            "feed.owner_name".to_string(),
        )) {
            claims.push(model::SourcePlatformClaim {
                id: None,
                feed_guid: feed_guid.to_string(),
                platform_key: platform_key.to_string(),
                url: None,
                owner_name: Some(owner_name),
                source: "platform_classifier".to_string(),
                extraction_path: "feed.owner_name".to_string(),
                observed_at: now,
            });
        }
    }

    claims
}

fn classify_platform_url(url: &str) -> Option<&'static str> {
    let url = reqwest::Url::parse(url).ok()?;
    let host = url.host_str()?.trim().to_ascii_lowercase();
    match host.as_str() {
        "wavlake.com" | "www.wavlake.com" => Some("wavlake"),
        "fountain.fm" | "www.fountain.fm" | "feeds.fountain.fm" => Some("fountain"),
        "rssblue.com" | "www.rssblue.com" | "feeds.rssblue.com" => Some("rss_blue"),
        "podhome.fm" | "serve.podhome.fm" => Some("podhome"),
        "justcast.com" | "feed.justcast.com" => Some("justcast"),
        _ => None,
    }
}

fn classify_platform_owner(owner_name: &str) -> Option<&'static str> {
    match owner_name.trim().to_ascii_lowercase().as_str() {
        "wavlake" => Some("wavlake"),
        "fountain" => Some("fountain"),
        "rss blue" | "rssblue" => Some("rss_blue"),
        "podhome" => Some("podhome"),
        "justcast" => Some("justcast"),
        _ => None,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "claim builder mirrors the stored source-claim columns"
)]
fn push_source_release_claim(
    claims: &mut Vec<model::SourceReleaseClaim>,
    feed_guid: &str,
    entity_type: &str,
    entity_id: &str,
    claim_type: &str,
    claim_value: Option<String>,
    extraction_path: &str,
    now: i64,
) {
    let Some(claim_value) = claim_value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
    else {
        return;
    };
    claims.push(model::SourceReleaseClaim {
        id: None,
        feed_guid: feed_guid.to_string(),
        entity_type: entity_type.to_string(),
        entity_id: entity_id.to_string(),
        position: 0,
        claim_type: claim_type.to_string(),
        claim_value,
        source: "rss_metadata".to_string(),
        extraction_path: extraction_path.to_string(),
        observed_at: now,
    });
}

// ── ApiError ─────────────────────────────────────────────────────────────────

/// HTTP error response returned by all handlers; serializes to `{"error":"..."}`.
// RFC 6750 compliant — 2026-03-12
// CRIT-03 Debug derive — 2026-03-13
#[derive(Debug)]
pub struct ApiError {
    /// HTTP status code sent to the client.
    pub status: StatusCode,
    /// Human-readable error message included in the JSON body.
    pub message: String,
    /// Optional `WWW-Authenticate` header value for 401/403 responses (RFC 6750 section 3).
    pub www_authenticate: Option<HeaderValue>,
}

#[derive(Deserialize)]
struct AdmissionUpdateRequest {
    crawl_token: String,
    urls: Vec<String>,
}

#[derive(Serialize, ToSchema)]
struct AdmissionUpdateResponse {
    added: Vec<String>,
    removed: Vec<String>,
}

#[derive(Serialize, ToSchema)]
struct UnlistedAdmissionFeed {
    feed_guid: String,
    source_url: String,
    title: String,
    updated_at: i64,
}

/// Gives the group of an admission route, or status 409 when the node does
/// not hold the group with list admission (ADR 0110 sections 3.5 and 3.9).
fn list_admission_group(
    state: &AppState,
    group: &str,
) -> Result<stophammer_parser::medium_group::MediumGroup, ApiError> {
    stophammer_parser::medium_group::MediumGroup::from_name(group)
        .filter(|medium| state.groups.needs_admission_list(*medium))
        .ok_or_else(|| ApiError {
            status: StatusCode::CONFLICT,
            message: format!(
                "ADR 0110 §3.5 and §3.9: this node does not hold the group '{group}' with list admission"
            ),
            www_authenticate: None,
        })
}

async fn handle_put_admission(
    State(state): State<Arc<AppState>>,
    Path(group): Path<String>,
    Json(request): Json<AdmissionUpdateRequest>,
) -> Result<Json<AdmissionUpdateResponse>, ApiError> {
    let auth_request = ingest::IngestFeedRequest {
        canonical_url: String::new(),
        source_url: String::new(),
        crawl_token: request.crawl_token.clone(),
        http_status: 200,
        content_hash: String::new(),
        feed_data: None,
        parse_error: None,
        force_reingest: false,
        redirects: Vec::new(),
        chapter_titles: Vec::new(),
    };
    if state.chain.authenticate(&auth_request).is_err() {
        return Err(ApiError {
            status: StatusCode::FORBIDDEN,
            message: "invalid crawl token".into(),
            www_authenticate: None,
        });
    }
    if request.urls.is_empty() {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "urls must not be empty".into(),
            www_authenticate: None,
        });
    }
    let medium = list_admission_group(&state, &group)?;
    let writer = Arc::clone(state.db.writer());
    let urls = request.urls;
    let (added, removed) = tokio::task::spawn_blocking(move || {
        let mut conn = writer.lock().map_err(|_error| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "database lock failed".into(),
            www_authenticate: None,
        })?;
        db::replace_medium_admission_urls(&mut conn, medium.name(), &urls).map_err(|error| {
            ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: error.to_string(),
                www_authenticate: None,
            }
        })
    })
    .await
    .map_err(|error| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: error.to_string(),
        www_authenticate: None,
    })??;
    Ok(Json(AdmissionUpdateResponse { added, removed }))
}

async fn handle_unlisted_admission(
    State(state): State<Arc<AppState>>,
    Path(group): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<UnlistedAdmissionFeed>>, ApiError> {
    check_admin_token(&headers, &state.admin_token)?;
    let medium = list_admission_group(&state, &group)?;
    let reader = state.db.reader().map_err(|error| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: error.to_string(),
        www_authenticate: None,
    })?;
    // ADR 0110 section 3.9: a feed at a listed URL, or that moved from a
    // listed URL, is not a row.
    let mut statement = reader
        .prepare(
            "SELECT feed_guid, feed_url, title, updated_at FROM feeds f \
             WHERE medium_group = ?1 \
             AND NOT EXISTS (SELECT 1 FROM medium_admission_urls a \
                 WHERE a.medium_group = ?1 AND a.url = f.feed_url) \
             AND NOT EXISTS (SELECT 1 FROM feed_left_urls l \
                 JOIN medium_admission_urls a ON a.url = l.url AND a.medium_group = ?1 \
                 WHERE l.feed_guid = f.feed_guid) \
             ORDER BY feed_guid",
        )
        .map_err(|error| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: error.to_string(),
            www_authenticate: None,
        })?;
    let rows = statement
        .query_map(params![medium.name()], |row| {
            Ok(UnlistedAdmissionFeed {
                feed_guid: row.get(0)?,
                source_url: row.get(1)?,
                title: row.get(2)?,
                updated_at: row.get(3)?,
            })
        })
        .map_err(|error| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: error.to_string(),
            www_authenticate: None,
        })?;
    let feeds = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: error.to_string(),
            www_authenticate: None,
        })?;
    Ok(Json(feeds))
}

#[derive(Serialize, ToSchema)]
struct ErrorBody {
    error: String,
}

/// The query string of a request, read into `T`.
///
/// This type takes the place of [`axum::extract::Query`] in each handler. A
/// query string that `T` cannot read gives status `400` with the JSON error
/// body of [`ApiError`]. The axum extractor gives a text body, which a client
/// that reads each error as JSON cannot read.
#[derive(Debug, Clone, Copy)]
pub struct Query<T>(pub T);

impl<T, S> FromRequestParts<S> for Query<T>
where
    T: serde::de::DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(value)) => Ok(Self(value)),
            Err(rejection) => Err(ApiError {
                status: StatusCode::BAD_REQUEST,
                message: rejection.body_text(),
                www_authenticate: None,
            }),
        }
    }
}

impl IntoResponse for ApiError {
    // RFC 6750 compliant — 2026-03-12
    fn into_response(self) -> Response {
        let body = Json(ErrorBody {
            error: self.message,
        });
        if let Some(challenge) = self.www_authenticate {
            let mut headers = HeaderMap::new();
            headers.insert("WWW-Authenticate", challenge);
            (self.status, headers, body).into_response()
        } else {
            (self.status, body).into_response()
        }
    }
}

// Mutex safety compliant — 2026-03-12
// Finding-SEC-2026-10-21 database error text — 2026-10-21
// A SQLite or JSON error can name a table, a column or a constraint. The log
// keeps the detail, and the client gets only the class of the error.
impl From<db::DbError> for ApiError {
    fn from(e: db::DbError) -> Self {
        let message = match e {
            db::DbError::Rusqlite(inner) => {
                tracing::error!(error = %inner, "database error");
                "database error".to_string()
            }
            db::DbError::Json(inner) => {
                tracing::error!(error = %inner, "json error");
                "json error".to_string()
            }
            db::DbError::Poisoned => "database mutex poisoned".to_string(),
            db::DbError::Other(msg) => msg,
        };
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message,
            www_authenticate: None,
        }
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        Self::from(db::DbError::from(e))
    }
}

// ── spawn_db helpers ─────────────────────────────────────────────────────────

/// Runs a blocking closure with a **read-only** pooled connection on a
/// `spawn_blocking` task. Uses the reader pool so multiple read handlers
/// can run concurrently under WAL mode.
///
/// # Errors
///
/// Returns `ApiError` (HTTP 500) if the reader pool is exhausted, the
/// spawned task panics, or the closure returns a `DbError`.
// Issue-WAL-POOL — 2026-03-14
pub async fn spawn_db<F, T>(pool: db_pool::DbPool, f: F) -> Result<T, ApiError>
where
    F: FnOnce(&rusqlite::Connection) -> Result<T, db::DbError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let conn = pool.reader()?;
        f(&conn)
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })?
    .map_err(ApiError::from)
}

/// Runs a blocking closure with the **writer** connection (shared reference)
/// on a `spawn_blocking` task. Uses the single writer mutex — `SQLite` allows
/// only one concurrent writer.
///
/// Use this for handlers that write via `&Connection` (e.g. `INSERT`,
/// `upsert_peer_node`). For handlers that need `&mut Connection` (e.g.
/// transactions), use [`spawn_db_mut`].
///
/// # Errors
///
/// Returns `ApiError` (HTTP 500) if the writer mutex is poisoned, the
/// spawned task panics, or the closure returns a `DbError`.
// Issue-WAL-POOL — 2026-03-14
pub async fn spawn_db_write<F, T>(pool: db_pool::DbPool, f: F) -> Result<T, ApiError>
where
    F: FnOnce(&rusqlite::Connection) -> Result<T, db::DbError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let conn = pool
            .writer()
            .lock()
            .map_err(|_poison| db::DbError::Poisoned)?;
        f(&conn)
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })?
    .map_err(ApiError::from)
}

/// Runs a blocking closure with the **writer** connection (exclusive reference)
/// on a `spawn_blocking` task. Uses the single writer mutex — `SQLite` allows
/// only one concurrent writer.
///
/// Use this for handlers that need `&mut Connection` (e.g. transactions).
///
/// # Errors
///
/// Returns `ApiError` (HTTP 500) if the writer mutex is poisoned, the
/// spawned task panics, or the closure returns a `DbError`.
// Issue-WAL-POOL — 2026-03-14
pub async fn spawn_db_mut<F, T>(pool: db_pool::DbPool, f: F) -> Result<T, ApiError>
where
    F: FnOnce(&mut rusqlite::Connection) -> Result<T, db::DbError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let mut conn = pool
            .writer()
            .lock()
            .map_err(|_poison| db::DbError::Poisoned)?;
        f(&mut conn)
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })?
    .map_err(ApiError::from)
}

// ── SP-08 CORS — 2026-03-13 ──────────────────────────────────────────────────

/// Builds the CORS middleware layer used by both primary and readonly routers.
// Issue #18 configurable CORS origin — 2026-03-13
fn build_cors_layer() -> CorsLayer {
    let cors = CorsLayer::new();

    let cors = match std::env::var("CORS_ALLOW_ORIGIN") {
        Ok(origin) if !origin.is_empty() => {
            let header_value: HeaderValue = origin
                .parse()
                .expect("CORS_ALLOW_ORIGIN must be a valid header value");
            cors.allow_origin(header_value)
        }
        _ => cors.allow_origin(Any),
    };

    cors.allow_methods([
        Method::GET,
        Method::POST,
        Method::PATCH,
        Method::DELETE,
        Method::OPTIONS,
    ])
    .allow_headers([
        header::AUTHORIZATION,
        header::CONTENT_TYPE,
        axum::http::HeaderName::from_static("x-admin-token"),
        // Finding-3 separate sync token — 2026-03-13
        axum::http::HeaderName::from_static("x-sync-token"),
    ])
    .max_age(Duration::from_secs(CORS_MAX_AGE_SECS))
}

// ── Route classes ─────────────────────────────────────────────────────────────

/// The class of a route (ADR 0110 §6.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteClass {
    /// A read of the rows of one group. [`query::read_routes`] serves it at
    /// the prefix of each held group.
    Group,
    /// A read on the music path that also reads podcast rows (ADR 0115 §4).
    MusicPath,
    /// A route of the node: it has no group.
    Node,
    /// A route that changes the node, or that reads its state for the
    /// operator. It stays at `/v1/...` and has no group in its path.
    Operator,
}

/// The class of each route of the primary router and of the community
/// router: `(method, path, class)`. A `group` path has the prefix `/v1`.
///
/// `tests/adr0110_read_paths_tests.rs` compares this table with the router
/// functions in the source.
pub const ROUTE_CLASSES: &[(&str, &str, RouteClass)] = &[
    ("POST", "/v1/track-batch", RouteClass::Group),
    ("GET", "/v1/feeds/{guid}", RouteClass::Group),
    (
        "GET",
        "/v1/feeds/{guid}/tracks/{track_guid}",
        RouteClass::Group,
    ),
    (
        "GET",
        "/v1/feeds/{guid}/tracks/{track_guid}/podcast-plays",
        RouteClass::MusicPath,
    ),
    ("GET", "/v1/feeds/{guid}/route-history", RouteClass::Group),
    ("GET", "/v1/feeds/{guid}/copies", RouteClass::Group),
    ("GET", "/v1/feed-problems", RouteClass::Group),
    ("GET", "/v1/copies", RouteClass::Group),
    ("GET", "/v1/guid-changes", RouteClass::Group),
    ("GET", "/v1/live-items", RouteClass::Group),
    ("GET", "/v1/feeds/recent", RouteClass::Group),
    ("GET", "/v1/feeds/playlist-publishers", RouteClass::Group),
    ("GET", "/v1/feeds/by-name", RouteClass::Group),
    ("GET", "/v1/feeds/by-url", RouteClass::Group),
    ("GET", "/v1/artist-names", RouteClass::Group),
    ("GET", "/v1/hosts", RouteClass::Group),
    ("GET", "/v1/tracks", RouteClass::Group),
    ("GET", "/v1/recent-tracks", RouteClass::Group),
    ("GET", "/v1/tracks/{guid}", RouteClass::Group),
    ("GET", "/v1/search", RouteClass::Group),
    ("GET", "/v1/node/capabilities", RouteClass::Group),
    ("GET", "/v1/publishers", RouteClass::Group),
    ("GET", "/v1/publishers/{publisher}", RouteClass::Group),
    ("GET", "/v1/publisher-links/stats", RouteClass::Group),
    ("GET", "/v1/peers", RouteClass::Node),
    ("GET", "/node/info", RouteClass::Node),
    ("GET", "/node/publisher-feeds", RouteClass::Node),
    ("GET", "/health", RouteClass::Node),
    ("GET", "/api", RouteClass::Node),
    ("GET", "/api.html", RouteClass::Node),
    ("GET", "/openapi.json", RouteClass::Node),
    ("GET", "/sync/events", RouteClass::Node),
    ("GET", "/sync/peers", RouteClass::Node),
    ("POST", "/sync/reconcile", RouteClass::Operator),
    ("POST", "/sync/register", RouteClass::Operator),
    ("POST", "/sync/push", RouteClass::Operator),
    ("POST", "/ingest/feed", RouteClass::Operator),
    ("PUT", "/ingest/admission/{group}", RouteClass::Operator),
    ("DELETE", "/v1/feeds/{guid}", RouteClass::Operator),
    ("PATCH", "/v1/feeds/{guid}", RouteClass::Operator),
    (
        "PATCH",
        "/v1/feeds/{guid}/tracks/{track_guid}",
        RouteClass::Operator,
    ),
    (
        "DELETE",
        "/v1/feeds/{guid}/tracks/{track_guid}",
        RouteClass::Operator,
    ),
    ("PATCH", "/v1/tracks/{guid}", RouteClass::Operator),
    (
        "POST",
        "/v1/feeds/{guid}/copies/resolve",
        RouteClass::Operator,
    ),
    ("GET", "/v1/blocks", RouteClass::Operator),
    ("POST", "/v1/blocks", RouteClass::Operator),
    ("DELETE", "/v1/blocks/{block_id}", RouteClass::Operator),
    (
        "DELETE",
        "/v1/retired-source-holds/{guid}",
        RouteClass::Operator,
    ),
    (
        "GET",
        "/v1/admission/{group}/unlisted",
        RouteClass::Operator,
    ),
];

// ── Router ────────────────────────────────────────────────────────────────────

/// Builds the full read-write router used by the primary node.
pub fn build_router(state: Arc<AppState>) -> Router {
    Router::<Arc<AppState>>::new()
        .route(
            "/api",
            get(|| async { Html(crate::openapi::api_explorer_html()) }),
        )
        .route(
            "/api.html",
            get(|| async { Html(crate::openapi::api_explorer_html()) }),
        )
        .route(
            "/openapi.json",
            get(|| async { Json(crate::openapi::primary_document()) }),
        )
        .route(
            "/ingest/feed",
            post(handle_ingest_feed).layer(DefaultBodyLimit::max(state.groups.max_body_bytes())),
        )
        .route("/ingest/admission/{group}", put(handle_put_admission))
        .route(
            "/v1/admission/{group}/unlisted",
            get(handle_unlisted_admission),
        )
        .route("/sync/events", get(handle_sync_events))
        .route("/sync/reconcile", post(handle_sync_reconcile))
        .route("/sync/register", post(handle_sync_register))
        .route("/sync/peers", get(handle_sync_peers))
        .route("/node/info", get(handle_node_info))
        // Route versioning compliant — 2026-03-12
        .route(
            "/v1/feeds/{guid}",
            delete(handle_retire_feed).patch(handle_patch_feed),
        )
        .route(
            "/v1/feeds/{guid}/tracks/{track_guid}",
            patch(handle_patch_feed_track).delete(handle_remove_track),
        )
        .route("/v1/feeds/{guid}/copies/resolve", post(handle_resolve_copy))
        .route("/v1/tracks/{guid}", patch(handle_patch_track))
        .route(
            "/v1/blocks",
            post(handle_create_block).get(handle_list_blocks),
        )
        .route("/v1/blocks/{block_id}", delete(handle_delete_block))
        .route(
            "/v1/retired-source-holds/{guid}",
            delete(handle_delete_retired_source_hold),
        )
        .route("/health", get(|| async { "ok" }))
        .merge(query::read_routes(&state.groups))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(build_cors_layer())
        .with_state(state)
}

/// Read-only router for community nodes.
// FG-05 community peers — 2026-03-13
pub fn build_readonly_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route(
            "/api",
            get(|| async { Html(crate::openapi::api_explorer_html()) }),
        )
        .route(
            "/api.html",
            get(|| async { Html(crate::openapi::api_explorer_html()) }),
        )
        .route(
            "/openapi.json",
            get(|| async { Json(crate::openapi::readonly_document()) }),
        )
        .route("/sync/events", get(handle_sync_events))
        .route("/sync/peers", get(handle_sync_peers))
        .route("/node/info", get(handle_node_info))
        .route("/health", get(|| async { "ok" }))
        .merge(query::read_routes(&state.groups))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(build_cors_layer())
        .with_state(state)
}

// ── POST /ingest/feed ─────────────────────────────────────────────────────────

/// Reports whether `reason`, taken from `VerifierChain::run`'s rejection
/// error, is the content-hash verifier's no-change sentinel.
///
/// `VerifierChain::run` wraps every `Fail` message as `"[<verifier name>]
/// <message>"` before returning it, so a bare comparison against
/// [`crate::verifiers::content_hash::NO_CHANGE_SENTINEL`] never matches. This
/// applies the same wrapping so the comparison matches the value the chain
/// actually returns.
fn is_no_change_reason(reason: &str) -> bool {
    use crate::verify::Verifier as _;
    reason
        == format!(
            "[{}] {}",
            crate::verifiers::content_hash::ContentHashVerifier.name(),
            crate::verifiers::content_hash::NO_CHANGE_SENTINEL
        )
}

// ── ADR 0067: a gone source retires its feed ────────────────────────────────

/// The minimum gap between counted source answers before retirement (ADR 0067 section 3, ADR 0110 section 10.4).
///
/// Ingest uses [`db::unix_now`], so tests can set `first_gone_at` directly.
const SOURCE_ANSWER_RETIRE_AFTER_SECS: i64 = 24 * 60 * 60;

/// Reports whether a gone-source report counts toward retirement (ADR 0067
/// section 2, ADR 0122 section 1): the source URL and the canonical URL are
/// equal, no redirect carried it, and the status is `404` or `410` from any
/// host.
fn source_gone_report_counts(req: &ingest::IngestFeedRequest) -> bool {
    req.source_url == req.canonical_url
        && req.redirects.is_empty()
        && matches!(req.http_status, 404 | 410)
}

/// Retires `feed_guid` with `reason` and no block row (ADR 0057 task 003).
fn retire_without_block(
    conn: &mut rusqlite::Connection,
    state: &AppState,
    feed_guid: &str,
    now: i64,
    reason: &str,
) -> Result<Vec<event::Event>, ApiError> {
    let event_id = uuid::Uuid::new_v4().to_string();
    let payload = crate::event::FeedRetiredPayload {
        feed_guid: feed_guid.to_string(),
        reason: Some(reason.to_string()),
    };
    let payload_json = serde_json::to_string(&payload).map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("payload json serialization: {e}"),
        www_authenticate: None,
    })?;
    db::delete_feed_with_event(
        conn,
        feed_guid,
        &event_id,
        &payload_json,
        feed_guid,
        &state.signer,
        now,
        &[],
        &[],
    )
    .map_err(ApiError::from)
}

/// Handles a crawler report of a gone source URL: `http_status` `404` or
/// `410`, with no `feed_data` (ADR 0067).
///
/// Runs after the crawl-token check and after the ADR 0053 block check it
/// repeats here, and before the verifier chain: a gone report carries no
/// body for a verifier to read.
fn handle_source_gone_report(
    state: &AppState,
    req: &ingest::IngestFeedRequest,
) -> Result<IngestBlockingOutput, ApiError> {
    let mut conn = state.db.writer().lock().map_err(|_poison| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: "database mutex poisoned".into(),
        www_authenticate: None,
    })?;

    // ADR 0067 Invariants: an operator block of ADR 0053 is checked before
    // this rule. A gone report names no GUID, so only the URL block can
    // match.
    if let Some(block) =
        db::find_feed_block(&conn, None, &[&req.source_url, &req.canonical_url], None)?
    {
        tracing::info!(
            canonical_url = req.canonical_url.as_str(),
            source_url = req.source_url.as_str(),
            http_status = req.http_status,
            block_id = block.block_id.as_str(),
            kind = block.kind.as_str(),
            "ADR 0053 section 1: gone report rejected, feed is blocked"
        );
        return Ok(source_gone_response("blocked", vec![], vec![]));
    }

    let feed_guid = if source_gone_report_counts(req) {
        db::feed_guid_for_source_url(&conn, &req.source_url)?
    } else {
        None
    };

    let Some(feed_guid) = feed_guid else {
        // Most gone reports name a URL that the index never held: a gossip
        // crawler reports each 404 of a podcast feed. That is the normal case,
        // so it logs at debug.
        tracing::debug!(
            canonical_url = req.canonical_url.as_str(),
            source_url = req.source_url.as_str(),
            http_status = req.http_status,
            reason = "source_gone_ignored",
            "ADR 0067: gone report ignored"
        );
        return Ok(source_gone_response("source_gone_ignored", vec![], vec![]));
    };

    let now = db::unix_now();
    let existing = db::get_source_gone_answer(&conn, &feed_guid)?;
    let retire = existing.as_ref().is_some_and(|row| {
        row.kind == "gone" && now - row.first_gone_at >= SOURCE_ANSWER_RETIRE_AFTER_SECS
    });

    if retire {
        let retirement_events =
            retire_without_block(&mut conn, state, &feed_guid, now, "source_gone")?;
        let event_ids: Vec<String> = retirement_events
            .iter()
            .map(|ev| ev.event_id.clone())
            .collect();
        tracing::info!(
            feed_guid = feed_guid.as_str(),
            source_url = req.source_url.as_str(),
            http_status = req.http_status,
            reason = "source_gone",
            "ADR 0067 section 3: gone source retired the record"
        );
        return Ok(source_gone_response(
            "source_gone",
            event_ids,
            retirement_events,
        ));
    }

    db::record_source_gone_answer(&conn, &feed_guid, &req.source_url, now, req.http_status)?;
    tracing::info!(
        feed_guid = feed_guid.as_str(),
        source_url = req.source_url.as_str(),
        http_status = req.http_status,
        reason = "source_gone_observed",
        "ADR 0067 section 2: gone source answer recorded"
    );
    Ok(source_gone_response("source_gone_observed", vec![], vec![]))
}

/// Handles a successful fetch whose body the parser refused (ADR 0121 §2).
fn handle_source_not_a_feed_report(
    state: &AppState,
    req: &ingest::IngestFeedRequest,
) -> Result<IngestBlockingOutput, ApiError> {
    let mut conn = state.db.writer().lock().map_err(|_poison| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: "database mutex poisoned".into(),
        www_authenticate: None,
    })?;

    if let Some(block) =
        db::find_feed_block(&conn, None, &[&req.source_url, &req.canonical_url], None)?
    {
        tracing::info!(
            source_url = req.source_url.as_str(),
            block_id = block.block_id.as_str(),
            "ADR 0053 section 1: parser refusal report rejected, feed is blocked"
        );
        return Ok(source_gone_response("blocked", vec![], vec![]));
    }

    let Some(feed_guid) = db::feed_guid_for_source_url(&conn, &req.source_url)? else {
        tracing::debug!(
            source_url = req.source_url.as_str(),
            http_status = req.http_status,
            reason = "source_not_a_feed_ignored",
            "ADR 0121: parser refusal report ignored"
        );
        return Ok(source_gone_response(
            "source_not_a_feed_ignored",
            vec![],
            vec![],
        ));
    };

    let now = db::unix_now();
    let existing = db::get_source_gone_answer(&conn, &feed_guid)?;
    if existing.as_ref().is_some_and(|row| {
        row.kind == "refused" && now - row.first_gone_at >= SOURCE_ANSWER_RETIRE_AFTER_SECS
    }) {
        let events = retire_without_block(&mut conn, state, &feed_guid, now, "source_not_a_feed")?;
        let ids = events.iter().map(|event| event.event_id.clone()).collect();
        tracing::info!(
            feed_guid,
            source_url = req.source_url.as_str(),
            http_status = req.http_status,
            parse_error = req.parse_error.as_deref().unwrap_or_default(),
            reason = "source_not_a_feed",
            "ADR 0121: feed retired after parser refusal"
        );
        return Ok(source_gone_response("source_not_a_feed", ids, events));
    }

    db::record_source_refusal(&conn, &feed_guid, &req.source_url, now)?;
    let mut output = source_gone_response("source_not_a_feed", vec![], vec![]);
    output.0.retire_pending = Some(true);
    tracing::info!(
        feed_guid,
        source_url = req.source_url.as_str(),
        http_status = req.http_status,
        parse_error = req.parse_error.as_deref().unwrap_or_default(),
        reason = "source_not_a_feed",
        "ADR 0121: parser refusal report counted"
    );
    Ok(output)
}

/// Builds the unaccepted [`IngestBlockingOutput`] a gone-report outcome
/// answers with: `reason`, the event IDs of `fanout_events`, and
/// `fanout_events` itself for the caller to fan out.
fn source_gone_response(
    reason: &str,
    event_ids: Vec<String>,
    fanout_events: Vec<event::Event>,
) -> IngestBlockingOutput {
    (
        ingest::IngestResponse {
            accepted: false,
            no_change: false,
            reason: Some(reason.to_string()),
            events_emitted: event_ids,
            warnings: vec![],
            retire_pending: None,
            source_url: None,
        },
        fanout_events,
        vec![],
    )
}

/// Records an eligible refusal of a held source URL (ADR 0110 section 10).
fn handle_counted_source_refusal(
    state: &AppState,
    req: &ingest::IngestFeedRequest,
    output: IngestBlockingOutput,
) -> Result<IngestBlockingOutput, ApiError> {
    let (mut response, mut events, sse_frames) = output;
    let Some(feed_data) = req.feed_data.as_ref() else {
        return Ok((response, events, sse_frames));
    };
    let mut conn = state.db.writer().lock().map_err(|_poison| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: "database mutex poisoned".into(),
        www_authenticate: None,
    })?;
    let Some(feed_guid) = db::feed_guid_for_source_url(&conn, &req.source_url)? else {
        return Ok((response, events, sse_frames));
    };
    let now = db::unix_now();
    let existing = db::get_source_gone_answer(&conn, &feed_guid)?;
    let retire = existing.as_ref().is_some_and(|row| {
        row.kind == "refused" && now - row.first_gone_at >= SOURCE_ANSWER_RETIRE_AFTER_SECS
    });

    if retire {
        events = retire_without_block(&mut conn, state, &feed_guid, now, "source_refused")?;
        // The retire is done, so no record waits for it (ADR 0110 section 10.5).
        response.events_emitted = events.iter().map(|event| event.event_id.clone()).collect();
        tracing::info!(
            feed_guid,
            source_url = req.source_url.as_str(),
            refused_guid = feed_data.feed_guid.as_str(),
            reason = "source_refused",
            "ADR 0110 section 10.4: stale copy retired after a counted refusal"
        );
        return Ok((response, events, sse_frames));
    }

    db::record_source_refusal(&conn, &feed_guid, &req.source_url, now)?;
    response.retire_pending = Some(true);
    Ok((response, events, sse_frames))
}

/// The destination and the name of the ADR 0052 trigger that moved a record
/// (task 006). `trigger` is one of `"self link"`, `"new-feed-url"` or
/// `"permanent redirect"`, and appears verbatim in the move warning and log:
/// `moved from <old> to <new> (ADR 0052 <trigger>)`.
struct MoveTarget {
    new_feed_url: String,
    trigger: &'static str,
    /// For a return to a left URL (ADR 0083 section 5): the new count of
    /// returns and the time of the return. `None` for each other move.
    return_values: Option<(i64, i64)>,
}

/// The answer of [`move_target`].
enum MoveDecision {
    /// No trigger matches. The submission is not a move.
    NoTrigger,
    /// A trigger matches, and the record moves.
    Move(MoveTarget),
    /// A mirror trigger matches, but ADR 0083 section 2 refuses the return.
    /// `target_url` is the URL of the refused move.
    Refused { target_url: String },
    /// A permanent redirect names a left URL during a wait (ADR 0083 section
    /// 6). The caller applies the body as an update and keeps the source URL.
    /// `target_url` is the URL of the redirect.
    WaitingRedirect { target_url: String },
}

impl MoveDecision {
    /// `true` when the record moves.
    const fn is_move(&self) -> bool {
        matches!(self, Self::Move(_))
    }
}

/// ADR 0052 sections 1 and 2, task 006, and ADR 0083 sections 2, 5 and 6: the
/// one test for a source-triggered move.
///
/// A submission moves the record on the first of these that matches:
///
/// - `classify_submission` gives `Mirror`, and `source_url` or
///   `canonical_url` equals the record's declared `itunes:new-feed-url`:
///   trigger `new-feed-url`.
/// - `classify_submission` gives `Mirror`, and one of them equals the
///   record's declared self link: trigger `self link`.
/// - `classify_submission` gives `Update` or `GuidChange`, and
///   [`redirect_move`] matches for the record at `source_url`: trigger
///   `permanent redirect`, target `canonical_url` (ADR 0106 §6).
///
/// For a mirror submission, ADR 0083 section 2 then decides. A move to a
/// URL that is not a left URL goes on. A move to a left URL is a return. A
/// return goes on only when the trigger is `new-feed-url`, the tag of `body`
/// names the URL of the return, the declared tag is not the arrival tag, and no cooldown is
/// active. Otherwise the answer is [`MoveDecision::Refused`]. A permanent
/// redirect to a left URL uses only the cooldown (ADR 0083 section 6), and
/// gives [`MoveDecision::WaitingRedirect`] during a wait. Each comparison is
/// exact string equality.
///
/// A submission with no trigger gives [`MoveDecision::NoTrigger`], never a
/// refusal.
///
/// Both the read phase and the write phase of `handle_ingest_feed` call this
/// function, so the two phases use one rule and cannot disagree.
///
/// # Errors
///
/// Returns [`ApiError`] if a database read fails.
fn move_target(
    conn: &rusqlite::Connection,
    feed_guid: &str,
    source_url: &str,
    canonical_url: &str,
    redirects: &[ingest::RedirectHop],
    body: &ingest::IngestFeedData,
) -> Result<MoveDecision, ApiError> {
    let is_own = |url: &str| url == source_url || url == canonical_url;
    match db::classify_submission(conn, feed_guid, source_url, canonical_url)? {
        db::SubmissionClass::Mirror { .. } => {
            let target = if let Some(new_feed_url) =
                db::get_declared_new_feed_url(conn, feed_guid)?.filter(|declared| is_own(declared))
            {
                MoveTarget {
                    new_feed_url,
                    trigger: "new-feed-url",
                    return_values: None,
                }
            } else if let Some(new_feed_url) =
                db::get_declared_self_url(conn, feed_guid)?.filter(|declared| is_own(declared))
            {
                MoveTarget {
                    new_feed_url,
                    trigger: "self link",
                    return_values: None,
                }
            } else {
                return Ok(MoveDecision::NoTrigger);
            };

            // ADR 0083 section 2: a move to a URL that is not a left URL
            // goes on.
            let left_urls = db::get_left_urls(conn, feed_guid)?;
            if !left_urls.contains(&target.new_feed_url) {
                return Ok(MoveDecision::Move(target));
            }
            // A return needs a tag at each end, a tag that is not the
            // arrival tag, and no cooldown.
            let state = db::get_move_state(conn, feed_guid)?;
            let now = db::unix_now();
            let tag_at_new_url = body.new_feed_url.as_deref() == Some(target.new_feed_url.as_str());
            let declared_is_arrival = state.arrival_tag.as_deref() == Some(&target.new_feed_url);
            let waiting = db::return_cooldown_end(
                state.return_count,
                state.last_return_at,
                now,
                db::return_cooldown(),
            )
            .is_some_and(|end| end > now);
            if target.trigger == "new-feed-url"
                && tag_at_new_url
                && !declared_is_arrival
                && !waiting
            {
                return Ok(MoveDecision::Move(MoveTarget {
                    return_values: Some(next_return_values(&state, now)),
                    ..target
                }));
            }
            Ok(MoveDecision::Refused {
                target_url: target.new_feed_url,
            })
        }
        db::SubmissionClass::Update => {
            redirect_move(conn, feed_guid, source_url, canonical_url, redirects)
        }
        // ADR 0106 §6: the permanent redirect rule applies to the record
        // whose GUID changes.
        db::SubmissionClass::GuidChange { held_guid } => {
            redirect_move(conn, &held_guid, source_url, canonical_url, redirects)
        }
        db::SubmissionClass::RecordConflict | db::SubmissionClass::NewFeed => {
            Ok(MoveDecision::NoTrigger)
        }
    }
}

/// ADR 0052 section 1 and ADR 0083 section 6: the permanent redirect trigger
/// for the record `record_guid`.
///
/// `source_url` must be the stored source URL of the record, `redirects` is
/// not empty, every hop is `301` or `308`, and `canonical_url` is not the
/// stored source URL. Then the target is `canonical_url`. A redirect to a
/// left URL uses only the cooldown, and gives
/// [`MoveDecision::WaitingRedirect`] during a wait.
///
/// # Errors
///
/// Returns [`ApiError`] if a database read fails.
fn redirect_move(
    conn: &rusqlite::Connection,
    record_guid: &str,
    source_url: &str,
    canonical_url: &str,
    redirects: &[ingest::RedirectHop],
) -> Result<MoveDecision, ApiError> {
    let Some(stored_source_url) = db::get_feed(conn, record_guid)?.map(|feed| feed.feed_url) else {
        return Ok(MoveDecision::NoTrigger);
    };
    if source_url != stored_source_url
        || redirects.is_empty()
        || canonical_url == stored_source_url
        || !redirects
            .iter()
            .all(|hop| hop.status == 301 || hop.status == 308)
    {
        return Ok(MoveDecision::NoTrigger);
    }
    let mut target = MoveTarget {
        new_feed_url: canonical_url.to_string(),
        trigger: "permanent redirect",
        return_values: None,
    };
    // ADR 0083 section 6: a redirect to a left URL is a return, and
    // it uses only the cooldown.
    let left_urls = db::get_left_urls(conn, record_guid)?;
    if left_urls.iter().any(|left| left == canonical_url) {
        let state = db::get_move_state(conn, record_guid)?;
        let now = db::unix_now();
        if db::return_cooldown_end(
            state.return_count,
            state.last_return_at,
            now,
            db::return_cooldown(),
        )
        .is_some_and(|end| end > now)
        {
            return Ok(MoveDecision::WaitingRedirect {
                target_url: target.new_feed_url,
            });
        }
        target.return_values = Some(next_return_values(&state, now));
    }
    Ok(MoveDecision::Move(target))
}

/// Turns the move decision of an update or a GUID change into the move to
/// write, and adds the warning of the decision (ADR 0052 section 2, ADR 0083
/// sections 6 and 7, ADR 0106 §6). `record_guid` is the stored GUID of the
/// record, for the log.
fn redirect_move_write(
    decision: MoveDecision,
    record_guid: &str,
    source_url: &str,
    warnings: &mut Vec<String>,
) -> Option<MoveTarget> {
    match decision {
        MoveDecision::Move(target) => {
            warnings.push(crate::problems::moved(
                source_url,
                &target.new_feed_url,
                target.trigger,
            ));
            Some(target)
        }
        MoveDecision::WaitingRedirect { target_url } => {
            tracing::warn!(
                feed_guid = record_guid,
                target_url = target_url.as_str(),
                "ADR 0083 section 6: a redirect to a left URL waits for the cooldown"
            );
            warnings.push(crate::problems::refused_move_warning(&target_url));
            None
        }
        MoveDecision::NoTrigger | MoveDecision::Refused { .. } => None,
    }
}

/// ADR 0053 section 3: an older copy does not replace a newer copy.
///
/// `stored_guid` is the GUID of the stored record: the declared GUID for an
/// update, and the stored GUID for a GUID change (ADR 0106 §2 step 4). The
/// rule applies only when the stored record and the submission both carry
/// `last_build_date`. It does not read `force_reingest`. Gives the
/// `stale_submission` answer, or `None` when the rule does not refuse.
///
/// # Errors
///
/// Returns [`ApiError`] if a database read fails.
fn stale_submission_refusal(
    conn: &rusqlite::Connection,
    stored_guid: &str,
    feed_data: &ingest::IngestFeedData,
    canonical_url: &str,
) -> Result<Option<ingest::IngestResponse>, ApiError> {
    let stored_last_build_date =
        db::get_feed(conn, stored_guid)?.and_then(|stored_feed| stored_feed.last_build_date);
    let (Some(stored_last_build_date), Some(submitted_last_build_date)) =
        (stored_last_build_date, feed_data.last_build_date)
    else {
        return Ok(None);
    };
    if submitted_last_build_date >= stored_last_build_date {
        return Ok(None);
    }
    tracing::info!(
        feed_guid = feed_data.feed_guid.as_str(),
        stored_guid,
        canonical_url,
        stored_last_build_date,
        submitted_last_build_date,
        "ADR 0053 section 3: ingest rejected, submission is stale"
    );
    Ok(Some(ingest::IngestResponse {
        accepted: false,
        no_change: false,
        reason: Some("stale_submission".to_string()),
        events_emitted: vec![],
        warnings: vec![],
        retire_pending: None,
        source_url: None,
    }))
}

/// ADR 0079 section 2 and ADR 0106 §8 step 4: an active hold on `feed_guid`
/// admits the GUID only from the held URL.
///
/// Gives the `retired_source_conflict` answer, or `None` when no active hold
/// refuses the submission. A released hold has `released_at` set (ADR 0079
/// section 3) and refuses nothing. The comparison is exact string equality
/// (ADR 0051 section 1). The ingest transaction deletes the hold row on
/// admission. `case` names the case of ADR 0051 section 2, for the log.
///
/// # Errors
///
/// Returns [`ApiError`] if a database read fails.
fn retired_source_refusal(
    conn: &rusqlite::Connection,
    feed_guid: &str,
    source_url: &str,
    canonical_url: &str,
    case: &'static str,
) -> Result<Option<ingest::IngestResponse>, ApiError> {
    let Some(hold) = db::get_retired_source_hold(conn, feed_guid)? else {
        return Ok(None);
    };
    if hold.released_at.is_some()
        || hold.source_url == source_url
        || hold.source_url == canonical_url
    {
        return Ok(None);
    }
    tracing::warn!(
        feed_guid,
        held_url = hold.source_url.as_str(),
        source_url,
        canonical_url,
        case,
        "ADR 0079 section 2: retired GUID submitted from a URL that is not the held URL"
    );
    Ok(Some(ingest::IngestResponse {
        accepted: false,
        no_change: false,
        reason: Some("retired_source_conflict".to_string()),
        events_emitted: vec![],
        warnings: vec![],
        retire_pending: None,
        source_url: None,
    }))
}

/// ADR 0057 section 3 and ADR 0106 §8 step 5: a body that blocks this index
/// retires the record `record_guid` under its stored GUID.
///
/// The answer is `accepted: false`, `reason: "source_blocked"`, with the
/// events of the retirement. `case` names the case of ADR 0051 section 2,
/// for the log.
///
/// # Errors
///
/// Returns [`ApiError`] if the retirement fails.
fn retire_for_source_block(
    conn: &mut rusqlite::Connection,
    record_guid: &str,
    canonical_url: &str,
    signer: &crate::signing::NodeSigner,
    warnings: &[String],
    case: &'static str,
) -> Result<IngestBlockingOutput, ApiError> {
    tracing::info!(
        feed_guid = record_guid,
        canonical_url,
        case,
        "ADR 0057 section 3: feed is blocked by source"
    );
    let now = db::unix_now();
    let event_id = uuid::Uuid::new_v4().to_string();
    let payload = crate::event::FeedRetiredPayload {
        feed_guid: record_guid.to_string(),
        reason: Some("podcast_block".to_string()),
    };
    let payload_json = serde_json::to_string(&payload).map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("payload json serialization: {e}"),
        www_authenticate: None,
    })?;
    let retirement_events = db::delete_feed_with_event(
        conn,
        record_guid,
        &event_id,
        &payload_json,
        record_guid,
        signer,
        now,
        warnings,
        &[],
    )?;
    let event_ids: Vec<String> = retirement_events
        .iter()
        .map(|ev| ev.event_id.clone())
        .collect();
    Ok((
        ingest::IngestResponse {
            accepted: false,
            no_change: false,
            reason: Some("source_blocked".to_string()),
            events_emitted: event_ids,
            warnings: vec![],
            retire_pending: None,
            source_url: None,
        },
        retirement_events,
        vec![],
    ))
}

/// The count and the time that a return stores: the count that counts at
/// `now`, plus one (ADR 0083 section 5).
fn next_return_values(state: &db::MoveState, now: i64) -> (i64, i64) {
    let effective = db::effective_return_count(
        state.return_count,
        state.last_return_at,
        now,
        db::return_cooldown(),
    );
    (effective.saturating_add(1), now)
}

/// `true` when `value` is present and its scheme is not `http` or `https`.
/// `None` gives `false`: an absent field is not a policy violation.
fn is_non_web(value: Option<&str>) -> bool {
    value.is_some() && model::web_url_or_none(value).is_none()
}

/// `true` when `value` parses as an absolute URI and its scheme is not
/// `http` or `https`. ADR 0064 section 4: a `live_value_uri` that names no
/// scheme is an identifier, not a URL, so it gives `false`.
fn is_non_web_scheme(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        url::Url::parse(v).is_ok_and(|parsed| !matches!(parsed.scheme(), "http" | "https"))
    })
}

/// ADR 0054 section 4: the warnings for the URL fields of one ingest
/// submission.
///
/// One warning per field name, not per value, so ten bad enclosures still
/// give one `"non-web URL in enclosure_url"` warning. `links[].url`,
/// `tracks[].alternate_enclosures[].url` and `tracks[].transcripts[].url`
/// share the Rust field name `url`, so a non-web value in any of them gives
/// the same warning. `feed_data.persons[].href` and `tracks[].persons[].href`
/// share `href`; the `img` field of the same claims shares `img`.
///
/// `SourcePlatformClaimResponse.url` (also sanitized on read) is not a
/// distinct ingest field: the node derives it from `feed_data.links[].url`
/// and from `canonical_url`, the record's own fetch address, so a non-web
/// value in it is already covered by the `url` warning here, or cannot
/// occur (`canonical_url` is validated as a fetch target before it reaches
/// this handler).
///
/// ADR 0064 section 4: a live item adds two more fields. `content_link`
/// follows the same web-URL rule as the fields above. `live_value_uri` is
/// checked only when it has a scheme; an identifier-only value gives no
/// warning.
fn non_web_url_warnings(
    feed_data: &ingest::IngestFeedData,
    tracks: &[ingest::IngestTrackData],
    live_items: &[&ingest::IngestLiveItemData],
) -> Vec<String> {
    let mut bad_image_url = is_non_web(feed_data.image_url.as_deref());
    let mut bad_enclosure_url = false;
    let mut bad_url = feed_data
        .links
        .iter()
        .any(|link| is_non_web(Some(link.url.as_str())));
    let mut bad_remote_feed_url = feed_data
        .remote_items
        .iter()
        .any(|item| is_non_web(item.remote_feed_url.as_deref()));
    let mut bad_href = feed_data
        .persons
        .iter()
        .any(|person| is_non_web(person.href.as_deref()));
    let mut bad_img = feed_data
        .persons
        .iter()
        .any(|person| is_non_web(person.img.as_deref()));

    for track in tracks {
        bad_image_url |= is_non_web(track.image_url.as_deref());
        bad_enclosure_url |= is_non_web(track.enclosure_url.as_deref());
        bad_url |= track
            .links
            .iter()
            .any(|link| is_non_web(Some(link.url.as_str())));
        bad_url |= track
            .alternate_enclosures
            .iter()
            .any(|alt| is_non_web(Some(alt.url.as_str())));
        bad_url |= track
            .transcripts
            .iter()
            .any(|t| is_non_web(Some(t.url.as_str())));
        bad_remote_feed_url |= track
            .remote_items
            .iter()
            .any(|item| is_non_web(item.remote_feed_url.as_deref()));
        bad_href |= track
            .persons
            .iter()
            .any(|person| is_non_web(person.href.as_deref()));
        bad_img |= track
            .persons
            .iter()
            .any(|person| is_non_web(person.img.as_deref()));
    }

    let bad_content_link = live_items
        .iter()
        .any(|item| is_non_web(item.content_link.as_deref()));
    let bad_live_value_uri = live_items
        .iter()
        .any(|item| is_non_web_scheme(item.live_value_uri.as_deref()));

    let mut warnings = Vec::new();
    if bad_image_url {
        warnings.push(crate::problems::non_web_url("image_url"));
    }
    if bad_enclosure_url {
        warnings.push(crate::problems::non_web_url("enclosure_url"));
    }
    if bad_url {
        warnings.push(crate::problems::non_web_url("url"));
    }
    if bad_remote_feed_url {
        warnings.push(crate::problems::non_web_url("remote_feed_url"));
    }
    if bad_href {
        warnings.push(crate::problems::non_web_url("href"));
    }
    if bad_img {
        warnings.push(crate::problems::non_web_url("img"));
    }
    if bad_content_link {
        warnings.push(crate::problems::non_web_url("content_link"));
    }
    if bad_live_value_uri {
        warnings.push(crate::problems::non_web_url("live_value_uri"));
    }
    warnings
}

#[expect(
    clippy::too_many_lines,
    reason = "single ingest flow — splitting would obscure the sequential validation steps"
)]
#[expect(
    clippy::needless_collect,
    reason = "events_for_fanout snapshot is required because event_rows is consumed by ingest_transaction"
)]
async fn handle_ingest_feed(
    State(state): State<Arc<AppState>>,
    // ADR 0052 sections 1 and 2, task 006: `mut` lets the read phase set
    // `force_reingest` on a move, before the verifier chain runs.
    body: Bytes,
) -> Result<Json<ingest::IngestResponse>, ApiError> {
    let body_len = body.len();
    // ADR 0110 section 4.5: the handler needs the body size for the limit of
    // the group. `Json::from_bytes` keeps the rejection status of the `Json`
    // extractor (400 for bad syntax, 422 for a bad shape).
    let Json(mut req) =
        Json::<ingest::IngestFeedRequest>::from_bytes(&body).map_err(|rejection| ApiError {
            status: rejection.status(),
            message: rejection.body_text(),
            www_authenticate: None,
        })?;
    let started_at = Instant::now();
    let log_canonical_url = req.canonical_url.clone();
    let log_source_url = req.source_url.clone();
    let log_http_status = req.http_status;
    let log_feed_guid = req
        .feed_data
        .as_ref()
        .map_or_else(String::new, |feed_data| feed_data.feed_guid.clone());
    let log_raw_medium = req
        .feed_data
        .as_ref()
        .and_then(|feed_data| feed_data.raw_medium.clone())
        .unwrap_or_default();
    let state2 = Arc::clone(&state);
    // Mutex safety compliant — 2026-03-12
    let result = tokio::task::spawn_blocking(move || -> Result<IngestBlockingOutput, ApiError> {
        // ADR 0051 section 4: the node checks the crawl token before any
        // database read, before the verifier chain, and before the
        // content-hash shortcut. No VERIFIER_CHAIN value can add, remove or
        // reorder this check.
        if let Err(e) = state2.chain.authenticate(&req) {
            return Ok((
                ingest::IngestResponse {
                    accepted: false,
                    no_change: false,
                    reason: Some(e.0),
                    events_emitted: vec![],
                    warnings: vec![],
                    retire_pending: None,
                    source_url: None,
                },
                vec![],
                vec![],
            ));
        }

        // ADR 0067 section 2: a gone-source report carries no `feed_data`,
        // so no verifier has a body to check. Handle it here, after the
        // crawl-token check and before the verifier chain. Each other
        // request, including one with no `feed_data` and another status,
        // keeps its present behavior below.
        if req.feed_data.is_none()
            && req.parse_error.is_some()
            && (200..=299).contains(&req.http_status)
        {
            return handle_source_not_a_feed_report(&state2, &req);
        }
        if req.feed_data.is_none() && matches!(req.http_status, 404 | 410) {
            return handle_source_gone_report(&state2, &req);
        }

        // Issue-VERIFY-READER — 2026-03-16
        // Phase 1: verify against a READ-ONLY connection (reader pool).
        // This avoids holding the writer mutex during verification, so
        // non-trivial verifiers never block the global write path.
        let read_outcome = 'read_phase: {
            let reader = state2.db.reader().map_err(|e| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("reader pool error: {e}"),
                www_authenticate: None,
            })?;

            // ADR 0053 section 1: a block on the declared GUID, on either
            // URL or on a redirect hop rejects the submission, after the
            // crawl-token check and before the verifier chain runs.
            let block_guid = req.feed_data.as_ref().map(|fd| fd.feed_guid.as_str());
            let medium = req.feed_data.as_ref().map(|feed_data| {
                stophammer_parser::medium_group::classify(feed_data.raw_medium.as_deref())
            });
            let mut block_urls = Vec::with_capacity(2 + req.redirects.len());
            block_urls.extend([req.source_url.as_str(), req.canonical_url.as_str()]);
            block_urls.extend(req.redirects.iter().map(|hop| hop.url.as_str()));
            if let Some(block) = db::find_feed_block(&reader, block_guid, &block_urls, medium)? {
                if let Some(group) = block.allowed_group.as_deref() {
                    tracing::info!(
                        block_id = block.block_id.as_str(),
                        group,
                        feed_guid = block_guid.unwrap_or(""),
                        "ADR 0113: ingest refused because its medium is outside the block group"
                    );
                    break 'read_phase ReadPhaseOutcome::CountedRefusal((
                        ingest::IngestResponse {
                            accepted: false,
                            no_change: false,
                            reason: Some("blocked".to_string()),
                            events_emitted: vec![],
                            warnings: vec![],
                            retire_pending: None,
                            source_url: None,
                        },
                        vec![],
                        vec![],
                    ));
                }
                tracing::info!(
                    feed_guid = block_guid.unwrap_or(""),
                    canonical_url = req.canonical_url.as_str(),
                    block_id = block.block_id.as_str(),
                    group = "",
                    kind = block.kind.as_str(),
                    "ADR 0113: ingest rejected by a block with no group"
                );
                return Ok((
                    ingest::IngestResponse {
                        accepted: false,
                        no_change: false,
                        reason: Some("blocked".to_string()),
                        events_emitted: vec![],
                        warnings: vec![],
                        retire_pending: None,
                        source_url: None,
                    },
                    vec![],
                    vec![],
                ));
            }

            // ADR 0110 sections 1.3, 1.4 and 4.1: refuse feeds with no held group.
            if let Some(feed_data) = req.feed_data.as_ref() {
                match stophammer_parser::medium_group::classify(feed_data.raw_medium.as_deref()) {
                    stophammer_parser::medium_group::MediumClass::Absent => {
                        break 'read_phase ReadPhaseOutcome::CountedRefusal(refused_medium_group(
                                "[medium_group] ADR 0110 §1.4: add podcast:medium to the feed.",
                            ));
                    }
                    stophammer_parser::medium_group::MediumClass::NoGroup => {
                        break 'read_phase ReadPhaseOutcome::CountedRefusal(refused_medium_group(&format!(
                                "[medium_group] ADR 0110 §1.3: medium '{}' has no group.",
                                feed_data.raw_medium.as_deref().unwrap_or_default()
                            )));
                    }
                    stophammer_parser::medium_group::MediumClass::Group(group) => {
                        if !state2.groups.holds(group) {
                            break 'read_phase ReadPhaseOutcome::CountedRefusal(refused_medium_group(&format!(
                                    "[medium_group] ADR 0110 §4.1: this node does not hold group '{}'.",
                                    group.name()
                                )));
                        }
                        let max_body_bytes = node_mediums::ingest_limits(group).body_bytes;
                        if body_len > max_body_bytes {
                            return Err(ApiError {
                                status: StatusCode::PAYLOAD_TOO_LARGE,
                                message: format!("ingest body exceeds {max_body_bytes} bytes"),
                                www_authenticate: None,
                            });
                        }
                        if state2.groups.needs_admission_list(group)
                            && !db::medium_admission_allows(
                                &reader,
                                group.name(),
                                &feed_data.feed_guid,
                                &req.source_url,
                            )?
                        {
                            break 'read_phase ReadPhaseOutcome::CountedRefusal(refused_medium_group(&format!(
                                    "[medium_group] ADR 0110 §3.3: the feed URL is not on the admission list of group '{}'.",
                                    group.name()
                                )));
                        }
                    }
                    stophammer_parser::medium_group::MediumClass::Publisher | stophammer_parser::medium_group::MediumClass::Person => {}
                }
            }

            // ADR 0110 sections 7.2 and 7.2a: a publisher feed has no group.
            // A held music feed must name it, and it has its own limits.
            if let Some(feed_data) = req.feed_data.as_ref().filter(|feed_data| {
                stophammer_parser::medium_group::classify(feed_data.raw_medium.as_deref())
                    == stophammer_parser::medium_group::MediumClass::Publisher
            }) {
                if !db::music_feed_names_publisher(&reader, &feed_data.feed_guid, &req.source_url)?
                {
                    break 'read_phase ReadPhaseOutcome::CountedRefusal(
                        refused_publisher("publisher_not_named"),
                    );
                }
                if body_len > PUBLISHER_MAX_BODY_BYTES {
                    return Err(ApiError {
                        status: StatusCode::PAYLOAD_TOO_LARGE,
                        message: format!(
                            "[publisher] ingest body exceeds {PUBLISHER_MAX_BODY_BYTES} bytes"
                        ),
                        www_authenticate: None,
                    });
                }
                if feed_data.remote_items.len() > PUBLISHER_MAX_REMOTE_ITEMS {
                    return Err(ApiError {
                        status: StatusCode::BAD_REQUEST,
                        message: format!(
                            "[publisher] feed contains more than {PUBLISHER_MAX_REMOTE_ITEMS} remote items"
                        ),
                        www_authenticate: None,
                    });
                }
            }

            if let Some(feed_data) = req.feed_data.as_ref().filter(|data| medium::is_person(data.raw_medium.as_deref())) {
                if !db::person_feed_is_named(&reader, &feed_data.feed_guid, &req.source_url, &state2.groups.held_groups())? {
                    break 'read_phase ReadPhaseOutcome::CountedRefusal(refused_medium_group("[person] person_not_named"));
                }
                if body_len > PUBLISHER_MAX_BODY_BYTES {
                    return Err(ApiError { status: StatusCode::PAYLOAD_TOO_LARGE, message: format!("[person] ingest body exceeds {PUBLISHER_MAX_BODY_BYTES} bytes"), www_authenticate: None });
                }
            }

            // ADR 0052 sections 1 and 2, task 006: a move must not stop at
            // `no_change`. Check the move here, before the chain runs, and
            // force the chain to re-ingest when it is one. The other
            // verifiers still run.
            if let Some(feed_data) = req.feed_data.as_ref()
                && move_target(
                    &reader,
                    &feed_data.feed_guid,
                    &req.source_url,
                    &req.canonical_url,
                    &req.redirects,
                    feed_data,
                )?
                .is_move()
            {
                req.force_reingest = true;
            }
            // ADR 0106 §8: for a GUID change, steps 4 and 5 come before the
            // verifier chain (step 6). An active hold on the new GUID refuses
            // here. A body that blocks this index skips the chain, so that
            // the write phase retires the record whatever the verifiers
            // give. The write phase does the two checks again under the
            // writer lock.
            //
            // ADR 0057 §3: an Update case with a body that blocks this index
            // retires the record. That body also skips the chain, so that a
            // verifier cannot refuse it first. Example: `medium_music`
            // refuses a publisher feed with no music `remoteItem`. Operator
            // choice 2026-11-26 in ADR 0057 task 003.
            let mut blocking_body_skips_chain = false;
            if let Some(feed_data) = req.feed_data.as_ref() {
                match db::classify_submission(
                    &reader,
                    &feed_data.feed_guid,
                    &req.source_url,
                    &req.canonical_url,
                )? {
                    db::SubmissionClass::GuidChange { .. } => {
                        req.force_reingest = true;
                        if let Some(refusal) = retired_source_refusal(
                            &reader,
                            &feed_data.feed_guid,
                            &req.source_url,
                            &req.canonical_url,
                            "GuidChange",
                        )? {
                            return Ok((refusal, vec![], vec![]));
                        }
                        blocking_body_skips_chain =
                            ingest::source_blocks_this_index(&feed_data.blocks);
                    }
                    db::SubmissionClass::Update => {
                        blocking_body_skips_chain =
                            ingest::source_blocks_this_index(&feed_data.blocks);
                    }
                    db::SubmissionClass::RecordConflict
                    | db::SubmissionClass::Mirror { .. }
                    | db::SubmissionClass::NewFeed => {}
                }
            }

            // 1. Get existing feed (read-only)
            let existing = db::get_existing_feed(&reader, &req.canonical_url)?;

            // 2. Build verify context and run chain against reader
            let ctx = verify::IngestContext {
                request: &req,
                db: &reader, // Issue-VERIFY-READER — ReadConn derefs to Connection
                existing: existing.as_ref(),
            };

            if blocking_body_skips_chain {
                ReadPhaseOutcome::Verified(vec![])
            } else {
                let chain = match req.feed_data.as_ref().map(|data| {
                    stophammer_parser::medium_group::classify(data.raw_medium.as_deref())
                }) {
                    Some(stophammer_parser::medium_group::MediumClass::Group(group)) => state2
                        .groups
                        .chain(group, &state2.chain)
                        .unwrap_or_else(|| Arc::clone(&state2.chain)),
                    Some(stophammer_parser::medium_group::MediumClass::Publisher | stophammer_parser::medium_group::MediumClass::Person) => {
                        state2.groups.publisher_chain()
                    }
                    _ => Arc::clone(&state2.chain),
                };
                match chain.run(&ctx) {
                    Err(ref e) if is_no_change_reason(&e.0) => ReadPhaseOutcome::NoChange,
                    Err(e) => ReadPhaseOutcome::Rejected(e.0),
                    Ok(w) => ReadPhaseOutcome::Verified(w),
                }
            }
        };
        // reader is dropped here — writer lock is never contested by verification

        let mut warnings = match read_outcome {
            ReadPhaseOutcome::CountedRefusal(output) => {
                return handle_counted_source_refusal(&state2, &req, output);
            }
            ReadPhaseOutcome::Rejected(reason) => {
                return handle_counted_source_refusal(
                    &state2,
                    &req,
                    (
                        ingest::IngestResponse {
                            accepted: false,
                            no_change: false,
                            reason: Some(reason),
                            events_emitted: vec![],
                            warnings: vec![],
                            retire_pending: None,
                            source_url: None,
                        },
                        vec![],
                        vec![],
                    ),
                );
            }
            ReadPhaseOutcome::NoChange => {
                // ADR 0049 Section 1: the feed body did not change, but the
                // URL that delivered it may still be new, or a redirect may
                // have carried a different source_url. The early return
                // above skips the writer, so this step takes it here. Skip
                // it when the crawler sent no feed body to read a
                // podcast:guid from.
                let (event_ids, fanout_events) = if let Some(feed_data) = req.feed_data.as_ref() {
                    let now = db::unix_now();
                    let mut conn = state2.db.writer().lock().map_err(|_poison| ApiError {
                        status: StatusCode::INTERNAL_SERVER_ERROR,
                        message: "database mutex poisoned".into(),
                        www_authenticate: None,
                    })?;
                    if let Some(feed_guid) = db::feed_guid_for_source_url(&conn, &req.source_url)? {
                        db::delete_source_answer(&conn, &feed_guid)?;
                    }

                    // ADR 0051 section 2: classify before recording an
                    // observation. Update, Mirror and NewFeed keep today's
                    // behavior here; a record conflict writes nothing (ADR 0106).
                    let classification = db::classify_submission(
                        &conn,
                        &feed_data.feed_guid,
                        &req.source_url,
                        &req.canonical_url,
                    )?;
                    let conflict_reason = match &classification {
                        db::SubmissionClass::RecordConflict => Some("record_conflict"),
                        db::SubmissionClass::Update
                        | db::SubmissionClass::GuidChange { .. }
                        | db::SubmissionClass::Mirror { .. }
                        | db::SubmissionClass::NewFeed => None,
                    };
                    if let Some(reason) = conflict_reason {
                        log_submission_classification(
                            &feed_data.feed_guid,
                            &req.canonical_url,
                            &req.source_url,
                            reason,
                        );
                        return Ok((
                            ingest::IngestResponse {
                                accepted: false,
                                no_change: false,
                                reason: Some(reason.to_string()),
                                events_emitted: vec![],
                                warnings: vec![],
                                retire_pending: None,
                                source_url: None,
                            },
                            vec![],
                            vec![],
                        ));
                    }

                    let url_observation_rows = record_feed_url_observations_for_ingest(
                        &mut conn,
                        req.recorded_url(),
                        &req.source_url,
                        &feed_data.feed_guid,
                        now,
                        &state2.signer,
                    )?;

                    // ADR 0058 sections 1 and 1a: a mirror body that repeats
                    // its last submission still reaches this branch, not the
                    // write phase below. It needs its own copy summary here.
                    let mut copy_rows = Vec::new();
                    if let db::SubmissionClass::Mirror { source_url } = &classification {
                        copy_rows = record_feed_copy_for_ingest(
                            &mut conn,
                            &feed_data.feed_guid,
                            req.recorded_url(),
                            feed_data,
                            now,
                            &state2.signer,
                        )?;
                        if &req.source_url != source_url && req.source_url != req.recorded_url() {
                            copy_rows.extend(record_feed_copy_for_ingest(
                                &mut conn,
                                &feed_data.feed_guid,
                                &req.source_url,
                                feed_data,
                                now,
                                &state2.signer,
                            )?);
                        }
                    }

                    let mut event_ids: Vec<String> = url_observation_rows
                        .iter()
                        .map(|signed| signed.row.event_id.clone())
                        .collect();
                    event_ids.extend(copy_rows.iter().map(|signed| signed.row.event_id.clone()));
                    let mut fanout_events = url_observation_rows
                        .into_iter()
                        .map(signed_row_to_event)
                        .collect::<Result<Vec<_>, ApiError>>()?;
                    fanout_events.extend(
                        copy_rows
                            .into_iter()
                            .map(signed_row_to_event)
                            .collect::<Result<Vec<_>, ApiError>>()?,
                    );
                    (event_ids, fanout_events)
                } else {
                    (vec![], vec![])
                };
                return Ok((
                    ingest::IngestResponse {
                        accepted: true,
                        no_change: true,
                        reason: None,
                        events_emitted: event_ids,
                        warnings: vec![],
                        retire_pending: None,
                        source_url: None,
                    },
                    fanout_events,
                    vec![],
                ));
            }
            ReadPhaseOutcome::Verified(w) => w,
        };

        // Phase 2: mutate — acquire writer lock only after verification passed.
        let mut conn = state2.db.writer().lock().map_err(|_poison| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "database mutex poisoned".into(),
            www_authenticate: None,
        })?;

        // 3. Unwrap feed_data
        let feed_data = req.feed_data.as_ref().ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "feed_data is required for successful ingest".into(),
            www_authenticate: None,
        })?;

        // ADR 0051 section 2: classify the submission before the first
        // write. Update, GuidChange and NewFeed may apply content (ADR 0106).
        // Mirror records an observation only, unless a trigger of ADR 0052
        // sections 1 and 2 turns it into a move; RecordConflict writes nothing.
        //
        // `record_move` holds `(old_feed_url, new_feed_url, trigger)` once a
        // move is under way. Its presence, not the classification above, is
        // what the rest of the handler checks from here on.
        let mut record_move: Option<(String, String, &'static str)> = None;
        // The count and the time of a return, when the move is a return
        // (ADR 0083 section 5).
        let mut move_return: Option<(i64, i64)> = None;
        let mut guid_change_write: Option<db::GuidChangeWrite> = None;
        match db::classify_submission(
            &conn,
            &feed_data.feed_guid,
            &req.source_url,
            &req.canonical_url,
        )? {
            db::SubmissionClass::Update => {
                // ADR 0053 section 3: an older copy does not replace a newer
                // copy. The rule fires only when the stored record and the
                // submission both carry `last_build_date`, and it does not
                // read `force_reingest`. A self-link move or a new-feed-url
                // move is classified as Mirror, not Update, so this arm
                // never sees one; a permanent-redirect move is classified as
                // Update and still passes through this check.
                if let Some(refusal) = stale_submission_refusal(
                    &conn,
                    &feed_data.feed_guid,
                    feed_data,
                    &req.canonical_url,
                )? {
                    return Ok((refusal, vec![], vec![]));
                }

                // ADR 0057 section 3: the node applies the block rule after the
                // classification of ADR 0051, so only the source URL decides.
                // An Update case with a matching block retires the record.
                if ingest::source_blocks_this_index(&feed_data.blocks) {
                    return retire_for_source_block(
                        &mut conn,
                        &feed_data.feed_guid,
                        &req.canonical_url,
                        &state2.signer,
            &warnings,
                        "Update",
                    );
                }

                // ADR 0052 section 2, task 006: a permanent redirect from
                // the stored source URL moves the record. `move_target` is
                // the one test for this; the read phase above calls the
                // same function, so the two places cannot disagree.
                if let Some(target) = redirect_move_write(
                    move_target(
                        &conn,
                        &feed_data.feed_guid,
                        &req.source_url,
                        &req.canonical_url,
                        &req.redirects,
                        feed_data,
                    )?,
                    &feed_data.feed_guid,
                    &req.source_url,
                    &mut warnings,
                ) {
                    move_return = target.return_values;
                    record_move =
                        Some((req.source_url.clone(), target.new_feed_url, target.trigger));
                }
            }
            db::SubmissionClass::NewFeed => {
                // ADR 0079 section 2: a held GUID is admitted only from the
                // held URL. The check runs before the ADR 0057 block rule.
                if let Some(refusal) = retired_source_refusal(
                    &conn,
                    &feed_data.feed_guid,
                    &req.source_url,
                    &req.canonical_url,
                    "NewFeed",
                )? {
                    return Ok((refusal, vec![], vec![]));
                }

                // ADR 0057 section 3: a new feed with a matching block writes
                // nothing. The answer is `accepted: false`, `reason:
                // "source_blocked"`, with an empty `events_emitted`.
                if ingest::source_blocks_this_index(&feed_data.blocks) {
                    tracing::info!(
                        feed_guid = feed_data.feed_guid.as_str(),
                        canonical_url = req.canonical_url.as_str(),
                        "ADR 0057 section 3: NewFeed case, feed is blocked by source"
                    );
                    return Ok((
                        ingest::IngestResponse {
                            accepted: false,
                            no_change: false,
                            reason: Some("source_blocked".to_string()),
                            events_emitted: vec![],
                            warnings: vec![],
                            retire_pending: None,
                            source_url: None,
                        },
                        vec![],
                        vec![],
                    ));
                }
            }
            db::SubmissionClass::Mirror { source_url } => {
                // ADR 0052 sections 1 and 2: the record moves when its
                // declared self link or its declared new-feed-url — each
                // written only by a source ingest — names exactly this
                // submission's URL. The node reads `feeds.declared_self_url`
                // and `feeds.declared_new_feed_url` for this decision, and
                // never `source_entity_links` (ADR 0052 Guards): a mirror
                // body cannot supply this evidence. `move_target` is the one
                // test for this; the read phase above calls the same
                // function, so the two places cannot disagree. ADR 0083
                // section 2 can refuse a move that a trigger started.
                let decision = move_target(
                    &conn,
                    &feed_data.feed_guid,
                    &req.source_url,
                    &req.canonical_url,
                    &req.redirects,
                    feed_data,
                )?;
                let mut refusal_warnings: Vec<String> = Vec::new();
                if let MoveDecision::Refused { target_url } = &decision {
                    tracing::warn!(
                        feed_guid = feed_data.feed_guid.as_str(),
                        target_url = target_url.as_str(),
                        "ADR 0083 section 2: a return to a left URL was refused"
                    );
                    refusal_warnings.push(crate::problems::refused_move_warning(target_url));
                }

                if let MoveDecision::Move(target) = decision {
                    warnings.push(crate::problems::moved(&source_url, &target.new_feed_url, target.trigger));
                    move_return = target.return_values;
                    record_move = Some((source_url, target.new_feed_url, target.trigger));
                    // Falls through: the rest of the handler applies the
                    // body as an update, at the new URL (step 7b).
                } else {
                    log_submission_classification(
                        &feed_data.feed_guid,
                        &req.canonical_url,
                        &req.source_url,
                        "source_conflict",
                    );
                    let now = db::unix_now();
                    let url_observation_rows = record_feed_url_observations_for_ingest(
                        &mut conn,
                        req.recorded_url(),
                        &req.source_url,
                        &feed_data.feed_guid,
                        now,
                        &state2.signer,
                    )?;

                    // ADR 0058 sections 1 and 1a: the mirror records a copy
                    // summary of itself, in the same writer lock as the URL
                    // observation above.
                    let mut copy_rows = record_feed_copy_for_ingest(
                        &mut conn,
                        &feed_data.feed_guid,
                        req.recorded_url(),
                        feed_data,
                        now,
                        &state2.signer,
                    )?;
                    if req.source_url != source_url && req.source_url != req.recorded_url() {
                        copy_rows.extend(record_feed_copy_for_ingest(
                            &mut conn,
                            &feed_data.feed_guid,
                            &req.source_url,
                            feed_data,
                            now,
                            &state2.signer,
                        )?);
                    }

                    let mut event_ids: Vec<String> = url_observation_rows
                        .iter()
                        .map(|signed| signed.row.event_id.clone())
                        .collect();
                    event_ids.extend(copy_rows.iter().map(|signed| signed.row.event_id.clone()));
                    let mut fanout_events = url_observation_rows
                        .into_iter()
                        .map(signed_row_to_event)
                        .collect::<Result<Vec<_>, ApiError>>()?;
                    fanout_events.extend(
                        copy_rows
                            .into_iter()
                            .map(signed_row_to_event)
                            .collect::<Result<Vec<_>, ApiError>>()?,
                    );
                    return Ok((
                        ingest::IngestResponse {
                            accepted: false,
                            no_change: false,
                            reason: Some("source_conflict".to_string()),
                            events_emitted: event_ids,
                            warnings: refusal_warnings,
                            retire_pending: None,
                            source_url: Some(source_url),
                        },
                        fanout_events,
                        vec![],
                    ));
                }
            }
            db::SubmissionClass::RecordConflict => {
                log_submission_classification(
                    &feed_data.feed_guid,
                    &req.canonical_url,
                    &req.source_url,
                    "record_conflict",
                );
                return Ok((
                    ingest::IngestResponse {
                        accepted: false,
                        no_change: false,
                        reason: Some("record_conflict".to_string()),
                        events_emitted: vec![],
                        warnings: vec![],
                        retire_pending: None,
                        source_url: None,
                    },
                    vec![],
                    vec![],
                ));
            }
            db::SubmissionClass::GuidChange { held_guid } => {
                // ADR 0106 §8 step 4: the new GUID is new to the index, so
                // the hold check of a new feed applies to it.
                if let Some(refusal) = retired_source_refusal(
                    &conn,
                    &feed_data.feed_guid,
                    &req.source_url,
                    &req.canonical_url,
                    "GuidChange",
                )? {
                    return Ok((refusal, vec![], vec![]));
                }
                // ADR 0106 §2 step 4: the body applies as an ordinary update,
                // so the ADR 0053 section 3 check compares it with the stored
                // record under its stored GUID.
                if let Some(refusal) =
                    stale_submission_refusal(&conn, &held_guid, feed_data, &req.canonical_url)?
                {
                    return Ok((refusal, vec![], vec![]));
                }
                // ADR 0106 §8 step 5: a body that blocks this index retires
                // the record under its stored GUID, as for an update. The
                // GUID does not change first.
                if ingest::source_blocks_this_index(&feed_data.blocks) {
                    return retire_for_source_block(
                        &mut conn,
                        &held_guid,
                        &req.canonical_url,
                        &state2.signer,
            &warnings,
                        "GuidChange",
                    );
                }
                // ADR 0106 §6: a permanent redirect from the source URL also
                // moves the record, in the same transaction.
                if let Some(target) = redirect_move_write(
                    move_target(
                        &conn,
                        &feed_data.feed_guid,
                        &req.source_url,
                        &req.canonical_url,
                        &req.redirects,
                        feed_data,
                    )?,
                    &held_guid,
                    &req.source_url,
                    &mut warnings,
                ) {
                    move_return = target.return_values;
                    record_move =
                        Some((req.source_url.clone(), target.new_feed_url, target.trigger));
                }
                warnings.push(crate::problems::guid_changed(&held_guid, &feed_data.feed_guid));
                guid_change_write = Some(db::GuidChangeWrite {
                    old_guid: held_guid,
                    new_guid: feed_data.feed_guid.clone(),
                    source_url: req.source_url.clone(),
                });
                req.force_reingest = true;
            }
        }

        let is_musicl = medium::is_musicl(feed_data.raw_medium.as_deref());
        let is_container = is_musicl || medium::is_publisher(feed_data.raw_medium.as_deref()) || medium::is_person(feed_data.raw_medium.as_deref());
        let tracks: &[ingest::IngestTrackData] = if is_container { &[] } else { &feed_data.tracks };
        let raw_live_items: &[ingest::IngestLiveItemData] = if is_container {
            &[]
        } else {
            &feed_data.live_items
        };
        // ADR 0064 section 4: keep the first item of each GUID, drop a
        // banned live item, and apply the two row caps.
        let (live_items, live_selection_warnings) = live::select_live_items(raw_live_items);
        warnings.extend(live_selection_warnings);

        // 3b. Enforce track count limit to prevent DB growth attacks.
        let item_limit = feed_data
            .raw_medium
            .as_deref()
            .and_then(
                |raw| match stophammer_parser::medium_group::classify(Some(raw)) {
                    stophammer_parser::medium_group::MediumClass::Group(group) => Some(group),
                    _ => None,
                },
            )
            .unwrap_or(stophammer_parser::medium_group::MediumGroup::Music);
        let max_items = node_mediums::ingest_limits(item_limit).items;
        if tracks.len() > max_items {
            return Err(ApiError {
                status: StatusCode::BAD_REQUEST,
                message: format!(
                    "feed contains {} tracks, maximum is {max_items}",
                    tracks.len()
                ),
                www_authenticate: None,
            });
        }

        // ADR 0054 section 4: warn on a non-web URL field from RSS. The
        // submission still applies; the raw value still lands in the
        // database. Only the read routes hide the value from a client.
        warnings.extend(non_web_url_warnings(feed_data, tracks, &live_items));

        // 4. Build feed-scoped source claims needed for identity resolution.
        let now = db::unix_now();
        let feed_guid_str = feed_data.feed_guid.as_str();
        let feed_remote_items: Vec<model::FeedRemoteItemRaw> = feed_data
            .remote_items
            .iter()
            .map(|item| model::FeedRemoteItemRaw {
                id: None,
                feed_guid: feed_data.feed_guid.clone(),
                position: item.position,
                medium: item.medium.clone(),
                remote_feed_guid: item.remote_feed_guid.clone(),
                remote_feed_url: item.remote_feed_url.clone(),
                rel: item.rel.clone(),
                source: if item.publisher_reference {
                    "podcast_publisher".to_string()
                } else {
                    "podcast_remote_item".to_string()
                },
                remote_item_guid: item.item_guid.clone(),
                remote_item_title: item.item_title.clone(),
                role: item.role.clone(),
                group_name: item.group_name.clone(),
            })
            .collect();
        let feed_podroll: Vec<model::FeedPodrollItem> = feed_data
            .podroll
            .iter()
            .map(|item| model::FeedPodrollItem {
                id: None,
                feed_guid: feed_data.feed_guid.clone(),
                position: item.position,
                medium: item.medium.clone(),
                remote_feed_guid: item.remote_feed_guid.clone(),
                remote_feed_url: item.remote_feed_url.clone(),
            })
            .collect();
        let mut source_entity_ids = build_source_entity_id_claims(
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            &feed_data.entity_ids,
            now,
        );
        let mut source_entity_links = build_source_entity_links(
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            &feed_data.links,
            now,
        );

        // 5. ADR 0049 §5: the feed release artist comes from one RSS element,
        // and the field that names its source travels beside it. ADR 0034
        // §11 (release B): the ingest makes no artist and no credit from this
        // text; it only stores `release_artist` on the feed and track rows.
        let (artist_name, release_artist_source) = derive_release_artist(feed_data);
        // ADR 0106 §2: the stored record of a GUID change has the old GUID
        // until the ingest transaction. Each read of the stored state before
        // that transaction uses `stored_guid`.
        let stored_guid = guid_change_write
            .as_ref()
            .map_or(feed_guid_str, |change| change.old_guid.as_str());
        let existing_live_events =
            db::get_live_events_for_feed(&conn, stored_guid).map_err(ApiError::from)?;

        // 7. Compute newest_item_at and oldest_item_at from track pub_dates.
        // ADR 0064 section 4: a live item makes no track, so it gives no
        // pub_date here.
        let pub_dates: Vec<i64> = tracks.iter().filter_map(|t| t.pub_date).collect();

        let newest_item_at = pub_dates.iter().copied().max();
        let oldest_item_at = pub_dates.iter().copied().min();

        // 7b. ADR 0052 sections 1 and 2: a move takes the new URL. ADR 0049
        // Section 1 otherwise applies: a known GUID keeps its stored
        // feed_url. A GUID new to this node takes the recorded URL of the
        // delivery (ADR 0117 §1).
        // ADR 0106 §6: a GUID change with no move keeps the stored source URL
        // of the record, which is stored under the old GUID.
        let feed_url = if let Some((_, new_feed_url, _)) = &record_move {
            new_feed_url.clone()
        } else {
            db::get_feed(&conn, stored_guid)?.map_or_else(
                || req.recorded_url().to_string(),
                |existing_feed| existing_feed.feed_url,
            )
        };

        // 8. Build Feed struct
        let feed = model::Feed {
            feed_guid: feed_data.feed_guid.clone(),
            feed_url,
            title: feed_data.title.clone(),
            title_lower: feed_data.title.to_lowercase(),
            description: feed_data.description.clone(),
            image_url: feed_data.image_url.clone(),
            publisher: derive_publisher_name(feed_data),
            language: feed_data.language.clone(),
            explicit: feed_data.explicit,
            itunes_type: feed_data.itunes_type.clone(),
            release_artist: Some(artist_name.clone()),
            release_artist_sort: None,
            release_date: feed_data.pub_date.or(oldest_item_at),
            release_kind: Some("unknown".to_string()),
            #[expect(
                clippy::cast_possible_wrap,
                reason = "episode counts never approach i64::MAX"
            )]
            episode_count: tracks.len() as i64,
            newest_item_at,
            oldest_item_at,
            created_at: now,
            updated_at: now,
            raw_medium: feed_data.raw_medium.clone(),
            last_build_date: feed_data.last_build_date,
            release_artist_source: Some(release_artist_source.to_string()),
        };
        let track_publisher = feed.publisher.clone();

        // 8b. Build feed-level payment routes
        let feed_routes: Vec<model::FeedPaymentRoute> = if is_musicl {
            Vec::new()
        } else {
            feed_data
                .feed_payment_routes
                .iter()
                .map(|r| model::FeedPaymentRoute {
                    id: None,
                    feed_guid: feed_data.feed_guid.clone(),
                    recipient_name: r.recipient_name.clone(),
                    route_type: r.route_type.clone(),
                    address: r.address.clone(),
                    custom_key: r.custom_key.clone(),
                    custom_value: r.custom_value.clone(),
                    split: r.split,
                    fee: r.fee,
                    value_type: r.value_type.clone(),
                    value_method: r.value_method.clone(),
                    block_index: r.block_index,
                })
                .collect()
        };

        // 8c. Build list value block for musicL feeds (ADR 0060 §4)
        let feed_list_values: Vec<model::FeedListValueRaw> = if is_musicl {
            feed_data
                .feed_payment_routes
                .iter()
                .enumerate()
                .map(|(idx, r)| model::FeedListValueRaw {
                    id: None,
                    feed_guid: feed_data.feed_guid.clone(),
                    recipient_name: r.recipient_name.clone(),
                    route_type: r.route_type.clone(),
                    address: r.address.clone(),
                    custom_key: r.custom_key.clone(),
                    custom_value: r.custom_value.clone(),
                    split: r.split,
                    fee: r.fee,
                    #[expect(
                        clippy::cast_possible_wrap,
                        reason = "payment routes per feed are bounded by practical limits"
                    )]
                    position: idx as i64,
                    value_type: r.value_type.clone(),
                    value_method: r.value_method.clone(),
                    block_index: r.block_index,
                })
                .collect()
        } else {
            Vec::new()
        };

        // ADR 0064 section 1: the index keeps a pending, live and ended row
        // alike. select_live_items already applied the section 4 caps and
        // the ban above.
        let live_events: Vec<model::LiveEvent> = live_items
            .iter()
            .map(|item| {
                let (live_values, warning) = live::select_live_values(item);
                warnings.extend(warning);
                model::LiveEvent {
                    live_item_guid: item.live_item_guid.clone(),
                    feed_guid: feed_data.feed_guid.clone(),
                    title: item.title.clone(),
                    content_link: item.content_link.clone(),
                    status: item.status.clone(),
                    scheduled_start: item.start_at,
                    scheduled_end: item.end_at,
                    created_at: now,
                    updated_at: now,
                    live_value_uri: live_values.first().map(|value| value.uri.clone()),
                    live_value_protocol: live_values.first().and_then(|value| value.protocol.clone()),
                    live_values,
                }
            })
            .collect();
        let live_events_for_sse = live_events.clone();

        let mut source_contributor_claims = build_source_contributor_claims(
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            &feed_data.persons,
            now,
        );
        let mut source_release_claims = Vec::new();
        let mut source_item_enclosures = Vec::new();
        let mut source_item_transcripts: Vec<model::SourceItemTranscript> = Vec::new();
        let source_platform_claims = build_source_platform_claims(
            &feed_data.feed_guid,
            &req.canonical_url,
            feed_data.owner_name.as_deref(),
            &feed_data.links,
            now,
        );
        let effective_release_date = feed_data.pub_date.or(oldest_item_at);
        push_source_release_claim(
            &mut source_release_claims,
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            "release_date",
            effective_release_date.map(|v| v.to_string()),
            if feed_data.pub_date.is_some() {
                "feed.pub_date"
            } else {
                "oldest_item.pub_date"
            },
            now,
        );
        // ADR 0043: lastBuildDate is kept as its own claim. It is the feed
        // build time and never supplies the release date.
        push_source_release_claim(
            &mut source_release_claims,
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            "last_build_date",
            feed_data.last_build_date.map(|v| v.to_string()),
            "feed.last_build_date",
            now,
        );
        push_source_release_claim(
            &mut source_release_claims,
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            "description",
            feed_data.description.clone(),
            "feed.description",
            now,
        );
        push_source_release_claim(
            &mut source_release_claims,
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            "language",
            feed_data.language.clone(),
            "feed.language",
            now,
        );
        push_source_release_claim(
            &mut source_release_claims,
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            "image_url",
            feed_data.image_url.clone(),
            "feed.image_url",
            now,
        );
        push_source_release_claim(
            &mut source_release_claims,
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            "raw_medium",
            feed_data.raw_medium.clone(),
            "feed.raw_medium",
            now,
        );
        push_source_release_claim(
            &mut source_release_claims,
            &feed_data.feed_guid,
            "feed",
            &feed_data.feed_guid,
            "itunes_type",
            feed_data.itunes_type.clone(),
            "feed.itunes_type",
            now,
        );

        // 9. Build track tuples
        let mut track_tuples: Vec<db::TrackIngestBundle> =
            Vec::with_capacity(feed_data.tracks.len());

        for track_data in tracks {
            source_contributor_claims.extend(build_source_contributor_claims(
                &feed_data.feed_guid,
                "track",
                &track_data.track_guid,
                &track_data.persons,
                now,
            ));
            source_entity_ids.extend(build_source_entity_id_claims(
                &feed_data.feed_guid,
                "track",
                &track_data.track_guid,
                &track_data.entity_ids,
                now,
            ));
            source_entity_links.extend(build_source_entity_links(
                &feed_data.feed_guid,
                "track",
                &track_data.track_guid,
                &track_data.links,
                now,
            ));
            source_item_enclosures.extend(build_source_item_enclosures(
                &feed_data.feed_guid,
                "track",
                &track_data.track_guid,
                track_data.enclosure_url.as_deref(),
                track_data.enclosure_type.as_deref(),
                track_data.enclosure_bytes,
                &track_data.alternate_enclosures,
                now,
            ));
            source_item_transcripts.extend(build_source_item_transcripts(
                &feed_data.feed_guid,
                "track",
                &track_data.track_guid,
                &track_data.transcripts,
                now,
            ));
            push_source_release_claim(
                &mut source_release_claims,
                &feed_data.feed_guid,
                "track",
                &track_data.track_guid,
                "release_date",
                track_data.pub_date.map(|v| v.to_string()),
                "track.pub_date",
                now,
            );
            push_source_release_claim(
                &mut source_release_claims,
                &feed_data.feed_guid,
                "track",
                &track_data.track_guid,
                "description",
                track_data.description.clone(),
                "track.description",
                now,
            );

            let track = model::Track {
                track_guid: track_data.track_guid.clone(),
                feed_guid: feed_data.feed_guid.clone(),
                title: track_data.title.clone(),
                title_lower: track_data.title.to_lowercase(),
                pub_date: track_data.pub_date,
                duration_secs: track_data.duration_secs,
                image_url: track_data.image_url.clone(),
                publisher: track_publisher.clone(),
                language: track_data
                    .language
                    .clone()
                    .or_else(|| feed_data.language.clone()),
                enclosure_url: track_data.enclosure_url.clone(),
                enclosure_type: track_data.enclosure_type.clone(),
                enclosure_bytes: track_data.enclosure_bytes,
                track_number: track_data.track_number,
                season: track_data.season,
                explicit: track_data.explicit,
                description: track_data.description.clone(),
                track_artist: Some(
                    track_data
                        .author_name
                        .clone()
                        .unwrap_or_else(|| artist_name.clone()),
                ),
                track_artist_sort: None,
                hidden: false,
                created_at: now,
                updated_at: now,
            };

            let routes: Vec<model::PaymentRoute> = track_data
                .payment_routes
                .iter()
                .map(|r| model::PaymentRoute {
                    id: None,
                    track_guid: track_data.track_guid.clone(),
                    feed_guid: feed_data.feed_guid.clone(),
                    recipient_name: r.recipient_name.clone(),
                    route_type: r.route_type.clone(),
                    address: r.address.clone(),
                    custom_key: r.custom_key.clone(),
                    custom_value: r.custom_value.clone(),
                    split: r.split,
                    fee: r.fee,
                    value_type: r.value_type.clone(),
                    value_method: r.value_method.clone(),
                    block_index: r.block_index,
                })
                .collect();

            let vts = build_value_time_splits(
                &feed_data.feed_guid,
                &track_data.track_guid,
                &track_data.value_time_splits,
                now,
            );

            let track_remote_items: Vec<model::TrackRemoteItemRaw> = track_data
                .remote_items
                .iter()
                .map(|r| model::TrackRemoteItemRaw {
                    id: None,
                    feed_guid: feed_data.feed_guid.clone(),
                    track_guid: track_data.track_guid.clone(),
                    position: r.position,
                    medium: r.medium.clone(),
                    remote_feed_guid: r.remote_feed_guid.clone(),
                    remote_feed_url: r.remote_feed_url.clone(),
                    rel: r.rel.clone(),
                    source: "podcast_remote_item".into(),
                })
                .collect();

            track_tuples.push((track, routes, vts, track_remote_items));
        }

        // ADR 0114 §4.2: the primary sets the shown episodes of a feed of the
        // group `podcast` with the rule of the verifier `music_podcast`.
        if stophammer_parser::medium_group::classify(feed_data.raw_medium.as_deref())
            == stophammer_parser::medium_group::MediumClass::Group(
                stophammer_parser::medium_group::MediumGroup::Podcast,
            )
        {
            let admission = crate::music_podcast::admission_result(
                feed_data,
                &crate::music_podcast::allow_guids_from_env(),
                |split| crate::music_podcast::known_song(&conn, split),
            )
            .map_err(ApiError::from)?;
            if let crate::music_podcast::AdmissionResult::EpisodesOnly(shown) = admission {
                for (track, _, _, _) in &mut track_tuples {
                    track.hidden = !shown.contains(&track.track_guid);
                }
            }
        }

        for live_item in live_items {
            source_contributor_claims.extend(build_source_contributor_claims(
                &feed_data.feed_guid,
                "live_item",
                &live_item.live_item_guid,
                &live_item.persons,
                now,
            ));
            source_entity_ids.extend(build_source_entity_id_claims(
                &feed_data.feed_guid,
                "live_item",
                &live_item.live_item_guid,
                &live_item.entity_ids,
                now,
            ));
            source_entity_links.extend(build_source_entity_links(
                &feed_data.feed_guid,
                "live_item",
                &live_item.live_item_guid,
                &live_item.links,
                now,
            ));
            source_item_enclosures.extend(build_source_item_enclosures(
                &feed_data.feed_guid,
                "live_item",
                &live_item.live_item_guid,
                live_item.enclosure_url.as_deref(),
                live_item.enclosure_type.as_deref(),
                live_item.enclosure_bytes,
                &live_item.alternate_enclosures,
                now,
            ));
            source_item_transcripts.extend(build_source_item_transcripts(
                &feed_data.feed_guid,
                "live_item",
                &live_item.live_item_guid,
                &live_item.transcripts,
                now,
            ));
            push_source_release_claim(
                &mut source_release_claims,
                &feed_data.feed_guid,
                "live_item",
                &live_item.live_item_guid,
                "release_date",
                live_item.pub_date.map(|v| v.to_string()),
                "live_item.pub_date",
                now,
            );
            push_source_release_claim(
                &mut source_release_claims,
                &feed_data.feed_guid,
                "live_item",
                &live_item.live_item_guid,
                "description",
                live_item.description.clone(),
                "live_item.description",
                now,
            );
            // ADR 0064 section 1: the index makes no track, payment route or
            // value time split from a live item, even an ended one.
        }

        let source_contributor_claims =
            db::dedupe_source_contributor_claims(&source_contributor_claims);
        let source_entity_ids = db::dedupe_source_entity_ids(&source_entity_ids);
        let source_entity_links = db::dedupe_source_entity_links(&source_entity_links);
        let source_release_claims = db::dedupe_source_release_claims(&source_release_claims);
        let source_item_enclosures = db::dedupe_source_item_enclosures(&source_item_enclosures);
        let source_item_transcripts = db::dedupe_source_item_transcripts(&source_item_transcripts);

        // 9b. ADR 0053 section 4: log each change of the payment recipients
        // of the feed and of each track, before the ingest transaction
        // writes the new state. A new feed or a new track logs nothing,
        // because there is no stored recipient set to compare it to. A GUID
        // change compares with the record under its stored GUID (ADR 0106).
        if db::get_feed_by_guid(&conn, stored_guid)?.is_some() {
            let old_feed_set = model::feed_recipient_set(&db::get_feed_payment_routes_for_feed(
                &conn,
                stored_guid,
            )?);
            let new_feed_set = model::feed_recipient_set(&feed_routes);
            if old_feed_set != new_feed_set {
                tracing::warn!(
                    feed_guid = feed_data.feed_guid.as_str(),
                    track_guid = "",
                    old_recipients = %serde_json::to_string(&old_feed_set).unwrap_or_default(),
                    new_recipients = %serde_json::to_string(&new_feed_set).unwrap_or_default(),
                    "ADR 0053 section 4: feed payment recipients changed"
                );
            }
        }
        for (track, routes, _vts, _remote_items) in &track_tuples {
            if db::get_track_for_feed(&conn, stored_guid, &track.track_guid)?.is_none() {
                continue;
            }
            let old_track_set = model::recipient_set(&db::get_payment_routes_for_feed_track(
                &conn,
                stored_guid,
                &track.track_guid,
            )?);
            let new_track_set = model::recipient_set(routes);
            if old_track_set != new_track_set {
                tracing::warn!(
                    feed_guid = feed_data.feed_guid.as_str(),
                    track_guid = track.track_guid.as_str(),
                    old_recipients = %serde_json::to_string(&old_track_set).unwrap_or_default(),
                    new_recipients = %serde_json::to_string(&new_track_set).unwrap_or_default(),
                    "ADR 0053 section 4: track payment recipients changed"
                );
            }
        }

        let chapter_titles: HashMap<_, _> = req
            .chapter_titles
            .iter()
            .map(|episode| (episode.track_guid.as_str(), episode.titles.as_slice()))
            .collect();
        for index in db::last_track_indices(&track_tuples) {
            let (track, _, splits, _) = &mut track_tuples[index];
            if !splits
                .iter()
                .any(|split| split.form == model::ValueTimeSplitForm::Remote)
            {
                continue;
            }
            let titles = chapter_titles.get(track.track_guid.as_str()).copied();
            let stored_splits = if titles.is_none() {
                db::get_value_time_splits_for_feed_track(&conn, stored_guid, &track.track_guid)?
            } else {
                Vec::new()
            };
            set_split_chapter_titles(splits, titles, &stored_splits);
        }

        // 10. Build event rows — Issue-WRITE-AMP — 2026-03-14
        // Only emit events for entities whose fields actually changed
        // compared to what is stored in the DB.
        // Issue-SEQ-INTEGRITY — 2026-03-14: EventRows no longer carry
        // signatures. The signer is passed to ingest_transaction which
        // signs each event after the DB assigns its seq.
        let mut event_rows = db::build_diff_events(
            &conn,
            &feed,
            &feed_remote_items,
            &feed_podroll,
            &source_contributor_claims,
            &source_entity_ids,
            &source_entity_links,
            &source_release_claims,
            &source_item_enclosures,
            &source_item_transcripts,
            &source_platform_claims,
            &feed_routes,
            &feed_list_values,
            &live_events,
            &track_tuples,
            now,
            &warnings,
            guid_change_write.is_some(),
        )
        .map_err(|e| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("failed to build diff events: {e}"),
            www_authenticate: None,
        })?;
        if let Some(change) = &guid_change_write {
            let payload = event::FeedGuidChangedPayload {
                source_url: change.source_url.clone(),
                old_guid: change.old_guid.clone(),
                new_guid: change.new_guid.clone(),
            };
            event_rows.insert(
                0,
                db::EventRow {
                    event_id: uuid::Uuid::new_v4().to_string(),
                    event_type: event::EventType::FeedGuidChanged,
                    payload_json: serde_json::to_string(&payload).map_err(|error| ApiError {
                        status: StatusCode::INTERNAL_SERVER_ERROR,
                        message: format!("failed to serialize FeedGuidChanged payload: {error}"),
                        www_authenticate: None,
                    })?,
                    subject_guid: change.new_guid.clone(),
                    created_at: now,
                    warnings: vec![],
                },
            );
        }

        // Collect event_ids and snapshot event data before moving event_rows.
        let mut event_ids: Vec<String> = event_rows.iter().map(|r| r.event_id.clone()).collect();

        // Snapshot events for fan-out (event_rows is consumed by ingest_transaction)
        // Issue-SEQ-INTEGRITY — 2026-03-14: EventRow no longer carries signed_by/signature.
        let events_for_fanout: Vec<db::EventRow> = event_rows
            .iter()
            .map(|r| db::EventRow {
                event_id: r.event_id.clone(),
                event_type: r.event_type.clone(),
                payload_json: r.payload_json.clone(),
                subject_guid: r.subject_guid.clone(),
                created_at: r.created_at,
                warnings: r.warnings.clone(),
            })
            .collect();
        let ingested_feed = feed.clone();

        // 11. Run ingest transaction (signer signs after DB assigns seq)
        // Issue-SEQ-INTEGRITY — 2026-03-14
        let seqs = db::ingest_transaction(
            &mut conn,
            feed,
            feed_remote_items,
            feed_podroll,
            source_contributor_claims,
            source_entity_ids,
            source_entity_links,
            source_release_claims,
            source_item_enclosures,
            source_item_transcripts,
            source_platform_claims,
            feed_routes,
            feed_list_values,
            live_events,
            track_tuples,
            event_rows,
            record_move
                .as_ref()
                .map(|(old_feed_url, new_feed_url, _)| db::FeedMoveWrite {
                    old_url: old_feed_url.clone(),
                    new_url: new_feed_url.clone(),
                    arrival_tag: feed_data.new_feed_url.clone(),
                    return_values: move_return,
                }),
            guid_change_write,
            &state2.signer,
        )?;

        // 11a. ADR 0052 sections 1 and 2, task 006, and ADR 0083 sections 3
        // and 4: an ingest in the update or new-feed case, and a move, record
        // the declarations that a source body makes for itself: the self
        // link, the `itunes:new-feed-url` value, and the `podcast:locked`
        // fact. A move writes them from the body at the new URL, so the next
        // hop needs no changed body. A mirror body with no move returns
        // before this step and writes neither column. The
        // transaction of the ingest stores the history of a move.
        //
        // The declaration write runs right after `ingest_transaction`, under
        // the same writer lock. The lock serializes every writer, so this
        // UPDATE cannot interleave with another ingest.
        let declared_self_url = feed_data
            .links
            .iter()
            .find(|link| link.link_type == "self_feed")
            .map(|link| link.url.as_str());
        db::set_declared_self_url(&conn, feed_guid_str, declared_self_url)?;
        db::set_feed_move_declarations(
            &conn,
            feed_guid_str,
            feed_data.new_feed_url.as_deref(),
            feed_data.locked,
            feed_data.locked_owner.as_deref(),
        )?;
        // ADR 0083 section 4: the transaction above stored the history of a
        // move. An ingest with no move clears the arrival tag when its tag
        // differs from it.
        if record_move.is_none() {
            db::clear_arrival_tag_unless(&conn, feed_guid_str, feed_data.new_feed_url.as_deref())?;
        }

        // ADR 0052 sections 1 and 2: a move updates the record to the new
        // URL. ADR 0056 removed the proof flow, so a move no longer revokes
        // a token.
        if let Some((old_feed_url, new_feed_url, trigger)) = &record_move {
            tracing::info!(
                feed_guid = feed_guid_str,
                old_feed_url = old_feed_url.as_str(),
                new_feed_url = new_feed_url.as_str(),
                trigger = *trigger,
                "ADR 0052: a source trigger moved the record"
            );
        }

        // 11b. Search index + quality scores are now written inside
        // ingest_transaction (Issue-5 ingest atomic — 2026-03-13).

        // 11c. ADR 0049 Section 1: record which URL gave this podcast:guid.
        let url_observation_rows = record_feed_url_observations_for_ingest(
            &mut conn,
            req.recorded_url(),
            &req.source_url,
            &ingested_feed.feed_guid,
            now,
            &state2.signer,
        )?;
        event_ids.extend(
            url_observation_rows
                .iter()
                .map(|signed| signed.row.event_id.clone()),
        );

        // 13. Update crawl cache
        db::upsert_feed_crawl_cache(&conn, req.recorded_url(), &req.content_hash, now)?;

        // 14. Reconstruct events with assigned seqs + signatures for fan-out
        // Issue-SEQ-INTEGRITY — 2026-03-14: signatures come from ingest_transaction.
        let mut signed_rows: Vec<SignedEventRow> = events_for_fanout
            .into_iter()
            .zip(seqs)
            .map(|(row, (seq, signed_by, signature))| SignedEventRow {
                row,
                seq,
                signed_by,
                signature,
            })
            .collect();
        signed_rows.extend(url_observation_rows);
        let fanout_events: Vec<event::Event> = signed_rows
            .into_iter()
            .map(signed_row_to_event)
            .collect::<Result<Vec<_>, ApiError>>()?;

        let live_sse_frames = build_live_sse_frames_for_feed(
            &feed_data.feed_guid,
            &existing_live_events,
            &live_events_for_sse,
            &fanout_events,
        );

        Ok((
            ingest::IngestResponse {
                accepted: true,
                no_change: false,
                reason: None,
                events_emitted: event_ids,
                warnings,
                retire_pending: None,
                source_url: None,
            },
            fanout_events,
            live_sse_frames,
        ))
    })
    .await;

    let elapsed = started_at.elapsed();
    let elapsed_ms = elapsed.as_millis();
    let result = match result {
        Ok(result) => result,
        Err(e) => {
            tracing::error!(
                canonical_url = %log_canonical_url,
                source_url = %log_source_url,
                http_status = log_http_status,
                feed_guid = %log_feed_guid,
                raw_medium = %log_raw_medium,
                elapsed_ms,
                error = %e,
                "ingest request panicked"
            );
            return Err(ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("internal task panic: {e}"),
                www_authenticate: None,
            });
        }
    };

    let (response, fanout_events, live_sse_frames) = match result {
        Ok(output) => output,
        Err(err) => {
            tracing::error!(
                canonical_url = %log_canonical_url,
                source_url = %log_source_url,
                http_status = log_http_status,
                feed_guid = %log_feed_guid,
                raw_medium = %log_raw_medium,
                elapsed_ms,
                status = err.status.as_u16(),
                message = %err.message,
                "ingest request failed"
            );
            return Err(err);
        }
    };

    if !response.accepted && response.reason.as_deref() == Some("source_gone_ignored") {
        // ADR 0067: an ignored gone report is the normal case (see
        // `handle_source_gone_report`), not a rejection to warn about.
        tracing::debug!(
            canonical_url = %log_canonical_url,
            source_url = %log_source_url,
            http_status = log_http_status,
            elapsed_ms,
            "ingest gone report ignored"
        );
    } else if !response.accepted
        && response
            .reason
            .as_deref()
            .is_some_and(|reason| reason.starts_with("[medium_music]"))
    {
        // Most podpings name a feed that is not music, so the medium gate
        // refuses most submissions. That is the normal case, not a warning.
        tracing::info!(
            canonical_url = %log_canonical_url,
            source_url = %log_source_url,
            http_status = log_http_status,
            feed_guid = %log_feed_guid,
            raw_medium = %log_raw_medium,
            elapsed_ms,
            reason = response.reason.as_deref().unwrap_or(""),
            "ingest request refused by the medium gate"
        );
    } else if !response.accepted {
        tracing::warn!(
            canonical_url = %log_canonical_url,
            source_url = %log_source_url,
            http_status = log_http_status,
            feed_guid = %log_feed_guid,
            raw_medium = %log_raw_medium,
            elapsed_ms,
            no_change = response.no_change,
            reason = response.reason.as_deref().unwrap_or(""),
            "ingest request rejected"
        );
    } else if elapsed >= Duration::from_secs(INGEST_SLOW_WARNING_SECS) {
        tracing::warn!(
            canonical_url = %log_canonical_url,
            source_url = %log_source_url,
            http_status = log_http_status,
            feed_guid = %log_feed_guid,
            raw_medium = %log_raw_medium,
            elapsed_ms,
            no_change = response.no_change,
            events_emitted = response.events_emitted.len(),
            "ingest request completed slowly"
        );
    } else {
        // One line for each accepted ingest, so the operator can see the work
        // of the crawlers in the log of the primary.
        tracing::info!(
            canonical_url = %log_canonical_url,
            feed_guid = %log_feed_guid,
            raw_medium = %log_raw_medium,
            elapsed_ms,
            no_change = response.no_change,
            events_emitted = response.events_emitted.len(),
            "ingest request accepted"
        );
    }

    // Fire-and-forget fan-out to push subscribers.
    if !fanout_events.is_empty() {
        // Issue-SSE-PUBLISH — 2026-03-14
        publish_events_to_sse(&state.sse_registry, &fanout_events);
        publish_sse_frames(&state.sse_registry, &live_sse_frames);

        state.push_queue.enqueue(
            &state.db,
            &state.push_client,
            &state.push_subscribers,
            &fanout_events,
        );
    } else if !live_sse_frames.is_empty() {
        publish_sse_frames(&state.sse_registry, &live_sse_frames);
    }

    Ok(Json(response))
}

// ── GET /sync/events ──────────────────────────────────────────────────────────

#[derive(serde::Deserialize)]
struct SyncEventsQuery {
    #[serde(default)]
    after_seq: i64,
    limit: Option<i64>,
}

// Mutex safety compliant — 2026-03-12
async fn handle_sync_events(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<SyncEventsQuery>,
) -> Result<Json<sync::SyncEventsResponse>, ApiError> {
    check_sync_token(&headers, state.sync_token.as_deref())?;

    let after_seq = params.after_seq;
    // Issue-NEGATIVE-LIMIT — 2026-03-15
    let capped_limit = params.limit.unwrap_or(500).clamp(1, 1000);

    let result = spawn_db(state.db.clone(), move |conn| {
        let events = db::get_events_since(conn, after_seq, capped_limit)?;

        let has_more = events.len() == usize::try_from(capped_limit).unwrap_or(usize::MAX);
        let next_seq = events.last().map_or(after_seq, |e| e.seq);

        Ok(sync::SyncEventsResponse {
            events,
            has_more,
            next_seq,
        })
    })
    .await?;

    Ok(Json(result))
}

// ── POST /sync/reconcile ──────────────────────────────────────────────────────

// Issue-RECONCILE-AUTH — 2026-03-16
// Mutex safety compliant — 2026-03-12
async fn handle_sync_reconcile(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<sync::ReconcileRequest>,
) -> Result<Json<sync::ReconcileResponse>, ApiError> {
    // Issue-RECONCILE-AUTH — 2026-03-16: require same auth as /sync/register.
    check_sync_token(&headers, state.sync_token.as_deref())?;

    // Availability: cap the size of the `have` set to prevent memory exhaustion.
    if req.have.len() > MAX_RECONCILE_HAVE {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("have array exceeds maximum size of {MAX_RECONCILE_HAVE}"),
            www_authenticate: None,
        });
    }

    // Finding-5 reconcile pagination — 2026-03-13
    // Issue-RECONCILE-AUTH — 2026-03-16: reconcile is now read-only; the
    // upsert_node_sync_state write was removed because reconcile's contract is
    // set-difference comparison, not cursor bookkeeping.  The cursor is already
    // maintained by apply_event (via SYNC_CURSOR_KEY) and by push-success
    // recording, so the write here was redundant and created an unnecessary
    // writer-lock dependency.
    let result = spawn_db(state.db.clone(), move |conn| {
        let (our_refs, refs_truncated) =
            db::get_event_refs_since(conn, req.since_seq, MAX_RECONCILE_REFS)?;

        let our_ids: HashSet<String> = our_refs.iter().map(|r| r.event_id.clone()).collect();
        let their_ids: HashSet<String> = req.have.iter().map(|r| r.event_id.clone()).collect();

        let missing_ids: HashSet<&String> = our_ids.difference(&their_ids).collect();

        let unknown_to_us: Vec<sync::EventRef> = req
            .have
            .into_iter()
            .filter(|r| !our_ids.contains(&r.event_id))
            .collect();

        let all_events = db::get_events_since(conn, req.since_seq, MAX_RECONCILE_EVENTS)?;
        let events_capped =
            i64::try_from(all_events.len()).unwrap_or(i64::MAX) >= MAX_RECONCILE_EVENTS;
        let send_to_node: Vec<crate::event::Event> = all_events
            .into_iter()
            .filter(|e| missing_ids.contains(&e.event_id))
            .collect();

        let has_more = refs_truncated || events_capped;
        let next_seq = our_refs
            .iter()
            .map(|r| r.seq)
            .max()
            .unwrap_or(req.since_seq);

        Ok(sync::ReconcileResponse {
            send_to_node,
            unknown_to_us,
            has_more,
            next_seq,
        })
    })
    .await?;

    Ok(Json(result))
}

// ── fan_out_push ──────────────────────────────────────────────────────────────

/// Public entry point for integration tests that need to exercise push fan-out
/// with retry logic. Not part of the stable API — test-only.
// SP-04 push retry — 2026-03-13
#[allow(
    clippy::unused_async,
    reason = "async signature for convenience in test await context"
)]
#[expect(
    clippy::implicit_hasher,
    reason = "test-only API; generic hasher adds no value"
)]
pub async fn fan_out_push_public(
    db: db_pool::DbPool,
    client: reqwest::Client,
    subscribers: Arc<RwLock<HashMap<String, String>>>,
    events: Vec<event::Event>,
) {
    let peers: Vec<String> = match subscribers.read() {
        Ok(guard) => guard.keys().cloned().collect(),
        Err(_) => return,
    };
    futures_util::stream::StreamExt::for_each_concurrent(
        futures_util::stream::iter(peers),
        MAX_CONCURRENT_PUSHES,
        |pubkey| {
            let (db, client, subscribers, events) = (&db, &client, &subscribers, &events);
            async move { push_peer_batches(db, client, subscribers, &pubkey, events).await }
        },
    )
    .await;
}

/// Maximum number of push attempts per peer (initial + retries).
const PUSH_MAX_ATTEMPTS: u64 = 3;

/// Number of consecutive push failures before a peer is evicted from the
/// in-memory subscriber cache. Delegates to the shared constant in `db`.
// SP-04 push retry — 2026-03-13
// Issue-PEER-THRESHOLD — 2026-03-16
const PUSH_EVICTION_THRESHOLD: i64 = db::MAX_PEER_FAILURES;

/// Issue-PUSH-BOUNDS — 2026-03-16: maximum concurrent push tasks to prevent
/// unbounded in-flight push requests when there are many peers.
pub const MAX_CONCURRENT_PUSHES: usize = 16;

#[expect(
    clippy::too_many_lines,
    reason = "batch splitting and ordered delivery share the peer retry boundary"
)]
async fn push_peer_batches(
    db: &db_pool::DbPool,
    client: &reqwest::Client,
    subscribers: &Arc<RwLock<HashMap<String, String>>>,
    pubkey: &str,
    events: &[event::Event],
) {
    // The queue of a peer lives longer than one registration. Read the
    // current push URL at each write, and stop for a peer that is gone.
    let push_url = {
        let Ok(guard) = subscribers.read() else {
            tracing::error!("fanout: push_subscribers RwLock poisoned; skipping fan-out");
            return;
        };
        guard.get(pubkey).cloned()
    };
    let Some(push_url) = push_url else {
        return;
    };
    let push_url = push_url.as_str();
    // Issue-SYNC-SSRF — 2026-03-16: re-validate the URL at push time.
    // Skipped under test-util because wiremock binds to 127.0.0.1.
    #[cfg(not(feature = "test-util"))]
    if let Ok(parsed) = url::Url::parse(push_url) {
        if musicindex_fetch_guard::check_url(&parsed).is_err() {
            tracing::warn!(peer = %pubkey, url = %push_url, "fanout: skipping peer with unsafe push URL (SSRF blocked)");
            return;
        }
    } else {
        tracing::warn!(peer = %pubkey, url = %push_url, "fanout: skipping peer with unparseable push URL");
        return;
    }

    let mut remaining = events.iter().peekable();
    let mut prev_seq = remaining
        .peek()
        .map_or(0, |event| event.seq.saturating_sub(1));
    while remaining.peek().is_some() {
        let mut batch = Vec::new();
        let envelope_len = serde_json::to_vec(&sync::PushRequest {
            prev_seq: Some(prev_seq),
            events: Vec::new(),
        })
        .map_or(0, |body| body.len());
        let mut encoded_events_len = 0;
        while let Some(next) = remaining.peek() {
            if batch.len() == crate::community::MAX_PUSH_EVENTS {
                break;
            }
            let Ok(encoded_event) = serde_json::to_vec(next) else {
                tracing::error!(peer = %pubkey, "fanout: failed to serialize push batch");
                return;
            };
            let comma_len = usize::from(!batch.is_empty());
            if envelope_len + encoded_events_len + comma_len + encoded_event.len()
                > crate::community::MAX_PUSH_BODY_BYTES
            {
                if batch.is_empty() {
                    tracing::warn!(peer = %pubkey, seq = next.seq, "fanout: event exceeds push body limit; poll will deliver it");
                    return;
                }
                break;
            }
            encoded_events_len += comma_len + encoded_event.len();
            batch.push(remaining.next().expect("peeked event exists").clone());
        }

        let last_seq = batch.last().map_or(prev_seq, |event| event.seq);
        let body = match serde_json::to_vec(&sync::PushRequest {
            prev_seq: Some(prev_seq),
            events: batch,
        }) {
            Ok(body) => body,
            Err(error) => {
                tracing::error!(peer = %pubkey, error = %error, "fanout: failed to serialize push batch");
                return;
            }
        };
        let mut succeeded = false;
        for attempt in 0..PUSH_MAX_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(500 * attempt)).await;
            }
            match client
                .post(push_url)
                .header("content-type", "application/json")
                .body(body.clone())
                .timeout(Duration::from_secs(10))
                .send()
                .await
            {
                Ok(response) if response.status().is_success() => {
                    if check_push_response_rejections(response, push_url, pubkey, db, subscribers)
                        .await
                    {
                        return;
                    }
                    succeeded = true;
                    break;
                }
                Ok(response) if response.status() == StatusCode::CONFLICT => {
                    tracing::warn!(peer = %pubkey, "fanout: peer reported a sequence gap; poll will fill it");
                    return;
                }
                Ok(response) => {
                    tracing::warn!(peer = %pubkey, attempt, status = %response.status(), "fanout: push returned non-success HTTP status");
                }
                Err(error) => {
                    tracing::warn!(peer = %pubkey, attempt, error = %error, "fanout: push request failed");
                }
            }
        }
        if !succeeded {
            handle_push_failure(db, subscribers, pubkey);
            return;
        }
        let now = db::unix_now();
        if let Ok(conn) = db.writer().lock()
            && let Err(error) = db::record_push_success(&conn, pubkey, now)
        {
            tracing::error!(peer = %pubkey, error = %error, "fanout: failed to record push success");
        }
        prev_seq = last_seq;
    }
}

/// Issue-PUSH-BOUNDS — 2026-03-16: inspect a 2xx push response body for
/// rejected events. If the peer reports rejected > 0, increment the failure
/// counter and log a warning so that silent divergence is surfaced.
///
/// Returns `true` if the peer reported rejected events (partial failure).
async fn check_push_response_rejections(
    resp: reqwest::Response,
    push_url: &str,
    pubkey: &str,
    db: &db_pool::DbPool,
    subscribers: &Arc<RwLock<HashMap<String, String>>>,
) -> bool {
    let body_text = match resp.text().await {
        Ok(t) => t,
        Err(e) => {
            tracing::debug!(
                url = %push_url, error = %e,
                "fanout: could not read push response body"
            );
            return false;
        }
    };

    let push_resp: sync::PushResponse = if let Ok(r) = serde_json::from_str(&body_text) {
        r
    } else {
        // Peer returned non-JSON 2xx — not necessarily an error, but we
        // cannot inspect rejection counts.
        tracing::debug!(
            url = %push_url,
            "fanout: push response was not valid PushResponse JSON"
        );
        return false;
    };

    if push_resp.rejected > 0 {
        tracing::warn!(
            peer = %pubkey, url = %push_url,
            rejected = push_resp.rejected,
            applied = push_resp.applied,
            "fanout: peer reported rejected events in 2xx response (possible divergence)"
        );
        // Treat non-zero rejections as a partial failure so the eviction
        // machinery can eventually remove a consistently-rejecting peer.
        handle_push_failure(db, subscribers, pubkey);
        return true;
    }

    false
}

// SP-04 push retry — 2026-03-13
// Mutex safety compliant — 2026-03-12
fn handle_push_failure(
    db: &db_pool::DbPool,
    subscribers: &Arc<RwLock<HashMap<String, String>>>,
    pubkey: &str,
) {
    let Ok(conn) = db.writer().lock() else {
        tracing::error!(peer = %pubkey, "fanout: db mutex poisoned; cannot track push failure");
        return;
    };
    if let Err(e) = db::increment_peer_failures(&conn, pubkey) {
        tracing::error!(peer = %pubkey, error = %e, "fanout: failed to increment failures");
        return;
    }

    let failures: i64 = conn
        .query_row(
            "SELECT consecutive_failures FROM peer_nodes WHERE node_pubkey = ?1",
            rusqlite::params![pubkey],
            |row| row.get(0),
        )
        .unwrap_or(0);

    if failures >= PUSH_EVICTION_THRESHOLD {
        match subscribers.write() {
            Ok(mut guard) => {
                guard.remove(pubkey);
                tracing::warn!(
                    peer = %pubkey, threshold = PUSH_EVICTION_THRESHOLD,
                    "fanout: evicted peer from push cache after consecutive failures"
                );
            }
            Err(_) => {
                tracing::error!(peer = %pubkey, "fanout: push_subscribers RwLock poisoned; cannot evict");
            }
        }
    }
}

// ── POST /sync/register ───────────────────────────────────────────────────────

// CS-03 authenticated register — 2026-03-12
// Finding-3 separate sync token — 2026-03-13
// Issue-SYNC-SSRF — 2026-03-16
// Mutex safety compliant — 2026-03-12
async fn handle_sync_register(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<sync::RegisterRequest>,
) -> Result<Json<sync::RegisterResponse>, ApiError> {
    check_sync_token(&headers, state.sync_token.as_deref())?;

    let (Some(signed_at), Some(signature_hex)) = (req.signed_at, req.signature.as_deref()) else {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "sync/register requires signed_at and signature".into(),
            www_authenticate: None,
        });
    };

    let now = db::unix_now();
    if (now - signed_at).abs() > SYNC_REGISTER_MAX_SKEW_SECS {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "sync/register signed_at is outside the allowed skew window of {SYNC_REGISTER_MAX_SKEW_SECS} seconds"
            ),
            www_authenticate: None,
        });
    }

    let payload = sync::RegisterSigningPayload {
        node_pubkey: &req.node_pubkey,
        node_url: &req.node_url,
        signed_at,
    };
    signing::verify_json_signature(&req.node_pubkey, &payload, signature_hex).map_err(|e| {
        ApiError {
            status: StatusCode::FORBIDDEN,
            message: format!("invalid sync/register signature: {e}"),
            www_authenticate: None,
        }
    })?;

    // Issue-SYNC-SSRF — 2026-03-16: validate node_url against SSRF before storing.
    #[cfg(feature = "test-util")]
    let skip_ssrf = state.skip_ssrf_validation;
    #[cfg(not(feature = "test-util"))]
    let skip_ssrf = false;

    if !skip_ssrf {
        let url_for_check = req.node_url.clone();
        tokio::task::spawn_blocking(move || {
            let parsed =
                url::Url::parse(&url_for_check).map_err(|e| format!("invalid node URL: {e}"))?;
            musicindex_fetch_guard::check_url(&parsed)
                .map(|_| ())
                .map_err(|e| format!("node URL rejected: {e}"))
        })
        .await
        .map_err(|e| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("SSRF validation task failed: {e}"),
            www_authenticate: None,
        })?
        .map_err(|e| ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message: e,
            www_authenticate: None,
        })?;
    }

    verify_sync_register_target(&req.node_url, &req.node_pubkey, skip_ssrf).await?;

    let pubkey = req.node_pubkey.clone();
    let url = req.node_url.clone();

    // Issue-WAL-POOL — 2026-03-14: uses writer (upsert_peer_node writes)
    spawn_db_write(state.db.clone(), move |conn| {
        db::upsert_peer_node(conn, &pubkey, &url, now)?;
        db::reset_peer_failures(conn, &pubkey)?;
        Ok(())
    })
    .await?;

    {
        let mut guard = state.push_subscribers.write().map_err(|_poison| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "push_subscribers lock poisoned".into(),
            www_authenticate: None,
        })?;
        guard.insert(req.node_pubkey.clone(), req.node_url.clone());
    }

    tracing::info!(peer = %req.node_pubkey, url = %req.node_url, "registered push peer");

    Ok(Json(sync::RegisterResponse { ok: true }))
}

// ── GET /sync/peers ───────────────────────────────────────────────────────────

async fn handle_sync_peers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<sync::PeersResponse>, ApiError> {
    check_sync_token(&headers, state.sync_token.as_deref())?;

    // Mutex safety compliant — 2026-03-12
    let result = spawn_db(state.db.clone(), move |conn| {
        let peers = db::get_push_peers(conn)?;
        let nodes = peers
            .into_iter()
            .map(|p| sync::PeerEntry {
                node_pubkey: p.node_pubkey,
                node_url: p.node_url,
                last_push_at: p.last_push_at,
            })
            .collect();
        Ok(sync::PeersResponse { nodes })
    })
    .await?;

    Ok(Json(result))
}

// ── GET /node/info ────────────────────────────────────────────────────────────

#[derive(Deserialize, Serialize, ToSchema)]
struct NodeInfoResponse {
    node_pubkey: String,
    /// The build values of musicindex ADR 0083 R-VERSION-3. A peer of an
    /// earlier release sends no `version`, so the field is optional here.
    #[serde(default)]
    version: Option<String>,
    git_revision: Option<String>,
    built_at: Option<String>,
    /// The medium groups of the node, in the sequence of `NODE_MEDIUMS`
    /// (ADR 0110 §8.1). Each entry has `group` and `admission`. A node of an
    /// earlier release gives no field, and a reader takes `music` with `open`
    /// (ADR 0110 §8.2). A community node gives the groups of its primary.
    #[serde(default)]
    #[schema(value_type = Vec<Object>)]
    mediums: Vec<stophammer_parser::medium_group::NodeMedium>,
}

async fn handle_node_info(
    State(state): State<Arc<AppState>>,
) -> Result<Json<NodeInfoResponse>, ApiError> {
    let build = crate::BUILD_INFO;
    let mediums = spawn_db(state.db.clone(), crate::node_mediums::read_for_node_info).await?;
    Ok(Json(NodeInfoResponse {
        node_pubkey: state.node_pubkey_hex.clone(),
        version: Some(build.version.to_string()),
        git_revision: build.git_revision.map(str::to_string),
        built_at: build.built_at.map(str::to_string),
        mediums,
    }))
}

fn sync_register_node_info_url(node_url: &str) -> Result<String, String> {
    let mut url = url::Url::parse(node_url).map_err(|e| format!("invalid node URL: {e}"))?;
    let path = url.path().trim_end_matches('/');
    let Some(base_path) = path.strip_suffix("/sync/push") else {
        return Err("node URL must end with /sync/push".into());
    };

    let node_info_path = if base_path.is_empty() {
        "/node/info".to_string()
    } else {
        format!("{base_path}/node/info")
    };

    url.set_path(&node_info_path);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.to_string())
}

async fn verify_sync_register_target(
    node_url: &str,
    expected_pubkey: &str,
    skip_ssrf_validation: bool,
) -> Result<(), ApiError> {
    let node_info_url = sync_register_node_info_url(node_url).map_err(|e| ApiError {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        message: e,
        www_authenticate: None,
    })?;

    let mut client_builder = reqwest::Client::builder()
        .user_agent(crate::USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5));

    if !skip_ssrf_validation {
        // Issue-SYNC-SSRF-REBIND — 2026-03-25: resolve and validate the exact
        // node/info URL inside spawn_blocking, then pin those addresses into
        // the verification client so the ownership check cannot be redirected
        // to a different host via DNS rebinding between validation and fetch.
        let node_info_url_for_resolve = node_info_url.clone();
        let (hostname, resolved_addrs) = tokio::task::spawn_blocking(move || {
            let parsed = url::Url::parse(&node_info_url_for_resolve)
                .map_err(|e| format!("invalid node/info URL: {e}"))?;
            musicindex_fetch_guard::check_url(&parsed)
                .map(|checked| (checked.host, checked.addrs))
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("node/info SSRF validation task failed: {e}"),
            www_authenticate: None,
        })?
        .map_err(|e| ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message: format!("node/info URL rejected: {e}"),
            www_authenticate: None,
        })?;

        for addr in resolved_addrs {
            client_builder = client_builder.resolve(&hostname, addr);
        }
    }

    let client = client_builder
        .build()
        .expect("sync/register node-info client uses only safe options");

    let resp = client
        .get(&node_info_url)
        .send()
        .await
        .map_err(|e| ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message: format!("failed to verify node URL ownership via {node_info_url}: {e}"),
            www_authenticate: None,
        })?;

    if !resp.status().is_success() {
        return Err(ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message: format!(
                "node URL ownership check returned HTTP {} from {node_info_url}",
                resp.status()
            ),
            www_authenticate: None,
        });
    }

    let info: NodeInfoResponse = resp.json().await.map_err(|e| ApiError {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        message: format!("invalid node/info response from {node_info_url}: {e}"),
        www_authenticate: None,
    })?;

    if info.node_pubkey != expected_pubkey {
        return Err(ApiError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message: format!(
                "node/info pubkey mismatch for {node_info_url}: expected {expected_pubkey}, got {}",
                info.node_pubkey
            ),
            www_authenticate: None,
        });
    }

    Ok(())
}

// ── Admin auth helper ─────────────────────────────────────────────────────────

// CS-02 constant-time — 2026-03-12
fn check_admin_token(headers: &HeaderMap, expected: &str) -> Result<(), ApiError> {
    if expected.is_empty() {
        return Err(ApiError {
            status: StatusCode::FORBIDDEN,
            message: "admin token not configured on this node".into(),
            www_authenticate: None,
        });
    }
    let provided = headers
        .get("X-Admin-Token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let h1 = Sha256::digest(provided.as_bytes());
    let h2 = Sha256::digest(expected.as_bytes());
    if bool::from(h1.ct_eq(&h2)) {
        Ok(())
    } else {
        Err(ApiError {
            status: StatusCode::FORBIDDEN,
            message: "invalid or missing X-Admin-Token".into(),
            www_authenticate: None,
        })
    }
}

// ── Sync endpoint auth helper ────────────────────────────────────────────────

// Finding-3 separate sync token — 2026-03-13
// CS-02 constant-time — 2026-03-12
/// Checks authentication for sync endpoints.
///
/// Sync replication endpoints require a dedicated `SYNC_TOKEN` and never
/// accept `X-Admin-Token`.
fn check_sync_token(headers: &HeaderMap, sync_token: Option<&str>) -> Result<(), ApiError> {
    let Some(expected_sync) = sync_token else {
        return Err(ApiError {
            status: StatusCode::FORBIDDEN,
            message: "sync token not configured on this node".into(),
            www_authenticate: None,
        });
    };

    if expected_sync.is_empty() {
        return Err(ApiError {
            status: StatusCode::FORBIDDEN,
            message: "sync token not configured on this node".into(),
            www_authenticate: None,
        });
    }

    let provided = headers
        .get("X-Sync-Token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let h1 = Sha256::digest(provided.as_bytes());
    let h2 = Sha256::digest(expected_sync.as_bytes());
    if bool::from(h1.ct_eq(&h2)) {
        return Ok(());
    }

    Err(ApiError {
        status: StatusCode::FORBIDDEN,
        message: "invalid or missing X-Sync-Token".into(),
        www_authenticate: None,
    })
}

// ── DELETE /feeds/{guid} ───────────────────────────────────────────────────

/// Query parameters of `DELETE /v1/feeds/{guid}`.
///
/// ADR 0053 Section 1. `block` defaults to `true`: the retirement also blocks
/// the feed GUID and its stored URL. `block=false` needs the admin token.
/// Reads the group that a block row allows (ADR 0113 §4). `None` gives no
/// group. A name that is not `music` or `podcast` gives status 400.
fn parse_allowed_group(name: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(name) = name else {
        return Ok(None);
    };
    stophammer_parser::medium_group::MediumGroup::from_name(name)
        .map(|group| Some(group.name().to_string()))
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "ADR 0113 §4: allowed_group must be music or podcast.".into(),
            www_authenticate: None,
        })
}

#[derive(Debug, Deserialize)]
struct RetireParams {
    block: Option<bool>,
    block_except_group: Option<String>,
}

async fn handle_retire_feed(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    Query(params): Query<RetireParams>,
) -> Result<StatusCode, ApiError> {
    let block = params.block.unwrap_or(true);
    let allowed_group = parse_allowed_group(params.block_except_group.as_deref())?;
    if allowed_group.is_some() && !block {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "ADR 0113 §4: block_except_group needs block=true.".into(),
            www_authenticate: None,
        });
    }
    let state2 = Arc::clone(&state);
    let guid2 = guid.clone();
    // Mutex safety compliant — 2026-03-12
    let result =
        tokio::task::spawn_blocking(move || -> Result<Option<Vec<event::Event>>, ApiError> {
            let mut conn = state2.db.writer().lock().map_err(|_poison| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "database mutex poisoned".into(),
                www_authenticate: None,
            })?;

            // Auth inside lock scope: keeps auth and DB write under one lock.
            check_admin_token(&headers, &state2.admin_token)?;

            // ADR 0053 Section 1: block=false retires with no block, and only
            // the admin token may ask for that. A publisher's bearer token
            // passed the check above but does not pass this one.
            if !block && !headers.contains_key("X-Admin-Token") {
                return Err(ApiError {
                    status: StatusCode::FORBIDDEN,
                    message: "ADR 0053 Section 1: block=false needs the X-Admin-Token header"
                        .into(),
                    www_authenticate: None,
                });
            }

            // Look up the feed — 404 if not found.
            let feed = db::get_feed_by_guid(&conn, &guid2)?.ok_or_else(|| ApiError {
                status: StatusCode::NOT_FOUND,
                message: format!("feed {guid2} not found"),
                www_authenticate: None,
            })?;

            // Build and sign a FeedRetired event.
            let now = db::unix_now();

            let event_id = uuid::Uuid::new_v4().to_string();
            let payload = event::FeedRetiredPayload {
                feed_guid: guid2.clone(),
                reason: Some("admin retired via API".to_string()),
            };
            let payload_json = serde_json::to_string(&payload).map_err(|e| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("failed to serialize FeedRetired payload: {e}"),
                www_authenticate: None,
            })?;

            // ADR 0053 Section 1: a retirement blocks the GUID and the stored
            // URL in the same transaction, unless the caller asked otherwise.
            let blocks = if block {
                vec![
                    db::FeedBlock {
                        block_id: uuid::Uuid::new_v4().to_string(),
                        kind: db::FeedBlockKind::Guid,
                        value: feed.feed_guid.clone(),
                        reason: "retired".to_string(),
                        blocked_at: now,
                        allowed_group: allowed_group.clone(),
                    },
                    db::FeedBlock {
                        block_id: uuid::Uuid::new_v4().to_string(),
                        kind: db::FeedBlockKind::Url,
                        value: feed.feed_url.clone(),
                        reason: "retired".to_string(),
                        blocked_at: now,
                        allowed_group: allowed_group.clone(),
                    },
                ]
            } else {
                Vec::new()
            };

            // Issue-SEQ-INTEGRITY — 2026-03-14: signer passed to delete_feed_with_event
            // which signs after the DB assigns seq. It returns the FeedRetired
            // event and one FeedBlocked event per new block, ready to fan out.
            let events = db::delete_feed_with_event(
                &mut conn,
                &guid2,
                &event_id,
                &payload_json,
                &guid2,
                &state2.signer,
                now,
                &[],
                &blocks,
            )
            .map_err(ApiError::from)?;

            Ok(Some(events))
        })
        .await
        .map_err(|e| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("internal task panic: {e}"),
            www_authenticate: None,
        })?;

    let fanout_events = result?;

    // Fire-and-forget fan-out.
    if let Some(events) = fanout_events
        && !events.is_empty()
    {
        state.push_queue.enqueue(
            &state.db,
            &state.push_client,
            &state.push_subscribers,
            &events,
        );
    }

    Ok(StatusCode::NO_CONTENT)
}

// ── DELETE /feeds/{guid}/tracks/{track_guid} ────────────────────────────────

async fn handle_remove_track(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((guid, track_guid)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let state2 = Arc::clone(&state);
    let guid2 = guid.clone();
    let track_guid2 = track_guid.clone();
    // Mutex safety compliant — 2026-03-12
    let result =
        tokio::task::spawn_blocking(move || -> Result<Option<Vec<event::Event>>, ApiError> {
            let mut conn = state2.db.writer().lock().map_err(|_poison| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "database mutex poisoned".into(),
                www_authenticate: None,
            })?;

            // Auth inside lock scope: keeps auth and DB write under one lock.
            check_admin_token(&headers, &state2.admin_token)?;

            // Look up the track — 404 if not found.
            // ADR 0078 §3: `delete_track_with_event` deletes the index row.
            db::get_track_for_feed(&conn, &guid2, &track_guid2)?.ok_or_else(|| ApiError {
                status: StatusCode::NOT_FOUND,
                message: format!("track {track_guid2} not found"),
                www_authenticate: None,
            })?;

            // Build and sign a TrackRemoved event.
            let now = db::unix_now();

            let event_id = uuid::Uuid::new_v4().to_string();
            let payload = event::TrackRemovedPayload {
                track_guid: track_guid2.clone(),
                feed_guid: guid2.clone(),
            };
            let payload_json = serde_json::to_string(&payload).map_err(|e| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("failed to serialize TrackRemoved payload: {e}"),
                www_authenticate: None,
            })?;
            // Issue-SEQ-INTEGRITY — 2026-03-14: signer passed to delete_track_with_event
            // which signs after the DB assigns seq.
            let (seq, signed_by, signature) = db::delete_track_with_event(
                &mut conn,
                &guid2,
                &track_guid2,
                &event_id,
                &payload_json,
                &track_guid2,
                &state2.signer,
                now,
                &[],
            )
            .map_err(ApiError::from)?;

            // Build event for fan-out.
            let tagged = format!(r#"{{"type":"track_removed","data":{payload_json}}}"#);
            let ev_payload =
                serde_json::from_str::<event::EventPayload>(&tagged).map_err(|e| ApiError {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    message: format!("failed to deserialize TrackRemoved event for fan-out: {e}"),
                    www_authenticate: None,
                })?;

            let fanout_event = event::Event {
                event_id,
                event_type: event::EventType::TrackRemoved,
                payload: ev_payload,
                subject_guid: track_guid2,
                signed_by,
                signature,
                seq,
                created_at: now,
                warnings: vec![],
                payload_json,
            };

            Ok(Some(vec![fanout_event]))
        })
        .await
        .map_err(|e| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("internal task panic: {e}"),
            www_authenticate: None,
        })?;

    let fanout_events = result?;

    // Fire-and-forget fan-out.
    if let Some(events) = fanout_events
        && !events.is_empty()
    {
        state.push_queue.enqueue(
            &state.db,
            &state.push_client,
            &state.push_subscribers,
            &events,
        );
    }

    Ok(StatusCode::NO_CONTENT)
}

// ── POST /v1/blocks, GET /v1/blocks, DELETE /v1/blocks/{block_id} ──────────
//
// ADR 0053 section 1: an operator creates, lists and deletes a durable,
// signed block on a feed GUID or an exact feed URL. Every route needs
// `X-Admin-Token`. There is no bearer alternative — a publisher does not
// manage blocks on its own feed, only the operator does.

/// Request body for `POST /v1/blocks`.
#[derive(Deserialize)]
struct CreateBlockRequest {
    kind: db::FeedBlockKind,
    value: String,
    reason: String,
    allowed_group: Option<String>,
}

/// Response body for a `409 Conflict` from `POST /v1/blocks`: the
/// `block_id` of the row that already blocks this pair.
#[derive(Serialize, utoipa::ToSchema)]
struct BlockConflictBody {
    block_id: String,
}

/// Response body for `GET /v1/blocks`.
#[derive(Serialize, utoipa::ToSchema)]
struct ListBlocksResponse {
    blocks: Vec<db::FeedBlock>,
}

/// Outcome of the write phase of `handle_create_block`.
enum CreateBlockOutcome {
    /// The kind/value pair already had a row; carries its `block_id`.
    Conflict(String),
    /// A new row was inserted and its `FeedBlocked` event signed.
    Created(db::FeedBlock, Box<event::Event>),
}

async fn handle_create_block(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CreateBlockRequest>,
) -> Result<Response, ApiError> {
    check_admin_token(&headers, &state.admin_token)?;

    let kind = req.kind;
    // The signed event carries the value that the row stores.
    let value = kind.normalize(&req.value);
    let reason = req.reason.trim().to_string();
    if value.is_empty() || reason.is_empty() {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "value and reason must not be empty".into(),
            www_authenticate: None,
        });
    }
    let allowed_group = parse_allowed_group(req.allowed_group.as_deref())?;

    let state2 = Arc::clone(&state);
    let outcome = spawn_db_mut(state.db.clone(), move |conn| {
        // Issue-CHECKED-TX — 2026-03-16: conn is freshly acquired from the
        // writer lock, no nesting.
        let tx = conn.transaction()?;

        if let Some(existing) = db::get_feed_block_by_pair(&tx, kind, &value)? {
            return Ok(CreateBlockOutcome::Conflict(existing.block_id));
        }

        let now = db::unix_now();
        let block = db::FeedBlock {
            block_id: uuid::Uuid::new_v4().to_string(),
            kind,
            value,
            reason,
            blocked_at: now,
            allowed_group: allowed_group.clone(),
        };
        db::insert_feed_block(&tx, &block)?;

        let event_id = uuid::Uuid::new_v4().to_string();
        let payload = event::FeedBlockedPayload {
            block_id: block.block_id.clone(),
            kind: block.kind,
            value: block.value.clone(),
            reason: block.reason.clone(),
            blocked_at: block.blocked_at,
            allowed_group: block.allowed_group.clone(),
        };
        let payload_json = serde_json::to_string(&payload)?;
        // Issue-SEQ-INTEGRITY — 2026-03-14: sign after insert to include seq.
        let (seq, signed_by, signature) = db::insert_event(
            &tx,
            &event_id,
            &event::EventType::FeedBlocked,
            &payload_json,
            &block.block_id,
            &state2.signer,
            now,
            &[],
        )?;

        tx.commit()?;

        // Build event for fan-out AFTER commit.
        let tagged = format!(r#"{{"type":"feed_blocked","data":{payload_json}}}"#);
        let ev_payload = serde_json::from_str::<event::EventPayload>(&tagged)?;
        let fanout_event = event::Event {
            event_id,
            event_type: event::EventType::FeedBlocked,
            payload: ev_payload,
            subject_guid: block.block_id.clone(),
            signed_by,
            signature,
            seq,
            created_at: now,
            warnings: vec![],
            payload_json,
        };

        Ok(CreateBlockOutcome::Created(block, Box::new(fanout_event)))
    })
    .await?;

    match outcome {
        CreateBlockOutcome::Conflict(block_id) => {
            Ok((StatusCode::CONFLICT, Json(BlockConflictBody { block_id })).into_response())
        }
        CreateBlockOutcome::Created(block, fanout_event) => {
            // Fire-and-forget fan-out, as handle_remove_track does.
            state.push_queue.enqueue(
                &state.db,
                &state.push_client,
                &state.push_subscribers,
                &[*fanout_event],
            );
            Ok((StatusCode::CREATED, Json(block)).into_response())
        }
    }
}

async fn handle_list_blocks(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<ListBlocksResponse>, ApiError> {
    check_admin_token(&headers, &state.admin_token)?;

    let mut blocks = spawn_db(state.db.clone(), db::list_feed_blocks).await?;
    blocks.sort_by_key(|b| b.blocked_at);

    Ok(Json(ListBlocksResponse { blocks }))
}

// ADR 0079 section 3: the operator releases the active hold of one GUID. The
// release sets `released_at` and keeps the row. The table is local to the
// primary, so the release signs no event.
async fn handle_delete_retired_source_hold(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(guid): Path<String>,
) -> Result<StatusCode, ApiError> {
    check_admin_token(&headers, &state.admin_token)?;

    let guid2 = guid.clone();
    let released = spawn_db_mut(state.db.clone(), move |conn| {
        let Some(hold) = db::get_retired_source_hold(conn, &guid2)? else {
            return Ok(None);
        };
        if db::release_retired_source_hold(conn, &guid2, db::unix_now())? {
            Ok(Some(hold))
        } else {
            Ok(None)
        }
    })
    .await?;

    match released {
        Some(hold) => {
            tracing::info!(
                feed_guid = %hold.feed_guid,
                source_url = %hold.source_url,
                "operator released a retired source hold (ADR 0079 section 3)"
            );
            Ok(StatusCode::NO_CONTENT)
        }
        None => Err(ApiError {
            status: StatusCode::NOT_FOUND,
            message: "no active retired source hold for this GUID".into(),
            www_authenticate: None,
        }),
    }
}

async fn handle_delete_block(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(block_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    check_admin_token(&headers, &state.admin_token)?;

    let state2 = Arc::clone(&state);
    let block_id2 = block_id.clone();
    let fanout_event = spawn_db_mut(state.db.clone(), move |conn| {
        let tx = conn.transaction()?;

        if !db::delete_feed_block(&tx, &block_id2)? {
            // No row to remove: drop the transaction (a no-op rollback) and
            // sign nothing.
            return Ok(None);
        }

        let now = db::unix_now();
        let event_id = uuid::Uuid::new_v4().to_string();
        let payload = event::FeedUnblockedPayload {
            block_id: block_id2.clone(),
        };
        let payload_json = serde_json::to_string(&payload)?;
        let (seq, signed_by, signature) = db::insert_event(
            &tx,
            &event_id,
            &event::EventType::FeedUnblocked,
            &payload_json,
            &block_id2,
            &state2.signer,
            now,
            &[],
        )?;

        tx.commit()?;

        let tagged = format!(r#"{{"type":"feed_unblocked","data":{payload_json}}}"#);
        let ev_payload = serde_json::from_str::<event::EventPayload>(&tagged)?;
        let fanout_event = event::Event {
            event_id,
            event_type: event::EventType::FeedUnblocked,
            payload: ev_payload,
            subject_guid: block_id2,
            signed_by,
            signature,
            seq,
            created_at: now,
            warnings: vec![],
            payload_json,
        };

        Ok(Some(fanout_event))
    })
    .await?;

    let Some(fanout_event) = fanout_event else {
        return Err(ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!("block {block_id} not found"),
            www_authenticate: None,
        });
    };

    // Fire-and-forget fan-out, as handle_remove_track does.
    state.push_queue.enqueue(
        &state.db,
        &state.push_client,
        &state.push_subscribers,
        &[fanout_event],
    );

    Ok(StatusCode::NO_CONTENT)
}

// ── PATCH /feeds/{guid} ────────────────────────────────────────────────────
// REST semantics compliant (RFC 7396) — 2026-03-12
// Issue-12 PATCH emits events — 2026-03-13
// Issue-13 PATCH 404 check — 2026-03-13

#[derive(Deserialize)]
struct PatchFeedRequest {
    feed_url: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

/// The result of [`relocate_feed`].
enum RelocateOutcome {
    /// Another record already holds `new_url` as its own stored source URL
    /// (ADR 0052's relocation rule). The caller's transaction commits
    /// nothing.
    Conflict,
    /// The relocation applied. Carries the signed `FeedUpserted` event.
    Relocated(SignedEventRow),
}

/// Relocates `feed_guid` to `new_url` inside the caller's transaction: sets
/// `feed_url`, clears `last_build_date`, `declared_self_url` and
/// `declared_new_feed_url`, and signs one `FeedUpserted` event carrying
/// `reason`. `PATCH /v1/feeds/{guid}` and `POST /v1/feeds/{guid}/copies/resolve`
/// both call this function so a relocation always clears the same fields
/// (ADR 0058 sections 4 and 5; ADR 0052 §2 task 006).
///
/// `declared_self_url` and `declared_new_feed_url` are local to the primary:
/// neither is a field of the `Feed` model, so the `FeedUpserted` event cannot
/// carry them, and a replica never clears its own copy (ADR 0052 section 2
/// owns both columns).
///
/// Returns [`RelocateOutcome::Conflict`] and writes nothing when another
/// record already holds `new_url` as its stored source URL.
///
/// # Errors
///
/// Returns [`db::DbError`] if a query, the update, or event serialization
/// fails.
fn relocate_feed(
    tx: &rusqlite::Transaction,
    feed_guid: &str,
    new_url: &str,
    reason: &str,
    signer: &signing::NodeSigner,
    now: i64,
) -> Result<RelocateOutcome, db::DbError> {
    let conflict: Option<String> = tx
        .query_row(
            "SELECT feed_guid FROM feeds WHERE feed_url = ?1 AND feed_guid <> ?2",
            params![new_url, feed_guid],
            |row| row.get(0),
        )
        .optional()?;
    if conflict.is_some() {
        return Ok(RelocateOutcome::Conflict);
    }

    let old_url: String = tx
        .query_row(
            "SELECT feed_url FROM feeds WHERE feed_guid = ?1",
            params![feed_guid],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| {
            db::DbError::Other(format!("feed {feed_guid} vanished before relocation"))
        })?;

    tx.execute(
        "UPDATE feeds SET feed_url = ?1, last_build_date = NULL, feed_host = ?3 \
         WHERE feed_guid = ?2",
        params![new_url, feed_guid, db::feed_host_of(new_url)],
    )?;
    // ADR 0058 section 5: cleared in the same transaction as feed_url, so
    // the next body from new_url applies with no stale rule and records its
    // own self link.
    db::set_declared_self_url(tx, feed_guid, None)?;
    // ADR 0052 section 2, task 006: a stale new-feed-url declaration must
    // not point back at a URL the record just left.
    db::clear_declared_new_feed_url(tx, feed_guid)?;
    // ADR 0083 section 4: an operator relocation keeps the old URL as a left
    // URL, removes the new URL, marks the arrival tag as pending and sets the
    // count of returns to zero.
    db::write_relocation_state(tx, feed_guid, &old_url, new_url)?;

    let feed = db::get_feed_by_guid(tx, feed_guid)?
        .ok_or_else(|| db::DbError::Other(format!("feed {feed_guid} vanished after relocation")))?;

    let event_id = uuid::Uuid::new_v4().to_string();
    let payload = event::FeedUpsertedPayload {
        feed,
        reason: Some(reason.to_string()),
    };
    let payload_json = serde_json::to_string(&payload)?;
    // Issue-SEQ-INTEGRITY — 2026-03-14: sign after insert to include seq.
    let (seq, signed_by, signature) = db::insert_event(
        tx,
        &event_id,
        &event::EventType::FeedUpserted,
        &payload_json,
        feed_guid,
        signer,
        now,
        &[],
    )?;

    Ok(RelocateOutcome::Relocated(SignedEventRow {
        row: db::EventRow {
            event_id,
            event_type: event::EventType::FeedUpserted,
            payload_json,
            subject_guid: feed_guid.to_string(),
            created_at: now,
            warnings: vec![],
        },
        seq,
        signed_by,
        signature,
    }))
}

async fn handle_patch_feed(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    Json(req): Json<PatchFeedRequest>,
) -> Result<StatusCode, ApiError> {
    let state2 = Arc::clone(&state);
    let guid2 = guid.clone();
    // Mutex safety compliant — 2026-03-12
    // Finding-2 atomic mutation+event — 2026-03-13
    let result =
        tokio::task::spawn_blocking(move || -> Result<Option<Vec<event::Event>>, ApiError> {
            let mut conn = state2.db.writer().lock().map_err(|_poison| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "database mutex poisoned".into(),
                www_authenticate: None,
            })?;

            // Auth inside lock scope: keeps auth and DB write under one lock.
            check_admin_token(&headers, &state2.admin_token)?;

            // Issue-13 PATCH 404 check — 2026-03-13
            // Look up the feed — 404 if not found.
            db::get_feed_by_guid(&conn, &guid2)
                .map_err(ApiError::from)?
                .ok_or_else(|| ApiError {
                    status: StatusCode::NOT_FOUND,
                    message: format!("feed {guid2} not found"),
                    www_authenticate: None,
                })?;

            let Some(new_url) = &req.feed_url else {
                return Ok(None);
            };

            // ADR 0058 section 5: a relocation by feed_url needs a reason.
            let reason = req.reason.as_deref().unwrap_or("").trim();
            if reason.is_empty() {
                return Err(ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "reason must not be empty when patching feed_url".into(),
                    www_authenticate: None,
                });
            }

            // Wrap mutation + event insert in a single transaction.
            // Issue-CHECKED-TX — 2026-03-16: conn is freshly acquired from writer lock, no nesting.
            let tx = conn
                .transaction()
                .map_err(|e| ApiError::from(db::DbError::from(e)))?;

            let now = db::unix_now();
            let signed = match relocate_feed(&tx, &guid2, new_url, reason, &state2.signer, now)
                .map_err(ApiError::from)?
            {
                RelocateOutcome::Conflict => {
                    return Err(ApiError {
                        status: StatusCode::CONFLICT,
                        message: format!("{new_url} is already the source URL of another record"),
                        www_authenticate: None,
                    });
                }
                RelocateOutcome::Relocated(signed) => signed,
            };

            tx.commit()
                .map_err(|e| ApiError::from(db::DbError::from(e)))?;

            Ok(Some(vec![signed_row_to_event(signed)?]))
        })
        .await
        .map_err(|e| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("internal task panic: {e}"),
            www_authenticate: None,
        })?;

    let fanout_events = result?;

    // Fire-and-forget fan-out.
    if let Some(events) = fanout_events
        && !events.is_empty()
    {
        // Issue-SSE-PUBLISH — 2026-03-14
        publish_events_to_sse(&state.sse_registry, &events);

        state.push_queue.enqueue(
            &state.db,
            &state.push_client,
            &state.push_subscribers,
            &events,
        );
    }

    Ok(StatusCode::NO_CONTENT)
}

// ── POST /v1/feeds/{guid}/copies/resolve ────────────────────────────────────
// ADR 0058 sections 4 and 5: the operator keeps the source or relocates the
// record. Admin token only, following the handle_create_block pattern of one
// signed event and a post-commit fan-out.

/// Request body for `POST /v1/feeds/{guid}/copies/resolve`.
#[derive(Deserialize)]
struct ResolveCopyRequest {
    url: String,
    decision: String,
    reason: String,
}

/// Response body for a resolved copy: the IDs of every event the resolution
/// signed, in the order they were signed. `relocate` signs a `FeedUpserted`
/// and a `FeedCopyResolved`; `keep_source` signs only the latter.
#[derive(Serialize, utoipa::ToSchema)]
struct ResolveCopyResponse {
    event_ids: Vec<String>,
}

/// The result of the resolve transaction, decided before any fan-out.
enum ResolveCopyOutcome {
    /// `feed_guid` names no record, or the record has no `feed_copies` row
    /// at the given `url`.
    NotFound,
    /// `decision` was `relocate`, and another record already holds `url` as
    /// its own stored source URL. Nothing was written.
    Conflict,
    /// The resolution applied. Carries every signed event for fan-out.
    Resolved {
        event_ids: Vec<String>,
        events: Vec<SignedEventRow>,
    },
}

#[expect(
    clippy::too_many_lines,
    reason = "one transaction covers both the optional relocation and the FeedCopyResolved event, following the handle_create_block pattern"
)]
async fn handle_resolve_copy(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    Json(req): Json<ResolveCopyRequest>,
) -> Result<Response, ApiError> {
    check_admin_token(&headers, &state.admin_token)?;

    let reason = req.reason.trim().to_string();
    if reason.is_empty() {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "reason must not be empty".into(),
            www_authenticate: None,
        });
    }
    if req.decision != "keep_source" && req.decision != "relocate" {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "decision must be \"keep_source\" or \"relocate\", got {:?}",
                req.decision
            ),
            www_authenticate: None,
        });
    }

    let decision = req.decision.clone();
    let url = req.url.clone();
    let guid2 = guid.clone();
    let state2 = Arc::clone(&state);
    let outcome = spawn_db_mut(state.db.clone(), move |conn| {
        let tx = conn.transaction()?;

        if db::get_feed_by_guid(&tx, &guid2)?.is_none() {
            return Ok(ResolveCopyOutcome::NotFound);
        }
        let Some(row) = db::get_feed_copy(&tx, &guid2, &url)? else {
            return Ok(ResolveCopyOutcome::NotFound);
        };

        let now = db::unix_now();
        let mut event_ids = Vec::new();
        let mut events = Vec::new();

        // ADR 0058 section 4: `relocate` clears the section 5 fields in the
        // same transaction as the resolution, using the row's own URL.
        if decision == "relocate" {
            match relocate_feed(&tx, &guid2, &row.url, &reason, &state2.signer, now)? {
                RelocateOutcome::Conflict => return Ok(ResolveCopyOutcome::Conflict),
                RelocateOutcome::Relocated(signed) => {
                    event_ids.push(signed.row.event_id.clone());
                    events.push(signed);
                }
            }
        }

        // The resolution names the row's own summary_digest and remote_items_digest
        // — not recomputed ones — so it holds until that summary next changes
        // (ADR 0058 §4, §1d).
        let event_id = uuid::Uuid::new_v4().to_string();
        let payload = event::FeedCopyResolvedPayload {
            feed_guid: guid2.clone(),
            url: row.url.clone(),
            decision: decision.clone(),
            reason: reason.clone(),
            resolved_at: now,
            resolved_digest: row.summary_digest.clone(),
            resolved_remote_items_digest: row.remote_items_digest.clone(),
        };
        let payload_json = serde_json::to_string(&payload)?;
        let (seq, signed_by, signature) = db::insert_event(
            &tx,
            &event_id,
            &event::EventType::FeedCopyResolved,
            &payload_json,
            &guid2,
            &state2.signer,
            now,
            &[],
        )?;
        db::set_feed_copy_resolution(
            &tx,
            &guid2,
            &row.url,
            &decision,
            &reason,
            now,
            &row.summary_digest,
            row.remote_items_digest.as_deref(),
        )?;

        tx.commit()?;

        event_ids.push(event_id.clone());
        events.push(SignedEventRow {
            row: db::EventRow {
                event_id,
                event_type: event::EventType::FeedCopyResolved,
                payload_json,
                subject_guid: guid2.clone(),
                created_at: now,
                warnings: vec![],
            },
            seq,
            signed_by,
            signature,
        });

        Ok(ResolveCopyOutcome::Resolved { event_ids, events })
    })
    .await?;

    match outcome {
        ResolveCopyOutcome::NotFound => Err(ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!("feed {guid} not found, or it has no copy at that url"),
            www_authenticate: None,
        }),
        ResolveCopyOutcome::Conflict => Err(ApiError {
            status: StatusCode::CONFLICT,
            message: "the copy's url is already the source URL of another record".into(),
            www_authenticate: None,
        }),
        ResolveCopyOutcome::Resolved { event_ids, events } => {
            let fanout_events = events
                .into_iter()
                .map(signed_row_to_event)
                .collect::<Result<Vec<_>, _>>()?;

            // Fire-and-forget fan-out, as handle_create_block does.
            publish_events_to_sse(&state.sse_registry, &fanout_events);
            state.push_queue.enqueue(
                &state.db,
                &state.push_client,
                &state.push_subscribers,
                &fanout_events,
            );

            Ok((StatusCode::OK, Json(ResolveCopyResponse { event_ids })).into_response())
        }
    }
}

// ── PATCH /tracks/{guid} ───────────────────────────────────────────────────
// REST semantics compliant (RFC 7396) — 2026-03-12
// Issue-12 PATCH emits events — 2026-03-13
// Issue-13 PATCH 404 check — 2026-03-13

#[derive(Deserialize)]
struct PatchTrackRequest {
    enclosure_url: Option<String>,
}

enum PatchTrackOutcome {
    NoContent,
    Updated(Vec<event::Event>),
    Conflict(Vec<AmbiguousTrackGuidCandidate>),
}

fn ambiguous_track_candidates_for_tracks(
    tracks: &[model::Track],
) -> Vec<AmbiguousTrackGuidCandidate> {
    tracks
        .iter()
        .map(|track| AmbiguousTrackGuidCandidate {
            feed_guid: track.feed_guid.clone(),
            href: canonical_track_href(&track.feed_guid, &track.track_guid),
        })
        .collect()
}

fn patch_resolved_track(
    conn: &mut rusqlite::Connection,
    headers: &HeaderMap,
    state: &AppState,
    track: &model::Track,
    track_guid: &str,
    req: &PatchTrackRequest,
) -> Result<PatchTrackOutcome, ApiError> {
    check_admin_token(headers, &state.admin_token)?;

    let Some(new_url) = &req.enclosure_url else {
        return Ok(PatchTrackOutcome::NoContent);
    };

    // Wrap mutation + event insert in a single transaction.
    // Issue-CHECKED-TX — 2026-03-16: conn is freshly acquired from writer lock, no nesting.
    let tx = conn
        .transaction()
        .map_err(|e| ApiError::from(db::DbError::from(e)))?;

    tx.execute(
        "UPDATE tracks SET enclosure_url = ?1 WHERE feed_guid = ?2 AND track_guid = ?3",
        params![new_url, track.feed_guid, track_guid],
    )
    .map_err(|e| ApiError::from(db::DbError::from(e)))?;

    // Issue-12 PATCH emits events — 2026-03-13
    // Re-read the track after the update to capture current state.
    let updated_track = db::get_track_for_feed(&tx, &track.feed_guid, track_guid)
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("track {track_guid} vanished after update"),
            www_authenticate: None,
        })?;

    // Look up payment routes and value-time splits.
    let routes = db::get_payment_routes_for_feed_track(&tx, &track.feed_guid, track_guid)
        .map_err(ApiError::from)?;
    let value_time_splits =
        db::get_value_time_splits_for_feed_track(&tx, &track.feed_guid, track_guid)
            .map_err(ApiError::from)?;

    // Build and sign a TrackUpserted event.
    let now = db::unix_now();
    let event_id = uuid::Uuid::new_v4().to_string();
    let payload = event::TrackUpsertedPayload {
        track: updated_track,
        routes,
        value_time_splits,
    };
    let payload_json = serde_json::to_string(&payload).map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("failed to serialize TrackUpserted payload: {e}"),
        www_authenticate: None,
    })?;
    // Issue-SEQ-INTEGRITY — 2026-03-14: sign after insert to include seq.
    let (seq, signed_by, signature) = db::insert_event(
        &tx,
        &event_id,
        &event::EventType::TrackUpserted,
        &payload_json,
        track_guid,
        &state.signer,
        now,
        &[],
    )
    .map_err(ApiError::from)?;

    tx.commit()
        .map_err(|e| ApiError::from(db::DbError::from(e)))?;

    // Build event for fan-out AFTER commit.
    let tagged = format!(r#"{{"type":"track_upserted","data":{payload_json}}}"#);
    let ev_payload =
        serde_json::from_str::<event::EventPayload>(&tagged).map_err(|e| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("failed to deserialize TrackUpserted event for fan-out: {e}"),
            www_authenticate: None,
        })?;

    let fanout_event = event::Event {
        event_id,
        event_type: event::EventType::TrackUpserted,
        payload: ev_payload,
        subject_guid: track_guid.to_string(),
        signed_by,
        signature,
        seq,
        created_at: now,
        warnings: vec![],
        payload_json,
    };

    Ok(PatchTrackOutcome::Updated(vec![fanout_event]))
}

async fn handle_patch_track(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    Json(req): Json<PatchTrackRequest>,
) -> Result<Response, ApiError> {
    let state2 = Arc::clone(&state);
    let guid2 = guid.clone();
    // Mutex safety compliant — 2026-03-12
    // Finding-2 atomic mutation+event — 2026-03-13
    let result = tokio::task::spawn_blocking(move || -> Result<PatchTrackOutcome, ApiError> {
        let mut conn = state2.db.writer().lock().map_err(|_poison| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "database mutex poisoned".into(),
            www_authenticate: None,
        })?;

        let tracks = db::get_tracks_by_guid(&conn, &guid2).map_err(ApiError::from)?;
        let Some(track) = tracks.first() else {
            return Err(ApiError {
                status: StatusCode::NOT_FOUND,
                message: format!("track {guid2} not found"),
                www_authenticate: None,
            });
        };
        if tracks.len() > 1 {
            return Ok(PatchTrackOutcome::Conflict(
                ambiguous_track_candidates_for_tracks(&tracks),
            ));
        }

        patch_resolved_track(&mut conn, &headers, &state2, track, &guid2, &req)
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })?;

    match result? {
        PatchTrackOutcome::NoContent => Ok(StatusCode::NO_CONTENT.into_response()),
        PatchTrackOutcome::Updated(events) => {
            publish_events_to_sse(&state.sse_registry, &events);

            state.push_queue.enqueue(
                &state.db,
                &state.push_client,
                &state.push_subscribers,
                &events,
            );

            Ok(StatusCode::NO_CONTENT.into_response())
        }
        PatchTrackOutcome::Conflict(candidates) => {
            Ok(ambiguous_track_guid_response(&guid, candidates))
        }
    }
}

async fn handle_patch_feed_track(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((feed_guid, track_guid)): Path<(String, String)>,
    Json(req): Json<PatchTrackRequest>,
) -> Result<Response, ApiError> {
    let state2 = Arc::clone(&state);
    let feed_guid2 = feed_guid.clone();
    let track_guid2 = track_guid.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<PatchTrackOutcome, ApiError> {
        let mut conn = state2.db.writer().lock().map_err(|_poison| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "database mutex poisoned".into(),
            www_authenticate: None,
        })?;

        let track = db::get_track_for_feed(&conn, &feed_guid2, &track_guid2)
            .map_err(ApiError::from)?
            .ok_or_else(|| ApiError {
                status: StatusCode::NOT_FOUND,
                message: format!("track {track_guid2} not found in feed {feed_guid2}"),
                www_authenticate: None,
            })?;

        patch_resolved_track(&mut conn, &headers, &state2, &track, &track_guid2, &req)
    })
    .await
    .map_err(|e| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })?;

    match result? {
        PatchTrackOutcome::NoContent => Ok(StatusCode::NO_CONTENT.into_response()),
        PatchTrackOutcome::Updated(events) => {
            publish_events_to_sse(&state.sse_registry, &events);

            state.push_queue.enqueue(
                &state.db,
                &state.push_client,
                &state.push_subscribers,
                &events,
            );

            Ok(StatusCode::NO_CONTENT.into_response())
        }
        PatchTrackOutcome::Conflict(candidates) => {
            Ok(ambiguous_track_guid_response(&track_guid, candidates))
        }
    }
}

// ── OpenAPI schema registration (ADR 0044) ──────────────────────────────────

/// A named `OpenAPI` schema, paired for insertion into `components.schemas`.
type SchemaEntry = (
    String,
    utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
);

/// Pushes `T`'s own schema, plus every schema `T` references, onto `schemas`.
fn register_schema<T: ToSchema>(schemas: &mut Vec<SchemaEntry>) {
    schemas.push((T::name().into_owned(), T::schema()));
    T::schemas(schemas);
}

/// Schemas for every documented JSON response this module returns.
///
/// Read by `openapi::spec_value` to fill `components.schemas`. No response
/// references these schemas yet (ADR 0044 task 001); a later task adds that.
pub(crate) fn response_schemas() -> Vec<SchemaEntry> {
    let mut schemas = Vec::new();
    register_schema::<AmbiguousTrackGuidBody>(&mut schemas);
    register_schema::<BlockConflictBody>(&mut schemas);
    register_schema::<ErrorBody>(&mut schemas);
    register_schema::<SearchFilterErrorBody>(&mut schemas);
    register_schema::<NodeInfoResponse>(&mut schemas);
    register_schema::<ListBlocksResponse>(&mut schemas);
    register_schema::<ResolveCopyResponse>(&mut schemas);
    register_schema::<AdmissionUpdateResponse>(&mut schemas);
    register_schema::<UnlistedAdmissionFeed>(&mut schemas);
    register_schema::<db::FeedBlock>(&mut schemas);
    schemas
}
