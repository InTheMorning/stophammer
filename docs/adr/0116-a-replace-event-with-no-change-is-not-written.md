# ADR 0116: A Replace Event With No Change Is Not Written

## Status
Accepted on 2026-12-23. The operator accepted the change of meaning of
`observed_at` (item 2) and asked for a separate record for the events that the
log already holds (item 4).
[ADR 0134](0134-the-log-drops-its-repeated-replace-events.md) is that record.

On 2026-11-30 the orchestrator session sent recommendation S4 of the
research note `musicindex-research/research_notes/performance/README.md`
(commit `817cec5`). The note asks for an ADR before a change to the event
log.

- Bar: crosses modules (the ingest transaction, the event log, the sync to
  community nodes and the API field `observed_at`) and difficult to change
  (an event that the primary does not write cannot be written later).
- Uses:
  - [ADR 0004](0004-signed-event-log.md) and
    [ADR 0036](0036-sign-event-sequence-numbers.md) for the signed event log
    and the signed sequence numbers.
  - [ADR 0025](0025-source-claims-and-canonical-music-layers.md) for the
    source claims.
  - [ADR 0112](0112-the-podcast-ingest-limits-and-the-push-batches.md) for
    the push batches.

## Date
2026-11-30

## Context

- An accepted feed body makes one `*_replaced` event for each source layer
  of the feed, for example `source_platform_claims_replaced`. The event
  holds all rows of that layer, and each row has `observed_at`.
- A crawl that gets the same body makes no event, because the content hash
  is the same. A body with a new episode or a new `lastBuildDate` is a
  changed body. The node then compares each layer with its stored rows.
- The log holds events that repeat the previous payload for four reasons:
  - Until commit `dbbf70a` (2026-10-02) the comparison read `observed_at`, so
    each changed body made a new event for each layer with rows.
  - Until commit `ef754df` (2026-12-22) it compared the rows by position. The
    stored rows and the new rows had different sequences.
  - The sequence key of the platform claims was the platform and the URL. Two
    claims can have the same platform and URL, and a different
    `extraction_path`. The backup `stophammer-20261223T065712Z.db` has 7,009
    such groups. The commit that accepts this record corrects the key.
  - A `feed_retired` event deletes the rows of the feed. The next event of
    each layer can have the payload of an earlier event, and it is necessary.
- The research note counted the events of the backup
  `stophammer-20261130T224433Z.db`. 275,795 of 557,635 events (49 %) have
  the same payload as the previous event of the same type and subject when
  the time fields are removed. These events hold 432 MB of payload. The
  `events` table is approximately 80 % of the 1.64 GB file. The note
  identifies these four types as the largest:

  | Event type | No-change events | All events |
  | --- | --- | --- |
  | `source_platform_claims_replaced` | 96,976 | 114,322 |
  | `source_entity_links_replaced` | 74,579 | 85,547 |
  | `source_item_enclosures_replaced` | 71,270 | 80,671 |
  | `source_release_claims_replaced` | 29,644 | 123,388 |

- The note marks the count for release claims as possibly low. The script
  possibly misses a time field of that type.
- Each community node gets each event through sync and the push batches of
  ADR 0112. An event that is not written is not sent.
- The API gives `observed_at` on the source rows (`docs/API.md`). Before this
  decision, the primary wrote a new value for each accepted changed body, also
  when it wrote no event. A community node did not get that value. In the
  backup of 2026-12-23, 28,159 of 194,932 source rows of the primary have a
  different `observed_at` than the same rows of a node that applied its log.

## Decision

1. The primary compares the new rows of a source layer with the stored rows
   of that layer for the same feed. It ignores each `observed_at` and the
   sequence of the rows. When the two are equal, the primary does not write
   the event. The comparison and the ingest transaction use the same writer
   connection under one lock, so no other write comes between them. The
   comparison does not read the event log.
2. When the primary does not write the event, the rows of the layer do not
   change. Each row keeps its `observed_at`. Thus `observed_at` is the time
   of the last change of the layer.
3. Item 1 applies to each `*_replaced` event of a source layer. These are the
   layers: contributor claims, entity IDs, entity links, release claims, item
   enclosures, item transcripts and platform claims. A test lists the types.
   A new type is in the list or is named as an exception in this record. The
   exceptions are the replace events with no `observed_at`: `routes_replaced`,
   `feed_routes_replaced`, `feed_remote_items_replaced`,
   `track_remote_items_replaced`, `feed_list_value_replaced` and
   `live_events_replaced`.
4. The events in the log do not change. This record does not remove or
   compact an event. A removal changes the sequence numbers that ADR 0036
   signs and the catch-up of a community node, so it needs its own record.

## Consequences

- The `events` table grows more slowly. Sync and push send fewer events.
- A community node gets the same rows as the primary, with the same
  `observed_at`, for each layer that changes after this decision. A row that
  the primary wrote again before this decision keeps its later value until the
  layer changes.
- A new rule for `role_norm` writes an event at the next changed body of the
  feed, because the comparison reads `role_norm`.
- `tests/write_amp_claim_layers_tests.rs` guards items 1 to 3 for each of the
  seven layers. It also compares the rows of a community node with the rows of
  the primary.
