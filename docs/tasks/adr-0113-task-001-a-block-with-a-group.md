# ADR 0113 Task 001: A Block With A Group

Owner: [ADR 0113](../adr/0113-a-block-can-apply-to-one-group.md).

Repository: `stophammer`. This work is for the release after 0.23.0. Start
it only when ADR 0113 is Accepted.

- Operator choice of 2026-11-28: the row names the one group that it allows
  (ADR 0113 Status). The names are `allowed_group` and `block_except_group`.

## Goal

A `feed_blocks` row can name the group that it allows. It refuses a feed
body when the medium of the body is not in that group. ADR 0110 §10.2
counts its refusal.

## Steps

1. Add a migration with the next free number. It adds the column
   `allowed_group TEXT` to `feed_blocks`, with a `CHECK` that allows NULL or
   a group name of ADR 0110 §1. Make the same change in `src/schema.sql`.
2. `src/event.rs:377`: `FeedBlockedPayload` gets
   `allowed_group: Option<String>` with `#[serde(default,
   skip_serializing_if = "Option::is_none")]` (ADR 0113 §4 item 3).
3. `src/db.rs`: `insert_feed_block` writes the group, and the row type of
   `GET /v1/blocks` gives it. `find_feed_block` (`src/db.rs:5323`) takes the
   class of the declared medium (`Option<MediumClass>`, `None` when the
   request has no feed body). A row with a group matches when the class is
   not `Group` of that group. A request with no feed body matches each URL
   row (ADR 0113 §2 item 4).
4. `src/api.rs:3101` to `:3125`: the ingest check gives `find_feed_block` the
   class of `feed_data.raw_medium`, from
   `stophammer_parser::medium_group::classify`. A match by a row with a group
   is a counted refusal of ADR 0110 §10.2 when the other conditions of §10.2
   apply. Use the existing counted refusal path of ADR 0110 task 008. A
   match by a row with no group stays out of the count. The answer is
   `blocked` in the two conditions.
5. `POST /v1/blocks` accepts `allowed_group`. A name that is not a group
   gives status 400. `DELETE /v1/feeds/{guid}` accepts
   `block_except_group`. The GUID row and the URL row then name the group.
   `block_except_group` with `block=false` gives status 400.
6. `src/apply.rs`: the apply of `FeedBlocked` stores the group.
7. `docs/API.md`, `src/openapi.rs` and `tests/fixtures/v1-schema-fields.json`
   give the new field and the new query.
8. Add `tests/adr0113_block_group_tests.rs` with the five tests of ADR 0113
   §Verification. Each assertion message names ADR 0113 and the fix.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Block table and its lookup | extend | `src/db.rs` | `find_feed_block` and `insert_feed_block` get the group |
| Block events | extend | `src/event.rs` | `FeedBlockedPayload` gets the optional group |
| Ingest block check | extend | `src/api.rs` | It gives the class of the declared medium |
| Counted refusals of a held feed | reuse | `src/api.rs` | The path of ADR 0110 task 008 |
| Medium group map | reuse | `stophammer-parser/src/medium_group.rs` | `classify` gives the class of a medium |

## Acceptance Criteria

Each criterion is mechanical.

1. The five tests of ADR 0113 §Verification pass.
2. The tests of ADR 0053 and of ADR 0110 §10 pass with no change.
3. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.

## After the deploy (operator)

The agent gives the commands with the block IDs after the deploy.

1. The four Phantom Power rows of ADR 0113 §6 item 1: delete each row with
   `DELETE /v1/blocks/{block_id}`. Then write it again with `POST /v1/blocks`
   and `"allowed_group": "podcast"`.
2. 12 Rods Tour Eclipse (ADR 0113 §6 item 2): write a GUID row for
   `fe36cad5-121c-5eed-a762-69da9da4f5c8` and a URL row for its feed URL,
   each with `"allowed_group": "music"`.
