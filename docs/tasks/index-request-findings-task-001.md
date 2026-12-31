# Index Request Findings Task 001: Measure Four Claims

Owner: none. This task makes measurements and a report. It makes no decision.
The request is the orchestrator message of 2026-12-31 for the phone apps.

Repository: `stophammer`, branch `main`, commit `5258b4a`.

## Goal

For each of four claims, find out if it is correct, measure its cost on a
backup, and recommend a change with its size. The claims are findings 4, 5, 10
and 11 of
`/home/citizen/build/musicindex-research/research_notes/performance/index-requests-2026-12-31.md`,
section "Findings, in order of impact". One model made them from the code and
ran no request. Each claim can be incorrect. Try to disprove each one.

## Read First

- `/home/citizen/.agents/skills/asd-ste100/SKILL.md`, for the text of the report.
- `AGENTS.md`, "Conventions" and "What Binds You".
- `src/query.rs`: `list_live_items_filtered`, `live_item_list_response`,
  `handle_get_feed`, `build_feed_response`, `read_feed_track`,
  `build_track_response` and `handle_track_batch`.
- `src/db.rs`: `get_live_events_after_cursor_filtered`. `src/db_pool.rs`.
- `docs/adr/README.md`, then ADR 0064 §6, ADR 0119, ADR 0126 items 53 to 62,
  and ADR 0127.
- The client code that the findings name, in `/home/citizen/build/musicindex-lib`,
  `/home/citizen/build/xcode/rainbrook` and `/home/citizen/build/rainbrook-android`.
  Read it to get the exact routes, `include` values, page sizes and poll
  intervals. Change nothing there.

## Files

- Write only `docs/reviews/index-request-measurements.md`, the report.
- Put scripts, a database copy and test code only in `target/index-requests/`,
  which Git ignores.
- Change no other file. Do not commit, stage, stash or push. A prototype is
  permitted only in a copy of the source in `target/index-requests/`.

## Method

1. Copy `backups/stophammer-20261230T100026Z.db` and its `-wal` file to
   `target/index-requests/`. Never open the original for a write.
2. In the copy, find the tables that hold peers or push subscribers and delete
   their rows. Thus the test node sends nothing to a real node.
3. Build the release binary from the current commit. The binary in
   `target/release` can be older.
4. Start the node on `127.0.0.1` with the copy, a new signing key in
   `target/index-requests/`, a test `CRAWL_TOKEN` and no `TLS_DOMAIN`. Unset the
   proxy variables. Read `src/main.rs` for the environment. If the sandbox gives
   each command its own network, start the node, measure and stop it in one
   command. Measure the HTTP answers. Find out if a rate limit changes a result.
5. For each measurement, give the first request after a start, and then p50, p95
   and maximum of at least 50 repeats. Give the answer size, uncompressed. The
   first request after a start has a warm file cache of the kernel. Say so, and
   do not call it a cold disk read.
6. Use real feeds of the backup: a small, a median and a large release, and a
   playlist. Name the selection rule. For a batch, use 100 track pairs of
   different feeds, and 100 of one feed if a feed has them.
7. Record the CPU model, the thread count and the exact commands. The primary is
   a different, slower host. Do not present these times as its times.

## Questions

**Finding 5, live items.** How many live rows and feeds does the backup hold,
and how many are in each view? How long does a page take, and which part is the
first SQL, the view filter and the reads for each row? What does a filter by a
list of feed GUIDs cost with 1, 20, 100 and 500 GUIDs? Compare it with the
present walk of the phone.

Do the filters of ADR 0126 already give a part of
this? Say how the list reaches the server: a long query string has a limit, and
a body needs a `POST`. Consider the cursor.

**Finding 4, cold release page.** Which data does a client need to play a row,
and which of it does the feed detail not give? Use the client code to answer.
What do the feed detail and the subsequent batch cost today, in time and size?

Measure a feed detail that also gives the media of each track. Use one SQL read
for all tracks of the feed, not one for each track. Give the result for each
release size. Can a podcast feed with many episodes make the answer too large?

**Finding 10, validators.** Do the handlers, the router or a middleware give an
`ETag`, a `Last-Modified` or a `Cache-Control`? Then examine if the last event
of a feed is a correct validator. List each input of the feed answer and of the
live answer that can change with no event of that feed.

Examine the clock, the
other feeds, the publisher links, blocks, the explicit flag, the version of the
node and the query string.

Measure the lookup of the last event of a feed and of
the last event of the log, with the query plan. Compare these with a hash of
the full body, which saves transfer but no SQL. Find how frequently the event
log changes in one day, because a validator of the full log changes at each event.

**Finding 11, track batch.** How long does a batch of 1, 10 and 100 take, with
no `include` and with the `include` values of the clients? How many SQL
statements does one track cause? Which include costs the most?

Then send 1, 4, 8,
16 and 32 parallel requests, of the feed detail and of the batch. Can they use
all 8 readers? Do requests wait or fail at the 5 second limit? Measure how long
a small read waits at the same time.

## Report

For each finding give: the verdict (confirmed, partly confirmed or rejected),
the evidence with `file:line`, the table of times, the recommended change, its
size (files, approximate lines, new route or changed answer, ADR or no ADR), and
its risk. Recommend no change when the measurement does not support one. Mark
each inference. Give the open questions. Do not decide on architecture.

Run the shared checker on the report:
`python3 /home/citizen/.agents/skills/asd-ste100/scripts/ste_lint.py --check --no-heuristics docs/reviews/index-request-measurements.md`

At the end, stop each process that you started and delete the database copy.
Keep the scripts and the raw results.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Backup database | reuse | `backups/stophammer-20261230T100026Z.db` | It is the newest copy of the production data. |
| Node binary | reuse | `src/main.rs` | The measurement uses the real HTTP routes. |
| Request timing | reuse | `src/request_timing.rs` | It gives the server time of each route pattern. |

## Acceptance Criteria

Mechanical:

- `git status --short` shows only this task file, the report and files that were
  there before.
- The report has a verdict and a table of times for each of the four findings.
- Each table names the script in `target/index-requests/` that made it.
- The backup files have the same size and time as before.

Visual: none.
