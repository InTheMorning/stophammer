# ADR 0110 Task 003: Ingest Selects The Chain And The Limits Of The Group

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §1.3,
§1.4, §1.6, §4.1, §4.3, §4.5 and §4.7.

Repository: `stophammer`. It needs task 002.

## Goal

`POST /ingest/feed` finds the group of the feed from its `podcast:medium`.
It refuses a feed of no group, or of a group that the node does not hold,
with a `[medium_group]` reason. It runs the chain of the group and applies
the limits of the group. This task does not change a publisher feed. Task
004 does that.

## Steps

1. `src/api.rs`, `handle_ingest_feed`: after the crawl token check and the
   block checks, and before the chain, classify `feed_data.raw_medium`:
   - `Absent`: refuse with a reason that starts with `[medium_group]`, names
     ADR 0110 §1.4 and asks the publisher to add `podcast:medium`.
   - `NoGroup`: refuse with `[medium_group]` and the medium (§1.3).
   - `Group(g)` with `g` not in `NodeMediums`: refuse with `[medium_group]`
     (§4.1).
   - `Publisher`: keep the path of today in this task. Task 004 replaces it.
   The refusal uses the early return of today (the read phase near
   `src/api.rs:2815`), so no row changes.
2. `src/verify.rs`: `AppState.chain` becomes one chain for each group of the
   node. The chain of `music` is `VERIFIER_CHAIN` with its default of today
   (§4.3). The chain of each other group is `VERIFIER_CHAIN_<GROUP>`
   (§4.4, task 002). The handler runs the chain of the group of the feed.
   Main session choice of 2026-11-28:
   - `AppState.chain` stays and holds the chain of `music`.
   - A new field `AppState.groups: Arc<NodeGroups>` holds the group set of
     the node and the chain of each group that is not `music`. Put the type
     in `src/node_mediums.rs`.
   - `NodeGroups::default()` is a node that holds `music` only, as with no
     `NODE_MEDIUMS`.
   - Add `groups: Default::default(),` to each `AppState { ... }` literal in
     `src/` and `tests/`. This is the only change to those literals. Each
     literal sets `skip_ssrf_validation`, so put the new line after it.
3. Ingest limits (§4.5): a table in code gives the maximum body size and the
   maximum item count of each group. `music` keeps 2 MiB
   (`MAX_BODY_BYTES`) and 500 items (`MAX_TRACKS_PER_INGEST`).
   - In this task, `podcast` uses the same two values.
   - [ADR 0112](../adr/0112-the-podcast-ingest-limits-and-the-push-batches.md)
     §1 gives `podcast` 16 MiB and 5,000 items. Its §5 puts the push batches
     before those values. Thus task 011 sets the values after the batches.
   - Write the table so that task 011 changes only the `podcast` row.
   - `build_router`: only `POST /ingest/feed` gets a `DefaultBodyLimit` of
     the largest size of the groups of the node, as a layer on that route.
     Each other primary route keeps 2 MiB. The community router does not
     change.
   - After the parse, the handler gives status 413 for a body larger than
     the size of the group. It gives status 400 for more items than the
     item limit, as for music today (`src/api.rs:3277`).
4. A feed that changes its medium gets the chain of its new group (§4.7).
   An accepted change writes the new `medium_group` (task 002).
5. `src/verifiers/medium_music.rs`: the verifier stays in the `music`
   chain. It does not change in this task. Task 004 removes its publisher
   branch.
6. Docs: `docs/API.md` gives the `[medium_group]` reasons. Update the
   ingest answer text in `src/openapi.rs`. `docs/verifier-guide.md` names
   `VERIFIER_CHAIN_<GROUP>`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Medium group map | reuse | `stophammer-parser/src/lib.rs` | The module `medium_group` of task 001 |
| Node group set | extend | `src/node_mediums.rs` | Task 002 did not put `NodeMediums` in `AppState`. Step 2 adds `NodeGroups` to `AppState` |
| Verifier chain | extend | `src/verify.rs` | `ChainSpec` and `build_chain` build each group chain with the same code |
| Ingest handler | extend | `src/api.rs` | `handle_ingest_feed` keeps its read phase and its early return |
| Body limit | extend | `src/api.rs` | `build_router` keeps `DefaultBodyLimit` and adds a route layer |
| Test helpers | reuse | `tests/common/mod.rs` | `test_db_pool` and `temp_signer` |

## Acceptance Criteria

Each criterion is mechanical. Each test goes in
`tests/adr0110_ingest_group_tests.rs`.

1. With no `NODE_MEDIUMS`, a music feed passes the chain of today, and a
   podcast feed is refused with a reason that starts with `[medium_group]`.
   Test: `a_music_node_refuses_a_podcast`.
2. A node with `music,podcast` refuses a feed with no `podcast:medium` and a
   `video` feed. Each reason starts with `[medium_group]`, and no row
   changes. Test: `a_feed_of_no_group_is_refused`.
3. A node with `music,podcast` and `VERIFIER_CHAIN_PODCAST=feed_guid`
   accepts a podcast feed with no value block. The podcast feed does not run
   `medium_music` or `v4v_payment`. Test: `a_podcast_runs_its_own_chain`.
4. A music ingest with 501 items gives status 400, as today. An ingest body
   larger than the size of its group gives status 413. Test:
   `each_group_applies_its_limits`.
5. A body of 3 MiB to `POST /sync/register` gives status 413 on a node with
   the group `podcast`. Test: `other_routes_keep_the_body_limit`.
6. A held music feed that comes again as `podcast` on a node with
   `music,podcast` and is accepted has `medium_group` `podcast`. Its tracks
   keep their rows. Test: `a_medium_change_moves_the_feed_to_its_group`.
7. Each existing ingest test passes with no change.
8. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.
