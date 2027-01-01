# Stophammer Agent Guidelines

Guidelines for each agent, human or AI, that changes this repository and its
two crate repositories. When a fact here becomes false, correct this file in
the same change.

## Where The Work Stands

Release 0.25.1 of 2026-12-01 is the latest release. It promotes the
candidate `v0.25.1-rc.4`. The three repositories have the tag `v0.25.1`. On
2026-12-01, `GET /node/info` gave the version 0.25.1 and the revision
`3e37a0b`, which is the commit of `v0.25.1` and of `v0.25.1-rc.4`. The node
holds the groups `music` and `podcast`.

The candidate `v0.26.0-rc.19` runs on the primary. On 2026-12-26,
`GET /node/info` gave the version 0.26.0 and the revision `76a1197`. It
holds ADR 0119 to ADR 0134, a part of ADR 0135, and ADR 0136.
`GET /v1/node/capabilities` lists `not_explicit` in `search_filters` and in
`list_filters`.

`GET /node/info` gives the revision of the running node. [ADR 0065](docs/adr/0065-a-release-promotes-its-candidate.md)
gives how a release promotes its candidate, and
[ADR 0066](docs/adr/0066-a-version-number-tells-what-to-upgrade.md) gives the
version number. Each Accepted ADR in [the index](docs/adr/README.md) is in a
release, except the work in the next list.

### Work That No Release Holds

- [ADR 0095](docs/adr/0095-a-release-on-two-platforms-is-two-feeds.md) changes
  no code, so no release holds it.
- [ADR 0119](docs/adr/0119-a-list-in-memory-is-built-in-the-background.md)
  answers musicindex.org requests 34 and 35. Only the candidates of 0.26.0
  hold it.
- [ADR 0120](docs/adr/0120-a-live-item-row-gives-its-stream.md) gives the
  stream of a live item on each live item row, for the Rainbrook request of
  2026-12-02. Only the candidates of 0.26.0 hold it.
- [ADR 0121](docs/adr/0121-a-source-that-gives-no-feed-retires-its-feed.md)
  retires a held feed when its source gives no feed. The node and the crawler
  must ship in the same release (ADR 0121 §5). Only the candidates
  `v0.26.0-rc.2` to `v0.26.0-rc.19` hold it.
- [ADR 0122](docs/adr/0122-a-404-from-any-host-is-a-gone-answer.md) counts a
  `404` from each host as a gone answer. Only the node changes. Only the
  candidates `v0.26.0-rc.3` to `v0.26.0-rc.19` hold it.
- [ADR 0123](docs/adr/0123-a-search-can-hold-only-exclusions.md) lets a
  search with only exclusions run and adds `GET /v1/hosts`, for the
  orchestrator request of 2026-12-03. Only the node changes. Only the
  candidates `v0.26.0-rc.4` to `v0.26.0-rc.19` hold it.
- [ADR 0124](docs/adr/0124-a-search-filters-publisher-feeds-by-role.md) lets
  `GET /v1/search?type=publisher` take `role` and `not_role`, for the
  orchestrator request of 2026-12-05. Only the node changes. Only the
  candidates `v0.26.0-rc.5` to `v0.26.0-rc.19` hold it.
- [ADR 0125](docs/adr/0125-a-live-item-keeps-each-live-value.md) keeps each
  `podcast:liveValue` of a live item as `live_values`, for the orchestrator
  request of 2026-12-07 (Studio ADR 0323 item 3). The parser and the node
  change. Only the candidates `v0.26.0-rc.6` to `v0.26.0-rc.19` hold it.
- [ADR 0126](docs/adr/0126-the-lists-and-their-rows.md) is the one current
  ADR of the lists. It supersedes ADR 0099 with the same item numbers. Its
  items 53 to 62 let five list routes take the filter fields of the search,
  for the orchestrator request of 2026-12-09. Only the node changes. Only the
  candidates `v0.26.0-rc.7` to `v0.26.0-rc.19` hold it.
- `src/request_timing.rs` writes a summary of the request times of each route
  pattern to the log, for the orchestrator request of 2026-12-10. The record
  is `docs/tasks/request-timing-task-001.md`. Only the node changes. Only the
  candidates `v0.26.0-rc.8` to `v0.26.0-rc.19` hold it.
- The reads of `include=link_facts` use cached statements and one read of
  each listed feed, for part 1 of the orchestrator brief of 2026-12-10
  (`~/build/musicindex-research/research_notes/performance/read-speed-brief.md`).
  The answers do not change. Only the node changes. Only the candidates
  `v0.26.0-rc.8` to `v0.26.0-rc.19` hold it.
- [ADR 0127](docs/adr/0127-a-client-reads-many-tracks-in-one-request.md) adds
  `POST /v1/track-batch`, for part 2 of the same brief. Only the node changes.
  Only the candidates `v0.26.0-rc.8` to `v0.26.0-rc.19` hold it.
- [ADR 0128](docs/adr/0128-a-list-gives-the-newest-tracks.md) adds
  `GET /v1/recent-tracks`, the list of the newest tracks, for the orchestrator
  request of 2026-12-10
  (`~/build/musicindex-research/research_notes/client-apps/browse-tabs-plan.md`).
  Only the node changes. Only the candidates `v0.26.0-rc.9` to
  `v0.26.0-rc.19` hold it.
- Migration 0079 indexes the artist name of the tracks, so
  `GET /v1/tracks?artist=` does not read all tracks. The route finds a name with
  a capital letter that is not ASCII. The OpenAPI document names the two `400`
  bodies of the six lists with a filter. The record is
  `docs/tasks/adr-0128-task-001.md`. Only the node changes. Only the
  candidates `v0.26.0-rc.9` to `v0.26.0-rc.19` hold it.
- [ADR 0129](docs/adr/0129-a-feed-url-gets-its-list-of-problems.md) adds
  `GET /v1/feed-problems`, the list of the problems that the node detects for
  a feed URL, a feed GUID or a host, for the orchestrator request of
  2026-12-12 (Studio ADR 0330). The links that wait for the side of a feed
  are one kind of problem. The records are `docs/tasks/adr-0129-task-001.md`
  and `docs/tasks/adr-0129-task-002.md`. Only the node changes. Only the
  candidates `v0.26.0-rc.12` to `v0.26.0-rc.19` hold it.
- Each row with `two_way_link_count` also gives `one_way_link_count`
  ([ADR 0126](docs/adr/0126-the-lists-and-their-rows.md) item 14), and a
  listed album with a role conflict is in no artist list of a publisher feed
  ([ADR 0061](docs/adr/0061-a-publisher-read-counts-its-listed-artists.md)
  §1), for the orchestrator requests of 2026-12-12. The record is
  `docs/tasks/publisher-link-counts-task-001.md`. Only the node changes. Only
  the candidates `v0.26.0-rc.12` to `v0.26.0-rc.19` hold it.
- The archive queries of the `gossip` crawler use the index of the listener,
  for the orchestrator request of 2026-12-11. `rank_search` in `src/search.rs`
  logs the length of the search text, not the text. The record is
  `docs/tasks/archive-scan-task-001.md`. The crawler and the node change.
  Only the candidates `v0.26.0-rc.10` to `v0.26.0-rc.19` hold it.
- The count of the `import` gap uses an index, for the orchestrator request of
  2026-12-11. The record is `docs/tasks/import-gap-scan-task-001.md`. Only the
  crawler changes. Only the candidates `v0.26.0-rc.11` to `v0.26.0-rc.19` hold
  it.
- Migration 0080 makes `entity_quality` a `WITHOUT ROWID` table, so a first
  search reads fewer pages, for the orchestrator request of 2026-12-11. The
  record is `docs/tasks/entity-quality-without-rowid-task-001.md`. Only the node
  changes. Only the candidates `v0.26.0-rc.11` to `v0.26.0-rc.19` hold it.
- [ADR 0130](docs/adr/0130-the-index-holds-person-feeds-and-their-links.md)
  holds person feeds and gives their credit links. The parser, the node and
  the crawler change. The node pins `stophammer-parser` `46a86ba`. A
  community node needs that parser revision, or it drops the new event
  fields. Only the candidates `v0.26.0-rc.13` to
  `v0.26.0-rc.19` hold it.
- [ADR 0131](docs/adr/0131-a-node-names-its-source.md) gives the source of
  the build in `source` of `GET /v1/node/capabilities`. Only the node changes.
  Only the candidates `v0.26.0-rc.14` to `v0.26.0-rc.19` hold it.
- [ADR 0132](docs/adr/0132-an-alternate-enclosure-keeps-each-source.md)
  keeps `default`, `bitrate`, `height`, `lang`, `codecs` and each source of
  a `podcast:alternateEnclosure`, for the orchestrator request of 2026-12-18
  (musicindex ADR 0150). The parser (`7c4898d`) and the node change. The node and the
  crawler must ship in the same release (ADR 0132 §4). The records are
  `docs/tasks/adr-0132-task-001-parser-reads-each-source.md` and
  `docs/tasks/adr-0132-task-002-node-keeps-each-source.md`. Only the candidates
  `v0.26.0-rc.14` to `v0.26.0-rc.19` hold it.
- [ADR 0126](docs/adr/0126-the-lists-and-their-rows.md) items 14 and 30
  give `cover_image_urls`, the images of at most 4 releases, on each
  `publisher` row with link facts and on each `name` row of
  `GET /v1/artist-names`, for the orchestrator request of 2026-12-21. The
  record is `docs/tasks/cover-image-urls-task-001.md`. Only the node changes.
  Only the candidates `v0.26.0-rc.14` to `v0.26.0-rc.19` hold it.
- [ADR 0133](docs/adr/0133-a-filter-keeps-the-feeds-with-an-agreed-role.md)
  adds the filter `agreed_role_other_than` for `publisher` rows, for the
  orchestrator request of 2026-12-21 (musicindex ADR 0158). The record is
  `docs/tasks/adr-0133-task-001-agreed-role-filter.md`. Only the node
  changes. Only the candidates `v0.26.0-rc.14` to `v0.26.0-rc.19` hold it.
- The TLS of the node ([ADR 0019](docs/adr/0019-tls-acme-let-s-encrypt.md))
  renews a certificate in the last third of its validity time, at most 30
  days before its end. The server loads a renewed certificate with no
  restart. An order for an IP address names the `shortlived` profile. The
  API explorer has no default base URL, so it uses the address of its page.
  Only the node changes. Only the candidates `v0.26.0-rc.15` to
  `v0.26.0-rc.19` hold it.
- The search reads the nine letters that `order_key` changes as their ASCII
  letters, in the index and in the query text, so `oystein` finds `Øystein`,
  for the orchestrator request of 2026-12-22. `fold_letter` in `src/model.rs`
  is the one table of the letters. `fold_search_text` in `src/search.rs`
  also removes an apostrophe in a word, reads `&` as `and`, joins single
  letters with a full stop between them, reads `ft` and `featuring` as
  `feat`, and reads a full-width form and a Latin ligature as their plain
  letters. Migrations 0084 to 0086 empty `search_entities`, so the first
  start of a node with this change fills the search index again before it
  gives an answer. Only the node changes. Only the candidates
  `v0.26.0-rc.15` to `v0.26.0-rc.19` hold it.
- The corrections of the audit of 2026-12-22, for the orchestrator request of
  that date. Only the candidates `v0.26.0-rc.15` to `v0.26.0-rc.19` hold them:
  - An ingest compares each claim layer with no dependence on the row order
    (`in_claim_order` in `src/db.rs`), so the same feed data writes no
    replace event.
  - Migration 0087 adds `tracks.artist_key`, the order key of the artist
    name. `GET /v1/tracks?artist=` compares it, so `oystein berge` finds
    `Øystein Berge`. The first start fills the column.
  - The block check of an ingest reads each redirect hop (ADR 0053 §1).
  - A word of only punctuation is no word of a text filter (ADR 0100 items
    10 and 16).
  - A list of person feeds refuses each filter field (ADR 0126 item 55).
  - `api::Query` takes the place of the axum extractor, so a query string
    that a route cannot read gives a JSON error body.
  - The parser gives `remote_items_without_feed_guid`, the count of the
    `podcast:remoteItem` elements with no `feedGuid`, and reads an entity
    after a bare `&`. The node pin of the parser does not have these two
    changes.
  - The crawler uses `is_public_ip` of `musicindex-fetch-guard` (musicindex
    ADR 0104).
- [ADR 0116](docs/adr/0116-a-replace-event-with-no-change-is-not-written.md):
  an equal source layer writes no event and keeps its rows, so `observed_at`
  is the time of the last change of the layer. Only the node changes. Only
  the candidates `v0.26.0-rc.16` to `v0.26.0-rc.19` hold all of it.
- [ADR 0134](docs/adr/0134-the-log-drops-its-repeated-replace-events.md) adds
  the command `stophammer remove-repeated-events`, which removes the old
  repeated events from a copy of the database. Only the node changes. Only
  the candidates `v0.26.0-rc.16` to `v0.26.0-rc.19` hold it. The step ran on
  the primary on 2026-12-23. Only `v0.26.0-rc.17` to
  `v0.26.0-rc.19` hold the correction for the
  `-shm` file that a stopped node leaves.
- [ADR 0135](docs/adr/0135-an-operator-marks-content-as-explicit.md) §3 items
  1 to 4 and 6, and §4: each row gives the effective `explicit` flag, and the
  filter `not_explicit` removes the explicit rows. The record is
  `docs/tasks/adr-0135-task-001-explicit-flag-and-filter.md`. Only the node
  changes. Only the candidates `v0.26.0-rc.17` to `v0.26.0-rc.19` hold it. Only
  `v0.26.0-rc.18` and `v0.26.0-rc.19` hold the flag on the `publisher` rows of
  `GET /v1/artist-names` and on `confirmed_publisher` and
  `unconfirmed_publisher`.
- [ADR 0073](docs/adr/0073-a-value-time-split-keeps-both-forms.md) §4: each
  row of `value_time_splits` gives its `position`, for the orchestrator
  request of 2026-12-25. Only the node changes. Only the
  candidates `v0.26.0-rc.18` and `v0.26.0-rc.19` hold it.
- [ADR 0100](docs/adr/0100-the-search.md) item 19 and
  [ADR 0126](docs/adr/0126-the-lists-and-their-rows.md) item 53: the exclusion
  `not_tracks` removes the rows of a feed with that track count, for the
  orchestrator request of 2026-12-25 (musicindex ADR 0169 R-SINGLES-4). Only
  the node changes. Only the candidate `v0.26.0-rc.19` holds it.
- [ADR 0136](docs/adr/0136-a-remote-split-gives-its-chapter-title.md) gives
  the title from the episode chapters as `chapter_title` on each remote split,
  for part 3 of musicindex.org request 37. The node and the crawler change, and
  they must ship in the same release, the node first (ADR 0136 §7). The records
  are `docs/tasks/adr-0136-task-001-node-keeps-the-chapter-title.md` and
  `docs/tasks/adr-0136-task-002-crawler-reads-the-chapters-file.md`. Only the
  candidate `v0.26.0-rc.19` holds it.
- The registry of the event stream (`src/sse.rs`) stores events only for a feed
  with a listener, for the orchestrator request of 2026-12-30. In
  `docker-compose.yml`, `primary`, `gossip` and `podping-listener` have a
  memory limit.
  The record is `docs/tasks/sse-registry-memory-task-001.md`. Only the node
  changes. Only the candidate `v0.26.0-rc.20` holds it.
- SQLite keeps no memory count and uses the mimalloc allocator, so parallel
  reads do not wait for one lock, for the orchestrator request of 2026-12-31.
  The image sets `MIMALLOC_PURGE_DELAY=0`. The record is
  `docs/tasks/sqlite-memory-locks-task-001.md`. Only the node changes. No
  candidate holds it.
- [ADR 0126](docs/adr/0126-the-lists-and-their-rows.md) item 49: each
  `include=publisher` row gives `remote_release_date`, for the orchestrator
  request of 2026-12-31. Only the node changes. No candidate holds it.

- [ADR 0138](docs/adr/0138-a-value-that-breaks-the-specification-gets-a-public-warning.md)
  reads a `pubDate` with an incorrect day of the week or with no time zone, and
  gives an `incorrect_date` row in `GET /v1/feed-problems`.
  `source_answer.error` gives the error text of a refused body. In the parser, a
  rule with no namespace matches only an element with no namespace. The parser,
  the crawler and the node change, the node first (ADR 0138 §5). The records are
  `docs/tasks/adr-0138-task-001-parser-date-warnings-and-namespaces.md` and
  `docs/tasks/adr-0138-task-002-node-gives-date-and-refusal-problems.md`. No
  candidate holds it.

### Open Checks

Each line gives the owner, the condition and the next action.

- ADR 0019: no test sends an order for an IP address to Let's Encrypt. The
  first node that sets `TLS_DOMAIN` to an IP address shows if the order with
  the `shortlived` profile passes.
- ADR 0122: count the `ADR 0067` lines of the primary log of the `refresh` of
  2026-12-06, to see how many feeds the first pass under ADR 0122 counted.
- ADR 0098 §2: count the feeds with a recipient of `type="lightning"` in the
  first backup after 2026-11-24. The ADR status gives the first count.
- [ADR 0057 task 003](docs/tasks/adr-0057-task-003-a-block-skips-the-verifier-chain.md):
  release 0.24.0 holds it. Its "Open Checks" give the check after the deploy.
  On 2026-11-29 the label feed gives `200`, so the check is open.
- [ADR 0132](docs/adr/0132-an-alternate-enclosure-keeps-each-source.md):
  the candidates `v0.26.0-rc.14` to `v0.26.0-rc.19` hold it. The refill pass
  ran on the primary.
  On 2026-12-22 its log gave `fetch: ok=12950 not_modified=0 rate_limited=0
  other=428 wasted_200=0` and `crawl: done`. On the backup of 2026-12-23, the
  two counts of its "Consequences" give 35 rows and 14 feeds, and a track read
  on the primary gives the values. The refill check stays open until a live
  item read gives the values (ADR 0077 §2).
- [ADR 0107](docs/adr/0107-a-feed-keeps-its-podroll.md): release 0.24.0 holds
  it. The refill pass and the refill check of its "Consequences" are open
  until the check passes (ADR 0077 §2).
- [ADR 0110](docs/adr/0110-a-node-holds-a-set-of-medium-groups.md) is
  Accepted. Release 0.24.0 holds tasks 001 to 011. Its §12 open points 1, 3,
  4, 5 and 6 stay open.
- [ADR 0114](docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md):
  release 0.25.0 holds it. Its §10 item 1 gives two counts after the first
  `podcastindex` pass that reads the VTS list.
- [ADR 0115](docs/adr/0115-a-song-gives-the-podcast-episodes-that-play-it.md):
  release 0.25.0 holds it. Measure the index of its §5.1 on a backup of the
  production database. Add the result to
  [the index measurement](docs/reviews/adr-0115-index-measurement.md).
- [ADR 0113](docs/adr/0113-a-block-can-apply-to-one-group.md): the primary
  holds the six rows of its §6. A change to the block rule changes
  `docs/API.md` and `docs/operations.md` in the commit of its code.
- [ADR 0055](docs/adr/0055-the-primary-fetches-what-it-signs.md) stays
  Proposed until a crawler or a nominator runs outside the host of the
  primary, or a leak of `CRAWL_TOKEN` is suspected.
- [ADR 0135](docs/adr/0135-an-operator-marks-content-as-explicit.md) is
  Accepted. No code exists for the operator mark (§1, §3 item 5, §5 and §6) or
  for the block of a track (§7). The next action is the task packets of these
  two parts.
- [ADR 0136](docs/adr/0136-a-remote-split-gives-its-chapter-title.md): the
  refill pass ran on the primary on 2026-12-26 for the 40 feeds with a remote
  split, and no feed failed. The read of its "Consequences" gives the title. On
  that date, one episode of each feed gave 504 titles for 639 splits. The query
  of the refill check is open: run it on the first backup after the pass. The
  crawler also reads a start time in text form, for bitpunk.fm. Only the
  candidate `v0.26.0-rc.20` holds that change. After its deploy, run a forced `feed` pass with
  `--no-revalidate` for `https://zine.bitpunk.fm/feeds/bitpunk-fm.xml`, because
  a `304` keeps the earlier list.
- [SSE registry memory task 001](docs/tasks/sse-registry-memory-task-001.md):
  after the deploy, compare the process memory of the primary before and after
  a weekly `refresh`. If no large increase stays, lower the limit of
  `primary` to `512m`. The writes of the `gossip` crawler to its feed cache are
  open work in the same file.
- [SQLite memory locks task 001](docs/tasks/sqlite-memory-locks-task-001.md):
  start the Alpine image on a computer with Docker, run the waves of 8 and 32
  batches, and read `anon`. Deploy this change after the `anon` readings of the
  `refresh` of 2027-01-03, because it changes the allocator.
- [ADR 0138](docs/adr/0138-a-value-that-breaks-the-specification-gets-a-public-warning.md):
  after the deploy, run a forced `feed` pass with `--no-revalidate` for the
  feeds that the query of its "Consequences" gives. Then the same query gives
  fewer tracks than 54, the count of the backup of 2026-12-30.
- ADR 0064: `CONFIRMING_RELAY_HOSTS` stays empty until the relay gives a lease.
- ADR 0062: after the next stop of the gossip crawler, examine its memory
  during the catch-up of the podping archive.
- ADR 0126 item 36: when the gossip crawler sends changes, measure the time of
  a build of the artist list after a change.
- First requests: a first search or title filter is slow when its database
  pages are not in the file cache
  ([measurement](docs/reviews/first-request-page-reads.md)). On
  `v0.26.0-rc.11`, the second `podcastindex` pass gave `import_gap=0`, and a
  first search took 945 ms in the node 24 minutes after that pass. Thus other
  work also removes the pages, and its cause is not known. To find it, record
  the cache of the database file with `fincore` before a first request. The
  title filter itself has no change, and the operator has not decided on one.
- Wavlake gives some feeds a new URL. After the `refresh` of 2026-12-13, run
  the query of [the Wavlake review](docs/reviews/wavlake-address-change-2026-12.md)
  on the primary. It shows if 12 records moved to their new URL.
- ADR 0076: the HitIt operator checks its two visual criteria.
- ADR 0069 §1a follows podcast-namespace PR #793, which is open.
  [The guide](docs/publisher-links-guide.md) tells a feed author how to write
  the links.
- [The remaining accepted work plan](docs/plans/remaining-accepted-work-plan.md)
  gives two research items.

### Operating Facts

- After each release deploy, check that `gossip` is up on the new image.
  [The operations guide](docs/operations.md), "Deploy a release with
  Compose", gives the check.
- A timer starts the `podcastindex` pass each 3 hours (ADR 0081 §1). No
  timer starts `import` (ADR 0118). A timer starts `refresh` on Sunday at
  03:00 local time (ADR 0104 §1). The three
  crawler services use the image variable of the gossip crawler, and a release
  deploy pins that variable in `.env`.
- When `url_differences` is not the count that the ADR 0104 status gives,
  read the table (ADR 0104 §5).
- The operations guide gives the rate limit, the published ports, the dropped
  Linux capabilities and the read-only root file systems.
- The podping listener runs podping-gossipwatcher `sha-c7fc83e` since
  2026-12-18. That is v0.16.0 of the suorcd fork with the InTheMorning
  changes, iroh 1.7.0 and iroh-gossip 0.103.0. Its archive deletes old rows
  in batches of 5,000 and has indexes for retention. It drops a podping with no
  valid signature, and `ALLOW_UNTRUSTED=true` lets it start with no trusted
  publishers file. `deploy-podping-listener.sh` deploys a listener commit
  from its GHCR image.
- `.env` on the host pins the podping listener image by digest. CI pins each
  GitHub Action by commit SHA and runs `cargo deny check advisories`.
  `deny.toml` gives the reason for each ignore.
- Wavlake sends no podping. The `podcastindex` pass finds a new Wavlake feed
  of the PodcastIndex music list within 3 hours (ADR 0081). A Wavlake record
  moves to its self link mostly through a crawl of the music URL form, or
  through the cache replay with `--self-links` (ADR 0052).
- `stophammer-crawler/scripts/export-feed-cache-ndjson.py` and the `ndjson`
  mode replay a cached body with no fetch. `--copies` gives the copy rows.
  `--value-blocks` gives the refill pass of ADR 0098 §6. The default gives the
  source URLs.

### Client Requests

[The HitIt requests](docs/plans/hitit-open-requests.md) and
[the musicindex.org requests](docs/plans/musicindex-open-requests.md) give the
status of each request. In earlier documents of this repository, the name
v4vmm means HitIt (HitIt ADR 0096).

## Repository Layout

This repository holds three independent Cargo crates. It is not a Cargo
workspace.

| Path                        | Crate                 | Purpose                                             |
|-----------------------------|-----------------------|-----------------------------------------------------|
| `./`                        | `stophammer`          | Primary / community node, signed event log, API    |
| `./stophammer-crawler/`     | `stophammer-crawler`  | Feed crawler (gossip, podping, import, ndjson)     |
| `./stophammer-parser/`      | `stophammer-parser`   | Canonical RSS parser                                |

Each crate builds, tests and lints independently. Each is its own Git
repository with its own GitHub upstream under `InTheMorning`.
`stophammer-crawler/AGENTS.md` and `stophammer-parser/AGENTS.md` give the
rules of those repositories. Read the one for the crate that you change.

Operator choice 2026-11-23: the stophammer session owns the three
repositories. It commits in each repository separately, with the gate of
the `AGENTS.md` of that repository.

## Project Overview

Stophammer is a quality-gated V4V (Value-for-Value) music podcast index
built in Rust. Primary nodes ingest feeds, run verifiers and sign events.
Community nodes are read-only replicas that receive pushed events.

- **Edition**: Rust 2024
- **Database**: SQLite (WAL mode)
- **HTTP**: Axum 0.8 on Tokio
- **Identity**: Ed25519 signed events

## Commands

The `project-baseline` skill gives the gate. CI runs the same steps
(`.github/workflows/ci.yml`). Run the gate in each crate that you change.

```bash
cargo test --test migration_tests     # the migration tests
cargo run --release                   # a primary node
NODE_MODE=community cargo run --release
cargo run --bin gen_openapi           # prints the OpenAPI document
```

The crawler has seven modes: `feed` (alias `crawl`), `import`, `ndjson`,
`gossip`, `refresh`, `podcastindex` and `podcastindex-tag`. The `gossip` mode
reads the stream that carries podping notifications. The `podcastindex-tag`
mode writes the feeds of one PodcastIndex tag list for research counts. It
sends nothing to the node. `stophammer-crawler/AGENTS.md` gives the
environment of each mode. The `feed`, `refresh`, `gossip`, `import` and
`podcastindex` modes keep a fetch cache (ADR 0050).

`feed`, `refresh` and `gossip` follow a publisher link and the albums of a
`musicL` list. The `tests/adr0049_*` files and `stophammer-crawler/src/follow.rs`
guard the publisher rule of archived ADR 0049 §2. `tests/adr0060_list_items_tests.rs`
guards the list rule of archived ADR 0060 §5 and §6.

[ADR 0101](docs/adr/0101-a-publisher-feed-can-list-playlists.md) §2 and §3
change the two rules. `feed` and `refresh` follow in three waves. The waves
are the input feeds, the feeds that they name, and the album list of a
publisher that an album names. `gossip` follows in two levels, with its own throttle.

`cd stophammer-parser && cargo run --bin stophammer-parse < feed.xml` parses
one feed from standard input.

## Conventions

This section is advisory. No ADR owns these conventions. The `rust-dev` skill
owns naming, imports, error types and documentation. `[lints]` in
`Cargo.toml` gives the lint set of this crate.

- Wrap a blocking SQLite call in `tokio::task::spawn_blocking`. Use
  `db_pool::DbPool` for a read on the request path.
- Use `tracing` macros with structured fields, for example
  `tracing::warn!(feed_guid, "feed blocked")`. Do not use `println!` in
  library code.
- A tagged comment gives an ISO-8601 date: `// CRIT-0X ...` for a critical
  security note, `// FG-0X ...` for a feature gate, `// Finding-N ...` for an
  audit finding and `// Issue-<NAME>` for an issue.
- An enum on the wire uses `#[serde(rename_all = "snake_case")]`. A tagged
  union uses `#[serde(tag = "type", content = "data")]`.
- Compare a token, a signature or a value from a secret with
  `subtle::ConstantTimeEq`. `src/api.rs` and `src/verifiers/crawl_token.rs`
  do this.
- Validate external input at the ingest boundary: the verifiers and the
  handlers.
- Integration tests use the helpers of `tests/common/mod.rs`. A test of an
  internal API needs the `test-util` feature. A production build does not
  enable `test-util`.
- `api.html` is a hand-written page. Commit a change to it with the change of
  the API surface that it shows.
- Do not commit `signing.key`, a `*.env` file or a local database file.

## Module Structure (`stophammer` crate)

`src/lib.rs` gives the list of modules.

| Module         | Purpose                                              |
|----------------|------------------------------------------------------|
| `api`          | Axum router, handlers, shared `AppState`             |
| `apply`        | Idempotent application of signed events to the DB    |
| `blocks`       | Durable feed blocks: environment seed (ADR 0053)     |
| `community`    | Community-node sync, push-receive, primary register  |
| `db`           | SQLite schema init, core queries, pragmas            |
| `db_pool`      | WAL connection pool (1 writer, N readers)            |
| `event`        | Signed event envelope and serialisation              |
| `event_log`    | Removal of the repeated replace events (ADR 0134)    |
| `ingest`       | Crawler submission DTOs                              |
| `live`         | Pure ingest rules for a live item (ADR 0064)         |
| `medium`       | Podcast `<podcast:medium>` handling                  |
| `model`        | Core domain types (`Feed`, `Track`, `Artist`, …)     |
| `music_podcast`| Admission rules for a music podcast (ADR 0114)       |
| `node_mediums` | The medium groups of a node (ADR 0110)               |
| `openapi`      | OpenAPI schema (utoipa) for the HTTP surface         |
| `podcast_plays`| Reads of the podcast plays of a track (ADR 0115)     |
| `problems`     | Warning texts and their problem kinds (ADR 0129)     |
| `quality`      | Feed quality scoring heuristics                      |
| `query`        | Read-only query routes                               |
| `request_timing`| Summary of the request times of each route pattern  |
| `search`       | FTS5 full-text search                                |
| `signing`      | Ed25519 node-identity key management                 |
| `sse`          | Per-feed event channels and replay buffers (ADR 0037)|
| `sync`         | Event-log pagination and push/pull protocol          |
| `tls`          | ACME / Let's Encrypt automatic TLS                   |
| `verify`       | Feed-ingest verification pipeline (`VerifierChain`)  |
| `verifiers/`   | Built-in verifier implementations (plugin pattern)   |

`src/bin/gen_openapi.rs` prints the OpenAPI document to standard output.
`docs/openapi.json` holds its `--readonly` output, the read routes that
client apps use (musicindex ADR 0125 R-API-3). musicindex-lib makes its client
types from this file. `tests/openapi_document_tests.rs` fails when the file is
not current, and gives the command that writes it.
`scripts/create-release.sh` writes it again when it sets the version.

## Adding New Code

### New Verifier

1. Create `src/verifiers/<name>.rs` that implements the `Verifier` trait.
2. Register the module in `src/verifiers/mod.rs`.
3. Add a match arm to `build_chain()` in `src/verify.rs`.
4. Add the name to the `VERIFIER_CHAIN` text of `docs/verifier-guide.md`.
5. Add an integration test in `tests/`.

### New Database Migration

1. Create `migrations/000N_<description>.sql` with the next number.
2. Add the line `<file> <sha256>` to `tests/fixtures/migration_sha256.txt`.
   `tests/adr0023_migration_hash_tests.rs` guards each committed migration.
3. Change `src/schema.sql`. `tests/adr0046_schema_sql_tests.rs` guards it.
4. A migration version is its position in the `MIGRATIONS` array (ADR 0046).
   `tests/adr0046_runner_report_tests.rs` guards the report of a skipped
   migration. ADR 0046 gives the repair.

### New API Endpoint

1. Add the handler to `src/api.rs`, or to `src/query.rs` for a read.
2. Register the route in `build_router()`.
3. Add `#[derive(ToSchema)]` to a JSON response type, and register the type in
   `response_schemas()`.
4. Add the path to `spec_value()` in `src/openapi.rs`, with a `$ref` to the
   type. Add each new property or enum value to
   `tests/fixtures/v1-schema-fields.json`. Then write `docs/openapi.json`
   again.
5. Add an integration test in `tests/`, and document the route in
   `docs/API.md`.

These tests guard the steps: `tests/adr0044_schema_refs_tests.rs`,
`tests/adr0044_contract_guard_tests.rs` and
`tests/adr0044_field_removal_tests.rs`.

## Feature Flags

| Flag        | Crate          | Purpose                                  |
|-------------|----------------|------------------------------------------|
| `test-util` | `stophammer`   | Exposes test helpers to integration tests|

## What Binds You

[`docs/adr/README.md`](docs/adr/README.md) gives each current ADR with its
scope and status. It is the answer to what binds a change today. ADR 0045 owns
that index.

This file owns how an agent works in this repository. An ADR owns how the code
is shaped. This file names the ADR of a code rule and does not state the rule.

These ADRs own rules that touch each change:

- [ADR 0025](docs/adr/0025-source-claims-and-canonical-music-layers.md), the
  source claims: keep each raw source value. Do not discard one because a
  heuristic prefers another.
- [ADR 0004](docs/adr/0004-signed-event-log.md): the primary signs each event,
  and a community node verifies the signature before it applies the event.
  [ADR 0036](docs/adr/0036-sign-event-sequence-numbers.md) owns the signed
  sequence numbers.

`tests/adr0045_governance_guards_tests.rs` checks that the ADR files agree
with the index. It also runs the ADR link guard with `--bar-from 0101`, so
each ADR from 0101 has a `- Bar:` line. The `project-baseline` skill owns the
bar rule.

## Directory Reference

- `docs/adr/`: the decision records. `docs/adr/README.md` is the index of
  current decisions. `docs/adr/archive/` holds each superseded ADR, and each
  ADR whose rules a test enforces, for research only.
- `docs/plans/`: plans in progress, and the requests of a client repository.
  Delete a plan when its work is complete. First move each measurement that an
  ADR needs to `docs/reviews/`.
- `docs/tasks/`: the task packets of work that is not deployed. Delete a packet
  when its work is deployed.
- `docs/reviews/`: verification records, measurements and design reviews.
- `docs/security/`: security policies and audit records.
- `docs/API.md`, `docs/operations.md`, `docs/user-guide.md`,
  `docs/verifier-guide.md` and `docs/schema-reference.md`: the reference
  documents. Change each one with the code that it describes.
- `migrations/`: SQL migrations, in sequence.
- `scripts/`: operator scripts.
- `packaging/`: distribution files.
