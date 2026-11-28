# ADR 0110 Task 009: The Crawler Selects Candidates By Group

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §9
and §10.5 to §10.6 (the crawler side).

Repository: `stophammer-crawler`, a separate Git repository at
`stophammer/stophammer-crawler`. It needs task 008. The field of task 008 is
`retire_pending: true` in the ingest answer. The answer of the retire itself
does not have the field.

## Goal

The crawler reads the groups of the node from `/node/info` and selects the
candidates of each group with the admission `open`, and publisher feeds. It
skips a refused URL by the rules of §9.4 and §9.8. It sends its kept body
again while a retire waits (§10.5). At its first start with this release, it
clears each cached node answer `rejected` (§10.6).

This task does not add the list mode of §9.6. ADR 0109 owns that mode, and
ADR 0109 is not accepted. The crawler treats each admission value that is
not `open` as not open, so `Admission::Other` of task 001 needs no change.

## Steps

1. `src/main.rs` or a new module: at the start of each pass, read
   `GET /node/info` and its `mediums` field (task 002). A node with no
   `mediums` field gives `music` with `open`. Use
   `stophammer_parser::medium_group` for the map (§9.1).
2. `src/feed_skip.rs`: replace `is_index_medium` with a function that takes
   the groups of the node. Change each caller: `feed_skip.rs:175`,
   `modes/gossip.rs:346`, `modes/import.rs:792` and `modes/import.rs:1331`
   (§9.2). The selection is each medium of a group with `open`, and
   `publisher`.
3. `src/modes/refresh.rs`: read `feeds/recent?medium=all` of the path of each
   group with `open`. Also read `GET /node/publisher-feeds` (§9.3). Do not
   refresh a group that is not `open`. The comparison reader of
   `modes/podcastindex.rs:707` uses the same paths.
4. `prior_medium_gate_skip` (`feed_skip.rs:53`) follows §9.4:
   - A refusal for a medium in a group with `open` causes no skip.
   - A refusal for a medium in no `open` group causes a skip. Read the
     prefixes `[medium_music]` and `[medium_group]` in the same way.
   - `[publisher] publisher_not_named` causes a skip of 30 days.
   - A refusal for an absent medium causes a skip of 30 days.
   - A follow from the publisher reference of a music feed (`follow.rs:167`)
     does not read the skip.
   - No skip applies to a URL while its last answer has the field of task
     008.
5. `src/follow.rs`: a publisher feed gives the URL of each item with no
   `medium` attribute and of each item whose attribute is a medium of an
   `open` group (§9.7). The limit of 200 URLs (ADR 0054 §3) does not change.
6. The 413 rule (`feed_skip.rs:34-44`) applies to each feed, also to a feed
   with a medium (§9.8). The skip stays seven days.
7. `src/crawl.rs`: add the full text `[publisher] publisher_not_named` to
   `UNCACHED_NODE_REASONS` (§9.9).
   - When the last answer has the field of task 008, a `304` sends the kept
     body again (§10.5). Change the rule near `crawl.rs:959`.
8. At the first start with this release, clear each cached node answer
   `rejected` once (§10.6). Record in the cache that the clear ran, so a
   second start does not clear again.
9. Docs: update the crawler `README.md` and `AGENTS.md` where they name
   `is_index_medium`, the 413 rule or the skips.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Medium group map | reuse | `stophammer-parser/src/lib.rs` | The module `medium_group` of task 001. The crawler uses the parser by path |
| Feed skip rules | extend | `stophammer-crawler/src/feed_skip.rs` | `is_index_medium`, `prior_medium_gate_skip` and the 413 rule |
| Refresh reader | extend | `stophammer-crawler/src/modes/refresh.rs` | `fetch_feeds_recent_page` reads one path for each group |
| Follow URLs | extend | `stophammer-crawler/src/follow.rs` | `all_follow_urls` |
| Uncached reasons | extend | `stophammer-crawler/src/crawl.rs` | `UNCACHED_NODE_REASONS` and `plan_after_response` |
| Feed cache | extend | `stophammer-crawler/src/feed_cache.rs` | The cached node answer and the clear of step 8 |

## Acceptance Criteria

Each criterion is mechanical. The crawler has no `tests/` folder, so each
test is an in-module test in the file that it names.

1. A node with no `mediums` field gives the selection `music`, `musicL` and
   `publisher`, the same as `is_index_medium` today. Test in
   `feed_skip.rs`: `a_node_with_no_groups_selects_music`.
2. A node with `music` and `podcast`, both `open`, selects `podcast`. A node
   with `podcast` as `list` does not select `podcast`. Test in
   `feed_skip.rs`: `the_selection_follows_the_groups`.
3. Each case of step 4 gives its skip or no skip. Test in `feed_skip.rs`:
   `the_prior_refusal_skips`.
4. A `413` for a feed with a medium causes a skip of seven days. Test in
   `feed_skip.rs`: `a_413_skips_each_feed`.
5. A publisher item with no attribute gives its URL. An item with the
   attribute `video` does not. Test in `follow.rs`:
   `a_publisher_follows_the_open_groups`.
6. After a `304`, the crawler sends the kept body when the last answer is
   `[publisher] publisher_not_named` or has the field of task 008. Test in
   `crawl.rs`: `a_pending_retire_sends_the_body_again`.
7. The first start clears each cached `rejected` answer. A second start does
   not. Test in `feed_cache.rs`: `the_first_start_clears_rejected_answers`.
8. The refresh mode reads one `feeds/recent` path for each `open` group and
   `GET /node/publisher-feeds`. Test in `modes/refresh.rs`:
   `refresh_reads_each_open_group`.
9. The gate passes in `stophammer-crawler`: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.

## Open points

- Main session choice of 2026-11-28, open: gossip gives each follow URL of
  a notification the level `FollowLevel::Publisher`. The crawler cannot
  tell a publisher reference of a music feed from a listed feed of a
  publisher feed at that level. Thus no follow URL at that level reads the
  skip (`follow_reads_skip` in `src/modes/gossip.rs` of the crawler).
- Main session choice of 2026-11-28: the field `retire_pending: true` is
  kept in the cached node reason as the text `[retire_pending=true]`. The
  feed cache has no column for it.
