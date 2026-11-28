# ADR 0110 Task 011: The Podcast Limits And The Ordered Push Batches

Owner: [ADR 0112](../adr/0112-the-podcast-ingest-limits-and-the-push-batches.md)
§1 to §5. [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md)
§4.5 gives the group table.

Repository: `stophammer` and `stophammer-crawler`, with one commit in each.
It needs task 003.

**Do not start this task before the operator accepts ADR 0112.** ADR 0112 is
Proposed on 2026-11-28.

## Goal

The crawler sends no `podcast_namespace`. The primary pushes the events of
each write in ordered batches with `prev_seq`, through one queue for each
peer. A community node refuses a gap with status 409 and rebuilds the search
rows one time for each batch. After these steps, the `podcast` row of the
group table gets 16 MiB and 5,000 items.

## Steps

1. `stophammer-crawler`: the ingest request sets `podcast_namespace` to
   `None` in `feed_data` (ADR 0112 §2). Find the place where the crawler
   builds the ingest body in `src/crawl.rs`. The other uses of the parser
   output do not change.
2. `src/sync.rs`: `PushRequest` gets `prev_seq: Option<i64>`. An absent
   value keeps the behavior of today, so a primary of an earlier release
   still pushes (ADR 0112 Consequences).
3. `src/api.rs`: replace the `tokio::spawn(fan_out_push(...))` calls with a
   send to one push queue for each peer (ADR 0112 §3.1 and §3.2).
   - Each call site gives its events to one shared push service in
     `AppState`.
   - The service divides the events into batches of 1,000 events or less
     and a body of 2 MiB or less. It uses the limits of
     `src/community.rs:54` and `:57`. Make the two constants public, or move
     them to `src/sync.rs`, and use them from both sides.
   - The service sends the batches of one peer one at a time, in the
     sequence of the event log.
   - The retry, the eviction and the response check of `fan_out_push_inner`
     stay.
4. After a failed batch or a 409, the service drops the remaining batches
   of that write for that peer (ADR 0112 §3.5). A 409 is not a failure, so
   `handle_push_failure` does not count it.
5. The service does not push one event with a body larger than 2 MiB. It
   stops before that event (ADR 0112 §3.6).
6. `src/community.rs`, `handle_sync_push`: refuse with status 409 when
   `prev_seq` is larger than the cursor (`SYNC_CURSOR_KEY`). Apply a push
   with a smaller or equal `prev_seq`, as today (ADR 0112 §3.4).
7. `src/apply.rs`: in a batch apply, collect the feed GUIDs of the
   `TrackUpserted` events. Call `db::sync_source_read_models_for_feed` one
   time for each feed after the batch, not after each event (ADR 0112 §4).
   The apply of one event outside a batch keeps its rebuild.
8. After steps 1 to 7 pass the gate, set the `podcast` row of the group
   table of task 003 to 16 MiB and 5,000 items (ADR 0112 §1 and §5). Make
   no environment variable (ADR 0112 open point 1, unless the acceptance
   changes it).
9. Docs: `docs/API.md` gives `prev_seq` and the 409 of `POST /sync/push`.
   Update `src/openapi.rs` and `tests/fixtures/v1-schema-fields.json` if
   they give the push route. The release notes of the next candidate tell
   community nodes to upgrade.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Push fan-out | extend | `src/api.rs` | `fan_out_push_inner` keeps its retry, its eviction and its response check, and gets a queue for each peer |
| Push request | extend | `src/sync.rs` | `PushRequest` gets `prev_seq` |
| Push limits | extend | `src/community.rs` | `MAX_PUSH_EVENTS` and `MAX_PUSH_BODY_BYTES` become shared |
| Push handler | extend | `src/community.rs` | `handle_sync_push` gets the `prev_seq` check |
| Batch apply | extend | `src/apply.rs` | The batch apply rebuilds the search rows one time for each feed |
| Search rebuild | reuse | `src/db.rs` | `sync_source_read_models_for_feed` |
| Group limits table | extend | `src/api.rs` | The table of task 003. Only the `podcast` row changes |
| Crawler ingest body | extend | `stophammer-crawler/src/crawl.rs` | The ingest body sets `podcast_namespace` to `None` |

## Acceptance Criteria

Each criterion is mechanical. Each node test goes in
`tests/adr0112_push_batches_tests.rs`, except where the line names another
file.

1. The crawler ingest body has no `podcast_namespace`. Test in
   `stophammer-crawler/src/crawl.rs`: `the_ingest_body_has_no_podcast_namespace`.
2. The first ingest of a podcast with 5,000 items and 16 MiB of JSON gives
   push batches of 2 MiB or less, with 1,000 events or less. A test community
   node applies each batch with status 200. The primary counts no failure.
   Test: `a_long_podcast_pushes_in_batches`.
3. Two writes push to one peer in the sequence of the event log. Test:
   `two_writes_push_in_sequence`.
4. A push with a `prev_seq` larger than the cursor gets status 409. The
   primary counts no failure, and the poll gives the community node each
   event. A push with a `prev_seq` smaller than the cursor is applied. A push
   with no `prev_seq` is applied. Test: `a_gap_gets_409_and_the_poll_fills_it`.
5. An event larger than 2 MiB is not pushed, and the poll gives it. Test:
   `a_large_event_comes_through_the_poll`.
6. A batch apply with N tracks of one feed calls the search rebuild one time
   for that feed. Test: `a_batch_rebuilds_the_search_one_time`.
7. A podcast ingest with 501 items and 3 MB of JSON is accepted. A podcast
   ingest with 5,001 items gives status 400. A podcast body larger than
   16 MiB gives status 413. A music ingest keeps 2 MiB and 500 items. Test in
   `tests/adr0110_ingest_group_tests.rs`: `the_podcast_group_has_its_limits`.
8. Each existing push and sync test passes with no change of its assertions.
9. The gate passes in `stophammer` and in `stophammer-crawler`:
   `cargo build`, `cargo test`, `cargo clippy --all-targets -- -D warnings`
   and `cargo fmt -- --check`.

Visual criteria: none.
