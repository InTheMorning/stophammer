# ADR 0116: A Replace Event With No Change Is Not Written

## Status
Proposed on 2026-11-30. The operator must accept this record before code
changes. No code is written.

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
  changed body. It makes a new event for each layer, also when the rows of
  the layer did not change.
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
- The API gives `observed_at` on the source rows (`docs/API.md`). The
  value is now the time of the last accepted body. After this decision it is
  the time of the last body that changed the layer.

## Decision

1. The primary compares the payload of a `*_replaced` event of a source
   layer with the current rows of that layer for the same feed. It ignores
   each `observed_at`. When the two are equal, the primary does not write the
   event. The primary compares in the ingest
   transaction, against the rows in the database. It does not read the
   event log.
2. When the primary does not write the event, the rows of the layer do not
   change. Each row keeps its `observed_at`.
3. Item 1 applies to each `*_replaced` event of a source layer. A test lists
   the types. A new type is in the list or is named as an exception in this
   record.
4. The events in the log do not change. This record does not remove or
   compact an event. A removal changes the sequence numbers that ADR 0036
   signs and the catch-up of a community node, so it needs its own record.

## Open Points For The Operator

1. Accept or reject the change of meaning of `observed_at` in the API
   (Context, last item). A client that shows "last seen" from this field
   then shows the time of the last change. musicindex.org, HitIt and Studio
   must be examined before the acceptance.
2. Decide if a compaction of the existing events is wanted. Without it, the
   file does not become smaller. Only its growth becomes slower.

## Consequences

- Inference: the growth of the `events` table falls by approximately one
  half, from the count of the research note.
- Sync and push send fewer events. A community node gets the same rows.
- The ingest transaction reads the current rows of each layer before it
  writes. The reads use the index on the feed GUID of each table.
- The acceptance criteria of the task are mechanical:
  - A test ingests the same layer twice with a different body and finds one
    event of that type.
  - A test ingests a changed layer and finds two events.
  - A test compares the rows of a community node with the rows of the
    primary after the two ingests.
