# ADR 0110 Task 007: A Publisher Row Gets Its Items From The Target Feeds

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §5.4
(the `publisher` row), §7.1 and §7.4 to §7.11.
[ADR 0111](../adr/0111-the-publisher-links-of-a-feed-and-its-tracks.md) §4
restates the publisher view.

Repository: `stophammer`. It needs task 006.

## Goal

The group of a publisher item is the group of its target feed, found with
`db::resolve_listed_feed`. A publisher feed is in a path only when one of its
items is in the group of the path. Each read computes this when it runs. The
node stores no group of a publisher feed and no group of an item.

## Steps

1. `src/query.rs`, `publisher_direction` and each reader of
   `feed_remote_items_raw` and `feed_podroll_items`: the group of an item
   comes from the target feed (§7.1, §7.4, §7.7). An item with no `medium`
   attribute, or with an attribute that does not agree with the target
   feed, gets the group of the target feed. The attribute `publisher` keeps
   its meaning. An item with no held target is in no group, and no path
   gives it (§7.5).
2. A publisher feed is in a path when one of its items is in the group of
   the path (§7.6). Each publisher row of a path gives only the items of
   that group, and its counts count only those items. Apply this to the feed
   reads, the lists, the search (`publisher` rows of task 006), the counts
   and the publisher routes. Use one SQL fragment or one function for the
   join, and call it from each read.
3. A publisher feed with no held target gives 404 at
   `GET /v1/feeds/{guid}` on each path (§7.8).
4. The back-link check of ADR 0102 §2 (§7.10): the `music_to_publisher` row
   of a feed is confirmed when an item of the publisher feed resolves to
   that feed. The check does not read the attribute. `link_facts` counts the
   `publisher_to_music` rows of the path.
5. The `music_to_publisher` row of a feed keeps the GUID and the URL of its
   publisher feed. This is also true when the publisher feed is in no path
   (§7.11).
6. Measure one read of `GET /v1/feeds/{guid}?include=publisher` for the
   largest publisher feed of the newest backup in `backups/`, before and
   after the change. Report the two times. Add an index only when the plan
   needs it.
7. Docs: `docs/API.md` gives the rule of §7.6 for each publisher answer.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Listed feed resolver | reuse | `src/db.rs` | `resolve_listed_feed` finds a target by GUID, then by an observed URL, then by `feed_url` |
| Publisher direction | extend | `src/query.rs` | `publisher_direction` gets the group from the target feed |
| Link facts | extend | `src/query.rs` | `link_facts` counts the rows of the path |
| Publisher routes | extend | `src/query.rs` | `handle_publisher_search` and `handle_publisher_detail` |
| Publisher view tests | extend | `tests/adr0038_tests.rs` | The ADR 0111 test keeps its file name and gets the new rule where it changes |

## Acceptance Criteria

Each criterion is mechanical. Each test goes in
`tests/adr0110_publisher_rows_tests.rs`.

1. A publisher item with no `medium` attribute and a music target gives a
   `publisher_to_music` row on `/v1`. Test:
   `an_item_with_no_attribute_gets_the_group_of_its_target`.
2. An item whose target is not held gives no row on any path. Test:
   `an_unresolved_item_is_in_no_path`.
3. A publisher that lists music and podcasts gives only its music items on
   `/v1` and only its podcast items on `/podcast/v1`. Each count counts only
   those items. A publisher that lists only podcasts is not in the `/v1` lists.
   Test: `a_publisher_row_gives_the_items_of_its_path`.
4. A publisher feed with no held target gives 404 on each path, and
   `GET /node/publisher-feeds` gives it. Test:
   `a_publisher_feed_with_no_target_is_in_no_path`.
5. A publisher feed arrives before its target. When the target arrives, the
   next read of each path gives the publisher row with no write to the
   publisher feed. When the target retires, the next read does not give it.
   Test: `the_publisher_row_follows_its_targets`.
6. The `music_to_publisher` row of a music feed is confirmed by a publisher
   item with no attribute that resolves to that feed. Test:
   `a_back_link_is_confirmed_by_the_target_feed`.
7. The hand-back gives the two times of step 6.
8. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.
