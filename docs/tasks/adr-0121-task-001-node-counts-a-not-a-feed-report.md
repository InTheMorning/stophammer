# ADR 0121 Task 001: The Node Counts A Report Of A Body That Does Not Parse

Owner: [ADR 0121](../adr/0121-a-source-that-gives-no-feed-retires-its-feed.md).

Repository: `stophammer`, branch `main`. Task 002 changes the crawler. This
task changes only the node.

## Goal

The primary counts a crawler report of a body that does not parse as a
refusal of ADR 0110 §10. The second counted answer, 24 hours or more after
the first, retires the held feed with the reason `source_not_a_feed`, with a
hold and no block.

## Steps

1. `src/ingest.rs:21` `IngestFeedRequest`: add the field
   `parse_error: Option<String>` with `#[serde(default)]` and a doc comment
   that names ADR 0121 §1. An old request with no such field decodes.
2. `src/api.rs:3095`: before the branch of the gone report, add a branch.
   When `req.feed_data` is `None`, `req.parse_error` is `Some`, and
   `req.http_status` is `200..=299`, call a new function
   `handle_source_not_a_feed_report(&state2, &req)` and return its result.
3. Write `handle_source_not_a_feed_report` adjacent to
   `handle_source_gone_report` (`src/api.rs:2345`). Use the same steps:
   - The block check of ADR 0053 with `db::find_feed_block` on
     `source_url` and `canonical_url`. A block gives the reason `blocked`,
     as the gone report does.
   - `db::feed_guid_for_source_url(&conn, &req.source_url)`. No record gives
     `accepted: false`, the reason `source_not_a_feed_ignored`, and no
     change. Log at `debug`.
   - Read `db::get_source_gone_answer`. When the row has `kind == "refused"`
     and `now - first_gone_at >= SOURCE_ANSWER_RETIRE_AFTER_SECS`, retire
     with `retire_without_block(..., "source_not_a_feed")`. The answer has
     the reason `source_not_a_feed`, the event IDs in `events_emitted`, and
     no `retire_pending`. The caller fans out the events, as for the gone
     report.
   - Else call `db::record_source_refusal(&conn, &feed_guid,
     &req.source_url, now)`. The answer has the reason
     `source_not_a_feed` and `retire_pending: Some(true)`.
   - Log each counted report and each retire at `info`, with `feed_guid`,
     `source_url`, `http_status` and `parse_error`.
   - Do not check `req.redirects` or `canonical_url` for the count. A
     redirect before the last answer does not stop the count (ADR 0121 §2).
4. `src/openapi.rs:902`: add one sentence about the report of ADR 0121 and
   its two reasons to the text of the ingest result. Add `parse_error` to
   the request schema of the ingest route, if that schema lists the fields.
   If `tests/fixtures/v1-schema-fields.json` lists the fields of the ingest
   request, add `parse_error` there.
5. `docs/API.md`: in the table of ingest reasons near line 461 and line
   483, add `source_not_a_feed` and `source_not_a_feed_ignored`. Near the
   text of ADR 0067, add a short paragraph on the report of ADR 0121: the
   request has no `feed_data`, a `2xx` status and `parse_error`.
6. `docs/operations.md` near line 1083 and the table near line 1099: add
   the retire with `source_not_a_feed`.
7. Add `tests/adr0121_not_a_feed_report_tests.rs`. Use the helpers of
   `tests/adr0110_stale_copy_tests.rs` and `tests/adr0067_source_gone_tests.rs`
   as a model. Tests:
   - `a_first_report_for_a_held_source_url_is_counted`: the answer has
     `source_not_a_feed` and `retire_pending: true`. The feed stays.
     `source_gone_answers` has a row with `kind = 'refused'`.
   - `a_report_after_a_redirect_is_counted`: the same, with one `301` hop
     in `redirects` and a different `canonical_url`.
   - `a_second_report_24_hours_later_retires_the_feed`: set
     `first_gone_at` 24 hours back, then send the report. The feed is gone,
     a `FeedRetired` event has the reason `source_not_a_feed`, no
     `feed_blocks` row exists, and a hold of ADR 0079 exists.
   - `a_second_report_before_24_hours_does_not_retire`.
   - `a_report_for_a_url_that_is_not_held_changes_nothing`: the reason is
     `source_not_a_feed_ignored`.
   - `a_refusal_and_a_report_add_to_the_same_count`: a counted refusal of
     ADR 0110 §10, then a report 24 hours later, retires the feed with
     `source_not_a_feed`.
   - `a_404_report_keeps_the_rule_of_adr_0067`: a request with no
     `feed_data`, status `404` and `parse_error` set goes to the gone rule.
   Each assertion message names ADR 0121 and the fix.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Gone report handler | extend | `src/api.rs` | `handle_source_gone_report` gives the block check, the lookup and the response shape. The new function follows it |
| Retire with no block | reuse | `src/api.rs` | `retire_without_block` writes the `FeedRetired` event and the hold |
| Refusal counter | reuse | `src/db.rs` | `record_source_refusal` and `get_source_gone_answer` keep the count of ADR 0110 §10 |
| Source URL lookup | reuse | `src/db.rs` | `feed_guid_for_source_url` gives the held record of a source URL |
| Block lookup | reuse | `src/db.rs` | `find_feed_block` gives the ADR 0053 check |

## Checks

Mechanical:

- `cargo build && cargo test --features test-util`
- `cargo clippy --all-targets --features test-util -- -D warnings`
- `cargo clippy --all-targets -- -D warnings`
- `cargo fmt -- --check`

No visual criterion applies.

## Rules For The Delegate

- Write prose in Simplified Technical English. Read
  `/home/citizen/.agents/skills/asd-ste100/SKILL.md` first.
- Do not commit. Leave the change in the working tree and report it.
- Do not change files outside this list: `src/ingest.rs`, `src/api.rs`,
  `src/openapi.rs`, `tests/fixtures/v1-schema-fields.json`, `docs/API.md`,
  `docs/operations.md` and the new test file.
- Stop and report when a step needs a design choice that this file does not
  give.
