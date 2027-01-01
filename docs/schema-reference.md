# Schema Reference

Source: [src/schema.sql](../src/schema.sql)

This reference describes the current source-first schema. It does not document
retired canonical release/recording tables.

For the boundary between stored artist text, source evidence, and RSS-only
artist/contributor identity, see
[artist-source-evidence.md](schema/artist-source-evidence.md).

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
- `title_lower`
- `description`
- `itunes_type`
- `release_artist_sort`
- `episode_count`
- `newest_item_at`
- `oldest_item_at`
- `created_at`
- `updated_at`
- `last_build_date`
- `declared_self_url`
- `declared_new_feed_url`
- `podcast_locked`
- `locked_owner`
- `medium_group`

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
- `declared_self_url`, `declared_new_feed_url`, `podcast_locked` and
  `locked_owner` keep what the source body declares. `podcast_locked` and
  `locked_owner` grant nothing in this index (ADR 0052 section 3).
- `medium_group` is the medium group of the feed. It is null for a publisher
  feed (ADR 0110 section 5.2). Migration 0068 adds the column.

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
- `title_lower`
- `title_sort`
- `duration_secs`
- `season`
- `description`
- `track_artist_sort`
- `artist_key`
- `created_at`
- `updated_at`

Notes:
- the primary key is `feed_guid` and `track_guid`.
- `artist_key` is `model::order_key(track_artist)`, and it is null when the
  track has no artist name. Each write derives it, and a node does not copy
  it from an event. `GET /v1/tracks?artist=` reads it through the index
  `idx_tracks_artist_key_created`. Migration 0087 adds the column.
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
Columns:
- `id`
- `track_guid`
- `feed_guid`
- `recipient_name`
- `route_type`
- `address`
- `custom_key`
- `custom_value`
- `split`
- `fee`
- `value_type`
- `value_method`
- `block_index`

### `feed_payment_routes`
Purpose: feed-level `podcast:value` routes used when a track has no track-specific routes.
`route_type` keeps the source text. `value_type`, `value_method` and
`block_index` are nullable fields for value block metadata.
Columns:
- `id`
- `feed_guid`
- `recipient_name`
- `route_type`
- `address`
- `custom_key`
- `custom_value`
- `split`
- `fee`
- `value_type`
- `value_method`
- `block_index`

### `value_time_splits`
Purpose: `podcast:valueTimeSplit` rows for time-ranged payment overrides.
`value_type`, `value_method` and `block_index` are nullable fields for value
block metadata.
Columns:
- `id`
- `source_feed_guid`
- `source_track_guid`
- `position`
- `form`
- `start_time_secs`
- `duration_secs`
- `remote_feed_guid`
- `remote_item_guid`
- `remote_start_time_secs`
- `remote_percentage`
- `created_at`
- `value_type`
- `value_method`
- `block_index`
- `chapter_title`

Notes:
- `form` is `remote` or `local`. A `remote` row must have a
  `remote_feed_guid` (ADR 0073 section 2, migration 0053).
- `chapter_title` is the title from the episode chapters, or null (ADR 0136 §5).

### `value_time_split_recipients`
This table stores recipient rows for local `podcast:valueTimeSplit` blocks.
`route_type` keeps the source text. `value_type`, `value_method` and
`block_index` are nullable fields for value block metadata.
Columns:
- `id`
- `split_id`
- `position`
- `recipient_name`
- `route_type`
- `address`
- `custom_key`
- `custom_value`
- `split`
- `fee`
- `value_type`
- `value_method`
- `block_index`

## Preserved Source Evidence

### `feed_remote_items_raw`
Purpose: raw feed-level `podcast:remoteItem` declarations.
Columns:
- `id`
- `feed_guid`
- `position`
- `medium`
- `remote_feed_guid`
- `remote_feed_url`
- `rel`
- `source`
- `remote_item_guid`
- `remote_item_title`
- `role`
- `group_name`
Notes:
- preserves position, `medium`, target GUID, target URL, and `rel`. Position
  and target GUID are required. The other values are optional.
- `rel` is nullable. The Podcast Namespace does not define `rel` on
  `podcast:remoteItem`, so the value is non-standard. Migration 0035.
- `remote_item_guid` and `remote_item_title` hold the `itemGuid` and `title`
  attributes. Each is nullable. A track playlist gives them. Migration 0043,
  ADR 0060.
- `role` and `group_name` hold the `role` and `group` of the remote item. Each
  is nullable. Migration 0082, ADR 0130.
- powers the derived `publisher` include in the read API

### `feed_podroll_items`
Purpose: the `podcast:remoteItem` entries of the channel `podcast:podroll` of a
feed. Migration 0067, ADR 0107.
Columns:
- `id`
- `feed_guid`
- `position`
- `medium`
- `remote_feed_guid`
- `remote_feed_url`
Notes:
- `feed_guid` and `position` are unique together
- each ingest replaces the rows of the feed
- the `FeedRemoteItemsReplaced` event carries the rows

### `feed_list_value_raw`
Purpose: the channel `podcast:value` routes of a `musicL` feed, kept as
source data. Migration 0043, ADR 0060 §4.
Columns:
- `id`
- `feed_guid`
- `recipient_name`
- `route_type`
- `address`
- `custom_key`
- `custom_value`
- `split`
- `fee`
- `position`
- `value_type`
- `value_method`
- `block_index`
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
Columns:
- `id`
- `feed_guid`
- `track_guid`
- `position`
- `medium`
- `remote_feed_guid`
- `remote_feed_url`
- `rel`
- `source`
Notes:
- preserves position, `medium`, target GUID, target URL, and `rel`, the same
  as `feed_remote_items_raw`
- powers the derived `publisher` include for tracks in the read API

### `live_events`
Purpose: current `pending` and `live` `podcast:liveItem` rows.
Columns:
- `live_item_guid`
- `feed_guid`
- `title`
- `content_link`
- `status`
- `scheduled_start`
- `scheduled_end`
- `created_at`
- `updated_at`
- `live_value_uri`
- `live_value_protocol`
- `live_values`
Notes:
- replaced on each ingest
- ended live items with enclosures are promoted into normal tracks
- `live_value_uri` and `live_value_protocol` hold the `uri` and `protocol` of
  the item's `podcast:liveValue` element: the relay link (ADR 0064 §3). Each
  is nullable. Migration 0044.
- `live_values` is a JSON list of `{uri, protocol}` objects in feed sequence,
  from the `podcast:liveValue` elements of the item (ADR 0125). The default is
  `[]`. `live_value_uri` and `live_value_protocol` give the first entry.
  Migration 0077.

### `observed_at` in the source layers
In the seven `source_*` tables from `source_contributor_claims` to
`source_platform_claims`, `observed_at` is the time of the last change of the
layer for the feed (ADR 0116).

### `source_contributor_claims`
Purpose: preserved contributor evidence such as `podcast:person` and other contributor claims.
Columns:
- `id`
- `feed_guid`
- `entity_type`
- `entity_id`
- `position`
- `name`
- `role`
- `role_norm`
- `group_name`
- `href`
- `img`
- `npub`
- `target_feed_guid`
- `target_feed_url`
- `source`
- `extraction_path`
- `observed_at`
Notes:
- stores contributor `name`, `role`, normalized role, group, `href`, `img`,
  and row-scoped `npub`
- evidence is attached to a feed or track, not to a canonical contributor
  profile
- `target_feed_guid` and `target_feed_url` hold the person feed that a
  `podcast:person` names. Migration 0082, ADR 0130.

### `source_entity_ids`
Purpose: preserved source-level IDs such as `npub`, MusicBrainz IDs, ISRCs, and platform-native IDs.
Columns:
- `id`
- `feed_guid`
- `entity_type`
- `entity_id`
- `position`
- `scheme`
- `value`
- `source`
- `extraction_path`
- `observed_at`
Notes:
- `podcast:txt purpose="npub"` is stored as `scheme = "nostr_npub"`
- IDs are entity-level source evidence; they are not promoted into canonical
  artist or contributor identity

### `source_entity_links`
Purpose: preserved typed links such as websites, self-feed links, and release pages.
Columns:
- `id`
- `feed_guid`
- `entity_type`
- `entity_id`
- `position`
- `link_type`
- `url`
- `source`
- `extraction_path`
- `observed_at`
- `label`
Notes:
- `label` holds the node value of a `podcast:funding` tag (ADR 0082 section 2).
  It is null for each other link type.
- a funding row has the `link_type` `funding` and the `source` `podcast_funding`

### `source_release_claims`
Purpose: preserved release-like claims from feeds, tracks, and live items.
Columns:
- `id`
- `feed_guid`
- `entity_type`
- `entity_id`
- `position`
- `claim_type`
- `claim_value`
- `source`
- `extraction_path`
- `observed_at`

### `source_item_enclosures`
Purpose: preserved primary and alternate enclosure variants for tracks and live items.
Columns:
- `id`
- `feed_guid`
- `entity_type`
- `entity_id`
- `position`
- `url`
- `mime_type`
- `bytes`
- `rel`
- `title`
- `is_primary`
- `source`
- `extraction_path`
- `observed_at`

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
Columns:
- `id`
- `feed_guid`
- `entity_type`
- `entity_id`
- `position`
- `url`
- `mime_type`
- `language`
- `rel`
- `source`
- `extraction_path`
- `observed_at`

### `source_platform_claims`
Purpose: preserved feed-level platform evidence such as `wavlake`, `fountain`, or `rss_blue`.
Columns:
- `id`
- `feed_guid`
- `platform_key`
- `url`
- `owner_name`
- `source`
- `extraction_path`
- `observed_at`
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
URL of a record (ADR 0067 section 2), or of a counted refusal of that URL
(ADR 0110 section 10).
Key columns:
- `feed_guid` (primary key)
- `source_url`
- `first_gone_at`
- `last_gone_at`
- `last_status`
- `kind`
- `last_error`

Notes:
- `kind` is `gone` or `refused`. The default is `gone`. Migration 0071.
- `last_error` holds at most 500 characters of the last counted refusal text (ADR 0138, migration 0089).
- A gone answer sets `last_error` to null. Rows from earlier releases start with null.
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

## Block, Copy and GUID Tables

### `feed_blocks`
Purpose: a block on one feed GUID or one exact feed URL (ADR 0053 section 1).
Migration 0038.
Columns:
- `block_id`
- `kind`
- `value`
- `reason`
- `blocked_at`
- `allowed_group`

Notes:
- `block_id` is the primary key
- `kind` is `guid` or `url`. One `kind` and `value` pair has at most one row
- a `FeedBlocked` event writes a row, and a `FeedUnblocked` event removes one.
  Thus a community node holds the same rows
- `allowed_group` is null, `music` or `podcast`. A row with a group refuses
  each other group (ADR 0113). Migration 0073.

### `feed_copies`
Purpose: a summary of each mirror body, one row for each pair of GUID and URL
(ADR 0058 section 1). Migration 0040.
Columns:
- `feed_guid`
- `url`
- `first_seen`
- `last_seen`
- `title`
- `item_guids`
- `feed_recipients`
- `track_recipients`
- `summary_digest`
- `resolution`
- `resolution_reason`
- `resolved_at`
- `resolved_digest`
- `item_titles`
- `image_url`
- `remote_items`
- `remote_items_digest`
- `resolved_remote_items_digest`
- `item_durations`
- `item_enclosure_urls`
- `item_pub_dates`
- `author`

Notes:
- the primary key is `feed_guid` and `url`
- a `FeedCopyObserved` event writes the summary. A `FeedCopyResolved` event
  writes the resolution
- `resolution` is null, `keep_source` or `relocate`
- `last_seen` is local to the primary, so it is null on a community node
- migration 0049 adds `item_titles` and `image_url`. Migration 0050 adds the
  three remote item columns. Migration 0052 adds the three item fact columns
  and `author`.

### `feed_copy_overflow`
Purpose: the count of mirror bodies that arrived at a new URL after the GUID
had the maximum number of copy rows (ADR 0058 section 1a). Migration 0040.
Columns:
- `feed_guid`
- `count`

Notes:
- `feed_guid` is the primary key
- local to the primary ingest path. A community node does not write it

### `feed_guid_supersessions`
Purpose: the link from an old feed GUID to the GUID that replaced it (ADR 0052
section 5, ADR 0106 section 2). Migration 0042.
Columns:
- `old_guid`
- `new_guid`
- `source_url`
- `superseded_at`

Notes:
- `old_guid` is the primary key
- the link is for navigation only. A `404` for the old GUID gives
  `superseded_by`

## Medium Group Tables

### `node_medium_groups`
Purpose: the group set of the node, in the sequence of `NODE_MEDIUMS`
(ADR 0110 section 2). Migration 0068.
Columns:
- `position`
- `medium_group`
- `admission`

Notes:
- `position` is the primary key, and `medium_group` is unique

### `medium_admission_urls`
Purpose: the admission list of each group (ADR 0110 section 3). Migration 0069.
Columns:
- `medium_group`
- `url`

Notes:
- the primary key is `medium_group` and `url`
- local operator data. The list is not in the event log

## Quality and Search Tables

### `entity_quality`
Purpose: cached quality scores for internal entity/search workflows.
Columns:
- `entity_type`
- `entity_id`
- `score`
- `computed_at`

Notes:
- the primary key is `entity_type` and `entity_id`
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
  a word, `&`, single letters with a full stop between them, the words
  `ft` and `featuring`, a full-width form and a Latin ligature. The node changes the query text with the same
  function
- the table holds no entity type, entity ID or medium. `search_entities` maps
  each rowid to its entity (ADR 0022)
- a delete is a `DELETE` by rowid. `delete_feed_sql` and `delete_track_sql`
  delete the rows of a feed and its tracks (ADR 0078 sections 2 and 3)

### `search_entities`
Purpose: companion lookup table for `search_index` row-to-entity resolution.
Columns:
- `rowid`
- `entity_type`
- `entity_id`
- `medium_group`

## Events and Replication

### `events`
Purpose: signed event log for all replicated mutations. A node only adds
events. The operator step of ADR 0134 removes the repeated replace events, so
`seq` can have gaps.
Key columns:
- `event_id`
- `event_type`
- `payload_json`
- `subject_guid`
- `signed_by`
- `signature`
- `seq`
- `created_at`
- `warnings_json`

`feed_url_observed` is one `event_type` value. Its payload carries `url`,
`feed_guid`, and `observed_at`. The primary node signs and sends it on each
new URL-to-GUID observation. A community node applies it to
`feed_url_observations`. Deploy each community node before the primary node
sends this type. ADR 0049 section 1.

### `feed_crawl_cache`
Purpose: content-hash deduplication cache for crawler submissions.
Columns:
- `feed_url`
- `content_hash`
- `crawled_at`

### `node_sync_state`
Purpose: per-peer replication cursor state.
Columns:
- `node_pubkey`
- `last_seq`
- `last_seen_at`

### `peer_nodes`
Purpose: known community-node registry for push replication.
Columns:
- `node_pubkey`
- `node_url`
- `discovered_at`
- `last_push_at`
- `consecutive_failures`

## Migration Table

### `schema_migrations`
Purpose: the version of each migration that the runner applied (ADR 0046). The
runner in `src/db.rs` makes this table. `src/schema.sql` does not hold it.
Columns:
- `version`
- `applied_at`

Notes:
- `version` is the primary key
