# ADR 0128: A List Gives The Newest Tracks

## Status
Accepted on 2026-12-10, on the request of the orchestrator for the operator
(musicindex-research `37771e4`,
`research_notes/client-apps/browse-tabs-plan.md`, section "Handoff:
stophammer"). The brief lets stophammer select the form of the read. The
operator did not examine the form.

- Bar: crosses repositories. musicindex-lib sends the request, and the two
  Rainbrook apps show the list only when the node gives the capability name
  of §7.
- Changes: [ADR 0126](0126-the-lists-and-their-rows.md) items 53, 54 and 61.
  A sixth list route takes the shared filter, and its row type is `track`.
- Uses: [ADR 0100](0100-the-search.md) items 15 to 20 for what each filter
  field reads on a track. [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md)
  §6 for the groups of a path. [ADR 0114](0114-a-music-podcast-is-admitted-by-its-known-songs.md)
  §4 for the hidden episodes. ADR 0044 §4 for a `v1` addition.

## Date
2026-12-10

## Context

The Search screen of the two apps gets a tab that shows the newest tracks,
with a maximum of two tracks for each release. No route gives this list:

- `GET /v1/tracks` needs `artist` and follows the time at which the node
  stored the track.
- `GET /v1/search` needs a term.
- `POST /v1/track-batch` needs the GUIDs.

The brief recommends an optional `artist` on `GET /v1/tracks`. The shared
filter of ADR 0126 also has a field `artist`, which reads words. On
`GET /v1/tracks`, `artist` is one full name. One route cannot give the name
the two meanings. With a saved filter on an artist, the node would give a
different list in a different sequence.

## Decision

### 1. The route is `GET /v1/recent-tracks`

| Option | Good points | Bad points |
|---|---|---|
| A. `GET /v1/recent-tracks` (selected) | Each filter field has one meaning. `GET /v1/tracks` does not change. An older node gives status 404 | One more route |
| B. `artist` optional on `GET /v1/tracks` | No new route | `artist` has two meanings. The route has two sequences and two cursor forms |
| C. `GET /v1/tracks/recent` | The path is near `GET /v1/feeds/recent` | The path hides a track with the GUID `recent` from `GET /v1/tracks/{guid}` (ADR 0127 §1) |

It is a `group` route, so each held group has it, for example
`GET /podcast/v1/recent-tracks`. A community node serves it.

1. The list holds each track of the group of the path.
2. It holds no track that has the mark `hidden`, in each group.
3. The row is the row of `GET /v1/tracks`, with the same `include` names.
4. `limit` and `cursor` have the rules of the other lists. The default of
   `limit` is 50 and the maximum is 200.

### 2. The sequence follows the publication date of the track

1. The track with the newest `pub_date` comes first.
2. A track with no date has the key `-1`, as a feed with no date on
   `GET /v1/feeds/recent` (ADR 0126 item 46). Thus it comes after each track
   with a date from 1970 or later.
3. A date in the future has no special rule. The track comes first, as its
   feed does on `GET /v1/feeds/recent`. A rule that reads the clock would move
   rows between two pages.
4. Tracks with equal dates follow `feed_guid` and then `track_guid`, the two
   in descending byte sequence. The pair is the identity of a track, so no two
   rows have the same position.

### 3. `max_per_release` limits the tracks of one release

1. `max_per_release` is a number from 1 to 200. Another value gives status
   400. With no value, the list has no such limit.
2. The list keeps the first `max_per_release` tracks of each feed, in the
   sequence of §2. The limit applies to the full list, not to a page.
3. The filter applies before the limit. A release thus gives its newest tracks
   that the filter keeps.

### 4. The cursor names the last row

The cursor holds the date key, the `feed_guid` and the `track_guid` of the
last row. Two pages never repeat or skip a track when the data does not
change. A cursor is valid only with the parameters of the request that gave it.

### 5. The list takes the shared filter with the row type `track`

1. ADR 0126 items 53 to 57 apply. The fields are those of the row type `track`
   in the table of ADR 0126 item 53, also `min_duration` and `max_duration`.
   `role` and `not_role` give `unsupported_filter`.
2. Each field reads what it reads in a search with `type=track`. `after` and
   `before` read the date of the track.
3. A track with no index row has the rule of ADR 0126 item 56: a positive text
   field does not keep it, and a text exclusion does not remove it.

### 6. An index gives the sequence, and the node stores no copy

The migration adds an index of `tracks` on the key of §2. The read starts at
the date of the cursor and stops when the page is full. A second index holds
the shown tracks of each feed in the sequence of §2. Thus the limit of §3
reads only the first tracks of a release, with no sort.

With a positive text field, the read starts at the search index rows of the
tracks, keeps the rows that match, and sorts them. Without this rule, the read
examines each track in the date sequence until the page is full.

### 7. The capability name is `recent_tracks`

`GET /v1/node/capabilities` lists `recent_tracks` in `capabilities`, and
`list_filters` has the key `recent-tracks` with the row type `track`.

## Alternatives Considered

### A copy in memory, as in ADR 0119

The copy would hold each track of the node. The node would build it again each
30 seconds while changes arrive, and a filter would still read the database.
The index gives the page with no build and with no old rows. Rejected.

### The exclusion of a date in the future

A future date would keep a track out of the list until that date. The list of
the releases shows the feed at once, so the two tabs of the apps would not
agree. On 2026-12-10 the node held no such track. Rejected.

## Consequences

- A feed that states a date far in the future stays at the start of the list,
  as on `GET /v1/feeds/recent`.
- Each write of a track also writes a row in the two indexes.

## Guards

`tests/adr0128_recent_tracks_tests.rs` examines each rule of §1 to §5 and §7,
and the query plan of §6. `tests/adr0046_schema_sql_tests.rs` compares the
migration with the schema.
