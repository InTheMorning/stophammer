# Speed Findings S1 To S5

Date: 2026-11-30.
Source: `musicindex-research/research_notes/performance/README.md`, commit
`817cec5`, sections 3 and 4.

This record gives the measurements of the stophammer session. It states no
rule. ADR 0116 owns the decision of S4.

## Method

- The data is a copy of the backup `stophammer-20261130T224433Z.db`
  (1.64 GB).
- The old binary is release 0.25.0 (`3ec8aed`). The new binary has the
  changes of S1, S2 and S3. Each binary is a release build that runs on its
  own copy of the file.
- `curl` sends each request six times on the local host. The table gives
  the approximate median in milliseconds. The live times of the research
  note include the network and are larger.

## Results

| Route | Old | New |
| --- | --- | --- |
| `/v1/copies?limit=1` | 70 | 2 |
| `/v1/copies?limit=50` | 65 | 15 |
| `/v1/feeds/recent?limit=50` | 7.5 | 3.3 |
| `/v1/search?q=a` | 83 | 71 |
| `/v1/search?q=the` | 54 | 45 |
| `/v1/search?q=love` | 10 | 7.4 |
| `/v1/feeds/playlist-publishers?limit=50` | 23 | 23 |

- The first `/v1/artist-names` request builds the cache. It took 3.7 s with
  the old binary and 3.9 s with the new binary. The new index on
  `remote_feed_url` did not make this build faster.
- The two binaries give the same 225 copy records in the same order. The
  pages of `limit=1` and of `limit=100` agree.

## S1: The Copy List

`GET /v1/copies` sorts by the newest `first_seen` of an open copy. The newest
`first_seen` of all rows of a feed is an upper limit of that key. The handler
reads the feeds in the order of that limit. It stops when `limit + 1`
records already sort above the limit of the next feed. The response and the
cursor do not change. `tests/adr0058_copy_routes_tests.rs` compares the
pages with one full page.

## S2: The Connection Settings

- Each reader sets `cache_size=-16384` (16 MiB) and `mmap_size=268435456`
  (256 MiB). The writer keeps 64 MiB.
- After the start, a task runs `PRAGMA optimize=0x10012` on the writer.
  Then the task runs `PRAGMA optimize` each 6 hours. The log gives the time
  of each run.
- The bit `0x10` sets the analysis limit of SQLite. The first mask
  `0x10002` did not have it, so the first run was a full ANALYZE of each
  index. On the copy of 2026-11-30, with a warm page cache, `0x10002` ran in
  0.37 s and `0x10012` in 0.07 s. Each wrote 79 rows to `sqlite_stat1`. The
  full ANALYZE reads the 191 MiB of index pages.
- Candidate 0.25.1-rc.2 started in production on 2026-12-01 at 13:28 UTC.
  The open took 6,436 ms. The first optimize (`0x10012`) took 222 ms. The
  statistics of the rc.1 run existed. `primary` and `gossip` were `Up`.
- Candidate 0.25.1-rc.1 ran the first optimize in the open. The start of the
  primary then took longer than the health check allows. The open is now
  without the optimize, and the log gives the time of the open.

## S3: The Indexes

- Migration 0076 adds `idx_feeds_recent` and `idx_feed_remote_items_url`.
- Without `sqlite_stat1`, the planner does not use `idx_feeds_recent`. It
  selects `idx_feeds_medium_group` and sorts in a temporary B-tree. With the
  statistics of S2, the plan reads `idx_feeds_recent` and has no sort.
- The publisher lookup by `remote_feed_url` reads `idx_feed_remote_items_url`
  and does not read all rows of the table.

## S5: Short Search Words

A probe measured the parts of `search_feeds_and_tracks` on the copy:

| Word | Exact match | Prefix match | Full search, 21 rows |
| --- | --- | --- | --- |
| `a` | 5,847 rows, 3.2 ms | 17,087 rows, 24.2 ms | 83.6 ms |
| `the` | 10,427 rows, 5.9 ms | 11,240 rows, 9.5 ms | 57.7 ms |
| `love` | 1,230 rows, 0.8 ms | 1,453 rows, 1.2 ms | 10.9 ms |

- The route takes approximately the same time as the search function. The
  response build of 21 rows is not a large part.
- For one word, `match_source` in `src/search.rs` runs the exact match, the
  prefix match, and two column matches for the group offset (ADR 0086 and
  ADR 0087). Then it joins each hit to `search_entities` and
  `entity_quality`, applies the group condition and sorts all hits.
- Inference: for `a`, the prefix match `a*` and the second column match of
  the prefix cause most of the FTS time. The join and the sort of 17,087 hits
  cause the remainder.
- A smaller prefix set for a short word changes the order of ADR 0086. That
  change needs a new decision. This record does not make it.
