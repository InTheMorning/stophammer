# ADR 0135: An Operator Marks Content As Explicit

## Status
Proposed on 2026-12-24. No code exists. The operator selects the open points
of "Questions For The Operator".

- Bar: crosses modules (the signed events, the API and the client apps) and
  difficult to change (each community node stores the new events).
- Uses:
  - [ADR 0053](0053-a-correction-stays-applied.md) §1 and
    [ADR 0113](0113-a-block-can-apply-to-one-group.md) for the removal and the
    block of a feed.
  - [ADR 0025](0025-source-claims-and-canonical-music-layers.md) for the raw
    source values.
  - [ADR 0040](0040-store-track-identity-as-feed-scoped.md) for the track
    identity.
  - [ADR 0106](0106-a-feed-changes-its-guid-in-place.md) §2 for a GUID change.

  - [ADR 0126](0126-the-lists-and-their-rows.md) items 53 to 62 for the shared
    filter of the lists.
- Answers musicindex.org request 36, for the client rule of musicindex
  ADR 0164. In that record the operator chose on 2026-12-24 that a track is
  explicit when the track or its feed has the flag.

## Date
2026-12-24

## Context

The operator decided on 2026-12-24 that the two phone apps hide explicit items
by default. The apps also get "Report this content". After a report, the
operator needs an action in the index.

### The removal of a feed exists

ADR 0053 §1 owns it. `DELETE /v1/feeds/{guid}` retires the feed and blocks its
GUID and its source URL in one transaction. The next crawl gets `blocked`.
The signed events `FeedRetired` and `FeedBlocked` give the same result on each
community node. This record does not change these rules.

A block has one GUID or one exact URL. A copy of the content with a different
GUID at a different URL needs its own block.

### No record gives an operator mark

`feeds.explicit` and `tracks.explicit` hold the value of the feed. Each ingest
writes them again (`src/db.rs`), so a manual change does not stay.

### Most list rows do not give the flag

Only `FeedResponse` and `TrackResponse` have `explicit` in
`docs/openapi.json`. The rows of these routes do not give it:

- `GET /v1/search`
- `GET /v1/tracks`
- `GET /v1/recent-tracks`
- `GET /v1/live-items`

The tracks and the live items inside a feed read, and the remote items of a
playlist, also do not give it.

Thus a client cannot hide an explicit row of these lists without one more
read. A row with `cover_image_urls` gives images of releases with no flag.

### The counts of today

The backup `stophammer-20261223T065712Z.db` gives these counts:

| Rows | Explicit | All |
|---|---|---|
| Feeds of the group `music` | 47 | 8,636 |
| Feeds of the group `podcast` | 9 | 36 |
| Tracks | 1,442 | 29,753 |

- 29 feeds have no explicit flag but have an explicit track.
- 268 tracks have no explicit flag in a feed with the flag. They are in 39
  feeds.

The parser gives a track the flag of its feed only when the track has no
`itunes:explicit` tag. The stored value does not show the difference between
"no tag" and "not explicit".

## Decision

### 1. A mark is a signed fact in its own table

1. The table `explicit_marks` holds `mark_id`, `feed_guid`, an optional
   `track_guid`, `reason` and `marked_at`. A row with no `track_guid` marks the
   feed. One feed or one track has at most one row.
2. No ingest writes the table. Thus a new crawl does not change a mark.
3. The table has no foreign key to `feeds` or `tracks`. Thus a mark stays when
   the feed retires, and it applies again if the feed comes back.
4. A GUID change in place (ADR 0106 §2) changes `feed_guid` in this table also.
5. When a publisher changes the GUID of a track, the mark of the track does not
   apply to the new track. The operator marks the feed to prevent this.

### 2. A mark only adds the explicit flag

1. A feed is explicit when its feed says so or when it has a mark.
2. A track is explicit when its own value is explicit, when it has a mark, or
   when its feed is explicit by item 1. Thus 1,710 tracks of the backup are
   explicit, and not 1,442.
3. A mark on a track does not make its feed explicit.
4. A mark cannot make explicit content not explicit.

### 3. The API gives the effective flag

1. `explicit` gives the result of §2.
2. The new field `declared_explicit` gives the value of the feed file. It is
   on the same rows as `explicit`, on `FeedResponse` and `TrackResponse`.
3. These rows also give `explicit`:
   - Each feed row and each track row of the four routes of the Context.
   - Each track inside a feed read (`TrackSummary`).
   - Each live item, in a list and inside a feed read. It gives the flag of its
     feed. A later change can add the flag of the live item itself.
   - Each remote item of a feed, as `remote_explicit`, with the other
     `remote_` fields of ADR 0059. It gives the flag of the track that the
     entry names, or of the feed when the entry names no track. It is null when
     the node does not hold that track or feed.
4. `cover_image_urls` does not use the image of an explicit release.
5. A new mark and a removed mark build the lists in memory again (ADR 0119).
6. The quality score continues to use the value of the feed file.

### 4. A filter removes the explicit rows

1. The shared filter gets the exclusion `not_explicit`. Its only value is
   `true`. A different value gives `invalid_filter`.
2. It removes each row that is explicit by §2, before the page and the count.
3. It applies to the row types `feed`, `playlist`, `track`, `publisher` and `person`. Thus
   the search and each list of ADR 0126 item 53 take it. On
   `GET /v1/artist-names` it removes the explicit releases of a name, as the
   other filter fields do.
4. `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` take it with each
   `medium`, also with `medium=all`. This is an exception to ADR 0126 item 54.
5. `GET /v1/tracks` takes this one field of the shared filter.
6. The limit of 10 exclusions does not count it. A search with only this field
   gives `missing_positive_term`, because it is not an exclusion of
   [ADR 0123](0123-a-search-can-hold-only-exclusions.md) §1.
7. `search_filters` and `list_filters` name it. A client sends it only when the
   capabilities name it.
8. The node does not use this filter by default. The client selects it.

### 5. The operator routes

Each route needs the admin token, as the block routes do:

- `POST /v1/explicit-marks` with `feed_guid`, an optional `track_guid` and
  `reason`. A second mark for the same item gives `409` with the existing
  `mark_id`. An item that the node does not hold gives `404`.
- `GET /v1/explicit-marks` gives each row.
- `DELETE /v1/explicit-marks/{mark_id}` removes the mark.

The event log is public, and it holds `reason`. Thus `reason` must not hold
data about the person who sent the report.

### 6. The mark goes to the community nodes as events

1. The new signed events `ExplicitMarked` and `ExplicitUnmarked` carry the
   row. Community nodes apply them.
2. `FeedUpserted` and `TrackUpserted` do not change. They continue to carry
   the value of the feed file.
3. An earlier community node cannot parse a new event type. Thus each community
   node gets the new release before the primary writes the first mark.

## Alternatives Considered

### Write the mark into `feeds.explicit`
The next ingest writes the value of the feed again. A guard in the ingest would
remove the source value, and ADR 0025 does not let the node do that. Rejected.

### Give only the mark as a new field
`explicit` would keep its meaning, but each client must read two fields. A
client that does not know the new field shows the content. Rejected.

### Block each feed with a correct report
The index can hold explicit content. A block removes it for each
listener. Rejected as the only action.

## Questions For The Operator

1. Does the operator accept that `explicit` gives the effective flag?
   Recommendation: yes. A client that reads `explicit` today gets the
   correction with no change.
2. Does the node need the removal of one track? ADR 0053 removes only a full
   feed. Recommendation: not in this record. Block the feed for content that
   must go, and write a new record at the first report that needs less.
3. Does `cover_image_urls` leave out the image of an explicit release?
   Recommendation: yes. The loss is that listeners who show explicit items
   also do not get that image.

## Consequences

- A mark does not touch an image or a page that a different service keeps in
  its cache. The owner of each cache must read the flag.
- 268 tracks whose own value is not explicit become explicit through their
  feed. `declared_explicit` on `TrackResponse` keeps their own value.
- A feed that is not explicit can hold an explicit track. A feed list with
  `not_explicit` keeps that feed, and the client hides the track.
- The parser reads only `yes` and `true` as explicit. A feed with the text
  `explicit` gets no flag. No count of these feeds exists. This is a separate
  check in stophammer-parser.
- `explicit` changes its meaning, and the API gets new fields. The release
  raises MINOR (ADR 0066).

## Verification

Each criterion is mechanical. A test proves each one:

1. A marked feed gets a new ingest with `explicit` false. The feed read gives
   `explicit` true and `declared_explicit` false.
2. A mark on a feed gives `explicit` true on each of its tracks. A mark on a
   track does not change its feed.
3. A marked feed retires and comes back. The mark applies.
4. A marked feed changes its GUID in place. The mark applies to the new GUID.
5. A community node applies the two events and gives the same answers.
6. Each row of §3 item 3 gives its flag. A remote item that the node does not
   hold gives null.
7. `cover_image_urls` does not hold the image of a marked release.
8. A removed mark gives the value of the feed file again.
9. A track with the value false in a feed with the declared value true gives
   `explicit` true and `declared_explicit` false.
10. Each route of §4 gives full pages with `not_explicit=true` and no explicit
    row, and the count agrees. The capabilities name the field.
