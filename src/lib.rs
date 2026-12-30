#![recursion_limit = "256"]

//! Stophammer: a decentralised music feed index with value-for-value (V4V) verification.
//!
//! Stophammer ingests podcast-namespace RSS feeds, validates them through a
//! configurable [`verify::VerifierChain`], persists canonical feed/track/artist
//! data, and replicates it to community nodes via a signed event log.
//!
//! # Module layout
//!
//! | Module | Responsibility |
//! |---|---|
//! | [`api`] | Axum HTTP router, handlers, and shared application state |
//! | [`apply`] | Idempotent application of signed events to the local database |
//! | [`community`] | Community (replica) node sync, push-receive, and primary registration |
//! | [`db`] | `SQLite` schema, queries, and connection helpers |
//! | [`event`] | Signed event envelope and serialisation |
//! | [`ingest`] | Crawler submission types (`IngestFeedRequest` / `IngestResponse`) |
//! | [`live`] | Pure ingest rules for a live item (ADR 0064 section 4) |
//! | [`model`] | Core domain types: `Artist`, `Feed`, `Track`, `PaymentRoute`, etc. |
//! | [`quality`] | Feed quality scoring heuristics |
//! | [`query`] | Read-only query routes (`/v1/feeds`, `/v1/tracks`, etc.) |
//! | [`search`] | Full-text search via `SQLite` FTS5 |
//! | [`signing`] | Ed25519 node identity key management |
//! | [`sync`] | Event log pagination and push/pull sync protocol |
//! | [`tls`] | Automatic TLS via ACME (Let's Encrypt) |
//! | [`verify`] | Feed-ingest verification pipeline and `VerifierChain` |
//! | [`verifiers`] | Built-in verifier implementations (plugin pattern) |
//!
//! # Key entry points
//!
//! - **Primary mode**: `main::run_primary` builds the full router from [`api::build_router`].
//! - **Community mode**: `main::run_community` builds a read-only router merged
//!   with [`community::build_community_push_router`].
//! - **Verification**: [`verify::build_chain`] assembles the chain from env config.

/// The `User-Agent` of each HTTP request that the node sends. Some hosts
/// refuse a request with no `User-Agent`.
/// It keeps the form `name/version` of musicindex ADR 0083 R-VERSION-6.
pub const USER_AGENT: &str = concat!("stophammer/", env!("CARGO_PKG_VERSION"));

/// The build values of this node: the version, the git revision and the build
/// time (musicindex ADR 0083 R-VERSION-1). `build.rs` gives the git revision
/// and the build time to the compiler.
pub const BUILD_INFO: musicindex_build_info::BuildInfo =
    musicindex_build_info::build_info!("stophammer");

/// The URL of the source of this node (ADR 0131 §1). It comes from
/// `repository` in `Cargo.toml`.
pub const SOURCE_URL: &str = env!("CARGO_PKG_REPOSITORY");

pub mod api;
pub mod apply;
pub mod blocks;
pub mod community;
pub mod db;
pub mod db_pool;
pub mod event;
pub mod event_log;
pub mod ingest;
pub mod live;
pub mod medium;
pub mod model;
pub mod music_podcast;
pub mod node_mediums;
pub mod openapi;
pub mod podcast_plays;
mod problems;
pub mod quality;
pub mod query;
pub mod request_timing;
pub mod search;
pub mod signing;
pub mod sse;
pub mod sync;
pub mod tls;
pub mod verifiers;
pub mod verify;
