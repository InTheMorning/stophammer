# ADR 0113 Task 002: The Ingest Check Reads The Group

Owner: [ADR 0113](../adr/0113-a-block-can-apply-to-one-group.md) §2 and §3.

Repository: `stophammer`, branch `adr0039-after-0.23.0`. Start this task
after task 001 is committed.

- Operator choice of 2026-11-28: each task changes the user docs in the same
  commit as its code.

## Goal

A row with a group refuses a submission when the declared medium is not in
that group. The node counts that refusal by ADR 0110 §10.2. A row with no
group does not change.

## Steps

1. `src/db.rs:5323`: `find_feed_block` gets the argument
   `medium: Option<MediumClass>` (`stophammer_parser::medium_group`). `None`
   means that the request has no feed body. The match rule:
   - A row with no group matches as today.
   - A row with a group matches when `medium` is `None` and the row is a
     URL row (ADR 0113 §2 item 4).
   - A row with a group matches when `medium` is a value other than
     `Some(MediumClass::Group(g))` with `g` the group of the row. Thus
     `Publisher`, `NoGroup`, `Absent` and each other group match
     (ADR 0113 §2 item 2).
   - A GUID row with a group does not match when `medium` is `None`.
2. Each caller of `find_feed_block` gives the class. The ingest check
   (`src/api.rs:3101` to `:3128`) gives
   `classify(feed_data.raw_medium.as_deref())`, or `None` with no feed body.
   The gone report of ADR 0067 (`src/api.rs:2351`) gives `None`.
3. `src/api.rs`: a match by a row with a group goes to
   `handle_counted_source_refusal` (`src/api.rs:2445`) with the answer
   `blocked`. Use the `ReadPhaseOutcome::CountedRefusal` path of ADR 0110
   task 008. A match by a row with no group returns immediately, as today, and
   is not counted. Log the two conditions with the block ID and the group.
4. Add these tests to `tests/adr0113_block_group_tests.rs`:
   - `a_row_for_music_passes_music_and_musicl`: a GUID row with the group
     `music`. A submission that declares `music` and one that declares
     `musicL` do not get `blocked`.
   - `a_row_for_music_refuses_podcast_and_video`: the same row. A submission
     that declares `podcast` and one that declares `video` get `blocked`.
   - `a_row_with_no_group_refuses_each_medium`: a GUID row with no group. A
     submission that declares `music` gets `blocked`.
   - `a_held_feed_retires_after_two_group_refusals`: a feed in the index and
     a GUID row with the group `podcast`. A submission from its source URL
     that declares `music` gets `blocked` and `retire_pending: true`. A
     second one, 24 hours or more later, retires the feed with
     `source_refused`. The block row stays.
   - `a_gone_report_matches_a_url_row_with_a_group`: a URL row with a group.
     A request with no feed body for that URL matches the row.
   Write each row with `db::insert_feed_block`, because task 003 adds the
   route field. Set the time of the first refusal in the database to test
   the 24 hours. Each assertion message names ADR 0113 and the fix.
5. User docs:
   - `docs/operations.md` §"A held feed gets a counted refusal": change the
     first row of the table into two rows. A row with no group: `blocked`,
     not counted. A row with a group: when the medium is not in its group,
     `blocked` and counted as the refused rows below it. When the medium is
     in its group, the row lets the submission go to the usual checks. Add
     one example for a row with a group.
   - `docs/API.md` §"A block rejects the submission first": state the rule
     of a row with a group, and that its refusal is counted.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Block lookup | extend | `src/db.rs` | `find_feed_block` gets the class of the medium |
| Medium group map | reuse | `stophammer-parser/src/medium_group.rs` | `classify` and `MediumClass` |
| Counted refusals of a held feed | reuse | `src/api.rs` | `handle_counted_source_refusal` and `ReadPhaseOutcome::CountedRefusal` |
| Test helpers | reuse | `tests/common/mod.rs` | The shared test database helpers |

## Acceptance Criteria

Mechanical criteria:

1. The five tests of step 4 pass.
2. The tests in `tests/adr0053_*.rs`, `tests/adr0067_source_gone_tests.rs`
   and `tests/adr0110_stale_copy_tests.rs` pass with no change to an
   assertion.
3. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Manual criterion, done by the main session in the last review, because no
test reads the prose of the docs:

4. The table of `docs/operations.md` and the block section of `docs/API.md`
   agree with the match rule of step 1 and the count of step 3.

Visual criteria: none.
