# ADR 0124: A Search Filters Publisher Feeds By Role

## Status
Accepted on 2026-12-05 by the operator. Proposed on 2026-12-05, on the
request of the orchestrator for the operator.

- Bar: crosses repositories. The clients send `role` and `not_role` only
  when the node gives the capability name of §5.
- Changes: [ADR 0100](0100-the-search.md) items 15, 16, 18, 19 and 27.
- Changed by: [ADR 0133](0133-a-filter-keeps-the-feeds-with-an-agreed-role.md)
  §3, for §4. The copy also gives the agreed roles of each publisher feed to
  the filter `agreed_role_other_than`.
- Changes: [ADR 0119](0119-a-list-in-memory-is-built-in-the-background.md)
  §1. The search reads the copy of the artist list.
- Uses: [ADR 0126](0126-the-lists-and-their-rows.md) item 14 for
  `stated_rels` and the confirmed links. ADR 0049 §6 for the role tokens.
- Uses: [ADR 0102](0102-a-publisher-view-shows-its-playlists.md) §1 for a
  confirmed playlist link and `two_way_playlist_link_count`.
- Uses: [ADR 0101](0101-a-publisher-feed-can-list-playlists.md). This ADR
  does not change it. The `rel` value `curator` stays a raw role token.
- Uses: musicindex ADR 0081
  (`docs/adr/0081-a-confirmed-link-groups-the-playlists-under-their-feed.md`
  in the musicindex repository) R-CURATOR-3 items 2 and 5 for the rule of
  `curator` (§2).

## Date
2026-12-05

## Context

- On 2026-12-05 the orchestrator sent a client request with an operator
  decision. The clients plan a search field `role:` with the values
  `artist`, `label` and `curator`, and an exclusion `-role:label`. Pages must
  stay full, and `sort` and the keyed cursors must operate as now.
- `GET /v1/search` takes no role filter. A request with `stated_rel` gives
  `400` with `unsupported_filter` (`parse_search_request` in
  `src/query.rs`). Only `GET /v1/feeds/recent`, `GET /v1/feeds/by-name` and
  `GET /v1/artist-names` take `stated_rel`, and none of them takes an
  exclusion of a role.
- Each search filter is a condition in the SQL of the search (ADR 0100
  item 18). The role of a publisher feed is not a stored column. The node
  calculates `stated_rels` at read time with `link_facts` over the rows of
  `load_publisher`. A link is confirmed only when the other feed names this
  feed back (ADR 0049 §6a). Thus a change of the other feed, or a change of
  the URL that resolves a link, changes the roles of this feed.
- `stated_rels` reads only the confirmed `publisher_to_music` links. A
  curator lists `musicL` feeds (ADR 0101), and these links have the
  direction `publisher_to_playlist`. Thus `stated_rel=curator` matches no
  feed now, on any route.
- The build of the artist list (ADR 0119 §1) calculates `link_facts` for
  each publisher feed of the group. The copy thus holds `stated_rels` and
  `two_way_playlist_link_count` for each publisher feed.
- The backup of 2026-12-05 19:59 UTC holds 1,825 publisher feeds. 1,806 of
  them give no `rel` on their `music` items. On 2026-12-05 the primary gave
  these counts in `GET /v1/artist-names?stated_rel=...`: `artist` 7, `label`
  2 and `curator` 0. `GET /v1/feeds/playlist-publishers` gave 4 rows.
- These counts come from `stated_rels`, which reads no playlist link. The
  section "The Playlist Links On 2026-12-05" gives the playlist links.
- Thus a role filter now selects a small set of feeds. The clients must not
  show an empty result as an error of the search.

## Decision

### 1. The role set of a publisher feed

The role set of a publisher feed is the union of these tokens:

- Each token of its `stated_rels` (ADR 0099 item 14).
- The token `curator`, when §2 gives it.

The node calculates the role set with the functions of the `publisher` view.
It uses no second role rule. A feed of a medium other than `publisher` has no
role set.

### 2. `curator` comes from a playlist link that agrees on the role

A publisher feed gets the token `curator` when it has a minimum of one
confirmed playlist link (ADR 0102 §1) with these two conditions:

- The link has `role_agreement` `both`. The two sides thus state the same
  role set.
- That role set holds the token `curator`.

This is the rule of the label in musicindex ADR 0081 R-CURATOR-3 item 5:
"The label lists "Curator" only when a confirmed link agrees on the role
curator". The role filter follows that label, so a search
with `role=curator` gives the feeds that the apps label "Curator".

- A confirmed playlist link with a different role, or with a `rel` on one
  side only, gives no token. R-CURATOR-3 item 2 gives the example: an artist
  feed that lists its own playlist with `rel="artist"` keeps the label
  "Artist".
- The `rel` of a playlist link gives no token other than `curator`.
- `GET /v1/feeds/playlist-publishers` (ADR 0102 §6) does not change. It
  stays the list of the Playlists section of R-CURATOR-3 item 2, and each
  confirmed playlist link counts there with each role. A feed with
  `role=curator` is thus always in that list, but a feed of that list can
  have no `curator` token.
- This rule reads the `rel` of the two sides of a playlist link. The rule of
  §1 that reads only the `rel` of the publisher side applies to
  `stated_rels`. ADR 0081 makes the agreement necessary for `curator`.

A `music` link with `rel="curator"` on the publisher side gives the token
`curator` through `stated_rels`. The union of §1 keeps it.

### 3. `GET /v1/search` takes `role` and `not_role`

- `role` keeps only the `publisher` rows whose role set holds the token.
- `not_role` removes the `publisher` rows whose role set holds the token. A
  feed with an empty role set stays.
- The value is one role token. The node normalizes it with the rules of
  ADR 0049 §6. A value that gives no token or more than one token gives
  `400` with `invalid_filter`. The node accepts each token, not only
  `artist`, `label` and `curator`.
- The two names apply only to `type=publisher`. Each other type, and a
  request with no `type`, gives `unsupported_filter` (ADR 0100 item 17).
- `role` is a positive filter. It does not repeat, and a request with only
  `role` runs as a search with no `q` (ADR 0100 item 22).
- `not_role` is an exclusion of ADR 0100 item 19. It can repeat. Each value
  is one exclusion and counts in the limit of 10 exclusions. A request with
  only `not_role` runs (ADR 0123 §1).
- A role filter selects rows. It does not change the rank, the sort or the
  cursor of a row.

The name is `role`, not `stated_rel`. The role set of §1 holds more than
`stated_rels`, so the same name with a different value would mislead a
client of `GET /v1/feeds/recent`.

### 4. The search reads the role sets from the copy of the artist list

- The node keeps the role set of each publisher feed in the copy of the
  artist list of ADR 0119 §1. It stores no table and no column for it.
- The search gives the GUIDs of the feeds that match to the SQL of the
  search as one bound value. The SQL selects the rows of these GUIDs, so the
  page stays full and the keyed cursors of ADR 0099 operate.
- The rules of ADR 0119 §2 and §3 apply. A role set can thus lag the newest
  write by 30 seconds, plus one second and the time of one build. A
  publisher feed that is newer than the copy has no role set. `role` does
  not match it, and `not_role` keeps it.
- ADR 0100 item 18 stays true for each other filter. A role filter reads the
  copy, not the stored rows.

### 5. The contract

- `/openapi.json` declares `role` and `not_role` on `GET /v1/search`
  (ADR 0100 item 26).
- `search_filters` of `GET /v1/node/capabilities` lists `role` and
  `not_role` for `publisher`. The handler and the capabilities read one
  table (ADR 0100 item 27).
- `GET /v1/node/capabilities` gives the name `search_role_filter`. A client
  sends `role` or `not_role` only when the node gives this name. An older
  node gives `400` with `unsupported_filter`.

## Operator Decisions

- On 2026-12-05 the operator selected the copy in memory of §4. The request
  asks for a store at the ingest with a backfill. See "A role table
  written at the ingest" below.
- On 2026-12-05 the operator selected the `rel` of the publisher side only
  (§1). The `rel` of the music side (`music_rel`) adds no token.

- On 2026-12-05 the orchestrator closed the curator rule of §2. The rule
  comes from musicindex ADR 0081 R-CURATOR-3 items 2 and 5, an existing
  operator decision. A role needs the agreement of the two sides, and the Playlists section
  counts each confirmed link.

## The Playlist Links On 2026-12-05

The main session read the `publisher` view of each publisher feed with a
`musicL` item. The backup of 2026-12-05 19:59 UTC holds four such feeds,
and the primary gave these rows:

| Feed | Title | Confirmed playlist links | Not confirmed |
|---|---|---|---|
| `a778e463-ecc3-5219-8f05-f33b3983e173` | ChadF's musicL playlist | 16 | 2 |
| `385ee3de-9325-5781-a073-e57885a97b5f` | ChadF's playlists | 2 | 0 |
| `ece8ae37-45ce-5221-b113-34904aa02b58` | Pyrohawk's playlists | 1 | 0 |
| `5bd38b45-9cf1-5cad-b08f-4fe234c8cc25` | Watusi's playlists | 1 | 0 |

- Each confirmed playlist link has `rel="curator"` on the two sides, with
  `role_agreement` `both`.
- No confirmed playlist link has an empty `rel` or a different value.
- The two links with no confirmation have `rel="curator"` on the publisher
  side only. Their feed also has confirmed links.
- Thus §2 gives `curator` to the four feeds now, and `role=curator` gives
  the same four feeds as `GET /v1/feeds/playlist-publishers`.

## Alternatives Considered

### A role table written at the ingest

A table of `(feed_guid, role)` gives the filter a plain SQL join. But a
confirmed link depends on two feeds and on the URL resolution of the link.
The ingest of a music feed, a playlist, a feed URL change and each retire
path must then calculate the roles of other feeds again. That is a second
role rule beside `link_facts`, and an error in one write path gives a wrong
filter with no visible sign. A community node must also fill the table from
its own rows. The copy in memory uses the existing calculation, needs no
backfill and costs no new build.

### `curator` for each confirmed playlist link

A confirmed playlist link with any role would give `curator`. The search
would then give `curator` to an artist feed that the apps label "Artist"
(ADR 0081 R-CURATOR-3 items 2 and 5). The list of the Playlists section
already gives each feed with a confirmed playlist link.

### A filter after the read, with a scan limit

This is the method of `stated_rel` on `GET /v1/feeds/recent` (ADR 0099). A
page can then be short or empty with `has_more` true, and the keyed cursors
of the search do not operate with it. The request asks for full pages.

### The name `stated_rel`

See §3. A client that sends `stated_rel=curator` to `GET /v1/feeds/recent`
gets no row, and the same request to the search would get rows.

## Consequences

- The clients get `role:` and `-role:` for publisher feeds. Most publisher
  feeds have an empty role set now, so `role:` selects few rows.
- `-role:label` keeps each feed with no role.
- The build of the artist list keeps one more set for each publisher feed.
  It reads no more rows.
- A role filter can lag a write by the age of the copy.

## How This Decision Is Checked

### Mechanical

`tests/adr0124_search_role_filter_tests.rs` proves these rules:

- `type=publisher&role=label` gives only the feeds whose role set holds
  `label`, with full pages over two pages of a keyed sort (§3, §4).
- `type=publisher&role=curator` gives a feed with a confirmed playlist link
  that agrees on `curator` (§2). It does not give these feeds:
  - A feed whose confirmed playlist link agrees on `artist`.
  - A feed with `curator` on one side only.
  - A feed whose playlist does not name it back.
- `not_role=label` removes the feeds with `label` and keeps a feed with an
  empty role set. A request with only `not_role` gives `200` (§3).
- `role` with no `type`, or with `type=feed`, gives `unsupported_filter`. An
  empty value and a value with two tokens give `invalid_filter`. A second
  `role` gives the error of a repeated positive filter (§3).
- Eleven exclusions with `not_role` among them give the error of the limit
  (§3).
- The capabilities give `search_role_filter`, and `search_filters` lists
  `role` and `not_role` for `publisher` only (§5).
- The role set of a feed in the copy equals `stated_rels` of
  `GET /v1/feeds/{guid}?include=publisher`, plus `curator` when that read
  gives a confirmed playlist link that agrees on `curator` (§1, §2).

### Manual

After the deploy, the main session reads
`GET /v1/search?type=publisher&role=curator`. Each row must be a row of
`GET /v1/feeds/playlist-publishers`. With the data of 2026-12-05, the two
routes give the same four feeds.

### Visual

None in this repository. The clients own the field `role:`.
