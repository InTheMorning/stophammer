# ADR 0110 Task 004: The Node Accepts A Publisher Feed As A Container

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §4.2,
§4.3 and §7.2 to §7.3.

Repository: `stophammer`. It needs task 003.

## Goal

A publisher feed has no group. The node accepts it when a held music feed
names it, its own chain passes and it is within its limits. Ingest drops the
local tracks and the live items of a publisher feed.

## Steps

1. `src/api.rs`, `handle_ingest_feed`, the `Publisher` branch of task 003:
   - The named check (§7.2a) runs before the chain, out of the chain list.
     It compares the `podcast:guid` and the request URL of the incoming feed
     with the publisher references of the held feeds of the group `music`.
     A publisher reference is a row of `feed_remote_items_raw` with
     `lower(medium) = 'publisher'`. The check matches
     `remote_feed_guid` with the GUID, or `remote_feed_url` with the source
     URL. Do not use `db::resolve_listed_feed`.
   - A remote item of the publisher feed that lists a music feed does not
     name the publisher feed.
   - With no match, refuse with the fixed reason
     `[publisher] publisher_not_named`. The early return of today keeps the
     rows.
   - The chain is `VERIFIER_CHAIN_PUBLISHER`, default `feed_guid` (§7.2).
     §4.6 applies to its text: an unknown verifier stops the start.
   - Limits after the parse: 2 MiB and 1,000 remote items. A larger body
     gives status 413 and more items give status 400. Each reason starts
     with `[publisher]`.
   - The admission rule of a group does not apply (§3.8).
2. `src/db.rs`: add one function for the named check, adjacent to the
   functions of `feed_remote_items_raw`. Add an index on
   `feed_remote_items_raw(lower(medium), remote_feed_guid)` only when the
   query plan needs it, in a migration with its hash line.
3. Ingest drops the local tracks and the live items of a publisher feed, as
   for a `musicL` feed (near `src/api.rs:3264`, §7.3).
4. `src/verifiers/medium_music.rs`: remove the publisher branch. A publisher
   feed no longer reaches this verifier (§4.3). `payment_exempt` in
   `src/medium.rs` keeps `publisher` only when a caller still needs it. Else
   remove that part.
5. Docs: `docs/API.md` and `src/openapi.rs` give the two `[publisher]`
   reasons. `docs/verifier-guide.md` gives `VERIFIER_CHAIN_PUBLISHER`.
   `docs/operations.md` and `stophammer.env.example` give the variable.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Publisher reference rows | reuse | `src/db.rs` | `feed_remote_items_raw` already holds each `podcast:publisher` link of a held feed |
| Verifier chain | reuse | `src/verify.rs` | `build_chain` builds `VERIFIER_CHAIN_PUBLISHER` as each group chain of task 003 |
| Track drop of a list feed | extend | `src/api.rs` | The `musicL` drop also applies to a publisher feed |
| medium_music verifier | extend | `src/verifiers/medium_music.rs` | Its publisher branch leaves |
| Earlier publisher tests | extend | `tests/adr0101_playlist_publisher_tests.rs` | A test that needs a publisher feed first ingests a music feed that names it |

## Acceptance Criteria

Each criterion is mechanical. Each test goes in
`tests/adr0110_publisher_container_tests.rs`.

1. A held music feed names a publisher feed by GUID. The first ingest of
   that publisher feed is accepted, also when each of its items has no held
   target. A second test names the publisher feed by its source URL only.
   Test: `a_named_publisher_feed_is_accepted`.
2. A publisher feed is refused with `[publisher] publisher_not_named` in
   three cases: it lists only podcasts, it lists only held music feeds that
   do not name it, and no feed names it. Test:
   `an_unnamed_publisher_feed_is_refused`.
3. A publisher feed with 1,001 remote items gives status 400. A publisher
   body of 3 MiB on a node with a larger route limit gives status 413. Each
   reason starts with `[publisher]`. Test: `publisher_limits`.
4. The ingest of a publisher feed with an item writes no track and no live
   item. Test: `a_publisher_feed_keeps_no_track`.
5. A publisher feed runs only `VERIFIER_CHAIN_PUBLISHER`. With
   `VERIFIER_CHAIN_PUBLISHER=feed_guid,v4v_payment`, a publisher feed with no
   value block is refused by `v4v_payment`. Test:
   `a_publisher_feed_runs_its_own_chain`.
6. Each existing publisher test passes. A test that changes gets a music
   feed that names the publisher feed before the publisher ingest. List each
   changed test in the hand-back.
7. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.
