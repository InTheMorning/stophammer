# Import Gap Scan Task 001: The Gap Count Uses An Index

Owner: [ADR 0118](../adr/0118-import-runs-on-request.md) §3 and
[ADR 0081](../adr/0081-a-daily-pass-reads-the-podcastindex-music-list.md) §10
for the count. This file records a defect correction and changes no decision.
The request is the orchestrator message of 2026-12-11.

Repository: `stophammer-crawler`, branch `main`.

## Defect

Each `podcastindex` pass counts the rows that `import` accepted after the
start of the pass before it. `accepted_imports_since` sorted by the primary
key, and `import_feed_memory` had no index for the condition. SQLite then
followed the primary key and read the full table. The table has one row for
each feed that `import` ever tried, and the query usually gives no row.

## Correction

- The partial index `idx_import_feed_memory_accepted` holds
  `last_attempted_at` of the rows with `fetch_outcome = 'accepted'`.
- The query sorts by `+podcastindex_id`. The `+` is necessary. Without it,
  SQLite does not use the index, also when the index exists.
- The result and its sequence do not change.

On a copy with 1,943,541 rows, 124 of them accepted, the query with an empty
file cache read 562 MiB before and 0.04 MiB after. The index has one page.

The first start of `podcastindex` or `import` with this change makes the
index. That start reads the full table one time, as each pass did before. It
holds the write lock of `import_state.db` for that time.

Operator choice: no ADR. The correction is in one module and changes no
decision.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| State schema | extend | `stophammer-crawler/src/modes/import.rs` | `initialize_state_schema` makes the other indexes of the table. |
| Gap count | extend | `stophammer-crawler/src/modes/podcastindex.rs` | The query moves to a constant that the code and the test share. |
| Query plan helper | extend | `stophammer-crawler/src/modes/mod.rs` | `query_plan` moves here from the tests of `gossip.rs`, so that two modules use it. |

## Acceptance Criteria

Mechanical:

- `the_import_gap_query_uses_the_index_of_the_accepted_rows`: the plan uses
  the partial index and has no scan. The test fails without the `+`.
- `accepted_imports_come_in_the_sequence_of_the_id`: the rows come in the
  sequence of the ID, and a row at the time limit counts.

Manual, open until a candidate with this change runs on the primary:

- The second pass after the deploy does not read the full table. A test
  cannot prove this, because the result depends on the live database.

## Other Queries

No other query of the `podcastindex` pass or of the `gossip` mode reads a full
large table at each run:

- The reads of `import_feed_memory`, `music_list_attempts`, `feed_outcomes`,
  `feed_cache` and `gossip_feed_memory` use the primary key.
- The archive queries of `gossip` use the index of the listener
  ([archive scan task](archive-scan-task-001.md)).
- `src/feed_cache.rs` has two updates that read all of `feed_cache`. A mark in
  `feed_cache_meta` stops each of them after its first run.

## Review Findings

The independent review of 2026-12-11 found no change in a row or in the
sequence. It gave one point: a write of a different process fails if it waits
more than 5 seconds for the first build of the index. ADR 0118 §2 does not
permit an `import` run during a `podcastindex` pass, and only these two modes
write the file. No code changes.
