# ADR 0110 Task 008: A Stale Copy Retires After Two Refusals

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §10.1
to §10.5 (the node side).

Repository: `stophammer`. It needs task 007.

## Goal

The primary counts a refusal of a held feed from its source URL. A second
counted refusal 24 hours or more after the first retires the feed with the
reason `source_refused`, with a hold and no block. The ingest answer tells
the crawler that the record waits for the retire.

## Steps

1. Select the store of the first counted refusal (§10.3). Extend
   `source_gone_answers` of ADR 0067 §2 with a kind column, or add a table.
   Record the selection and its reason in the hand-back. The row is local
   to the primary and makes no event.
2. `src/api.rs`, `handle_ingest_feed`: count a refusal only when all of
   these are true (§10.2):
   - The request has a feed body.
   - The request URL is the stored source URL of a held record.
   - The refusal comes from §1.3, §1.4 or §4.1, from the admission check of
     §3.3, from a verifier chain of §4, or from §7.2.

   Do not count a wrong crawl token, a limit refusal of §4.5 or §7.2, a
   block, `retired_source_conflict` or an error of the node.
3. An accepted ingest, or a `no_change` answer, from the source URL deletes
   the row (§10.3).
4. A counted refusal 24 hours or more after the first retires the record
   (§10.4). Use the transaction of `retire_for_source_gone` with the reason
   `source_refused`, or one shared function with a reason argument. Write
   no `feed_blocks` row. The ADR 0079 hold follows from the retire with no
   block.
5. The ingest answer of a counted refusal gets one new field (§10.5), for
   example `retire_pending: true`. Add it to `IngestResponse`, to the
   OpenAPI document and to `tests/fixtures/v1-schema-fields.json`. Tell the
   main session the field name in the hand-back, because task 009 reads it.
6. Docs: add `source_refused` to the ingest answer text of `src/openapi.rs`
   and to the table of retire reasons in `docs/API.md`. `docs/operations.md`
   tells how a held feed can retire for a refusal.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Gone answer store | extend | `src/db.rs` | `source_gone_answers` (ADR 0067 §2) keeps the first answer and its time. The selection of step 1 extends it or follows its pattern |
| Retire with no block | extend | `src/api.rs` | `retire_for_source_gone` builds the signed `FeedRetired` event and deletes the feed |
| Retired source hold | reuse | `src/db.rs` | The hold writer of ADR 0079 §1 |
| Ingest answer | extend | `src/ingest.rs` | `IngestResponse` gets the new field |

## Acceptance Criteria

Each criterion is mechanical. Each test goes in
`tests/adr0110_stale_copy_tests.rs`.

1. A held music feed refused by `v4v_payment` from its source URL keeps its
   rows. A second refusal less than 24 hours later keeps them. A refusal 24
   hours or more after the first retires the feed with the reason
   `source_refused`, writes a hold and writes no block. Test:
   `two_refusals_a_day_apart_retire_the_feed`.
2. A limit refusal, a wrong token and a refusal from a URL that is not the
   source URL are not counted. Test: `only_counted_refusals_count`.
3. An accepted ingest between the refusals deletes the first time. Test:
   `an_accepted_ingest_clears_the_count`.
4. A held publisher feed that no held music feed names now gets counted
   `[publisher] publisher_not_named` refusals, and it retires after two
   crawls 24 hours apart. Test: `an_unnamed_publisher_feed_retires`.
5. The answer of a counted refusal has the new field. Each other answer does
   not. Test: `a_counted_refusal_tells_the_crawler`.
6. A community node applies the `FeedRetired` event of a `source_refused`
   retire. Test: `a_community_node_applies_the_refusal_retire`.
7. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.
