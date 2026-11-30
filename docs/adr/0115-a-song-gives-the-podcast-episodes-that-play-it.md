# ADR 0115: A Song Gives The Podcast Episodes That Play It

## Status
Accepted on 2026-11-30 by the operator. The code of tasks 001 to 003 is
committed. No release holds it.

On 2026-11-30 the operator asked for two reads: how many times a podcast
played a song, and which podcasts played it. The operator chose the play
unit, the shown episodes and the two surfaces of this record on the same day.

- Revised: 2026-11-30. The orchestrator review
  (musicindex-research `research_notes/aggregation/stophammer-adr-0115-review.md`,
  commit `bc36841`) gave 11 findings. This revision applies each one. After
  finding 3, the operator chose the count on the two track lists also.
- Bar: crosses modules (the schema, the query module, the router, the OpenAPI
  document and the capabilities) and opposite choice by mistake (ADR 0110
  §6.6 keeps each read in one group, so an agent can refuse this read, or
  serve it on `/podcast/v1`, or count each hidden episode).
- Changes: [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §6.6 and
  §6.7: one route and one include of the music path read rows of the group
  `podcast` (section 3), and the route table gets its row (section 4).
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
- The foreign key of `value_time_splits` refers to `tracks`
  (`src/schema.sql:176`). A live item is not in `tracks`, so it has no VTS row.
- The only index on `value_time_splits` is on the source episode
  (`src/schema.sql:179` and `:180`). A read from a song to its episodes has
  no index.
- ADR 0110 §6.2 and §6.6 keep each read in the group of its path. The podcast
  path gives the GUIDs of a split and does not give the music track. No route
  goes from a song to the episodes that play it.
- `tracks.hidden` (migration `0074_track_hidden.sql`) marks a hidden episode
  of ADR 0114 §4. The signed event carries it, so a community node holds the
  same value.
- `GET /v1/tracks` takes no `include` (`ArtistTracksQuery`,
  `src/query.rs:414`). The tracks of `GET /v1/feeds/{guid}?include=tracks`
  come from a builder that is not the builder of a single track.
- `handle_capabilities` copies the fixed list `TRACK_INCLUDES`
  (`src/query.rs:7663`), with no group.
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
   - `remote_item_guid` is `T`, and `T` is the GUID of one held `music` track
     only. Also, no held feed of a group has the GUID `remote_feed_guid`.
3. These entries do not match:
   - An entry with no item GUID. A null `remote_item_guid` and an empty
     `remote_item_guid` both mean no item GUID. Such an entry names an album,
     not a song.
   - An entry of the local form (ADR 0114 §3.2).
   - An entry with an item GUID of two or more held `music` tracks, when the
     node holds no feed with its feed GUID. The node cannot tell which song it
     is (ADR 0040).
4. A live item is not an episode (ADR 0114 §3.3), and it has no VTS row
   (Context). An episode with the GUID of a live item of the same feed is
   an episode.
5. A hidden episode is not a play (ADR 0114 §4.3). A client can open each
   episode of the answer at `/podcast/v1`.
6. The node calculates the plays at each read. The answer uses the current
   `music` and `podcast` rows and the stored `hidden` value of each episode.
7. The count is a lower limit. A podcast that plays a song with no VTS entry
   gives no play.

### 2. The read

1. `GET /v1/feeds/{guid}/tracks/{track_guid}/podcast-plays` gives the plays
   of the song. It takes `limit` and `cursor` as the common query parameters
   of `docs/API.md` give them.
2. The answer has the envelope of each query route, with the two counts
   beside `data`:

   ```json
   {
     "data": [
       {
         "feed_guid": "uuid",
         "feed_title": "Mutton, Mead & Music",
         "feed_image_url": "https://example.com/show.jpg",
         "track_guid": "uuid",
         "title": "Episode 112",
         "pub_date": 1764460800,
         "entry_count": 2,
         "first_start_time_secs": 1325
       }
     ],
     "podcast_play_count": 41,
     "podcast_count": 9,
     "pagination": {"cursor": "opaque", "has_more": true},
     "meta": {}
   }
   ```

   - Each row is one play. `feed_*` is the podcast. `track_guid`, `title` and
     `pub_date` are the episode.
   - `feed_image_url` and `pub_date` can be null. The other row fields
     cannot be null.
   - `entry_count` is the number of matching entries in the episode.
   - `first_start_time_secs` is the lowest `start_time_secs` of those
     entries, in seconds from the start of the episode. It is an integer,
     cut down as the `start_time_secs` of a VTS row is.
   - `podcast_play_count` is the number of plays over all pages.
     `podcast_count` is the number of different podcasts over all pages.
   - `meta` is the `meta` of each query route.
3. The rows are in the sequence of `pub_date`, the newest first, then
   `feed_guid` and `track_guid`. An episode with no `pub_date` comes after
   each dated episode. The opaque cursor holds the three values.
4. An unknown song gives status 404, as the track route does. A song with no
   play gives an empty list and two counts of 0.
5. These four reads accept `include=podcast_plays`. Each track then gives
   `podcast_play_count` and `podcast_count`, with the values of item 2:
   - `GET /v1/tracks/{guid}`
   - `GET /v1/feeds/{guid}/tracks/{track_guid}`
   - each track of `GET /v1/feeds/{guid}?include=tracks`
   - each row of `GET /v1/tracks`

   A list read calculates the counts of all tracks of its page in one
   query. It does not make one query for each track.

### 3. The read crosses one group

1. **The condition.** The request is on the music path, `/v1` or
   `/music/v1`, and the groups that the node holds include `podcast`.
2. Each of these surfaces applies the condition:
   - the route of section 2. Without the condition, it gives status 404.
   - the include of item 2.5. Without the condition, a read ignores it, as a
     read ignores an include name that it does not know.
   - `podcast_plays` in `capabilities` and in `include_params` of each
     capabilities path. Without the condition, the answer does not name it.
3. The route and the include read the rows of the group `podcast`. ADR 0110
   §6.2 and §6.6 do not apply to them. They apply to each other read.
4. A community node applies the condition with its own groups. When it holds
   the rows and the groups of the primary, it gives the answer of the
   primary.

### 4. The route table

The table of ADR 0110 §6.7 gets this row. The route has the class `group`
and is served only on the path of the group `music`.

| Route | Class |
|---|---|
| `GET /v1/feeds/{guid}/tracks/{track_guid}/podcast-plays` | group, music path only (ADR 0115 §3) |

### 5. The data

1. A migration adds an index on `value_time_splits` for the read of
   section 2. The task measures the key `(remote_item_guid)` and the key
   `(remote_item_guid, remote_feed_guid)`, and selects one by the result.
2. The node stores no count.
3. No event changes.
4. No new value comes from a feed body, so no refill pass is necessary
   (ADR 0077).

## Consequences

- The read gives no play until the deploy sets `NODE_MEDIUMS` with the group
  `podcast` and a release holds ADR 0114.
- An "episodes only" feed gives plays only from its shown episodes. A song
  that one talk show plays one time gives no play.
- The count can change with no change of an episode. A new `music` track with
  the same item GUID removes a play of the second condition of §1.2, and its
  retirement brings the play back. A new feed with the GUID
  `remote_feed_guid` of an entry changes which condition applies.
- The index adds a small cost to each VTS write.

## Checks

Mechanical, each one a test:

1. §1.1: an episode with three matching entries gives one row with
   `entry_count` 3, and `podcast_play_count` 1.
2. §1.2: an entry with an unknown `remote_feed_guid` and a unique
   `remote_item_guid` matches. The same entry matches no song when two held
   `music` tracks have that item GUID.
3. §1.2: an entry with the GUID of a held `podcast` feed and the item GUID of
   one `music` track does not match that track.
4. §1.3: an entry with a null item GUID, an entry with an empty item GUID and
   a local entry give no play.
5. §1.4: an ingest of a feed with a live item and an episode with the same
   GUID gives the plays of the episode only.
6. §1.5: a hidden episode gives no row and no count.
7. §1.6: a second `music` track with the same item GUID removes a play of
   the second condition, and its retirement brings it back. The arrival of
   the named `music` feed changes the match to the first condition.
8. §2.3: a page boundary between two episodes with the same `pub_date`, and
   between two episodes with no `pub_date`, skips no row and repeats no row.
9. §2.4: an unknown song gives 404. A held song with no play gives an empty
   list and counts of 0.
10. §2.5: each of the four reads gives the counts of the route. A list read
    makes one count query for each page.
11. §3: on `/v1` and `/music/v1` of a node with `podcast`, the route, the
    include and the capability are present. On `/podcast/v1`, on a node
    without `podcast`, and on a community node with podcast rows and no
    group `podcast`, none of the three is present.
12. §4: the route table test of ADR 0110 §6.7 holds the new row.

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
retire and after each change of the `music` rows (Consequences). The task
measures the read first (§5.1). A stored count is a later change if the
measurement needs it.

### The count on the single-track reads only

A client that shows a count next to each song of a list then needs one more
read for each song. The operator chose the count on the two lists also.

### Two names for the count

The route and the include give the same value. One name,
`podcast_play_count`, on both surfaces lets a client read one field.
