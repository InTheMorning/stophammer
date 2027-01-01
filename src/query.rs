#![expect(
    clippy::significant_drop_tightening,
    reason = "MutexGuard<Connection> must be held for the full spawn_blocking scope"
)]
#![allow(
    clippy::too_many_lines,
    reason = "query handlers intentionally assemble rich paginated/detail responses in one place"
)]

//! Query API handlers for the `/v1/*` read-only endpoints.
//!
//! All handlers are read-only and run on both primary and community nodes.
//! Pagination uses opaque base64-encoded cursors. Nested data can be requested
//! via the `?include=` query parameter.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use axum::{
    Json,
    extract::{Extension, Path, RawQuery, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use stophammer_parser::medium_group::MediumGroup;
use utoipa::ToSchema;

use crate::api::Query;
use crate::model::{
    Feed, LiveEvent, RouteRecipient, SourceItemEnclosure, ValueTimeSplit, ValueTimeSplitForm,
    guid_origin_matches, order_key, sort_key, web_link_for_read, web_url_or_none,
};
use crate::podcast_plays::{self, PlayCursor, PlayRow};
use crate::{api, db, event, live, medium, node_mediums::NodeGroups};

// ── Pagination ──────────────────────────────────────────────────────────────

#[derive(Debug, Serialize, ToSchema)]
struct Pagination {
    cursor: Option<String>,
    has_more: bool,
}

fn encode_cursor(value: &str) -> String {
    URL_SAFE_NO_PAD.encode(value.as_bytes())
}

fn decode_cursor(cursor: &str) -> Result<String, api::ApiError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_err| api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "invalid cursor".into(),
            www_authenticate: None,
        })?;
    String::from_utf8(bytes).map_err(|_err| api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: "invalid cursor encoding".into(),
        www_authenticate: None,
    })
}

/// ADR 0084 §9: the mark of a cursor in the reversed direction. The mark is
/// not a character of the base64url alphabet. So a cursor of the usual
/// direction can never start with it, and no name in a cursor can look like
/// it.
const REVERSE_CURSOR_MARK: &str = "r.";

/// Encodes a cursor for the given direction. The usual direction keeps the
/// form of a cursor from before ADR 0084.
fn encode_cursor_for(value: &str, reverse: bool) -> String {
    if reverse {
        format!("{REVERSE_CURSOR_MARK}{}", encode_cursor(value))
    } else {
        encode_cursor(value)
    }
}

/// Decodes a cursor and checks that its direction is the direction of the
/// request (ADR 0084 §9). A cursor with no mark has the usual direction.
fn decode_cursor_for(cursor: &str, reverse: bool) -> Result<String, api::ApiError> {
    let (cursor_reverse, body) = match cursor.strip_prefix(REVERSE_CURSOR_MARK) {
        Some(body) => (true, body),
        None => (false, cursor),
    };
    if cursor_reverse != reverse {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "cursor direction differs from reverse (ADR 0084 section 9)".into(),
            www_authenticate: None,
        });
    }
    decode_cursor(body)
}

/// The order key of the text of `from` (ADR 0090 §3). `from=#` gives the mark of
/// the group of names with no letter from `a` to `z` at their start, so the list
/// starts at the first row of that group.
fn from_order_key(text: &str) -> String {
    if sort_key(text) == crate::model::ORDER_KEY_OTHER_GROUP.to_string() {
        crate::model::ORDER_KEY_OTHER_GROUP.to_string()
    } else {
        order_key(text)
    }
}

/// ADR 0084 §7: the exclusive upper bound of `from` in the reversed
/// direction. The list starts at the last row whose sort key is below the
/// bound. That row is the last row whose key starts with `prefix`, or the
/// last row before the position of `prefix` when no key starts with it.
///
/// The bound is the smallest text that is after each text that starts with
/// `prefix`, by code point. It is `None` when no such text exists: an empty
/// `prefix`, or one that holds only the highest code point. The list then
/// starts at its last row.
fn reverse_from_bound(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        let next = match last {
            char::MAX => continue,
            '\u{D7FF}' => '\u{E000}',
            other => char::from_u32(u32::from(other) + 1)?,
        };
        chars.push(next);
        return Some(chars.into_iter().collect());
    }
    None
}

// ── Response envelope ───────────────────────────────────────────────────────

#[derive(Debug, Serialize, ToSchema)]
struct QueryResponse<T> {
    data: T,
    pagination: Pagination,
    meta: ResponseMeta,
}

#[derive(Debug, Serialize, ToSchema)]
struct ResponseMeta {
    api_version: &'static str,
    node_pubkey: String,
}

fn meta(state: &api::AppState) -> ResponseMeta {
    ResponseMeta {
        api_version: "v1",
        node_pubkey: state.node_pubkey_hex.clone(),
    }
}

// ── Limit maximums ──────────────────────────────────────────────────────────
// musicindex request 4: the contract states the maximum of each `limit`, and
// the code and `openapi::spec_value()` read the same constant.

/// The maximum `limit` for a route that reads [`ListQuery`],
/// [`PublisherDetailQuery`] or [`ArtistTracksQuery`].
pub(crate) const LIST_LIMIT_MAX: i64 = 200;

/// The maximum `limit` for `/v1/search`, `/v1/publishers`, `/v1/copies` and
/// `/v1/guid-changes`.
pub(crate) const SEARCH_LIMIT_MAX: i64 = 100;

// ── Query params ────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    cursor: Option<String>,
    limit: Option<i64>,
    include: Option<String>,
    medium: Option<String>,
    /// ADR 0068 §4 and §5: keep only the publisher rows with this role token
    /// in `stated_rels`.
    stated_rel: Option<String>,
    /// ADR 0068 §4: `none` keeps only the publisher rows with no two-way link.
    two_way_links: Option<String>,
    /// ADR 0070 §2: `GET /v1/feeds/by-name` starts at the first row whose
    /// sort key is equal to or after the sort key of this text. Ignored
    /// when `cursor` is present, and by every other route.
    from: Option<String>,
    /// ADR 0071 §4 and ADR 0089 §1: `GET /v1/feeds/by-name` and
    /// `GET /v1/feeds/recent` give only the releases that the `name` row with
    /// this `key` counts. Ignored by every other route.
    artist_key: Option<String>,
    /// ADR 0089 §2: `name` or `date` on `GET /v1/artist-names`. Ignored by
    /// every other route.
    sort: Option<String>,
    /// ADR 0076 §2: `GET /v1/feeds/by-name` and `GET /v1/feeds/recent` give
    /// only the music releases with a `named_feeds` entry for this GUID, at
    /// each rank, confirmed or not. Needs `medium=music`, and conflicts with
    /// `artist_key`.
    named_feed_guid: Option<String>,
    /// ADR 0084 §3: `GET /v1/feeds/recent`, `GET /v1/feeds/by-name` and
    /// `GET /v1/artist-names` give the reversed sequence. Read with
    /// [`ListQuery::reverse`], so a bad value gives the `400` of the route.
    reverse: Option<String>,
}

impl ListQuery {
    /// ADR 0084 §5: `reverse` accepts only `true` and `false`.
    fn reverse(&self) -> Result<bool, api::ApiError> {
        match self.reverse.as_deref() {
            None | Some("false") => Ok(false),
            Some("true") => Ok(true),
            Some(_) => Err(api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message: "reverse accepts only true and false (ADR 0084 section 5)".into(),
                www_authenticate: None,
            }),
        }
    }

    fn capped_limit(&self) -> i64 {
        self.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX)
    }
}

fn include_named(include: Option<&str>, name: &str) -> bool {
    include.is_some_and(|value| value.split(',').any(|part| part.trim() == name))
}

impl ListQuery {
    fn includes(&self, name: &str) -> bool {
        include_named(self.include.as_deref(), name)
    }
}

/// The parameters of `GET /v1/search` after the checks of ADR 0080 §4.
#[derive(Debug)]
struct SearchRequest {
    q: String,
    kind: Option<String>,
    /// ADR 0094 §1: the feed row types selected by `medium`, in the group of
    /// the path. A request with no `medium` gets the default medium.
    medium: crate::search::FeedMediumScope,
    limit: Option<i64>,
    cursor: Option<String>,
    /// ADR 0076 §3: `link_facts` on a `publisher` row.
    include: Option<String>,
    /// ADR 0080 §2 and §3: the text filters and the exclusions.
    filters: crate::search::SearchFilters,
    /// ADR 0084 §2: the `sort` of the request, when it sends one.
    sort: Option<SearchSort>,
    /// ADR 0084 §4: the sort that the request gets. It is `sort`, or the
    /// default sort of the request.
    effective_sort: SearchSort,
    /// ADR 0084 §3: `reverse=true`.
    reverse: bool,
}

/// A value of `sort` on `GET /v1/search` (ADR 0084 §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchSort {
    Relevance,
    Name,
    Date,
}

impl SearchSort {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "relevance" => Some(Self::Relevance),
            "name" => Some(Self::Name),
            "date" => Some(Self::Date),
            _ => None,
        }
    }
}

/// The query form and the cursor form that a search uses (ADR 0084 §9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchPlan {
    /// The rank order of a search with a word. The cursor is the rank cursor
    /// from before ADR 0084.
    Rank,
    /// The usual date order of a search with no word. The cursor is the `d`
    /// cursor from before ADR 0084.
    LegacyDate,
    /// One of the query forms of ADR 0084, with its own cursor.
    Keyed(crate::search::KeySort),
}

impl SearchPlan {
    fn of(sort: SearchSort, has_word: bool, reverse: bool) -> Self {
        match sort {
            SearchSort::Relevance => Self::Rank,
            SearchSort::Date if !has_word && !reverse => Self::LegacyDate,
            SearchSort::Date => Self::Keyed(crate::search::KeySort::Date),
            SearchSort::Name => Self::Keyed(crate::search::KeySort::Name),
        }
    }
}

/// ADR 0084 §9: the mark of the cursor of a keyed search. The mark has a dot,
/// which is not a character of the base64url alphabet. So a cursor from before
/// ADR 0084 never starts with it, and no text in a key can look like it.
const SEARCH_CURSOR_MARK: &str = "s.";

/// Encodes the position of a keyed search. The body is
/// `sort NUL direction NUL rowid NUL state NUL key`. The state is `k` for a row
/// with a key and `n` for a row with none, and then the key is empty. The key
/// is the last field, so it can hold any text.
fn encode_search_key_cursor(
    sort: crate::search::KeySort,
    reverse: bool,
    cursor: &crate::search::KeyCursor,
) -> String {
    let (state, key) = match &cursor.key {
        Some(crate::search::SortValue::Text(text)) => ("k", text.clone()),
        Some(crate::search::SortValue::Date(date)) => ("k", date.to_string()),
        None => ("n", String::new()),
    };
    let sort = match sort {
        crate::search::KeySort::Name => "name",
        crate::search::KeySort::Date => "date",
    };
    let direction = if reverse { "reverse" } else { "usual" };
    let body = format!("{sort}\0{direction}\0{}\0{state}\0{key}", cursor.rowid);
    format!("{SEARCH_CURSOR_MARK}{}", encode_cursor(&body))
}

fn search_cursor_error(message: &str) -> api::ApiError {
    api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: message.into(),
        www_authenticate: None,
    }
}

/// Reads the cursor of a keyed search and checks that its sort and its
/// direction are those of the request (ADR 0084 §9).
fn decode_search_key_cursor(
    cursor: &str,
    sort: crate::search::KeySort,
    reverse: bool,
) -> Result<crate::search::KeyCursor, api::ApiError> {
    let Some(body) = cursor.strip_prefix(SEARCH_CURSOR_MARK) else {
        return Err(search_cursor_error(
            "cursor sort or direction differs from the request (ADR 0084 section 9)",
        ));
    };
    let decoded = decode_cursor(body)?;
    let parts: Vec<&str> = decoded.splitn(5, '\0').collect();
    let [cursor_sort, cursor_direction, rowid, state, key] = parts.as_slice() else {
        return Err(search_cursor_error("invalid cursor format"));
    };
    let (want_sort, want_direction) = (
        match sort {
            crate::search::KeySort::Name => "name",
            crate::search::KeySort::Date => "date",
        },
        if reverse { "reverse" } else { "usual" },
    );
    if !["name", "date"].contains(cursor_sort) || !["usual", "reverse"].contains(cursor_direction) {
        return Err(search_cursor_error("invalid cursor format"));
    }
    if *cursor_sort != want_sort || *cursor_direction != want_direction {
        return Err(search_cursor_error(
            "cursor sort or direction differs from the request (ADR 0084 section 9)",
        ));
    }
    let rowid: i64 = rowid
        .parse()
        .map_err(|_err| search_cursor_error("invalid cursor rowid"))?;
    let key = match (*state, sort) {
        ("n", _) if key.is_empty() => None,
        ("k", crate::search::KeySort::Name) => {
            Some(crate::search::SortValue::Text((*key).to_owned()))
        }
        ("k", crate::search::KeySort::Date) => Some(crate::search::SortValue::Date(
            key.parse()
                .map_err(|_err| search_cursor_error("invalid cursor timestamp"))?,
        )),
        _ => return Err(search_cursor_error("invalid cursor format")),
    };
    Ok(crate::search::KeyCursor { key, rowid })
}

impl SearchRequest {
    fn includes(&self, field: &str) -> bool {
        self.include
            .as_deref()
            .is_some_and(|s| s.split(',').any(|f| f.trim() == field))
    }
}

#[derive(Debug, Deserialize)]
pub struct PublisherSearchQuery {
    q: Option<String>,
    limit: Option<i64>,
    case_sensitive: Option<bool>,
}

impl PublisherSearchQuery {
    fn case_sensitive(&self) -> bool {
        self.case_sensitive.unwrap_or(false)
    }
}

#[derive(Debug, Deserialize)]
pub struct PublisherDetailQuery {
    limit: Option<i64>,
    case_sensitive: Option<bool>,
}

impl PublisherDetailQuery {
    fn capped_limit(&self) -> i64 {
        self.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX)
    }

    fn case_sensitive(&self) -> bool {
        self.case_sensitive.unwrap_or(false)
    }
}

#[derive(Debug, Deserialize)]
pub struct ArtistTracksQuery {
    artist: String,
    limit: Option<i64>,
    cursor: Option<String>,
    include: Option<String>,
}

impl ArtistTracksQuery {
    fn capped_limit(&self) -> i64 {
        self.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX)
    }

    fn includes(&self, name: &str) -> bool {
        include_named(self.include.as_deref(), name)
    }
}

fn like_contains_pattern(value: &str) -> String {
    format!(
        "%{}%",
        value
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

// ── Include lists ───────────────────────────────────────────────────────────
// HitIt request 3: `GET /v1/node/capabilities` and the include parsing of
// each route read the same list, so the two cannot drift apart again.

/// The include names `GET /v1/feeds/{guid}` accepts.
pub const FEED_INCLUDES: &[&str] = &[
    "credit_links",
    "tracks",
    "payment_routes",
    "value_blocks",
    "source_links",
    "source_ids",
    "source_contributors",
    "source_platforms",
    "source_release_claims",
    "remote_items",
    "podroll",
    "publisher",
    "podcast_plays",
];

/// The include names `GET /v1/feeds/recent` and `GET /v1/feeds/by-name`
/// accept. ADR 0068 §1 and ADR 0071 §1c.
pub const FEED_LIST_INCLUDES: &[&str] = &["link_facts", "named_feeds"];

/// The include names `GET /v1/artist-names` accepts. ADR 0071 §2.
pub const ARTIST_NAME_INCLUDES: &[&str] = &["link_facts"];

/// The include names `GET /v1/search` accepts. ADR 0076 §3.
pub const SEARCH_INCLUDES: &[&str] = &["link_facts"];

/// One filter parameter of `GET /v1/search`: its name and the entity types
/// that apply it. ADR 0080 §7.
#[derive(Clone, Copy, Debug)]
pub struct SearchFilterSpec {
    pub name: &'static str,
    pub types: &'static [&'static str],
}

impl SearchFilterSpec {
    /// Whether `entity_type` applies this filter.
    #[must_use]
    pub fn applies_to(&self, entity_type: &str) -> bool {
        self.types.contains(&entity_type)
    }

    /// Whether the parameter can repeat
    ///
    /// The `not_explicit` filter accepts one value (ADR 0135 §4).
    #[must_use]
    pub fn repeats(&self) -> bool {
        self.name.starts_with("not_") && self.name != "not_explicit"
    }
}

/// ADR 0126 item 53: the search, lists, capabilities and `OpenAPI` read this filter table.
pub const SEARCH_FILTERS: &[SearchFilterSpec] = &[
    SearchFilterSpec {
        name: "not_explicit",
        types: &["feed", "track", "publisher", "person"],
    },
    SearchFilterSpec {
        name: "npub",
        types: &["person"],
    },
    SearchFilterSpec {
        name: "website",
        types: &["person"],
    },
    SearchFilterSpec {
        name: "artist",
        types: &["feed", "track", "publisher"],
    },
    SearchFilterSpec {
        name: "not_artist",
        types: &["feed", "track", "publisher"],
    },
    SearchFilterSpec {
        name: "title",
        types: &["feed", "track", "publisher"],
    },
    SearchFilterSpec {
        name: "not_title",
        types: &["feed", "track", "publisher"],
    },
    SearchFilterSpec {
        name: "release",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "not_release",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "not_q",
        types: &["feed", "track", "publisher"],
    },
    SearchFilterSpec {
        name: "kind",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "tracks",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "min_tracks",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "max_tracks",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "not_tracks",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "after",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "before",
        types: &["feed", "track"],
    },
    SearchFilterSpec {
        name: "min_duration",
        types: &["track"],
    },
    SearchFilterSpec {
        name: "max_duration",
        types: &["track"],
    },
    SearchFilterSpec {
        name: "host",
        types: &["feed", "track", "publisher"],
    },
    SearchFilterSpec {
        name: "not_host",
        types: &["feed", "track", "publisher"],
    },
    // ADR 0124 §3.
    SearchFilterSpec {
        name: "role",
        types: &["publisher"],
    },
    SearchFilterSpec {
        name: "not_role",
        types: &["publisher"],
    },
    // ADR 0133 §2.
    SearchFilterSpec {
        name: "agreed_role_other_than",
        types: &["publisher"],
    },
];

/// The release kinds that `kind` accepts. ADR 0080 §2.
const SEARCH_KINDS: [&str; 4] = ["album", "ep", "single", "unknown"];

/// Reads an integer from 0 to `i64::MAX` in decimal digits. ADR 0080 §2.
fn parse_filter_integer(value: &str) -> Option<i64> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// Reads a day in the form `YYYY-MM-DD` and gives Unix seconds of 00:00:00 UTC
/// of that day. ADR 0080 §2.
fn parse_filter_day(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<&str> {
        let part = value.get(range)?;
        part.bytes().all(|b| b.is_ascii_digit()).then_some(part)
    };
    let year: i32 = digits(0..4)?.parse().ok()?;
    let month = time::Month::try_from(digits(5..7)?.parse::<u8>().ok()?).ok()?;
    let day: u8 = digits(8..10)?.parse().ok()?;
    let date = time::Date::from_calendar_date(year, month, day).ok()?;
    Some(date.midnight().assume_utc().unix_timestamp())
}

/// The value filters of `GET /v1/search`. ADR 0080 §2.
const SEARCH_VALUE_FILTERS: [&str; 11] = [
    "kind",
    "tracks",
    "min_tracks",
    "max_tracks",
    "not_tracks",
    "after",
    "before",
    "min_duration",
    "max_duration",
    "host",
    "not_host",
];

/// Reads the value of `host` and `not_host`: a host name or an address. ADR
/// 0080 §2 and §5.
///
/// The value is not a URL. It has no `/` and no `@`, and it has a `:` only
/// between `[` and `]`. Gives the host in lower case, with no trailing dot.
fn parse_filter_host(value: &str) -> Option<String> {
    let mut in_brackets = false;
    for c in value.chars() {
        match c {
            '/' | '@' => return None,
            '[' => in_brackets = true,
            ']' => in_brackets = false,
            ':' if !in_brackets => return None,
            _ => {}
        }
    }
    if value.is_empty() {
        return None;
    }
    let host = url::Host::parse(value).ok()?.to_string().to_lowercase();
    let host = host.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_owned())
}

/// The seconds of one UTC day. ADR 0080 §2: `before` includes its whole day.
const SECONDS_PER_DAY: i64 = 86_400;

/// Reads the list of `kind`: release kinds with commas. ADR 0080 §2.
fn parse_filter_kinds(value: &str) -> Option<Vec<String>> {
    value
        .split(',')
        .map(|kind| SEARCH_KINDS.contains(&kind).then(|| kind.to_owned()))
        .collect()
}

/// The most exclusions one search request can hold. ADR 0080 §3.
const SEARCH_EXCLUSION_MAX: usize = 10;

/// The include names `GET /v1/tracks/{guid}` accepts.
pub const TRACK_INCLUDES: &[&str] = &[
    "payment_routes",
    "value_blocks",
    "value_time_splits",
    // ADR 0073 §4: the local form of a value time split.
    "local_value_time_splits",
    "source_links",
    "source_ids",
    "source_contributors",
    "source_release_claims",
    "source_enclosures",
    "source_transcripts",
    "remote_items",
    "publisher",
    "podcast_plays",
];

/// The include names `GET /v1/tracks` accepts.
pub const TRACK_LIST_INCLUDES: &[&str] = &["podcast_plays"];

// ── Serializable types ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, ToSchema)]
struct FeedResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    credit_links: Option<Vec<CreditLinkResponse>>,
    feed_guid: String,
    feed_url: String,
    title: String,
    raw_medium: Option<String>,
    release_artist: Option<String>,
    /// The source of `release_artist`: `itunes_author`, `itunes_owner`, or
    /// `placeholder`. Null when no ingest has run since migration 0037. ADR
    /// 0049 §5.
    release_artist_source: Option<String>,
    release_artist_sort: Option<String>,
    release_date: Option<i64>,
    last_build_date: Option<i64>,
    release_kind: Option<String>,
    description: Option<String>,
    image_url: Option<String>,
    publisher_text: Option<String>,
    /// The title of the feed this album names as its publisher.
    ///
    /// Derived when the node reads this feed: the feed's own
    /// `medium="publisher"` remote item at the lowest position, resolved
    /// with [`db::resolve_listed_feed`]. Null when the feed names no
    /// publisher or the resolver cannot place it. ADR 0049 §5.
    publisher_feed_title: Option<String>,
    /// The GUID of the feed that gives `publisher_feed_title`, from the same
    /// resolution. Null when the title is null. ADR 0071 §1a and §3.
    publisher_feed_guid: Option<String>,
    /// The number of distinct album artists of a publisher feed.
    ///
    /// The value is derived, not stored. It counts only an album whose
    /// `release_artist` comes from `itunes:author`. A "feat." credit can
    /// count as a different artist. Present only when this feed is a
    /// publisher feed. ADR 0049 §7.
    #[serde(skip_serializing_if = "Option::is_none")]
    distinct_release_artist_count: Option<i64>,
    /// One raw `release_artist` value for each count in
    /// `distinct_release_artist_count`, sorted by the normalized value.
    ///
    /// The value is derived, not stored. It counts only an album whose
    /// `release_artist` comes from `itunes:author`. A "feat." credit can
    /// count as a different artist. Present only when this feed is a
    /// publisher feed. ADR 0049 §7.
    #[serde(skip_serializing_if = "Option::is_none")]
    distinct_release_artists: Option<Vec<String>>,
    /// The count of `confirmed_release_artists`.
    ///
    /// The value is derived, not stored. It counts only a listed album that
    /// also names this feed as its publisher. Present only when this feed is
    /// a publisher feed. ADR 0061 §1.
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmed_release_artist_count: Option<i64>,
    /// One raw `remote_release_artist` value for each count in
    /// `confirmed_release_artist_count`, in the order of first listing.
    ///
    /// The value is derived, not stored. It counts only a listed album that
    /// also names this feed as its publisher. Present only when this feed is
    /// a publisher feed. ADR 0061 §1.
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmed_release_artists: Option<Vec<String>>,
    /// The count of `unconfirmed_release_artists`.
    ///
    /// The value is derived, not stored. It counts only a listed album that
    /// does not name this feed as its publisher. Present only when this feed
    /// is a publisher feed. ADR 0061 §1.
    #[serde(skip_serializing_if = "Option::is_none")]
    unconfirmed_release_artist_count: Option<i64>,
    /// One raw `remote_release_artist` value for each count in
    /// `unconfirmed_release_artist_count`, in the order of first listing.
    ///
    /// The value is derived, not stored. It counts only a listed album that
    /// does not name this feed as its publisher. Present only when this feed
    /// is a publisher feed. ADR 0061 §1.
    #[serde(skip_serializing_if = "Option::is_none")]
    unconfirmed_release_artists: Option<Vec<String>>,
    /// The count of confirmed album links of a publisher feed: the
    /// `publisher_to_music` rows of the `publisher` view with
    /// `two_way_validated` true and a `role_agreement` that is not
    /// `conflict`. Present only on a publisher row of
    /// `GET /v1/feeds/recent` with `include=link_facts`. ADR 0068 §1 and
    /// ADR 0049 §6a.
    #[serde(skip_serializing_if = "Option::is_none")]
    two_way_link_count: Option<i64>,
    /// The count of the one-way album links of a publisher feed: the
    /// `publisher_to_music` rows of the `publisher` view with
    /// `two_way_validated` false. The field is only on the row with
    /// `two_way_link_count`. ADR 0126 item 14.
    #[serde(skip_serializing_if = "Option::is_none")]
    one_way_link_count: Option<i64>,
    /// The image URLs of at most 4 linked releases of a publisher feed, in
    /// the order of the rows: confirmed albums, confirmed playlists, then
    /// one-way albums. Present only with `two_way_link_count`. ADR 0126
    /// item 14.
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_image_urls: Option<Vec<String>>,
    /// Confirmed playlist links. ADR 0102 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    two_way_playlist_link_count: Option<i64>,
    /// The confirmed publisher of a playlist. ADR 0102 §5.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<ConfirmedPublisher>)]
    #[expect(
        clippy::option_option,
        reason = "omit this field on non-playlist feeds"
    )]
    confirmed_publisher: Option<Option<ConfirmedPublisher>>,
    /// The unconfirmed publisher link of a playlist. ADR 0102 §5a.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<UnconfirmedPublisher>)]
    #[expect(
        clippy::option_option,
        reason = "this field is not in non-playlist feed rows (ADR 0102 §5a)"
    )]
    unconfirmed_publisher: Option<Option<UnconfirmedPublisher>>,
    /// The different role tokens of the `publisher_rel` values of those
    /// confirmed rows, lowercased and sorted. Present only where
    /// `two_way_link_count` is. ADR 0068 §5.
    #[serde(skip_serializing_if = "Option::is_none")]
    stated_rels: Option<Vec<String>>,
    /// The role tokens of the confirmed rows that both sides state, with
    /// `role_agreement` `both`, sorted. Present only where
    /// `two_way_link_count` is. ADR 0068 §5.
    #[serde(skip_serializing_if = "Option::is_none")]
    agreed_roles: Option<Vec<String>>,
    /// The count of the confirmed rows of `two_way_link_count` with
    /// `album_names_rank` 1: the albums that name this feed first. A
    /// fallback for a feed with an empty `agreed_roles`. Present only where
    /// `two_way_link_count` is. ADR 0071 §2.
    #[serde(skip_serializing_if = "Option::is_none")]
    first_named_count: Option<i64>,
    /// The number of the releases of `two_way_link_count` for each track
    /// count. The key is the `episode_count` of the release, as text, and the
    /// sum of the values is `two_way_link_count`. Present only where
    /// `two_way_link_count` is. ADR 0092 §1.
    #[serde(skip_serializing_if = "Option::is_none")]
    release_track_counts: Option<BTreeMap<i64, i64>>,
    language: Option<String>,
    /// The effective explicit flag (ADR 0135).
    explicit: bool,
    /// The explicit value stored for this row.
    declared_explicit: bool,
    episode_count: Option<i64>,
    newest_item_at: Option<i64>,
    oldest_item_at: Option<i64>,
    /// The number of open copies of this feed (ADR 0058 sections 2 to 4).
    /// `GET /v1/feeds/{guid}/copies` lists them.
    copy_count: i64,
    created_at: i64,
    updated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    tracks: Option<Vec<TrackSummary>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payment_routes: Option<Vec<RouteResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value_blocks: Option<Vec<ValueBlockResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_links: Option<Vec<SourceEntityLinkResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_ids: Option<Vec<SourceEntityIdResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_contributors: Option<Vec<SourceContributorClaimResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_platforms: Option<Vec<SourcePlatformClaimResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_release_claims: Option<Vec<SourceReleaseClaimResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_items: Option<Vec<FeedRemoteItemResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    podroll: Option<Vec<FeedPodrollItemResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    publisher: Option<Vec<PublisherResponse>>,
    /// Each other publisher feed that a confirmed album of this publisher
    /// feed also confirms. Present only on a read of a publisher feed with
    /// `include=publisher`. ADR 0069 §4.
    #[serde(skip_serializing_if = "Option::is_none")]
    co_credited_feeds: Option<Vec<CoCreditedFeedResponse>>,
    /// Each feed that this release names inside `<podcast:publisher>`, in
    /// rank order. Present only on a music row of `GET /v1/feeds/recent` or
    /// `GET /v1/feeds/by-name` with `include=named_feeds`. ADR 0071 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    named_feeds: Option<Vec<NamedFeedEntry>>,
    /// This field is always null for compatibility (ADR 0106 §4).
    pending_guid_change: Option<PendingGuidChangeResponse>,
    /// The end of the active return wait, in Unix seconds, or null when no
    /// wait is active. Before this time, a move of the record back to a URL
    /// that it left is refused. Present only on `GET /v1/feeds/{guid}`. A
    /// community node always gives null. ADR 0097 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<i64>)]
    #[expect(
        clippy::option_option,
        reason = "the outer None removes this field, and the inner None gives null (ADR 0097 §3)"
    )]
    return_wait_until: Option<Option<i64>>,
    /// Every stored live-item row of this feed, sorted by `live_item_guid`
    /// (ADR 0064 section 6).
    ///
    /// Present on `GET /v1/feeds/{guid}`: always `Some`, possibly an empty
    /// list. Absent on `GET /v1/feeds/recent`, since ADR 0064 section 6
    /// scopes this field to the single-feed read; an empty list there would
    /// wrongly state that the feed has no live item.
    #[serde(skip_serializing_if = "Option::is_none")]
    live_items: Option<Vec<LiveItemResponse>>,
    /// The sort key of `title` (ADR 0070 §1). Present only on a row of
    /// `GET /v1/feeds/by-name`, section 2 of the same decision. Absent from
    /// every other route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sort_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct ConfirmedPublisher {
    /// The effective flag of the publisher feed, or null if unavailable.
    #[schema(required = true)]
    explicit: Option<bool>,
    feed_guid: String,
    title: Option<String>,
    role: Option<String>,
    role_agreement: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct UnconfirmedPublisher {
    /// The effective flag of the publisher feed, or null if unavailable.
    #[schema(required = true)]
    explicit: Option<bool>,
    feed_guid: String,
    title: Option<String>,
}

#[expect(
    clippy::type_complexity,
    reason = "The two nested options distinguish omitted fields from null values (ADR 0102 §5a)."
)]
fn playlist_publishers_for_feed(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
    raw_medium: Option<&str>,
) -> Result<
    (
        Option<Option<ConfirmedPublisher>>,
        Option<Option<UnconfirmedPublisher>>,
    ),
    api::ApiError,
> {
    if !medium::is_musicl(raw_medium) {
        return Ok((None, None));
    }
    let publisher_row = load_publisher(conn, group, feed_guid)?
        .into_iter()
        .find(|row| row.direction == "music_to_publisher");
    let (confirmed, unconfirmed) = match publisher_row {
        Some(row) if is_confirmed_link(&row) => (
            Some(Some(ConfirmedPublisher {
                explicit: row.remote_explicit,
                feed_guid: row.publisher_feed_guid,
                title: row.remote_feed_title,
                role: row.role,
                role_agreement: row.role_agreement,
            })),
            Some(None),
        ),
        Some(row) => (
            Some(None),
            Some(Some(UnconfirmedPublisher {
                explicit: row.remote_explicit,
                feed_guid: row.publisher_feed_guid,
                title: row.remote_feed_title,
            })),
        ),
        None => (Some(None), Some(None)),
    };
    Ok((confirmed, unconfirmed))
}

/// One readable live value (ADR 0125 section 4)
#[derive(Debug, Clone, Serialize, ToSchema)]
struct LiveValueResponse {
    uri: String,
    protocol: Option<String>,
}

/// One row of `FeedResponse.live_items` (ADR 0064 section 6).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a named ADR 0064 fact of the row (confirming_relay, in_now_view, in_upcoming_view, link_scheme_added), not a state machine"
)]
struct LiveItemResponse {
    /// The effective explicit flag (ADR 0135).
    explicit: bool,
    live_item_guid: String,
    title: String,
    status: String,
    content_link: Option<String>,
    scheduled_start: Option<i64>,
    scheduled_end: Option<i64>,
    /// The relay `uri` of the `podcast:liveValue` element. A `uri` with a
    /// scheme goes through the web URL rule (ADR 0054 section 4); a bare
    /// identifier, with no scheme, is given as it is.
    live_value_uri: Option<String>,
    live_value_protocol: Option<String>,
    /// Kept values in feed sequence (ADR 0125 section 4). The client selects the protocol.
    live_values: Vec<LiveValueResponse>,
    /// `true` when a stored value names a confirming relay (ADR 0125 section 6).
    confirming_relay: bool,
    /// `true` when the `now` view gives this row at the time of the read
    /// (ADR 0064 section 6). Computed with `live::in_now_view`.
    in_now_view: bool,
    /// `true` when the `upcoming` view gives this row at the time of the
    /// read (ADR 0064 section 6). Computed with `live::in_upcoming_view`.
    in_upcoming_view: bool,
    /// The RSS `<link>` of the live item: the stored link with
    /// `extraction_path` `entity.link` (ADR 0064 section 6). An Atom link
    /// does not give this value. Null when the item gives no such link.
    /// The web URL rules of ADR 0054 sections 4 and 4a apply.
    link: Option<String>,
    /// `true` only when the node added the `https` scheme to `link` (ADR
    /// 0054 section 4a).
    link_scheme_added: bool,
    /// The URL of the RSS `<enclosure>` of the live item: its stream (ADR
    /// 0120 section 1). Null when the item gives no enclosure, or when the
    /// URL is not a web URL (ADR 0054 section 4).
    enclosure_url: Option<String>,
    /// The `type` of the RSS `<enclosure>` (ADR 0120 section 1).
    enclosure_type: Option<String>,
    /// Each `podcast:alternateEnclosure` of the live item, in feed order
    /// (ADR 0120 section 2).
    alternate_enclosures: Vec<LiveItemAlternateEnclosureResponse>,
}

/// One `podcast:alternateEnclosure` of a live item row (ADR 0120 section 2).
/// The same shape as an alternate enclosure of a track ingest.
#[derive(Debug, Clone, Serialize, ToSchema)]
struct LiveItemAlternateEnclosureResponse {
    position: i64,
    /// A web URL (ADR 0054 section 4). The read leaves out an entry whose
    /// stored URL is not a web URL.
    url: String,
    mime_type: Option<String>,
    bytes: Option<i64>,
    rel: Option<String>,
    title: Option<String>,
    extraction_path: String,
    /// The default flag from the feed (ADR 0132 section 3).
    is_default: bool,
    /// Bits each second, or null (ADR 0132 section 3).
    bitrate: Option<i64>,
    /// Height in pixels, or null (ADR 0132 section 3).
    height: Option<i64>,
    /// The language from the feed, or null (ADR 0132 section 3).
    lang: Option<String>,
    /// The codecs from the feed, or null (ADR 0132 section 3).
    codecs: Option<String>,
    /// Web sources in stored sequence (ADR 0132 section 3).
    sources: Vec<EnclosureSourceResponse>,
}

/// One web source of an enclosure (ADR 0132 section 3).
#[derive(Debug, Clone, Serialize, ToSchema)]
struct EnclosureSourceResponse {
    /// The web URI after the URL check (ADR 0132 section 3).
    uri: String,
    /// The source content type, or null (ADR 0132 section 3).
    content_type: Option<String>,
}

/// Gives web sources in stored sequence (ADR 0132 section 3).
fn enclosure_sources_response(
    sources: &[crate::model::SourceItemEnclosureSource],
) -> Vec<EnclosureSourceResponse> {
    sources
        .iter()
        .filter_map(|source| {
            Some(EnclosureSourceResponse {
                uri: web_url_or_none(Some(&source.uri))?,
                content_type: source.content_type.clone(),
            })
        })
        .collect()
}

/// The stream fields of one live item row (ADR 0120).
struct LiveItemStream {
    enclosure_url: Option<String>,
    enclosure_type: Option<String>,
    alternate_enclosures: Vec<LiveItemAlternateEnclosureResponse>,
}

/// Builds the stream fields of one live item from its stored enclosure rows
/// (ADR 0120). `enclosures` are the `source_item_enclosures` rows of the
/// live item, in the order of `position`.
fn live_item_stream(enclosures: &[SourceItemEnclosure]) -> LiveItemStream {
    let primary = enclosures.iter().find(|enclosure| enclosure.is_primary);
    let alternate_enclosures = enclosures
        .iter()
        .filter(|enclosure| !enclosure.is_primary)
        .filter_map(|enclosure| {
            Some(LiveItemAlternateEnclosureResponse {
                is_default: enclosure.is_default,
                bitrate: enclosure.bitrate,
                height: enclosure.height,
                lang: enclosure.lang.clone(),
                codecs: enclosure.codecs.clone(),
                sources: enclosure_sources_response(&enclosure.sources),
                position: enclosure.position,
                url: web_url_or_none(Some(&enclosure.url))?,
                mime_type: enclosure.mime_type.clone(),
                bytes: enclosure.bytes,
                rel: enclosure.rel.clone(),
                title: enclosure.title.clone(),
                extraction_path: enclosure.extraction_path.clone(),
            })
        })
        .collect();
    LiveItemStream {
        enclosure_url: primary.and_then(|enclosure| web_url_or_none(Some(&enclosure.url))),
        enclosure_type: primary.and_then(|enclosure| enclosure.mime_type.clone()),
        alternate_enclosures,
    }
}

/// The retained `pending_guid_change` field is always null (ADR 0106 §4).
#[derive(Debug, Clone, Serialize, ToSchema)]
struct PendingGuidChangeResponse {
    new_guid: String,
    first_seen: i64,
    /// Local to the primary. Null on a community node.
    last_seen: Option<i64>,
    decision: Option<String>,
}

/// One row shape retained by `GET /v1/guid-changes` (ADR 0106 §4).
#[derive(Debug, Clone, Serialize, ToSchema)]
struct GuidChangeResponse {
    source_url: String,
    old_guid: String,
    new_guid: String,
    first_seen: i64,
    /// Local to the primary. Null on a community node.
    last_seen: Option<i64>,
    decision: Option<String>,
}

/// Body of a `404` for a GUID that changed in place (ADR 0106 §3).
#[derive(Debug, Serialize, ToSchema)]
struct FeedSupersededBody {
    error: String,
    /// The GUID that replaced the one named in the path.
    superseded_by: String,
}

/// The GUID that replaced `feed_guid`, when the replacement is in `group`.
///
/// ADR 0110 §6.2: a replacement in another group is not a feed of this path.
fn superseded_by(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
) -> Result<Option<String>, api::ApiError> {
    let Some(row) = db::get_guid_supersession(conn, feed_guid)? else {
        return Ok(None);
    };
    Ok(db::feed_in_group(conn, group, &row.new_guid)?.then_some(row.new_guid))
}

/// The resolution of one `feed_copies` row (ADR 0058 Section 4). `current`
/// is true while the resolution's digest still matches the row's own
/// digest; a changed summary makes the copy open again with `current: false`.
#[derive(Debug, Serialize, ToSchema)]
struct FeedCopyResolutionResponse {
    decision: String,
    reason: String,
    resolved_at: i64,
    current: bool,
}

/// One channel-level `podcast:remoteItem` entry of a copy, in the sequence
/// of the copy body. ADR 0058 §1d and §3.
#[derive(Debug, Serialize, ToSchema)]
struct CopyRemoteItemResponse {
    /// The raw `medium` of the entry.
    medium: Option<String>,
    /// The raw `feedGuid` of the entry. A host can write its own ID here, so
    /// it does not always identify a feed.
    feed_guid: String,
    /// The raw `feedUrl` of the entry, or null when it is not a web URL.
    /// ADR 0054 §4.
    feed_url: Option<String>,
    /// The raw `itemGuid` of the entry, or null when it has none.
    item_guid: Option<String>,
    /// The indexed feed that the entry resolves to, by its GUID or its URL,
    /// or null when it does not resolve. ADR 0049 §3.
    resolved_feed_guid: Option<String>,
    /// The title of the resolved feed, or null. ADR 0059 §1.
    remote_feed_title: Option<String>,
    /// The image URL of the resolved feed, or null. ADR 0059 §3.
    remote_feed_image_url: Option<String>,
    /// The release artist of the resolved feed, or null. ADR 0059 §1.
    remote_release_artist: Option<String>,
    /// The release artist source of the resolved feed, or null. ADR 0059 §1.
    remote_release_artist_source: Option<String>,
    /// The `episode_count` of the resolved feed, or null. ADR 0059 §1, added
    /// 2026-10-18.
    remote_episode_count: Option<i64>,
}

/// One row of `GET /v1/feeds/{guid}/copies` (ADR 0058 sections 1 to 4).
#[derive(Debug, Serialize, ToSchema)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a named ADR 0058 fact of the row (differs_tracks, differs_recipients, guid_origin, open), not a state machine"
)]
struct FeedCopyResponse {
    url: String,
    first_seen: i64,
    /// Local to the primary. Null on a community node.
    last_seen: Option<i64>,
    title: String,
    item_guids: Vec<String>,
    item_titles: Option<Vec<Option<String>>>,
    image_url: Option<String>,
    /// The duration, in seconds, of each item, in the sequence of
    /// `item_guids`. Null in a position where the item has none. Null for a
    /// row from before ADR 0058 §1e. ADR 0058 §1e, task 008.
    item_durations: Option<Vec<Option<i64>>>,
    /// The enclosure URL of each item, in the sequence of `item_guids`. Each
    /// entry passes the web URL rule of ADR 0054 §4. Null for a row from
    /// before ADR 0058 §1e. ADR 0058 §1e, task 008.
    item_enclosure_urls: Option<Vec<Option<String>>>,
    /// The publication date of each item, in the sequence of `item_guids`.
    /// Null for a row from before ADR 0058 §1e. ADR 0058 §1e, task 008.
    item_pub_dates: Option<Vec<Option<i64>>>,
    /// The channel `itunes:author` of the copy. Null when the copy states
    /// none, or for a row from before ADR 0058 §1e. ADR 0058 §1e, task 008.
    author: Option<String>,
    differs_tracks: bool,
    differs_recipients: bool,
    /// True when the `remote_items` list of the row and the record do not name
    /// the same set (ADR 0058 §2, §1d).
    differs_remote_items: bool,
    /// True when this URL's GUID is the `UUIDv5` of the URL itself, and not
    /// of the record's stored source URL (ADR 0058 Section 1b).
    guid_origin: bool,
    /// True when the row differs and has no resolution that holds.
    open: bool,
    feed_recipients: Vec<RouteRecipient>,
    track_recipients: BTreeMap<String, Vec<RouteRecipient>>,
    remote_items: Option<Vec<CopyRemoteItemResponse>>,
    resolution: Option<FeedCopyResolutionResponse>,
}

/// Envelope of `GET /v1/feeds/{guid}/copies`. It carries one extra field
/// beyond the shared [`QueryResponse`] envelope: `copies_over_limit`, the
/// ADR 0058 Section 1a counter of this GUID. Local to the primary; `0` on a
/// community node.
#[derive(Debug, Serialize, ToSchema)]
struct FeedCopiesResponse {
    data: Vec<FeedCopyResponse>,
    pagination: Pagination,
    meta: ResponseMeta,
    copies_over_limit: i64,
}

#[derive(Debug, Serialize, ToSchema)]
struct PodcastPlaysResponse {
    data: Vec<PodcastPlayItem>,
    podcast_play_count: i64,
    podcast_count: i64,
    pagination: Pagination,
    meta: ResponseMeta,
}

#[derive(Debug, Serialize, ToSchema)]
struct PodcastPlayItem {
    feed_guid: String,
    feed_title: String,
    feed_image_url: Option<String>,
    track_guid: String,
    title: String,
    pub_date: Option<i64>,
    entry_count: i64,
    first_start_time_secs: i64,
}

impl From<PlayRow> for PodcastPlayItem {
    fn from(row: PlayRow) -> Self {
        Self {
            feed_guid: row.feed_guid,
            feed_title: row.feed_title,
            feed_image_url: row.feed_image_url,
            track_guid: row.track_guid,
            title: row.title,
            pub_date: row.pub_date,
            entry_count: row.entry_count,
            first_start_time_secs: row.first_start_time_secs,
        }
    }
}

/// One item of `GET /v1/copies` (ADR 0058 Section 3): a record with at
/// least one open copy, or with a `copies_over_limit` counter above zero.
#[derive(Debug, Clone, Serialize, ToSchema)]
struct CopyRecordResponse {
    feed_guid: String,
    feed_url: String,
    title: String,
    /// The channel image of the indexed feed, never the image of a copy. Null
    /// when the feed has no image or the image is not a web URL (ADR 0059
    /// section 6).
    feed_image_url: Option<String>,
    /// The number of open copies of this record.
    copy_count: i64,
    /// Local to the primary. `0` on a community node.
    copies_over_limit: i64,
    /// The newest `first_seen` of an open copy of this record. Null when
    /// the record has no open copy, which happens only when it is listed
    /// solely for a `copies_over_limit` above zero.
    newest_first_seen: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct TrackSummary {
    /// The effective explicit flag (ADR 0135).
    explicit: bool,
    track_guid: String,
    title: String,
    pub_date: Option<i64>,
    duration_secs: Option<i64>,
    image_url: Option<String>,
    track_image_url: Option<String>,
    feed_image_url: Option<String>,
    track_number: Option<i64>,
    publisher_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    podcast_play_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    podcast_count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct RouteResponse {
    recipient_name: Option<String>,
    route_type: String,
    address: String,
    custom_key: Option<String>,
    custom_value: Option<String>,
    split: i64,
    fee: bool,
}

/// One `podcast:value` block of a feed or of a track (ADR 0098 §4).
#[derive(Debug, Clone, Serialize, ToSchema)]
struct ValueBlockResponse {
    block_index: Option<i64>,
    value_type: Option<String>,
    value_method: Option<String>,
    recipients: Vec<RouteResponse>,
}

#[derive(Debug, Serialize, ToSchema)]
struct TrackResponse {
    track_guid: String,
    feed_guid: String,
    title: String,
    publisher_text: Option<String>,
    track_artist: Option<String>,
    track_artist_sort: Option<String>,
    pub_date: Option<i64>,
    duration_secs: Option<i64>,
    image_url: Option<String>,
    track_image_url: Option<String>,
    feed_image_url: Option<String>,
    language: Option<String>,
    enclosure_url: Option<String>,
    enclosure_type: Option<String>,
    enclosure_bytes: Option<i64>,
    track_number: Option<i64>,
    /// The effective explicit flag (ADR 0135).
    explicit: bool,
    /// The explicit value stored for this row.
    declared_explicit: bool,
    description: Option<String>,
    created_at: i64,
    updated_at: i64,
    feed_title: String,
    release_artist: Option<String>,
    /// The source of `release_artist`: `itunes_author`, `itunes_owner`, or
    /// `placeholder`. Null when no ingest has run since migration 0037. ADR
    /// 0049 §5.
    release_artist_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payment_routes: Option<Vec<RouteResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value_blocks: Option<Vec<ValueBlockResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value_time_splits: Option<Vec<VtsResponse>>,
    /// The local form of a value time split (ADR 0073 §4).
    #[serde(skip_serializing_if = "Option::is_none")]
    local_value_time_splits: Option<Vec<LocalVtsResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_links: Option<Vec<SourceEntityLinkResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_ids: Option<Vec<SourceEntityIdResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_contributors: Option<Vec<SourceContributorClaimResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_release_claims: Option<Vec<SourceReleaseClaimResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_enclosures: Option<Vec<SourceItemEnclosureResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_transcripts: Option<Vec<SourceItemTranscriptResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote_items: Option<Vec<TrackRemoteItemResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    publisher: Option<Vec<PublisherResponse>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    podcast_play_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    podcast_count: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
struct PublisherSearchItem {
    publisher_text: String,
    feed_count: i64,
    track_count: i64,
}

#[derive(Debug, Serialize, ToSchema)]
struct PublisherFeedSummary {
    feed_guid: String,
    feed_url: String,
    title: String,
    image_url: Option<String>,
    episode_count: Option<i64>,
    raw_medium: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct PublisherTrackSummary {
    track_guid: String,
    feed_guid: String,
    title: String,
    image_url: Option<String>,
    track_image_url: Option<String>,
    feed_image_url: Option<String>,
    duration_secs: Option<i64>,
    track_number: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
struct PublisherDetailResponse {
    publisher_text: String,
    feeds: Vec<PublisherFeedSummary>,
    tracks: Vec<PublisherTrackSummary>,
}

#[derive(Debug, Serialize, ToSchema)]
struct SearchResponseItem {
    /// The effective explicit flag, or null if the record is gone.
    #[schema(required = true)]
    explicit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The stored `nostr_npub` values of a person feed.
    npubs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The stored website links of a person feed.
    websites: Option<Vec<String>>,
    entity_type: String,
    entity_id: String,
    rank: f64,
    quality_score: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    feed_guid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    href: Option<String>,
    // ADR 0042: a result row is drawable from the search response alone. The
    // title key is always present. It is null only when the indexed row is
    // gone. A summary field that is absent is not evidence that the value is
    // absent in the full record.
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    feed_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    feed_image_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub_date: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_artist_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    episode_count: Option<i64>,
    /// The stored `raw_medium` of a `feed`, `person` or `publisher` row. ADR 0094 §2.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    #[expect(
        clippy::option_option,
        reason = "the outer None removes this field, and the inner None gives null (ADR 0094 §2)"
    )]
    medium: Option<Option<String>>,
    /// The `release_kind` of a `feed`, `person` or `publisher` row. ADR 0094 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    #[expect(
        clippy::option_option,
        reason = "the outer None removes this field, and the inner None gives null (ADR 0094 §3)"
    )]
    release_kind: Option<Option<String>>,
    /// The `newest_item_at` of a `feed`, `person` or `publisher` row. ADR 0094 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<i64>)]
    #[expect(
        clippy::option_option,
        reason = "the outer None removes this field, and the inner None gives null (ADR 0094 §3)"
    )]
    newest_item_at: Option<Option<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_secs: Option<i64>,
    /// Links with two halves on a person row, or confirmed album links on a publisher row.
    /// Present only with `include=link_facts` (ADR 0130 section 5).
    #[serde(skip_serializing_if = "Option::is_none")]
    two_way_link_count: Option<i64>,
    /// Listings with no credit on a person row, or one-way album links on a publisher row.
    /// Present only with `include=link_facts` (ADR 0130 section 5).
    #[serde(skip_serializing_if = "Option::is_none")]
    one_way_link_count: Option<i64>,
    /// The image URLs of at most 4 linked releases of a publisher feed, in
    /// the order of the rows: confirmed albums, confirmed playlists, then
    /// one-way albums. Present only with `two_way_link_count`. ADR 0126
    /// item 14.
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_image_urls: Option<Vec<String>>,
    /// Confirmed playlist links. ADR 0102 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    two_way_playlist_link_count: Option<i64>,
    /// The role tokens of the `publisher_rel` values of the confirmed rows.
    /// The field is only on the row with `two_way_link_count`. ADR 0076 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    stated_rels: Option<Vec<String>>,
    /// The role tokens that the two sides of a confirmed row agree on. The
    /// field is only on the row with `two_way_link_count`. ADR 0076 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    agreed_roles: Option<Vec<String>>,
    /// The confirmed release artists of the row. The field is only on the
    /// row with `two_way_link_count`. ADR 0076 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmed_release_artists: Option<Vec<String>>,
    /// The count of confirmed links with the album that names this feed
    /// first. The field is only on the row with `two_way_link_count`. ADR
    /// 0076 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    first_named_count: Option<i64>,
    /// The number of the releases of `two_way_link_count` for each track
    /// count. The key is the `episode_count` of the release, as text, and the
    /// sum of the values is `two_way_link_count`. Present only where
    /// `two_way_link_count` is. ADR 0092 §1.
    #[serde(skip_serializing_if = "Option::is_none")]
    release_track_counts: Option<BTreeMap<i64, i64>>,
    /// ADR 0084 §10: the sort key of the row, only with `sort=name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    sort_name: Option<String>,
    /// ADR 0084 §10: the date of the row, only with `sort=date`. It is absent
    /// on a row with no date.
    #[serde(skip_serializing_if = "Option::is_none")]
    sort_date: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
struct ArtistTrackItem {
    /// The effective explicit flag (ADR 0135).
    explicit: bool,
    track_guid: String,
    feed_guid: String,
    title: String,
    track_artist: Option<String>,
    track_artist_sort: Option<String>,
    pub_date: Option<i64>,
    duration_secs: Option<i64>,
    image_url: Option<String>,
    track_image_url: Option<String>,
    feed_image_url: Option<String>,
    track_number: Option<i64>,
    feed_title: String,
    release_artist: Option<String>,
    /// The source of `release_artist`: `itunes_author`, `itunes_owner`, or
    /// `placeholder`. Null when no ingest has run since migration 0037. ADR
    /// 0049 §5.
    release_artist_source: Option<String>,
    created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    podcast_play_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    podcast_count: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
struct VtsResponse {
    block_index: Option<i64>,
    value_type: Option<String>,
    value_method: Option<String>,
    start_time_secs: i64,
    duration_secs: Option<i64>,
    remote_feed_guid: String,
    remote_item_guid: String,
    /// The title of the named feed, or null when the node holds no feed with
    /// `remote_feed_guid`. ADR 0059 §7.
    remote_feed_title: Option<String>,
    /// The image URL of the named feed, through `web_url_or_none`, or null
    /// when the node holds no such feed. ADR 0059 §7.
    remote_feed_image_url: Option<String>,
    /// The release artist of the named feed, or null when the node holds no
    /// such feed. ADR 0059 §7.
    remote_release_artist: Option<String>,
    /// The release artist source of the named feed, or null when the node
    /// holds no such feed. ADR 0059 §7.
    remote_release_artist_source: Option<String>,
    /// The `episode_count` of the named feed, or null when the node holds no
    /// such feed. ADR 0059 §7.
    remote_episode_count: Option<i64>,
    /// The `track_guid` of the indexed track that the split names, or null
    /// when no such track is indexed or `remote_item_guid` is empty. ADR 0059
    /// §7.
    remote_track_guid: Option<String>,
    /// The stored `title` of that track, or null. ADR 0059 §7.
    remote_track_title: Option<String>,
    /// The title from the episode chapters, or null (ADR 0136 §6).
    chapter_title: Option<String>,
    /// The stored duration of that track in seconds, or null. ADR 0059 §7.
    remote_track_duration_secs: Option<i64>,
    /// The stored image of that track, through `web_url_or_none`, or null.
    /// ADR 0059 §7.
    remote_track_image_url: Option<String>,
    split: i64,
    /// The stated start time, in seconds (ADR 0073 §4).
    start_time: f64,
    /// The stated duration, in seconds. Null when the source states none
    /// (ADR 0073 §4).
    duration: Option<f64>,
    /// The stated `remoteStartTime`, in seconds. Null when the source
    /// states none (ADR 0073 §4).
    remote_start_time: Option<f64>,
    /// The stated `remotePercentage`. Null when the source states none
    /// (ADR 0073 §4).
    remote_percentage: Option<f64>,
    /// The number of the split in the feed sequence of the track, from 0. The
    /// remote splits and the local splits share the sequence (ADR 0073 §4).
    position: i64,
}

/// Maps a stored split to the `v1` row (ADR 0073 §4). The row keeps its
/// old fields and types. Only a remote split gives a row. The old times are
/// rounded down. `split` is the effective remote percentage: the stated
/// value limited to 0 to 100, or 100 when the source states none. The added
/// fields give the stated values, with no default and no limit. The row
/// also gives the summary of the named feed and of the named track, read by
/// GUID only (ADR 0059 §7). A feed that is not indexed gives null in each
/// summary field. An empty `remote_item_guid` gives null in each track field.
#[expect(
    clippy::cast_possible_truncation,
    reason = "ADR 0073 §4: the v1 row gives each time rounded down to an integer"
)]
fn vts_response_from_split(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    split: ValueTimeSplit,
) -> Result<Option<VtsResponse>, api::ApiError> {
    if split.form != ValueTimeSplitForm::Remote {
        return Ok(None);
    }
    let Some(remote_feed_guid) = split.remote_feed_guid else {
        return Ok(None);
    };
    let remote_item_guid = split.remote_item_guid.unwrap_or_default();
    let feed = named_feed_summary(conn, group, Some(&remote_feed_guid))?;
    // A feed that is not indexed has no title. The feed row always has one.
    let track = if feed.title.is_some() && !remote_item_guid.is_empty() {
        named_track_summary(conn, group, &remote_feed_guid, &remote_item_guid)?
    } else {
        NamedTrackSummary::default()
    };
    let remote_percentage = split.remote_percentage;
    let percentage = remote_percentage.unwrap_or(100.0).clamp(0.0, 100.0);
    Ok(Some(VtsResponse {
        block_index: split.block_index,
        value_type: split.value_type.clone(),
        value_method: split.value_method.clone(),
        start_time_secs: split.start_time_secs.floor() as i64,
        duration_secs: split.duration_secs.map(|d| d.floor() as i64),
        remote_feed_guid,
        remote_item_guid,
        remote_feed_title: feed.title,
        remote_feed_image_url: feed.image_url,
        remote_release_artist: feed.release_artist,
        remote_release_artist_source: feed.release_artist_source,
        remote_episode_count: feed.episode_count,
        remote_track_guid: track.guid,
        remote_track_title: track.title,
        chapter_title: split.chapter_title,
        remote_track_duration_secs: track.duration_secs,
        remote_track_image_url: track.image_url,
        split: percentage.floor() as i64,
        start_time: split.start_time_secs,
        duration: split.duration_secs,
        remote_start_time: split.remote_start_time_secs,
        remote_percentage,
        position: split.position,
    }))
}

/// A local-form value time split (ADR 0073 §4). Each recipient has the
/// fields of a payment route, in source order.
#[derive(Debug, Serialize, ToSchema)]
struct LocalVtsResponse {
    block_index: Option<i64>,
    value_type: Option<String>,
    value_method: Option<String>,
    position: i64,
    start_time: f64,
    duration: Option<f64>,
    recipients: Vec<RouteResponse>,
}

/// Maps a stored split to the local-form `v1` row (ADR 0073 §4). Only a
/// local split gives a row, with its recipients in source order.
fn local_vts_response_from_split(split: ValueTimeSplit) -> Option<LocalVtsResponse> {
    if split.form != ValueTimeSplitForm::Local {
        return None;
    }
    let recipients = split
        .recipients
        .into_iter()
        .map(|r| RouteResponse {
            recipient_name: r.recipient_name,
            route_type: r.route_type.as_str().to_owned(),
            address: r.address,
            custom_key: r.custom_key,
            custom_value: r.custom_value,
            split: r.split,
            fee: r.fee,
        })
        .collect();
    Some(LocalVtsResponse {
        block_index: split.block_index,
        value_type: split.value_type,
        value_method: split.value_method,
        position: split.position,
        start_time: split.start_time_secs,
        duration: split.duration_secs,
        recipients,
    })
}

/// A stored recipient with the fields of its value block (ADR 0098 §4).
struct StoredRoute {
    block_index: Option<i64>,
    value_type: Option<String>,
    value_method: Option<String>,
    recipient: RouteResponse,
}

impl StoredRoute {
    /// Tells if `payment_routes` gives this recipient (ADR 0098 §4). The
    /// block is a Lightning block, the type is `node` or `lnaddress`, and a
    /// `node` address is a public key of 66 hexadecimal characters.
    fn is_lightning_route(&self) -> bool {
        if !matches!(self.value_type.as_deref(), None | Some("lightning")) {
            return false;
        }
        let address = &self.recipient.address;
        match self.recipient.route_type.as_str() {
            "lnaddress" => true,
            "node" => address.len() == 66 && address.bytes().all(|b| b.is_ascii_hexdigit()),
            _ => false,
        }
    }
}

impl From<crate::model::PaymentRoute> for StoredRoute {
    fn from(route: crate::model::PaymentRoute) -> Self {
        Self {
            block_index: route.block_index,
            value_type: route.value_type,
            value_method: route.value_method,
            recipient: RouteResponse {
                recipient_name: route.recipient_name,
                route_type: route.route_type.as_str().to_owned(),
                address: route.address,
                custom_key: route.custom_key,
                custom_value: route.custom_value,
                split: route.split,
                fee: route.fee,
            },
        }
    }
}

impl From<crate::model::FeedPaymentRoute> for StoredRoute {
    fn from(route: crate::model::FeedPaymentRoute) -> Self {
        Self {
            block_index: route.block_index,
            value_type: route.value_type,
            value_method: route.value_method,
            recipient: RouteResponse {
                recipient_name: route.recipient_name,
                route_type: route.route_type.as_str().to_owned(),
                address: route.address,
                custom_key: route.custom_key,
                custom_value: route.custom_value,
                split: route.split,
                fee: route.fee,
            },
        }
    }
}

/// Reads the stored routes of a feed, in stored row order.
fn stored_feed_routes(
    conn: &rusqlite::Connection,
    feed_guid: &str,
) -> Result<Vec<StoredRoute>, db::DbError> {
    Ok(db::get_feed_payment_routes_for_feed(conn, feed_guid)?
        .into_iter()
        .map(StoredRoute::from)
        .collect())
}

/// Reads the stored routes of a track. A track with no stored route gets the
/// routes of its feed (ADR 0098 §4).
fn stored_track_routes(
    conn: &rusqlite::Connection,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Vec<StoredRoute>, db::DbError> {
    let routes = db::get_payment_routes_for_feed_track(conn, feed_guid, track_guid)?;
    if routes.is_empty() {
        return stored_feed_routes(conn, feed_guid);
    }
    Ok(routes.into_iter().map(StoredRoute::from).collect())
}

/// Gives the list of `include=payment_routes`: only the Lightning routes that
/// a client can pay (ADR 0098 §4).
fn lightning_routes(routes: Vec<StoredRoute>) -> Vec<RouteResponse> {
    routes
        .into_iter()
        .filter(StoredRoute::is_lightning_route)
        .map(|route| route.recipient)
        .collect()
}

/// Gives the list of `include=value_blocks`: each block in the order of
/// `block_index`, with no check of a recipient (ADR 0098 §4). The rows with
/// no `block_index` are one block, and that block is the first one.
fn value_blocks_from_routes(routes: Vec<StoredRoute>) -> Vec<ValueBlockResponse> {
    let mut blocks = BTreeMap::<Option<i64>, ValueBlockResponse>::new();
    for route in routes {
        blocks
            .entry(route.block_index)
            .or_insert_with(|| ValueBlockResponse {
                block_index: route.block_index,
                value_type: route.value_type,
                value_method: route.value_method,
                recipients: Vec::new(),
            })
            .recipients
            .push(route.recipient);
    }
    blocks.into_values().collect()
}

#[derive(Debug, Serialize, ToSchema)]
struct PeerResponse {
    node_pubkey: String,
    node_url: String,
    last_push_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct SourceContributorClaimResponse {
    target_feed_guid: Option<String>,
    target_feed_url: Option<String>,
    target_resolution: Option<String>,
    resolved_feed_guid: Option<String>,
    target_medium: Option<String>,
    role_agreement: Option<String>,
    half_b_scope: Option<String>,
    link_state: String,

    entity_type: String,
    entity_id: String,
    position: i64,
    name: String,
    role: Option<String>,
    role_norm: Option<String>,
    group_name: Option<String>,
    /// Null when the raw source value's scheme is not `http` or `https`
    /// (ADR 0054 section 4).
    href: Option<String>,
    /// Null when the raw source value's scheme is not `http` or `https`
    /// (ADR 0054 section 4).
    img: Option<String>,
    npub: Option<String>,
    source: String,
    extraction_path: String,
    observed_at: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct SourceEntityIdResponse {
    entity_type: String,
    entity_id: String,
    position: i64,
    scheme: String,
    value: String,
    source: String,
    extraction_path: String,
    observed_at: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct SourceEntityLinkResponse {
    entity_type: String,
    entity_id: String,
    position: i64,
    link_type: String,
    /// Null when the raw source value's scheme is not `http` or `https`
    /// (ADR 0054 section 4). A `website` or `web_page` link is different.
    /// Its raw value can name a host name with no scheme. The read value
    /// is then `https://` and the raw value (ADR 0054 section 4a).
    url: Option<String>,
    /// True when the node added the `https://` scheme to `url` (ADR 0054
    /// section 4a). Always false for a `link_type` other than `website` or
    /// `web_page`.
    url_scheme_added: bool,
    /// The node value of a `podcast:funding` tag (ADR 0082 section 4).
    /// Null for each other `link_type`.
    label: Option<String>,
    source: String,
    extraction_path: String,
    observed_at: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct SourceReleaseClaimResponse {
    entity_type: String,
    entity_id: String,
    position: i64,
    claim_type: String,
    claim_value: String,
    source: String,
    extraction_path: String,
    observed_at: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct SourcePlatformClaimResponse {
    platform_key: String,
    /// Null when the raw source value's scheme is not `http` or `https`
    /// (ADR 0054 section 4).
    url: Option<String>,
    owner_name: Option<String>,
    source: String,
    extraction_path: String,
    observed_at: i64,
}

#[derive(Debug, Serialize, ToSchema)]
struct SourceItemTranscriptResponse {
    entity_type: String,
    entity_id: String,
    position: i64,
    /// Null when the raw source value's scheme is not `http` or `https`
    /// (ADR 0054 section 4).
    url: Option<String>,
    mime_type: Option<String>,
    language: Option<String>,
    rel: Option<String>,
    source: String,
    extraction_path: String,
    observed_at: i64,
}

#[derive(Debug, Serialize, ToSchema)]
struct SourceItemEnclosureResponse {
    entity_type: String,
    entity_id: String,
    position: i64,
    /// Null when the raw source value's scheme is not `http` or `https`
    /// (ADR 0054 section 4).
    url: Option<String>,
    mime_type: Option<String>,
    bytes: Option<i64>,
    rel: Option<String>,
    title: Option<String>,
    is_primary: bool,
    source: String,
    extraction_path: String,
    observed_at: i64,
    /// The default flag from the feed (ADR 0132 section 3).
    is_default: bool,
    /// Bits each second, or null (ADR 0132 section 3).
    bitrate: Option<i64>,
    /// Height in pixels, or null (ADR 0132 section 3).
    height: Option<i64>,
    /// The language from the feed, or null (ADR 0132 section 3).
    lang: Option<String>,
    /// The codecs from the feed, or null (ADR 0132 section 3).
    codecs: Option<String>,
    /// Web sources in stored sequence (ADR 0132 section 3).
    sources: Vec<EnclosureSourceResponse>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct FeedRemoteItemResponse {
    /// The effective flag of the named track or feed, or null if unavailable.
    #[schema(required = true)]
    remote_explicit: Option<bool>,
    role: Option<String>,
    group_name: Option<String>,
    position: i64,
    medium: Option<String>,
    remote_feed_guid: String,
    remote_feed_url: Option<String>,
    /// Raw `rel` attribute. The Podcast Namespace does not define `rel` on
    /// `podcast:remoteItem`, so this value is non-standard.
    rel: Option<String>,
    source: String,
    /// The title of the named feed, or null when the node holds no feed for
    /// this entry. ADR 0059 §1.
    remote_feed_title: Option<String>,
    /// The image URL of the named feed, or null when the node holds no feed
    /// for this entry. Passed through `web_url_or_none`. ADR 0059 §3.
    remote_feed_image_url: Option<String>,
    /// The release artist of the named feed, or null when the node holds no
    /// feed for this entry. ADR 0059 §1.
    remote_release_artist: Option<String>,
    /// The release artist source of the named feed, or null when the node
    /// holds no feed for this entry. ADR 0059 §1.
    remote_release_artist_source: Option<String>,
    /// The `episode_count` of the named feed, or null when the node holds no
    /// feed for this entry. ADR 0059 §1, added 2026-10-18.
    remote_episode_count: Option<i64>,
    /// The `itemGuid` of the track this entry names, or null when the entry
    /// has no `itemGuid`. Always present. ADR 0060 §3.
    remote_item_guid: Option<String>,
    /// The `title` of the track this entry names, or null when the entry
    /// has no `title`. Always present. ADR 0060 §3.
    remote_item_title: Option<String>,
    /// The `track_guid` of the indexed track that this entry names, or null
    /// when no such track is indexed. Always present. ADR 0060 §3.
    remote_track_guid: Option<String>,
    /// The stored `title` of the track that `remote_track_guid` names, or
    /// null when `remote_track_guid` is null. ADR 0059 §5.
    remote_track_title: Option<String>,
    /// The stored duration of that track in seconds, or null. ADR 0059 §5.
    remote_track_duration_secs: Option<i64>,
    /// The stored image of that item, not a resolved image, or null. Only a
    /// web URL reaches the client (ADR 0054 §4). ADR 0059 §5.
    remote_track_image_url: Option<String>,
}

/// One entry of the channel podroll, with the summary of the named feed
/// (ADR 0107 §4, ADR 0059 §1).
#[derive(Debug, Clone, Serialize, ToSchema)]
struct FeedPodrollItemResponse {
    position: i64,
    medium: Option<String>,
    remote_feed_guid: String,
    remote_feed_url: Option<String>,
    remote_feed_title: Option<String>,
    remote_feed_image_url: Option<String>,
    remote_release_artist: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct TrackRemoteItemResponse {
    position: i64,
    medium: Option<String>,
    remote_feed_guid: String,
    remote_feed_url: Option<String>,
    /// Raw `rel` attribute. The Podcast Namespace does not define `rel` on
    /// `podcast:remoteItem`, so this value is non-standard.
    rel: Option<String>,
    source: String,
    /// The title of the named feed, or null when the node holds no feed for
    /// this entry. ADR 0059 §1.
    remote_feed_title: Option<String>,
    /// The image URL of the named feed, or null when the node holds no feed
    /// for this entry. Passed through `web_url_or_none`. ADR 0059 §3.
    remote_feed_image_url: Option<String>,
    /// The release artist of the named feed, or null when the node holds no
    /// feed for this entry. ADR 0059 §1.
    remote_release_artist: Option<String>,
    /// The release artist source of the named feed, or null when the node
    /// holds no feed for this entry. ADR 0059 §1.
    remote_release_artist_source: Option<String>,
    /// The `episode_count` of the named feed, or null when the node holds no
    /// feed for this entry. ADR 0059 §1, added 2026-10-18.
    remote_episode_count: Option<i64>,
}

/// One entry of `named_feeds` (ADR 0071 §3): a feed that a release names
/// inside `<podcast:publisher>`. Each value is the value of the
/// `music_to_publisher` row of the `publisher` view for the same link.
#[derive(Debug, Clone, Serialize, ToSchema)]
struct NamedFeedEntry {
    /// The GUID that the item names.
    publisher_feed_guid: String,
    /// The title of that feed, or null when the node does not hold it.
    remote_feed_title: Option<String>,
    /// The rank of the item among the publisher items of the release. ADR
    /// 0069 §3a.
    album_names_rank: Option<u32>,
    /// The role set of the link. ADR 0049 §6.
    role: Option<String>,
    /// The agreement of the two sides on the role set. ADR 0049 §6a.
    role_agreement: Option<String>,
    /// `true` when the album names the feed and the feed lists the album. A
    /// confirmed link also has a `role_agreement` that is not `conflict`.
    /// ADR 0049, ADR 0076 §1.
    two_way_validated: bool,
}

impl NamedFeedEntry {
    /// The entries of one release, in the sequence of `album_names_rank`.
    /// `rows` are the `publisher` view rows of the release, as
    /// [`load_publisher`] gives them. A row with no rank goes last.
    fn from_rows(rows: Vec<PublisherResponse>) -> Vec<Self> {
        let mut entries: Vec<Self> = rows
            .into_iter()
            .filter(|row| row.direction == "music_to_publisher")
            .map(|row| Self {
                publisher_feed_guid: row.publisher_feed_guid,
                remote_feed_title: row.remote_feed_title,
                album_names_rank: row.album_names_rank,
                role: row.role,
                role_agreement: row.role_agreement,
                two_way_validated: row.two_way_validated,
            })
            .collect();
        entries.sort_by_key(|entry| (entry.album_names_rank.is_none(), entry.album_names_rank));
        entries
    }
}

/// One entry of `co_credited_feeds` (ADR 0069 §4): a publisher feed that
/// shares one or more confirmed albums with the feed that the client reads.
#[derive(Debug, Clone, Serialize, ToSchema)]
struct CoCreditedFeedResponse {
    feed_guid: String,
    /// The title of that publisher feed, or null when the node holds no feed
    /// for it.
    title: Option<String>,
    /// The different raw `rel` values that the shared albums give that feed,
    /// sorted. Empty when no album states one.
    roles: Vec<String>,
    /// The number of shared confirmed albums.
    album_count: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a named RSS fact in the wire contract (ADR 0049 §4), not a state machine"
)]
struct PublisherResponse {
    /// The effective flag of the named feed, or null if unavailable.
    #[schema(required = true)]
    remote_explicit: Option<bool>,
    direction: String,
    remote_feed_guid: String,
    remote_feed_url: Option<String>,
    remote_feed_medium: Option<String>,
    publisher_feed_guid: String,
    publisher_feed_url: Option<String>,
    music_feed_guid: String,
    music_feed_url: Option<String>,
    /// The album names this publisher feed. ADR 0049 §4.
    music_names_publisher: bool,
    /// The publisher feed lists this album, by any resolution. ADR 0049 §4.
    publisher_lists_music: bool,
    /// How the node resolved the feed that carries `publisher_lists_music`:
    /// `"guid"`, `"feed_url"` or `"unresolved"`. ADR 0049 §3.
    publisher_link_resolution: String,
    /// The time of the URL observation behind `publisher_link_resolution`.
    /// Null unless that value is `"feed_url"`. ADR 0049 §3.
    publisher_link_observed_at: Option<i64>,
    reciprocal_declared: bool,
    reciprocal_medium: Option<String>,
    two_way_validated: bool,
    /// Raw `rel` of the `medium="music"` item, on the publisher feed, that
    /// lists this album. Null when that item is missing or has no `rel`.
    /// A comma separates two or more roles in this raw value.
    ///
    /// The Podcast Namespace does not define `rel` on `podcast:remoteItem`,
    /// so this value is non-standard. ADR 0049 §6.
    publisher_rel: Option<String>,
    /// Raw `rel` of the `medium="publisher"` item, on the album feed, that
    /// names this publisher. Null when that item is missing or has no
    /// `rel`. A comma separates two or more roles in this raw value.
    ///
    /// The Podcast Namespace does not define `rel` on `podcast:remoteItem`,
    /// so this value is non-standard. ADR 0049 §6.
    music_rel: Option<String>,
    /// The role set, sorted and joined by `", "`. Null when neither side
    /// states one, and null on a conflict between the two role sets. ADR
    /// 0049 §6, amended on 2026-10-02: the node gives no guess.
    role: Option<String>,
    /// The source of `role`: `"publisher_rel"`, `"music_rel"`, `"default"`
    /// or `"conflict"`. ADR 0049 §6.
    role_source: String,
    /// Whether the two sides agree on the role: `"both"`, `"one_side"`,
    /// `"conflict"`, or null when no side states one. ADR 0049 §6a. A row
    /// with `"conflict"` is not a confirmed link.
    role_agreement: Option<String>,
    /// The title of the named feed, or null when the node holds no feed for
    /// this entry. ADR 0059 §1.
    remote_feed_title: Option<String>,
    /// The image URL of the named feed, or null when the node holds no feed
    /// for this entry. Passed through `web_url_or_none`. ADR 0059 §3.
    remote_feed_image_url: Option<String>,
    /// The release artist of the named feed, or null when the node holds no
    /// feed for this entry. ADR 0059 §1.
    remote_release_artist: Option<String>,
    /// The release artist source of the named feed, or null when the node
    /// holds no feed for this entry. ADR 0059 §1.
    remote_release_artist_source: Option<String>,
    /// The `episode_count` of the named feed, or null when the node holds no
    /// feed for this entry. ADR 0059 §1, added 2026-10-18.
    remote_episode_count: Option<i64>,
    /// How the album names this publisher feed: `"publisher"` or null. ADR
    /// 0069 §1a and §3. On a `music_to_publisher` row, the value comes from
    /// the album's own item. On a `publisher_to_music` row, it comes from the
    /// album item that names this publisher feed, and it is null when
    /// `music_names_publisher` is false.
    album_names_as: Option<String>,
    /// The one-based place of the item that `album_names_as` uses, among the
    /// album's own publisher-link items, in `position` order. Null when
    /// `album_names_as` is null. ADR 0069 §3a, added 2026-10-18.
    album_names_rank: Option<u32>,
    /// The `newest_item_at` of the named feed, or null when the node holds
    /// no feed for this entry or the feed has no dated item. On a
    /// `publisher_to_music` row it is the date of the newest track of the
    /// release. ADR 0126 item 49.
    newest_item_at: Option<i64>,
    /// The `release_date` of the named feed, in Unix seconds. Null when the
    /// node holds no feed for this entry or the feed has no date. ADR 0126
    /// item 49.
    remote_release_date: Option<i64>,
}

/// Intermediate row type for track queries to avoid complex tuple types.
struct TrackRow {
    explicit: bool,
    track_guid: String,
    feed_guid: String,
    title: String,
    publisher_text: Option<String>,
    track_artist: Option<String>,
    track_artist_sort: Option<String>,
    pub_date: Option<i64>,
    duration_secs: Option<i64>,
    image_url: Option<String>,
    track_image_url: Option<String>,
    feed_image_url: Option<String>,
    language: Option<String>,
    enclosure_url: Option<String>,
    enclosure_type: Option<String>,
    enclosure_bytes: Option<i64>,
    track_number: Option<i64>,
    explicit_int: i64,
    description: Option<String>,
    created_at: i64,
    updated_at: i64,
    feed_title: String,
    release_artist: Option<String>,
    release_artist_source: Option<String>,
}

fn parse_track_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TrackRow> {
    Ok(TrackRow {
        track_guid: row.get(0)?,
        feed_guid: row.get(1)?,
        title: row.get(2)?,
        publisher_text: row.get(3)?,
        track_artist: row.get(4)?,
        track_artist_sort: row.get(5)?,
        pub_date: row.get(6)?,
        duration_secs: row.get(7)?,
        image_url: row.get(8)?,
        language: row.get(9)?,
        enclosure_url: row.get(10)?,
        enclosure_type: row.get(11)?,
        enclosure_bytes: row.get(12)?,
        track_number: row.get(13)?,
        explicit_int: row.get(15)?,
        description: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
        feed_title: row.get(19)?,
        release_artist: row.get(20)?,
        track_image_url: row.get(21)?,
        feed_image_url: row.get(22)?,
        release_artist_source: row.get(23)?,
        explicit: row.get(24)?,
    })
}

/// Summary values a search result needs to draw a row. ADR 0042.
#[derive(Default)]
struct SearchSummary {
    explicit: Option<bool>,
    title: Option<String>,
    feed_title: Option<String>,
    track_image_url: Option<String>,
    feed_image_url: Option<String>,
    pub_date: Option<i64>,
    release_artist: Option<String>,
    release_artist_source: Option<String>,
    episode_count: Option<i64>,
    medium: Option<String>,
    release_kind: Option<String>,
    newest_item_at: Option<i64>,
    track_artist: Option<String>,
    duration_secs: Option<i64>,
}

/// Reads the summary values for a feed hit.
///
/// A feed row holds no track publication date, so `pub_date` stays empty.
fn feed_search_summary(
    conn: &rusqlite::Connection,
    feed_guid: &str,
) -> Result<SearchSummary, api::ApiError> {
    conn.query_row(
        &format!(
            "SELECT title, image_url, release_artist, release_artist_source, episode_count, raw_medium, release_kind, newest_item_at, {} FROM feeds WHERE feed_guid = ?1",
            db::feed_explicit_sql("feeds")
        ),
        params![feed_guid],
        |row| {
            Ok(SearchSummary {
                title: row.get(0)?,
                feed_image_url: row.get(1)?,
                release_artist: row.get(2)?,
                release_artist_source: row.get(3)?,
                episode_count: row.get(4)?,
                medium: row.get(5)?,
                release_kind: row.get(6)?,
                newest_item_at: row.get(7)?,
                explicit: row.get(8)?,
                ..SearchSummary::default()
            })
        },
    )
    .optional()
    .map(Option::unwrap_or_default)
    .map_err(api::ApiError::from)
}

fn get_track_rows_by_guid(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    track_guid: &str,
) -> Result<Vec<TrackRow>, api::ApiError> {
    let shown_filter = if group == MediumGroup::Podcast {
        " AND t.hidden = 0"
    } else {
        ""
    };
    // ADR 0110 §6.2: a track is in the group of its feed.
    let mut stmt = conn.prepare(&format!(
        "SELECT t.track_guid, t.feed_guid, t.title, t.publisher, t.track_artist, t.track_artist_sort, \
         t.pub_date, t.duration_secs, COALESCE(t.image_url, f.image_url), t.language, \
         t.enclosure_url, t.enclosure_type, t.enclosure_bytes, t.track_number, t.season, \
         t.explicit, t.description, t.created_at, t.updated_at, COALESCE(f.title, ''), \
         f.release_artist, t.image_url, f.image_url, f.release_artist_source, {explicit} \
         FROM tracks t LEFT JOIN feeds f ON f.feed_guid = t.feed_guid \
         WHERE t.track_guid = ?1 AND {}{shown_filter} ORDER BY t.feed_guid ASC",
        db::feed_group_condition("f", 2),
        explicit = db::track_explicit_sql("t", "f")
    ))?;

    let rows = stmt.query_map(params![track_guid, group.name()], parse_track_row)?;
    rows.collect::<Result<_, _>>().map_err(api::ApiError::from)
}

fn get_track_row_for_feed(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Option<TrackRow>, api::ApiError> {
    let shown_filter = if group == MediumGroup::Podcast {
        " AND t.hidden = 0"
    } else {
        ""
    };
    conn.query_row(
        &format!(
            "SELECT t.track_guid, t.feed_guid, t.title, t.publisher, t.track_artist, t.track_artist_sort, \
         t.pub_date, t.duration_secs, COALESCE(t.image_url, f.image_url), t.language, \
         t.enclosure_url, t.enclosure_type, t.enclosure_bytes, t.track_number, t.season, \
         t.explicit, t.description, t.created_at, t.updated_at, COALESCE(f.title, ''), \
         f.release_artist, t.image_url, f.image_url, f.release_artist_source, {explicit} \
         FROM tracks t LEFT JOIN feeds f ON f.feed_guid = t.feed_guid \
         WHERE t.feed_guid = ?1 AND t.track_guid = ?2 AND {}{shown_filter}",
            db::feed_group_condition("f", 3),
            explicit = db::track_explicit_sql("t", "f")
        ),
        params![feed_guid, track_guid, group.name()],
        parse_track_row,
    )
    .optional()
    .map_err(api::ApiError::from)
}

/// Intermediate row type for feed queries to avoid complex tuple types.
struct FeedRow {
    explicit: bool,
    feed_guid: String,
    feed_url: String,
    title: String,
    raw_medium: Option<String>,
    release_artist: Option<String>,
    release_artist_source: Option<String>,
    release_artist_sort: Option<String>,
    release_date: Option<i64>,
    last_build_date: Option<i64>,
    release_kind: Option<String>,
    description: Option<String>,
    image_url: Option<String>,
    publisher_text: Option<String>,
    language: Option<String>,
    explicit_int: i64,
    episode_count: Option<i64>,
    newest_item_at: Option<i64>,
    oldest_item_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

const FEED_ROW_COLUMNS: &str = "feed_guid, feed_url, title, raw_medium, release_artist, \
    release_artist_sort, release_date, release_kind, description, image_url, publisher, language, explicit, \
    episode_count, newest_item_at, oldest_item_at, created_at, updated_at, last_build_date, release_artist_source";

fn feed_row_from_sql(row: &rusqlite::Row<'_>) -> rusqlite::Result<FeedRow> {
    Ok(FeedRow {
        feed_guid: row.get(0)?,
        feed_url: row.get(1)?,
        title: row.get(2)?,
        raw_medium: row.get(3)?,
        release_artist: row.get(4)?,
        release_artist_sort: row.get(5)?,
        release_date: row.get(6)?,
        release_kind: row.get(7)?,
        description: row.get(8)?,
        image_url: row.get(9)?,
        publisher_text: row.get(10)?,
        language: row.get(11)?,
        explicit_int: row.get(12)?,
        episode_count: row.get(13)?,
        newest_item_at: row.get(14)?,
        oldest_item_at: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
        last_build_date: row.get(18)?,
        release_artist_source: row.get(19)?,
        explicit: row.get(20)?,
    })
}

/// A publisher feed with confirmed playlists, as ADR 0102 §6 defines it.
#[derive(Debug, Clone, Serialize, ToSchema)]
struct PlaylistPublisherRow {
    #[serde(flatten)]
    feed: FeedResponse,
    newest_playlist_at: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
struct PlaylistPublisherResponse {
    data: Vec<PlaylistPublisherRow>,
    pagination: Pagination,
    meta: ResponseMeta,
}

// ── GET /v1/feeds/{guid} ────────────────────────────────────────────────────

/// The outcome of the `GET /v1/feeds/{guid}` lookup, decided before the
/// response is built (ADR 0052 section 5, task 007).
///
/// `Found` is boxed: `FeedResponse` carries many optional include fields, and
/// an unboxed variant would make every `FeedDetailOutcome` as large as the
/// biggest one (`clippy::large_enum_variant`).
enum FeedDetailOutcome {
    Found(Box<QueryResponse<FeedResponse>>),
    NotFound,
    /// `feed_guid` names a GUID a transition retired. Carries the GUID that
    /// replaced it.
    Superseded {
        superseded_by: String,
    },
}

#[allow(
    clippy::too_many_lines,
    reason = "single paginated-detail flow with optional includes"
)]
async fn handle_get_feed(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Path(feed_guid): Path<String>,
    Query(params): Query<ListQuery>,
) -> Result<Response, api::ApiError> {
    let plays_allowed = podcast_plays_allowed(group, &state.groups);
    let state2 = Arc::clone(&state);
    let outcome = tokio::task::spawn_blocking(move || {
        // Mutex safety compliant — 2026-03-12
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;

        // ADR 0110 §6.2: a feed of another group is a feed that the node does
        // not hold.
        let row_opt = conn
            .query_row(
                &format!(
                    "SELECT {FEED_ROW_COLUMNS}, {explicit} FROM feeds WHERE feed_guid = ?1 AND {}",
                    db::feed_path_condition("feeds", 2),
                    explicit = db::feed_explicit_sql("feeds")
                ),
                params![feed_guid, group.name()],
                feed_row_from_sql,
            )
            .optional()?;

        let Some(row) = row_opt else {
            // ADR 0106 §3: an old GUID answers 404 with its replacement.
            let outcome = match superseded_by(&conn, group, &feed_guid)? {
                Some(superseded_by) => FeedDetailOutcome::Superseded { superseded_by },
                None => FeedDetailOutcome::NotFound,
            };
            return Ok::<_, api::ApiError>(outcome);
        };

        let resp = build_feed_response(&conn, group, plays_allowed, row, &params)?;

        Ok(FeedDetailOutcome::Found(Box::new(QueryResponse {
            data: resp,
            pagination: Pagination {
                cursor: None,
                has_more: false,
            },
            meta: meta(&state2),
        })))
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    match outcome {
        FeedDetailOutcome::Found(result) => Ok(Json(result).into_response()),
        FeedDetailOutcome::NotFound => Err(api::ApiError {
            status: StatusCode::NOT_FOUND,
            message: "feed not found".into(),
            www_authenticate: None,
        }),
        FeedDetailOutcome::Superseded { superseded_by } => Ok((
            StatusCode::NOT_FOUND,
            Json(FeedSupersededBody {
                error: "feed not found".into(),
                superseded_by,
            }),
        )
            .into_response()),
    }
}

/// Gives the title of the feed that `feed_guid` names as its publisher.
///
/// Takes the feed's own publisher link at the lowest position (the items are
/// stored in position order), resolves it with
/// [`db::resolve_listed_feed`], and reads the title of the resolved feed.
/// Gives `None` when the feed names no publisher or the resolver cannot
/// place it. A publisher link is an item with `medium="publisher"` and
/// `source` `podcast_publisher` (ADR 0069 §1a). ADR 0049 §5. The GUID of the
/// resolved feed goes with its title, as ADR 0071 §1a gives.
fn resolve_publisher_feed(
    conn: &rusqlite::Connection,
    feed_guid: &str,
) -> Result<Option<PublisherFeedName>, api::ApiError> {
    let Some(item) = db::get_feed_remote_items_for_feed(conn, feed_guid)?
        .into_iter()
        .find(|item| {
            item.medium.as_deref() == Some("publisher") && is_album_publisher_link(&item.source)
        })
    else {
        return Ok(None);
    };

    let resolution = db::resolve_listed_feed(
        conn,
        &item.remote_feed_guid,
        item.remote_feed_url.as_deref(),
    )?;
    let Some(resolved_guid) = resolution.feed_guid() else {
        return Ok(None);
    };

    Ok(
        db::get_feed(conn, resolved_guid)?.map(|feed| PublisherFeedName {
            feed_guid: feed.feed_guid,
            title: feed.title,
        }),
    )
}

/// The feed that an album names as its publisher: its GUID and its title.
/// ADR 0049 §5 and ADR 0071 §1a.
struct PublisherFeedName {
    feed_guid: String,
    title: String,
}

impl PublisherFeedName {
    /// Splits an optional name into the `publisher_feed_guid` and the
    /// `publisher_feed_title` of a `FeedResponse`.
    fn into_fields(name: Option<Self>) -> (Option<String>, Option<String>) {
        name.map_or((None, None), |name| {
            (Some(name.feed_guid), Some(name.title))
        })
    }
}

/// Builds the derived artist count of a publisher feed, ADR 0049 §7.
///
/// Reads the albums of `feed_guid` with
/// [`db::get_publisher_album_release_artists`], keeps only the albums in
/// `group` (ADR 0110 §7.6), keeps the album with the
/// lowest `feed_guid` for each distinct normalized `release_artist`, and
/// gives the count and the raw values, sorted by the normalized value.
fn publisher_artist_count(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
) -> Result<(i64, Vec<String>), api::ApiError> {
    let mut albums = Vec::new();
    // ADR 0110 §7.6: the count counts only the albums of the group of the path.
    for album in db::get_publisher_album_release_artists(conn, feed_guid)? {
        if db::feed_in_group(conn, group, &album.feed_guid)? {
            albums.push(album);
        }
    }
    albums.sort_by(|a, b| a.feed_guid.cmp(&b.feed_guid));

    // A `BTreeMap` keyed by the normalized value both dedupes and sorts by
    // that value. `albums` is sorted by `feed_guid` ascending, so the first
    // album `entry` sees for a normalized value is the one with the lowest
    // `feed_guid`, and `or_insert` keeps only that one.
    let mut by_normalized: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for album in albums {
        by_normalized
            .entry(sort_key(&album.release_artist))
            .or_insert(album.release_artist);
    }

    let count = i64::try_from(by_normalized.len()).unwrap_or(i64::MAX);
    let artists: Vec<String> = by_normalized.into_values().collect();
    Ok((count, artists))
}

/// Splits a publisher feed's `publisher` view rows into confirmed and
/// unconfirmed release-artist lists, ADR 0061 §1.
///
/// A row counts only when its `direction` is `publisher_to_music` and its
/// `publisher_link_resolution` is not `unresolved` (a listed album). A row
/// counts as confirmed when it is a confirmed link ([`is_confirmed_link`],
/// ADR 0049 §6a). A two-way row with `role_agreement` `conflict` is in
/// neither list (ADR 0061 §1). Each other row counts as unconfirmed. A row
/// gives no artist, and is skipped, when `remote_release_artist` is null or
/// `remote_release_artist_source` is `placeholder`. Two artists are the same value when
/// [`sort_key`] gives the same result; the raw value kept is
/// the first row's, in row order. An artist counted as confirmed is removed
/// from the unconfirmed list.
fn confirmed_and_unconfirmed_release_artists(
    rows: &[PublisherResponse],
) -> (Vec<String>, Vec<String>) {
    let mut confirmed_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut confirmed: Vec<String> = Vec::new();
    let mut unconfirmed_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut unconfirmed: Vec<String> = Vec::new();

    for row in rows {
        if row.direction != "publisher_to_music" || row.publisher_link_resolution == "unresolved" {
            continue;
        }
        if row.remote_release_artist_source.as_deref() == Some("placeholder") {
            continue;
        }
        // ADR 0061 §1: the album of a conflict row names this publisher, so
        // it is not unconfirmed. It is not a confirmed link, so it is not
        // confirmed.
        if row.role_agreement.as_deref() == Some("conflict") {
            continue;
        }
        let Some(artist) = row.remote_release_artist.as_deref() else {
            continue;
        };
        let normalized = sort_key(artist);

        if is_confirmed_link(row) {
            if confirmed_seen.insert(normalized) {
                confirmed.push(artist.to_string());
            }
        } else if unconfirmed_seen.insert(normalized) {
            unconfirmed.push(artist.to_string());
        }
    }

    // ADR 0061 §1: an artist of a confirmed album is not in the unconfirmed
    // list, even when an earlier row listed it there before a later row
    // confirmed the same normalized artist.
    unconfirmed.retain(|artist| !confirmed_seen.contains(&sort_key(artist)));

    (confirmed, unconfirmed)
}

/// The most entries of `cover_image_urls` on one row. ADR 0126 item 14.
const COVER_IMAGE_URL_LIMIT: usize = 4;

/// The link facts of one publisher feed. ADR 0068 §1.
#[derive(Debug, Clone)]
struct LinkFacts {
    two_way_link_count: i64,
    /// ADR 0126 item 14: the `publisher_to_music` rows that are not two-way.
    one_way_link_count: i64,
    /// ADR 0126 item 14: at most [`COVER_IMAGE_URL_LIMIT`] image URLs.
    cover_image_urls: Vec<String>,
    two_way_playlist_link_count: i64,
    stated_rels: Vec<String>,
    agreed_roles: Vec<String>,
    confirmed_release_artists: Vec<String>,
    /// ADR 0071 §2: the confirmed links whose album names this feed first.
    first_named_count: i64,
    /// ADR 0092 §1: the confirmed links for each `episode_count` of the album.
    release_track_counts: BTreeMap<i64, i64>,
}

/// ADR 0126 item 14: a `publisher_to_music` row with one side only. A conflict
/// row is two-way.
fn is_one_way_album(row: &PublisherResponse) -> bool {
    row.direction == "publisher_to_music"
        && !row.two_way_validated
        && row.role_agreement.as_deref() != Some("conflict")
}

/// Derives [`LinkFacts`] from the `publisher` view rows of one feed, as
/// [`load_publisher`] gives them. The values are the values that a full read
/// of the same feed gives, because they come from the same rows and the same
/// functions. Only a confirmed link counts (ADR 0049 §6a), and the roles are
/// tokens (ADR 0068 §5). ADR 0068 §1.
fn link_facts(rows: &[PublisherResponse]) -> LinkFacts {
    let confirmed: Vec<&PublisherResponse> = rows
        .iter()
        .filter(|row| row.direction == "publisher_to_music" && is_confirmed_link(row))
        .collect();
    // ADR 0126 item 14: a one-way link has one side only. A conflict row is
    // two-way, so it is in neither count.
    let one_way = rows.iter().filter(|row| is_one_way_album(row)).count();
    // ADR 0102 §3: playlist links stay separate from album link facts.
    let confirmed_playlists: Vec<&PublisherResponse> = rows
        .iter()
        .filter(|row| row.direction == "publisher_to_playlist" && is_confirmed_link(row))
        .collect();
    // ADR 0126 item 14: confirmed albums, then confirmed playlists, then
    // one-way albums, each in the sequence of the rows.
    let cover_image_urls = confirmed
        .iter()
        .copied()
        .chain(confirmed_playlists.iter().copied())
        .chain(rows.iter().filter(|row| is_one_way_album(row)))
        .filter(|row| row.remote_explicit != Some(true))
        .filter_map(|row| web_url_or_none(row.remote_feed_image_url.as_deref()))
        .take(COVER_IMAGE_URL_LIMIT)
        .collect();
    let stated_rels: std::collections::BTreeSet<String> = confirmed
        .iter()
        .filter_map(|row| row.publisher_rel.as_deref())
        .flat_map(rel_tokens)
        .collect();
    let agreed_roles: std::collections::BTreeSet<String> = confirmed
        .iter()
        .filter(|row| row.role_agreement.as_deref() == Some("both"))
        .filter_map(|row| row.publisher_rel.as_deref())
        .flat_map(rel_tokens)
        .collect();
    let (confirmed_release_artists, _unconfirmed) = confirmed_and_unconfirmed_release_artists(rows);
    let first_named = confirmed
        .iter()
        .filter(|row| row.album_names_rank == Some(1))
        .count();
    // ADR 0092 §1: a confirmed link reads the items of its album, so the node
    // holds the album and `remote_episode_count` is never null here.
    let mut release_track_counts = BTreeMap::new();
    for count in confirmed.iter().filter_map(|row| row.remote_episode_count) {
        *release_track_counts.entry(count).or_insert(0) += 1;
    }
    LinkFacts {
        two_way_link_count: i64::try_from(confirmed.len()).unwrap_or(i64::MAX),
        one_way_link_count: i64::try_from(one_way).unwrap_or(i64::MAX),
        cover_image_urls,
        two_way_playlist_link_count: i64::try_from(confirmed_playlists.len()).unwrap_or(i64::MAX),
        first_named_count: i64::try_from(first_named).unwrap_or(i64::MAX),
        stated_rels: stated_rels.into_iter().collect(),
        agreed_roles: agreed_roles.into_iter().collect(),
        confirmed_release_artists,
        release_track_counts,
    }
}

/// The role set of ADR 0124 §1 and §2 uses the publisher view.
/// Playlist links follow musicindex ADR 0081 R-CURATOR-3 item 5.
fn role_set(rows: &[PublisherResponse], facts: &LinkFacts) -> BTreeSet<String> {
    let mut roles: BTreeSet<String> = facts.stated_rels.iter().cloned().collect();
    if rows.iter().any(|row| {
        row.direction == "publisher_to_playlist"
            && is_confirmed_link(row)
            && row.role_agreement.as_deref() == Some("both")
            && row
                .publisher_rel
                .as_deref()
                .is_some_and(|rel| rel_tokens(rel).iter().any(|token| token == "curator"))
    }) {
        roles.insert("curator".to_owned());
    }
    roles
}

/// ADR 0069 §4: each other publisher feed that a confirmed album of
/// `publisher_guid` also confirms. `rows` are the `publisher` rows of
/// `publisher_guid`. For each two-way album, this reads the album's own
/// rows, and keeps each other two-way publisher of that album. The value
/// is computed at read time and is not stored.
fn co_credited_feeds(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    publisher_guid: &str,
    rows: &[PublisherResponse],
) -> Result<Vec<CoCreditedFeedResponse>, api::ApiError> {
    struct Entry {
        title: Option<String>,
        roles: std::collections::BTreeSet<String>,
        albums: std::collections::BTreeSet<String>,
    }
    let mut entries: std::collections::BTreeMap<String, Entry> = std::collections::BTreeMap::new();

    for row in rows {
        if row.direction != "publisher_to_music" || !is_confirmed_link(row) {
            continue;
        }
        for album_row in load_publisher(conn, group, &row.music_feed_guid)? {
            if album_row.direction != "music_to_publisher"
                || !is_confirmed_link(&album_row)
                || album_row.publisher_feed_guid == publisher_guid
            {
                continue;
            }
            let entry = entries
                .entry(album_row.publisher_feed_guid.clone())
                .or_insert_with(|| Entry {
                    title: album_row.remote_feed_title.clone(),
                    roles: std::collections::BTreeSet::new(),
                    albums: std::collections::BTreeSet::new(),
                });
            if let Some(rel) = album_row.music_rel.as_deref().map(str::trim)
                && !rel.is_empty()
            {
                entry.roles.insert(rel.to_string());
            }
            entry.albums.insert(row.music_feed_guid.clone());
        }
    }

    let mut feeds: Vec<CoCreditedFeedResponse> = entries
        .into_iter()
        .map(|(feed_guid, entry)| CoCreditedFeedResponse {
            feed_guid,
            title: entry.title,
            roles: entry.roles.into_iter().collect(),
            album_count: i64::try_from(entry.albums.len()).unwrap_or(i64::MAX),
        })
        .collect();
    feeds.sort_by(|a, b| {
        b.album_count
            .cmp(&a.album_count)
            .then_with(|| a.feed_guid.cmp(&b.feed_guid))
    });
    Ok(feeds)
}

/// Builds `live_items` for `GET /v1/feeds/{guid}` (ADR 0064 section 6).
///
/// Reads every stored live-event row of `feed_guid` and gives them as
/// [`LiveItemResponse`] values, sorted by `live_item_guid`. `now` is the
/// clock reading the caller took once, for `in_now_view` and
/// `in_upcoming_view`.
fn build_live_items_response(
    conn: &rusqlite::Connection,
    feed_guid: &str,
    now: i64,
    explicit: bool,
) -> Result<Vec<LiveItemResponse>, api::ApiError> {
    let mut events = db::get_live_events_for_feed(conn, feed_guid)?;
    events.sort_by(|a, b| a.live_item_guid.cmp(&b.live_item_guid));
    let hosts = live::confirming_relay_hosts();
    let links = live_item_links_for_feed(conn, feed_guid)?;
    let mut enclosures: HashMap<String, Vec<SourceItemEnclosure>> = HashMap::new();
    for enclosure in db::get_source_item_enclosures_for_feed(conn, feed_guid)? {
        if enclosure.entity_type == "live_item" {
            enclosures
                .entry(enclosure.entity_id.clone())
                .or_default()
                .push(enclosure);
        }
    }
    Ok(events
        .iter()
        .map(|event| {
            let link = links.get(&event.live_item_guid).map(String::as_str);
            let item_enclosures = enclosures
                .get(&event.live_item_guid)
                .map_or(&[][..], Vec::as_slice);
            live_item_response(event, hosts, now, link, item_enclosures, explicit)
        })
        .collect())
}

/// Reads the RSS `<link>` of each live item of `feed_guid`, keyed by
/// `live_item_guid` (ADR 0064 section 6, ADR 0064 task 006).
///
/// Reads every staged entity link of the feed with one query, the batch
/// read the task allows for a feed read. The function keeps the first row
/// of each live item whose `link_type` is `web_page` and whose
/// `extraction_path` is `entity.link`. The parser gives that extraction
/// path only to a plain RSS `<link>` child of a live item. An Atom
/// alternate link has a different extraction path, so it never enters the
/// map.
fn live_item_links_for_feed(
    conn: &rusqlite::Connection,
    feed_guid: &str,
) -> Result<HashMap<String, String>, api::ApiError> {
    let mut links = HashMap::new();
    for link in db::get_source_entity_links_for_feed(conn, feed_guid)? {
        if link.entity_type == "live_item"
            && link.link_type == "web_page"
            && link.extraction_path == "entity.link"
        {
            links.entry(link.entity_id).or_insert(link.url);
        }
    }
    Ok(links)
}

/// Reads the RSS `<link>` of one live item (ADR 0064 section 6, ADR 0064
/// task 006).
///
/// One query for the one row the list route needs, the cost the task
/// allows. The function applies the same rule as
/// [`live_item_links_for_feed`]: it keeps the first row whose `link_type`
/// is `web_page` and whose `extraction_path` is `entity.link`.
fn live_item_link_for_feed_item(
    conn: &rusqlite::Connection,
    feed_guid: &str,
    live_item_guid: &str,
) -> Result<Option<String>, api::ApiError> {
    Ok(
        db::get_source_entity_links_for_feed_entity(conn, feed_guid, "live_item", live_item_guid)?
            .into_iter()
            .find(|link| link.link_type == "web_page" && link.extraction_path == "entity.link")
            .map(|link| link.url),
    )
}

/// Builds one row of `live_items` from a stored [`LiveEvent`] (ADR 0064
/// section 6). `now` is the clock reading the caller took once, for
/// `in_now_view` and `in_upcoming_view`. `link` is the stored raw RSS
/// `<link>` of the live item, when the caller found one (ADR 0064 task
/// 006). `enclosures` are the stored enclosure rows of the live item, in
/// the order of `position` (ADR 0120).
fn live_item_response(
    event: &LiveEvent,
    hosts: &[String],
    now: i64,
    link: Option<&str>,
    enclosures: &[SourceItemEnclosure],
    explicit: bool,
) -> LiveItemResponse {
    let confirming_relay = live::row_has_confirming_relay(event, hosts);
    let (link, link_scheme_added) = match link {
        Some(raw) => web_link_for_read(raw),
        None => (None, false),
    };
    let stream = live_item_stream(enclosures);
    LiveItemResponse {
        explicit,
        live_item_guid: event.live_item_guid.clone(),
        title: event.title.clone(),
        status: event.status.clone(),
        // ADR 0064 section 4: content_link goes through the web URL rule,
        // the same as any other RSS link field.
        content_link: web_url_or_none(event.content_link.as_deref()),
        scheduled_start: event.scheduled_start,
        scheduled_end: event.scheduled_end,
        live_value_uri: live_value_uri_response(event.live_value_uri.as_deref()),
        live_value_protocol: event.live_value_protocol.clone(),
        live_values: event
            .live_values
            .iter()
            .filter_map(|value| {
                live_value_uri_response(Some(&value.uri)).map(|uri| LiveValueResponse {
                    uri,
                    protocol: value.protocol.clone(),
                })
            })
            .collect(),
        confirming_relay,
        in_now_view: live::in_now_view(event, now, confirming_relay),
        in_upcoming_view: live::in_upcoming_view(event, now),
        link,
        link_scheme_added,
        enclosure_url: stream.enclosure_url,
        enclosure_type: stream.enclosure_type,
        alternate_enclosures: stream.alternate_enclosures,
    }
}

/// Shapes `live_value_uri` for a read (ADR 0064 sections 3 and 4).
///
/// A `uri` that parses with a scheme goes through [`web_url_or_none`], so a
/// value that is not `http` or `https` gives no value. A `uri` with no
/// scheme, such as a bare event identifier, is given as it is.
fn live_value_uri_response(uri: Option<&str>) -> Option<String> {
    let raw = uri?;
    if url::Url::parse(raw).is_ok() {
        web_url_or_none(Some(raw))
    } else {
        Some(raw.to_string())
    }
}

fn build_feed_response(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    podcast_plays_allowed: bool,
    row: FeedRow,
    params: &ListQuery,
) -> Result<FeedResponse, api::ApiError> {
    let feed_guid = row.feed_guid.clone();
    let is_publisher_feed = medium::is_publisher(row.raw_medium.as_deref());
    let (publisher_feed_guid, publisher_feed_title) =
        PublisherFeedName::into_fields(resolve_publisher_feed(conn, &feed_guid)?);
    let (copy_count, _newest_open_copy_first_seen) = db::open_copy_summary(conn, &feed_guid)?;
    let pending_guid_change = None;
    // ADR 0064 section 6: the feed read takes one clock reading, so
    // in_now_view and in_upcoming_view agree across every row.
    let now = db::unix_now();
    let live_items = Some(build_live_items_response(
        conn,
        &feed_guid,
        now,
        row.explicit,
    )?);
    // ADR 0097 §3: the single-feed read gives the end of the return wait.
    let return_wait_until = Some(db::return_wait_until(conn, &feed_guid, now)?);
    let episode_count = if group == MediumGroup::Podcast {
        Some(conn.query_row(
            "SELECT COUNT(*) FROM tracks WHERE feed_guid = ?1 AND hidden = 0",
            [&feed_guid],
            |row| row.get(0),
        )?)
    } else {
        row.episode_count
    };

    let mut resp = FeedResponse {
        credit_links: None,
        feed_guid: row.feed_guid,
        feed_url: row.feed_url,
        title: row.title,
        raw_medium: row.raw_medium,
        release_artist: row.release_artist,
        release_artist_source: row.release_artist_source,
        release_artist_sort: row.release_artist_sort,
        release_date: row.release_date,
        last_build_date: row.last_build_date,
        release_kind: row.release_kind,
        description: row.description,
        // ADR 0054 §4: a feed image from RSS reaches the client only when it
        // is a web URL.
        image_url: web_url_or_none(row.image_url.as_deref()),
        publisher_text: row.publisher_text,
        publisher_feed_title,
        publisher_feed_guid,
        distinct_release_artist_count: None,
        distinct_release_artists: None,
        confirmed_release_artist_count: None,
        confirmed_release_artists: None,
        unconfirmed_release_artist_count: None,
        unconfirmed_release_artists: None,
        two_way_link_count: None,
        one_way_link_count: None,
        cover_image_urls: None,
        two_way_playlist_link_count: None,
        confirmed_publisher: None,
        unconfirmed_publisher: None,
        stated_rels: None,
        agreed_roles: None,
        first_named_count: None,
        release_track_counts: None,
        language: row.language,
        explicit: row.explicit,
        declared_explicit: row.explicit_int != 0,
        episode_count,
        newest_item_at: row.newest_item_at,
        oldest_item_at: row.oldest_item_at,
        copy_count,
        created_at: row.created_at,
        updated_at: row.updated_at,
        tracks: None,
        payment_routes: None,
        value_blocks: None,
        source_links: None,
        source_ids: None,
        source_contributors: None,
        source_platforms: None,
        source_release_claims: None,
        remote_items: None,
        podroll: None,
        publisher: None,
        co_credited_feeds: None,
        named_feeds: None,
        pending_guid_change,
        return_wait_until,
        live_items,
        sort_name: None,
    };

    // ADR 0049 §7: only a publisher feed carries the derived artist count.
    // ADR 0061 §1: the same guard also carries the confirmed and
    // unconfirmed artist lists. `publisher_rows` is kept so the `publisher`
    // include below can reuse it instead of calling `load_publisher` again.
    let mut publisher_rows: Option<Vec<PublisherResponse>> = None;
    if medium::is_publisher(resp.raw_medium.as_deref()) {
        let (count, artists) = publisher_artist_count(conn, group, &feed_guid)?;
        resp.distinct_release_artist_count = Some(count);
        resp.distinct_release_artists = Some(artists);

        let rows = load_publisher(conn, group, &feed_guid)?;
        resp.two_way_playlist_link_count = Some(link_facts(&rows).two_way_playlist_link_count);
        let (confirmed, unconfirmed) = confirmed_and_unconfirmed_release_artists(&rows);
        resp.confirmed_release_artist_count =
            Some(i64::try_from(confirmed.len()).unwrap_or(i64::MAX));
        resp.confirmed_release_artists = Some(confirmed);
        resp.unconfirmed_release_artist_count =
            Some(i64::try_from(unconfirmed.len()).unwrap_or(i64::MAX));
        resp.unconfirmed_release_artists = Some(unconfirmed);
        publisher_rows = Some(rows);
    }

    // HitIt request 3: this loop reads `FEED_INCLUDES`, the same list
    // `handle_capabilities` reports, so the two cannot drift apart again.
    for &name in FEED_INCLUDES {
        if !params.includes(name) {
            continue;
        }
        match name {
            "tracks" => {
                // ADR 0042: this route read the track column alone, so
                // `image_url` meant something different here than on every
                // other track route. The feed artwork is already in hand, so
                // no join is needed to resolve it.
                let feed_artwork = resp.image_url.clone();
                let hidden_filter = if group == MediumGroup::Podcast {
                    " AND t.hidden = 0"
                } else {
                    ""
                };
                let mut stmt = conn.prepare(&format!(
                    "SELECT t.track_guid, t.title, t.pub_date, t.duration_secs, t.image_url, t.track_number, t.publisher, {} \
                     FROM tracks t JOIN feeds f ON f.feed_guid = t.feed_guid \
                     WHERE t.feed_guid = ?1{hidden_filter} ORDER BY t.track_number ASC, t.pub_date DESC",
                    db::track_explicit_sql("t", "f")
                ))?;
                let mut tracks: Vec<TrackSummary> = stmt
                    .query_map(params![feed_guid], |row| {
                        // ADR 0054 §4: sanitize once, since this value feeds
                        // both `image_url` (with the feed-artwork fallback)
                        // and `track_image_url` below.
                        let track_image_url: Option<String> =
                            web_url_or_none(row.get::<_, Option<String>>(4)?.as_deref());
                        Ok(TrackSummary {
                            explicit: row.get(7)?,
                            track_guid: row.get(0)?,
                            title: row.get(1)?,
                            pub_date: row.get(2)?,
                            duration_secs: row.get(3)?,
                            image_url: track_image_url.clone().or_else(|| feed_artwork.clone()),
                            track_image_url,
                            feed_image_url: feed_artwork.clone(),
                            track_number: row.get(5)?,
                            publisher_text: row.get(6)?,
                            podcast_play_count: None,
                            podcast_count: None,
                        })
                    })?
                    .collect::<Result<_, _>>()?;
                if params.includes("podcast_plays") && podcast_plays_allowed {
                    let songs: Vec<_> = tracks
                        .iter()
                        .map(|track| (feed_guid.clone(), track.track_guid.clone()))
                        .collect();
                    let counts = podcast_plays::play_counts_for(conn, &songs)?;
                    for track in &mut tracks {
                        let count = counts
                            .get(&(feed_guid.clone(), track.track_guid.clone()))
                            .copied()
                            .unwrap_or_default();
                        track.podcast_play_count = Some(count.podcast_play_count);
                        track.podcast_count = Some(count.podcast_count);
                    }
                }
                resp.tracks = Some(tracks);
            }
            "podcast_plays" => {}
            "payment_routes" => {
                resp.payment_routes = Some(lightning_routes(stored_feed_routes(conn, &feed_guid)?));
            }
            "value_blocks" => {
                resp.value_blocks = Some(value_blocks_from_routes(stored_feed_routes(
                    conn, &feed_guid,
                )?));
            }
            "source_links" => {
                resp.source_links = Some(
                    db::get_source_entity_links_for_entity(conn, "feed", &feed_guid)?
                        .into_iter()
                        .map(entity_link_response)
                        .collect(),
                );
            }
            "source_ids" => {
                resp.source_ids = Some(
                    db::get_source_entity_ids_for_entity(conn, "feed", &feed_guid)?
                        .into_iter()
                        .map(entity_id_response)
                        .collect(),
                );
            }
            "credit_links" => {
                resp.credit_links = Some(load_credit_links(conn, group, &feed_guid)?);
            }
            "source_contributors" => {
                resp.source_contributors = Some(
                    db::get_source_contributor_claims_for_entity(conn, "feed", &feed_guid)?
                        .into_iter()
                        .map(|claim| contributor_claim_response(conn, claim, None))
                        .collect::<Result<_, _>>()?,
                );
            }
            "source_platforms" => {
                resp.source_platforms = Some(
                    db::get_source_platform_claims_for_feed(conn, &feed_guid)?
                        .into_iter()
                        .map(platform_claim_response)
                        .collect(),
                );
            }
            "source_release_claims" => {
                resp.source_release_claims = Some(
                    db::get_source_release_claims_for_entity(conn, "feed", &feed_guid)?
                        .into_iter()
                        .map(release_claim_response)
                        .collect(),
                );
            }
            "remote_items" => {
                let mut items = Vec::new();
                for item in db::get_feed_remote_items_for_feed(conn, &feed_guid)? {
                    // ADR 0110 §7.6: a publisher feed gives only the items of
                    // the group of the path.
                    if is_publisher_feed
                        && !listed_item_in_group(
                            conn,
                            group,
                            &item.remote_feed_guid,
                            item.remote_feed_url.as_deref(),
                        )?
                    {
                        continue;
                    }
                    items.push(feed_remote_item_response(conn, group, item)?);
                }
                resp.remote_items = Some(items);
            }
            "podroll" => {
                let mut items = Vec::new();
                for item in db::get_feed_podroll_for_feed(conn, &feed_guid)? {
                    // ADR 0110 §7.7: a podroll item follows the rule of the
                    // items of a publisher feed.
                    if !listed_item_in_group(
                        conn,
                        group,
                        &item.remote_feed_guid,
                        item.remote_feed_url.as_deref(),
                    )? {
                        continue;
                    }
                    let resolution = db::resolve_listed_feed(
                        conn,
                        &item.remote_feed_guid,
                        item.remote_feed_url.as_deref(),
                    )?;
                    let summary = named_feed_summary(conn, group, resolution.feed_guid())?;
                    items.push(FeedPodrollItemResponse {
                        position: item.position,
                        medium: item.medium,
                        remote_feed_guid: item.remote_feed_guid,
                        remote_feed_url: web_url_or_none(item.remote_feed_url.as_deref()),
                        remote_feed_title: summary.title,
                        remote_feed_image_url: summary.image_url,
                        remote_release_artist: summary.release_artist,
                    });
                }
                resp.podroll = Some(items);
            }
            "publisher" => {
                // ADR 0061 §1: reuse the rows the publisher-feed guard above
                // already loaded, rather than call `load_publisher` again.
                let rows = match publisher_rows.take() {
                    Some(rows) => {
                        // ADR 0069 §4: only a publisher feed gives the
                        // feeds that share its confirmed albums.
                        resp.co_credited_feeds =
                            Some(co_credited_feeds(conn, group, &feed_guid, &rows)?);
                        rows
                    }
                    None => load_publisher(conn, group, &feed_guid)?,
                };
                resp.publisher = Some(rows);
            }
            // FEED_INCLUDES lists only the names matched above.
            _ => unreachable!("FEED_INCLUDES and this match must list the same names"),
        }
    }

    Ok(resp)
}

fn build_track_response(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    podcast_plays_allowed: bool,
    row: TrackRow,
    params: &ListQuery,
) -> Result<TrackResponse, api::ApiError> {
    let track_guid = row.track_guid.clone();
    let feed_guid = row.feed_guid.clone();

    let mut resp = TrackResponse {
        track_guid: row.track_guid,
        feed_guid: row.feed_guid,
        title: row.title,
        publisher_text: row.publisher_text,
        track_artist: row.track_artist,
        track_artist_sort: row.track_artist_sort,
        pub_date: row.pub_date,
        duration_secs: row.duration_secs,
        // ADR 0054 §4: a track image or enclosure from RSS reaches the
        // client only when it is a web URL.
        image_url: web_url_or_none(row.image_url.as_deref()),
        track_image_url: web_url_or_none(row.track_image_url.as_deref()),
        feed_image_url: web_url_or_none(row.feed_image_url.as_deref()),
        language: row.language,
        enclosure_url: web_url_or_none(row.enclosure_url.as_deref()),
        enclosure_type: row.enclosure_type,
        enclosure_bytes: row.enclosure_bytes,
        track_number: row.track_number,
        explicit: row.explicit,
        declared_explicit: row.explicit_int != 0,
        description: row.description,
        created_at: row.created_at,
        updated_at: row.updated_at,
        feed_title: row.feed_title,
        release_artist: row.release_artist,
        release_artist_source: row.release_artist_source,
        payment_routes: None,
        value_blocks: None,
        value_time_splits: None,
        local_value_time_splits: None,
        source_links: None,
        source_ids: None,
        source_contributors: None,
        source_release_claims: None,
        source_enclosures: None,
        source_transcripts: None,
        remote_items: None,
        publisher: None,
        podcast_play_count: None,
        podcast_count: None,
    };

    // HitIt request 3: this loop reads `TRACK_INCLUDES`, the same list
    // `handle_capabilities` reports, so the two cannot drift apart again.
    for &name in TRACK_INCLUDES {
        if !params.includes(name) {
            continue;
        }
        match name {
            "podcast_plays" if podcast_plays_allowed => {
                let counts = podcast_plays::play_counts(conn, &feed_guid, &track_guid)?;
                resp.podcast_play_count = Some(counts.podcast_play_count);
                resp.podcast_count = Some(counts.podcast_count);
            }
            "podcast_plays" => {}
            "payment_routes" => {
                resp.payment_routes = Some(lightning_routes(stored_track_routes(
                    conn,
                    &feed_guid,
                    &track_guid,
                )?));
            }
            "value_blocks" => {
                resp.value_blocks = Some(value_blocks_from_routes(stored_track_routes(
                    conn,
                    &feed_guid,
                    &track_guid,
                )?));
            }
            "value_time_splits" => {
                let mut vts: Vec<VtsResponse> = Vec::new();
                for split in
                    db::get_value_time_splits_for_feed_track(conn, &feed_guid, &track_guid)?
                {
                    if let Some(row) = vts_response_from_split(conn, group, split)? {
                        vts.push(row);
                    }
                }
                resp.value_time_splits = Some(vts);
            }
            "local_value_time_splits" => {
                let vts: Vec<LocalVtsResponse> =
                    db::get_value_time_splits_for_feed_track(conn, &feed_guid, &track_guid)?
                        .into_iter()
                        .filter_map(local_vts_response_from_split)
                        .collect();
                resp.local_value_time_splits = Some(vts);
            }
            "source_links" => {
                resp.source_links = Some(
                    db::get_source_entity_links_for_feed_entity(
                        conn,
                        &feed_guid,
                        "track",
                        &track_guid,
                    )?
                    .into_iter()
                    .map(entity_link_response)
                    .collect(),
                );
            }
            "source_ids" => {
                resp.source_ids = Some(
                    db::get_source_entity_ids_for_feed_entity(
                        conn,
                        &feed_guid,
                        "track",
                        &track_guid,
                    )?
                    .into_iter()
                    .map(entity_id_response)
                    .collect(),
                );
            }
            "source_contributors" => {
                let claims = db::get_effective_source_contributor_claims_for_track(
                    conn,
                    &resp.feed_guid,
                    &track_guid,
                )?;
                resp.source_contributors = Some(
                    claims
                        .into_iter()
                        .map(|claim| contributor_claim_response(conn, claim, Some(&track_guid)))
                        .collect::<Result<_, _>>()?,
                );
            }
            "source_release_claims" => {
                resp.source_release_claims = Some(
                    db::get_source_release_claims_for_feed_entity(
                        conn,
                        &feed_guid,
                        "track",
                        &track_guid,
                    )?
                    .into_iter()
                    .map(release_claim_response)
                    .collect(),
                );
            }
            "source_enclosures" => {
                resp.source_enclosures = Some(
                    db::get_source_item_enclosures_for_feed_entity(
                        conn,
                        &feed_guid,
                        "track",
                        &track_guid,
                    )?
                    .into_iter()
                    .map(enclosure_response)
                    .collect(),
                );
            }
            "source_transcripts" => {
                resp.source_transcripts = Some(
                    db::get_source_item_transcripts_for_feed_entity(
                        conn,
                        &feed_guid,
                        "track",
                        &track_guid,
                    )?
                    .into_iter()
                    .map(transcript_response)
                    .collect(),
                );
            }
            "remote_items" => {
                resp.remote_items = Some(load_track_remote_items(
                    conn,
                    group,
                    &feed_guid,
                    &track_guid,
                )?);
            }
            "publisher" => {
                resp.publisher = Some(load_track_publisher(conn, group, &feed_guid, &track_guid)?);
            }
            // TRACK_INCLUDES lists only the names matched above.
            _ => unreachable!("TRACK_INCLUDES and this match must list the same names"),
        }
    }

    Ok(resp)
}

fn contributor_claim_response(
    conn: &rusqlite::Connection,
    claim: crate::model::SourceContributorClaim,
    item_guid: Option<&str>,
) -> Result<SourceContributorClaimResponse, api::ApiError> {
    let facts = credit_facts(conn, &claim, item_guid)?;
    Ok(SourceContributorClaimResponse {
        target_feed_guid: claim.target_feed_guid,
        target_feed_url: web_url_or_none(claim.target_feed_url.as_deref()),
        target_resolution: facts.target_resolution,
        resolved_feed_guid: facts.resolved_feed_guid,
        target_medium: facts.target_medium,
        role_agreement: facts.role_agreement,
        half_b_scope: facts.half_b_scope,
        link_state: facts.link_state,
        entity_type: claim.entity_type,
        entity_id: claim.entity_id,
        position: claim.position,
        name: claim.name,
        role: claim.role,
        role_norm: claim.role_norm,
        group_name: claim.group_name,
        // ADR 0054 §4: a `podcast:person` href or img from RSS reaches the
        // client only when it is a web URL.
        href: web_url_or_none(claim.href.as_deref()),
        img: web_url_or_none(claim.img.as_deref()),
        npub: claim.npub,
        source: claim.source,
        extraction_path: claim.extraction_path,
        observed_at: claim.observed_at,
    })
}

fn entity_id_response(claim: crate::model::SourceEntityIdClaim) -> SourceEntityIdResponse {
    SourceEntityIdResponse {
        entity_type: claim.entity_type,
        entity_id: claim.entity_id,
        position: claim.position,
        scheme: claim.scheme,
        value: claim.value,
        source: claim.source,
        extraction_path: claim.extraction_path,
        observed_at: claim.observed_at,
    }
}

fn entity_link_response(link: crate::model::SourceEntityLink) -> SourceEntityLinkResponse {
    // ADR 0054 §4: a link from RSS reaches the client only when it is a web
    // URL. ADR 0054 §4a: a stored `website` or `web_page` link can have no
    // scheme. The read value is then `https://` and the stored value, when
    // the stored value names a host name.
    let (url, url_scheme_added) = match link.link_type.as_str() {
        "website" | "web_page" => web_link_for_read(&link.url),
        // ADR 0082 section 4: a `funding` row follows section 4 only.
        _ => (web_url_or_none(Some(&link.url)), false),
    };
    SourceEntityLinkResponse {
        entity_type: link.entity_type,
        entity_id: link.entity_id,
        position: link.position,
        link_type: link.link_type,
        url,
        url_scheme_added,
        label: link.label,
        source: link.source,
        extraction_path: link.extraction_path,
        observed_at: link.observed_at,
    }
}

fn release_claim_response(claim: crate::model::SourceReleaseClaim) -> SourceReleaseClaimResponse {
    SourceReleaseClaimResponse {
        entity_type: claim.entity_type,
        entity_id: claim.entity_id,
        position: claim.position,
        claim_type: claim.claim_type,
        claim_value: claim.claim_value,
        source: claim.source,
        extraction_path: claim.extraction_path,
        observed_at: claim.observed_at,
    }
}

fn platform_claim_response(
    claim: crate::model::SourcePlatformClaim,
) -> SourcePlatformClaimResponse {
    SourcePlatformClaimResponse {
        platform_key: claim.platform_key,
        // ADR 0054 §4: a platform URL derived from RSS reaches the client
        // only when it is a web URL.
        url: web_url_or_none(claim.url.as_deref()),
        owner_name: claim.owner_name,
        source: claim.source,
        extraction_path: claim.extraction_path,
        observed_at: claim.observed_at,
    }
}

fn enclosure_response(enclosure: crate::model::SourceItemEnclosure) -> SourceItemEnclosureResponse {
    SourceItemEnclosureResponse {
        is_default: enclosure.is_default,
        bitrate: enclosure.bitrate,
        height: enclosure.height,
        lang: enclosure.lang,
        codecs: enclosure.codecs,
        sources: enclosure_sources_response(&enclosure.sources),
        entity_type: enclosure.entity_type,
        entity_id: enclosure.entity_id,
        position: enclosure.position,
        // ADR 0054 §4: an alternate enclosure from RSS reaches the client
        // only when it is a web URL.
        url: web_url_or_none(Some(&enclosure.url)),
        mime_type: enclosure.mime_type,
        bytes: enclosure.bytes,
        rel: enclosure.rel,
        title: enclosure.title,
        is_primary: enclosure.is_primary,
        source: enclosure.source,
        extraction_path: enclosure.extraction_path,
        observed_at: enclosure.observed_at,
    }
}

fn transcript_response(t: crate::model::SourceItemTranscript) -> SourceItemTranscriptResponse {
    SourceItemTranscriptResponse {
        entity_type: t.entity_type,
        entity_id: t.entity_id,
        position: t.position,
        // ADR 0054 §4: a `podcast:transcript` URL from RSS reaches the
        // client only when it is a web URL.
        url: web_url_or_none(Some(&t.url)),
        mime_type: t.mime_type,
        language: t.language,
        rel: t.rel,
        source: t.source,
        extraction_path: t.extraction_path,
        observed_at: t.observed_at,
    }
}

/// The summary of the feed that an entry names. ADR 0059 §1.
#[derive(Debug, Default)]
struct NamedFeedSummary {
    explicit: Option<bool>,
    title: Option<String>,
    image_url: Option<String>,
    release_artist: Option<String>,
    release_artist_source: Option<String>,
    /// The `episode_count` of the named feed. ADR 0059 §1, added 2026-10-18.
    episode_count: Option<i64>,
    /// The `newest_item_at` of the named feed. ADR 0126 item 49.
    newest_item_at: Option<i64>,
    /// The `release_date` of the named feed. ADR 0126 item 49.
    release_date: Option<i64>,
}

/// The stored row of a feed that an entry names.
struct NamedFeedRow {
    feed_url: String,
    raw_medium: Option<String>,
    /// The stored group. A publisher feed has none (ADR 0110 §7.2).
    medium_group: Option<String>,
    /// Each field is null when the feed is not in the group of the path (ADR
    /// 0110 §6.6).
    summary: NamedFeedSummary,
}

/// Reads the feed `feed_guid` with one point read, or `None` when the feed is
/// not indexed. The URL and the medium do not depend on `group`. The summary
/// does. ADR 0059 §1, §3 and §4.
fn named_feed_row(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
) -> Result<Option<NamedFeedRow>, api::ApiError> {
    let sql = format!(
        "SELECT feed_url, raw_medium, title, image_url, release_artist, release_artist_source, \
         episode_count, newest_item_at, {}, medium_group, {}, release_date \
         FROM feeds WHERE feed_guid = ?1",
        db::feed_path_condition("feeds", 2),
        db::feed_explicit_sql("feeds")
    );
    let row = conn
        .prepare_cached(&sql)?
        .query_row(params![feed_guid, group.name()], |row| {
            // The condition is null for a feed with no medium. Null is not in
            // the group, as in a WHERE clause.
            let in_group = row.get::<_, Option<bool>>(8)?.unwrap_or(false);
            let summary = if in_group {
                NamedFeedSummary {
                    title: row.get(2)?,
                    // ADR 0059 §3: the channel image, through the ADR 0054 §4
                    // web URL check.
                    image_url: web_url_or_none(row.get::<_, Option<String>>(3)?.as_deref()),
                    release_artist: row.get(4)?,
                    release_artist_source: row.get(5)?,
                    episode_count: row.get(6)?,
                    newest_item_at: row.get(7)?,
                    explicit: row.get(10)?,
                    release_date: row.get(11)?,
                }
            } else {
                NamedFeedSummary::default()
            };
            Ok(NamedFeedRow {
                feed_url: row.get(0)?,
                raw_medium: row.get(1)?,
                medium_group: row.get(9)?,
                summary,
            })
        })
        .optional()?;
    Ok(row)
}

/// Reads the summary of `feed_guid` with one point read. Each field is null
/// when the feed is not indexed, or when it is not in `group` (ADR 0110
/// §6.6). ADR 0059 §1, §3 and §4.
fn named_feed_summary(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: Option<&str>,
) -> Result<NamedFeedSummary, api::ApiError> {
    let Some(feed_guid) = feed_guid else {
        return Ok(NamedFeedSummary::default());
    };
    Ok(named_feed_row(conn, group, feed_guid)?
        .map(|row| row.summary)
        .unwrap_or_default())
}

/// Resolves the feed of a `remote_items` entry from its raw stored values,
/// as ADR 0049 §3 does, and reads its summary. ADR 0059 §2.
fn remote_item_summary(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    remote_feed_guid: &str,
    remote_feed_url: Option<&str>,
) -> Result<NamedFeedSummary, api::ApiError> {
    let resolution = db::resolve_listed_feed(conn, remote_feed_guid, remote_feed_url)?;
    named_feed_summary(conn, group, resolution.feed_guid())
}

/// The summary of the track that an entry names. ADR 0059 §5.
#[derive(Debug, Default)]
struct NamedTrackSummary {
    explicit: Option<bool>,
    guid: Option<String>,
    title: Option<String>,
    duration_secs: Option<i64>,
    image_url: Option<String>,
}

/// Reads the summary of the track `item_guid` of `feed_guid` with one point
/// read. Each field is null when no such track is indexed, or when its feed
/// is not in `group` (ADR 0110 §6.6). The image is the stored image of the
/// item, through `web_url_or_none`. ADR 0059 §5.
fn named_track_summary(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
    item_guid: &str,
) -> Result<NamedTrackSummary, api::ApiError> {
    let shown_filter = if group == MediumGroup::Podcast {
        " AND t.hidden = 0"
    } else {
        ""
    };
    let track = conn
        .query_row(
            &format!(
                "SELECT t.track_guid, t.title, t.duration_secs, t.image_url, {explicit} FROM tracks t \
                 JOIN feeds f ON f.feed_guid = t.feed_guid \
                 WHERE t.feed_guid = ?1 AND t.track_guid = ?2 AND {}{shown_filter}",
                db::feed_group_condition("f", 3),
                explicit = db::track_explicit_sql("t", "f")
            ),
            params![feed_guid, item_guid, group.name()],
            |row| {
                Ok(NamedTrackSummary {
                    explicit: row.get(4)?,
                    guid: Some(row.get::<_, String>(0)?),
                    title: Some(row.get::<_, String>(1)?),
                    duration_secs: row.get::<_, Option<i64>>(2)?,
                    image_url: web_url_or_none(row.get::<_, Option<String>>(3)?.as_deref()),
                })
            },
        )
        .optional()?;
    Ok(track.unwrap_or_default())
}

fn feed_remote_item_response(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    item: crate::model::FeedRemoteItemRaw,
) -> Result<FeedRemoteItemResponse, api::ApiError> {
    // ADR 0059 §2 and ADR 0060 §3: resolve the feed of the entry one time,
    // from the raw stored values. The summary and the track read it.
    let resolution = db::resolve_listed_feed(
        conn,
        &item.remote_feed_guid,
        item.remote_feed_url.as_deref(),
    )?;
    let summary = named_feed_summary(conn, group, resolution.feed_guid())?;
    // ADR 0059 §5: the same lookup that finds the track gives its summary,
    // so the summary adds no query (ADR 0059 §4).
    let track = match (resolution.feed_guid(), item.remote_item_guid.as_deref()) {
        (Some(feed_guid), Some(item_guid)) => {
            named_track_summary(conn, group, feed_guid, item_guid)?
        }
        _ => NamedTrackSummary::default(),
    };

    Ok(FeedRemoteItemResponse {
        remote_explicit: if item.remote_item_guid.is_some() {
            track.explicit
        } else {
            summary.explicit
        },
        role: item.role,
        group_name: item.group_name,
        position: item.position,
        medium: item.medium,
        remote_feed_guid: item.remote_feed_guid,
        // ADR 0054 §4: a `podcast:remoteItem` URL from RSS reaches the
        // client only when it is a web URL.
        remote_feed_url: web_url_or_none(item.remote_feed_url.as_deref()),
        rel: item.rel,
        source: item.source,
        remote_feed_title: summary.title,
        remote_feed_image_url: summary.image_url,
        remote_release_artist: summary.release_artist,
        remote_release_artist_source: summary.release_artist_source,
        remote_episode_count: summary.episode_count,
        remote_item_guid: item.remote_item_guid,
        remote_item_title: item.remote_item_title,
        remote_track_guid: track.guid,
        remote_track_title: track.title,
        remote_track_duration_secs: track.duration_secs,
        remote_track_image_url: track.image_url,
    })
}

/// The resolver-derived facts shared by both directions of a `publisher`
/// view row. ADR 0049 §3 and §4.
struct PublisherLinkFacts {
    music_names_publisher: bool,
    publisher_lists_music: bool,
    publisher_link_resolution: &'static str,
    publisher_link_observed_at: Option<i64>,
    reciprocal_medium: Option<String>,
    publisher_feed_guid: String,
    publisher_feed_url: Option<String>,
    music_feed_guid: String,
    music_feed_url: Option<String>,
    /// The raw `rel` of the matched item on the other side, when the loop
    /// found one. `None` when no candidate matched. ADR 0049 §6.
    matched_item_rel: Option<String>,
    /// The `source` of the album item that names the publisher, on a
    /// `publisher_to_music` row. ADR 0069 §3. Null on the other direction,
    /// and when the album does not name the publisher.
    matched_item_source: Option<String>,
    /// The rank of `matched_item_source`'s item among the album's own
    /// publisher-link items, on a `publisher_to_music` row. ADR 0069 §3a.
    /// Null on the other direction, and when the album does not name the
    /// publisher.
    album_names_rank: Option<u32>,
}

/// The feed that a listed item names, resolved and read one time for each
/// `publisher` view row.
struct ListedFeed<'a> {
    declared_guid: &'a str,
    declared_url: Option<&'a str>,
    resolution: db::ListedFeedResolution,
    /// The stored URL of the resolved feed. `None` when the item did not
    /// resolve.
    stored_url: Option<&'a str>,
}

impl ListedFeed<'_> {
    /// Returns the resolved feed's GUID and stored URL, or the declared GUID
    /// and URL when the item did not resolve. Plan decision 11.
    fn resolved_or_declared(&self) -> (String, Option<String>) {
        (
            self.resolution
                .feed_guid()
                .unwrap_or(self.declared_guid)
                .to_string(),
            self.stored_url.or(self.declared_url).map(str::to_string),
        )
    }
}

/// Builds the facts for a `music_to_publisher` row: `current_feed` names
/// `publisher` as its publisher.
///
/// `music_names_publisher` is true by declaration. `publisher_lists_music`
/// holds when the resolved publisher's own `medium="music"` items include one
/// that resolves back to `current_feed`. ADR 0049 §3, task 005 "Constraints".
fn music_to_publisher_facts(
    conn: &rusqlite::Connection,
    current_feed: &Feed,
    publisher: &ListedFeed<'_>,
) -> Result<PublisherLinkFacts, api::ApiError> {
    let (publisher_feed_guid, publisher_feed_url) = publisher.resolved_or_declared();

    let mut publisher_lists_music = false;
    let mut publisher_link_resolution = "unresolved";
    let mut publisher_link_observed_at = None;
    let mut reciprocal_medium = None;
    let mut matched_item_rel = None;

    if let Some(publisher_guid) = publisher.resolution.feed_guid() {
        for candidate in db::get_feed_remote_items_for_feed(conn, publisher_guid)? {
            let candidate_resolution = db::resolve_listed_feed_with_known(
                conn,
                &current_feed.feed_guid,
                &candidate.remote_feed_guid,
                candidate.remote_feed_url.as_deref(),
            )?;
            if candidate_resolution.feed_guid() == Some(current_feed.feed_guid.as_str()) {
                publisher_lists_music = true;
                publisher_link_resolution = candidate_resolution.kind();
                publisher_link_observed_at = candidate_resolution.observed_at();
                reciprocal_medium = candidate.medium;
                matched_item_rel = candidate.rel;
                break;
            }
        }
    }

    Ok(PublisherLinkFacts {
        music_names_publisher: true,
        publisher_lists_music,
        publisher_link_resolution,
        publisher_link_observed_at,
        reciprocal_medium,
        publisher_feed_guid,
        publisher_feed_url,
        music_feed_guid: current_feed.feed_guid.clone(),
        music_feed_url: Some(current_feed.feed_url.clone()),
        matched_item_rel,
        matched_item_source: None,
        album_names_rank: None,
    })
}

/// Builds the facts for a `publisher_to_music` row: `current_feed` (a
/// publisher feed) lists `music` with `medium="music"`.
///
/// `publisher_lists_music` is true by declaration, and its resolution is the
/// resolution of the listed album. `music_names_publisher` holds when the
/// resolved album's own publisher links include one that resolves back to
/// `current_feed`. A publisher link is an item with `medium="publisher"` and
/// `source` `podcast_publisher` (ADR 0069 §1a). ADR 0049 §3, task 005
/// "Constraints".
fn publisher_to_music_facts(
    conn: &rusqlite::Connection,
    current_feed: &Feed,
    music: &ListedFeed<'_>,
) -> Result<PublisherLinkFacts, api::ApiError> {
    let (music_feed_guid, music_feed_url) = music.resolved_or_declared();

    let mut music_names_publisher = false;
    let mut reciprocal_medium = None;
    let mut matched_item_rel = None;
    let mut matched_item_source = None;
    let mut album_names_rank = None;

    if let Some(album_guid) = music.resolution.feed_guid() {
        // ADR 0069 §3a: kept as a named list, so a match can also give the
        // rank of its own item among this same list, with no second read.
        let album_items = db::get_feed_remote_items_for_feed(conn, album_guid)?;
        for candidate in album_items.iter().filter(|item| {
            item.medium.as_deref() == Some("publisher") && is_album_publisher_link(&item.source)
        }) {
            let candidate_resolution = db::resolve_listed_feed_with_known(
                conn,
                &current_feed.feed_guid,
                &candidate.remote_feed_guid,
                candidate.remote_feed_url.as_deref(),
            )?;
            if candidate_resolution.feed_guid() == Some(current_feed.feed_guid.as_str()) {
                music_names_publisher = true;
                reciprocal_medium.clone_from(&candidate.medium);
                matched_item_rel.clone_from(&candidate.rel);
                matched_item_source = Some(candidate.source.clone());
                album_names_rank = album_item_rank(&album_items, candidate.position);
                break;
            }
        }
    }

    Ok(PublisherLinkFacts {
        music_names_publisher,
        publisher_lists_music: true,
        publisher_link_resolution: music.resolution.kind(),
        publisher_link_observed_at: music.resolution.observed_at(),
        reciprocal_medium,
        publisher_feed_guid: current_feed.feed_guid.clone(),
        publisher_feed_url: Some(current_feed.feed_url.clone()),
        music_feed_guid,
        music_feed_url,
        matched_item_rel,
        matched_item_source,
        album_names_rank,
    })
}

/// Reads a raw `rel` value as a set of roles, and gives that set back as
/// one canonical string. ADR 0049 §6.
///
/// A value with a comma is a comma list: each role loses the white space at
/// its start and its end, and each internal run of white space becomes one
/// space, so `"sound engineer, mastering engineer"` gives two roles. A value
/// with no comma is a list separated by white space, as HTML `rel` is, so
/// `"artist producer"` gives two roles. Each role is lowercased in the ASCII
/// range. An empty role and a duplicate role are removed.
///
/// The result is the role set, sorted by byte order and joined by `", "`.
/// No role can hold a comma, so this joined string is a faithful encoding
/// of the set: two raw values normalize to the same string exactly when
/// their role sets hold the same roles. An empty set counts as no value.
fn normalize_rel(value: &str) -> Option<String> {
    let roles: std::collections::BTreeSet<String> = if value.contains(',') {
        value
            .split(',')
            .map(|part| {
                part.split_whitespace()
                    .collect::<Vec<&str>>()
                    .join(" ")
                    .to_ascii_lowercase()
            })
            .filter(|role| !role.is_empty())
            .collect()
    } else {
        value
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect()
    };

    if roles.is_empty() {
        None
    } else {
        Some(roles.into_iter().collect::<Vec<String>>().join(", "))
    }
}

/// Derives `role` and `role_source` from the raw `rel` of the two items of a
/// `publisher` view row. ADR 0049 §6, plan decisions 8 and 13.
///
/// Each side normalizes with [`normalize_rel`] into its role set. When
/// both sides state a value and the role sets are equal, the result names
/// `publisher_rel` as the source. When the role sets differ, the result is
/// a conflict and carries no role: Provenance First requires that the
/// conflict stay visible rather than have the node pick a side.
fn resolve_role(
    publisher_rel: Option<&str>,
    music_rel: Option<&str>,
) -> (Option<String>, &'static str) {
    let publisher_value = publisher_rel.and_then(normalize_rel);
    let music_value = music_rel.and_then(normalize_rel);

    match (publisher_value, music_value) {
        (Some(value), None) => (Some(value), "publisher_rel"),
        (None, Some(value)) => (Some(value), "music_rel"),
        (Some(publisher_value), Some(music_value)) if publisher_value == music_value => {
            (Some(publisher_value), "publisher_rel")
        }
        (Some(_), Some(_)) => (None, "conflict"),
        (None, None) => (None, "default"),
    }
}

/// ADR 0049 §6a: whether the two sides of a link agree on the role. `both`
/// when both state equal role sets, `one_side` when only one states a role,
/// `conflict` when the sets differ, and `None` when no side states one.
fn role_agreement(publisher_rel: Option<&str>, music_rel: Option<&str>) -> Option<&'static str> {
    match (
        publisher_rel.and_then(normalize_rel),
        music_rel.and_then(normalize_rel),
    ) {
        (Some(publisher_value), Some(music_value)) => Some(if publisher_value == music_value {
            "both"
        } else {
            "conflict"
        }),
        (Some(_), None) | (None, Some(_)) => Some("one_side"),
        (None, None) => None,
    }
}

/// The role tokens of a raw `rel` value, normalized and sorted as
/// [`normalize_rel`] gives them. ADR 0068 §5.
fn rel_tokens(value: &str) -> Vec<String> {
    normalize_rel(value).map_or_else(Vec::new, |roles| {
        roles.split(", ").map(str::to_string).collect()
    })
}

/// ADR 0049 §6a: a confirmed link is two-way, and its sides do not state
/// different role sets. Each count of a link uses only confirmed links.
fn is_confirmed_link(row: &PublisherResponse) -> bool {
    row.two_way_validated && row.role_agreement.as_deref() != Some("conflict")
}

/// ADR 0070 §4: whether a release is of the name level.
///
/// `rows` are the `publisher` view rows of the release, as [`load_publisher`]
/// gives them. Only a `music_to_publisher` row matters: it is a link that
/// the release's own `<podcast:publisher>` states. Such a row is held when
/// the node holds the named publisher feed, which [`load_publisher`] marks
/// with a non-null `remote_feed_title` (ADR 0059 §1).
///
/// The release is of the name level when it has no held link, or when each
/// held link has `role_agreement` `both`, with an agreed role set that does
/// not include `artist`. ADR 0049 §6a owns `role_agreement` and the role
/// tokens.
fn is_name_level_release(rows: &[PublisherResponse]) -> bool {
    rows.iter()
        .filter(|row| row.direction == "music_to_publisher" && row.remote_feed_title.is_some())
        .all(|row| {
            row.role_agreement.as_deref() == Some("both")
                && row
                    .role
                    .as_deref()
                    .map(rel_tokens)
                    .unwrap_or_default()
                    .iter()
                    .all(|token| token != "artist")
        })
}

/// ADR 0069 §1a: an album item with `medium="publisher"` is a publisher
/// link only when its `source` is `podcast_publisher`. Each other such item
/// stays a raw fact, and gives no `publisher` row.
fn is_album_publisher_link(source: &str) -> bool {
    source == "podcast_publisher"
}

/// ADR 0069 §1a and §3: the `album_names_as` value of an album item with
/// `source`. A publisher link gives `publisher`. Each other item gives null.
fn album_names_as_value(source: &str) -> Option<String> {
    is_album_publisher_link(source).then(|| "publisher".to_string())
}

/// ADR 0069 §3a: the one-based rank of the item at `matched_position`, among
/// the publisher-link items of an album, in `position` order. One function
/// gives this rank for both directions of the `publisher` view.
///
/// `items` holds the full feed-level remote items of the album, as
/// [`db::get_feed_remote_items_for_feed`] gives them, already sorted by
/// `position`. The rank counts each item with `medium` `"publisher"` and the
/// source `podcast_publisher` (the same test as [`is_album_publisher_link`]),
/// also an item whose feed the node does not hold.
///
/// The result is `None` when no counted item has `matched_position`. A
/// caller passes the position of the same item that [`album_names_as_value`]
/// reads, so the rank is null exactly when `album_names_as` is null.
fn album_item_rank(
    items: &[crate::model::FeedRemoteItemRaw],
    matched_position: i64,
) -> Option<u32> {
    items
        .iter()
        .filter(|item| {
            item.medium.as_deref() == Some("publisher") && is_album_publisher_link(&item.source)
        })
        .position(|item| item.position == matched_position)
        .and_then(|index| u32::try_from(index + 1).ok())
}

/// This row's own remote item, as the scalar fields [`build_publisher_row`]
/// needs. Its caller's raw item is feed-level (`FeedRemoteItemRaw`) or
/// track-level (`TrackRemoteItemRaw`); both give these same fields, so this
/// type keeps `build_publisher_row` generic over either one. `position` is
/// added by ADR 0069 §3a, for the rank of a `music_to_publisher` row.
struct PublisherRowItem<'a> {
    medium: Option<&'a str>,
    remote_feed_guid: &'a str,
    remote_feed_url: Option<&'a str>,
    rel: Option<&'a str>,
    source: &'a str,
    position: i64,
}

type PublisherRowTarget = (&'static str, db::ListedFeedResolution, Option<NamedFeedRow>);

fn publisher_row_target(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    current_feed: &Feed,
    item: &PublisherRowItem<'_>,
) -> Result<Option<PublisherRowTarget>, api::ApiError> {
    let is_publisher_feed = medium::is_publisher(current_feed.raw_medium.as_deref());
    if !is_publisher_feed && publisher_direction(current_feed, item.medium).is_none() {
        return Ok(None);
    }
    // One resolution and one feed read serve the group, the medium, the facts
    // and the summary of this row.
    let resolution = db::resolve_listed_feed(conn, item.remote_feed_guid, item.remote_feed_url)?;
    let remote_feed = resolution
        .feed_guid()
        .map(|guid| named_feed_row(conn, group, guid))
        .transpose()?
        .flatten();
    // ADR 0110 §7.1 and §7.6: the item of a publisher feed is in the group of
    // its target feed. No attribute of the item selects the direction.
    if is_publisher_feed
        && remote_feed
            .as_ref()
            .and_then(|feed| feed.medium_group.as_deref())
            != Some(group.name())
    {
        return Ok(None);
    }
    let Some(direction) = publisher_direction(
        current_feed,
        if is_publisher_feed {
            remote_feed
                .as_ref()
                .and_then(|feed| feed.raw_medium.as_deref())
        } else {
            item.medium
        },
    ) else {
        return Ok(None);
    };

    Ok(Some((direction, resolution, remote_feed)))
}

/// Builds one `publisher` view row for a remote item of `current_feed`, or
/// `None` when this feed does not accept the item's medium. ADR 0102 §1.
///
/// `current_feed_remote_items` is the full feed-level remote-item list of
/// `current_feed` itself, in `position` order, as the caller already holds
/// it. It gives the rank of a `music_to_publisher` row: `item.position` is
/// this row's own item in that same list. An empty slice is safe: it only
/// ever gives a null rank, which a `publisher_to_music` row or a track-level
/// item (never ranked, ADR 0069 §3a) needs anyway. ADR 0049 §3, §4 and §6.
fn build_publisher_row(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    current_feed: &Feed,
    current_feed_remote_items: &[crate::model::FeedRemoteItemRaw],
    item: &PublisherRowItem<'_>,
) -> Result<Option<PublisherResponse>, api::ApiError> {
    let Some((direction, resolution, remote_feed)) =
        publisher_row_target(conn, group, current_feed, item)?
    else {
        return Ok(None);
    };
    let remote_feed_medium = remote_feed
        .as_ref()
        .and_then(|feed| feed.raw_medium.clone());

    let listed = ListedFeed {
        declared_guid: item.remote_feed_guid,
        declared_url: item.remote_feed_url,
        resolution,
        stored_url: remote_feed.as_ref().map(|feed| feed.feed_url.as_str()),
    };
    let facts = match direction {
        "music_to_publisher" => music_to_publisher_facts(conn, current_feed, &listed)?,
        "publisher_to_music" | "publisher_to_playlist" => {
            publisher_to_music_facts(conn, current_feed, &listed)?
        }
        _ => unreachable!("publisher_direction only returns handled names"),
    };

    let reciprocal_declared = facts.music_names_publisher && facts.publisher_lists_music;

    // `item` (this row's own remote item) and `facts.matched_item_rel` (the
    // matched item on the other side, if any) give `publisher_rel` and
    // `music_rel` in an order that depends on which side `item` is on.
    // ADR 0049 §6, task 006 "Constraints".
    let own_rel = item.rel.map(str::to_string);
    let (publisher_rel, music_rel) = match direction {
        "music_to_publisher" => (facts.matched_item_rel, own_rel),
        "publisher_to_music" | "publisher_to_playlist" => (own_rel, facts.matched_item_rel),
        _ => unreachable!("publisher_direction only returns handled names"),
    };
    let (role, role_source) = resolve_role(publisher_rel.as_deref(), music_rel.as_deref());
    let role_agreement = role_agreement(publisher_rel.as_deref(), music_rel.as_deref());

    // ADR 0059 §2: the summary of the feed on the other side.
    let summary = remote_feed.map(|feed| feed.summary).unwrap_or_default();

    // ADR 0069 §3: compute album_names_as from the source of the album's item.
    // On a music_to_publisher row, the value comes from this feed's own item (item.source).
    // On a publisher_to_music row, it comes from the album item (from the matched facts),
    // and it is null when music_names_publisher is false.
    let album_names_as = match direction {
        "music_to_publisher" => album_names_as_value(item.source),
        "publisher_to_music" | "publisher_to_playlist" => facts
            .matched_item_source
            .as_deref()
            .and_then(album_names_as_value),
        _ => unreachable!("publisher_direction only returns handled names"),
    };

    // ADR 0069 §3a: the rank of the same matched item that gives
    // album_names_as, from the list each direction already holds.
    let album_names_rank = match direction {
        "music_to_publisher" => album_item_rank(current_feed_remote_items, item.position),
        "publisher_to_music" | "publisher_to_playlist" => facts.album_names_rank,
        _ => unreachable!("publisher_direction only returns handled names"),
    };

    // ADR 0054 §4: `remote_feed_url` is the raw `podcast:remoteItem` URL.
    // `publisher_feed_url` and `music_feed_url` fall back to that same raw
    // value when the resolver could not resolve the item to a stored feed
    // (`resolved_or_declared`), so all three go through the helper.
    Ok(Some(PublisherResponse {
        remote_explicit: summary.explicit,
        direction: direction.to_string(),
        remote_feed_guid: item.remote_feed_guid.to_string(),
        remote_feed_url: web_url_or_none(item.remote_feed_url),
        remote_feed_medium,
        publisher_feed_guid: facts.publisher_feed_guid,
        publisher_feed_url: web_url_or_none(facts.publisher_feed_url.as_deref()),
        music_feed_guid: facts.music_feed_guid,
        music_feed_url: web_url_or_none(facts.music_feed_url.as_deref()),
        music_names_publisher: facts.music_names_publisher,
        publisher_lists_music: facts.publisher_lists_music,
        publisher_link_resolution: facts.publisher_link_resolution.to_string(),
        publisher_link_observed_at: facts.publisher_link_observed_at,
        reciprocal_declared,
        reciprocal_medium: facts.reciprocal_medium,
        two_way_validated: reciprocal_declared,
        publisher_rel,
        music_rel,
        role,
        role_source: role_source.to_string(),
        role_agreement: role_agreement.map(str::to_string),
        remote_feed_title: summary.title,
        remote_feed_image_url: summary.image_url,
        remote_release_artist: summary.release_artist,
        remote_release_artist_source: summary.release_artist_source,
        remote_episode_count: summary.episode_count,
        album_names_as,
        album_names_rank,
        newest_item_at: summary.newest_item_at,
        remote_release_date: summary.release_date,
    }))
}

fn load_publisher(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
) -> Result<Vec<PublisherResponse>, api::ApiError> {
    let Some(current_feed) = db::get_feed(conn, feed_guid)? else {
        return Ok(Vec::new());
    };
    let remote_items = db::get_feed_remote_items_for_feed(conn, feed_guid)?;
    let mut rows = Vec::new();

    for item in &remote_items {
        // ADR 0069 §1a: a bare `medium="publisher"` item next to a
        // `<podcast:publisher>` is a raw fact, not a link. The track view
        // (`load_track_publisher`) keeps its items: they are not album items.
        if item.medium.as_deref() == Some("publisher") && !is_album_publisher_link(&item.source) {
            continue;
        }
        if let Some(row) = build_publisher_row(
            conn,
            group,
            &current_feed,
            // ADR 0069 §3a: `current_feed` is the album of a
            // `music_to_publisher` row, so its own full item list gives the
            // rank, with no second read.
            &remote_items,
            &PublisherRowItem {
                medium: item.medium.as_deref(),
                remote_feed_guid: &item.remote_feed_guid,
                remote_feed_url: item.remote_feed_url.as_deref(),
                rel: item.rel.as_deref(),
                source: &item.source,
                position: item.position,
            },
        )? {
            rows.push(row);
        }
    }

    Ok(rows)
}

fn load_track_remote_items(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Vec<TrackRemoteItemResponse>, api::ApiError> {
    let items = db::get_track_remote_items_for_feed_track(conn, feed_guid, track_guid)?;
    let mut responses = Vec::new();
    for item in items {
        let summary = remote_item_summary(
            conn,
            group,
            &item.remote_feed_guid,
            item.remote_feed_url.as_deref(),
        )?;

        responses.push(TrackRemoteItemResponse {
            position: item.position,
            medium: item.medium,
            remote_feed_guid: item.remote_feed_guid,
            // ADR 0054 §4: a `podcast:remoteItem` URL from RSS reaches the
            // client only when it is a web URL.
            remote_feed_url: web_url_or_none(item.remote_feed_url.as_deref()),
            rel: item.rel,
            source: item.source,
            remote_feed_title: summary.title,
            remote_feed_image_url: summary.image_url,
            remote_release_artist: summary.release_artist,
            remote_release_artist_source: summary.release_artist_source,
            remote_episode_count: summary.episode_count,
        });
    }
    Ok(responses)
}

fn load_track_publisher(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
    track_guid: &str,
) -> Result<Vec<PublisherResponse>, api::ApiError> {
    let Some(current_track) = db::get_track_for_feed(conn, feed_guid, track_guid)? else {
        return Ok(Vec::new());
    };
    // For item-level, the "music feed" is the track's parent feed.
    let current_feed =
        db::get_feed(conn, &current_track.feed_guid)?.ok_or_else(|| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "orphaned track".into(),
            www_authenticate: None,
        })?;
    let remote_items = db::get_track_remote_items_for_feed_track(conn, feed_guid, track_guid)?;
    let mut rows = Vec::new();

    for item in remote_items {
        if let Some(row) = build_publisher_row(
            conn,
            group,
            &current_feed,
            // ADR 0069 §3a: a track-level item never carries the source
            // `podcast_publisher` (only a feed-level item can, src/api.rs),
            // so a music_to_publisher row from this loop always has a null
            // `album_names_as`. This empty slice keeps its rank null too,
            // with no extra read of the feed's own items.
            &[],
            &PublisherRowItem {
                medium: item.medium.as_deref(),
                remote_feed_guid: &item.remote_feed_guid,
                remote_feed_url: item.remote_feed_url.as_deref(),
                rel: item.rel.as_deref(),
                source: &item.source,
                position: item.position,
            },
        )? {
            rows.push(row);
        }
    }

    Ok(rows)
}

/// Whether a listed item is in `group` (ADR 0110 §7.1 and §7.5).
///
/// The group of an item is the group of its held target feed, from
/// [`db::listed_item_group`]. An item with no held target is in no group.
fn listed_item_in_group(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    remote_feed_guid: &str,
    remote_feed_url: Option<&str>,
) -> Result<bool, api::ApiError> {
    Ok(
        db::listed_item_group(conn, remote_feed_guid, remote_feed_url)?.as_deref()
            == Some(group.name()),
    )
}

fn publisher_direction(current_feed: &Feed, item_medium: Option<&str>) -> Option<&'static str> {
    if medium::is_publisher(current_feed.raw_medium.as_deref()) {
        return if medium::is_musicl(item_medium) {
            Some("publisher_to_playlist")
        } else {
            Some("publisher_to_music")
        };
    }
    match item_medium {
        Some("publisher") => Some("music_to_publisher"),
        Some("music") => Some("publisher_to_music"),
        _ => None,
    }
}

// ── GET /v1/tracks/{guid} ────────────────────────────────────────────────────

#[allow(
    clippy::too_many_lines,
    reason = "single paginated-detail flow with optional includes"
)]
async fn handle_get_track(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Path(track_guid): Path<String>,
    Query(params): Query<ListQuery>,
) -> Result<Response, api::ApiError> {
    let plays_allowed = podcast_plays_allowed(group, &state.groups);
    let state2 = Arc::clone(&state);
    let track_guid2 = track_guid.clone();
    let result = tokio::task::spawn_blocking(move || {
        // Mutex safety compliant — 2026-03-12
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;

        let rows = get_track_rows_by_guid(&conn, group, &track_guid2)?;
        match rows.len() {
            0 => Err(api::ApiError {
                status: StatusCode::NOT_FOUND,
                message: "track not found".into(),
                www_authenticate: None,
            }),
            1 => {
                let resp = build_track_response(
                    &conn,
                    group,
                    plays_allowed,
                    rows.into_iter().next().expect("one row"),
                    &params,
                )?;
                Ok::<_, api::ApiError>(EitherTrackResponse::Found(Box::new(resp)))
            }
            _ => Ok(EitherTrackResponse::Ambiguous(
                rows.iter()
                    .map(|row| api::AmbiguousTrackGuidCandidate {
                        feed_guid: row.feed_guid.clone(),
                        href: group_track_href(group, &row.feed_guid, &row.track_guid),
                    })
                    .collect(),
            )),
        }
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    match result {
        EitherTrackResponse::Found(resp) => Ok(Json(QueryResponse {
            data: *resp,
            pagination: Pagination {
                cursor: None,
                has_more: false,
            },
            meta: meta(&state),
        })
        .into_response()),
        EitherTrackResponse::Ambiguous(candidates) => {
            Ok(api::ambiguous_track_guid_response(&track_guid, candidates))
        }
    }
}

enum EitherTrackResponse {
    Found(Box<TrackResponse>),
    Ambiguous(Vec<api::AmbiguousTrackGuidCandidate>),
}

enum TrackDetailOutcome {
    Found(Box<TrackResponse>),
    NotFound,
    Superseded { superseded_by: String },
}

/// Reads one track of a feed for the single route and the batch route
/// (ADR 0127 §4).
fn read_feed_track(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    plays_allowed: bool,
    feed_guid: &str,
    track_guid: &str,
    params: &ListQuery,
) -> Result<TrackDetailOutcome, api::ApiError> {
    let Some(row) = get_track_row_for_feed(conn, group, feed_guid, track_guid)? else {
        // ADR 0106 §3: the link applies only to an old GUID that no
        // record holds. A live feed with no such track gives the usual
        // `404`.
        if db::feed_in_group(conn, group, feed_guid)? {
            return Ok::<_, api::ApiError>(TrackDetailOutcome::NotFound);
        }
        return Ok(match superseded_by(conn, group, feed_guid)? {
            Some(superseded_by) => TrackDetailOutcome::Superseded { superseded_by },
            None => TrackDetailOutcome::NotFound,
        });
    };
    Ok(TrackDetailOutcome::Found(Box::new(build_track_response(
        conn,
        group,
        plays_allowed,
        row,
        params,
    )?)))
}

/// The maximum number of pairs in one track batch (ADR 0127 §2).
pub const TRACK_BATCH_LIMIT: usize = 100;

#[derive(Debug, Deserialize, ToSchema)]
struct TrackBatchPair {
    feed_guid: String,
    track_guid: String,
}

#[derive(Debug, Deserialize, ToSchema)]
struct TrackBatchRequest {
    #[schema(max_items = 100)]
    tracks: Vec<TrackBatchPair>,
}

#[derive(Debug, Serialize, ToSchema)]
struct TrackBatchResult {
    feed_guid: String,
    track_guid: String,
    #[schema(required = true)]
    track: Option<Box<TrackResponse>>,
    #[schema(required = true)]
    superseded_by: Option<String>,
}

/// `POST /v1/track-batch`: one result for each pair, in the request order
/// (ADR 0127).
async fn handle_track_batch(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<ListQuery>,
    body: Result<Json<serde_json::Value>, JsonRejection>,
) -> Result<Json<QueryResponse<Vec<TrackBatchResult>>>, api::ApiError> {
    let Json(request) = body.map_err(|error| api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: error.body_text(),
        www_authenticate: None,
    })?;
    // Serde also accepts arrays for structs. ADR 0127 §2 requires objects.
    if !request.is_object()
        || !request["tracks"]
            .as_array()
            .is_some_and(|pairs| pairs.iter().all(serde_json::Value::is_object))
    {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "the body must be an object with a tracks array of pair objects".into(),
            www_authenticate: None,
        });
    }
    let request: TrackBatchRequest =
        serde_json::from_value(request).map_err(|error| api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("invalid track batch: {error}"),
            www_authenticate: None,
        })?;
    if request.tracks.len() > TRACK_BATCH_LIMIT {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("track batch limit is {TRACK_BATCH_LIMIT} pairs"),
            www_authenticate: None,
        });
    }
    let plays_allowed = podcast_plays_allowed(group, &state.groups);
    let state2 = Arc::clone(&state);
    let data = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|error| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {error}"),
            www_authenticate: None,
        })?;
        request
            .tracks
            .into_iter()
            .map(|pair| {
                let outcome = read_feed_track(
                    &conn,
                    group,
                    plays_allowed,
                    &pair.feed_guid,
                    &pair.track_guid,
                    &params,
                )?;
                let (track, superseded_by) = match outcome {
                    TrackDetailOutcome::Found(track) => (Some(track), None),
                    TrackDetailOutcome::NotFound => (None, None),
                    TrackDetailOutcome::Superseded { superseded_by } => (None, Some(superseded_by)),
                };
                Ok(TrackBatchResult {
                    feed_guid: pair.feed_guid,
                    track_guid: pair.track_guid,
                    track,
                    superseded_by,
                })
            })
            .collect::<Result<Vec<_>, api::ApiError>>()
    })
    .await
    .map_err(|error| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {error}"),
        www_authenticate: None,
    })??;
    Ok(Json(QueryResponse {
        data,
        pagination: Pagination {
            cursor: None,
            has_more: false,
        },
        meta: meta(&state),
    }))
}

#[allow(
    clippy::too_many_lines,
    reason = "single paginated-detail flow with optional includes"
)]
async fn handle_get_feed_track(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Path((feed_guid, track_guid)): Path<(String, String)>,
    Query(params): Query<ListQuery>,
) -> Result<Response, api::ApiError> {
    let plays_allowed = podcast_plays_allowed(group, &state.groups);
    let state2 = Arc::clone(&state);
    let not_found_feed_guid = feed_guid.clone();
    let not_found_track_guid = track_guid.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;

        read_feed_track(
            &conn,
            group,
            plays_allowed,
            &feed_guid,
            &track_guid,
            &params,
        )
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    match outcome {
        TrackDetailOutcome::Found(result) => Ok(Json(QueryResponse {
            data: result,
            pagination: Pagination {
                cursor: None,
                has_more: false,
            },
            meta: meta(&state),
        })
        .into_response()),
        TrackDetailOutcome::NotFound => Err(api::ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!(
                "track {not_found_track_guid} not found in feed {not_found_feed_guid}"
            ),
            www_authenticate: None,
        }),
        TrackDetailOutcome::Superseded { superseded_by } => Ok((
            StatusCode::NOT_FOUND,
            Json(FeedSupersededBody {
                error: "feed not found".into(),
                superseded_by,
            }),
        )
            .into_response()),
    }
}

/// ADR 0115 §3.1 permits podcast play counts on the music path when this node holds `podcast`.
fn podcast_plays_allowed(group: MediumGroup, groups: &NodeGroups) -> bool {
    group == MediumGroup::Music && groups.holds(MediumGroup::Podcast)
}

async fn handle_podcast_plays(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Path((feed_guid, track_guid)): Path<(String, String)>,
    Query(params): Query<ListQuery>,
) -> Result<Response, api::ApiError> {
    let after = params
        .cursor
        .as_deref()
        .map(|cursor| {
            let decoded = decode_cursor(cursor)?;
            let mut parts = decoded.splitn(3, '\0');
            let date = parts.next().unwrap_or_default();
            let podcast_guid = parts.next().unwrap_or_default();
            let episode_guid = parts.next().unwrap_or_default();
            if parts.next().is_some() || podcast_guid.is_empty() || episode_guid.is_empty() {
                return Err(api::ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "invalid cursor format".into(),
                    www_authenticate: None,
                });
            }
            let pub_date = if date.is_empty() {
                None
            } else {
                Some(date.parse().map_err(|_error| api::ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "invalid cursor format".into(),
                    www_authenticate: None,
                })?)
            };
            Ok(PlayCursor {
                pub_date,
                feed_guid: podcast_guid.to_owned(),
                track_guid: episode_guid.to_owned(),
            })
        })
        .transpose()?;
    let limit = params.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX);
    let state2 = Arc::clone(&state);
    let missing_feed_guid = feed_guid.clone();
    let missing_track_guid = track_guid.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|error| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {error}"),
            www_authenticate: None,
        })?;
        if get_track_row_for_feed(&conn, group, &feed_guid, &track_guid)?.is_none() {
            return Ok::<_, api::ApiError>(None);
        }
        let (rows, cursor) = podcast_plays::plays_page(
            &conn,
            &feed_guid,
            &track_guid,
            after.as_ref(),
            usize::try_from(limit).unwrap_or(50),
        )?;
        let counts = podcast_plays::play_counts(&conn, &feed_guid, &track_guid)?;
        Ok(Some((rows, cursor, counts)))
    })
    .await
    .map_err(|error| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {error}"),
        www_authenticate: None,
    })??;
    let Some((rows, cursor, counts)) = outcome else {
        return Err(api::ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!("track {missing_track_guid} not found in feed {missing_feed_guid}"),
            www_authenticate: None,
        });
    };
    let cursor = cursor.map(|value| {
        encode_cursor(&format!(
            "{}\0{}\0{}",
            value
                .pub_date
                .map_or_else(String::new, |date| date.to_string()),
            value.feed_guid,
            value.track_guid
        ))
    });
    Ok(Json(PodcastPlaysResponse {
        data: rows.into_iter().map(PodcastPlayItem::from).collect(),
        podcast_play_count: counts.podcast_play_count,
        podcast_count: counts.podcast_count,
        pagination: Pagination {
            has_more: cursor.is_some(),
            cursor,
        },
        meta: meta(&state),
    })
    .into_response())
}

// ── GET /v1/feeds/{guid}/route-history ──────────────────────────────────────
// ADR 0053 Section 4.

/// Which entity a [`RouteHistoryEntry`] reports a recipient-set change for.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum RouteHistorySubject {
    Feed,
    Track,
}

/// One row of `GET /v1/feeds/{guid}/route-history` (ADR 0053 Section 4).
///
/// Written only when the recipient set of `subject` differs from the last
/// set recorded for it. `track_guid` is `None` for the feed itself.
/// `old_recipients` is `None` for the first set recorded for that subject.
#[derive(Debug, Clone, Serialize, ToSchema)]
struct RouteHistoryEntry {
    subject: RouteHistorySubject,
    track_guid: Option<String>,
    event_id: String,
    seq: i64,
    changed_at: i64,
    old_recipients: Option<Vec<RouteRecipient>>,
    new_recipients: Vec<RouteRecipient>,
}

/// At most this many route-history entries are returned, newest last (ADR
/// 0053 Section 4).
const ROUTE_HISTORY_MAX_ENTRIES: usize = 1000;

/// Builds the route-history entries from `events`, which must already be
/// filtered to one feed and ordered by `seq` ascending.
///
/// The feed keeps one running recipient set; each track keeps its own,
/// keyed by `track_guid`. An entry is written only when a payload's
/// recipient set differs from the last set recorded for its subject.
fn build_route_history_entries(events: Vec<event::Event>) -> Vec<RouteHistoryEntry> {
    let mut entries = Vec::new();
    let mut last_feed_set: Option<Vec<RouteRecipient>> = None;
    let mut last_track_sets: HashMap<String, Vec<RouteRecipient>> = HashMap::new();

    for ev in events {
        let (track_guid, new_set) = match &ev.payload {
            event::EventPayload::FeedRoutesReplaced(p) => {
                (None, crate::model::feed_recipient_set(&p.routes))
            }
            event::EventPayload::RoutesReplaced(p) => (
                Some(p.track_guid.clone()),
                crate::model::recipient_set(&p.routes),
            ),
            event::EventPayload::TrackUpserted(p) => (
                Some(p.track.track_guid.clone()),
                crate::model::recipient_set(&p.routes),
            ),
            _ => continue,
        };

        let last = track_guid.as_ref().map_or_else(
            || last_feed_set.clone(),
            |tg| last_track_sets.get(tg).cloned(),
        );

        if last.as_ref() == Some(&new_set) {
            continue;
        }

        let subject = if track_guid.is_none() {
            RouteHistorySubject::Feed
        } else {
            RouteHistorySubject::Track
        };

        entries.push(RouteHistoryEntry {
            subject,
            track_guid: track_guid.clone(),
            event_id: ev.event_id,
            seq: ev.seq,
            changed_at: ev.created_at,
            old_recipients: last,
            new_recipients: new_set.clone(),
        });

        match track_guid {
            None => last_feed_set = Some(new_set),
            Some(tg) => {
                last_track_sets.insert(tg, new_set);
            }
        }
    }

    entries
}

async fn handle_get_route_history(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Path(feed_guid): Path<String>,
) -> Result<impl IntoResponse, api::ApiError> {
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;

        // ADR 0110 §6.2: the events of a feed of another group are not rows of
        // this path.
        let events = if db::feed_in_other_group(&conn, group, &feed_guid)? {
            Vec::new()
        } else {
            db::get_route_history_events_for_feed(&conn, &feed_guid)?
        };
        let mut entries = build_route_history_entries(events);
        if entries.is_empty() {
            return Err(api::ApiError {
                status: StatusCode::NOT_FOUND,
                message: "no route history for this feed".into(),
                www_authenticate: None,
            });
        }
        if entries.len() > ROUTE_HISTORY_MAX_ENTRIES {
            entries = entries.split_off(entries.len() - ROUTE_HISTORY_MAX_ENTRIES);
        }

        Ok::<_, api::ApiError>(QueryResponse {
            data: entries,
            pagination: Pagination {
                cursor: None,
                has_more: false,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    Ok(Json(result))
}

// ── GET /v1/feeds/{guid}/copies ─────────────────────────────────────────────
// ADR 0058 sections 1b, 2 and 3.

/// Builds the response row of one `feed_copies` row: the two differences,
/// `guid_origin`, `open`, and the resolution when one exists.
fn build_feed_copy_response(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
    row: db::FeedCopyRow,
) -> Result<FeedCopyResponse, api::ApiError> {
    let (differs_tracks, differs_recipients, differs_remote_items) =
        db::copy_differences(conn, feed_guid, &row)?;
    let open = db::is_open_copy(
        differs_tracks,
        differs_recipients,
        differs_remote_items,
        &row,
    );
    let current = db::copy_resolution_holds(&row);
    let resolution = row.resolution.map(|decision| FeedCopyResolutionResponse {
        decision,
        reason: row.resolution_reason.unwrap_or_default(),
        resolved_at: row.resolved_at.unwrap_or_default(),
        current,
    });

    // ADR 0058 §1d and §3: each entry with its resolved feed and the ADR
    // 0059 summary of that feed.
    let remote_items = match &row.remote_items {
        Some(items) => {
            let mut entries = Vec::with_capacity(items.len());
            for item in items {
                let resolved =
                    db::resolve_listed_feed(conn, &item.feed_guid, item.feed_url.as_deref())?
                        .feed_guid()
                        .map(str::to_string);
                let summary = named_feed_summary(conn, group, resolved.as_deref())?;
                entries.push(CopyRemoteItemResponse {
                    medium: item.medium.clone(),
                    feed_guid: item.feed_guid.clone(),
                    feed_url: web_url_or_none(item.feed_url.as_deref()),
                    item_guid: item.item_guid.clone(),
                    resolved_feed_guid: resolved,
                    remote_feed_title: summary.title,
                    remote_feed_image_url: summary.image_url,
                    remote_release_artist: summary.release_artist,
                    remote_release_artist_source: summary.release_artist_source,
                    remote_episode_count: summary.episode_count,
                });
            }
            Some(entries)
        }
        None => None,
    };

    // ADR 0058 §1e: each enclosure URL passes the web URL rule of ADR 0054
    // §4 on a read. A refused entry gives null in its position, so the
    // sequence stays equal to item_guids.
    let item_enclosure_urls = row.item_enclosure_urls.map(|urls| {
        urls.iter()
            .map(|url| web_url_or_none(url.as_deref()))
            .collect()
    });

    Ok(FeedCopyResponse {
        guid_origin: guid_origin_matches(feed_guid, &row.url),
        url: row.url,
        first_seen: row.first_seen,
        last_seen: row.last_seen,
        title: row.title,
        item_guids: row.item_guids,
        item_titles: row.item_titles,
        image_url: web_url_or_none(row.image_url.as_deref()),
        item_durations: row.item_durations,
        item_enclosure_urls,
        item_pub_dates: row.item_pub_dates,
        author: row.author,
        differs_tracks,
        differs_recipients,
        differs_remote_items,
        open,
        feed_recipients: row.feed_recipients,
        track_recipients: row.track_recipients,
        remote_items,
        resolution,
    })
}

/// The other feed of a waiting link
#[derive(Debug, Serialize, ToSchema)]
struct WaitingLinkProblem {
    feed_guid: String,
    feed_url: Option<String>,
    feed_title: String,
    feed_medium: Option<String>,
    track_guid: Option<String>,
    /// Known values: `music_to_publisher`, `publisher_to_music`, `publisher_to_playlist`. An open set.
    direction: String,
    rel: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct WarningProblem {
    text: String,
    field: Option<String>,
    target_url: Option<String>,
    track_guid: Option<String>,
    live_item_guid: Option<String>,
    /// The live item drop reason or the date fault. An open set.
    reason: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct SourceAnswerProblem {
    source_url: Option<String>,
    status: i64,
    last_seen_at: i64,
    error: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct FeedProblemResponse {
    /// The problem kind is an open set. The capabilities give the known values.
    kind: String,
    #[serde(skip)]
    row_key: String,
    feed_guid: String,
    feed_url: Option<String>,
    feed_title: String,
    seen_at: i64,
    waiting_link: Option<WaitingLinkProblem>,
    warning: Option<WarningProblem>,
    source_answer: Option<SourceAnswerProblem>,
}

#[derive(Debug)]
struct WaitingLinkRow {
    link: WaitingLinkProblem,
    seen_at: i64,
}

#[derive(Debug, Deserialize)]
struct FeedProblemsQuery {
    url: Option<String>,
    guid: Option<String>,
    host: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
}

type FeedProblemKey = (String, std::cmp::Reverse<i64>, String, String);

impl FeedProblemResponse {
    fn sort_key(&self) -> FeedProblemKey {
        (
            self.feed_guid.clone(),
            std::cmp::Reverse(self.seen_at),
            self.kind.clone(),
            self.row_key.clone(),
        )
    }
}

/// ADR 0129 §7 item 4: the number of feeds that one `host` request examines.
const HOST_FEEDS_PER_REQUEST: usize = 500;

fn problem_bad_request(message: &str) -> api::ApiError {
    api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: message.into(),
        www_authenticate: None,
    }
}

fn decode_problem_cursor(cursor: &str) -> Result<FeedProblemKey, api::ApiError> {
    let key: FeedProblemKey = serde_json::from_str(&decode_cursor(cursor)?)
        .map_err(|_err| problem_bad_request("invalid cursor format"))?;
    // An empty kind is the cursor of a host page that stopped before a feed
    // (ADR 0129 §7 item 4).
    if key.0.is_empty() {
        return Err(problem_bad_request("invalid cursor format"));
    }
    Ok(key)
}

fn load_waiting_links(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    feed_guid: &str,
) -> Result<Vec<WaitingLinkRow>, api::ApiError> {
    if !db::feed_in_group(conn, group, feed_guid)? {
        return Err(api::ApiError {
            status: StatusCode::NOT_FOUND,
            message: "feed not found".into(),
            www_authenticate: None,
        });
    }
    let target = db::get_feed(conn, feed_guid)?.ok_or_else(|| api::ApiError {
        status: StatusCode::NOT_FOUND,
        message: "feed not found".into(),
        www_authenticate: None,
    })?;
    let mut all_links = BTreeSet::new();
    let mut publisher_links = BTreeSet::new();
    for item in db::get_feed_remote_items_for_feed(conn, &target.feed_guid)? {
        let resolution = db::resolve_listed_feed(
            conn,
            &item.remote_feed_guid,
            item.remote_feed_url.as_deref(),
        )?;
        if let Some(guid) = resolution.feed_guid() {
            all_links.insert(guid.to_string());
            if item.medium.as_deref() == Some("publisher") && is_album_publisher_link(&item.source)
            {
                publisher_links.insert(guid.to_string());
            }
        }
    }
    let mut feeds = HashMap::new();
    let mut kept = BTreeSet::new();
    let mut rows = Vec::new();
    for item in db::listed_feed_candidates(conn, feed_guid, true)? {
        if item.feed_guid == feed_guid {
            continue;
        }
        if !feeds.contains_key(&item.feed_guid) {
            let feed = if db::feed_in_group(conn, group, &item.feed_guid)? {
                db::get_feed(conn, &item.feed_guid)?
            } else {
                None
            };
            feeds.insert(item.feed_guid.clone(), feed);
        }
        let Some(other) = feeds.get(&item.feed_guid).and_then(Option::as_ref) else {
            continue;
        };
        if item.track_guid.is_none()
            && item.medium.as_deref() == Some("publisher")
            && !is_album_publisher_link(&item.source)
        {
            continue;
        }
        let Some((direction, resolution, _)) = publisher_row_target(
            conn,
            group,
            other,
            &PublisherRowItem {
                medium: item.medium.as_deref(),
                remote_feed_guid: &item.remote_feed_guid,
                remote_feed_url: item.remote_feed_url.as_deref(),
                rel: item.rel.as_deref(),
                source: &item.source,
                position: item.position,
            },
        )?
        else {
            continue;
        };
        if resolution.feed_guid() != Some(feed_guid) {
            continue;
        }
        let confirmed = if direction == "music_to_publisher" {
            all_links.contains(&item.feed_guid)
        } else {
            publisher_links.contains(&item.feed_guid)
        };
        if confirmed || !kept.insert((item.feed_guid.clone(), item.track_guid.clone(), direction)) {
            continue;
        }
        rows.push(WaitingLinkRow {
            seen_at: db::remote_items_seen_at(conn, other, item.track_guid.as_deref())?,
            link: WaitingLinkProblem {
                feed_guid: other.feed_guid.clone(),
                feed_url: web_url_or_none(Some(&other.feed_url)),
                feed_title: other.title.clone(),
                feed_medium: other.raw_medium.clone(),
                track_guid: item.track_guid,
                direction: direction.into(),
                rel: item.rel,
            },
        });
    }
    Ok(rows)
}

fn load_feed_problems(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    guid: &str,
) -> Result<Vec<FeedProblemResponse>, api::ApiError> {
    let links = load_waiting_links(conn, group, guid)?;
    let feed = db::get_feed(conn, guid)?.ok_or_else(|| api::ApiError {
        status: StatusCode::NOT_FOUND,
        message: "feed not found".into(),
        www_authenticate: None,
    })?;
    let make_row = |kind: &str, seen_at| FeedProblemResponse {
        kind: kind.into(),
        row_key: String::new(),
        feed_guid: feed.feed_guid.clone(),
        feed_url: web_url_or_none(Some(&feed.feed_url)),
        feed_title: feed.title.clone(),
        seen_at,
        waiting_link: None,
        warning: None,
        source_answer: None,
    };
    let mut rows = Vec::new();
    for link in links {
        let mut row = make_row(crate::problems::KINDS[0], link.seen_at);
        row.row_key = serde_json::to_string(&(
            &link.link.feed_guid,
            &link.link.track_guid,
            &link.link.direction,
        ))
        .expect("string tuple serializes");
        row.waiting_link = Some(link.link);
        rows.push(row);
    }
    if let Some((warnings, time)) = db::newest_feed_warnings(conn, guid)? {
        for (position, text) in warnings.into_iter().enumerate() {
            if let Some(kind) = crate::problems::classify(&text) {
                let mut row = make_row(kind.kind, time);
                row.row_key =
                    serde_json::to_string(&(&text, position)).expect("warning key serializes");
                // ADR 0054 §4: the node gives no URL that is not a web URL.
                let target_url = web_url_or_none(kind.target_url.as_deref());
                let text = match &kind.target_url {
                    Some(target) if target_url.is_none() => {
                        text.replace(target.as_str(), "[not a web URL]")
                    }
                    _ => text,
                };
                row.warning = Some(WarningProblem {
                    text,
                    field: kind.field,
                    target_url,
                    track_guid: kind.track_guid,
                    live_item_guid: kind.live_item_guid,
                    reason: kind.reason,
                });
                rows.push(row);
            }
        }
    }
    if let Some(answer) = db::get_source_gone_answer(conn, guid)? {
        let mut row = make_row(
            crate::problems::KINDS[if answer.kind == "gone" { 6 } else { 7 }],
            answer.first_gone_at,
        );
        row.source_answer = Some(SourceAnswerProblem {
            source_url: web_url_or_none(Some(&answer.source_url)),
            // A refusal has no HTTP status. A row that was `gone` before
            // keeps its old status in the table.
            status: if answer.kind == "gone" {
                answer.last_status
            } else {
                0
            },
            last_seen_at: answer.last_gone_at,
            error: answer.last_error,
        });
        rows.push(row);
    }
    rows.sort_by_key(FeedProblemResponse::sort_key);
    Ok(rows)
}

async fn handle_get_feed_problems(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<FeedProblemsQuery>,
) -> Result<Response, api::ApiError> {
    if [
        params.url.is_some(),
        params.guid.is_some(),
        params.host.is_some(),
    ]
    .into_iter()
    .filter(|v| *v)
    .count()
        != 1
    {
        return Err(problem_bad_request(
            "exactly one of url, guid and host is required",
        ));
    }
    let forms = params
        .url
        .as_deref()
        .map(|url| {
            feed_url_forms(url).ok_or_else(|| {
                problem_bad_request(&format!(
                    "url must be an absolute http or https URL of at most {FEED_URL_MAX_LEN} bytes"
                ))
            })
        })
        .transpose()?;
    let after = params
        .cursor
        .as_deref()
        .map(decode_problem_cursor)
        .transpose()?;
    let limit = usize::try_from(params.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX)).unwrap_or(50);
    tokio::task::spawn_blocking(move || {
        let conn = state.db.reader().map_err(|error| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {error}"),
            www_authenticate: None,
        })?;
        let guid = if let Some(forms) = forms {
            match find_feed_by_url(&conn, group, &forms)? {
                FeedByUrlOutcome::Found(feed) => Some(feed.feed_guid),
                FeedByUrlOutcome::NotFound => {
                    return Err(api::ApiError {
                        status: StatusCode::NOT_FOUND,
                        message: "feed not found".into(),
                        www_authenticate: None,
                    });
                }
                FeedByUrlOutcome::Superseded { superseded_by } => {
                    return Ok((
                        StatusCode::NOT_FOUND,
                        Json(FeedSupersededBody {
                            error: "feed not found".into(),
                            superseded_by,
                        }),
                    )
                        .into_response());
                }
            }
        } else {
            params.guid
        };
        let mut data = Vec::new();
        let mut resume_at = None;
        if let Some(guid) = guid {
            data = load_feed_problems(&conn, group, &guid)?;
            if let Some(after) = &after {
                data.retain(|row| row.sort_key() > *after);
            }
        } else if let Some(host) = params.host {
            let host = host.trim().to_ascii_lowercase();
            let sql = format!(
                "SELECT feed_guid FROM feeds WHERE feed_host = ?1 AND feed_guid >= ?2 \
                 AND {} ORDER BY feed_guid",
                db::feed_path_condition("feeds", 3)
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let feeds = stmt.query_map(
                rusqlite::params![
                    host,
                    after.as_ref().map_or("", |key| key.0.as_str()),
                    group.name()
                ],
                |row| row.get::<_, String>(0),
            )?;
            for (examined, guid) in feeds.enumerate() {
                let guid = guid?;
                if examined == HOST_FEEDS_PER_REQUEST {
                    resume_at = Some(guid);
                    break;
                }
                let mut rows = load_feed_problems(&conn, group, &guid)?;
                if let Some(after) = &after {
                    rows.retain(|row| row.sort_key() > *after);
                }
                data.extend(rows);
                if data.len() > limit {
                    break;
                }
            }
        }
        let full = data.len() > limit;
        data.truncate(limit);
        let cursor_key = if full {
            data.last().map(FeedProblemResponse::sort_key)
        } else {
            // The request stopped at its feed limit. This key is before each
            // row of the next feed, so the next page starts with that feed.
            resume_at.map(|guid| {
                (
                    guid,
                    std::cmp::Reverse(i64::MAX),
                    String::new(),
                    String::new(),
                )
            })
        };
        let has_more = cursor_key.is_some();
        let cursor = cursor_key.map(|key| {
            encode_cursor(&serde_json::to_string(&key).expect("cursor tuple serializes"))
        });
        Ok(Json(QueryResponse {
            data,
            pagination: Pagination { cursor, has_more },
            meta: meta(&state),
        })
        .into_response())
    })
    .await
    .map_err(|error| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {error}"),
        www_authenticate: None,
    })?
}

async fn handle_get_feed_copies(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Path(feed_guid): Path<String>,
) -> Result<impl IntoResponse, api::ApiError> {
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;

        if !db::feed_in_group(&conn, group, &feed_guid)? {
            return Err(api::ApiError {
                status: StatusCode::NOT_FOUND,
                message: "feed not found".into(),
                www_authenticate: None,
            });
        }

        let rows = db::list_feed_copies(&conn, &feed_guid)?;
        let mut data = Vec::with_capacity(rows.len());
        for row in rows {
            data.push(build_feed_copy_response(&conn, group, &feed_guid, row)?);
        }
        let copies_over_limit = db::get_copy_overflow(&conn, &feed_guid)?;

        Ok::<_, api::ApiError>(FeedCopiesResponse {
            data,
            pagination: Pagination {
                cursor: None,
                has_more: false,
            },
            meta: meta(&state2),
            copies_over_limit,
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    Ok(Json(result))
}

// ── GET /v1/copies ──────────────────────────────────────────────────────────
// ADR 0058 Section 3.

/// The `(sort_key, feed_guid)` ordering of a [`CopyRecordResponse`]: newest
/// `newest_first_seen` first, with a null `newest_first_seen` (an
/// overflow-only record) sorted as `-1`, the same sentinel
/// `handle_get_recent_feeds` uses for a feed with no dated item.
fn copy_record_sort_key(record: &CopyRecordResponse) -> (i64, &str) {
    (
        record.newest_first_seen.unwrap_or(-1),
        record.feed_guid.as_str(),
    )
}

/// Decodes a cursor of `GET /v1/copies` into its sort key.
fn decode_copy_cursor(cursor: &str) -> Result<(i64, String), api::ApiError> {
    let decoded = decode_cursor(cursor)?;
    let Some((ts, guid)) = decoded.split_once('\0') else {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "invalid cursor format".into(),
            www_authenticate: None,
        });
    };
    let ts: i64 = ts.parse().map_err(|_err| api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: "invalid cursor timestamp".into(),
        www_authenticate: None,
    })?;
    Ok((ts, guid.to_string()))
}

async fn handle_list_copy_records(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<ListQuery>,
) -> Result<impl IntoResponse, api::ApiError> {
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let limit = params.capped_limit().min(SEARCH_LIMIT_MAX);
        let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
        let cursor = params
            .cursor
            .as_deref()
            .map(decode_copy_cursor)
            .transpose()?;

        // The comparison of `open_copy_summary` is the costly step, so the
        // loop stops when no later feed can come into the page. Each feed
        // comes in descending order of the newest `first_seen` of all its
        // rows. That value is the upper limit of its sort key, so when
        // `limit + 1` records already sort above the limit of a feed, the
        // page and `has_more` are complete.
        let wanted = limit_usize.saturating_add(1);
        let mut records: Vec<CopyRecordResponse> = Vec::new();
        for (feed_guid, newest_row_seen) in db::list_feed_copy_guids_by_newest(&conn)? {
            if records.len() >= wanted
                && copy_record_sort_key(&records[wanted - 1])
                    > (newest_row_seen, feed_guid.as_str())
            {
                break;
            }
            let Some(feed) = db::get_feed_by_guid(&conn, &feed_guid)? else {
                continue;
            };
            // ADR 0110 §6.2: a record of a feed of another group is not a row
            // of this path.
            if !db::feed_in_group(&conn, group, &feed_guid)? {
                continue;
            }
            let copies_over_limit = db::get_copy_overflow(&conn, &feed_guid)?;
            let (copy_count, newest_first_seen) = db::open_copy_summary(&conn, &feed_guid)?;
            if copy_count == 0 && copies_over_limit == 0 {
                continue;
            }
            let record = CopyRecordResponse {
                feed_guid,
                feed_url: feed.feed_url,
                title: feed.title,
                feed_image_url: web_url_or_none(feed.image_url.as_deref()),
                copy_count,
                copies_over_limit,
                newest_first_seen,
            };
            if let Some((cursor_ts, cursor_guid)) = &cursor
                && copy_record_sort_key(&record) >= (*cursor_ts, cursor_guid.as_str())
            {
                continue;
            }
            records.push(record);
            records.sort_by(|a, b| copy_record_sort_key(b).cmp(&copy_record_sort_key(a)));
        }

        let has_more = records.len() > limit_usize;
        records.truncate(limit_usize);
        let page = records;

        let next_cursor = if has_more {
            page.last().map(|r| {
                let (sort_ts, sort_guid) = copy_record_sort_key(r);
                encode_cursor(&format!("{sort_ts}\0{sort_guid}"))
            })
        } else {
            None
        };

        Ok::<_, api::ApiError>(QueryResponse {
            data: page,
            pagination: Pagination {
                cursor: next_cursor,
                has_more,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    Ok(Json(result))
}

// ── GET /v1/guid-changes ─────────────────────────────────────────────────────
// ADR 0106 §4.

async fn handle_list_guid_changes(
    State(state): State<Arc<api::AppState>>,
    Extension(_group): Extension<MediumGroup>,
    Query(_params): Query<ListQuery>,
) -> Result<impl IntoResponse, api::ApiError> {
    Ok(Json(QueryResponse {
        data: Vec::<GuidChangeResponse>::new(),
        pagination: Pagination {
            cursor: None,
            has_more: false,
        },
        meta: meta(&state),
    }))
}

// ── GET /v1/live-items ──────────────────────────────────────────────────────
// ADR 0064 section 6.

/// Query parameters for `GET /v1/live-items` (ADR 0064 section 6).
///
/// `view` picks the view: `now`, the default, `upcoming` or `all`. The raw
/// filters `status`, `live_value`, `ends_after` and `starts_after` apply only
/// with `view=all`. The fields are public so a test can build one directly
/// and call [`list_live_items`] with a fixed clock.
#[derive(Debug, Default, Deserialize)]
pub struct LiveItemsQuery {
    pub view: Option<String>,
    pub status: Option<String>,
    pub live_value: Option<String>,
    pub ends_after: Option<i64>,
    pub starts_after: Option<i64>,
    pub cursor: Option<String>,
    pub limit: Option<i64>,
}

impl LiveItemsQuery {
    fn capped_limit(&self) -> i64 {
        self.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX)
    }
}

/// The view of `GET /v1/live-items` (ADR 0064 section 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LiveItemView {
    Now,
    Upcoming,
    All,
}

/// The checked query of `GET /v1/live-items`.
#[derive(Debug)]
struct LiveItemFilters<'a> {
    view: LiveItemView,
    status: Option<&'a str>,
    live_value: Option<&'a str>,
    ends_after: Option<i64>,
    starts_after: Option<i64>,
}

fn invalid_live_items_query(message: impl Into<String>) -> api::ApiError {
    api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: message.into(),
        www_authenticate: None,
    }
}

/// Checks `params` against ADR 0064 section 6: a known `view`, a known raw
/// filter value, and a raw filter only with `view=all`.
fn validate_live_items_query(
    params: &LiveItemsQuery,
) -> Result<LiveItemFilters<'_>, api::ApiError> {
    let view = match params.view.as_deref().unwrap_or("now") {
        "now" => LiveItemView::Now,
        "upcoming" => LiveItemView::Upcoming,
        "all" => LiveItemView::All,
        other => return Err(invalid_live_items_query(format!("unknown view: {other}"))),
    };

    let has_raw_filter = params.status.is_some()
        || params.live_value.is_some()
        || params.ends_after.is_some()
        || params.starts_after.is_some();
    if has_raw_filter && view != LiveItemView::All {
        return Err(invalid_live_items_query(
            "status, live_value, ends_after and starts_after apply only with view=all",
        ));
    }

    if let Some(status) = params.status.as_deref()
        && !matches!(status, "pending" | "live" | "ended")
    {
        return Err(invalid_live_items_query(format!(
            "unknown status: {status}"
        )));
    }
    if let Some(live_value) = params.live_value.as_deref()
        && !matches!(live_value, "set" | "none")
    {
        return Err(invalid_live_items_query(format!(
            "unknown live_value: {live_value}"
        )));
    }

    Ok(LiveItemFilters {
        view,
        status: params.status.as_deref(),
        live_value: params.live_value.as_deref(),
        ends_after: params.ends_after,
        starts_after: params.starts_after,
    })
}

/// `true` when `event` matches the `all`-view raw filters (ADR 0064 section
/// 6). A filter that is `None` matches every row.
fn matches_raw_filters(
    event: &LiveEvent,
    status: Option<&str>,
    live_value: Option<&str>,
    ends_after: Option<i64>,
    starts_after: Option<i64>,
) -> bool {
    let status_ok = status.is_none_or(|want| event.status.eq_ignore_ascii_case(want));
    let live_value_ok = live_value.is_none_or(|want| {
        let has_link = event
            .live_value_uri
            .as_deref()
            .is_some_and(|uri| !uri.is_empty());
        has_link == (want == "set")
    });
    let ends_after_ok =
        ends_after.is_none_or(|after| event.scheduled_end.is_some_and(|end| end > after));
    let starts_after_ok =
        starts_after.is_none_or(|after| event.scheduled_start.is_some_and(|start| start > after));
    status_ok && live_value_ok && ends_after_ok && starts_after_ok
}

/// `true` when `event` belongs in `filters.view` at `now` (ADR 0064 section
/// 6). `now` and `upcoming` call the pure view rules of `src/live.rs`; `all`
/// applies the raw filters instead.
fn live_event_matches(
    event: &LiveEvent,
    filters: &LiveItemFilters<'_>,
    now: i64,
    hosts: &[String],
) -> bool {
    match filters.view {
        LiveItemView::Now => {
            let confirming = live::row_has_confirming_relay(event, hosts);
            live::in_now_view(event, now, confirming)
        }
        LiveItemView::Upcoming => live::in_upcoming_view(event, now),
        LiveItemView::All => matches_raw_filters(
            event,
            filters.status,
            filters.live_value,
            filters.ends_after,
            filters.starts_after,
        ),
    }
}

/// One row of `GET /v1/live-items`: the same shape as a `live_items` row of
/// `GET /v1/feeds/{guid}`, plus `feed_guid` (ADR 0064 section 6).
#[derive(Debug, Serialize, ToSchema)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a named ADR 0064 fact of the row (confirming_relay, in_now_view, in_upcoming_view, link_scheme_added), not a state machine"
)]
pub struct LiveItemListResponse {
    /// The effective explicit flag (ADR 0135).
    explicit: bool,
    feed_guid: String,
    /// The title of the indexed feed that `feed_guid` names. Null when the
    /// node holds no such feed (ADR 0059 section 6).
    feed_title: Option<String>,
    /// The channel image of the indexed feed that `feed_guid` names. Null when
    /// the node holds no such feed or the image is not a web URL (ADR 0059
    /// section 6).
    feed_image_url: Option<String>,
    live_item_guid: String,
    title: String,
    status: String,
    content_link: Option<String>,
    scheduled_start: Option<i64>,
    scheduled_end: Option<i64>,
    live_value_uri: Option<String>,
    live_value_protocol: Option<String>,
    /// Kept values in feed sequence (ADR 0125 section 4). The client selects the protocol.
    live_values: Vec<LiveValueResponse>,
    confirming_relay: bool,
    /// `true` when the `now` view gives this row at the time of the read
    /// (ADR 0064 section 6). Computed with `live::in_now_view`.
    in_now_view: bool,
    /// `true` when the `upcoming` view gives this row at the time of the
    /// read (ADR 0064 section 6). Computed with `live::in_upcoming_view`.
    in_upcoming_view: bool,
    /// The RSS `<link>` of the live item (ADR 0064 section 6, ADR 0064 task
    /// 006). The same rule as `LiveItemResponse.link`.
    link: Option<String>,
    /// `true` only when the node added the `https` scheme to `link` (ADR
    /// 0054 section 4a).
    link_scheme_added: bool,
    /// The stream of the live item. The same rule as
    /// `LiveItemResponse.enclosure_url` (ADR 0120 section 1).
    enclosure_url: Option<String>,
    /// The same rule as `LiveItemResponse.enclosure_type` (ADR 0120
    /// section 1).
    enclosure_type: Option<String>,
    /// The same rule as `LiveItemResponse.alternate_enclosures` (ADR 0120
    /// section 2).
    alternate_enclosures: Vec<LiveItemAlternateEnclosureResponse>,
}

/// Builds one row of `GET /v1/live-items` from a stored [`LiveEvent`].
///
/// Reuses [`live_item_response`], the row builder of the single-feed read,
/// and adds `feed_guid` (ADR 0064 section 6). `now` is the `now` the list
/// route already uses for the view, so the flags and the view agree in one
/// read. Reads `link` with one query, through
/// [`live_item_link_for_feed_item`] (ADR 0064 task 006), and the stream
/// fields with one query (ADR 0120).
fn live_item_list_response(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    event: &LiveEvent,
    hosts: &[String],
    now: i64,
) -> Result<LiveItemListResponse, api::ApiError> {
    let link = live_item_link_for_feed_item(conn, &event.feed_guid, &event.live_item_guid)?;
    let enclosures = db::get_source_item_enclosures_for_feed_entity(
        conn,
        &event.feed_guid,
        "live_item",
        &event.live_item_guid,
    )?;
    let feed = named_feed_summary(conn, group, Some(&event.feed_guid))?;
    let row = live_item_response(
        event,
        hosts,
        now,
        link.as_deref(),
        &enclosures,
        feed.explicit.unwrap_or(false),
    );
    Ok(LiveItemListResponse {
        explicit: row.explicit,
        feed_guid: event.feed_guid.clone(),
        feed_title: feed.title,
        feed_image_url: feed.image_url,
        live_item_guid: row.live_item_guid,
        title: row.title,
        status: row.status,
        content_link: row.content_link,
        scheduled_start: row.scheduled_start,
        scheduled_end: row.scheduled_end,
        live_value_uri: row.live_value_uri,
        live_value_protocol: row.live_value_protocol,
        live_values: row.live_values,
        confirming_relay: row.confirming_relay,
        in_now_view: row.in_now_view,
        in_upcoming_view: row.in_upcoming_view,
        link: row.link,
        link_scheme_added: row.link_scheme_added,
        enclosure_url: row.enclosure_url,
        enclosure_type: row.enclosure_type,
        alternate_enclosures: row.alternate_enclosures,
    })
}

/// The page [`list_live_items`] gives.
///
/// Kept apart from [`QueryResponse`], which needs an `AppState` for its
/// `meta`. The handler puts `data`, `next_cursor` and `has_more` in the
/// envelope; a test that calls [`list_live_items`] directly reads them here.
#[derive(Debug)]
pub struct LiveItemsPage {
    pub data: Vec<LiveItemListResponse>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Builds one page of `GET /v1/live-items` (ADR 0064 section 6).
///
/// Reads every live-event row of a public feed after `params.cursor`
/// (`db::get_live_events_after_cursor_filtered`), applies `params.view` at `now` —
/// and, with `view=all`, the raw filters — then takes up to `params`'s
/// `limit` matching rows. The next cursor names the last matching row of
/// this page, so the next call skips no matching row and repeats none.
///
/// The handler reads the clock one time and passes it as `now`, and passes
/// `live::confirming_relay_hosts()` as `hosts`. A test calls this function
/// directly with a fixed `now`, with no HTTP round trip and no `AppState`.
///
/// # Errors
///
/// Gives `400` for an unknown `view`, an unknown raw filter value, a raw
/// filter with a `view` other than `all`, or a malformed `cursor`. Gives a
/// database error as `500`.
pub fn list_live_items(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    params: &LiveItemsQuery,
    now: i64,
    hosts: &[String],
) -> Result<LiveItemsPage, api::ApiError> {
    list_live_items_filtered(conn, group, params, now, hosts, None)
}

// ADR 0126 items 57 and 60: SQL filters apply in each live view.
fn list_live_items_filtered(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    params: &LiveItemsQuery,
    now: i64,
    hosts: &[String],
    shared_filters: Option<&crate::search::SearchFilters>,
) -> Result<LiveItemsPage, api::ApiError> {
    let filters = validate_live_items_query(params)?;
    let limit = params.capped_limit();
    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);

    let cursor_pair = match params.cursor.as_deref() {
        Some(cursor_str) => {
            let decoded = decode_cursor(cursor_str)?;
            let parts: Vec<&str> = decoded.splitn(2, '\0').collect();
            if parts.len() != 2 {
                return Err(invalid_live_items_query("invalid cursor format"));
            }
            Some((parts[0].to_string(), parts[1].to_string()))
        }
        None => None,
    };

    let events = db::get_live_events_after_cursor_filtered(
        conn,
        group,
        cursor_pair
            .as_ref()
            .map(|(feed_guid, live_item_guid)| (feed_guid.as_str(), live_item_guid.as_str())),
        shared_filters,
    )?;

    let matching_events: Vec<&LiveEvent> = events
        .iter()
        .filter(|event| live_event_matches(event, &filters, now, hosts))
        .collect();

    let has_more = matching_events.len() > limit_usize;
    let page: Vec<&LiveEvent> = matching_events.into_iter().take(limit_usize).collect();
    let next_cursor = if has_more {
        page.last()
            .map(|event| encode_cursor(&format!("{}\0{}", event.feed_guid, event.live_item_guid)))
    } else {
        None
    };
    let data = page
        .iter()
        .map(|event| live_item_list_response(conn, group, event, hosts, now))
        .collect::<Result<_, _>>()?;

    Ok(LiveItemsPage {
        data,
        next_cursor,
        has_more,
    })
}

async fn handle_list_live_items(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<LiveItemsQuery>,
    RawQuery(raw): RawQuery,
) -> Result<Response, api::ApiError> {
    let shared_filters = match parse_list_filters(raw.as_deref(), &["feed"]) {
        Ok(filters) => filters,
        Err(response) => return Ok(*response),
    };
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        // ADR 0064 section 6: the handler reads the clock one time, and
        // list_live_items passes it to the pure view rules of src/live.rs.
        let now = db::unix_now();
        let hosts = live::confirming_relay_hosts().to_vec();
        let page =
            list_live_items_filtered(&conn, group, &params, now, &hosts, shared_filters.as_ref())?;

        Ok::<_, api::ApiError>(QueryResponse {
            data: page.data,
            pagination: Pagination {
                cursor: page.next_cursor,
                has_more: page.has_more,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    Ok(Json(result).into_response())
}

// ── GET /v1/feeds/recent ────────────────────────────────────────────────────

#[allow(
    clippy::too_many_lines,
    reason = "single paginated-list flow with two SQL branches"
)]
/// ADR 0068 §4: the most rows that one filtered list request examines.
pub const LINK_FACT_FILTER_SCAN_MAX: usize = 1_000;

/// The rows that one batch of a filtered list request reads.
const LINK_FACT_FILTER_BATCH: i64 = 200;

/// The position after which `GET /v1/feeds/recent` continues: the sort key
/// `COALESCE(newest_item_at, -1)` and the feed GUID of a row.
type RecentCursor = (i64, String);

/// The two filters of ADR 0068 §4.
struct LinkFactFilter {
    stated_rel: Option<String>,
    no_two_way_links: bool,
}

impl LinkFactFilter {
    /// Gives the filter of `params`, or `None` when the request names no
    /// filter. A filter needs `medium=publisher` (ADR 0068 §4).
    fn from_params(params: &ListQuery, medium: &str) -> Result<Option<Self>, api::ApiError> {
        if params.stated_rel.is_none() && params.two_way_links.is_none() {
            return Ok(None);
        }
        let bad_request = |message: &str| api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
            www_authenticate: None,
        };
        if medium != "publisher" {
            return Err(bad_request(
                "stated_rel and two_way_links need medium=publisher (ADR 0068 section 4)",
            ));
        }
        if params.stated_rel.as_deref().is_some_and(str::is_empty) {
            return Err(bad_request("stated_rel must not be empty"));
        }
        let no_two_way_links = match params.two_way_links.as_deref() {
            None => false,
            Some("none") => true,
            Some(_) => return Err(bad_request("two_way_links accepts only none")),
        };
        // ADR 0068 §5: the value is one role token, normalized as a
        // `rel` token is.
        let stated_rel = match params.stated_rel.as_deref().map(rel_tokens) {
            None => None,
            Some(tokens) if tokens.len() == 1 => tokens.into_iter().next(),
            Some(_) => return Err(bad_request("stated_rel must be one role token")),
        };
        Ok(Some(Self {
            stated_rel,
            no_two_way_links,
        }))
    }

    /// ADR 0091 §1: the same test for a row of `GET /v1/artist-names`. A
    /// `name` row has no link facts, so a filter never keeps it.
    fn keeps_row(&self, row: &ArtistNameRow) -> bool {
        row.kind == "publisher"
            && self.stated_rel.as_ref().is_none_or(|rel| {
                row.stated_rels
                    .as_ref()
                    .is_some_and(|stated| stated.iter().any(|s| s == rel))
            })
            && (!self.no_two_way_links || row.two_way_link_count == Some(0))
    }

    fn keeps(&self, facts: &LinkFacts) -> bool {
        self.stated_rel
            .as_ref()
            .is_none_or(|rel| facts.stated_rels.iter().any(|stated| stated == rel))
            && (!self.no_two_way_links || facts.two_way_link_count == 0)
    }
}

/// What a list read needs from its request: the group of the path and the
/// `medium` parameter (ADR 0110 §6.2 and §6.4). The value of `medium` is
/// lower case. `all` is every medium of the group.
#[derive(Clone, Copy)]
struct ListScope<'a> {
    group: MediumGroup,
    medium: &'a str,
    // ADR 0126 item 56: SQL reads the shared filter before the page.
    filters: Option<&'a crate::search::SearchFilters>,
}

/// The path prefix of a group in an `href` (ADR 0110 §6.1). The music group
/// keeps the path `/v1` of today. Another group has `/{group}/v1`.
#[must_use]
pub fn group_path_prefix(group: MediumGroup) -> String {
    if group == MediumGroup::Music {
        "/v1".to_owned()
    } else {
        group_path_prefix_named(group)
    }
}

/// The prefix `/{group}/v1` of a group, with the name of the group in it.
fn group_path_prefix_named(group: MediumGroup) -> String {
    format!("/{}/v1", group.name())
}

/// The `href` of a track on the path of its group.
fn group_track_href(group: MediumGroup, feed_guid: &str, track_guid: &str) -> String {
    format!(
        "{}/feeds/{feed_guid}/tracks/{track_guid}",
        group_path_prefix(group)
    )
}

/// The default `medium` of a group, in lower case (the form of the
/// `medium` parameter after it is lowered).
fn default_medium_of(group: MediumGroup) -> String {
    group.default_medium().to_lowercase()
}

/// ADR 0076 §2: the `400` that `GET /v1/feeds/by-name` and `GET
/// /v1/feeds/recent` give when `named_feed_guid` conflicts with `medium` or
/// with `artist_key`. Each message names the conflict. Gives `Ok(())` when
/// `params` carries no `named_feed_guid`, or no conflict.
fn check_named_feed_guid(params: &ListQuery, scope: ListScope<'_>) -> Result<(), api::ApiError> {
    if params.named_feed_guid.is_none() {
        return Ok(());
    }
    if scope.medium != default_medium_of(scope.group) {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "named_feed_guid needs medium={} (ADR 0076 section 2)",
                scope.group.default_medium()
            ),
            www_authenticate: None,
        });
    }
    if params.artist_key.is_some() {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "named_feed_guid conflicts with artist_key (ADR 0076 section 2)".into(),
            www_authenticate: None,
        });
    }
    Ok(())
}

/// The `only_guids` JSON array for `artist_key` (ADR 0071 §4 and ADR 0089
/// §1): the releases that the `name` row with that key counts. The set comes
/// from the copy in memory that gives `release_count`, so the count and the
/// list agree. `artist_key` needs `medium=music`.
fn artist_key_only_guids(
    state: &api::AppState,
    conn: &rusqlite::Connection,
    key: &str,
    scope: ListScope<'_>,
) -> Result<String, api::ApiError> {
    if scope.medium != default_medium_of(scope.group) {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("artist_key needs medium={}", scope.group.default_medium()),
            www_authenticate: None,
        });
    }
    let list = state.list_copies.artist_names.get(conn, scope.group)?;
    let guids = list.name_releases.get(key).cloned().unwrap_or_default();
    serde_json::to_string(&guids).map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("artist_key set encoding error: {e}"),
        www_authenticate: None,
    })
}

/// The `only_guids` JSON array for `named_feed_guid` (ADR 0076 §2): the
/// feeds with a `named_feeds` entry for that GUID. [`by_name_feed_rows`] and
/// [`recent_feed_rows`] take this same encoded form for `artist_key`.
fn named_feed_guid_only_guids(
    conn: &rusqlite::Connection,
    named_feed_guid: &str,
) -> Result<String, api::ApiError> {
    let guids = db::get_feeds_naming_feed(conn, named_feed_guid)?;
    serde_json::to_string(&guids).map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("named feed guid set encoding error: {e}"),
        www_authenticate: None,
    })
}

/// Decodes a cursor of `GET /v1/feeds/recent`.
fn parse_recent_cursor(cursor: &str, reverse: bool) -> Result<RecentCursor, api::ApiError> {
    let decoded = decode_cursor_for(cursor, reverse)?;
    let parts: Vec<&str> = decoded.splitn(2, '\0').collect();
    if parts.len() != 2 {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "invalid cursor format".into(),
            www_authenticate: None,
        });
    }
    // ADR 0047 task 002: this value is the sort key
    // `COALESCE(newest_item_at, -1)` of the last row of the page
    // before, not always a real timestamp. `-1` marks a feed with no
    // dated item. A cursor made before this change always carries a
    // real timestamp here, and that value still orders the same way.
    let cursor_ts: i64 = parts[0].parse().map_err(|_err| api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: "invalid cursor timestamp".into(),
        www_authenticate: None,
    })?;
    Ok((cursor_ts, parts[1].to_string()))
}

/// Reads at most `count` rows of `GET /v1/feeds/recent` after `after`, in
/// the sequence of the route.
///
/// ADR 0084 §6: with `reverse`, the dated rows come oldest first, then the
/// rows with no `newest_item_at`. Those rows come last in each direction.
/// The tie key `feed_guid` follows the direction.
///
/// `only_guids` is null, or a JSON array of the feed GUIDs to keep (ADR 0076
/// §2, the same condition [`by_name_feed_rows`] has for ADR 0071 §4).
fn recent_feed_rows(
    conn: &rusqlite::Connection,
    scope: ListScope<'_>,
    after: Option<RecentCursor>,
    only_guids: Option<&str>,
    count: i64,
    reverse: bool,
) -> Result<Vec<FeedRow>, api::ApiError> {
    let (cursor_ts, cursor_guid) = after.map_or((None, None), |(ts, guid)| (Some(ts), Some(guid)));
    // The cursor holds `COALESCE(newest_item_at, -1)`, so `-1` is a row with
    // no date. In the reversed direction that row sorts after each dated row.
    let (after_clause, order_clause) = if reverse {
        (
            "(newest_item_at IS NULL, COALESCE(newest_item_at, -1), feed_guid) \
             > (?2 = -1, ?2, ?3)",
            "newest_item_at IS NULL ASC, COALESCE(newest_item_at, -1) ASC, feed_guid ASC",
        )
    } else {
        (
            "(COALESCE(newest_item_at, -1), feed_guid) < (?2, ?3)",
            "COALESCE(newest_item_at, -1) DESC, feed_guid DESC",
        )
    };
    // ADR 0126 items 56 and 57: SQL filters precede the page and the scan.
    let mut values: Vec<rusqlite::types::Value> = vec![
        scope.medium.to_owned().into(),
        cursor_ts.into(),
        cursor_guid.into(),
        count.into(),
        only_guids.map(str::to_owned).into(),
        scope.group.name().to_owned().into(),
    ];
    let (join, conditions) = scope.filters.map_or_else(
        || (String::new(), "1".to_owned()),
        |filters| {
            crate::search::list_filter_conditions(
                filters,
                if scope.medium == "publisher" {
                    "publisher"
                } else {
                    "feed"
                },
                scope.group,
                &mut values,
            )
        },
    );
    let mut stmt = conn.prepare(&format!(
        "SELECT {FEED_ROW_COLUMNS}, {explicit} \
         FROM feeds f {join} \
         WHERE (?1 = 'all' OR lower(raw_medium) = ?1) \
           AND {in_group} AND ({conditions}) \
           AND (?2 IS NULL OR {after_clause}) \
           AND (?5 IS NULL OR feed_guid IN (SELECT value FROM json_each(?5))) \
         ORDER BY {order_clause} \
         LIMIT ?4",
        in_group = db::feed_path_condition("f", 6),
        explicit = db::feed_explicit_sql("f")
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values), feed_row_from_sql)?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// ADR 0068 §4: reads the rows after `after` in batches, and keeps the rows
/// whose link facts `filter` keeps. Stops after `limit + 1` kept rows, at
/// the end of the list, or after [`LINK_FACT_FILTER_SCAN_MAX`] examined
/// rows. Gives the kept rows (at most `limit`), `has_more`, and the position
/// for the next cursor.
///
/// `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` both use this loop
/// (ADR 0085 §2), so the scan limit is the same for the two routes. `read`
/// gives the next batch after a position, and gets `None` for the first
/// batch. `feed_of` and `position_of` read the feed row and the cursor
/// position of an item.
fn filtered_scan<T, C: Clone>(
    link_facts_of: impl Fn(&str) -> Result<LinkFacts, api::ApiError>,
    mut after: Option<C>,
    limit: i64,
    filter: &LinkFactFilter,
    read: impl Fn(Option<C>, i64) -> Result<Vec<T>, api::ApiError>,
    feed_of: impl Fn(&T) -> &FeedRow,
    position_of: impl Fn(&T) -> C,
) -> Result<(Vec<T>, bool, Option<C>), api::ApiError> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut kept: Vec<T> = Vec::new();
    let mut examined = 0_usize;
    loop {
        let batch = read(after.clone(), LINK_FACT_FILTER_BATCH)?;
        let at_end = batch.len() < usize::try_from(LINK_FACT_FILTER_BATCH).unwrap_or(usize::MAX);
        for item in batch {
            examined += 1;
            after = Some(position_of(&item));
            let facts = link_facts_of(&feed_of(&item).feed_guid)?;
            if filter.keeps(&facts) {
                kept.push(item);
                if kept.len() > limit {
                    kept.truncate(limit);
                    let next = kept.last().map(&position_of);
                    return Ok((kept, true, next));
                }
            }
            if examined >= LINK_FACT_FILTER_SCAN_MAX {
                // The limit of examined rows: continue after the last
                // examined row. When it was the last row of the list, the
                // next request gives an empty page with `has_more` false.
                return Ok((kept, true, after));
            }
        }
        if at_end {
            return Ok((kept, false, None));
        }
    }
}

/// ADR 0068 §4: the filtered read of `GET /v1/feeds/recent`.
fn filtered_recent_rows(
    conn: &rusqlite::Connection,
    scope: ListScope<'_>,
    after: Option<RecentCursor>,
    limit: i64,
    filter: &LinkFactFilter,
    reverse: bool,
) -> Result<(Vec<FeedRow>, bool, Option<RecentCursor>), api::ApiError> {
    filtered_scan(
        |guid| Ok(link_facts(&load_publisher(conn, scope.group, guid)?)),
        after,
        limit,
        filter,
        // ADR 0076 §2: `named_feed_guid` needs the default medium, and this
        // filter needs `medium=publisher` (ADR 0068 §4), so the two never
        // apply at the same time. `only_guids` is always null here.
        |after, count| recent_feed_rows(conn, scope, after, None, count, reverse),
        |row| row,
        |row| (row.newest_item_at.unwrap_or(-1), row.feed_guid.clone()),
    )
}

/// The position after which `GET /v1/feeds/by-name` continues: the
/// `title_sort` and the feed GUID of a row.
type ByNameCursor = (String, String);

/// The kept rows, `has_more` and the next position of a filtered name list.
type ByNameScan = (Vec<(FeedRow, String)>, bool, Option<ByNameCursor>);

/// ADR 0085 §1 and §2: the filtered read of `GET /v1/feeds/by-name`. `from_floor`
/// applies to the first batch only. A later batch starts after the last row
/// examined, so it ignores `from_floor`.
fn filtered_by_name_rows(
    conn: &rusqlite::Connection,
    scope: ListScope<'_>,
    after: Option<ByNameCursor>,
    from_floor: Option<&str>,
    limit: i64,
    filter: &LinkFactFilter,
    reverse: bool,
) -> Result<ByNameScan, api::ApiError> {
    filtered_scan(
        |guid| Ok(link_facts(&load_publisher(conn, scope.group, guid)?)),
        after,
        limit,
        filter,
        // ADR 0071 §4 and ADR 0076 §2: `artist_key` and `named_feed_guid`
        // need the default medium, so `only_guids` is always null here.
        |after, count| {
            let floor = if after.is_none() { from_floor } else { None };
            by_name_feed_rows(conn, scope, after, floor, None, count, reverse)
        },
        |(row, _sort)| row,
        |(row, sort)| (sort.clone(), row.feed_guid.clone()),
    )
}

/// Builds the `FeedResponse` of one row of `GET /v1/feeds/recent` or
/// `GET /v1/feeds/by-name`.
///
/// `include_link_facts` gives the link facts of a publisher row (ADR 0068
/// §1), the same as the caller passes for the `include=link_facts` of
/// either route. `include_named_feeds` gives the named feeds of a
/// music row (ADR 0071 §3). `sort_name` is always `None`; `handle_get_feeds_by_name`
/// sets it on the row this function gives back (ADR 0070 §2, task 001).
fn feed_list_row_to_response(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    r: FeedRow,
    include_link_facts: bool,
    include_named_feeds: bool,
) -> Result<FeedResponse, api::ApiError> {
    let (publisher_feed_guid, publisher_feed_title) =
        PublisherFeedName::into_fields(resolve_publisher_feed(conn, &r.feed_guid)?);
    let (copy_count, _newest_open_copy_first_seen) = db::open_copy_summary(conn, &r.feed_guid)?;
    let pending_guid_change = None;
    // ADR 0068 §1: the link facts of a publisher row, only on request.
    // ADR 0071 §3: the named feeds of a music row, only on request.
    let named_feeds = if include_named_feeds && medium::is_music(r.raw_medium.as_deref()) {
        Some(NamedFeedEntry::from_rows(load_publisher(
            conn,
            group,
            &r.feed_guid,
        )?))
    } else {
        None
    };
    let facts = if include_link_facts && medium::is_publisher(r.raw_medium.as_deref()) {
        Some(link_facts(&load_publisher(conn, group, &r.feed_guid)?))
    } else {
        None
    };
    let (
        two_way_link_count,
        one_way_link_count,
        cover_image_urls,
        two_way_playlist_link_count,
        stated_rels,
        agreed_roles,
        listed_confirmed,
        first_named_count,
        release_track_counts,
    ) = facts.map_or(
        (None, None, None, None, None, None, None, None, None),
        |facts| {
            (
                Some(facts.two_way_link_count),
                Some(facts.one_way_link_count),
                Some(facts.cover_image_urls),
                Some(facts.two_way_playlist_link_count),
                Some(facts.stated_rels),
                Some(facts.agreed_roles),
                Some(facts.confirmed_release_artists),
                Some(facts.first_named_count),
                Some(facts.release_track_counts),
            )
        },
    );
    let (confirmed_publisher, unconfirmed_publisher) =
        playlist_publishers_for_feed(conn, group, &r.feed_guid, r.raw_medium.as_deref())?;
    Ok(FeedResponse {
        credit_links: None,
        feed_guid: r.feed_guid,
        feed_url: r.feed_url,
        title: r.title,
        raw_medium: r.raw_medium,
        release_artist: r.release_artist,
        release_artist_source: r.release_artist_source,
        release_artist_sort: r.release_artist_sort,
        release_date: r.release_date,
        last_build_date: r.last_build_date,
        release_kind: r.release_kind,
        description: r.description,
        // ADR 0054 §4: a feed image from RSS reaches the client only
        // when it is a web URL.
        image_url: web_url_or_none(r.image_url.as_deref()),
        publisher_text: r.publisher_text,
        publisher_feed_title,
        publisher_feed_guid,
        // ADR 0049 §7 and ADR 0061 §1 scope the artist aggregates to
        // a single feed read. ADR 0068 §1 gives only the confirmed
        // list, with `include=link_facts`.
        distinct_release_artist_count: None,
        distinct_release_artists: None,
        confirmed_release_artist_count: None,
        confirmed_release_artists: listed_confirmed,
        unconfirmed_release_artist_count: None,
        unconfirmed_release_artists: None,
        two_way_link_count,
        one_way_link_count,
        cover_image_urls,
        two_way_playlist_link_count,
        confirmed_publisher,
        unconfirmed_publisher,
        stated_rels,
        agreed_roles,
        first_named_count,
        release_track_counts,
        language: r.language,
        explicit: r.explicit,
        declared_explicit: r.explicit_int != 0,
        episode_count: r.episode_count,
        newest_item_at: r.newest_item_at,
        oldest_item_at: r.oldest_item_at,
        copy_count,
        created_at: r.created_at,
        updated_at: r.updated_at,
        tracks: None,
        payment_routes: None,
        value_blocks: None,
        source_links: None,
        source_ids: None,
        source_contributors: None,
        source_platforms: None,
        source_release_claims: None,
        remote_items: None,
        podroll: None,
        publisher: None,
        co_credited_feeds: None,
        named_feeds,
        pending_guid_change,
        // ADR 0097 §3 scopes the return wait to the single-feed read.
        return_wait_until: None,
        live_items: None,
        sort_name: None,
    })
}

async fn handle_get_recent_feeds(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<ListQuery>,
    RawQuery(raw): RawQuery,
) -> Result<Response, api::ApiError> {
    let medium = params
        .medium
        .as_deref()
        .map_or_else(|| default_medium_of(group), str::to_lowercase);
    let mut shared_filters = match parse_list_filters(raw.as_deref(), list_filter_types(&medium)) {
        Ok(filters) => filters,
        Err(response) => return Ok(*response),
    };
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        // Mutex safety compliant — 2026-03-12
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        if let Some(filters) = &mut shared_filters {
            resolve_filter_roles(&state2, &conn, group, filters)?;
        }
        let limit = params.capped_limit();
        let reverse = params.reverse()?;
        // ADR 0047: a corrective pass needs every feed the index holds, not one
        // medium. `all` skips the filter. The value is lowered here so the SQL
        // compares one lowered column against one lowered bind.
        let medium = params
            .medium
            .as_deref()
            .map_or_else(|| default_medium_of(group), str::to_lowercase);
        let scope = ListScope {
            group,
            medium: &medium,
            filters: shared_filters.as_ref(),
        };

        // ADR 0076 §2: `named_feed_guid` needs the default medium, and
        // conflicts with `artist_key`. Each message names the conflict.
        check_named_feed_guid(&params, scope)?;
        // ADR 0089 §1: `artist_key` keeps the releases of one `name` row, as
        // on `GET /v1/feeds/by-name`. The check above keeps it apart from
        // `named_feed_guid`.
        let only_guids = if let Some(guid) = params.named_feed_guid.as_deref() {
            Some(named_feed_guid_only_guids(&conn, guid)?)
        } else {
            params
                .artist_key
                .as_deref()
                .map(|key| artist_key_only_guids(&state2, &conn, key, scope))
                .transpose()?
        };

        let filter = LinkFactFilter::from_params(&params, &medium)?;
        let mut after = params
            .cursor
            .as_deref()
            .map(|c| parse_recent_cursor(c, reverse))
            .transpose()?;

        let (items, has_more, next_after) = if let Some(filter) = &filter {
            filtered_recent_rows(&conn, scope, after, limit, filter, reverse)?
        } else {
            let rows = recent_feed_rows(
                &conn,
                scope,
                after.take(),
                only_guids.as_deref(),
                limit + 1,
                reverse,
            )?;
            let has_more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            let items: Vec<FeedRow> = rows
                .into_iter()
                .take(usize::try_from(limit).unwrap_or(usize::MAX))
                .collect();
            let next_after = items
                .last()
                .map(|r| (r.newest_item_at.unwrap_or(-1), r.feed_guid.clone()));
            (items, has_more, next_after)
        };

        // ADR 0047 task 002: the cursor always encodes the sort key
        // `COALESCE(newest_item_at, -1)`, so a page that ends on a feed with
        // no dated item still gets a cursor, and `has_more: true` never pairs
        // with a null cursor.
        let next_cursor = if has_more {
            next_after.map(|(sort_key, feed_guid)| {
                encode_cursor_for(&format!("{sort_key}\0{feed_guid}"), reverse)
            })
        } else {
            None
        };

        // ADR 0068 §1: the link facts of a publisher row, only on request.
        // ADR 0068 §4: a filter also gives the facts.
        let include_link_facts = params.includes("link_facts") || filter.is_some();
        let mut feeds = Vec::with_capacity(items.len());
        for r in items {
            feeds.push(feed_list_row_to_response(
                &conn,
                group,
                r,
                include_link_facts,
                params.includes("named_feeds"),
            )?);
        }

        Ok::<_, api::ApiError>(QueryResponse {
            data: feeds,
            pagination: Pagination {
                cursor: next_cursor,
                has_more,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    Ok(Json(result).into_response())
}

/// Reads publisher candidates for the playlist list of ADR 0102 §6.
fn playlist_publisher_candidates(
    conn: &rusqlite::Connection,
) -> Result<Vec<FeedRow>, api::ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {FEED_ROW_COLUMNS}, {} FROM feeds f \
         WHERE lower(f.raw_medium) = 'publisher' AND EXISTS (\
         SELECT 1 FROM feed_remote_items_raw r WHERE r.feed_guid = f.feed_guid AND lower(r.medium) = 'musicl')",
        db::feed_explicit_sql("f")
    ))?;
    let rows = stmt
        .query_map([], feed_row_from_sql)?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Gets the newest confirmed playlist date for ADR 0102 §6.
fn newest_playlist_at(
    conn: &rusqlite::Connection,
    confirmed: &[&PublisherResponse],
) -> Result<Option<i64>, api::ApiError> {
    let mut dates = Vec::with_capacity(confirmed.len());
    for row in confirmed {
        if let Some(feed) = db::get_feed_by_guid(conn, &row.music_feed_guid)? {
            dates.push(feed.release_date.or(feed.last_build_date));
        }
    }
    Ok(dates.into_iter().flatten().max())
}

/// Parses the playlist publisher cursor of ADR 0102 §6.
fn parse_playlist_publisher_cursor(
    cursor: Option<&str>,
) -> Result<Option<(i64, String)>, api::ApiError> {
    cursor
        .map(|cursor| {
            let decoded = decode_cursor_for(cursor, false)?;
            let (timestamp, guid) = decoded.split_once('\0').ok_or_else(|| api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message: "invalid cursor format".into(),
                www_authenticate: None,
            })?;
            let timestamp = timestamp.parse::<i64>().map_err(|_err| api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message: "invalid cursor timestamp".into(),
                www_authenticate: None,
            })?;
            Ok((timestamp, guid.to_string()))
        })
        .transpose()
}

/// Builds the full sorted row set of the playlist publisher list (ADR 0102
/// §6): the copy in memory of ADR 0119 §1.
fn build_playlist_publisher_rows(
    conn: &rusqlite::Connection,
    group: MediumGroup,
) -> Result<Vec<PlaylistPublisherRow>, api::ApiError> {
    // ADR 0110 §6.4: the list reads `musicL` feeds, so a path of another
    // group gives an empty list.
    if group != MediumGroup::Music {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    for candidate in playlist_publisher_candidates(conn)? {
        let publisher_rows = load_publisher(conn, group, &candidate.feed_guid)?;
        let confirmed: Vec<_> = publisher_rows
            .iter()
            .filter(|row| row.direction == "publisher_to_playlist" && is_confirmed_link(row))
            .collect();
        if confirmed.is_empty() {
            continue;
        }
        let newest = newest_playlist_at(conn, &confirmed)?;
        let mut feed = feed_list_row_to_response(conn, group, candidate, true, false)?;
        feed.two_way_playlist_link_count = Some(i64::try_from(confirmed.len()).unwrap_or(i64::MAX));
        rows.push(PlaylistPublisherRow {
            feed,
            newest_playlist_at: newest,
        });
    }
    rows.sort_by(|a, b| {
        b.newest_playlist_at
            .cmp(&a.newest_playlist_at)
            .then_with(|| b.feed.feed_guid.cmp(&a.feed.feed_guid))
    });
    Ok(rows)
}

/// Handles the playlist publisher list in ADR 0102 §6. The page comes from
/// the copy in memory (ADR 0119 §2).
async fn handle_playlist_publishers(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<ListQuery>,
    RawQuery(raw): RawQuery,
) -> Result<Response, api::ApiError> {
    let mut shared_filters = match parse_list_filters(raw.as_deref(), &["publisher"]) {
        Ok(filters) => filters,
        Err(response) => return Ok(*response),
    };
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let limit = usize::try_from(params.capped_limit()).unwrap_or(usize::MAX);
        let after = parse_playlist_publisher_cursor(params.cursor.as_deref())?;
        // ADR 0119 §2: a read of a copy that exists takes no database reader.
        let copies = &state2.list_copies.playlist_publishers;
        let all_rows = if let Some(rows) = copies.current(group)? {
            rows
        } else {
            let conn = state2.db.reader().map_err(|e| api::ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("database reader pool error: {e}"),
                www_authenticate: None,
            })?;
            copies.get(&conn, group)?
        };
        // ADR 0126 item 58: filter the copy before its cursor and limit.
        let kept = if let Some(filters) = &mut shared_filters {
            let conn = state2.db.reader().map_err(|e| api::ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("database reader pool error: {e}"),
                www_authenticate: None,
            })?;
            resolve_filter_roles(&state2, &conn, group, filters)?;
            let guids = all_rows
                .iter()
                .map(|r| r.feed.feed_guid.clone())
                .collect::<Vec<_>>();
            Some(filtered_copy_feeds(&conn, group, filters, &[], &guids)?)
        } else {
            None
        };
        let mut rows: Vec<PlaylistPublisherRow> = all_rows
            .iter()
            .filter(|row| {
                kept.as_ref()
                    .is_none_or(|set| set.contains_key(&row.feed.feed_guid))
            })
            .filter(|row| {
                after.as_ref().is_none_or(|(date, guid)| {
                    let key = row.newest_playlist_at.unwrap_or(i64::MIN);
                    key < *date || (key == *date && row.feed.feed_guid < *guid)
                })
            })
            .take(limit.saturating_add(1))
            .cloned()
            .collect();
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let cursor = if has_more {
            rows.last().map(|row| {
                encode_cursor_for(
                    &format!(
                        "{}\0{}",
                        row.newest_playlist_at.unwrap_or(i64::MIN),
                        row.feed.feed_guid
                    ),
                    false,
                )
            })
        } else {
            None
        };
        Ok::<_, api::ApiError>(PlaylistPublisherResponse {
            data: rows,
            pagination: Pagination { cursor, has_more },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;
    Ok(Json(result).into_response())
}

// ── GET /v1/hosts ───────────────────────────────────────────────────────────
// ADR 0123 §2: each host of the feeds of a group, with its feed count.

/// One row of `GET /v1/hosts` (ADR 0123 §2).
#[derive(Debug, Clone, Serialize, ToSchema)]
struct HostRow {
    /// The value of `feeds.feed_host` (ADR 0100 item 20).
    host: String,
    /// The number of feeds with this host that a search of the group reads.
    feed_count: i64,
}

#[derive(Debug, Serialize, ToSchema)]
struct HostListResponse {
    data: Vec<HostRow>,
    pagination: Pagination,
    meta: ResponseMeta,
}

/// The parameters of `GET /v1/hosts`.
#[derive(Debug, Deserialize)]
struct HostListQuery {
    from: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

/// Builds the rows of `GET /v1/hosts` for one group, in host order.
fn build_host_rows(
    conn: &rusqlite::Connection,
    group: MediumGroup,
) -> Result<Vec<HostRow>, api::ApiError> {
    Ok(crate::search::feed_host_counts(conn, group)?
        .into_iter()
        .map(|(host, feed_count)| HostRow { host, feed_count })
        .collect())
}

/// Handles `GET /v1/hosts` (ADR 0123 §2). The page comes from the copy in
/// memory (ADR 0119 §2).
async fn handle_list_hosts(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<HostListQuery>,
) -> Result<impl IntoResponse, api::ApiError> {
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let limit = usize::try_from(params.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX))
            .unwrap_or(usize::MAX);
        let after = params
            .cursor
            .as_deref()
            .map(|c| decode_cursor_for(c, false))
            .transpose()?;
        let copies = &state2.list_copies.hosts;
        let all_rows = if let Some(rows) = copies.current(group)? {
            rows
        } else {
            let conn = state2.db.reader().map_err(|e| api::ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("database reader pool error: {e}"),
                www_authenticate: None,
            })?;
            copies.get(&conn, group)?
        };
        // ADR 0123 §2: `cursor` starts after its host. `from` starts at the
        // first host equal to or after its text in lower case.
        let start = if let Some(host) = &after {
            all_rows.partition_point(|row| row.host.as_str() <= host.as_str())
        } else if let Some(from) = params.from.as_deref() {
            let from = from.to_lowercase();
            all_rows.partition_point(|row| row.host < from)
        } else {
            0
        };
        let mut rows: Vec<HostRow> = all_rows[start..]
            .iter()
            .take(limit.saturating_add(1))
            .cloned()
            .collect();
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        let cursor = if has_more {
            rows.last().map(|row| encode_cursor_for(&row.host, false))
        } else {
            None
        };
        Ok::<_, api::ApiError>(HostListResponse {
            data: rows,
            pagination: Pagination { cursor, has_more },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;
    Ok(Json(result))
}

// ── GET /v1/feeds/by-name ────────────────────────────────────────────────────
// ADR 0070 §2, task 001: the feeds of one medium in the order of the stored
// sort key, then feed_guid.

/// Decodes a cursor of `GET /v1/feeds/by-name`: the `title_sort` and the
/// `feed_guid` of the last row of the page before.
fn parse_by_name_cursor(cursor: &str, reverse: bool) -> Result<(String, String), api::ApiError> {
    let decoded = decode_cursor_for(cursor, reverse)?;
    let parts: Vec<&str> = decoded.splitn(2, '\0').collect();
    if parts.len() != 2 {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "invalid cursor format".into(),
            www_authenticate: None,
        });
    }
    Ok((parts[0].to_string(), parts[1].to_string()))
}

/// Reads at most `count` rows of `GET /v1/feeds/by-name` after `after`, or
/// from `from_floor` when there is no cursor, in the order of `title_sort`,
/// then `feed_guid`. Gives each row with its `title_sort`.
///
/// At most one of `after` and `from_floor` is ever set: the handler applies
/// `from` only when the request carries no cursor (ADR 0070 §2).
///
/// `only_guids` is null, or a JSON array of the feed GUIDs to keep (ADR 0071
/// §4).
///
/// ADR 0084 §3 and §6: with `reverse`, the order is `title_sort` then
/// `feed_guid`, both descending. Then `from_floor` is the exclusive upper
/// bound of [`reverse_from_bound`], not a floor.
fn by_name_feed_rows(
    conn: &rusqlite::Connection,
    scope: ListScope<'_>,
    after: Option<(String, String)>,
    from_floor: Option<&str>,
    only_guids: Option<&str>,
    count: i64,
    reverse: bool,
) -> Result<Vec<(FeedRow, String)>, api::ApiError> {
    let (cursor_sort, cursor_guid) =
        after.map_or((None, None), |(sort, guid)| (Some(sort), Some(guid)));
    let (after_op, from_clause, order) = if reverse {
        ("<", "title_sort < ?4", "DESC")
    } else {
        (">", "title_sort >= ?4", "ASC")
    };
    // ADR 0126 items 56 and 57: SQL filters precede the page and the scan.
    let mut values: Vec<rusqlite::types::Value> = vec![
        scope.medium.to_owned().into(),
        cursor_sort.into(),
        cursor_guid.into(),
        from_floor.map(str::to_owned).into(),
        count.into(),
        only_guids.map(str::to_owned).into(),
        scope.group.name().to_owned().into(),
    ];
    let (join, conditions) = scope.filters.map_or_else(
        || (String::new(), "1".to_owned()),
        |filters| {
            crate::search::list_filter_conditions(
                filters,
                if scope.medium == "publisher" {
                    "publisher"
                } else {
                    "feed"
                },
                scope.group,
                &mut values,
            )
        },
    );
    let mut stmt = conn.prepare(&format!(
        "SELECT {FEED_ROW_COLUMNS}, {explicit}, title_sort \
         FROM feeds f {join} \
         WHERE (?1 = 'all' OR lower(raw_medium) = ?1) \
           AND {in_group} AND ({conditions}) \
           AND (?2 IS NULL OR (title_sort, feed_guid) {after_op} (?2, ?3)) \
           AND (?4 IS NULL OR {from_clause}) \
           AND (?6 IS NULL OR feed_guid IN (SELECT value FROM json_each(?6))) \
         ORDER BY title_sort {order}, feed_guid {order} \
         LIMIT ?5",
        in_group = db::feed_path_condition("f", 7),
        explicit = db::feed_explicit_sql("f")
    ))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values), |row| {
            let feed_row = feed_row_from_sql(row)?;
            let title_sort: Option<String> = row.get(21)?;
            Ok((feed_row, title_sort.unwrap_or_default()))
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

async fn handle_get_feeds_by_name(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<ListQuery>,
    RawQuery(raw): RawQuery,
) -> Result<Response, api::ApiError> {
    let medium = params
        .medium
        .as_deref()
        .map_or_else(|| default_medium_of(group), str::to_lowercase);
    let mut shared_filters = match parse_list_filters(raw.as_deref(), list_filter_types(&medium)) {
        Ok(filters) => filters,
        Err(response) => return Ok(*response),
    };
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        // Mutex safety compliant — 2026-03-12
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        if let Some(filters) = &mut shared_filters {
            resolve_filter_roles(&state2, &conn, group, filters)?;
        }
        let limit = params.capped_limit();
        let reverse = params.reverse()?;
        let medium = params
            .medium
            .as_deref()
            .map_or_else(|| default_medium_of(group), str::to_lowercase);
        let scope = ListScope {
            group,
            medium: &medium,
            filters: shared_filters.as_ref(),
        };

        let cursor_after = params
            .cursor
            .as_deref()
            .map(|c| parse_by_name_cursor(c, reverse))
            .transpose()?;
        // ADR 0070 §2: `from` applies only when the request carries no cursor.
        // ADR 0084 §7: with `reverse`, `from` gives an upper bound.
        let from_floor = if cursor_after.is_none() {
            params.from.as_deref().map(from_order_key).and_then(|key| {
                if reverse {
                    reverse_from_bound(&key)
                } else {
                    Some(key)
                }
            })
        } else {
            None
        };

        // ADR 0076 §2: `named_feed_guid` needs the default medium, and
        // conflicts with `artist_key`. Each message names the conflict.
        check_named_feed_guid(&params, scope)?;

        // ADR 0085 §1: the two filters of ADR 0068 §4. They need
        // `medium=publisher`, and `artist_key` needs `medium=music`, so a
        // request with a filter has no `only_guids`.
        let filter = LinkFactFilter::from_params(&params, &medium)?;

        // ADR 0071 §4: `artist_key` keeps the releases that the `name` row
        // with that key counts. The set comes from the same copy in memory as
        // `release_count`, so the count and the list agree. ADR 0076 §2:
        // `named_feed_guid` keeps the releases with a `named_feeds` entry
        // for that GUID. The check above keeps the two filters apart, so at
        // most one of them builds `only_guids`.
        let only_guids = if let Some(guid) = params.named_feed_guid.as_deref() {
            Some(named_feed_guid_only_guids(&conn, guid)?)
        } else {
            params
                .artist_key
                .as_deref()
                .map(|key| artist_key_only_guids(&state2, &conn, key, scope))
                .transpose()?
        };

        let (rows, has_more, next_after) = if let Some(filter) = &filter {
            filtered_by_name_rows(
                &conn,
                scope,
                cursor_after,
                from_floor.as_deref(),
                limit,
                filter,
                reverse,
            )?
        } else {
            let rows = by_name_feed_rows(
                &conn,
                scope,
                cursor_after,
                from_floor.as_deref(),
                only_guids.as_deref(),
                limit + 1,
                reverse,
            )?;
            let has_more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            let rows: Vec<(FeedRow, String)> = rows
                .into_iter()
                .take(usize::try_from(limit).unwrap_or(usize::MAX))
                .collect();
            let next_after = rows
                .last()
                .map(|(r, sort)| (sort.clone(), r.feed_guid.clone()));
            (rows, has_more, next_after)
        };

        let next_cursor = if has_more {
            next_after.map(|(sort, guid)| encode_cursor_for(&format!("{sort}\0{guid}"), reverse))
        } else {
            None
        };

        // ADR 0085 §1: a filter also gives the link facts, as on
        // `GET /v1/feeds/recent`.
        let include_link_facts = params.includes("link_facts") || filter.is_some();
        let mut feeds = Vec::with_capacity(rows.len());
        for (r, title_sort) in rows {
            let mut resp = feed_list_row_to_response(
                &conn,
                group,
                r,
                include_link_facts,
                params.includes("named_feeds"),
            )?;
            resp.sort_name = Some(title_sort);
            feeds.push(resp);
        }

        Ok::<_, api::ApiError>(QueryResponse {
            data: feeds,
            pagination: Pagination {
                cursor: next_cursor,
                has_more,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    Ok(Json(result).into_response())
}

// ── GET /v1/artist-names ─────────────────────────────────────────────────────
// ADR 0070 §3 and §4, task 002: one `publisher` row for each publisher feed,
// and one `name` row for each sort key of the releases of the name level.

/// One row of `GET /v1/artist-names` (ADR 0070 §3).
#[derive(Debug, Clone, Serialize, ToSchema)]
struct ArtistNameRow {
    /// The effective flag of a `publisher` row (ADR 0135 §3). Null for a
    /// `name` row, which names no feed.
    #[schema(required = true)]
    explicit: Option<bool>,
    /// `"publisher"` for a feed with the medium `publisher`. `"name"` for a
    /// group of release texts with no held artist link. ADR 0070 §3.
    kind: String,
    /// The feed title, for a `publisher` row. The raw `release_artist` text
    /// that the most releases of the row state, for a `name` row. ADR 0070
    /// §3.
    name: String,
    /// The sort key of `name`, for a `publisher` row. The key of the row,
    /// for a `name` row. The list orders by this field, then by `kind`,
    /// then by `key`. ADR 0070 §1 and §3.
    sort_name: String,
    /// The feed GUID, for a `publisher` row. The sort key of the group, for
    /// a `name` row. ADR 0070 §3.
    key: String,
    /// The feed GUID of a `publisher` row. Null for a `name` row. ADR 0070
    /// §3.
    feed_guid: Option<String>,
    /// The image of the publisher feed (ADR 0054 §4). Null for a `name`
    /// row. ADR 0070 §3.
    image_url: Option<String>,
    /// The count of music releases of the name level with this key. Null
    /// for a `publisher` row. ADR 0070 §3 and §4.
    release_count: Option<i64>,
    /// The newest `newest_item_at` of the releases of the row, in Unix
    /// seconds: the releases that a `name` row counts, or the music releases
    /// that name a `publisher` feed. Null when no such release has a date.
    /// ADR 0089 §2.
    newest_release_at: Option<i64>,
    /// With `include=link_facts`, the ADR 0068 value for a `publisher` row.
    /// Absent on a `name` row. ADR 0071 §2.
    #[serde(skip_serializing_if = "Option::is_none")]
    two_way_link_count: Option<i64>,
    /// The count of the one-way album links of a publisher feed: the
    /// `publisher_to_music` rows of the `publisher` view with
    /// `two_way_validated` false. The field is only on the row with
    /// `two_way_link_count`. ADR 0126 item 14.
    #[serde(skip_serializing_if = "Option::is_none")]
    one_way_link_count: Option<i64>,
    /// The image URLs of at most 4 releases. On a `publisher` row with
    /// `include=link_facts`: the linked releases, confirmed albums first,
    /// then confirmed playlists, then one-way albums (ADR 0126 item 14). On
    /// a `name` row, with no include: the releases of `release_count`, newest
    /// first (ADR 0126 item 30).
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_image_urls: Option<Vec<String>>,
    /// Confirmed playlist links with `include=link_facts`. ADR 0102 §3.
    #[serde(skip_serializing_if = "Option::is_none")]
    two_way_playlist_link_count: Option<i64>,
    /// With `include=link_facts`, the ADR 0068 §5 value for a `publisher`
    /// row. Absent on a `name` row. ADR 0071 §2.
    #[serde(skip_serializing_if = "Option::is_none")]
    stated_rels: Option<Vec<String>>,
    /// With `include=link_facts`, the ADR 0068 §5 value for a `publisher`
    /// row. Absent on a `name` row. ADR 0071 §2.
    #[serde(skip_serializing_if = "Option::is_none")]
    agreed_roles: Option<Vec<String>>,
    /// With `include=link_facts`, the ADR 0061 §1 value for a `publisher`
    /// row. Absent on a `name` row. ADR 0071 §2.
    #[serde(skip_serializing_if = "Option::is_none")]
    confirmed_release_artists: Option<Vec<String>>,
    /// With `include=link_facts`, the count of the confirmed links whose
    /// album names this feed first. A fallback for a feed with an empty
    /// `agreed_roles`. Absent on a `name` row. ADR 0071 §2.
    #[serde(skip_serializing_if = "Option::is_none")]
    first_named_count: Option<i64>,
    /// With `include=link_facts`, the `release_artist` of the publisher
    /// feed, or null. Absent on a `name` row. ADR 0091 §1a.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    #[expect(
        clippy::option_option,
        reason = "the outer None removes the key, and the inner None gives null (ADR 0091 §1a)"
    )]
    release_artist: Option<Option<String>>,
    /// With `include=link_facts`, the `release_artist_source` of the
    /// publisher feed, or null. Absent on a `name` row. ADR 0091 §1a.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    #[expect(
        clippy::option_option,
        reason = "the outer None removes the key, and the inner None gives null (ADR 0091 §1a)"
    )]
    release_artist_source: Option<Option<String>>,
    /// The number of releases for each track count, keyed by the
    /// `episode_count` as text. On a `name` row, for the releases of
    /// `release_count`. On a `publisher` row with `include=link_facts`, for
    /// the releases of `two_way_link_count`. The values sum to that total.
    /// ADR 0092 §1.
    #[serde(skip_serializing_if = "Option::is_none")]
    release_track_counts: Option<BTreeMap<i64, i64>>,
}

impl ArtistNameRow {
    /// Sets the link facts of a `publisher` row. ADR 0071 §2.
    fn with_link_facts(mut self, facts: LinkFacts) -> Self {
        self.two_way_link_count = Some(facts.two_way_link_count);
        self.one_way_link_count = Some(facts.one_way_link_count);
        self.cover_image_urls = Some(facts.cover_image_urls);
        self.two_way_playlist_link_count = Some(facts.two_way_playlist_link_count);
        self.stated_rels = Some(facts.stated_rels);
        self.agreed_roles = Some(facts.agreed_roles);
        self.confirmed_release_artists = Some(facts.confirmed_release_artists);
        self.first_named_count = Some(facts.first_named_count);
        self.release_track_counts = Some(facts.release_track_counts);
        self
    }

    /// Removes the link facts, for a page with no `include=link_facts`.
    fn without_link_facts(mut self) -> Self {
        self.two_way_link_count = None;
        self.one_way_link_count = None;
        self.two_way_playlist_link_count = None;
        self.stated_rels = None;
        self.agreed_roles = None;
        self.confirmed_release_artists = None;
        self.first_named_count = None;
        self.release_artist = None;
        self.release_artist_source = None;
        // ADR 0092 §1: a `name` row gives its map with no include, as it
        // gives `release_count`.
        if self.kind == "publisher" {
            self.cover_image_urls = None;
            self.release_track_counts = None;
        }
        self
    }
}

/// One `name` group of `GET /v1/artist-names`: every release of the name
/// level that shares one sort key. ADR 0070 §3.
#[derive(Default)]
struct ArtistNameGroup {
    /// The feed GUID of each release of the group. Its length is the
    /// `release_count` of the row, and `artist_key` lists the same set
    /// (ADR 0071 §4).
    feed_guids: Vec<String>,
    /// The count of each raw `release_artist` text of the group. A
    /// `BTreeMap` key orders by byte value, which is code point order for a
    /// UTF-8 `String` (ADR 0070 §1).
    raw_counts: BTreeMap<String, i64>,
    /// The raw `image_url` of each release of the group, in the sequence of
    /// `feed_guids`. ADR 0126 item 30.
    images: Vec<Option<String>>,
    /// The releases of the group for each `episode_count`. ADR 0092 §1.
    track_counts: BTreeMap<i64, i64>,
}

/// ADR 0126 item 30: the image URLs of a `name` row. The releases go newest
/// `newest_item_at` first, a release with no date last, then by feed GUID.
/// A value that is not a web URL is skipped. No value is removed as a
/// duplicate. The result has at most [`COVER_IMAGE_URL_LIMIT`] entries.
fn name_cover_image_urls<'a>(
    releases: impl IntoIterator<Item = (&'a str, Option<i64>, Option<&'a str>)>,
) -> Vec<String> {
    let mut releases: Vec<_> = releases.into_iter().collect();
    releases.sort_by(|a, b| {
        a.1.is_none()
            .cmp(&b.1.is_none())
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.0.cmp(b.0))
    });
    releases
        .into_iter()
        .filter_map(|(_, _, image)| web_url_or_none(image))
        .take(COVER_IMAGE_URL_LIMIT)
        .collect()
}

impl ArtistNameGroup {
    /// The raw text that the most releases of the group state. With a tie,
    /// the first text in code point order. ADR 0070 §3.
    fn name(&self) -> String {
        let mut best: Option<(&str, i64)> = None;
        for (raw, count) in &self.raw_counts {
            let keep_current = best.is_some_and(|(_, best_count)| best_count >= *count);
            if !keep_current {
                best = Some((raw.as_str(), *count));
            }
        }
        best.map_or_else(String::new, |(raw, _)| raw.to_string())
    }
}

/// Reads every publisher feed that is in the path of `group`: its GUID, title
/// and image URL. ADR 0070 §3: every such feed gives a `publisher` row, even
/// one that no music feed names. A publisher feed is in a path by the join of
/// ADR 0110 §7.6.
fn publisher_feed_rows(
    conn: &rusqlite::Connection,
    group: MediumGroup,
) -> Result<Vec<PublisherFeedRow>, api::ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT feed_guid, title, image_url, release_artist, release_artist_source, {explicit} \
         FROM feeds WHERE lower(raw_medium) = 'publisher' AND {}",
        db::feed_path_condition("feeds", 1),
        explicit = db::feed_explicit_sql("feeds")
    ))?;
    let rows = stmt
        .query_map([group.name()], |row| {
            Ok(PublisherFeedRow {
                feed_guid: row.get(0)?,
                title: row.get(1)?,
                image_url: row.get(2)?,
                release_artist: row.get(3)?,
                release_artist_source: row.get(4)?,
                explicit: row.get(5)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// One publisher feed, as [`publisher_feed_rows`] reads it.
struct PublisherFeedRow {
    /// ADR 0135 §2.
    explicit: bool,
    feed_guid: String,
    title: String,
    image_url: Option<String>,
    /// ADR 0091 §1a.
    release_artist: Option<String>,
    /// ADR 0091 §1a.
    release_artist_source: Option<String>,
}

/// One row of [`music_feed_artist_rows`].
struct MusicFeedArtistRow {
    feed_guid: String,
    raw_artist: String,
    episode_count: i64,
    /// The raw `image_url` of the feed. ADR 0126 item 30.
    image_url: Option<String>,
}

/// Reads every feed with the default medium of the group and a non-null
/// `release_artist`: its GUID, its raw `release_artist`, its `episode_count`
/// and its raw `image_url`. ADR 0070 §4: a release with a null
/// `release_artist` gives no row, so the query skips it here.
fn music_feed_artist_rows(
    conn: &rusqlite::Connection,
    group: MediumGroup,
) -> Result<Vec<MusicFeedArtistRow>, api::ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT feed_guid, release_artist, episode_count, \
         CASE WHEN {explicit} = 0 THEN image_url END FROM feeds \
         WHERE lower(raw_medium) = ?2 AND release_artist IS NOT NULL AND {}",
        db::feed_group_condition("feeds", 1),
        explicit = db::feed_explicit_sql("feeds")
    ))?;
    let rows = stmt
        .query_map(params![group.name(), default_medium_of(group)], |row| {
            Ok(MusicFeedArtistRow {
                feed_guid: row.get(0)?,
                raw_artist: row.get(1)?,
                episode_count: row.get(2)?,
                image_url: row.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// The built artist list of ADR 0070 §4a: every row, and the releases of
/// each `name` row.
#[derive(Debug)]
struct ArtistNameList {
    /// Every row of `GET /v1/artist-names`, sorted by `(sort_name, kind,
    /// key)`.
    rows: Vec<ArtistNameRow>,
    /// The feed GUIDs of the releases of each `name` row, by its `key`.
    /// `release_count` is the length of the same list. ADR 0071 §4.
    name_releases: BTreeMap<String, Vec<String>>,
    /// The raw `image_url` of each release of `name_releases`, by feed GUID.
    /// ADR 0126 item 30.
    release_images: BTreeMap<String, Option<String>>,
    /// Sorted publisher GUIDs for each role token. ADR 0124 §4.
    role_feeds: BTreeMap<String, Vec<String>>,
    /// The positions in `rows` in the date sequence of ADR 0089 §2, newest
    /// first, then reversed.
    by_date: [Vec<usize>; 2],
}

impl ArtistNameList {
    /// The publisher GUIDs with `token` in their role set. ADR 0124 §4.
    fn feeds_for_role(&self, token: &str) -> &[String] {
        self.role_feeds.get(token).map_or(&[], Vec::as_slice)
    }

    /// The publisher GUIDs whose `agreed_roles` holds a token that is not
    /// `token`. The build sets `agreed_roles` on each `publisher` row with
    /// `link_facts`. ADR 0133 §1 and §3.
    fn feeds_with_agreed_role_other_than(&self, token: &str) -> BTreeSet<String> {
        self.rows
            .iter()
            .filter(|row| row.kind == "publisher")
            .filter(|row| {
                row.agreed_roles
                    .as_deref()
                    .is_some_and(|roles| roles.iter().any(|role| role != token))
            })
            .filter_map(|row| row.feed_guid.clone())
            .collect()
    }
}

/// ADR 0089 §2: the date sequence of two artist rows. Newest first, or oldest
/// first when `reverse` is set. A row with no date comes after each row with
/// a date in each direction. The tie key `(sort_name, kind, key)` goes up,
/// and goes down when `reverse` is set.
fn artist_date_cmp(
    a: (Option<i64>, &str, &str, &str),
    b: (Option<i64>, &str, &str, &str),
    reverse: bool,
) -> std::cmp::Ordering {
    let flip = |order: std::cmp::Ordering| if reverse { order } else { order.reverse() };
    a.0.is_none()
        .cmp(&b.0.is_none())
        .then_with(|| flip(a.0.cmp(&b.0)))
        .then_with(|| flip((b.1, b.2, b.3).cmp(&(a.1, a.2, a.3))))
}

impl ArtistNameRow {
    /// The fields of [`artist_date_cmp`].
    fn date_key(&self) -> (Option<i64>, &str, &str, &str) {
        (
            self.newest_release_at,
            self.sort_name.as_str(),
            self.kind.as_str(),
            self.key.as_str(),
        )
    }
}

/// Builds every row of `GET /v1/artist-names`, sorted by `(sort_name, kind,
/// key)` in code point order, and the releases of each `name` row. ADR 0070
/// §3 and §4, task 002, and ADR 0071 §4.
///
/// The function reads the whole list at each call. It reads the link facts
/// of a release through [`load_publisher`] and [`is_name_level_release`],
/// the same functions that the publisher view uses, so this list uses no
/// second role rule.
fn build_artist_name_list(
    conn: &rusqlite::Connection,
    group: MediumGroup,
) -> Result<ArtistNameList, api::ApiError> {
    let mut rows = Vec::new();
    let mut role_feeds: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // ADR 0089 §2: the date of each release of the group, for
    // `newest_release_at`.
    let release_dates = release_dates_of(conn, group)?;
    let naming_feeds = feeds_naming_each_feed(conn)?;
    let newest_of = |guids: &[String]| {
        guids
            .iter()
            .filter_map(|guid| release_dates.get(guid).copied().flatten())
            .max()
    };

    for PublisherFeedRow {
        feed_guid,
        title,
        image_url,
        release_artist,
        release_artist_source,
        explicit,
    } in publisher_feed_rows(conn, group)?
    {
        let sort_name = order_key(&title);
        // ADR 0071 §2: the build keeps the link facts of each publisher
        // feed, so a page with `include=link_facts` reads no database row.
        let publisher_rows = load_publisher(conn, group, &feed_guid)?;
        let facts = link_facts(&publisher_rows);
        for token in role_set(&publisher_rows, &facts) {
            role_feeds.entry(token).or_default().push(feed_guid.clone());
        }
        // ADR 0089 §2: the music releases that name this publisher feed, the
        // set of `named_feed_guid` (ADR 0076 §2).
        let newest_release_at = newest_of(
            naming_feeds
                .get(&feed_guid)
                .map_or(&[][..], |guids| guids.as_slice()),
        );
        rows.push(
            ArtistNameRow {
                explicit: Some(explicit),
                kind: "publisher".to_string(),
                name: title,
                sort_name,
                key: feed_guid.clone(),
                feed_guid: Some(feed_guid),
                image_url: web_url_or_none(image_url.as_deref()),
                release_count: None,
                newest_release_at,
                two_way_link_count: None,
                one_way_link_count: None,
                cover_image_urls: None,
                two_way_playlist_link_count: None,
                stated_rels: None,
                agreed_roles: None,
                confirmed_release_artists: None,
                first_named_count: None,
                // ADR 0091 §1a: the value of `GET /v1/feeds/recent`, which a
                // page gives with `include=link_facts`.
                release_artist: Some(release_artist),
                release_artist_source: Some(release_artist_source),
                release_track_counts: None,
            }
            .with_link_facts(facts),
        );
    }

    let mut by_artist: BTreeMap<String, ArtistNameGroup> = BTreeMap::new();
    for MusicFeedArtistRow {
        feed_guid,
        raw_artist,
        episode_count,
        image_url,
    } in music_feed_artist_rows(conn, group)?
    {
        if raw_artist.trim().is_empty() {
            continue;
        }
        let publisher_rows = load_publisher(conn, group, &feed_guid)?;
        if !is_name_level_release(&publisher_rows) {
            continue;
        }
        let key = sort_key(&raw_artist);
        let entry = by_artist.entry(key).or_default();
        entry.feed_guids.push(feed_guid);
        entry.images.push(image_url);
        *entry.track_counts.entry(episode_count).or_insert(0) += 1;
        *entry.raw_counts.entry(raw_artist).or_insert(0) += 1;
    }
    let mut name_releases = BTreeMap::new();
    let mut release_images = BTreeMap::new();
    for (key, artist) in by_artist {
        let release_count = i64::try_from(artist.feed_guids.len()).unwrap_or(i64::MAX);
        rows.push(ArtistNameRow {
            explicit: None,
            kind: "name".to_string(),
            name: artist.name(),
            // ADR 0090 §1 and §3: `key` stays the identity, and `sort_name`
            // gives the sequence.
            sort_name: order_key(&key),
            key: key.clone(),
            feed_guid: None,
            image_url: None,
            release_count: Some(release_count),
            newest_release_at: newest_of(&artist.feed_guids),
            two_way_link_count: None,
            one_way_link_count: None,
            // ADR 0126 item 30: the images of the releases, newest first.
            cover_image_urls: Some(name_cover_image_urls(
                artist
                    .feed_guids
                    .iter()
                    .zip(&artist.images)
                    .map(|(guid, image)| {
                        (
                            guid.as_str(),
                            release_dates.get(guid).copied().flatten(),
                            image.as_deref(),
                        )
                    }),
            )),
            two_way_playlist_link_count: None,
            stated_rels: None,
            agreed_roles: None,
            confirmed_release_artists: None,
            first_named_count: None,
            release_artist: None,
            release_artist_source: None,
            release_track_counts: Some(artist.track_counts),
        });
        for (guid, image) in artist.feed_guids.iter().zip(artist.images) {
            release_images.insert(guid.clone(), image);
        }
        name_releases.insert(key, artist.feed_guids);
    }

    rows.sort_by(|a, b| {
        (a.sort_name.as_str(), a.kind.as_str(), a.key.as_str()).cmp(&(
            b.sort_name.as_str(),
            b.kind.as_str(),
            b.key.as_str(),
        ))
    });
    let by_date = [false, true].map(|reverse| {
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by(|&a, &b| artist_date_cmp(rows[a].date_key(), rows[b].date_key(), reverse));
        order
    });
    for guids in role_feeds.values_mut() {
        guids.sort();
    }
    Ok(ArtistNameList {
        rows,
        name_releases,
        release_images,
        role_feeds,
        by_date,
    })
}

/// The feeds that name each feed in a `<podcast:publisher>` item, by the GUID
/// of the named feed. ADR 0089 §2.
///
/// The result for one GUID is the set of [`db::get_feeds_naming_feed`] for that
/// GUID. That function reads each item again for each feed, and this one
/// resolves each item one time:
///
/// - The GUID step: an item names its listed GUID when that GUID resolves to
///   itself, or to no held feed.
/// - The URL step: an item names the held feed that it resolves to, when its
///   listed URL is the stored URL or an observed URL of that feed.
fn feeds_naming_each_feed(
    conn: &rusqlite::Connection,
) -> Result<HashMap<String, Vec<String>>, api::ApiError> {
    let mut urls: HashMap<String, Vec<String>> = HashMap::new();
    let mut url_stmt = conn.prepare(
        "SELECT url, feed_guid FROM feed_url_observations \
         UNION SELECT feed_url, feed_guid FROM feeds",
    )?;
    for pair in url_stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
        let (url, feed_guid): (String, String) = pair?;
        urls.entry(url).or_default().push(feed_guid);
    }
    let mut item_stmt = conn.prepare(
        "SELECT feed_guid, remote_feed_guid, remote_feed_url \
         FROM feed_remote_items_raw \
         WHERE medium = 'publisher' AND source = 'podcast_publisher'",
    )?;
    let items = item_stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut naming: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
    for (feed_guid, listed_guid, listed_url) in items {
        let resolution = db::resolve_listed_feed(conn, &listed_guid, listed_url.as_deref())?;
        let resolved = resolution.feed_guid();
        if resolved.is_none_or(|guid| guid == listed_guid) {
            naming
                .entry(listed_guid.clone())
                .or_default()
                .insert(feed_guid.clone());
        }
        if let (Some(resolved), Some(url)) = (resolved, listed_url.as_deref())
            && urls
                .get(url)
                .is_some_and(|owners| owners.iter().any(|owner| owner == resolved))
        {
            naming
                .entry(resolved.to_owned())
                .or_default()
                .insert(feed_guid);
        }
    }
    Ok(naming
        .into_iter()
        .map(|(guid, set)| (guid, set.into_iter().collect()))
        .collect())
}

/// The `newest_item_at` of each feed with the default medium of the group,
/// by its GUID. ADR 0089 §2.
fn release_dates_of(
    conn: &rusqlite::Connection,
    group: MediumGroup,
) -> Result<HashMap<String, Option<i64>>, api::ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT feed_guid, newest_item_at FROM feeds WHERE lower(raw_medium) = ?2 AND {}",
        db::feed_group_condition("feeds", 1)
    ))?;
    let dates = stmt
        .query_map(params![group.name(), default_medium_of(group)], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<_, _>>()?;
    Ok(dates)
}

/// ADR 0119 §3: the node builds a stale copy again at most one time in each
/// 30 seconds.
const LIST_COPY_MIN_REBUILD_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// Reads the highest `events.seq`: the change marker of ADR 0119 §1. Zero
/// when the event log is empty.
fn current_event_seq(conn: &rusqlite::Connection) -> Result<i64, api::ApiError> {
    Ok(
        conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |row| {
            row.get(0)
        })?,
    )
}

fn list_copy_lock_error() -> api::ApiError {
    api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: "list copy lock poisoned".into(),
        www_authenticate: None,
    }
}

/// One built copy of a list, with the event-log position at the start of its
/// build and the time of its build. ADR 0119 §1.
#[derive(Debug)]
struct ListCopyEntry<T> {
    value: Arc<T>,
    seq_at_build: i64,
    built_at: std::time::Instant,
}

/// Builds one list for one group from the database.
type ListBuild<T> = fn(&rusqlite::Connection, MediumGroup) -> Result<T, api::ApiError>;

/// The copies in memory of one list, one for each group (ADR 0119).
///
/// `entries` holds the current copies. A read locks it only to take an
/// `Arc`, so a read never waits for a build of a copy that exists.
/// `build_lock` lets only one build of this list run at a time.
#[derive(Debug)]
struct ListCopy<T> {
    name: &'static str,
    build: ListBuild<T>,
    entries: std::sync::Mutex<HashMap<MediumGroup, ListCopyEntry<T>>>,
    build_lock: std::sync::Mutex<()>,
}

impl<T> ListCopy<T> {
    fn new(name: &'static str, build: ListBuild<T>) -> Self {
        Self {
            name,
            build,
            entries: std::sync::Mutex::new(HashMap::new()),
            build_lock: std::sync::Mutex::new(()),
        }
    }

    /// The current copy of `group`, stale or not, if one exists.
    fn current(&self, group: MediumGroup) -> Result<Option<Arc<T>>, api::ApiError> {
        let entries = self
            .entries
            .lock()
            .map_err(|_poison| list_copy_lock_error())?;
        Ok(entries.get(&group).map(|entry| Arc::clone(&entry.value)))
    }

    /// ADR 0119 §2: gives the current copy, also when it is stale. Builds the
    /// copy only when none exists. Blocking: the caller runs this inside
    /// `spawn_blocking`.
    fn get(
        &self,
        conn: &rusqlite::Connection,
        group: MediumGroup,
    ) -> Result<Arc<T>, api::ApiError> {
        if let Some(value) = self.current(group)? {
            return Ok(value);
        }
        let _build = self
            .build_lock
            .lock()
            .map_err(|_poison| list_copy_lock_error())?;
        // A build that ended while this read waited gives the copy.
        if let Some(value) = self.current(group)? {
            return Ok(value);
        }
        Ok(self.build_and_store(conn, group)?.0)
    }

    /// ADR 0119 §3: builds the copy of `group` again when it is stale and
    /// its last build is `min_rebuild_interval` old or more, or when no copy
    /// exists. Gives the build time when a build ran.
    fn refresh(
        &self,
        conn: &rusqlite::Connection,
        group: MediumGroup,
        min_rebuild_interval: std::time::Duration,
    ) -> Result<Option<std::time::Duration>, api::ApiError> {
        let _build = self
            .build_lock
            .lock()
            .map_err(|_poison| list_copy_lock_error())?;
        let current_seq = current_event_seq(conn)?;
        {
            let entries = self
                .entries
                .lock()
                .map_err(|_poison| list_copy_lock_error())?;
            if let Some(entry) = entries.get(&group) {
                let same_seq = entry.seq_at_build == current_seq;
                let recent_build = entry.built_at.elapsed() < min_rebuild_interval;
                if same_seq || recent_build {
                    return Ok(None);
                }
            }
        }
        Ok(Some(self.build_and_store(conn, group)?.1))
    }

    /// Builds the copy of `group` and replaces the old copy. The caller holds
    /// `build_lock`. The `seq` is read before the build, so a write during the
    /// build leaves the new copy stale.
    fn build_and_store(
        &self,
        conn: &rusqlite::Connection,
        group: MediumGroup,
    ) -> Result<(Arc<T>, std::time::Duration), api::ApiError> {
        let started = std::time::Instant::now();
        let seq_at_build = current_event_seq(conn)?;
        let value = Arc::new((self.build)(conn, group)?);
        let elapsed = started.elapsed();
        let first = self
            .entries
            .lock()
            .map_err(|_poison| list_copy_lock_error())?
            .insert(
                group,
                ListCopyEntry {
                    value: Arc::clone(&value),
                    seq_at_build,
                    built_at: std::time::Instant::now(),
                },
            )
            .is_none();
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        if first {
            tracing::info!(
                list = self.name,
                group = group.name(),
                seq = seq_at_build,
                elapsed_ms,
                "list copy built"
            );
        } else {
            tracing::debug!(
                list = self.name,
                group = group.name(),
                seq = seq_at_build,
                elapsed_ms,
                "list copy built again"
            );
        }
        Ok((value, elapsed))
    }
}

/// The lists that the node keeps in memory (ADR 0119 §1): the artist list of
/// `GET /v1/artist-names`, the rows of `GET /v1/feeds/playlist-publishers`
/// and the rows of `GET /v1/hosts` (ADR 0123 §2).
///
/// `AppState` holds one instance. A read uses the current copy and builds a
/// copy only when none exists (ADR 0119 §2). The task of the node calls
/// [`ListCopies::refresh_stale`] each second to build a stale copy again
/// (ADR 0119 §3). A lock never crosses an `.await`: each method is a plain
/// blocking call.
#[derive(Debug)]
pub struct ListCopies {
    artist_names: ListCopy<ArtistNameList>,
    playlist_publishers: ListCopy<Vec<PlaylistPublisherRow>>,
    /// ADR 0123 §2: the rows of `GET /v1/hosts`.
    hosts: ListCopy<Vec<HostRow>>,
    min_rebuild_interval: std::time::Duration,
}

impl Default for ListCopies {
    fn default() -> Self {
        Self::new(LIST_COPY_MIN_REBUILD_INTERVAL)
    }
}

impl ListCopies {
    /// Creates empty copies with the given minimum time between two builds
    /// of one copy. Production code uses [`ListCopies::default`]. A test
    /// passes a short interval here, so it does not wait 30 seconds.
    #[must_use]
    pub fn new(min_rebuild_interval: std::time::Duration) -> Self {
        Self {
            artist_names: ListCopy::new("artist_names", build_artist_name_list),
            playlist_publishers: ListCopy::new(
                "playlist_publishers",
                build_playlist_publisher_rows,
            ),
            hosts: ListCopy::new("hosts", build_host_rows),
            min_rebuild_interval,
        }
    }

    /// Builds each copy of `group` that is missing, or stale and at least
    /// the minimum interval old (ADR 0119 §3). Gives the number of builds.
    /// Blocking: the caller runs this inside `spawn_blocking`.
    ///
    /// # Errors
    ///
    /// Gives the error of a database read or of a build. A failed build
    /// keeps the old copy.
    pub fn refresh_stale(
        &self,
        conn: &rusqlite::Connection,
        group: MediumGroup,
    ) -> Result<usize, api::ApiError> {
        let artist = self
            .artist_names
            .refresh(conn, group, self.min_rebuild_interval)?;
        let playlist = self
            .playlist_publishers
            .refresh(conn, group, self.min_rebuild_interval)?;
        let hosts = self.hosts.refresh(conn, group, self.min_rebuild_interval)?;
        Ok(usize::from(artist.is_some())
            + usize::from(playlist.is_some())
            + usize::from(hosts.is_some()))
    }
}

/// Decodes a cursor of `GET /v1/artist-names`: the `sort_name`, `kind` and
/// `key` of the last row of the page before. ADR 0070 §3.
/// ADR 0089 §2: the start of a decoded cursor of `sort=date` on
/// `GET /v1/artist-names`. No sort key starts with a control character, so a
/// name cursor never starts with it.
const ARTIST_DATE_CURSOR_MARK: &str = "\u{1}date\0";

/// The key of the last row of a page of `sort=date` (ADR 0089 §2).
type ArtistDateCursor = (Option<i64>, String, String, String);

fn parse_artist_date_cursor(
    cursor: &str,
    reverse: bool,
) -> Result<ArtistDateCursor, api::ApiError> {
    let invalid = || api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: "invalid cursor format".into(),
        www_authenticate: None,
    };
    let decoded = decode_cursor_for(cursor, reverse)?;
    let body = decoded
        .strip_prefix(ARTIST_DATE_CURSOR_MARK)
        .ok_or_else(invalid)?;
    let parts: Vec<&str> = body.splitn(4, '\0').collect();
    let [date, sort, kind, key] = parts[..] else {
        return Err(invalid());
    };
    let date = if date.is_empty() {
        None
    } else {
        Some(date.parse::<i64>().map_err(|_err| invalid())?)
    };
    Ok((date, sort.to_owned(), kind.to_owned(), key.to_owned()))
}

fn parse_artist_names_cursor(
    cursor: &str,
    reverse: bool,
) -> Result<(String, String, String), api::ApiError> {
    let decoded = decode_cursor_for(cursor, reverse)?;
    let parts: Vec<&str> = decoded.splitn(3, '\0').collect();
    if parts.len() != 3 || decoded.starts_with(ARTIST_DATE_CURSOR_MARK) {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "invalid cursor format".into(),
            www_authenticate: None,
        });
    }
    Ok((
        parts[0].to_string(),
        parts[1].to_string(),
        parts[2].to_string(),
    ))
}

/// Takes one page of `rows`: at most `limit` rows, and whether more rows
/// follow.
fn artist_name_page<'a>(
    mut rows: impl Iterator<Item = &'a ArtistNameRow>,
    limit: usize,
) -> (bool, Vec<ArtistNameRow>) {
    let page: Vec<ArtistNameRow> = rows.by_ref().take(limit).cloned().collect();
    (rows.next().is_some(), page)
}

async fn handle_get_artist_names(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<ListQuery>,
    RawQuery(raw): RawQuery,
) -> Result<Response, api::ApiError> {
    let shared_filters = match parse_list_filters(raw.as_deref(), &["feed", "publisher"]) {
        Ok(filters) => filters,
        Err(response) => return Ok(*response),
    };
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        // Mutex safety compliant — 2026-03-12
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let limit = params.capped_limit();
        let reverse = params.reverse()?;
        // ADR 0089 §2: `sort=date` gives the newest release first. `from`
        // names a letter, so it needs the name sequence.
        let by_date = match params.sort.as_deref() {
            None | Some("name") => false,
            Some("date") => true,
            Some(_) => {
                return Err(api::ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "sort must be name or date (ADR 0089 section 2)".into(),
                    www_authenticate: None,
                });
            }
        };
        if by_date && params.from.is_some() {
            return Err(api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message: "from needs sort=name (ADR 0089 section 2)".into(),
                www_authenticate: None,
            });
        }
        // ADR 0091 §1: the role filters keep only the publisher rows whose
        // link facts match, as on `GET /v1/feeds/recent?medium=publisher`.
        let filter = LinkFactFilter::from_params(&params, "publisher")?;
        let keeps = |row: &&ArtistNameRow| filter.as_ref().is_none_or(|f| f.keeps_row(row));
        let list = state2.list_copies.artist_names.get(&conn, group)?;
        // ADR 0126 item 59: filtered dates determine the date sequence.
        let filtered_rows = shared_filters
            .as_ref()
            .map(|filters| filtered_artist_rows(&conn, group, &list, filters))
            .transpose()?;
        let all_rows = filtered_rows.as_ref().unwrap_or(&list.rows);
        let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);

        if by_date {
            let date_after = params
                .cursor
                .as_deref()
                .map(|c| parse_artist_date_cursor(c, reverse))
                .transpose()?;
            let mut filtered_order;
            let order = if filtered_rows.is_some() {
                filtered_order = (0..all_rows.len()).collect::<Vec<_>>();
                filtered_order.sort_by(|&a, &b| {
                    artist_date_cmp(all_rows[a].date_key(), all_rows[b].date_key(), reverse)
                });
                &filtered_order
            } else {
                &list.by_date[usize::from(reverse)]
            };
            let start = date_after.as_ref().map_or(0, |(date, sort, kind, key)| {
                order.partition_point(|&index| {
                    artist_date_cmp(
                        all_rows[index].date_key(),
                        (*date, sort.as_str(), kind.as_str(), key.as_str()),
                        reverse,
                    ) != std::cmp::Ordering::Greater
                })
            });
            let (has_more, page) = artist_name_page(
                order[start..]
                    .iter()
                    .map(|&index| &all_rows[index])
                    .filter(keeps),
                limit_usize,
            );
            let include_link_facts = params.includes("link_facts");
            let page: Vec<ArtistNameRow> = page
                .into_iter()
                .map(|row| {
                    if include_link_facts {
                        row
                    } else {
                        row.without_link_facts()
                    }
                })
                .collect();
            let next_cursor = if has_more {
                page.last().map(|r| {
                    let date = r
                        .newest_release_at
                        .map(|d| d.to_string())
                        .unwrap_or_default();
                    encode_cursor_for(
                        &format!(
                            "{ARTIST_DATE_CURSOR_MARK}{date}\0{}\0{}\0{}",
                            r.sort_name, r.kind, r.key
                        ),
                        reverse,
                    )
                })
            } else {
                None
            };
            return Ok::<_, api::ApiError>(QueryResponse {
                data: page,
                pagination: Pagination {
                    cursor: next_cursor,
                    has_more,
                },
                meta: meta(&state2),
            });
        }

        let cursor_after = params
            .cursor
            .as_deref()
            .map(|c| parse_artist_names_cursor(c, reverse))
            .transpose()?;

        // ADR 0070 §3: `from` applies only when the request carries no
        // cursor, as it does for `GET /v1/feeds/by-name`.
        //
        // ADR 0084 §3: the copy holds the usual sequence. A reversed page
        // reads the rows before `end`, from the last one. Its tie key is
        // then `(sort_name, kind, key)` in descending order (§6).
        let (has_more, page): (bool, Vec<ArtistNameRow>) = if reverse {
            let end = if let Some((sort, kind, key)) = &cursor_after {
                all_rows.partition_point(|r| {
                    (r.sort_name.as_str(), r.kind.as_str(), r.key.as_str())
                        < (sort.as_str(), kind.as_str(), key.as_str())
                })
            } else if let Some(bound) = params
                .from
                .as_deref()
                .map(from_order_key)
                .and_then(|key| reverse_from_bound(&key))
            {
                all_rows.partition_point(|r| r.sort_name.as_str() < bound.as_str())
            } else {
                all_rows.len()
            };
            artist_name_page(all_rows[..end].iter().rev().filter(keeps), limit_usize)
        } else {
            let start = if let Some((sort, kind, key)) = &cursor_after {
                all_rows.partition_point(|r| {
                    (r.sort_name.as_str(), r.kind.as_str(), r.key.as_str())
                        <= (sort.as_str(), kind.as_str(), key.as_str())
                })
            } else if let Some(from) = params.from.as_deref().map(from_order_key) {
                all_rows.partition_point(|r| r.sort_name.as_str() < from.as_str())
            } else {
                0
            };
            artist_name_page(all_rows[start..].iter().filter(keeps), limit_usize)
        };
        // ADR 0071 §2: the copy holds the link facts. A page gives them only
        // with `include=link_facts`.
        let include_link_facts = params.includes("link_facts");
        let page: Vec<ArtistNameRow> = page
            .into_iter()
            .map(|row| {
                if include_link_facts {
                    row
                } else {
                    row.without_link_facts()
                }
            })
            .collect();

        let next_cursor = if has_more {
            page.last().map(|r| {
                encode_cursor_for(&format!("{}\0{}\0{}", r.sort_name, r.kind, r.key), reverse)
            })
        } else {
            None
        };

        Ok::<_, api::ApiError>(QueryResponse {
            data: page,
            pagination: Pagination {
                cursor: next_cursor,
                has_more,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    Ok(Json(result).into_response())
}

// ── GET /v1/search ──────────────────────────────────────────────────────────

// ADR 0126 items 53 to 55: the search and the lists use one parser.
fn check_filter_types(
    pairs: &[(String, String)],
    types: Option<&[&str]>,
    scope: &str,
) -> Result<(), Box<Response>> {
    for (name, _) in pairs {
        if let Some(spec) = SEARCH_FILTERS.iter().find(|f| f.name == name)
            && types.is_some_and(|types| {
                if types.is_empty() {
                    name != "not_explicit"
                } else {
                    !types.iter().all(|t| spec.applies_to(t))
                }
            })
        {
            return Err(Box::new(api::search_filter_error_response(
                "unsupported_filter",
                Some(name),
                format!("{name} is not supported for {scope}"),
            )));
        }
    }
    Ok(())
}

fn parse_filter_fields(
    pairs: &[(String, String)],
    types: Option<&[&str]>,
    scope: &str,
) -> Result<crate::search::SearchFilters, Box<Response>> {
    check_filter_types(pairs, types, scope)?;
    let filter_error = |code: &'static str, name: &str, message: String| {
        Box::new(api::search_filter_error_response(code, Some(name), message))
    };
    // Check 3: a repeated positive filter, a value in the wrong form, or the 11th
    // exclusion.
    let mut filters = crate::search::SearchFilters::default();
    let mut seen: Vec<&str> = Vec::new();
    for (name, value) in pairs {
        let Some(spec) = SEARCH_FILTERS.iter().find(|f| f.name == name) else {
            continue;
        };
        if !spec.repeats() {
            if seen.contains(&spec.name) {
                return Err(filter_error(
                    "invalid_filter",
                    name,
                    format!("{name} can appear one time"),
                ));
            }
            seen.push(spec.name);
        } else if filters.exclusion_count() >= SEARCH_EXCLUSION_MAX {
            return Err(filter_error(
                "invalid_filter",
                name,
                format!("a request has at most {SEARCH_EXCLUSION_MAX} exclusions"),
            ));
        }
        if name == "not_explicit" {
            if value != "true" {
                return Err(filter_error(
                    "invalid_filter",
                    name,
                    "not_explicit must be true".to_owned(),
                ));
            }
            filters.values.not_explicit = true;
            continue;
        }
        if matches!(name.as_str(), "npub" | "website") {
            if value.is_empty() {
                return Err(filter_error(
                    "invalid_filter",
                    name,
                    format!("{name} has no value"),
                ));
            }
            if name == "npub" {
                filters.values.npub = Some(value.clone());
            } else {
                let address = value
                    .strip_prefix("https://")
                    .or_else(|| value.strip_prefix("http://"))
                    .unwrap_or(value);
                filters.values.website =
                    Some(address.strip_suffix('/').unwrap_or(address).to_owned());
            }
            continue;
        }
        if matches!(
            name.as_str(),
            "role" | "not_role" | "agreed_role_other_than"
        ) {
            let tokens = rel_tokens(value);
            if tokens.len() != 1 {
                return Err(filter_error(
                    "invalid_filter",
                    name,
                    format!("{name} must be one role token"),
                ));
            }
            if name == "role" {
                filters.values.role = tokens.into_iter().next();
            } else if name == "agreed_role_other_than" {
                filters.values.agreed_role_other_than = tokens.into_iter().next();
            } else {
                filters.values.not_roles.extend(tokens);
            }
            continue;
        }
        // ADR 0080 §2: a value filter has its own form of value.
        if SEARCH_VALUE_FILTERS.contains(&name.as_str()) {
            let values = &mut filters.values;
            let parsed = match name.as_str() {
                "kind" => parse_filter_kinds(value).map(|k| values.kinds = Some(k)),
                "host" => parse_filter_host(value).map(|h| values.host = Some(h)),
                "not_host" => parse_filter_host(value).map(|h| values.not_hosts.push(h)),
                "after" => parse_filter_day(value).map(|d| values.after = Some(d)),
                "before" => {
                    parse_filter_day(value).map(|d| values.before_end = Some(d + SECONDS_PER_DAY))
                }
                _ => parse_filter_integer(value).map(|n| match name.as_str() {
                    "tracks" => values.tracks = Some(n),
                    "min_tracks" => values.min_tracks = Some(n),
                    "max_tracks" => values.max_tracks = Some(n),
                    "not_tracks" => values.not_tracks.push(n),
                    "min_duration" => values.min_duration = Some(n),
                    _ => values.max_duration = Some(n),
                }),
            };
            if parsed.is_none() {
                return Err(filter_error(
                    "invalid_filter",
                    name,
                    format!("{name} has a value in the wrong form"),
                ));
            }
            continue;
        }
        let phrases = crate::search::text_filter_phrases(value);
        if phrases.is_empty() {
            return Err(filter_error(
                "invalid_filter",
                name,
                format!("{name} has no word"),
            ));
        }
        let (field, list) = match name.as_str() {
            "artist" => (crate::search::TextField::Artist, &mut filters.include),
            "title" => (crate::search::TextField::Title, &mut filters.include),
            "release" => (crate::search::TextField::Release, &mut filters.include),
            "not_artist" => (crate::search::TextField::Artist, &mut filters.exclude),
            "not_title" => (crate::search::TextField::Title, &mut filters.exclude),
            "not_release" => (crate::search::TextField::Release, &mut filters.exclude),
            _ => (crate::search::TextField::Any, &mut filters.exclude),
        };
        list.push(crate::search::TextFilter { field, phrases });
    }

    Ok(filters)
}

// ADR 0126 item 54: a list medium selects the filter row type. A list
// applies filters to `feed` or `publisher` rows. For `all` and person
// feeds, only `not_explicit` applies (ADR 0135 §4).
fn list_filter_types(medium: &str) -> &'static [&'static str] {
    use stophammer_parser::medium_group::{MediumClass, classify};
    match classify(Some(medium)) {
        MediumClass::Publisher => &["publisher"],
        MediumClass::Group(_) => &["feed"],
        MediumClass::Person | MediumClass::NoGroup | MediumClass::Absent => &[],
    }
}

fn parse_list_filters(
    raw: Option<&str>,
    types: &[&str],
) -> Result<Option<crate::search::SearchFilters>, Box<Response>> {
    let pairs: Vec<_> = url::form_urlencoded::parse(raw.unwrap_or_default().as_bytes())
        .into_owned()
        .collect();
    if !pairs
        .iter()
        .any(|(name, _)| SEARCH_FILTERS.iter().any(|f| f.name == name))
    {
        return Ok(None);
    }
    parse_filter_fields(&pairs, Some(types), "this list").map(Some)
}

// ADR 0126 items 58 and 59: read only the records named by the copy.
// One SQL statement reads the kept GUIDs, track counts and dates.
fn filtered_copy_feeds(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    filters: &crate::search::SearchFilters,
    feed_guids: &[String],
    publisher_guids: &[String],
) -> Result<BTreeMap<String, (i64, Option<i64>)>, api::ApiError> {
    let mut values = Vec::new();
    let mut queries = Vec::new();
    for (row_type, guids) in [("feed", feed_guids), ("publisher", publisher_guids)] {
        if guids.is_empty() {
            continue;
        }
        values.push(rusqlite::types::Value::Text(
            serde_json::json!(guids).to_string(),
        ));
        let n = values.len();
        // ADR 0126 item 59: a release must still have the medium and the path
        // that `GET /v1/feeds/recent` reads, as a publisher feed must.
        let medium = if row_type == "publisher" {
            "publisher".to_owned()
        } else {
            default_medium_of(group)
        };
        values.push(rusqlite::types::Value::Text(medium));
        let medium_param = values.len();
        values.push(rusqlite::types::Value::Text(group.name().to_owned()));
        let in_group = db::feed_path_condition("f", values.len());
        let (join, conditions) =
            crate::search::list_filter_conditions(filters, row_type, group, &mut values);
        queries.push(format!(
            "SELECT f.feed_guid, f.episode_count, f.newest_item_at \
             FROM feeds f {join} WHERE f.feed_guid IN (SELECT value FROM json_each(?{n})) \
             AND lower(f.raw_medium) = ?{medium_param} AND {in_group} AND ({conditions})"
        ));
    }
    if queries.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut stmt = conn.prepare(&queries.join(" UNION ALL "))?;
    Ok(stmt
        .query_map(rusqlite::params_from_iter(values), |row| {
            Ok((row.get(0)?, (row.get(1)?, row.get(2)?)))
        })?
        .collect::<Result<_, _>>()?)
}

// ADR 0126 item 59: derive counts and dates without a change to the copy.
fn filtered_artist_rows(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    list: &ArtistNameList,
    filters: &crate::search::SearchFilters,
) -> Result<Vec<ArtistNameRow>, api::ApiError> {
    let releases = list
        .name_releases
        .values()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let publishers = list
        .rows
        .iter()
        .filter_map(|r| r.feed_guid.clone())
        .collect::<Vec<_>>();
    let kept = filtered_copy_feeds(conn, group, filters, &releases, &publishers)?;
    let mut rows = Vec::new();
    for row in &list.rows {
        let mut row = row.clone();
        if let Some(guid) = &row.feed_guid {
            if !kept.contains_key(guid) {
                continue;
            }
        } else {
            let named = list
                .name_releases
                .get(&row.key)
                .into_iter()
                .flatten()
                .filter_map(|guid| kept.get(guid).map(|release| (guid, release)))
                .collect::<Vec<_>>();
            let releases = named
                .iter()
                .map(|(_, release)| *release)
                .collect::<Vec<_>>();
            if releases.is_empty() {
                continue;
            }
            row.release_count = Some(i64::try_from(releases.len()).unwrap_or(i64::MAX));
            let mut counts = BTreeMap::new();
            for (count, _) in &releases {
                *counts.entry(*count).or_insert(0) += 1;
            }
            row.release_track_counts = Some(counts);
            row.newest_release_at = releases.iter().filter_map(|(_, date)| *date).max();
            // ADR 0126 items 30 and 59: the images of the kept releases.
            row.cover_image_urls = Some(name_cover_image_urls(named.iter().map(
                |(guid, (_, date))| {
                    let image = list.release_images.get(*guid).and_then(Option::as_deref);
                    (guid.as_str(), *date, image)
                },
            )));
        }
        rows.push(row);
    }
    Ok(rows)
}

// ADR 0126 items 56 and 58: all routes use the full role set of ADR 0124.
fn resolve_filter_roles(
    state: &api::AppState,
    conn: &rusqlite::Connection,
    group: MediumGroup,
    filters: &mut crate::search::SearchFilters,
) -> Result<(), api::ApiError> {
    if filters.values.role.is_none()
        && filters.values.not_roles.is_empty()
        && filters.values.agreed_role_other_than.is_none()
    {
        return Ok(());
    }
    let list = state.list_copies.artist_names.get(conn, group)?;
    if filters.values.role.is_some() || !filters.values.not_roles.is_empty() {
        filters.values.role_feeds = filters
            .values
            .role
            .as_deref()
            .map(|token| list.feeds_for_role(token).to_vec());
        filters.values.not_role_feeds = filters
            .values
            .not_roles
            .iter()
            .flat_map(|token| list.feeds_for_role(token).iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }
    // ADR 0133 §2 and §3: a row must agree with `role` and with
    // `agreed_role_other_than`, so the two GUID sets intersect.
    if let Some(token) = filters.values.agreed_role_other_than.as_deref() {
        let agreed = list.feeds_with_agreed_role_other_than(token);
        filters.values.role_feeds = Some(match filters.values.role_feeds.take() {
            Some(role_feeds) => role_feeds
                .into_iter()
                .filter(|guid| agreed.contains(guid))
                .collect(),
            None => agreed.into_iter().collect(),
        });
    }
    Ok(())
}

/// Reads the parameters of `GET /v1/search` from the raw query and applies the
/// checks of ADR 0080 §4 in their sequence. The first error is the result.
fn parse_search_request(raw: &str, group: MediumGroup) -> Result<SearchRequest, Box<Response>> {
    const SINGLE: [&str; 8] = [
        "q", "type", "limit", "cursor", "include", "sort", "reverse", "medium",
    ];
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw.as_bytes())
        .into_owned()
        .collect();
    let plain = |message: String| {
        Box::new(
            api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message,
                www_authenticate: None,
            }
            .into_response(),
        )
    };
    let filter_error = |code: &'static str, name: &str, message: String| {
        Box::new(api::search_filter_error_response(code, Some(name), message))
    };

    let single = |name: &str| -> Result<Option<String>, Box<Response>> {
        let mut values = pairs.iter().filter(|(n, _)| n == name).map(|(_, v)| v);
        let first = values.next().cloned();
        if values.next().is_some() {
            return Err(plain(format!("duplicate parameter `{name}`")));
        }
        Ok(first)
    };
    let q = single("q")?.unwrap_or_default();
    let kind = single("type")?;
    // ADR 0100 item 9: a repeated `medium` gives `invalid_filter`, as a
    // repeated positive filter does (operator decision of 2026-11-14).
    let medium_raw = {
        let mut values = pairs.iter().filter(|(n, _)| n == "medium").map(|(_, v)| v);
        let first = values.next().cloned();
        if values.next().is_some() {
            return Err(filter_error(
                "invalid_filter",
                "medium",
                "medium can appear one time".into(),
            ));
        }
        first
    };
    let cursor = single("cursor")?;
    let include = single("include")?;
    let sort_raw = single("sort")?;
    let reverse_raw = single("reverse")?;
    let limit = single("limit")?
        .map(|v| {
            v.parse::<i64>()
                .map_err(|_err| plain("limit is not an integer".into()))
        })
        .transpose()?;

    // Check 1: a name that the node does not know.
    for (name, _) in &pairs {
        if !SINGLE.contains(&name.as_str()) && !SEARCH_FILTERS.iter().any(|f| f.name == name) {
            return Err(filter_error(
                "unsupported_filter",
                name,
                format!("{name} is not a parameter of this node"),
            ));
        }
    }

    if medium_raw.is_some() && matches!(kind.as_deref(), Some("track" | "publisher" | "person")) {
        return Err(filter_error(
            "unsupported_filter",
            "medium",
            format!(
                "medium is not supported for type={}",
                kind.as_deref().unwrap_or_default()
            ),
        ));
    }

    // Check 2: a filter that the type of the request does not apply. A
    // request with no `type` needs `feed` and `track` to apply it. A value of
    // `type` that is not an entity type gives its own error later.
    let types: &[&str] = match kind.as_deref() {
        None => &["feed", "track"],
        Some("feed") => &["feed"],
        Some("track") => &["track"],
        Some("publisher") => &["publisher"],
        Some("person") => &["person"],
        Some(_) => &[],
    };
    let types = (!types.is_empty()).then_some(types);
    let scope = kind.as_deref().map_or_else(
        || "a request with no type".to_owned(),
        |k| format!("type={k}"),
    );
    check_filter_types(&pairs, types, &scope)?;

    // ADR 0110 §6.5: the mediums of the path are the mediums of its group.
    let [main_medium, list_medium] = group.mediums() else {
        unreachable!("each group has two mediums")
    };
    let medium = match medium_raw.as_deref() {
        None => crate::search::FeedMediumScope::default_of(group),
        Some(value) => {
            let (mut main, mut list) = (false, false);
            for item in value.split(',') {
                if item == *main_medium {
                    main = true;
                } else if item == *list_medium {
                    list = true;
                } else {
                    return Err(filter_error(
                        "invalid_filter",
                        "medium",
                        format!(
                            "medium accepts {main_medium} and {list_medium}, separated by commas"
                        ),
                    ));
                }
            }
            crate::search::FeedMediumScope { main, list, group }
        }
    };

    let filters = parse_filter_fields(&pairs, types, &scope)?;

    // Check 4: no word in `q`. ADR 0080 §4 and §6: a request with a positive
    // filter runs as a search with no `q`. ADR 0123 §1: a request with an
    // exclusion also runs. Any other request gives this code.
    if crate::search::fts5_query_from_words(&q).is_empty()
        && !filters.has_positive()
        && filters.exclusion_count() == 0
    {
        return Err(Box::new(api::search_filter_error_response(
            "missing_positive_term",
            None,
            "q has no word",
        )));
    }

    // Check 5 (ADR 0084 §5): `sort` and `reverse`. These checks run after
    // the checks of ADR 0080 §4, so `missing_positive_term` stays first.
    let has_word = !crate::search::fts5_query_from_words(&q).is_empty();
    let sort = sort_raw
        .as_deref()
        .map(|value| {
            SearchSort::parse(value).ok_or_else(|| {
                filter_error(
                    "unsupported_sort",
                    "sort",
                    "sort accepts only relevance, name and date".into(),
                )
            })
        })
        .transpose()?;
    // ADR 0084 §5: a bad `reverse` has the code of a bad `sort`, and `filter`
    // names `reverse`.
    let reverse = match reverse_raw.as_deref() {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => {
            return Err(filter_error(
                "unsupported_sort",
                "reverse",
                "reverse accepts only true and false".into(),
            ));
        }
    };
    if sort == Some(SearchSort::Relevance) && !has_word {
        return Err(filter_error(
            "relevance_needs_word",
            "sort",
            "sort=relevance needs a word in q".into(),
        ));
    }
    let effective_sort = sort.unwrap_or(if has_word {
        SearchSort::Relevance
    } else {
        SearchSort::Date
    });
    if effective_sort == SearchSort::Relevance && reverse {
        return Err(filter_error(
            "relevance_cannot_reverse",
            "reverse",
            "reverse=true is not possible with the sort relevance".into(),
        ));
    }

    Ok(SearchRequest {
        q,
        kind,
        medium,
        limit,
        cursor,
        include,
        filters,
        sort,
        effective_sort,
        reverse,
    })
}

// Issue-SEARCH-KEYSET — 2026-03-14
async fn handle_search(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    RawQuery(raw): RawQuery,
) -> Result<Response, api::ApiError> {
    let params = match parse_search_request(raw.as_deref().unwrap_or(""), group) {
        Ok(params) => params,
        Err(response) => return Ok(*response),
    };
    let q = params.q.clone();
    let kind = params.kind.clone();
    let medium = params.medium;
    let mut filters = params.filters.clone();
    // The log holds the length of `q`, not its text, because the text can be
    // private data (Operator choice of 2026-11-17, research request of
    // 2026-10-23, priority 4).
    tracing::info!(q_chars = q.chars().count(), kind = ?kind, "search query received");
    // Issue-NEGATIVE-LIMIT — 2026-03-15
    let limit = params.limit.unwrap_or(20).clamp(1, SEARCH_LIMIT_MAX);
    // ADR 0076 §3: the link facts of a `publisher` row, only with the
    // include.
    let include_link_facts = params.includes("link_facts");

    // ADR 0080 §6: a request with no word in `q` is a search by date.
    let has_word = !crate::search::fts5_query_from_words(&q).is_empty();
    // ADR 0084 §4 and §9: the plan gives the query form and the cursor form.
    let reverse = params.reverse;
    let plan = SearchPlan::of(params.effective_sort, has_word, reverse);
    let by_date = plan == SearchPlan::LegacyDate;

    // Issue-SEARCH-KEYSET — 2026-03-14
    // Parse keyset cursor: base64(f64_bits_as_decimal \0 rowid_as_decimal).
    // The f64 rank is encoded via `f64::to_bits()` for a lossless round-trip.
    // ADR 0080 §6: the cursor of a search by date is `d<date>\0<rowid>`, where
    // `<date>` is empty for a row with no date. The `d` tells the two forms
    // apart, and each form gives 400 on the other search.
    // ADR 0084 §9: these two forms are the cursors of the default sort. A
    // keyed search has the cursor of `decode_search_key_cursor`, and each of
    // the two groups gives 400 on the other.
    let mut date_cursor: Option<(Option<i64>, i64)> = None;
    let mut key_cursor: Option<crate::search::KeyCursor> = None;
    let (cursor_rank, cursor_rowid) = if let Some(ref cursor_str) = params.cursor {
        if let SearchPlan::Keyed(sort) = plan {
            key_cursor = Some(decode_search_key_cursor(cursor_str, sort, reverse)?);
            (None, None)
        } else if cursor_str.starts_with(SEARCH_CURSOR_MARK) {
            return Err(search_cursor_error(
                "cursor sort or direction differs from the request (ADR 0084 section 9)",
            ));
        } else {
            let decoded = decode_cursor(cursor_str)?;
            let parts: Vec<&str> = decoded.splitn(2, '\0').collect();
            if parts.len() != 2 || parts[0].starts_with('d') != by_date {
                return Err(api::ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "invalid cursor format".into(),
                    www_authenticate: None,
                });
            }
            let rowid: i64 = parts[1].parse().map_err(|_err| api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message: "invalid cursor rowid".into(),
                www_authenticate: None,
            })?;
            if by_date {
                let date = match parts[0].trim_start_matches('d') {
                    "" => None,
                    text => Some(text.parse::<i64>().map_err(|_err| api::ApiError {
                        status: StatusCode::BAD_REQUEST,
                        message: "invalid cursor timestamp".into(),
                        www_authenticate: None,
                    })?),
                };
                date_cursor = Some((date, rowid));
                (None, None)
            } else {
                let rank_bits: u64 = parts[0].parse().map_err(|_err| api::ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "invalid cursor rank".into(),
                    www_authenticate: None,
                })?;
                let rank = f64::from_bits(rank_bits);
                if rank.is_nan() || rank.is_infinite() {
                    return Err(api::ApiError {
                        status: StatusCode::BAD_REQUEST,
                        message: "invalid cursor rank: non-finite value".into(),
                        www_authenticate: None,
                    });
                }
                (Some(rank), Some(rowid))
            }
        }
    } else {
        (None, None)
    };

    let pool = state.db.clone();
    let state2 = Arc::clone(&state);
    // Issue-WAL-POOL — 2026-03-14: use reader pool for search
    let results = tokio::task::spawn_blocking(move || {
        let conn = pool.reader()?;
        resolve_filter_roles(&state2, &conn, group, &mut filters)
            .map_err(|error| db::DbError::Other(error.message))?;
        if by_date {
            return match kind.as_deref() {
                None | Some("feed" | "track" | "publisher" | "person") => {
                    crate::search::search_by_date_with_medium(
                        &conn,
                        &filters,
                        kind.as_deref(),
                        Some(medium),
                        limit + 1,
                        date_cursor,
                    )
                    .map(|rows| {
                        rows.into_iter()
                            .map(|row| crate::search::KeyedSearchResult {
                                result: row.result,
                                key: row.date.map(crate::search::SortValue::Date),
                            })
                            .collect()
                    })
                }
                Some(other) => Err(db::DbError::Other(format!(
                    "unsupported search type filter: {other}"
                ))),
            };
        }
        // ADR 0084 §2 and §3: one query form for `name` and `date`, with the
        // direction, with a word and with no word.
        if let SearchPlan::Keyed(sort) = plan {
            return match kind.as_deref() {
                None | Some("feed" | "track" | "publisher" | "person") => {
                    crate::search::search_sorted_with_medium(
                        &conn,
                        &q,
                        &filters,
                        kind.as_deref(),
                        Some(medium),
                        (sort, reverse),
                        limit + 1,
                        key_cursor.as_ref(),
                    )
                }
                Some(other) => Err(db::DbError::Other(format!(
                    "unsupported search type filter: {other}"
                ))),
            };
        }
        let found = match kind.as_deref() {
            None | Some("feed" | "track" | "publisher" | "person") => {
                crate::search::search_filtered_with_medium(
                    &conn,
                    &q,
                    &filters,
                    kind.as_deref(),
                    medium,
                    limit + 1,
                    cursor_rank,
                    cursor_rowid,
                )
            }
            Some(other) => Err(db::DbError::Other(format!(
                "unsupported search type filter: {other}"
            ))),
        };
        // A rank search has no sort key.
        found.map(|rows| {
            rows.into_iter()
                .map(|result| crate::search::KeyedSearchResult { result, key: None })
                .collect()
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })?
    // ADR 0078 §5: an FTS5 error gives 400 with a fixed message. The log
    // keeps the SQLite text.
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("unsupported search type filter:") {
            api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message: msg,
                www_authenticate: None,
            }
        } else if msg.contains("fts5: syntax error") || msg.contains("fts5:") {
            tracing::warn!(error = %msg, "search query rejected by FTS5");
            api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message: "invalid search query".into(),
                www_authenticate: None,
            }
        } else {
            api::ApiError::from(e)
        }
    })?;

    let has_more = results.len() > usize::try_from(limit).unwrap_or(0);

    // Issue-SEARCH-KEYSET — 2026-03-14
    // Encode keyset cursor from the last result's (effective_rank, rowid).
    // ADR 0080 §6: a search by date encodes the date and the rowid instead.
    let next_cursor = if has_more {
        let limit_usize = usize::try_from(limit).unwrap_or(0);
        results
            .get(limit_usize.saturating_sub(1))
            .map(|r| match plan {
                SearchPlan::LegacyDate => {
                    let date = match r.key {
                        Some(crate::search::SortValue::Date(d)) => d.to_string(),
                        _ => String::new(),
                    };
                    encode_cursor(&format!("d{date}\0{}", r.result.rowid))
                }
                SearchPlan::Rank => {
                    let rank_bits = r.result.effective_rank.to_bits();
                    encode_cursor(&format!("{}\0{}", rank_bits, r.result.rowid))
                }
                SearchPlan::Keyed(sort) => encode_search_key_cursor(
                    sort,
                    reverse,
                    &crate::search::KeyCursor {
                        key: r.key.clone(),
                        rowid: r.result.rowid,
                    },
                ),
            })
    } else {
        None
    };

    let limited_results: Vec<_> = results
        .into_iter()
        .take(usize::try_from(limit).unwrap_or(0))
        .collect();
    let explicit_sort = params.sort;
    let pool = state.db.clone();
    let data =
        tokio::task::spawn_blocking(move || -> Result<Vec<SearchResponseItem>, api::ApiError> {
            let conn = pool.reader().map_err(api::ApiError::from)?;
            limited_results
                .into_iter()
                .map(|keyed| {
                    // ADR 0084 §10: the value of the sort, only when the
                    // request sends that sort.
                    let sort_name = match (explicit_sort, &keyed.key) {
                        (Some(SearchSort::Name), Some(crate::search::SortValue::Text(t))) => {
                            Some(t.clone())
                        }
                        _ => None,
                    };
                    let sort_date = match (explicit_sort, &keyed.key) {
                        (Some(SearchSort::Date), Some(crate::search::SortValue::Date(d))) => {
                            Some(*d)
                        }
                        _ => None,
                    };
                    let r = keyed.result;
                    let (entity_id, feed_guid, href) = match (
                        r.entity_type.as_str(),
                        db::parse_canonical_track_entity_id(&r.entity_id),
                    ) {
                        ("track", Some((feed_guid, track_guid))) => {
                            let href = Some(group_track_href(group, &feed_guid, &track_guid));
                            (track_guid, Some(feed_guid), href)
                        }
                        _ => (r.entity_id.clone(), None, None),
                    };
                    let mut summary = SearchSummary::default();
                    if r.entity_type == "track" {
                        if let Some(feed_guid) = feed_guid.as_deref()
                            && let Some(row) =
                                get_track_row_for_feed(&conn, group, feed_guid, &entity_id)?
                        {
                            summary.explicit = Some(row.explicit);
                            summary.title = Some(row.title);
                            summary.feed_title = Some(row.feed_title);
                            summary.track_image_url = row.track_image_url;
                            summary.feed_image_url = row.feed_image_url;
                            summary.pub_date = row.pub_date;
                            summary.track_artist = row.track_artist;
                            summary.duration_secs = row.duration_secs;
                        }
                    } else {
                        summary = feed_search_summary(&conn, &entity_id)?;
                    }
                    let include_feed_summary = matches!(
                        r.entity_type.as_str(),
                        "feed" | "publisher" | "playlist" | "person"
                    );

                    // ADR 0076 §3: a `publisher` row gives its link facts
                    // with the include, calculated as a list row does. A
                    // `feed` row and a `track` row give none of them.
                    let (
                        two_way_link_count,
                        one_way_link_count,
                        cover_image_urls,
                        two_way_playlist_link_count,
                        stated_rels,
                        agreed_roles,
                        confirmed_release_artists,
                        first_named_count,
                        release_track_counts,
                    ) = if include_link_facts && r.entity_type == "publisher" {
                        let facts = link_facts(&load_publisher(&conn, group, &entity_id)?);
                        (
                            Some(facts.two_way_link_count),
                            Some(facts.one_way_link_count),
                            Some(facts.cover_image_urls),
                            Some(facts.two_way_playlist_link_count),
                            Some(facts.stated_rels),
                            Some(facts.agreed_roles),
                            Some(facts.confirmed_release_artists),
                            Some(facts.first_named_count),
                            Some(facts.release_track_counts),
                        )
                    } else {
                        (None, None, None, None, None, None, None, None, None)
                    };

                    let (npubs, websites) = if r.entity_type == "person" {
                        (
                            Some(
                                db::get_source_entity_ids_for_entity(&conn, "feed", &entity_id)?
                                    .into_iter()
                                    .filter(|id| id.scheme == "nostr_npub")
                                    .map(|id| id.value)
                                    .collect(),
                            ),
                            Some(
                                db::get_source_entity_links_for_entity(&conn, "feed", &entity_id)?
                                    .into_iter()
                                    .filter(|link| {
                                        link.link_type == "website"
                                            && web_link_for_read(&link.url).0.is_some()
                                    })
                                    .map(|link| link.url)
                                    .collect(),
                            ),
                        )
                    } else {
                        (None, None)
                    };
                    let (two_way_link_count, one_way_link_count) =
                        if include_link_facts && r.entity_type == "person" {
                            let links = load_credit_links(&conn, group, &entity_id)?;
                            let both = links
                                .iter()
                                .filter(|link| {
                                    link.entity_feed_guid.as_deref() == Some(entity_id.as_str())
                                        && link.half_a.is_some()
                                        && link.half_b.is_some()
                                })
                                .count();
                            let only_b = links
                                .iter()
                                .filter(|link| {
                                    link.entity_feed_guid.as_deref() == Some(entity_id.as_str())
                                        && link.half_a.is_none()
                                        && link.half_b.is_some()
                                })
                                .count();
                            (
                                Some(i64::try_from(both).unwrap_or(i64::MAX)),
                                Some(i64::try_from(only_b).unwrap_or(i64::MAX)),
                            )
                        } else {
                            (two_way_link_count, one_way_link_count)
                        };
                    Ok(SearchResponseItem {
                        explicit: summary.explicit,
                        npubs,
                        websites,
                        entity_type: if r.entity_type == "playlist" {
                            "feed".to_owned()
                        } else {
                            r.entity_type
                        },
                        entity_id,
                        rank: r.rank,
                        quality_score: r.quality_score,
                        feed_guid,
                        href,
                        title: summary.title,
                        feed_title: summary.feed_title,
                        // ADR 0054 §4: a search summary image from RSS
                        // reaches the client only when it is a web URL.
                        track_image_url: web_url_or_none(summary.track_image_url.as_deref()),
                        feed_image_url: web_url_or_none(summary.feed_image_url.as_deref()),
                        pub_date: summary.pub_date,
                        release_artist: summary.release_artist,
                        release_artist_source: summary.release_artist_source,
                        episode_count: summary.episode_count,
                        medium: include_feed_summary.then_some(summary.medium),
                        release_kind: include_feed_summary.then_some(summary.release_kind),
                        newest_item_at: include_feed_summary.then_some(summary.newest_item_at),
                        track_artist: summary.track_artist,
                        duration_secs: summary.duration_secs,
                        two_way_link_count,
                        one_way_link_count,
                        cover_image_urls,
                        two_way_playlist_link_count,
                        stated_rels,
                        agreed_roles,
                        confirmed_release_artists,
                        first_named_count,
                        release_track_counts,
                        sort_name,
                        sort_date,
                    })
                })
                .collect()
        })
        .await
        .map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("internal task panic: {e}"),
            www_authenticate: None,
        })??;

    Ok(Json(QueryResponse {
        data,
        pagination: Pagination {
            cursor: next_cursor,
            has_more,
        },
        meta: meta(&state),
    })
    .into_response())
}

// ── GET /v1/feeds/by-url ─────────────────────────────────────────────────────

/// The longest `url` that `GET /v1/feeds/by-url` reads (ADR 0088 §1).
pub(crate) const FEED_URL_MAX_LEN: usize = 2048;

#[derive(Debug, Deserialize)]
pub struct FeedByUrlQuery {
    url: Option<String>,
}

/// How a URL names a feed (ADR 0088 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum FeedUrlMatchKind {
    /// The `feed_url` of the feed.
    FeedUrl,
    /// The URL of a copy of the feed (ADR 0058).
    Copy,
    /// A URL that gave the GUID of the feed at an earlier ingest (ADR 0049 §1).
    ObservedUrl,
}

/// The item of `GET /v1/feeds/by-url` (ADR 0088 §3).
#[derive(Debug, Serialize, ToSchema)]
struct FeedUrlMatch {
    feed_guid: String,
    /// The path of the feed read.
    href: String,
    #[serde(rename = "match")]
    match_kind: FeedUrlMatchKind,
    /// The stored URL that matched.
    matched_url: String,
}

/// ADR 0088 §1: the URL forms that `input` can name, in the sequence of the
/// lookup. The first form is the text as given, with no white space at each
/// end. Then come the parsed URL with no fragment, the other one of `http`
/// and `https`, and the same two with the trailing slash of the path added or
/// removed. The last form is the Wavlake music URL of a short Wavlake URL
/// (ADR 0088 §1a). Gives `None` for a value that is not an absolute `http` or
/// `https` URL of at most [`FEED_URL_MAX_LEN`] bytes, or that holds a user
/// name or a password.
fn feed_url_forms(input: &str) -> Option<Vec<String>> {
    let input = input.trim();
    if input.is_empty() || input.len() > FEED_URL_MAX_LEN {
        return None;
    }
    let mut url = url::Url::parse(input).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_fragment(None);
    let mut other = url.clone();
    other
        .set_scheme(if url.scheme() == "https" {
            "http"
        } else {
            "https"
        })
        .ok()?;
    let mut parsed = vec![url, other];
    let path = parsed[0].path().to_owned();
    if path != "/" {
        let toggled = path
            .strip_suffix('/')
            .map_or_else(|| format!("{path}/"), str::to_owned);
        for index in 0..2 {
            let mut form = parsed[index].clone();
            form.set_path(&toggled);
            parsed.push(form);
        }
    }
    let wavlake = wavlake_music_form(&parsed[0]);
    let mut forms = vec![input.to_owned()];
    for form in parsed.into_iter().map(String::from).chain(wavlake) {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    Some(forms)
}

/// ADR 0088 §1a: the music URL `https://wavlake.com/feed/music/<uuid>` for a
/// short Wavlake URL `wavlake.com/feed/<uuid>`, with the query string kept.
/// Gives `None` for each other URL.
fn wavlake_music_form(url: &url::Url) -> Option<String> {
    if url.host_str() != Some("wavlake.com") {
        return None;
    }
    let id = url.path().strip_prefix("/feed/")?;
    let id = id.strip_suffix('/').unwrap_or(id);
    if id.len() != 36 {
        return None;
    }
    uuid::Uuid::try_parse(id).ok()?;
    let mut music = url.clone();
    music.set_scheme("https").ok()?;
    music.set_path(&format!("/feed/music/{id}"));
    Some(music.into())
}

/// The result of `GET /v1/feeds/by-url` before it becomes a response.
enum FeedByUrlOutcome {
    Found(FeedUrlMatch),
    Superseded { superseded_by: String },
    NotFound,
}

/// ADR 0088 §2: looks up each form in sequence. For one form, the
/// `feed_url` of a feed comes first, then a copy URL, then an observed URL.
/// A match whose feed the node no longer holds gives the GUID that replaced
/// it, when one did. Otherwise the lookup goes on to the next match.
fn find_feed_by_url(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    forms: &[String],
) -> Result<FeedByUrlOutcome, api::ApiError> {
    const LOOKUPS: [(FeedUrlMatchKind, &str); 3] = [
        (
            FeedUrlMatchKind::FeedUrl,
            "SELECT feed_guid FROM feeds WHERE feed_url = ?1",
        ),
        (
            FeedUrlMatchKind::Copy,
            "SELECT feed_guid FROM feed_copies WHERE url = ?1 ORDER BY first_seen, feed_guid",
        ),
        (
            FeedUrlMatchKind::ObservedUrl,
            "SELECT feed_guid FROM feed_url_observations WHERE url = ?1",
        ),
    ];
    let mut superseded_by = None;
    for form in forms {
        for (kind, sql) in LOOKUPS {
            let mut stmt = conn.prepare_cached(sql)?;
            let guids = stmt
                .query_map(params![form], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for feed_guid in guids {
                // ADR 0110 §6.2: a feed of another group is a feed that the
                // node does not hold.
                if db::feed_in_group(conn, group, &feed_guid)? {
                    return Ok(FeedByUrlOutcome::Found(FeedUrlMatch {
                        href: format!("{}/feeds/{feed_guid}", group_path_prefix(group)),
                        feed_guid,
                        match_kind: kind,
                        matched_url: form.clone(),
                    }));
                }
                if superseded_by.is_none() {
                    superseded_by = self::superseded_by(conn, group, &feed_guid)?;
                }
            }
        }
    }
    Ok(
        superseded_by.map_or(FeedByUrlOutcome::NotFound, |superseded_by| {
            FeedByUrlOutcome::Superseded { superseded_by }
        }),
    )
}

async fn handle_get_feed_by_url(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<FeedByUrlQuery>,
) -> Result<Response, api::ApiError> {
    let Some(forms) = params.url.as_deref().and_then(feed_url_forms) else {
        return Err(api::ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "url must be an absolute http or https URL of at most {FEED_URL_MAX_LEN} bytes"
            ),
            www_authenticate: None,
        });
    };
    let state2 = Arc::clone(&state);
    let outcome = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        find_feed_by_url(&conn, group, &forms)
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    match outcome {
        FeedByUrlOutcome::Found(data) => Ok(Json(QueryResponse {
            data,
            pagination: Pagination {
                cursor: None,
                has_more: false,
            },
            meta: meta(&state),
        })
        .into_response()),
        FeedByUrlOutcome::NotFound => Err(api::ApiError {
            status: StatusCode::NOT_FOUND,
            message: "feed not found".into(),
            www_authenticate: None,
        }),
        FeedByUrlOutcome::Superseded { superseded_by } => Ok((
            StatusCode::NOT_FOUND,
            Json(FeedSupersededBody {
                error: "feed not found".into(),
                superseded_by,
            }),
        )
            .into_response()),
    }
}

// ── GET /v1/node/capabilities ───────────────────────────────────────────────

#[derive(Debug, Serialize, ToSchema)]
struct CapabilitiesResponse {
    api_version: &'static str,
    node_pubkey: String,
    capabilities: Vec<&'static str>,
    entity_types: Vec<&'static str>,
    include_params: HashMap<&'static str, Vec<&'static str>>,
    /// ADR 0080 §7: the filter names of `GET /v1/search` for each type.
    search_filters: BTreeMap<&'static str, Vec<&'static str>>,
    /// ADR 0126 item 61: accepted filter fields for each list and row type.
    list_filters: BTreeMap<&'static str, BTreeMap<&'static str, Vec<&'static str>>>,
    feed_problem_kinds: Vec<&'static str>,
    medium_groups: Vec<&'static str>,
    /// ADR 0131 §1: the source of the running build (AGPL-3.0 section 13).
    source: SourceOffer,
}

/// The source URL and the build values of the running node (ADR 0131 §1).
#[derive(Debug, Serialize, ToSchema)]
struct SourceOffer {
    url: &'static str,
    license: &'static str,
    version: &'static str,
    git_revision: Option<&'static str>,
}

impl SourceOffer {
    const fn of_build() -> Self {
        let build = crate::BUILD_INFO;
        Self {
            url: crate::SOURCE_URL,
            license: env!("CARGO_PKG_LICENSE"),
            version: build.version,
            git_revision: build.git_revision,
        }
    }
}

// ADR 0126 item 61: the capability map uses the same applicability table.
pub(crate) fn list_filter_capabilities()
-> BTreeMap<&'static str, BTreeMap<&'static str, Vec<&'static str>>> {
    [
        ("feeds/recent", &["feed", "publisher"][..]),
        ("feeds/by-name", &["feed", "publisher"][..]),
        ("feeds/playlist-publishers", &["publisher"][..]),
        ("artist-names", &["feed", "publisher"][..]),
        ("live-items", &["feed"][..]),
        ("recent-tracks", &["track"][..]),
        ("tracks", &["track"][..]),
    ]
    .into_iter()
    .map(|(route, types)| {
        let by_type = types
            .iter()
            .map(|&row_type| {
                let fields = SEARCH_FILTERS
                    .iter()
                    .filter(|f| {
                        if route == "tracks" {
                            f.name == "not_explicit"
                        } else if route == "artist-names" {
                            types.iter().all(|t| f.applies_to(t))
                        } else {
                            f.applies_to(row_type)
                        }
                    })
                    .map(|f| f.name)
                    .collect();
                (row_type, fields)
            })
            .collect();
        (route, by_type)
    })
    .collect()
}

async fn handle_capabilities(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
) -> impl IntoResponse {
    // HitIt request 3: this reads `FEED_INCLUDES` and `TRACK_INCLUDES`, the
    // same lists the include parsing of each route reads.
    let mut include_params = HashMap::new();
    include_params.insert("feed", FEED_INCLUDES.to_vec());
    include_params.insert("track", TRACK_INCLUDES.to_vec());
    include_params.insert("track_list", TRACK_LIST_INCLUDES.to_vec());
    if !podcast_plays_allowed(group, &state.groups) {
        for names in include_params.values_mut() {
            names.retain(|name| *name != "podcast_plays");
        }
    }
    // ADR 0068 §1: the include names of `GET /v1/feeds/recent`.
    include_params.insert("feed_list", FEED_LIST_INCLUDES.to_vec());
    // ADR 0071 §2: the include names of `GET /v1/artist-names`.
    include_params.insert("artist_list", ARTIST_NAME_INCLUDES.to_vec());
    // ADR 0076 §3: the include names of `GET /v1/search`.
    include_params.insert("search", SEARCH_INCLUDES.to_vec());
    // ADR 0080 §7: the filter names of `GET /v1/search`, from `SEARCH_FILTERS`,
    // the table that the handler reads.
    let search_filters = ["feed", "track", "publisher", "person"]
        .into_iter()
        .map(|entity_type| {
            let names = SEARCH_FILTERS
                .iter()
                .filter(|f| f.applies_to(entity_type))
                .map(|f| f.name)
                .collect();
            (entity_type, names)
        })
        .collect();
    let mut capabilities = vec![
        "query",
        "search",
        "sync",
        "push",
        "name_lists",
        "sort",
        "feed_by_url",
        "artist_newest",
        "artist_role_filter",
        "publisher_row_date",
        // ADR 0126 item 49.
        "publisher_row_release_date",
        "artist_row_release_artist",
        "release_track_counts",
        "search_feed_summary",
        "playlist_links",
        "search_medium",
        // ADR 0123 §1 and §2.
        "search_exclusion_only",
        "host_list",
        // ADR 0124 §5.
        "search_role_filter",
        // ADR 0127 §5.
        "track_batch",
        // ADR 0128 §7.
        "recent_tracks",
        "person_feeds",
        "feed_problems",
    ];
    if podcast_plays_allowed(group, &state.groups) {
        capabilities.push("podcast_plays");
    }
    Json(CapabilitiesResponse {
        api_version: "v1",
        node_pubkey: state.node_pubkey_hex.clone(),
        // ADR 0070 §6: `name_lists` names the two routes that give an
        // identity one row in sort-key order. ADR 0084 §11: `sort` comes
        // last. It tells a client that `reverse` and the search `sort` exist.
        capabilities,
        // ADR 0071 §5: `type=publisher` finds a publisher feed by a word of
        // its title.
        entity_types: vec!["feed", "track", "publisher", "person"],
        include_params,
        search_filters,
        list_filters: list_filter_capabilities(),
        feed_problem_kinds: crate::problems::KINDS.to_vec(),
        medium_groups: state
            .groups
            .held_groups()
            .into_iter()
            .map(MediumGroup::name)
            .collect(),
        source: SourceOffer::of_build(),
    })
}

// ── GET /v1/peers ───────────────────────────────────────────────────────────

async fn handle_get_peers(
    State(state): State<Arc<api::AppState>>,
) -> Result<impl IntoResponse, api::ApiError> {
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        // Mutex safety compliant — 2026-03-12
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let mut stmt = conn.prepare(
            "SELECT node_pubkey, node_url, last_push_at FROM peer_nodes ORDER BY node_pubkey",
        )?;
        let peers: Vec<PeerResponse> = stmt
            .query_map([], |row| {
                Ok(PeerResponse {
                    node_pubkey: row.get(0)?,
                    node_url: row.get(1)?,
                    last_push_at: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok::<_, api::ApiError>(peers)
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;
    Ok(Json(result))
}

// ── GET /v1/publishers ────────────────────────────────────────────────────────

async fn handle_publisher_search(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<PublisherSearchQuery>,
) -> Result<impl IntoResponse, api::ApiError> {
    let case_sensitive = params.case_sensitive();
    let q = params.q.unwrap_or_default();
    let limit = params.limit.unwrap_or(20).clamp(1, SEARCH_LIMIT_MAX);
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let publisher_match = if case_sensitive {
            "(?1 = '' OR instr(publisher, ?1) > 0)"
        } else {
            "publisher LIKE ?1 ESCAPE '\\' COLLATE NOCASE"
        };
        let match_arg = if case_sensitive {
            q
        } else {
            like_contains_pattern(&q)
        };
        let mut stmt = conn.prepare(&format!(
            "SELECT publisher, COUNT(*) as feed_count \
             FROM feeds \
             WHERE publisher IS NOT NULL AND publisher != '' \
               AND lower(raw_medium) = ?3 \
               AND {in_group} \
               AND {publisher_match} \
             GROUP BY publisher \
             ORDER BY feed_count DESC, publisher ASC \
             LIMIT ?2",
            in_group = db::feed_group_condition("feeds", 4)
        ))?;
        // musicindex request 4: read one row past `limit`, so `has_more`
        // states the truth. This route gives no cursor.
        let mut rows: Vec<(String, i64)> = stmt
            .query_map(
                params![match_arg, limit + 1, default_medium_of(group), group.name()],
                |row| {
                let publisher_text: String = row.get(0)?;
                let feed_count: i64 = row.get(1)?;
                Ok((publisher_text, feed_count))
            }
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let has_more = rows.len() > usize::try_from(limit).unwrap_or(0);
        rows.truncate(usize::try_from(limit).unwrap_or(0));
        let items: Vec<PublisherSearchItem> = rows
            .into_iter()
            .map(|(publisher_text, feed_count)| {
                // Count tracks for this publisher. ADR 0110 Context: the
                // count reads only the tracks of the group of the path.
                let track_count: i64 = conn
                    .query_row(
                        &format!(
                            "SELECT COUNT(*) FROM tracks t JOIN feeds f ON f.feed_guid = t.feed_guid \
                             WHERE t.publisher = ?1 AND {} AND (?3 != 'podcast' OR t.hidden = 0)",
                            db::feed_group_condition("f", 2)
                        ),
                        params![publisher_text, group.name(), group.name()],
                        |row| row.get(0),
                    )
                    .unwrap_or(0);
                PublisherSearchItem {
                    publisher_text,
                    feed_count,
                    track_count,
                }
            })
            .collect();
        Ok::<_, api::ApiError>(QueryResponse {
            data: items,
            pagination: Pagination {
                cursor: None,
                has_more,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;
    Ok(Json(result))
}

// ── GET /v1/publishers/{publisher} ────────────────────────────────────────────

async fn handle_publisher_detail(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Path(publisher): Path<String>,
    Query(params): Query<PublisherDetailQuery>,
) -> Result<impl IntoResponse, api::ApiError> {
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let limit = params.capped_limit();
        let publisher_text = publisher.clone();
        let (feed_match, track_match, match_arg) = if params.case_sensitive() {
            (
                "instr(publisher, ?1) > 0",
                "instr(t.publisher, ?1) > 0",
                publisher,
            )
        } else {
            (
                "publisher LIKE ?1 ESCAPE '\\' COLLATE NOCASE",
                "t.publisher LIKE ?1 ESCAPE '\\' COLLATE NOCASE",
                like_contains_pattern(&publisher),
            )
        };

        let mut fstmt = conn.prepare(&format!(
            "SELECT feed_guid, feed_url, title, image_url, episode_count, raw_medium \
             FROM feeds WHERE {feed_match} \
             AND lower(raw_medium) = ?3 \
             AND {in_group} \
             ORDER BY newest_item_at DESC LIMIT ?2",
            in_group = db::feed_group_condition("feeds", 4)
        ))?;
        let default_medium = default_medium_of(group);
        let feeds: Vec<PublisherFeedSummary> = fstmt
            .query_map(
                params![match_arg, limit, default_medium, group.name()],
                |row| {
                    // ADR 0054 §4: a feed image from RSS reaches the client only
                    // when it is a web URL.
                    let image_url: Option<String> = row.get(3)?;
                    Ok(PublisherFeedSummary {
                        feed_guid: row.get(0)?,
                        feed_url: row.get(1)?,
                        title: row.get(2)?,
                        image_url: web_url_or_none(image_url.as_deref()),
                        episode_count: row.get(4)?,
                        raw_medium: row.get(5)?,
                    })
                },
            )?
            .collect::<Result<_, _>>()?;

        let mut tstmt = conn.prepare(&format!(
            "SELECT t.track_guid, t.feed_guid, t.title, COALESCE(t.image_url, f.image_url), \
             t.duration_secs, t.track_number, t.image_url, f.image_url \
             FROM tracks t JOIN feeds f ON f.feed_guid = t.feed_guid \
             WHERE {track_match} \
             AND lower(f.raw_medium) = ?3 \
             AND (?4 != 'podcast' OR t.hidden = 0) \
             AND {in_group} \
             ORDER BY t.pub_date DESC LIMIT ?2",
            in_group = db::feed_group_condition("f", 4)
        ))?;
        let tracks: Vec<PublisherTrackSummary> = tstmt
            .query_map(
                params![match_arg, limit, default_medium, group.name()],
                |row| {
                    // ADR 0054 §4: a track or feed image from RSS reaches the
                    // client only when it is a web URL.
                    let image_url: Option<String> = row.get(3)?;
                    let track_image_url: Option<String> = row.get(6)?;
                    let feed_image_url: Option<String> = row.get(7)?;
                    Ok(PublisherTrackSummary {
                        track_guid: row.get(0)?,
                        feed_guid: row.get(1)?,
                        title: row.get(2)?,
                        image_url: web_url_or_none(image_url.as_deref()),
                        duration_secs: row.get(4)?,
                        track_number: row.get(5)?,
                        track_image_url: web_url_or_none(track_image_url.as_deref()),
                        feed_image_url: web_url_or_none(feed_image_url.as_deref()),
                    })
                },
            )?
            .collect::<Result<_, _>>()?;

        Ok::<_, api::ApiError>(QueryResponse {
            data: PublisherDetailResponse {
                publisher_text,
                feeds,
                tracks,
            },
            pagination: Pagination {
                cursor: None,
                has_more: false,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;
    Ok(Json(result))
}

// ── GET /v1/publisher-links/stats ───────────────────────────────────────────

/// The counts `GET /v1/publisher-links/stats` gives (ADR 0049 §8, plan
/// decision 9). `listed_links` is the sum of the other three fields.
#[derive(Debug, Serialize, ToSchema)]
struct PublisherLinkStatsResponse {
    listed_links: i64,
    resolved_by_guid: i64,
    resolved_by_feed_url: i64,
    unresolved: i64,
}

impl From<db::PublisherLinkStats> for PublisherLinkStatsResponse {
    fn from(stats: db::PublisherLinkStats) -> Self {
        Self {
            listed_links: stats.listed_links,
            resolved_by_guid: stats.resolved_by_guid,
            resolved_by_feed_url: stats.resolved_by_feed_url,
            unresolved: stats.unresolved,
        }
    }
}

async fn handle_publisher_link_stats(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
) -> Result<impl IntoResponse, api::ApiError> {
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let link_stats = db::get_publisher_link_stats(&conn, group)?;
        Ok::<_, api::ApiError>(QueryResponse {
            data: PublisherLinkStatsResponse::from(link_stats),
            pagination: Pagination {
                cursor: None,
                has_more: false,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;
    Ok(Json(result))
}

// ── GET /v1/tracks ──────────────────────────────────────────────────────────

#[derive(Debug, Default, Deserialize)]
struct RecentTracksQuery {
    limit: Option<i64>,
    cursor: Option<String>,
    include: Option<String>,
    max_per_release: Option<i64>,
}

fn recent_tracks_sql(
    group: MediumGroup,
    params: &RecentTracksQuery,
    filters: &crate::search::SearchFilters,
) -> Result<(String, Vec<rusqlite::types::Value>), api::ApiError> {
    use rusqlite::types::Value;
    let invalid = |message: &str| api::ApiError {
        status: StatusCode::BAD_REQUEST,
        message: message.to_owned(),
        www_authenticate: None,
    };
    if params
        .max_per_release
        .is_some_and(|max| !(1..=200).contains(&max))
    {
        return Err(invalid("max_per_release must be from 1 to 200"));
    }
    let (date, feed, guid) = if let Some(cursor) = &params.cursor {
        let decoded = decode_cursor(cursor)?;
        let parts: Vec<_> = decoded.split('\0').collect();
        let [date, feed, guid] = parts.as_slice() else {
            return Err(invalid("invalid cursor format"));
        };
        (
            date.parse::<i64>()
                .map_err(|_err| invalid("invalid cursor timestamp"))?,
            Value::Text((*feed).to_owned()),
            Value::Text((*guid).to_owned()),
        )
    } else {
        (i64::MAX, Value::Null, Value::Null)
    };
    let limit = params.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX);
    let mut values = vec![
        Value::Text(group.name().to_owned()),
        Value::Integer(date),
        feed,
        guid,
        Value::Integer(limit + 1),
    ];
    let (join, conditions) =
        crate::search::list_filter_conditions(filters, "track", group, &mut values);
    let from = if filters.include.is_empty() {
        format!("tracks t CROSS JOIN feeds f ON f.feed_guid = t.feed_guid {join}")
    } else {
        "search_entities e CROSS JOIN tracks t ON t.feed_guid = \
         json_extract(e.entity_id, '$[0]') AND t.track_guid = \
         json_extract(e.entity_id, '$[1]') CROSS JOIN feeds f ON f.feed_guid = t.feed_guid"
            .to_owned()
    };
    let entity = if filters.include.is_empty() {
        "1"
    } else {
        "e.entity_type = 'track'"
    };
    let in_group = db::feed_group_condition("f", 1);
    // ADR 0128 §6: SQLite examines a bare `IN` before the conditions of the
    // feed, thus also for each track that they remove. The `CASE` reads a
    // column of the feed, and SQLite then examines the limit last.
    let release_limit = if let Some(max) = params.max_per_release {
        values.push(Value::Integer(max));
        format!(
            " AND CASE WHEN {in_group} THEN t.track_guid IN (SELECT t.track_guid FROM tracks t {join} \
            WHERE t.feed_guid = f.feed_guid AND t.hidden = 0 AND ({conditions}) \
            ORDER BY COALESCE(t.pub_date, -1) DESC, t.track_guid DESC LIMIT ?{}) ELSE 0 END",
            values.len()
        )
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT {ARTIST_TRACK_COLUMNS}, {explicit} FROM {from} \
        WHERE {in_group} AND t.hidden = 0 AND {entity} AND ({conditions}) \
        AND COALESCE(t.pub_date, -1) <= ?2 \
        AND (?4 IS NULL OR (COALESCE(t.pub_date, -1), t.feed_guid, t.track_guid) < (?2, ?3, ?4)) \
        {release_limit} \
        ORDER BY COALESCE(t.pub_date, -1) DESC, t.feed_guid DESC, t.track_guid DESC LIMIT ?5",
        explicit = db::track_explicit_sql("t", "f")
    );
    Ok((sql, values))
}

/// Gives the SQL of `GET /v1/recent-tracks` for a query plan test
///
/// # Errors
/// Returns an error if a cursor or parameter is invalid.
#[cfg(feature = "test-util")]
pub fn recent_tracks_sql_for_test(
    group: MediumGroup,
    cursor: Option<String>,
    max_per_release: Option<i64>,
    filters: &crate::search::SearchFilters,
) -> Result<(String, Vec<rusqlite::types::Value>), api::ApiError> {
    recent_tracks_sql(
        group,
        &RecentTracksQuery {
            cursor,
            max_per_release,
            ..RecentTracksQuery::default()
        },
        filters,
    )
}

async fn handle_recent_tracks(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<RecentTracksQuery>,
    RawQuery(raw): RawQuery,
) -> Result<Response, api::ApiError> {
    let filters = match parse_list_filters(raw.as_deref(), &["track"]) {
        Ok(filters) => filters.unwrap_or_default(),
        Err(response) => return Ok(*response),
    };
    let (sql, values) = recent_tracks_sql(group, &params, &filters)?;
    let plays = include_named(params.include.as_deref(), "podcast_plays")
        && podcast_plays_allowed(group, &state.groups);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let mut stmt = conn.prepare(&sql)?;
        let mut items = stmt
            .query_map(rusqlite::params_from_iter(values), |row| {
                artist_track_item(row, row.get(15)?)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let limit = usize::try_from(params.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX))
            .unwrap_or(usize::MAX);
        let has_more = items.len() > limit;
        items.truncate(limit);
        if plays {
            add_track_play_counts(&conn, &mut items)?;
        }
        let cursor = if has_more {
            items.last().map(|row| {
                encode_cursor(&format!(
                    "{}\0{}\0{}",
                    row.pub_date.unwrap_or(-1),
                    row.feed_guid,
                    row.track_guid
                ))
            })
        } else {
            None
        };
        Ok::<_, api::ApiError>(QueryResponse {
            data: items,
            pagination: Pagination { cursor, has_more },
            meta: meta(&state),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;
    Ok(Json(result).into_response())
}

const ARTIST_TRACK_COLUMNS: &str = "t.track_guid, t.feed_guid, t.title, t.track_artist, t.track_artist_sort, \
                 t.pub_date, t.duration_secs, COALESCE(t.image_url, f.image_url), t.track_number, \
                 COALESCE(f.title, ''), f.release_artist, t.created_at, t.image_url, \
                 f.image_url, f.release_artist_source";

// ADR 0054 §4: give a track or feed image only when it is a web URL.
fn artist_track_item(row: &rusqlite::Row<'_>, explicit: bool) -> rusqlite::Result<ArtistTrackItem> {
    let image_url: Option<String> = row.get(7)?;
    let track_image_url: Option<String> = row.get(12)?;
    let feed_image_url: Option<String> = row.get(13)?;
    Ok(ArtistTrackItem {
        explicit,
        track_guid: row.get(0)?,
        feed_guid: row.get(1)?,
        title: row.get(2)?,
        track_artist: row.get(3)?,
        track_artist_sort: row.get(4)?,
        pub_date: row.get(5)?,
        duration_secs: row.get(6)?,
        image_url: web_url_or_none(image_url.as_deref()),
        track_number: row.get(8)?,
        feed_title: row.get(9)?,
        release_artist: row.get(10)?,
        created_at: row.get(11)?,
        track_image_url: web_url_or_none(track_image_url.as_deref()),
        feed_image_url: web_url_or_none(feed_image_url.as_deref()),
        release_artist_source: row.get(14)?,
        podcast_play_count: None,
        podcast_count: None,
    })
}

// Read the flags in one query in the same transaction as the unfiltered page.
fn add_artist_track_flags(
    conn: &rusqlite::Connection,
    items: &mut [ArtistTrackItem],
) -> rusqlite::Result<()> {
    let keys: Vec<_> = items
        .iter()
        .map(|item| (&item.feed_guid, &item.track_guid))
        .collect();
    let sql = format!(
        "SELECT {} FROM json_each(?1) k \
         JOIN tracks t ON t.feed_guid = json_extract(k.value, '$[0]') \
           AND t.track_guid = json_extract(k.value, '$[1]') \
         JOIN feeds f ON f.feed_guid = t.feed_guid ORDER BY k.key",
        db::track_explicit_sql("t", "f")
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let flags = stmt.query_map(params![serde_json::json!(keys).to_string()], |row| {
        row.get(0)
    })?;
    for (item, flag) in items.iter_mut().zip(flags) {
        item.explicit = flag?;
    }
    Ok(())
}

fn add_track_play_counts(
    conn: &rusqlite::Connection,
    items: &mut [ArtistTrackItem],
) -> Result<(), api::ApiError> {
    let songs: Vec<_> = items
        .iter()
        .map(|item| (item.feed_guid.clone(), item.track_guid.clone()))
        .collect();
    let counts = podcast_plays::play_counts_for(conn, &songs)?;
    for item in items {
        let count = counts
            .get(&(item.feed_guid.clone(), item.track_guid.clone()))
            .copied()
            .unwrap_or_default();
        item.podcast_play_count = Some(count.podcast_play_count);
        item.podcast_count = Some(count.podcast_count);
    }
    Ok(())
}

/// Gives the SQL of `GET /v1/tracks?artist=`.
///
/// The parameters are the order key of the artist name, the group name and
/// the limit. A subsequent page also has the time and the track GUID of the
/// cursor. The filter adds the feed GUID to distinguish tracks with the same
/// GUID and time. `idx_tracks_artist_key_created` holds the usual sequence.
fn artist_tracks_sql(after_cursor: bool, not_explicit: bool) -> String {
    let filter = if not_explicit {
        format!("AND {} = 0 ", db::track_explicit_sql("t", "f"))
    } else {
        String::new()
    };
    let after = match (after_cursor, not_explicit) {
        (true, true) => "AND (t.created_at, t.track_guid, t.feed_guid) < (?4, ?5, ?6) ",
        (true, false) => "AND (t.created_at, t.track_guid) < (?4, ?5) ",
        (false, _) => "",
    };
    let tie_key = if not_explicit {
        ", t.feed_guid DESC"
    } else {
        ""
    };
    // ADR 0110 Context: the read joins the feed of each track and keeps the
    // tracks of the group of the path.
    format!(
        "SELECT {ARTIST_TRACK_COLUMNS} \
         FROM tracks t JOIN feeds f ON f.feed_guid = t.feed_guid \
         WHERE t.artist_key = ?1 \
           AND {} \
           AND (?2 != 'podcast' OR t.hidden = 0) \
           {filter}{after}\
         ORDER BY t.created_at DESC, t.track_guid DESC{tie_key} \
         LIMIT ?3",
        db::feed_group_condition("f", 2)
    )
}

/// Gives the SQL of `GET /v1/tracks?artist=` for a query plan test.
#[cfg(feature = "test-util")]
#[must_use]
pub fn artist_tracks_sql_for_test(after_cursor: bool) -> String {
    artist_tracks_sql(after_cursor, false)
}

async fn handle_artist_tracks(
    State(state): State<Arc<api::AppState>>,
    Extension(group): Extension<MediumGroup>,
    Query(params): Query<ArtistTracksQuery>,
    RawQuery(raw): RawQuery,
) -> Result<Response, api::ApiError> {
    use rusqlite::types::Value;

    let pairs = url::form_urlencoded::parse(raw.as_deref().unwrap_or_default().as_bytes())
        .filter(|(name, _)| name == "not_explicit")
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect::<Vec<_>>();
    let not_explicit = match parse_filter_fields(&pairs, Some(&["track"]), "this list") {
        Ok(filters) => filters.values.not_explicit,
        Err(response) => return Ok(*response),
    };
    let plays_allowed = podcast_plays_allowed(group, &state.groups);
    // `tracks.artist_key` holds the order key of the name (ADR 0090 §2), so
    // the letter case, an accent, the letters of `fold_letter` and a run of
    // spaces do not change the match.
    let artist_key_value = crate::model::order_key(&params.artist);
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let transaction = (!not_explicit)
            .then(|| conn.unchecked_transaction())
            .transpose()?;
        let conn = transaction.as_deref().unwrap_or(&conn);
        let limit = params.capped_limit();

        let mut values = vec![
            Value::Text(artist_key_value),
            Value::Text(group.name().to_owned()),
            Value::Integer(limit + 1),
        ];
        if let Some(ref cursor_str) = params.cursor {
            let decoded = decode_cursor(cursor_str)?;
            let size = if not_explicit { 3 } else { 2 };
            let parts: Vec<&str> = decoded.splitn(size, '\0').collect();
            if parts.len() != size {
                return Err(api::ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "invalid cursor format".into(),
                    www_authenticate: None,
                });
            }
            let cursor_ts: i64 = parts[0].parse().map_err(|_err| api::ApiError {
                status: StatusCode::BAD_REQUEST,
                message: "invalid cursor timestamp".into(),
                www_authenticate: None,
            })?;
            values.push(Value::Integer(cursor_ts));
            values.extend(
                parts[1..]
                    .iter()
                    .map(|value| Value::Text((*value).to_owned())),
            );
        }
        let mut stmt = conn.prepare(&artist_tracks_sql(params.cursor.is_some(), not_explicit))?;
        let rows: Vec<ArtistTrackItem> = stmt
            .query_map(rusqlite::params_from_iter(values), |row| {
                artist_track_item(row, false)
            })?
            .collect::<Result<_, _>>()?;

        let has_more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
        let mut items: Vec<_> = rows
            .into_iter()
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .collect();

        if !not_explicit && !items.is_empty() {
            add_artist_track_flags(conn, &mut items)?;
        }
        if params.includes("podcast_plays") && plays_allowed {
            add_track_play_counts(conn, &mut items)?;
        }

        let next_cursor = if has_more {
            items.last().map(|row| {
                let key = if not_explicit {
                    format!("{}\0{}\0{}", row.created_at, row.track_guid, row.feed_guid)
                } else {
                    format!("{}\0{}", row.created_at, row.track_guid)
                };
                encode_cursor(&key)
            })
        } else {
            None
        };

        Ok::<_, api::ApiError>(QueryResponse {
            data: items,
            pagination: Pagination {
                cursor: next_cursor,
                has_more,
            },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;

    Ok(Json(result).into_response())
}

#[derive(Debug, Deserialize)]
struct PublisherFeedsQuery {
    cursor: Option<String>,
    limit: Option<i64>,
    reverse: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct PublisherFeedSourceResponse {
    feed_guid: String,
    feed_url: String,
    updated_at: i64,
}

/// Reads held publisher feeds for crawler discovery (ADR 0110 §8.4).
async fn handle_publisher_feeds(
    State(state): State<Arc<api::AppState>>,
    Query(params): Query<PublisherFeedsQuery>,
) -> Result<impl IntoResponse, api::ApiError> {
    let state2 = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let conn = state2.db.reader().map_err(|e| api::ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("database reader pool error: {e}"),
            www_authenticate: None,
        })?;
        let limit = params.limit.unwrap_or(50).clamp(1, LIST_LIMIT_MAX);
        let reverse = match params.reverse.as_deref() {
            None | Some("false") => false,
            Some("true") => true,
            Some(_) => {
                return Err(api::ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "reverse accepts only true and false (ADR 0084 section 5)".into(),
                    www_authenticate: None,
                });
            }
        };
        let after = params
            .cursor
            .as_deref()
            .map(|cursor| parse_recent_cursor(cursor, reverse))
            .transpose()?;
        let mut rows = if let Some((updated_at, feed_guid)) = after {
            let op = if reverse { ">" } else { "<" };
            let direction = if reverse { "ASC" } else { "DESC" };
            let mut stmt = conn.prepare(&format!(
                "SELECT feed_guid, feed_url, updated_at FROM feeds \
                     WHERE lower(raw_medium) = 'publisher' \
                       AND (updated_at {op} ?1 OR (updated_at = ?1 AND feed_guid {op} ?2)) \
                     ORDER BY updated_at {direction}, feed_guid {direction} LIMIT ?3"
            ))?;
            stmt.query_map(rusqlite::params![updated_at, feed_guid, limit + 1], |row| {
                Ok(PublisherFeedSourceResponse {
                    feed_guid: row.get(0)?,
                    feed_url: row.get(1)?,
                    updated_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
        } else {
            let direction = if reverse { "ASC" } else { "DESC" };
            let mut stmt = conn.prepare(&format!(
                "SELECT feed_guid, feed_url, updated_at FROM feeds \
                     WHERE lower(raw_medium) = 'publisher' \
                     ORDER BY updated_at {direction}, feed_guid {direction} LIMIT ?1"
            ))?;
            stmt.query_map([limit + 1], |row| {
                Ok(PublisherFeedSourceResponse {
                    feed_guid: row.get(0)?,
                    feed_url: row.get(1)?,
                    updated_at: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        let has_more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
        rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        let cursor = if has_more {
            rows.last().map(|row| {
                encode_cursor_for(&format!("{}\0{}", row.updated_at, row.feed_guid), reverse)
            })
        } else {
            None
        };
        Ok::<_, api::ApiError>(QueryResponse {
            data: rows,
            pagination: Pagination { cursor, has_more },
            meta: meta(&state2),
        })
    })
    .await
    .map_err(|e| api::ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("internal task panic: {e}"),
        www_authenticate: None,
    })??;
    Ok(Json(result))
}

// ── Router builder ──────────────────────────────────────────────────────────

use axum::routing::{get, post};

/// The `group` routes of ADR 0110 §6.7, with paths relative to the prefix of
/// a group, for example `/feeds/{guid}`. [`read_routes`] nests this router
/// once for each held group, with the group in an `Extension`. A handler of
/// these routes reads `Extension<MediumGroup>`.
pub fn group_routes() -> axum::Router<Arc<api::AppState>> {
    axum::Router::new()
        .route("/track-batch", post(handle_track_batch))
        .route("/feeds/{guid}", get(handle_get_feed))
        .route(
            "/feeds/{guid}/tracks/{track_guid}",
            get(handle_get_feed_track),
        )
        .route("/feeds/{guid}/route-history", get(handle_get_route_history))
        .route("/feeds/{guid}/copies", get(handle_get_feed_copies))
        .route("/feed-problems", get(handle_get_feed_problems))
        .route("/copies", get(handle_list_copy_records))
        .route("/guid-changes", get(handle_list_guid_changes))
        .route("/live-items", get(handle_list_live_items))
        .route("/feeds/recent", get(handle_get_recent_feeds))
        .route(
            "/feeds/playlist-publishers",
            get(handle_playlist_publishers),
        )
        .route("/feeds/by-name", get(handle_get_feeds_by_name))
        .route("/feeds/by-url", get(handle_get_feed_by_url))
        .route("/artist-names", get(handle_get_artist_names))
        .route("/hosts", get(handle_list_hosts))
        .route("/tracks", get(handle_artist_tracks))
        .route("/recent-tracks", get(handle_recent_tracks))
        .route("/tracks/{guid}", get(handle_get_track))
        .route("/search", get(handle_search))
        .route("/node/capabilities", get(handle_capabilities))
        .route("/publishers", get(handle_publisher_search))
        .route("/publishers/{publisher}", get(handle_publisher_detail))
        .route("/publisher-links/stats", get(handle_publisher_link_stats))
}

/// The `node` routes of ADR 0110 §6.7 that this module serves. They stay at
/// `/v1/...` and have no group.
pub fn node_routes() -> axum::Router<Arc<api::AppState>> {
    axum::Router::new()
        .route("/v1/peers", get(handle_get_peers))
        .route("/node/publisher-feeds", get(handle_publisher_feeds))
}

/// The read routes of a node: the `node` routes, and the `group` routes
/// nested once for each held group (ADR 0110 §6.1).
///
/// The music group has the prefixes `/v1` and `/music/v1`. Each other held
/// group has `/{group}/v1`. A group that the node does not hold has no
/// route, so its path gives 404.
pub fn read_routes(groups: &crate::node_mediums::NodeGroups) -> axum::Router<Arc<api::AppState>> {
    let mut router = node_routes();
    for group in groups.held_groups() {
        let mut group_router = group_routes();
        if podcast_plays_allowed(group, groups) {
            group_router = group_router.route(
                "/feeds/{guid}/tracks/{track_guid}/podcast-plays",
                get(handle_podcast_plays),
            );
        }
        let nested = group_router.layer(Extension(group));
        if group == MediumGroup::Music {
            router = router.nest("/v1", nested.clone());
        }
        router = router.nest(&group_path_prefix_named(group), nested);
    }
    router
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

/// Schemas for every documented `/v1/*` JSON response this module returns.
///
/// Read by `openapi::spec_value` to fill `components.schemas`. No response
/// references these schemas yet (ADR 0044 task 001); a later task adds that.
pub(crate) fn response_schemas() -> Vec<SchemaEntry> {
    let mut schemas = Vec::new();
    register_schema::<Pagination>(&mut schemas);
    register_schema::<ResponseMeta>(&mut schemas);
    register_schema::<FeedResponse>(&mut schemas);
    register_schema::<CreditLinkResponse>(&mut schemas);
    register_schema::<FeedPodrollItemResponse>(&mut schemas);
    register_schema::<PlaylistPublisherRow>(&mut schemas);
    register_schema::<PlaylistPublisherResponse>(&mut schemas);
    register_schema::<TrackResponse>(&mut schemas);
    register_schema::<TrackBatchRequest>(&mut schemas);
    register_schema::<TrackBatchPair>(&mut schemas);
    register_schema::<TrackBatchResult>(&mut schemas);
    register_schema::<CapabilitiesResponse>(&mut schemas);
    register_schema::<PublisherFeedSourceResponse>(&mut schemas);
    register_schema::<PeerResponse>(&mut schemas);
    register_schema::<PublisherSearchItem>(&mut schemas);
    register_schema::<PublisherDetailResponse>(&mut schemas);
    register_schema::<SearchResponseItem>(&mut schemas);
    register_schema::<ArtistTrackItem>(&mut schemas);
    register_schema::<PublisherLinkStatsResponse>(&mut schemas);
    register_schema::<RouteHistoryEntry>(&mut schemas);
    register_schema::<FeedCopiesResponse>(&mut schemas);
    register_schema::<FeedProblemResponse>(&mut schemas);
    register_schema::<WaitingLinkProblem>(&mut schemas);
    register_schema::<WarningProblem>(&mut schemas);
    register_schema::<SourceAnswerProblem>(&mut schemas);
    register_schema::<PodcastPlaysResponse>(&mut schemas);
    register_schema::<PodcastPlayItem>(&mut schemas);
    register_schema::<CopyRecordResponse>(&mut schemas);
    register_schema::<GuidChangeResponse>(&mut schemas);
    register_schema::<FeedSupersededBody>(&mut schemas);
    register_schema::<FeedUrlMatch>(&mut schemas);
    register_schema::<FeedUrlMatchKind>(&mut schemas);
    register_schema::<LiveItemResponse>(&mut schemas);
    register_schema::<LiveValueResponse>(&mut schemas);
    register_schema::<LiveItemListResponse>(&mut schemas);
    register_schema::<LiveItemAlternateEnclosureResponse>(&mut schemas);
    register_schema::<EnclosureSourceResponse>(&mut schemas);
    register_schema::<ArtistNameRow>(&mut schemas);
    register_schema::<HostRow>(&mut schemas);
    register_schema::<HostListResponse>(&mut schemas);
    schemas
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── normalize_rel ──────────────────────────────────────────────────────

    #[test]
    fn normalize_rel_trims_and_lowercases() {
        assert_eq!(normalize_rel(" Label "), Some("label".to_string()));
    }

    #[test]
    fn normalize_rel_empty_after_trim_is_no_value() {
        assert_eq!(normalize_rel("   "), None);
    }

    #[test]
    fn normalize_rel_splits_a_comma_list_into_a_sorted_role_set() {
        assert_eq!(
            normalize_rel("sound engineer,  Mastering   Engineer"),
            Some("mastering engineer, sound engineer".to_string())
        );
    }

    #[test]
    fn normalize_rel_sorts_multiple_roles() {
        assert_eq!(
            normalize_rel("Artist, Producer"),
            Some("artist, producer".to_string())
        );
    }

    #[test]
    fn normalize_rel_splits_a_value_with_no_comma_on_white_space() {
        assert_eq!(
            normalize_rel("Producer  artist"),
            Some("artist, producer".to_string()),
            "ADR 0049 §6: a value with no comma is a list separated by white space"
        );
    }

    #[test]
    fn normalize_rel_the_two_separators_give_the_same_role_set() {
        assert_eq!(
            normalize_rel("artist label"),
            normalize_rel("label, artist"),
            "ADR 0049 §6: a space list and a comma list of the same roles are equal"
        );
    }

    #[test]
    fn normalize_rel_all_empty_parts_is_no_value() {
        assert_eq!(normalize_rel(" , ,"), None);
    }

    #[test]
    fn normalize_rel_deduplicates_roles_after_lowercasing() {
        assert_eq!(normalize_rel("Label, label"), Some("label".to_string()));
    }

    // ── resolve_role: one case per table row (task 006 "Constraints") ──────

    #[test]
    fn resolve_role_publisher_rel_only() {
        assert_eq!(
            resolve_role(Some("label"), None),
            (Some("label".to_string()), "publisher_rel")
        );
    }

    #[test]
    fn resolve_role_music_rel_only() {
        assert_eq!(
            resolve_role(None, Some("artist")),
            (Some("artist".to_string()), "music_rel")
        );
    }

    #[test]
    fn resolve_role_both_equal_after_normalization() {
        assert_eq!(
            resolve_role(Some(" Label "), Some("label")),
            (Some("label".to_string()), "publisher_rel")
        );
    }

    #[test]
    fn resolve_role_equal_role_sets_in_different_order() {
        assert_eq!(
            resolve_role(Some("producer, artist"), Some("Artist, Producer")),
            (Some("artist, producer".to_string()), "publisher_rel")
        );
    }

    #[test]
    fn resolve_role_both_different_is_conflict() {
        assert_eq!(
            resolve_role(Some("artist, producer"), Some("artist")),
            (None, "conflict")
        );
    }

    #[test]
    fn resolve_role_neither_states_no_role() {
        assert_eq!(
            resolve_role(None, None),
            (None, "default"),
            "ADR 0049 §6: with no rel on either side, the node gives no role"
        );
    }

    // ── is_name_level_release (ADR 0070 §4, task 002) ───────────────────────

    /// A `music_to_publisher` row of a release's publisher view, with the
    /// fields `is_name_level_release` reads. `held` sets whether the node
    /// holds the named publisher feed.
    fn held_link_row(
        held: bool,
        role_agreement: Option<&str>,
        role: Option<&str>,
    ) -> PublisherResponse {
        PublisherResponse {
            remote_explicit: held.then_some(false),
            direction: "music_to_publisher".to_string(),
            remote_feed_guid: "remote-feed".to_string(),
            remote_feed_url: None,
            remote_feed_medium: None,
            publisher_feed_guid: "publisher-feed".to_string(),
            publisher_feed_url: None,
            music_feed_guid: "music-feed".to_string(),
            music_feed_url: None,
            music_names_publisher: true,
            publisher_lists_music: false,
            publisher_link_resolution: "unresolved".to_string(),
            publisher_link_observed_at: None,
            reciprocal_declared: false,
            reciprocal_medium: None,
            two_way_validated: false,
            publisher_rel: None,
            music_rel: None,
            role: role.map(str::to_string),
            role_source: "default".to_string(),
            role_agreement: role_agreement.map(str::to_string),
            remote_feed_title: held.then(|| "Held Publisher Feed".to_string()),
            remote_feed_image_url: None,
            remote_release_artist: None,
            remote_release_artist_source: None,
            remote_episode_count: None,
            album_names_as: None,
            album_names_rank: None,
            newest_item_at: None,
            remote_release_date: None,
        }
    }

    #[test]
    fn is_name_level_release_true_with_no_publisher_link() {
        assert!(
            is_name_level_release(&[]),
            "ADR 0070 §4: no item names a held publisher feed"
        );
    }

    #[test]
    fn is_name_level_release_false_when_a_held_link_states_no_rel() {
        let rows = vec![held_link_row(true, None, None)];
        assert!(
            !is_name_level_release(&rows),
            "ADR 0070 §4: a held link with no rel is not role_agreement both"
        );
    }

    #[test]
    fn is_name_level_release_true_when_the_only_held_link_agrees_on_label() {
        let rows = vec![held_link_row(true, Some("both"), Some("label"))];
        assert!(
            is_name_level_release(&rows),
            "ADR 0070 §4: both sides agree on a role that is not artist"
        );
    }

    #[test]
    fn is_name_level_release_false_when_the_agreed_roles_include_artist() {
        let rows = vec![held_link_row(true, Some("both"), Some("artist, label"))];
        assert!(
            !is_name_level_release(&rows),
            "ADR 0070 §4: the agreed role set includes artist"
        );
    }
}

#[derive(Debug, Default)]
struct CreditFacts {
    target_resolution: Option<String>,
    resolved_feed_guid: Option<String>,
    target_medium: Option<String>,
    role_agreement: Option<String>,
    half_b_scope: Option<String>,
    link_state: String,
    half_b: Option<crate::model::FeedRemoteItemRaw>,
}

fn credit_facts(
    conn: &rusqlite::Connection,
    claim: &crate::model::SourceContributorClaim,
    item_guid: Option<&str>,
) -> Result<CreditFacts, api::ApiError> {
    if claim.target_feed_guid.is_none() && claim.target_feed_url.is_none() {
        return Ok(CreditFacts {
            link_state: "name".into(),
            ..CreditFacts::default()
        });
    }
    let resolution = db::resolve_listed_feed(
        conn,
        claim.target_feed_guid.as_deref().unwrap_or_default(),
        claim.target_feed_url.as_deref(),
    )?;
    let mut facts = CreditFacts {
        target_resolution: Some(resolution.kind().into()),
        resolved_feed_guid: resolution.feed_guid().map(str::to_owned),
        link_state: "claim".into(),
        ..CreditFacts::default()
    };
    let Some(target) = resolution.feed_guid() else {
        return Ok(facts);
    };
    facts.target_medium = db::get_feed_by_guid(conn, target)?.and_then(|feed| feed.raw_medium);
    if !medium::is_person(facts.target_medium.as_deref())
        && !medium::is_publisher(facts.target_medium.as_deref())
    {
        return Ok(facts);
    }
    let mut best = None;
    for row in db::get_feed_remote_items_for_feed(conn, target)? {
        if row.remote_item_guid.is_some() && row.remote_item_guid.as_deref() != item_guid {
            continue;
        }
        if db::resolve_listed_feed(conn, &row.remote_feed_guid, row.remote_feed_url.as_deref())?
            .feed_guid()
            != Some(claim.feed_guid.as_str())
        {
            continue;
        }
        let agreement = match api::normalize_role(row.role.as_deref()) {
            None => (1, "no_role"),
            Some(role)
                if Some(role.as_str()) == api::normalize_role(claim.role.as_deref()).as_deref() =>
            {
                (0, "agree")
            }
            Some(_) => (2, "conflict"),
        };
        let key = (agreement.0, row.remote_item_guid.is_none(), row.position);
        if best.is_none_or(|previous| key < previous) {
            best = Some(key);
            facts.role_agreement = Some(agreement.1.into());
            facts.half_b_scope = Some(
                if row.remote_item_guid.is_some() {
                    "item"
                } else {
                    "feed"
                }
                .into(),
            );
            facts.link_state = if agreement.0 == 0 {
                "confirmed"
            } else {
                "role_from_release"
            }
            .into();
            facts.half_b = Some(row);
        }
    }
    Ok(facts)
}

#[derive(Debug, Clone, Serialize, ToSchema)]
struct CreditLinkResponse {
    work_feed_guid: String,
    entity_feed_guid: Option<String>,
    item_guid: Option<String>,
    half_a: Option<SourceContributorClaimResponse>,
    half_b: Option<FeedRemoteItemResponse>,
    target_resolution: Option<String>,
    resolved_feed_guid: Option<String>,
    target_medium: Option<String>,
    role_agreement: Option<String>,
    half_b_scope: Option<String>,
    link_state: String,
    rel: Option<String>,
}

fn credit_contexts(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    work: &str,
) -> Result<Vec<(crate::model::SourceContributorClaim, Option<String>)>, api::ApiError> {
    let claims = db::get_source_contributor_claims_for_feed(conn, work)?;
    let mut contexts = Vec::new();
    for claim in &claims {
        let item = (claim.entity_type != "feed").then(|| claim.entity_id.clone());
        if let Some(item) = item.as_deref()
            && get_track_row_for_feed(conn, group, work, item)?.is_none()
        {
            continue;
        }
        contexts.push((claim.clone(), item));
    }
    let mut inherited_items = std::collections::BTreeSet::new();
    for claim in claims.iter().filter(|claim| claim.entity_type == "feed") {
        let target = db::resolve_listed_feed(
            conn,
            claim.target_feed_guid.as_deref().unwrap_or_default(),
            claim.target_feed_url.as_deref(),
        )?;
        let Some(entity) = target.feed_guid() else {
            continue;
        };
        for row in db::get_feed_remote_items_for_feed(conn, entity)? {
            let Some(item) = row.remote_item_guid.as_deref() else {
                continue;
            };
            if db::resolve_listed_feed(conn, &row.remote_feed_guid, row.remote_feed_url.as_deref())?
                .feed_guid()
                != Some(work)
                || get_track_row_for_feed(conn, group, work, item)?.is_none()
            {
                continue;
            }
            inherited_items.insert(item.to_owned());
        }
    }
    for item in inherited_items {
        for claim in db::get_effective_source_contributor_claims_for_track(conn, work, &item)?
            .into_iter()
            .filter(|claim| claim.entity_type == "feed")
        {
            let facts = credit_facts(conn, &claim, Some(&item))?;
            if facts.half_b.is_some() {
                contexts.push((claim, Some(item.clone())));
            }
        }
    }
    Ok(contexts)
}

fn load_credit_links(
    conn: &rusqlite::Connection,
    group: MediumGroup,
    guid: &str,
) -> Result<Vec<CreditLinkResponse>, api::ApiError> {
    let neighbors = db::credit_link_neighbors(conn, guid)?;
    let mut links = Vec::new();
    let mut paired = std::collections::BTreeSet::new();
    for work in &neighbors {
        let in_group = db::feed_in_group(conn, group, work)?;
        let publisher_credit = group == MediumGroup::Music
            && db::get_feed_by_guid(conn, work)?
                .is_some_and(|feed| medium::is_publisher(feed.raw_medium.as_deref()));
        if !in_group && !publisher_credit {
            continue;
        }
        for (claim, item) in credit_contexts(conn, group, work)? {
            if !in_group && claim.entity_type != "feed" {
                continue;
            }
            if claim.target_feed_guid.is_none() && claim.target_feed_url.is_none() {
                continue;
            }
            let facts = credit_facts(conn, &claim, item.as_deref())?;
            if work != guid && facts.resolved_feed_guid.as_deref() != Some(guid) {
                continue;
            }
            if let Some(target) = facts.resolved_feed_guid.as_deref() {
                for row in db::get_feed_remote_items_for_feed(conn, target)? {
                    if (row.remote_item_guid.is_none()
                        || row.remote_item_guid.as_deref() == item.as_deref())
                        && db::resolve_listed_feed(
                            conn,
                            &row.remote_feed_guid,
                            row.remote_feed_url.as_deref(),
                        )?
                        .feed_guid()
                            == Some(work.as_str())
                    {
                        paired.insert((target.to_owned(), row.position));
                    }
                }
            }
            let half_a = contributor_claim_response(conn, claim, item.as_deref())?;
            let rel = facts.half_b.as_ref().and_then(|row| row.rel.clone());
            links.push(CreditLinkResponse {
                work_feed_guid: work.clone(),
                entity_feed_guid: facts.resolved_feed_guid.clone(),
                item_guid: item,
                half_a: Some(half_a),
                half_b: facts
                    .half_b
                    .map(|row| feed_remote_item_response(conn, group, row))
                    .transpose()?,
                target_resolution: facts.target_resolution,
                resolved_feed_guid: facts.resolved_feed_guid,
                target_medium: facts.target_medium,
                role_agreement: facts.role_agreement,
                half_b_scope: facts.half_b_scope,
                link_state: facts.link_state,
                rel,
            });
        }
    }
    for entity in &neighbors {
        let Some(feed) = db::get_feed_by_guid(conn, entity)? else {
            continue;
        };
        if !medium::is_person(feed.raw_medium.as_deref())
            && !medium::is_publisher(feed.raw_medium.as_deref())
        {
            continue;
        }
        for row in db::get_feed_remote_items_for_feed(conn, entity)? {
            if paired.contains(&(entity.clone(), row.position)) {
                continue;
            }
            let resolution = db::resolve_listed_feed(
                conn,
                &row.remote_feed_guid,
                row.remote_feed_url.as_deref(),
            )?;
            if entity != guid && resolution.feed_guid() != Some(guid) {
                continue;
            }
            if let Some(work) = resolution.feed_guid()
                && !db::feed_in_group(conn, group, work)?
            {
                continue;
            }
            if let (Some(work), Some(item)) =
                (resolution.feed_guid(), row.remote_item_guid.as_deref())
                && get_track_row_for_feed(conn, group, work, item)?.is_none()
            {
                continue;
            }
            links.push(CreditLinkResponse {
                work_feed_guid: resolution
                    .feed_guid()
                    .unwrap_or(&row.remote_feed_guid)
                    .to_owned(),
                entity_feed_guid: Some(entity.clone()),
                item_guid: row.remote_item_guid.clone(),
                half_a: None,
                target_resolution: Some(resolution.kind().into()),
                resolved_feed_guid: resolution.feed_guid().map(str::to_owned),
                target_medium: resolution
                    .feed_guid()
                    .map(|guid| db::get_feed_by_guid(conn, guid))
                    .transpose()?
                    .flatten()
                    .and_then(|feed| feed.raw_medium),
                role_agreement: None,
                half_b_scope: Some(
                    if row.remote_item_guid.is_some() {
                        "item"
                    } else {
                        "feed"
                    }
                    .into(),
                ),
                link_state: "claim".into(),
                rel: row.rel.clone(),
                half_b: Some(feed_remote_item_response(conn, group, row)?),
            });
        }
    }
    Ok(links)
}
