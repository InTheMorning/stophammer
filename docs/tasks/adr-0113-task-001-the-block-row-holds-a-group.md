# ADR 0113 Task 001: The Block Row Holds A Group

Owner: [ADR 0113](../adr/0113-a-block-can-apply-to-one-group.md) §1 and §4
items 3 and 4.

Repository: `stophammer`, branch `adr0039-after-0.23.0`. This work is for the
release after 0.23.0. Do tasks 001, 002 and 003 in sequence. This task stores
the group and carries it in the event. It does not change the ingest check.

- Operator choice of 2026-11-28: the row names the one group that it allows
  (ADR 0113 Status). The names are `allowed_group` and `block_except_group`.
- Operator choice of 2026-11-28: each task changes the user docs in the same
  commit as its code, so that the docs describe the behavior of the branch.

## Goal

A `feed_blocks` row and a `FeedBlocked` event can hold `allowed_group`. Each
row of today has no group, and each event with no group has the same JSON as
before.

## Steps

1. Add `migrations/0073_feed_block_allowed_group.sql` and its entry in the
   list of migrations in `src/db.rs`. It adds the column
   `allowed_group TEXT CHECK (allowed_group IS NULL OR allowed_group IN
   ('music', 'podcast'))` to `feed_blocks`. Make the same change in
   `src/schema.sql`. Add its hash to `tests/fixtures/migration_sha256.txt`,
   and move the version in `tests/migration_tests.rs` to 67.
2. `src/model.rs:649`: `FeedBlock` gets `allowed_group: Option<String>` with
   `#[serde(default, skip_serializing_if = "Option::is_none")]`.
3. `src/event.rs:377`: `FeedBlockedPayload` gets the same field with the
   same `serde` attributes (ADR 0113 §4 item 3).
4. `src/db.rs`: `insert_feed_block` (`:5211`) writes the field, and
   `list_feed_blocks` (`:5281`) and `find_feed_block` (`:5323`) read it. Do
   not change the match rule of `find_feed_block` in this task.
5. `src/apply.rs:203`: the apply of `FeedBlocked` stores the field.
6. Each function that makes a `FeedBlock` or a `FeedBlockedPayload` gives
   `allowed_group: None`. Examples are `POST /v1/blocks`, the retirement of
   `DELETE /v1/feeds/{guid}` and the seed of ADR 0053 §2.
7. Add `tests/adr0113_block_group_tests.rs` with these tests:
   - `a_community_node_stores_the_allowed_group`: apply a `FeedBlocked`
     event with `allowed_group: Some("music")`. `list_feed_blocks` gives the
     row with the group (ADR 0113 §Verification item 4).
   - `a_feed_blocked_payload_with_no_group_keeps_its_json`: the JSON of a
     `FeedBlockedPayload` with no group is the same text as a fixed string of
     the JSON of today (ADR 0113 §Verification item 5).
   - `a_payload_of_an_earlier_node_reads_with_no_group`: the JSON of today
     reads into a `FeedBlockedPayload` with `allowed_group: None`.
   - `the_migration_refuses_an_unknown_group`: an insert with
     `allowed_group = 'video'` fails.
   Each assertion message names ADR 0113 and the fix.
8. User docs. `docs/API.md` §`GET /v1/blocks` and §`POST /v1/blocks`: the
   answer row can give `allowed_group`, and the field is absent when the row
   has no group. Do not document a request field in this task. Task 003 adds
   it.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Migration runner | reuse | `src/db.rs` | `run_migrations` |
| Block row type | extend | `src/model.rs` | `FeedBlock` gets the optional group |
| Block events | extend | `src/event.rs` | `FeedBlockedPayload` gets the optional group |
| Block table functions | extend | `src/db.rs` | `insert_feed_block`, `list_feed_blocks` and `find_feed_block` read and write the group |
| Event apply | extend | `src/apply.rs` | The `FeedBlocked` arm stores the group |
| Test helpers | reuse | `tests/common/mod.rs` | The shared test database helpers |

## Acceptance Criteria

Mechanical criteria:

1. The four tests of step 7 pass.
2. The tests in `tests/adr0053_*.rs` pass with no change to an assertion.
3. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Manual criterion, done by the main session in the last review, because no
test reads the prose of `docs/API.md`:

4. `docs/API.md` gives the answer field of step 8 and names no request field.

Visual criteria: none.
