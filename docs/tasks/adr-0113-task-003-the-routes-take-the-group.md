# ADR 0113 Task 003: The Routes Take The Group

Owner: [ADR 0113](../adr/0113-a-block-can-apply-to-one-group.md) §4 items 1
and 2.

Repository: `stophammer`, branch `adr0039-after-0.23.0`. Start this task
after task 002 is committed.

- Operator choice of 2026-11-28: each task changes the user docs in the same
  commit as its code.

## Goal

An operator can write a row with a group through `POST /v1/blocks` and
through a retirement.

## Steps

1. `POST /v1/blocks` accepts the optional field `allowed_group`. The node
   reads the value with `MediumGroup::from_name`
   (`stophammer-parser/src/medium_group.rs:32`). A value that gives `None`
   gets status 400 with the message
   `ADR 0113 §4: allowed_group must be music or podcast.` The answer row and
   the `FeedBlocked` event carry the group.
2. `DELETE /v1/feeds/{guid}`: `RetireParams` (`src/api.rs:5411`) gets
   `block_except_group: Option<String>`. The GUID row and the URL row of the
   retirement then hold that group. An unknown name gets status 400, as in
   step 1. `block_except_group` with `block=false` gets status 400 with the
   message `ADR 0113 §4: block_except_group needs block=true.`
3. `src/openapi.rs`: the two routes give the new field and the new query.
   Change `tests/fixtures/v1-schema-fields.json` when its test asks for it.
4. Add these tests to `tests/adr0113_block_group_tests.rs`:
   - `post_blocks_stores_an_allowed_group`: the answer and `GET /v1/blocks`
     give the group.
   - `post_blocks_refuses_an_unknown_group`: `"allowed_group": "video"`
     gets status 400.
   - `a_retirement_writes_two_rows_with_the_group`: `DELETE /v1/feeds/{guid}`
     with `block_except_group=podcast` writes the GUID row and the URL row
     with the group `podcast`, and signs two `FeedBlocked` events with it.
   - `block_except_group_needs_a_block`: the query with `block=false` gets
     status 400, and the feed is not retired.
   Each assertion message names ADR 0113 and the fix.
5. User docs:
   - `docs/API.md` §`POST /v1/blocks`: the field `allowed_group` in the
     request table and in an example, and the 400 answer.
   - `docs/API.md` §`DELETE /v1/feeds/{guid}`: the query
     `block_except_group` and its two 400 answers.
   - `docs/operations.md` §"A held feed gets a counted refusal": the example
     for a row with a group gives the request that writes it.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Block routes | extend | `src/api.rs` | `POST /v1/blocks` and `RetireParams` get the group |
| Medium group map | reuse | `stophammer-parser/src/medium_group.rs` | `MediumGroup::from_name` checks the name |
| OpenAPI document | extend | `src/openapi.rs` | The two routes give the new field |
| Test helpers | reuse | `tests/common/mod.rs` | The shared test server helpers |

## Acceptance Criteria

Mechanical criteria:

1. The four tests of step 4 pass.
2. The tests in `tests/adr0053_blocks_api_tests.rs` and
   `tests/adr0053_retirement_tests.rs` pass with no change to an assertion.
3. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Manual criterion, done by the main session in the last review, because no
test reads the prose of the docs:

4. `docs/API.md` and `docs/operations.md` give the field, the query and the
   400 answers of steps 1 and 2.

Visual criteria: none.
