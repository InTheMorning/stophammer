# ADR 0136 Task 002: The Crawler Reads The Chapters File

Owner: [ADR 0136](../adr/0136-a-remote-split-gives-its-chapter-title.md). Read
the full ADR before the first step. This task does §1 to §3 and the crawler
part of §4. Start it after task 001 is in the main line.

Repository: `stophammer-crawler`, branch `main`. Change only that repository.
Read its `AGENTS.md`.

## Rules Of The Work

- Do not commit. Do not run a Git command that writes. Leave the change in the
  working tree and report it.
- Apply the skill `/home/citizen/.agents/skills/asd-ste100/SKILL.md` to each
  comment and document. Apply the `rust-dev` skill to the Rust code.
- `/tmp` is a RAM disk. Put no file of more than 100 MB there. Use `target/`
  for build output. Delete each temporary file that you make.
- Do not change an `AGENTS.md` or an ADR. The main session owns them.
- The tests use a local stub server. They send no request to a public host.
- If a step needs an architecture decision, stop and report.

## Goal

The crawler reads the chapters file of each applicable episode, within the
limits of ADR 0136 §2, and sends `chapter_titles` in the ingest request.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Guarded fetch | reuse | `stophammer-crawler/src/crawl.rs` | `fetch_following_redirects` applies ADR 0054 §1 to each hop. |
| Body limit | extend | `stophammer-crawler/src/crawl.rs` | `read_capped_body` gets the limit as a parameter. |
| Fetch client | reuse | `stophammer-crawler/src/modes/batch.rs` | `build_feed_fetch_client` has no redirects and the public resolver. |
| Conditional headers | reuse | `stophammer-crawler/src/crawl.rs` | `if_none_match_value` applies ADR 0072 §5. |
| Cache file | extend | `stophammer-crawler/src/feed_cache.rs` | `FeedCacheDb` gets the table `chapters_cache`. |
| Ingest request | extend | `stophammer-crawler/src/crawl.rs` | `post_ingest_payload` adds `chapter_titles`. |
| Chapters URL and splits | reuse | `stophammer-parser/src/types.rs` | The track gives `chapters_url`, `chapters_type`, `pub_date` and `value_time_splits`. |
| Chapters reader | new | `stophammer-crawler/src/chapters.rs` | Searched this repository, `~/build/musicindex-lib` and `~/build/musicindex/guid-pairs`. `musicindex-lib/tags/src/chapters.rs` writes ID3 chapter frames and reads no JSON file. `guid-pairs/src/chapters.rs` is a private module of a blocking tool. It keeps no validators, reads no `toc` and compares titles with a different rule. |

## Steps

The time limit of a file is one limit around `fetch_following_redirects` and
the read of the body. The timeout of the client starts again at each hop, so it
is not sufficient.

1. New module `src/chapters.rs`. Keep the parts with no network and no clock as
   functions with their own unit tests:
   - Parse a body to a list of chapters: start, title and hidden flag
     (ADR 0136 §1).
   - Select the title of one split (§3).
   - Plan the requests: from the episodes, the rows and the time, give the
     URLs to read in their sequence (§2).
2. `src/feed_cache.rs`: add the table `chapters_cache` with
   `CREATE TABLE IF NOT EXISTS`, so an existing cache file gets it. The
   columns are `url`, `etag`, `last_modified`, `chapters_json`, `fetched_at`
   and `failed_at`.
   - A `200` replaces the row and clears `failed_at`.
   - A `304` changes `fetched_at` and clears `failed_at`. A `304` with no kept
     list is a failure.
   - A failure sets only `failed_at`.
3. Two episodes with the same chapters URL use one request.
4. Put the chapters reader in `CrawlConfig` as an option that is off by
   default, as `with_report_gone` does. The `feed`, `refresh`,
   `podcastindex` and `gossip` setups set it. `import` and `ndjson` do not.
   `allow_private_targets` applies to the reader also.
5. In `ingest_cached_feed_report`, read the chapters after the discovery check
   and before the POST. Hold no cache lock across an `.await`.
   One entry is about the last item of a repeated track GUID.
   Apply the limit of 500 characters before you copy a title to a split. Then
   apply the limit of 1 MiB to the titles of the submission.
6. `post_ingest_payload`: add `chapter_titles` only when the reader is on. Do
   the second POST after a `413` (§4). A submission without the field keeps the
   present `413` result.
7. Print one line for each submission that read a file: the number of
   files read, `304` answers, failures and episodes that the limits left out.
   Print the host and the reason of each failure, not the full URL. Print one
   line for each second POST without titles.
8. `README.md`: name the read, its limits and the table in the cache section.

## Tests

1. Parse: a valid file, a trailing comma, an entry with no title, a number in
   text form and a different text in `startTime`, a title of only spaces, and a missing `toc`.
2. Select: an exact start, exactly 1 second, 1.01 seconds, two equal
   distances, a hidden chapter with a visible one, and only a hidden one.
3. Plan: a URL with no row comes before an old row. A row of 23 hours and a
   failure of 6 days give no request. The limit is 20 files. A forced pass has
   no limit on the files and ignores a failure, but a row of 23 hours gives no
   request.
4. Stub server: a `200`, then a `304` with the stored validators after 24
   hours. Give the time as a parameter. Do not wait in a test.
5. Stub server: a `404`, a body over 1 MiB and a file that does not end. The
   feed POST occurs each time, and the episode is not in `chapter_titles`.
   Give the time limits as parameters.
6. Stub server: a `429` on the first file. The second file of that host gets
   no request.
7. A file that fails after a good read of more than 24 hours before gives no
   entry for the episode. A row of 23 hours gives the entry with no request.
8. An episode with a remote split and no `chapters_url` gives an entry with an
   empty `titles` list. An episode with only local splits gives no entry.
9. A `413` to a submission with titles gives a second POST with no
   `chapter_titles`, and its answer is the result.
10. `import` and `ndjson` make no chapters request.
11. A chapters URL with a private address gets no request.
12. A split at 2.2 s and a chapter at 1.2 s agree. The distance is 1 second.
13. A title of 501 characters gives no title. An episode above the limit of
    1 MiB is not in `chapter_titles`.
14. The time limit of a submission stops the reads. The feed POST occurs, and
    the other episodes are not in `chapter_titles`. This applies to a forced
    pass also.
15. A redirect that answers slowly at each hop stops at the one time limit of
    the file.
16. Two items with one track GUID give one entry, with the splits of the last
    item.

## Checks

Run in `stophammer-crawler/`. Each check is mechanical.

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

After the gate, the main session does a check with real data. It runs a local
node with a temporary database, `NODE_MEDIUMS=music,podcast` and
`MUSIC_PODCAST_ALLOW_GUIDS=ac746d09-7c3b-5bcd-b28a-f12d6456ca8f`. It runs the
crawler with an empty feed cache and `--force` in the mode `feed`, with the URL
of the Homegrown Hits feed. It then does the read of ADR 0136 "Consequences"
and records the size of the ingest request.

### Result Of 2026-12-25

The check used the real feed body and the 163 real chapters files from a local
server. The build sandbox has a proxy at `localhost`, and the fetch target rule
refuses that address. Thus the check did not test the fetch from the public
host. The first forced pass after the deploy tests it.

- The split at 3316.377 gives `chapter_title` "My Man Hates Christmas".
- The node stored a title for 1,925 of 2,026 remote splits. One chapters file
  was missing on the local server.
- The ingest request had 1,475,129 bytes. The field `chapter_titles` had
  approximately 100,000 of them.
- The pass took 43 seconds.

## Acceptance Criteria

Mechanical:

1. Each test of "Tests" passes.
2. The gate of the crate passes.
3. The check with real data gives the title.

Visual: none.
