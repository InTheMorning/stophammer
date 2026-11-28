# 0038: Publisher-Feed Handling — Item-Level `remoteItem` Extraction and Non-Music Listing Filter

## Status
Accepted on 2026-09-27. Superseded on 2026-11-28 by
[ADR 0111](../0111-the-publisher-links-of-a-feed-and-its-tracks.md). Read
this file for research only.

- Revised: 2026-09-27. `GET /v1/feeds/recent` keeps its `medium` parameter.
  See "Amendment Of 2026-09-27".
- Changed by: ADR 0049: it replaces the Wavlake caveat of Decision A.
- Changed by: ADR 0071 §5, on 2026-10-18: the search index holds the publisher
  feeds, and only `type=publisher` gives them. See "Amendment Of 2026-10-18".
- Changed by: ADR 0094, on 2026-11-10: the search index holds each `musicL`
  feed, and a search gives it only when `medium` names `musicL`. ADR 0100
  items 7 to 9 restate the two search changes.

## Date
2026-04-18

## Context

Stophammer ingests three `podcast:medium` values that show up in real feeds:
`music`, `publisher`, and `musicL`. Only `music` feeds carry tracks that
clients want for music discovery. `publisher` feeds are container/aggregator
feeds whose job is to declare cross-feed relationships via
`podcast:remoteItem`; `musicL` feeds are playlist containers. Both are kept
in the store because the verifier chain and the derived publisher view need
them to build the cross-feed graph, but they are not music feeds.

Two gaps in current behavior motivate this ADR:

### Gap 1 — item-level `remoteItem` is dropped

`stophammer-parser::engine::extract_feed_remote_items` walks direct children
of `<channel>` and persists them into `feed_remote_items_raw` with
`position`, `medium`, `remote_feed_guid`, and `remote_feed_url`. The derived
`publisher` view on `GET /v1/feeds/{guid}` reads that table to report
`music_to_publisher` / `publisher_to_music` direction and
`reciprocal_declared` / `two_way_validated` flags.

The Podcast Namespace spec also allows `podcast:remoteItem` at the `<item>`
level. Today, Stophammer only parses item-level `<podcast:remoteItem>` when
it appears as a child of `<podcast:valueTimeSplit>` (see
`extract_value_time_splits` in `stophammer-parser/src/engine.rs:594`).
Direct item-level `<podcast:remoteItem medium="publisher">` declarations —
used by some publishers to attach per-track publisher context distinct from
the channel-level declaration — are silently dropped by the parser. That
means per-track publisher links never reach the ingest transaction and
cannot participate in reciprocal validation.

### Gap 2 — publisher and musicL feeds leak into public listings

The read layer does not filter by medium. Publisher feed
`4dfd6ec2-2849-568f-ba60-c5f67417afbf` was observed being returned as a
regular feed. Confirmed leak points:

| Endpoint | Current filter | Problem |
|---|---|---|
| `GET /v1/feeds/{guid}` (`src/query.rs:~478`) | none | acceptable — direct lookup should stay permissive |
| `GET /v1/feeds/recent` (`src/query.rs:~1232`) | `lower(raw_medium) = lower(?1)`, defaults to `music` | overridable via `?medium=` query param |
| `GET /v1/search` (`src/search.rs:~329`) | `entity_type='feed'` only | publisher / musicL / null mediums appear in results |
| `GET /v1/publishers/{publisher}` (`src/query.rs:~1788`, `~1889`) | `publisher_text` only | non-music feeds counted and listed |
| `populate_search_index` in `sync_source_read_models_for_feed` (`src/db.rs:~1190`) | indexes every feed | indexes non-music feeds |

## Decisions

### Decision A — extract item-level `podcast:remoteItem`

Extract item-level `podcast:remoteItem` declarations that appear as direct
children of `<item>` (not inside `valueTimeSplit`) and persist them as
source-truth evidence attached to the track.

#### Parser

`stophammer-parser`:

- Add `remote_items: Vec<IngestRemoteFeedRef>` to `IngestTrackData`
  (`stophammer-parser/src/types.rs`).
- Add `extract_item_remote_items(item: &roxmltree::Node)` in
  `stophammer-parser/src/engine.rs`. It mirrors
  `extract_feed_remote_items`, skipping any `remoteItem` whose ancestor is a
  `valueTimeSplit` so the existing VTS path remains the single source for
  value-split remote references.
- Wire the new extractor into the track-building loop next to `persons`,
  `entity_ids`, `links`.

#### Wire types

`stophammer/src/ingest.rs`:

- Add `#[serde(default)] pub remote_items: Vec<IngestRemoteFeedRef>` to
  `IngestTrackData` so older crawlers that omit the field continue to
  validate.

#### Storage

Add `track_remote_items_raw`, parallel to `feed_remote_items_raw`:

```sql
CREATE TABLE IF NOT EXISTS track_remote_items_raw (
    id               INTEGER PRIMARY KEY,
    track_guid       TEXT NOT NULL REFERENCES tracks(track_guid),
    position         INTEGER NOT NULL,
    medium           TEXT,
    remote_feed_guid TEXT NOT NULL,
    remote_feed_url  TEXT,
    source           TEXT NOT NULL DEFAULT 'podcast_remote_item',
    UNIQUE(track_guid, position)
) STRICT;

CREATE INDEX idx_track_remote_items_track ON track_remote_items_raw(track_guid);
CREATE INDEX idx_track_remote_items_guid  ON track_remote_items_raw(remote_feed_guid);
```

Ingest replaces the set atomically per track, matching the
`*_replaced` snapshot pattern used elsewhere (see
`feed_remote_items_replaced` event). Introduce a new event type
`track_remote_items_replaced` with `subject_guid = track_guid`.

#### API surface

`GET /v1/tracks/{guid}`:

- add `remote_items` as a new opt-in value for the `include` parameter
- include the derived `publisher` view (same shape as the feed-level variant)
  when the include list contains `publisher`, fed by the track's own
  declarations

The feed-level `publisher` view is unchanged. An item-level publisher link
supplements, never overrides, the feed-level one in v1.

#### Publisher text inheritance (ADR 0035 interaction)

The stored `tracks.publisher` text still inherits from the parent feed's
resolved publisher text. Item-level remote items are recorded as *evidence*;
they do not replace the stored string. A future ADR may use item-level
reciprocal declarations to override `tracks.publisher`, but that decision is
deferred so item-level extraction can ship without re-opening the v1
publisher-text policy.

##### Wavlake caveat (ADR 0035)

> Superseded by [ADR 0049](0049-publisher-relationships-are-rss-facts.md).
> This section and the Wavlake statements in Consequences state no rule.

ADR 0035 fixes `feeds.publisher = "Wavlake"` for any feed whose canonical
URL is on `wavlake.com` and has a channel-level publisher `remoteItem`
(see `is_wavlake_url` + the `wavlake_pub_feed` branch in `src/api.rs`).
Because `tracks.publisher` inherits from the parent feed, Wavlake tracks
also store `"Wavlake"`. On Wavlake feeds, publisher `remoteItem`
declarations point at the Wavlake platform-aggregator feed, not a label,
so their publisher semantics are not directly applicable.

ADR 0038 must preserve this:

1. Item-level `remoteItem medium="publisher"` elements on Wavlake feeds
   are still extracted and persisted to `track_remote_items_raw` as
   source-truth evidence — the parser does **not** special-case them.
2. Neither the ingest transaction nor any derived view writes back into
   `tracks.publisher` / `feeds.publisher` based on item-level evidence.
   The inherited `"Wavlake"` string is authoritative for v1.
3. The derived `publisher` view on `/v1/tracks/{guid}?include=publisher`
   reports raw direction/reciprocal flags computed from
   `track_remote_items_raw`. For Wavlake tracks this view reflects the
   Wavlake-aggregator link and is evidence only; callers displaying a
   publisher label must read `publisher_text`, not the derived view.
4. Any future ADR that promotes item-level evidence to override stored
   publisher text must explicitly address the Wavlake exception before
   relaxing this rule.

### Decision B — whitelist music-only for public listings and search

Public list and search endpoints return only feeds with `raw_medium = 'music'`.
Publisher, musicL, null, and any unknown medium are excluded. Direct GUID
lookup (`GET /v1/feeds/{guid}`) continues to return any feed regardless of
medium so callers can still inspect containers and act on the `raw_medium`
field in the response.

No new "list publisher feeds" endpoint is added in this ADR. Publisher feeds
remain reachable via direct GUID lookup and via the `publisher` derived view
on music feeds. A future ADR can introduce a dedicated container listing if
a real consumer appears.

#### Read-layer changes

- `GET /v1/feeds/recent` (`src/query.rs`): drop the `medium` query param from
  `RecentFeedsParams`; hard-code `WHERE raw_medium = 'music'`. Update
  `src/openapi.rs` to remove the parameter.
- `GET /v1/search` (`src/search.rs`): add an `INNER JOIN feeds` with
  `feeds.raw_medium = 'music'` on rows where `entity_type = 'feed'`. Track
  search rows are unaffected; they already only exist for music tracks.
- `GET /v1/publishers/{publisher}` (`src/query.rs`): add
  `AND raw_medium = 'music'` to the feeds sub-query and to the aggregate
  `feed_count` / `track_count` query on `GET /v1/publishers` so the
  aggregate matches the detail listing.
- `GET /v1/feeds/{guid}`: **no change**. Permissive direct lookup is the
  documented escape hatch for inspecting non-music feeds.

#### Search-index population

`sync_source_read_models_for_feed` in `src/db.rs` (the `populate_search_index`
call on the feed-entity branch): skip insertion when `raw_medium != 'music'`,
and delete any pre-existing `entity_type='feed'` row for that GUID so the
index stays coherent if a feed's medium changes between ingests. Reuse
`medium::is_music` from `src/medium.rs` rather than inline string matching.

#### Tests

- **Search**: ingest one music feed + one publisher feed with matching
  title; assert `GET /v1/search?q=<term>` returns only the music feed.
- **Recent**: ingest both mediums; assert `GET /v1/feeds/recent` returns
  only the music feed.
- **Publisher detail**: ingest two feeds with the same `publisher_text` —
  one music, one publisher — assert `GET /v1/publishers/{publisher}` lists
  only the music feed.
- **Direct lookup preserved**: `GET /v1/feeds/{publisher_guid}` still
  returns 200 with `raw_medium='publisher'`.
- **Re-index coherence**: ingest as music, re-ingest as publisher, call
  `sync_source_read_models_for_feed`, assert the feed-entity row is gone
  from `search_index`.

#### Docs

- `docs/API.md`: note on `/v1/feeds/recent`, `/v1/search`, and
  `/v1/publishers/{publisher}` that results are whitelisted to
  `raw_medium='music'`. Remove the `medium` query param from the
  `/v1/feeds/recent` entry. Leave the `/v1/feeds/{guid}` note about
  `raw_medium` being returned as-is.
- `docs/schema-reference.md`: record the policy so future query work
  defaults to the same whitelist.
- Regenerate static OpenAPI previews via `cargo run --bin gen_openapi` if
  they are checked in.

## Amendment Of 2026-09-27

`GET /v1/feeds/recent` keeps the `medium` parameter, and the Read-layer change
of Decision B for this route does not apply. With no parameter, the route gives
only `music` feeds. Another medium is an explicit request of the client, so a
container never enters the default list. A removal of the parameter would be a
breaking change of `v1` under
[ADR 0044](0044-api-contract-declares-its-fields.md).

The other parts of Decision A and Decision B are implemented on this date.

## Amendment Of 2026-10-18

[ADR 0071](0071-a-list-row-links-what-it-names.md) §5 changes Decision B for
search. The search index holds each publisher feed as an entity of the type
`publisher`. Only a search with `type=publisher` gives such a row. A search with
`type=feed`, with `type=track` or with no `type` gives only music feeds and
their tracks, as before. A `musicL` feed and a feed with no medium stay out of
the index.

## Consequences

- Item-level publisher declarations are preserved as source-truth and become
  queryable and replicable.
- Reciprocal validation becomes available per-track, which is the minimum
  requirement for future per-track publisher confirmation.
- Replication gains one new event type (`track_remote_items_replaced`) and
  one new table; peers must accept the new event before running the
  migration or they will log unknown-event warnings.
- Publisher and musicL feeds no longer appear in recent, search, or
  publisher-detail listings. Callers that need them use the direct GUID
  endpoint or the `publisher` view on a music feed.
- The `medium` query param on `/v1/feeds/recent` is removed. No known
  caller relied on it.
- No change to feed-level publisher behavior, `feed_remote_items_raw`, or
  the existing `publisher` view on feed reads.
- `tracks.publisher_text` semantics from ADR 0035 are unchanged; the "can
  item-level override feed-level" question is explicitly deferred.
- Wavlake feeds continue to store `"Wavlake"` as both feed- and
  track-level publisher text. Item-level publisher `remoteItem` elements
  on Wavlake tracks are captured as evidence in `track_remote_items_raw`
  but never rewrite stored publisher text and never participate in
  reciprocal validation for the purpose of deriving a label name.

## Out of scope

- Overriding `tracks.publisher_text` from item-level declarations.
- A dedicated listing endpoint for publisher / musicL container feeds.
- Canonical artist/publisher identity graphs.
- Admin mutation of item-level remote items (they are ingest-only, like
  feed-level remote items today).
- Changes to ingest policy or the verifier chain — non-music feeds are
  still stored; only their visibility in list/search paths is restricted.
- Re-ingest tooling; operators who want backfill run a normal crawler
  replay with `--force`, which repopulates the new table and re-syncs the
  search index on the next ingest cycle.

## Implementation order

1. Parser: add `remote_items` field, `extract_item_remote_items`, tests
   against a fixture that has both channel-level and item-level
   `remoteItem medium="publisher"`.
2. Wire type: add field to `IngestTrackData` in `stophammer/src/ingest.rs`.
3. Schema + event: add `track_remote_items_raw`, add the event variant, add
   `replace_track_remote_items` DB helper, wire into ingest transaction.
4. Query layer: extend track reads with `include=remote_items` and
   `include=publisher`.
5. Listing filter: apply `raw_medium='music'` whitelist to
   `/v1/feeds/recent`, `/v1/search`, `/v1/publishers/{publisher}`, and the
   feed-entity branch of `sync_source_read_models_for_feed`. Drop the
   `medium` param from `/v1/feeds/recent` and its OpenAPI entry.
6. Docs: update `docs/API.md` (track include options, listing whitelist
   note, drop the `medium` param), `docs/schema-reference.md` (new table,
   event, policy), and the feed ingest example in the API doc to
   illustrate item-level `remote_items`.
