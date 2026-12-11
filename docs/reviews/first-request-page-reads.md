# The Page Reads Of A First Request

This file is advisory. It gives a measurement of 2026-12-11 and a proposal. It
makes no rule.

## Question

A first search, or a first title filter of `GET /v1/recent-tracks`, is slower
than the same request a moment later. Which pages does it read, and which
change makes it faster?

## Method

The release build of `b6513a7` ran on a test host with a copy of the
production database. The copy had 427,244 pages of 4 KiB. Before each first
request, the file was removed from the file cache. `mincore` gave the pages
that the request put in the cache, and `dbstat` gave the table of each page.

The times are from a local SSD. Use them only to compare the rows of a table.
Runs during other disk work are not in the tables.

## Result

`GET /v1/search?q=love` needs 5.7 MiB of pages:

| Table or index | MiB |
| --- | --- |
| `entity_quality`, its primary key index | 2.0 |
| `entity_quality`, its rows | 2.0 |
| `search_index_docsize` | 0.8 |
| `search_entities` | 0.6 |
| All others | 0.3 |

- The request reads one quality score for each hit before it sorts. Each score
  needs one page of the index and one page of the table.
- The memory map of `src/db_pool.rs` is not the cause. With it, the kernel also
  reads approximately 10 MiB of adjacent pages, mostly of `events`. Without it
  (`mmap_size=0`), the time is the same: 324 ms and 328 ms.
- The time comes from many separate reads. The pages of the small tables lie
  between the pages of `events`. A copy after `VACUUM` needs the same quantity
  of pages, but the first request is 2 to 3 times faster.

The title filter needs 8.7 MiB, of which 3.9 MiB is the full index
`idx_search_entities_type_id`. Its query starts from each track, not from the
matches of the word.

## Proposal

Time of the first request in ms, with the memory map of today:

| Change | search `love` | search `night` | title `love` |
| --- | --- | --- | --- |
| None | 317 to 334 | 224 to 240 | 398 to 425 |
| 1. `entity_quality` with no row ID | 214 to 223 | 170 | 430 |
| 2. `VACUUM` of the database | 109 to 178 | 71 to 119 | 119 to 176 |
| 1 and 2 | 60 to 62 | 42 to 44 | 123 to 131 |

1. A migration makes `entity_quality` a `WITHOUT ROWID` table. The score is
   then in the primary key index, and each hit needs one page and not two.
   `love` needs 3.7 MiB and not 5.7 MiB. No query and no answer changes. A
   covering index has a similar effect, but SQLite did not select it in each
   test.
2. `VACUUM` puts the pages of each table together. It is one operator step.
   New rows slowly mix the pages again. The two forms need different space. The
   measurement used the production copy, and `strace` gave the size of each file
   that a smaller test database wrote:

   | | `VACUUM` in WAL mode | `VACUUM INTO` |
   | --- | --- | --- |
   | Free space, in copies of the new database | 2 | 1 |
   | Files | One copy in a temporary file, and one copy in the `-wal` file | The new file |
   | Time on the production copy | 364 s | 43 to 50 s |
   | Peak memory of `sqlite3` | 18 MiB | 18 MiB |

   Other work ran on the test host, so use the times only as an indication. In
   the container of `primary`, the temporary file of `VACUUM` goes to `/tmp`,
   which is memory. Thus the operator step in `docs/operations.md`, "Compact the database of the primary", uses
   `VACUUM INTO` while `primary` is stopped.
3. The title filter starts from the matches of the word. In a test query with
   one word, it gave the same 51 rows. The first request took 308 ms and not
   434 ms, and a repeated request took 4 ms and not 26 ms. The query must also
   support more than one word, the other filters and the exclusions.

Recommendation: one candidate holds the correction of the
[import gap scan](../tasks/import-gap-scan-task-001.md) and change 1. After its
deploy, the operator does change 2, so one new file also puts the new table in
sequence. That scan is the only known regular read that removes these pages
from the file cache. Change 3 is of use also for a repeated request, and can be
separate. The record of changes 1 and 2 is
`docs/tasks/entity-quality-without-rowid-task-001.md`.

A task that reads the search pages again and again is not recommended. It hides
the cause, and it holds memory that other processes need.

## Result On The Primary With `v0.26.0-rc.11`

The orchestrator session measured the public API on 2026-12-11 with one new
connection for each request (musicindex-research
`research_notes/performance/README.md`, commit `678b611`). The primary log
gave the node time of each slow request. The operator compacted the database
at 16:15 UTC (11:15 EST). The first `podcastindex` pass on `v0.26.0-rc.11`
ran before the request of 18:52 UTC.

| Time (UTC) | Request | First | Second |
| --- | --- | --- | --- |
| 18:52 | search `love` | 0.13 s | 0.11 s |
| 18:52 | title `love` | 0.36 s | 0.18 s |
| 21:54 | search `love` | 1.08 s (node: 945 ms) | 0.12 s |
| 21:54 | title `love` | 0.64 s (node: 547 ms) | 0.16 s |
| 21:54 | search `night` | 0.24 s | 0.10 s |

The client times include approximately 40 to 80 ms for TLS.

- The `podcastindex` pass of 21:30 UTC ran for 31 s and ended at 21:30:54
  UTC. It gave `import_gap=0`. The pass ended 24 minutes before the slow
  requests, so it did not cause them.
- The crawler sent `POST /ingest/feed` during this period. No write was slow
  near 21:54:46 UTC, and a write does not stop a read in WAL mode.
- Inference, not proved: the two slow requests read pages that were not in
  the file cache. Other disk work removed the pages in the 3 hours after the
  request of 18:52 UTC. Nobody recorded the contents of the cache at 21:54
  UTC, so this cannot be proved now.

Thus the scan of the `import` gap is not the only work that removes these
pages. The cause of the removal is not known. A proof needs `fincore` or `vmtouch` on the
database file before a first request, and the time of that request in the
primary log.
