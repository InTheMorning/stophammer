// Rust guideline compliant (M-APP-ERROR, M-MODULE-DOCS) — 2026-03-09

//! Crawler-facing request and response types for `POST /ingest/feed`.
//!
//! [`IngestFeedRequest`] carries the raw crawl result including the content
//! hash used for change detection, optional parsed [`IngestFeedData`], and the
//! crawl token that gates access. [`IngestResponse`] reports whether the
//! submission was accepted, any verifier warnings, and the IDs of events emitted.

use crate::model::{RouteType, ValueTimeSplitForm};
use serde::{Deserialize, Serialize};
use utoipa::{PartialSchema, ToSchema};

/// Full crawler submission for `POST /ingest/feed`.
///
/// `crawl_token` is checked by [`verify::VerifierChain::authenticate`] before
/// any DB access occurs (ADR 0051 section 4).  `feed_data` is `None` when the crawler could not parse
/// the feed (e.g. HTTP error); the verifier chain still runs so the error can
/// be recorded.
#[derive(Debug, Deserialize)]
pub struct IngestFeedRequest {
    pub canonical_url: String,
    /// Original URL before any redirect following; used in crawl-log auditing.
    pub source_url: String,
    pub crawl_token: String,
    /// HTTP status returned by the crawler; stored for dead-feed detection.
    pub http_status: u16,
    pub content_hash: String,
    pub feed_data: Option<IngestFeedData>,
    /// The episodes whose chapter titles the crawler knows (ADR 0136 §4).
    #[serde(default)]
    pub chapter_titles: Vec<IngestEpisodeChapterTitles>,
    /// Parser error for a successful response whose body does not parse (ADR 0121 §1).
    #[serde(default)]
    pub parse_error: Option<String>,
    /// When true, skip the content-hash dedup check and re-ingest unconditionally.
    #[serde(default)]
    pub force_reingest: bool,
    /// Each hop the crawler followed from `source_url` to `canonical_url`, in
    /// order (ADR 0052 section 2). Empty when the crawler followed no
    /// redirect, or when it predates this field. `#[serde(default)]` lets an
    /// older crawler send none.
    #[serde(default)]
    pub redirects: Vec<RedirectHop>,
}

/// The chapter titles for the last item with this track GUID (ADR 0136 §4)
#[derive(Debug, Deserialize)]
pub struct IngestEpisodeChapterTitles {
    pub track_guid: String,
    pub titles: Vec<IngestChapterTitle>,
}

/// The chapter title at one position in the episode split list
#[derive(Debug, Deserialize)]
pub struct IngestChapterTitle {
    pub position: usize,
    pub title: String,
}

impl IngestFeedRequest {
    /// The URL that the node records for this delivery (ADR 0117 §1).
    ///
    /// Gives `canonical_url` when each hop of [`Self::redirects`] is `301`
    /// or `308`, or when the list is empty. Gives `source_url` when one hop
    /// is `302`, `307` or another status. The target of a temporary redirect
    /// is delivery only (ADR 0052 §2), and it can be a signed URL that
    /// expires.
    #[must_use]
    pub fn recorded_url(&self) -> &str {
        if self
            .redirects
            .iter()
            .all(|hop| hop.status == 301 || hop.status == 308)
        {
            &self.canonical_url
        } else {
            &self.source_url
        }
    }
}

/// One redirect hop the crawler followed while fetching a feed (ADR 0052
/// section 2).
///
/// `status` is the HTTP status of the hop: `301` and `308` are permanent, so
/// a chain of only those hops can move the record's source URL. A `302` or
/// `307` hop is delivery only.
#[derive(Debug, Deserialize)]
pub struct RedirectHop {
    pub url: String,
    pub status: u16,
}

/// Parsed feed content supplied by the crawler when the fetch succeeded.
#[derive(Debug, Deserialize)]
pub struct IngestFeedData {
    pub feed_guid: String,
    pub title: String,
    pub description: Option<String>,
    pub image_url: Option<String>,
    pub language: Option<String>,
    pub explicit: bool,
    pub itunes_type: Option<String>,
    pub raw_medium: Option<String>,
    pub author_name: Option<String>,
    pub owner_name: Option<String>,
    /// Publication date of the feed channel; drives `newest_item_at` tracking.
    pub pub_date: Option<i64>,
    /// Channel `lastBuildDate`: the time the feed file was generated.
    ///
    /// This is not a release date. ADR 0043 owns that distinction.
    #[serde(default)]
    pub last_build_date: Option<i64>,
    #[serde(default)]
    pub date_warnings: Vec<IngestDateWarning>,
    /// Channel `itunes:new-feed-url`: the URL the source body names as its
    /// successor (ADR 0052 section 2). Only an ingest in the update or
    /// new-feed case stores this value.
    #[serde(default)]
    pub new_feed_url: Option<String>,
    /// Channel `podcast:locked`. A source fact only; it grants nothing in
    /// this index (ADR 0052 section 3).
    #[serde(default)]
    pub locked: Option<bool>,
    /// The `owner` attribute of `podcast:locked`. A source fact only (ADR
    /// 0052 section 3).
    #[serde(default)]
    pub locked_owner: Option<String>,
    /// Feed-level `podcast:remoteItem` references to artist/publisher feeds.
    #[serde(default)]
    pub remote_items: Vec<IngestRemoteFeedRef>,
    /// Feed references in channel `podcast:podroll` tags (ADR 0107).
    #[serde(default)]
    pub podroll: Vec<IngestRemoteFeedRef>,
    /// Feed-level contributor claims from `podcast:person`.
    #[serde(default)]
    pub persons: Vec<IngestPerson>,
    /// Feed-level staged identity claims from typed metadata such as `podcast:txt`.
    #[serde(default)]
    pub entity_ids: Vec<IngestEntityId>,
    /// Feed-level typed links such as websites or self-feed URLs.
    #[serde(default)]
    pub links: Vec<IngestLink>,
    /// Feed-level `podcast:value` recipients. Tracks that have no payment
    /// routes of their own fall back to these at play time.
    #[serde(default)]
    pub feed_payment_routes: Vec<IngestPaymentRoute>,
    /// Parsed live items that should be staged in `live_events` until promoted.
    #[serde(default)]
    pub live_items: Vec<IngestLiveItemData>,
    /// Channel-level `podcast:block` tags. The node applies ADR 0057 rules to
    /// these tags. An older crawler sends no field, and the node applies no rule.
    #[serde(default)]
    pub blocks: Vec<IngestBlockTag>,
    #[serde(default)]
    pub tracks: Vec<IngestTrackData>,
}

/// One `podcast:block` tag parsed from the feed channel.
///
/// The `id` attribute is optional and names a platform slug. The `value` is
/// `"yes"` or `"no"` (or other text that the parser preserves). The node
/// compares both fields with no case sensitivity after trimming, per ADR 0057
/// section 2.
#[derive(Debug, Clone, Deserialize)]
pub struct IngestBlockTag {
    /// The `id` attribute of the tag, trimmed. An empty attribute gives `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The text content of the tag, trimmed. The case is preserved on read,
    /// but comparisons use lowercase.
    pub value: String,
}

/// A warning about an RSS date (ADR 0138).
#[derive(Debug, Deserialize)]
pub struct IngestDateWarning {
    pub field: String,
    pub fault: String,
    pub text: String,
}

/// Per-episode data within an [`IngestFeedData`] submission.
#[derive(Debug, Deserialize)]
pub struct IngestTrackData {
    pub track_guid: String,
    pub title: String,
    pub pub_date: Option<i64>,
    #[serde(default)]
    pub date_warnings: Vec<IngestDateWarning>,
    pub duration_secs: Option<i64>,
    pub image_url: Option<String>,
    pub language: Option<String>,
    pub enclosure_url: Option<String>,
    pub enclosure_type: Option<String>,
    pub enclosure_bytes: Option<i64>,
    #[serde(default)]
    pub alternate_enclosures: Vec<IngestAlternateEnclosure>,
    pub track_number: Option<i64>,
    pub season: Option<i64>,
    pub explicit: bool,
    pub description: Option<String>,
    /// Per-track author override — some feeds have different artist per track
    pub author_name: Option<String>,
    /// Per-track remote item references (e.g. publisher).
    #[serde(default)]
    pub remote_items: Vec<IngestRemoteFeedRef>,
    #[serde(default)]
    pub persons: Vec<IngestPerson>,
    #[serde(default)]
    pub entity_ids: Vec<IngestEntityId>,
    #[serde(default)]
    pub links: Vec<IngestLink>,
    #[serde(default)]
    pub payment_routes: Vec<IngestPaymentRoute>,
    #[serde(default)]
    pub value_time_splits: Vec<IngestValueTimeSplit>,
    #[serde(default)]
    pub transcripts: Vec<IngestTranscript>,
}

#[derive(Debug, Deserialize)]
pub struct IngestRemoteFeedRef {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub group_name: Option<String>,
    pub position: i64,
    pub medium: Option<String>,
    pub remote_feed_guid: String,
    pub remote_feed_url: Option<String>,
    /// Raw `rel` attribute of the `podcast:remoteItem` element.
    ///
    /// The Podcast Namespace does not define `rel` on `podcast:remoteItem`,
    /// so this value is non-standard.
    #[serde(default)]
    pub rel: Option<String>,
    /// The `itemGuid` of the track this entry names, if the entry is a
    /// track entry. ADR 0060 §1. A crawler that does not send it sends null.
    #[serde(default)]
    pub item_guid: Option<String>,
    /// The `title` of the track this entry names, if the entry is a
    /// track entry. ADR 0060 §1. A crawler that does not send it sends null.
    #[serde(default)]
    pub item_title: Option<String>,
    /// True when this is the publisher of the album, false for credits.
    ///
    /// Stophammer ADR 0069 §3 owns this field. An older crawler sends no field,
    /// and each item stays `podcast_remote_item`. The node maps this field to
    /// the `source` column of `feed_remote_items_raw`.
    #[serde(default)]
    pub publisher_reference: bool,
}

/// One live value from the crawler (ADR 0125 section 2)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestLiveValue {
    pub uri: String,
    pub protocol: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct IngestLiveItemData {
    pub live_item_guid: String,
    pub title: String,
    pub status: String,
    pub start_at: Option<i64>,
    pub end_at: Option<i64>,
    pub content_link: Option<String>,
    pub pub_date: Option<i64>,
    #[serde(default)]
    pub date_warnings: Vec<IngestDateWarning>,
    pub duration_secs: Option<i64>,
    pub image_url: Option<String>,
    pub language: Option<String>,
    pub enclosure_url: Option<String>,
    pub enclosure_type: Option<String>,
    pub enclosure_bytes: Option<i64>,
    #[serde(default)]
    pub alternate_enclosures: Vec<IngestAlternateEnclosure>,
    pub track_number: Option<i64>,
    pub season: Option<i64>,
    pub explicit: bool,
    pub description: Option<String>,
    pub author_name: Option<String>,
    /// The relay `uri` of the `podcast:liveValue` element (ADR 0064 §3). A
    /// crawler that predates this field sends no such field, so an old
    /// payload still decodes.
    #[serde(default)]
    pub live_value_uri: Option<String>,
    /// The relay `protocol` of the `podcast:liveValue` element (ADR 0064 §3).
    /// A crawler that predates this field sends no such field, so an old
    /// payload still decodes.
    #[serde(default)]
    pub live_value_protocol: Option<String>,
    /// Each live value in feed sequence (ADR 0125 section 2).
    #[serde(default)]
    pub live_values: Vec<IngestLiveValue>,
    /// Per-track remote item references (e.g. publisher).
    #[serde(default)]
    pub remote_items: Vec<IngestRemoteFeedRef>,
    #[serde(default)]
    pub persons: Vec<IngestPerson>,
    #[serde(default)]
    pub entity_ids: Vec<IngestEntityId>,
    #[serde(default)]
    pub links: Vec<IngestLink>,
    #[serde(default)]
    pub payment_routes: Vec<IngestPaymentRoute>,
    #[serde(default)]
    pub value_time_splits: Vec<IngestValueTimeSplit>,
    #[serde(default)]
    pub transcripts: Vec<IngestTranscript>,
}

#[derive(Debug, Deserialize)]
pub struct IngestPerson {
    #[serde(default)]
    pub feed_guid: Option<String>,
    #[serde(default)]
    pub feed_url: Option<String>,
    pub position: i64,
    pub name: String,
    pub role: Option<String>,
    pub group_name: Option<String>,
    pub href: Option<String>,
    pub img: Option<String>,
    #[serde(default)]
    pub npub: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct IngestEntityId {
    pub position: i64,
    pub scheme: String,
    pub value: String,
}

#[derive(Debug, Deserialize)]
pub struct IngestLink {
    pub position: i64,
    pub link_type: String,
    pub url: String,
    #[serde(default)]
    pub extraction_path: String,
    #[serde(default)]
    pub label: Option<String>,
}

/// One alternate enclosure source from the crawler (ADR 0132 section 2)
#[derive(Debug, Deserialize)]
pub struct IngestAlternateEnclosureSource {
    pub uri: String,
    #[serde(default)]
    pub content_type: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct IngestAlternateEnclosure {
    pub position: i64,
    pub url: String,
    pub mime_type: Option<String>,
    pub bytes: Option<i64>,
    pub rel: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub extraction_path: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub bitrate: Option<i64>,
    #[serde(default)]
    pub height: Option<i64>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub codecs: Option<String>,
    #[serde(default)]
    pub sources: Vec<IngestAlternateEnclosureSource>,
}

#[derive(Debug, Deserialize)]
pub struct IngestTranscript {
    pub position: i64,
    pub url: String,
    pub mime_type: Option<String>,
    pub language: Option<String>,
    pub rel: Option<String>,
}

/// Ingest-time payment route before a DB row ID is assigned.
///
/// This is the wire representation submitted by the crawler.  It maps 1-to-1
/// onto [`model::PaymentRoute`] except that `id` and the two `*_guid` foreign
/// keys are supplied by the ingest handler rather than the crawler.
#[derive(Debug, Deserialize)]
pub struct IngestPaymentRoute {
    pub recipient_name: Option<String>,
    pub route_type: RouteType,
    pub address: String,
    pub custom_key: Option<String>,
    pub custom_value: Option<String>,
    pub split: i64,
    pub fee: bool,
    #[serde(default)]
    pub value_type: Option<String>,
    #[serde(default)]
    pub value_method: Option<String>,
    #[serde(default)]
    pub block_index: Option<i64>,
}

/// Ingest-time value-time-split entry before a DB row ID is assigned.
///
/// Maps onto [`model::ValueTimeSplit`]; `id`, `source_track_guid` and
/// `position` are filled in by the ingest handler from the enclosing track
/// context. The fields carry the stated values of ADR 0073 §2. An old
/// crawler sends no `form`, an integer `start_time_secs` and a `split`. Such
/// a split is in the remote form, and serde ignores `split`.
#[derive(Debug, Deserialize)]
pub struct IngestValueTimeSplit {
    /// The form of the split. The default is `remote` (ADR 0073 §2).
    #[serde(default)]
    pub form: ValueTimeSplitForm,
    pub start_time_secs: f64,
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub remote_feed_guid: Option<String>,
    #[serde(default)]
    pub remote_item_guid: Option<String>,
    /// The stated `remoteStartTime`, or `None` (ADR 0073 §2).
    #[serde(default)]
    pub remote_start_time_secs: Option<f64>,
    /// The stated `remotePercentage`, or `None` (ADR 0073 §2).
    #[serde(default)]
    pub remote_percentage: Option<f64>,
    /// The recipients of a local split, in source order (ADR 0073 §2).
    #[serde(default)]
    pub recipients: Vec<IngestPaymentRoute>,
    #[serde(default)]
    pub value_type: Option<String>,
    #[serde(default)]
    pub value_method: Option<String>,
    #[serde(default)]
    pub block_index: Option<i64>,
}

/// Response returned to the crawler after a `POST /ingest/feed` attempt.
#[derive(Debug, Serialize, ToSchema)]
pub struct IngestResponse {
    /// `true` when the submission was accepted and written to the database.
    pub accepted: bool,
    /// Rejection reason when `accepted` is `false`; `None` on success.
    pub reason: Option<String>,
    /// UUIDs of events emitted during this ingest, in emission order.
    pub events_emitted: Vec<String>,
    /// `true` when content hash matched the cache and no write was performed.
    pub no_change: bool,
    /// Non-fatal verifier warnings recorded alongside the events.
    pub warnings: Vec<String>,
    /// The source URL of the held record, present only with a
    /// `source_conflict` reason (ADR 0051 section 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// `true` when a counted refusal waits for a later retirement (ADR 0110 section 10.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retire_pending: Option<bool>,
}

// ── OpenAPI schema registration (ADR 0044) ──────────────────────────────────

/// A named `OpenAPI` schema, paired for insertion into `components.schemas`.
type SchemaEntry = (
    String,
    utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
);

/// The slug of this index in the Podcasting 2.0 `podcast:block` namespace.
///
/// ADR 0057 section 1: The index answers to this slug. The operator asks the
/// namespace repository to add it to the service slug list. Until the list has
/// it, the index still honors the slug, because a tag with that `id` can only
/// mean this index. The index does not answer to `podcastindex`.
const INDEX_SLUG: &str = "musicindex";

/// Evaluates ADR 0057 §2: whether the source URL (through these block tags)
/// has blocked this index.
///
/// The node examines the channel-level `podcast:block` tags in this sequence:
///
/// 1. A tag with `id="musicindex"` and the value `no`: the feed is not blocked.
///    The next steps do not run.
/// 2. A tag with `id="musicindex"` and the value `yes`: the feed is blocked.
/// 3. A tag with no `id` and the value `yes`: the feed is blocked.
/// 4. Otherwise the feed is not blocked.
///
/// Comparison is case-insensitive after trim. A value other than `yes` or `no`
/// has no effect. A tag with a different slug has no effect. An unbounded `no`
/// has no effect.
///
/// Returns `true` if a block applies to this index; `false` otherwise.
#[must_use]
pub fn source_blocks_this_index(blocks: &[IngestBlockTag]) -> bool {
    // Each step reads every tag, so the source order of the tags does not
    // change the result. An unbounded `yes` before `id="musicindex"` `no` still
    // admits the feed.
    let normalized = |text: &str| text.trim().to_lowercase();
    let is_this_index = |tag: &IngestBlockTag| {
        tag.id
            .as_deref()
            .is_some_and(|id| normalized(id) == INDEX_SLUG)
    };
    let has = |this_index: bool, value: &str| {
        blocks.iter().any(|tag| {
            let bounded_here = if this_index {
                is_this_index(tag)
            } else {
                tag.id.as_deref().is_none_or(|id| id.trim().is_empty())
            };
            bounded_here && normalized(&tag.value) == value
        })
    };

    if has(true, "no") {
        return false;
    }
    has(true, "yes") || has(false, "yes")
}

/// Schemas for every documented JSON response this module returns.
///
/// Read by `openapi::spec_value` to fill `components.schemas`. No response
/// references these schemas yet (ADR 0044 task 001); a later task adds that.
pub(crate) fn response_schemas() -> Vec<SchemaEntry> {
    let mut schemas = Vec::new();
    schemas.push((
        IngestResponse::name().into_owned(),
        IngestResponse::schema(),
    ));
    IngestResponse::schemas(&mut schemas);
    schemas
}
