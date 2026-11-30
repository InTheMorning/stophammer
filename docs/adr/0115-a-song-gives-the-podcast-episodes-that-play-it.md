# ADR 0115: A Song Gives The Podcast Episodes That Play It

## Status
Proposed on 2026-11-30. No code is written.

On 2026-11-30 the operator asked for two reads: how many times a podcast
played a song, and which podcasts played it. The operator chose the play
unit, the shown episodes and the two surfaces of this record on the same day.

- Bar: crosses modules (the schema, the query module, the router, the OpenAPI
  document and the capabilities) and opposite choice by mistake (ADR 0110
  §6.6 keeps each read in one group, so an agent can refuse this read, or
  serve it on `/podcast/v1`, or count each hidden episode).
- Changes: [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §6.6 and
  §6.7: one route of the music path reads rows of the group `podcast`
  (section 3), and the route table gets its row (section 4).
- Uses:
  - [ADR 0073](0073-a-value-time-split-keeps-both-forms.md) for the two forms
    of a value time split.
  - [ADR 0114](0114-a-music-podcast-is-admitted-by-its-known-songs.md) for
    the known song, the episode and the shown episodes.
  - [ADR 0040](0040-store-track-identity-as-feed-scoped.md) for an item GUID
    that is not unique across feeds.
  - [ADR 0045](0045-governance-model-and-contract-ownership.md) for the
    contract.
  - [ADR 0100](0100-the-search.md) item 27 for the capabilities.

## Date
2026-11-30

## Context

- A podcast episode marks each song that it plays with a value time split
  (VTS) of the remote form (ADR 0073). The row in `value_time_splits` gives
  `remote_feed_guid` and `remote_item_guid`. These are the GUIDs of the album
  and of the song.
- The only index on `value_time_splits` is on the source episode
  (`src/schema.sql:179` and `:180`). A read from a song to its episodes has
  no index.
- ADR 0110 §6.2 and §6.6 keep each read in the group of its path. The podcast
  path gives the GUIDs of a split and does not give the music track. No route
  goes from a song to the episodes that play it.
- `tracks.hidden` (migration `0074_track_hidden.sql`) marks a hidden episode
  of ADR 0114 §4. The signed event carries it, so a community node holds the
  same value.
- On 2026-11-30 the newest backup held no podcast feed. The deploy keeps
  `NODE_MEDIUMS` unset, and no release holds ADR 0114. The backup held 26
  remote VTS rows, all in music feeds. 18 of them gave a `remote_item_guid`.

## Decision

### 1. A podcast play

1. A **podcast play** of a song is one shown episode of a held `podcast` feed
   with one or more matching entries (item 2). An episode with three matching
   entries is one play.
2. A **matching entry** is a VTS entry of the remote form in the episode. One
   of these conditions must be true for the song with the feed GUID `F` and
   the track GUID `T`:
   - `remote_feed_guid` is `F` and `remote_item_guid` is `T`.
   - `remote_item_guid` is `T`, the node holds no `music` feed with the GUID
     `remote_feed_guid`, and `T` is the GUID of one held `music` track only.
3. These entries do not match:
   - An entry with no `remote_item_guid`. It names an album, not a song.
   - An entry of the local form (ADR 0114 §3.2).
   - An entry of a live item. A live item is not an episode (ADR 0114 §3.3).
   - An entry with an item GUID of two or more held `music` tracks, when
     its feed GUID is not held. The node cannot tell which song it is
     (ADR 0040).
4. A hidden episode is not a play (ADR 0114 §4.3). A client can open each
   episode of the answer at `/podcast/v1`.
5. The count is a lower limit. A podcast that plays a song with no VTS entry
   gives no play.

### 2. The read

1. `GET /v1/feeds/{guid}/tracks/{track_guid}/podcast-plays` gives the plays
   of the song. It pages as `GET /v1/feeds/recent` does.
2. Each row gives one episode:
   - the podcast: `feed_guid`, `title` and `image_url` of the feed
   - the episode: `track_guid`, `title` and `pub_date`
   - `entry_count`: the matching entries in the episode
   - `first_start_time_secs`: the lowest `start_time_secs` of those entries
3. The answer gives `play_count` and `podcast_count`: the number of plays
   and the number of different podcasts, over all pages.
4. The rows are in the sequence of `pub_date`, the newest first, then
   `feed_guid` and `track_guid`.
5. An unknown song gives status 404, as the track route does. A song with no
   play gives an empty list and two counts of 0.
6. The two track routes of `/v1` accept `include=podcast_plays`. The track
   then gives `podcast_play_count` and `podcast_count`, with the values of
   item 3.

### 3. The read crosses one group

1. Only the music path serves the route of section 2: `/v1` and `/music/v1`.
   The route reads the rows of the group `podcast`. ADR 0110 §6.2 and §6.6 do
   not apply to this route and to the include of item 2.6. They apply to each
   other route.
2. `/podcast/v1` does not serve the route and does not accept the include.
3. A node that does not hold the group `podcast` gives status 404 on the
   route. It ignores the include, as a route ignores an include name that it
   does not know.
4. `GET /v1/node/capabilities` gives `podcast_plays` only when the node holds
   the group `podcast`.

### 4. The route table

The table of ADR 0110 §6.7 gets this row. The route has the class `group`
and is served only on the path of the group `music`.

| Route | Class |
|---|---|
| `GET /v1/feeds/{guid}/tracks/{track_guid}/podcast-plays` | group, music path only (ADR 0115 §3) |

### 5. The data

1. A migration adds an index on `value_time_splits(remote_item_guid)`. The
   read of section 2 uses it.
2. No event changes. A community node calculates the answer from its own
   rows, so a community node with the group `podcast` gives the answer of the
   primary.
3. No new value comes from a feed body, so no refill pass is necessary
   (ADR 0077).

## Consequences

- The read gives no play until the deploy sets `NODE_MEDIUMS` with the group
  `podcast` and a release holds ADR 0114.
- An "episodes only" feed gives plays only from its shown episodes. A song
  that one talk show plays one time gives no play.
- The count changes only when an episode is ingested, hidden or retired. A new
  song feed does not change the shown episodes (ADR 0114 §4.4).
- The index adds a small cost to each VTS write.

## Checks

Mechanical, each one a test:

1. §1.1: an episode with three matching entries gives one row with
   `entry_count` 3, and `play_count` 1.
2. §1.2: an entry with an unknown `remote_feed_guid` and a unique
   `remote_item_guid` matches. The same entry matches no song when two held
   `music` tracks have that item GUID.
3. §1.3: an entry with no `remote_item_guid`, a local entry and a live item
   entry give no play.
4. §1.4: a hidden episode gives no row and no count.
5. §2.5: an unknown song gives 404. A held song with no play gives an empty
   list and counts of 0.
6. §2.6: `include=podcast_plays` gives the counts of the route.
7. §3.2 and §3.3: `/podcast/v1/.../podcast-plays` gives 404. A node without
   the group `podcast` gives 404 and no `podcast_plays` capability.
8. §4: the route table test of ADR 0110 §6.7 holds the new row.
9. §5.2: a community node gives the answer of the primary.

Visual: none.

## Alternatives Considered

### One play for each VTS entry

This is simpler, but it counts a song two times when the episode splits it
over a talk break. The operator chose the episode.

### The hidden episodes in the count

This is closer to the real number of plays. But a client cannot open a
hidden episode, so some plays have no link. The operator chose the shown
episodes.

### The route on `/podcast/v1`

The question starts at a song, which is in the group `music`. On
`/podcast/v1` the path of the route names a feed that the podcast path does
not hold (ADR 0110 §6.2).

### A stored count on each track

A count column needs a write at each podcast ingest and a repair after each
retire. The index makes the read fast enough, and a stored count is a later
change if a measurement needs it.

### Only the route, with no include

A client that shows a count next to each song then needs one more read for
each song. The operator chose both.
