# Archive Scan Task 001: The Archive Queries Use The Listener Index

Owner: [ADR 0062](../adr/0062-a-podping-is-never-dropped.md) §8 for the cursor
lag warning. This file records a defect correction and changes no decision.
The request is the orchestrator message of 2026-12-11.

Repositories: `stophammer-crawler` and `stophammer`, branch `main`.

## Defect

The listener indexes `messages` on `created_at` and on `hash`, separately.
`get_archive_high_water_mark` sorted by `created_at DESC, hash DESC` with no
`WHERE`. SQLite then reads the full table and sorts it. The `gossip` crawler
used that query at each reconciliation for the cursor lag warning, which is
each 60 to 300 seconds. `get_archive_oldest_cursor` had the same fault, but
only a first start used it.

The disk reads and the lost file cache pages of the primary are a probable
effect. "Acceptance Criteria" gives the result of the check after the deploy.

## Correction

- The lag warning reads `MAX(created_at)`.
- The high-water cursor reads only the rows with the newest `created_at`. The
  order of equal `created_at` values does not change.
- The first start and the continuity check share one function, which reads
  `MIN(created_at)`. `get_archive_oldest_cursor` is removed.
- Each archive query is a constant in `src/modes/gossip.rs`.
- `rank_search` in `src/search.rs` logs the number of characters of the search
  text. The operator choice of 2026-11-17 in
  [the search request](../plans/research-search-index-request.md) owns this.

Operator choice: no ADR. The correction is in one module of each repository.

The replay, reconciliation and legacy cursor queries already used the index.
Their SQL does not change.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Archive queries | extend | `stophammer-crawler/src/modes/gossip.rs` | The queries move to constants that the code and the test share. |
| Test archive | extend | `stophammer-crawler/src/modes/gossip.rs` | `create_test_archive` gets the index of the listener. |
| Log of a search | reuse | `src/query.rs` | `handle_search` has the field `q_chars`. `rank_search` uses the same field. |

## Acceptance Criteria

Mechanical:

- `archive_queries_use_the_listener_index`: no plan of an archive query reads
  the full table. The test uses the SQLite version that the crawler bundles.
  It also fails when a query of the module is not in its list.
- `high_water_mark_tiebreaks_by_hash_desc`: equal `created_at` values give the
  last `hash`.
- `oldest_and_newest_created_at_give_the_limits_of_the_archive`: the two
  functions give the limits, and no value for an empty archive.

Manual, with the candidate `v0.26.0-rc.10` on the primary on 2026-12-11:

- Met: after the catch-up, the disk reads of the `gossip` crawler fell by more
  than 99 %. A test cannot prove this, because the result depends on the live
  archive.
- Not met: the first search after 2 minutes with no search is faster than
  before. A different read is the probable cause
  ([import gap scan](import-gap-scan-task-001.md)). The open check "First
  requests" of `AGENTS.md` continues this point.

## Review Findings

The independent review of 2026-12-11 found no change in a query result and no
search text in the log. It gave three points. No point changes the code:

- A query with a cursor reads each row that has the same `created_at` value
  before it sorts by `hash`. The listener writes the second of the insert, so
  a group is large only after a peer catch-up. This was true before.
- With `ANALYZE` statistics, SQLite can select a scan for the legacy cursor
  query. No code of the listener or of the crawler runs `ANALYZE`.
- The plan test cannot find each slow form, for example
  `MIN(created_at + 0)`. It finds the fault of this task.
