# ADR 0039 Task 001: Test Two Feeds With One Item GUID

Owner: [ADR 0039](../adr/0039-feed-scoped-track-identity-routes.md).

Repository: `stophammer`. Source: musicindex-research commit `03ef5ad`,
`research_notes/aggregation/stophammer-shared-item-guid-questions.md`
section 4.

- Operator choice of 2026-11-28: add one test for two feeds with one item
  GUID. No ADR, because ADR 0039 states the rule. The backup of
  2026-11-27 has 9 item GUIDs in more than one feed, and no test examines the
  409 body of this condition.

## Goal

One test proves the behavior of ADR 0039 when two feeds have the same item
GUID. Change no code in `src/`. If the test shows a defect, stop and report
it.

## Steps

1. Add the file `tests/adr0039_shared_item_guid_tests.rs` with one test,
   `two_feeds_with_one_item_guid_keep_two_rows`.
2. Write two feeds, `feed-a` and `feed-b`, each with one track that has the
   item GUID `shared-item`. Give the two tracks different titles.
3. Examine these results:
   - The `tracks` table has two rows with the item GUID `shared-item`, one
     for each feed.
   - `GET /v1/tracks/shared-item` gives status 409. The body has
     `code: "ambiguous_track_guid"`, `track_guid: "shared-item"` and two
     candidates, one for each feed. Each candidate has the feed GUID and the
     href of the feed-scoped route, as `src/api.rs` makes them.
   - `PATCH /v1/tracks/shared-item`, with the authorization that the route
     needs, gives the same 409 body. The two track rows do not change.
   - `GET /v1/feeds/feed-a/tracks/shared-item` and
     `GET /v1/feeds/feed-b/tracks/shared-item` give status 200, and each
     gives the title of its own track.
4. Each assertion message starts with
   `ADR 0039: two feeds can have one item GUID.` and then names the fix.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Test database and signer | reuse | `tests/common/mod.rs` | The shared test helpers |
| Route call with a PATCH | reuse | `tests/patch_event_tests.rs` | Copy the pattern of the request, not the file |
| The 409 body | reuse | `src/api.rs` | `ambiguous_track_guid_body` gives the fields |

## Acceptance Criteria

Each criterion is mechanical.

1. The test passes:
   `cargo test --test adr0039_shared_item_guid_tests`.
2. The test fails when the 409 answer of `GET /v1/tracks/{guid}` is changed
   to give the first row.
3. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.
