// Rust guideline compliant (M-APP-ERROR, M-MODULE-DOCS) — 2026-03-09

//! Node-to-node sync protocol types.
//!
//! [`SyncEventsResponse`] is returned by `GET /sync/events` for incremental
//! polling. [`ReconcileRequest`] / [`ReconcileResponse`] implement a
//! negentropy-style set-difference handshake used when a community node
//! rejoins after downtime: the node sends what it has, the primary returns
//! what it is missing and flags any event IDs unknown to the primary.

use crate::event::Event;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Response for `GET /sync/events?after_seq={n}&limit={m}`.
/// Community nodes poll this to stay current.
#[derive(Debug, Serialize, Deserialize)]
pub struct SyncEventsResponse {
    pub events: Vec<Event>,
    pub has_more: bool,
    pub next_seq: i64,
}

/// Body for `POST /sync/reconcile`.
///
/// Implements a negentropy-style set-difference handshake.  The community node
/// sends the event IDs it already holds (`have`) and the sequence cursor it
/// diverged from (`since_seq`); the primary returns only what the node is
/// missing and flags anything in `have` that the primary does not recognise.
#[derive(Debug, Deserialize)]
pub struct ReconcileRequest {
    pub node_pubkey: String,
    pub have: Vec<EventRef>,
    pub since_seq: i64,
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct EventRef {
    pub event_id: String,
    pub seq: i64,
}

// Finding-5 reconcile pagination — 2026-03-13
/// Response to `POST /sync/reconcile`.
///
/// Pagination contract: callers should loop calling reconcile with increasing
/// `since_seq` (set to `next_seq` from the previous response) until
/// `has_more` is `false`.
#[derive(Debug, Serialize)]
pub struct ReconcileResponse {
    /// Events the requesting node is missing; the node should apply these in order.
    pub send_to_node: Vec<Event>,
    /// Event refs the node reported that the primary does not recognise.
    ///
    /// A non-empty list is an anomaly: it means the node has events that never
    /// passed through this primary, which should not happen in normal operation
    /// and warrants investigation (e.g. data corruption or a rogue writer).
    pub unknown_to_us: Vec<EventRef>,
    /// `true` when the result was truncated and more events exist beyond `next_seq`.
    /// Callers should re-call reconcile with `since_seq = next_seq` to continue.
    pub has_more: bool,
    /// Sequence number the caller should use as `since_seq` in the next reconcile
    /// request to continue pagination. When `has_more` is `false`, this is the
    /// highest seq seen (or the original `since_seq` if no events were found).
    pub next_seq: i64,
}

/// Body for `POST /sync/push` sent by the primary to peer community nodes.
#[derive(Debug, Serialize, Deserialize)]
pub struct PushRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_seq: Option<i64>,
    pub events: Vec<Event>,
}

/// Response from `POST /sync/push` on community nodes.
#[derive(Debug, Serialize, Deserialize)]
pub struct PushResponse {
    pub applied: usize,
    pub rejected: usize,
    pub duplicate: usize,
}

/// Body for `POST /sync/register` sent by community nodes to the primary.
#[derive(Debug, Deserialize, Serialize)]
pub struct RegisterRequest {
    pub node_pubkey: String,
    pub node_url: String,
    #[serde(default)]
    pub signed_at: Option<i64>,
    #[serde(default)]
    pub signature: Option<String>,
}

/// Canonical payload signed by a community node when registering its push URL.
#[derive(Debug, Serialize)]
pub struct RegisterSigningPayload<'a> {
    pub node_pubkey: &'a str,
    pub node_url: &'a str,
    pub signed_at: i64,
}

/// Response from `POST /sync/register` on the primary.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct RegisterResponse {
    pub ok: bool,
}

/// Entry in the `GET /sync/peers` response.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PeerEntry {
    pub node_pubkey: String,
    pub node_url: String,
    pub last_push_at: Option<i64>,
}

/// Response from `GET /sync/peers` on the primary.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PeersResponse {
    pub nodes: Vec<PeerEntry>,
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

/// Schemas for the documented `/sync/*` JSON responses this module returns.
///
/// `SyncEventsResponse` and `ReconcileResponse` are not included: both carry
/// [`Event`], whose payload spans the full `model` and `event` type graphs.
/// See the ADR 0044 task 001 report for the unresolved-concerns note.
///
/// Read by `openapi::spec_value` to fill `components.schemas`. No response
/// references these schemas yet (ADR 0044 task 001); a later task adds that.
pub(crate) fn response_schemas() -> Vec<SchemaEntry> {
    let mut schemas = Vec::new();
    register_schema::<RegisterResponse>(&mut schemas);
    register_schema::<PeersResponse>(&mut schemas);
    schemas
}
