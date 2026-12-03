# ADR 0121 Task 002: The Crawler Reports A Body That Does Not Parse

Owner: [ADR 0121](../adr/0121-a-source-that-gives-no-feed-retires-its-feed.md).

Repository: `stophammer-crawler` (the folder `stophammer-crawler/` of this
checkout, its own Git repository), branch `main`. Task 001 changes the node.
This task changes only the crawler.

## Goal

When the last answer of a fetch is `2xx` and the parser refuses its body,
the `feed`, `refresh` and `gossip` modes send one report to the node. While
the node answer has `retire_pending=true`, the crawler sends the report at
each fetch, and no skip applies.

## The report

An ingest request with these values (ADR 0121 §1):

```json
{
  "canonical_url": "<final_url of the fetch>",
  "source_url": "<requested URL>",
  "crawl_token": "<token>",
  "http_status": 200,
  "content_hash": "<sha256 of the body>",
  "feed_data": null,
  "force_reingest": false,
  "redirects": [{"status": 301, "url": "..."}],
  "parse_error": "<text of the parser error>"
}
```

`redirects` uses the same shape as the request with a body. The node
answers `source_not_a_feed` with `retire_pending: true`, or
`source_not_a_feed` with an event ID (the retire), or
`source_not_a_feed_ignored`.

## Steps

1. `src/crawl.rs:64`: the flag `report_gone` already selects the modes
   `feed`, `refresh` and `gossip` (`src/modes/batch.rs:710`,
   `src/modes/gossip.rs:1661`). Use the same flag for this report. Do not
   add a new flag. Update its doc comment to name ADR 0121 §1.
2. Adjacent to `build_gone_report_payload` and `post_gone_report`
   (`src/crawl.rs:808` and `:839`), add `build_not_a_feed_report_payload`
   and `post_not_a_feed_report`. The post returns the parsed node answer
   (`IngestResponse`), or `None` on a failure. A failure logs a warning and
   does not change the outcome of the crawl.
3. Where a fetch with a `2xx` answer gives `parse_failure_report`
   (`src/crawl.rs:896`) and `config.report_gone` is true, post the report.
   The outcome stays `CrawlOutcome::ParseError`.
4. The fetch cache keeps the node answer of the report:
   - An answer with `retire_pending: true` stores `node_answer = 'rejected'`
     and `node_reason = 'source_not_a_feed [retire_pending=true]'`. The rule
     at `src/crawl.rs:1033` then gives `FetchAction::IngestKept` after a
     `304` or a body with no change. Make sure that `IngestKept` with a body
     that does not parse reaches step 3 again and posts the report. If it
     does not, make it do so. `skip_ingest_with_kept_body`
     (`src/crawl.rs:1283`) must not hide the report while the answer is
     `retire_pending`.
   - Each other answer stores `parse_error`, as now.
5. `src/feed_skip.rs`: no skip applies to a URL while its last answer has
   `retire_pending=true`. This is already true for `prior_medium_gate_skip`
   (`src/feed_skip.rs:76`). Make it true also for `repeated_failure`
   (`src/feed_skip.rs:39`) and for the skip of
   `UNPARSED_NO_MEDIUM_SKIP_REASON`. Read how each caller gets the outcome
   and the reason first.
6. `src/feed_cache.rs:285`: add a second clear that runs one time, with its
   own mark in `feed_cache_meta` (for example `adr0121_parse_error_cleared`).
   It sets `node_answer`, `node_reason` and `answered_at` to NULL where
   `node_answer = 'parse_error'`. Follow the comment of
   `clear_rejected_answers_once`: read the mark first with no lock.
7. Tests in `src/crawl.rs` with the stub server of the ADR 0067 tests
   (`src/crawl.rs:3517`):
   - A `301` to an HTML page `200` with `report_gone` true posts one report
     with `parse_error`, `feed_data` null, `http_status` 200, the hop in
     `redirects`, `source_url` the requested URL and `canonical_url` the
     final URL.
   - A `200` with XML that has no `podcast:guid` posts one report.
   - With `report_gone` false, no report is posted.
   - A `500` posts no report of this task.
   - After an answer with `retire_pending: true`, the next fetch with a
     `304` posts the report again.
   Tests in `src/feed_skip.rs`: a prior parse error with
   `retire_pending=true` gives no skip. A test in `src/feed_cache.rs`: the
   clear runs one time and clears only `parse_error` rows.
   Each assertion message names `stophammer` ADR 0121 and the fix.
8. `stophammer-crawler/AGENTS.md`: if it describes the gone report of the
   modes, add one line about the report of ADR 0121.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Gone report post | extend | `stophammer-crawler/src/crawl.rs` | `build_gone_report_payload` and `post_gone_report` give the payload and the post. The new functions follow them |
| Report flag | reuse | `stophammer-crawler/src/crawl.rs` | `report_gone` already selects the three modes |
| Kept body rule | reuse | `stophammer-crawler/src/crawl.rs` | The `retire_pending=true` rule at line 1033 sends the kept body again |
| One-time clear | extend | `stophammer-crawler/src/feed_cache.rs` | `clear_rejected_answers_once` gives the mark pattern |
| Skip rules | extend | `stophammer-crawler/src/feed_skip.rs` | `prior_medium_gate_skip` already has the `retire_pending` exception |

## Checks

Mechanical, in `stophammer-crawler/`:

- `cargo build && cargo test`
- `cargo clippy --all-targets -- -D warnings`
- `cargo fmt -- --check`

No visual criterion applies.

## Rules For The Delegate

- Write prose in Simplified Technical English. Read
  `/home/citizen/.agents/skills/asd-ste100/SKILL.md` first.
- Do not commit. Leave the change in the working tree and report it.
- Change only files in `stophammer-crawler/`.
- Stop and report when a step needs a design choice that this file does not
  give.
