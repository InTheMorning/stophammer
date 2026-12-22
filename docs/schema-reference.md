# Schema Reference

Source: [src/schema.sql](../src/schema.sql)

This reference describes the current source-first schema. It does not document
retired canonical release/recording tables.

For the boundary between stored artist text, source evidence, and RSS-only
artist/contributor identity, see
[artist-source-evidence.md](schema/artist-source-evidence.md).

## Lookup Tables

### `artist_type`
Purpose: enumerates artist kinds used by the internal compatibility artist layer.

### `rel_type`
Purpose: enumerates relationship kinds still used by internal metadata workflows.

## Source-First Feed and Track Tables

### `feeds`
Purpose: source-first release-shaped rows keyed by `feed_guid`.
Key columns:
- `feed_guid`
- `feed_url`
- `title`
- `title_sort`
- `feed_host`
- `raw_medium`
- `release_artist`
- `release_artist_source`
- `release_date`
- `release_kind`
- `publisher`
- `image_url`
- `language`
- `explicit`

Notes:
- `title` is the release title in v1.
- `title_sort` is the sort key of `title` (ADR 0070 section 1). The node
  removes the white space at the start and at the end. It replaces each
  internal run of white space with one space. It changes each character to
  Unicode lowercase.
- The `title_sort` column is null until a write to the row, or the fill at
  open, sets it. The node derives the value from `title` at each write. The
  signed `FeedUpserted` event does not carry this value. `GET
  /v1/feeds/by-name` orders by this column, then by `feed_guid`. Migration
  0051 adds the column.
- `feed_host` is the host of `feed_url`, in lower case, with no trailing dot
  (ADR 0080 section 5). The empty text means that the URL has no host. The
  node derives the value from `feed_url` at each write, and the fill at open
  sets it on each row where it is null. The signed `FeedUpserted` event does
  not carry this value. The `host` and `not_host` filters of `GET /v1/search`
  read it. Migration 0057 adds the column, and migration 0081 indexes it with
  `feed_guid`.
- `publisher` means publisher by default. It has no host exception. ADR 0049
  section 5.
- `release_artist_source` is nullable. It names the value that
  `release_artist` used: `itunes_author`, `itunes_owner`, or `placeholder`. A
  feed with no ingest since migration 0037 has a null value. ADR 0049 section
  5.
- `episode_count`, `newest_item_at`, and `oldest_item_at` are ingest-maintained
  convenience fields.

### `tracks`
Purpose: source-first track-shaped rows keyed by `track_guid`.
Key columns:
- `track_guid`
- `feed_guid`
- `title`
- `publisher`
- `pub_date`
- `track_artist`
- `image_url`
- `language`
- `enclosure_url`
- `enclosure_type`
- `enclosure_bytes`
- `track_number`
- `explicit`
- `hidden`

Notes:
- `title` is the track title in v1.
- `title_sort` is `model::sort_key(title)`. Each write derives it, and a node does
  not copy it from an event. It has no index (ADR 0084 section 8).
- `publisher` is source-first publisher text inherited from the resolved feed
  publisher in v1.
- `track_artist` is stored separately from `feeds.release_artist`.
- when track language is missing, ingest may inherit from the feed.
- `hidden` marks a podcast episode that `/podcast/v1` does not show. The
  signed track event carries this value. Migration 0074 adds the column.

### `payment_routes`
Purpose: track-level `podcast:value` routes.
`route_type` keeps the source text. `value_type`, `value_method` and
`block_index` are nullable fields for value block metadata.

### `feed_payment_routes`
Purpose: feed-level `podcast:value` routes used when a track has no track-specific routes.
`route_type` keeps the source text. `value_type`, `value_method` and
`block_index` are nullable fields for value block metadata.

### `value_time_splits`
Purpose: `podcast:valueTimeSplit` rows for time-ranged payment overrides.
`value_type`, `value_method` and `block_index` are nullable fields for value
block metadata.

### `value_time_split_recipients`
This table stores recipient rows for local `podcast:valueTimeSplit` blocks.
`route_type` keeps the source text. `value_type`, `value_method` and
`block_index` are nullable fields for value block metadata.

## Preserved Source Evidence

### `feed_remote_items_raw`
Purpose: raw feed-level `podcast:remoteItem` declarations.
Notes:
- preserves position, `medium`, target GUID, target URL, and `rel`. Position
  and target GUID are required. The other values are optional.
- `rel` is nullable. The Podcast Namespace does not define `rel` on
  `podcast:remoteItem`, so the value is non-standard. Migration 0035.
- `remote_item_guid` and `remote_item_title` hold the `itemGuid` and `title`
  attributes. Each is nullable. A track playlist gives them. Migration 0043,
  ADR 0060.
- powers the derived `publisher` include in the read API

### `feed_list_value_raw`
Purpose: the channel `podcast:value` routes of a `musicL` feed, kept as
source data. Migration 0043, ADR 0060 §4.
Notes:
- has the columns of `feed_payment_routes`, plus `position`
- keeps the source text in `route_type` and nullable value block metadata in
  `value_type`, `value_method` and `block_index`
- no read route gives these rows. They are not a payment route of the list
  feed or of a track that the list names
- the `FeedListValueReplaced` event carries each change, so a community node
  holds the same rows

### `track_remote_items_raw`
Purpose: raw track-level `podcast:remoteItem` declarations.
Notes:
- preserves position, `medium`, target GUID, target URL, and `rel`, the same
  as `feed_remote_items_raw`
- powers the derived `publisher` include for tracks in the read API

### `live_events`
Purpose: current `pending` and `live` `podcast:liveItem` rows.
Notes:
- replaced on each ingest
- ended live items with enclosures are promoted into normal tracks
- `live_value_uri` and `live_value_protocol` hold the `uri` and `protocol` of
  the item's `podcast:liveValue` element: the relay link (ADR 0064 §3). Each
  is nullable. Migration 0044.

### `source_contributor_claims`
Purpose: preserved contributor evidence such as `podcast:person` and other contributor claims.
Notes:
- stores contributor `name`, `role`, normalized role, group, `href`, `img`,
  and row-scoped `npub`
- evidence is attached to a feed or track, not to a canonical contributor
  profile

### `source_entity_ids`
Purpose: preserved source-level IDs such as `npub`, MusicBrainz IDs, ISRCs, and platform-native IDs.
Notes:
- `podcast:txt purpose="npub"` is stored as `scheme = "nostr_npub"`
- IDs are entity-level source evidence; they are not promoted into canonical
  artist or contributor identity

### `source_entity_links`
Purpose: preserved typed links such as websites, self-feed links, and release pages.
Notes:
- `label` holds the node value of a `podcast:funding` tag (ADR 0082 section 2).
  It is null for each other link type.
- a funding row has the `link_type` `funding` and the `source` `podcast_funding`

### `source_release_claims`
Purpose: preserved release-like claims from feeds, tracks, and live items.

### `source_item_enclosures`
Purpose: preserved primary and alternate enclosure variants for tracks and live items.

ADR 0132 section 2 adds these columns:

| Column | Type | Value |
| --- | --- | --- |
| `is_default` | `INTEGER NOT NULL DEFAULT 0` | The default flag of the alternate. |
| `bitrate` | `INTEGER` | Bits each second, or null. |
| `height` | `INTEGER` | Height in pixels, or null. |
| `lang` | `TEXT` | The language from the feed, or null. |
| `codecs` | `TEXT` | The codecs from the feed, or null. |
| `sources` | `TEXT NOT NULL DEFAULT '[]'` | A JSON list of `{uri, content_type}` objects in feed sequence. |

The node keeps each source scheme.
The primary enclosure has `is_default` `false`, null attributes and an empty `sources` list.
Migration 0083 fills each earlier alternate with its stored `url` and a null `content_type`.

### `source_item_transcripts`
Purpose: preserved transcript URLs and metadata for tracks and live items from `podcast:transcript` tags.

### `source_platform_claims`
Purpose: preserved feed-level platform evidence such as `wavlake`, `fountain`, or `rss_blue`.
Notes:
- evidence-oriented, not artist identity
- may include URL and owner-name evidence

### `feed_url_observations`
Purpose: records which URL gave which `podcast:guid` on an accepted ingest.
Key columns:
- `url` (primary key)
- `feed_guid`
- `observed_at`

Notes:
- a later accepted ingest of the same URL replaces its row
- `db::resolve_listed_feed` reads this table to resolve a publisher link by
  URL. ADR 0049 section 1 and section 3.
- migration 0036 seeded one row for each feed from `feeds.feed_url` and
  `feeds.created_at`. The seed is not an event, so a community node that
  started empty holds no seeded row. `resolve_listed_feed` also reads
  `feeds.feed_url` directly, so a node without the seed still resolves the
  same link. Task 004b.

### `feed_left_urls`
Purpose: the URLs that a record left by a move (ADR 0083 section 4).
Key columns:
- `feed_guid`
- `url`

Notes:
- local to the primary
- makes no event, so a community node holds no row
- a move adds the old URL and removes the new URL, in the ingest transaction
- an operator relocation adds the old URL and removes the new URL, and keeps
  each other row
- `PATCH /v1/feeds/{guid}` and the `relocate` decision of
  `POST /v1/feeds/{guid}/copies/resolve` write the rows through `relocate_feed`
- a feed delete removes the rows of the GUID
- the return rule of ADR 0083 section 2 reads this table

### `feed_move_state`
Purpose: the arrival tag, the count of returns and the time of the last return
of a record (ADR 0083 sections 4 and 5).
Key columns:
- `feed_guid` (primary key)
- `arrival_tag`
- `return_count`
- `last_return_at`
- `arrival_pending`

Notes:
- local to the primary
- makes no event, so a community node holds no row
- a record with no row has no arrival tag and a count of zero
- migration 0061 gives a row to each record with a left URL, with its stored tag
- after a relocation, `arrival_pending` is 1 until the first body from the new
  source gives the arrival tag
- a move stores the tag of the body at the new URL as the arrival tag, in the
  ingest transaction
- an update or a new-feed ingest whose tag differs from the arrival tag clears
  it
- a return sets `return_count` to the count that counts now, plus one, and sets
  `last_return_at`. After `MOVE_RETURN_COUNT_RESET_SECS` with no return, 1 day
  by default (ADR 0097), the count counts as zero
- an operator relocation clears the arrival tag and sets `return_count` to zero
- a feed delete removes the row of the GUID

### `source_gone_answers`
Purpose: the count of a gone answer (`404` or `410`) from the stored source
URL of a record (ADR 0067 section 2).
Key columns:
- `feed_guid` (primary key)
- `source_url`
- `first_gone_at`
- `last_gone_at`
- `last_status`

Notes:
- local to the primary ingest path
- makes no event
- `ON DELETE CASCADE` removes the row when the feed is deleted or retired
- an ingest that writes a body for the record deletes the row

### `retired_source_holds`
Purpose: the last source URL of a record that a retire with no block removed
(ADR 0079 section 1).
Key columns:
- `feed_guid` (primary key, lower case)
- `source_url`
- `reason`
- `retired_at`
- `released_at` (null for an active hold)

Notes:
- local to the primary
- makes no event
- `delete_feed_with_event` writes the row. A retire with a block, a GUID change
  retire and the apply of `FeedRetired` write no row.
- while `released_at` is null, a new feed for the GUID from a URL that is not
  `source_url` gets the reason `retired_source_conflict` (ADR 0079 section 2)
- an ingest that admits the record deletes the row
- `DELETE /v1/retired-source-holds/{guid}` sets `released_at` and keeps the row
  (ADR 0079 section 3)
- at each start, the primary writes a row for each earlier retire that has no
  row, active or released (ADR 0079 section 4)

## Internal Compatibility and Search Tables

### `artists`
Purpose: internal compatibility artist rows still used by `artist_credit` and some transitional workflows.
Notes:
- this is not the public API model
- v1 public reads use `release_artist` and `track_artist` text directly
- ingest-created source-text artist rows do not receive RSS `npub`,
  `podcast:person img`, or feed artwork as canonical artist-profile fields

### `artist_aliases`
Purpose: stored aliases attached to internal artist rows.

### `artist_credit`
Purpose: internal compatibility credit rows referenced by `feeds` and `tracks`.

### `artist_credit_name`
Purpose: names within an internal compatibility artist credit.

### `external_ids`
Purpose: promoted external IDs that the system has chosen to store outside raw source evidence.

### `entity_quality`
Purpose: cached quality scores for internal entity/search workflows.

Notes:
- the table is `WITHOUT ROWID` (migration 0080). The score is in the primary
  key index, so a search reads one page for each hit and not two

### `search_index`
Purpose: FTS5 search index backing `/v1/search`.
Columns:
- `name`
- `title`
- `description`

Notes:
- the table keeps a copy of its text. It is not contentless (ADR 0078 section 1)
- the text of each column has the nine letters of `fold_letter` in
  `src/model.rs` as their ASCII letters, for example `ø` as `o`. It also has
  the changes of `fold_search_text` in `src/search.rs` for an apostrophe in
  a word, `&`, single letters with a full stop between them, and the words
  `ft` and `featuring`. The node changes the query text with the same
  function
- the table holds no entity type, entity ID or medium. `search_entities` maps
  each rowid to its entity (ADR 0022)
- a delete is a `DELETE` by rowid. `delete_feed_sql` and `delete_track_sql`
  delete the rows of a feed and its tracks (ADR 0078 sections 2 and 3)

### `search_entities`
Purpose: companion lookup table for `search_index` row-to-entity resolution.

## Events and Replication

### `events`
Purpose: append-only signed event log for all replicated mutations.
Key columns:
- `event_id`
- `event_type`
- `payload_json`
- `subject_guid`
- `signed_by`
- `signature`
- `seq`

`feed_url_observed` is one `event_type` value. Its payload carries `url`,
`feed_guid`, and `observed_at`. The primary node signs and sends it on each
new URL-to-GUID observation. A community node applies it to
`feed_url_observations`. Deploy each community node before the primary node
sends this type. ADR 0049 section 1.

### `feed_crawl_cache`
Purpose: content-hash deduplication cache for crawler submissions.

### `node_sync_state`
Purpose: per-peer replication cursor state.

### `peer_nodes`
Purpose: known community-node registry for push replication.
