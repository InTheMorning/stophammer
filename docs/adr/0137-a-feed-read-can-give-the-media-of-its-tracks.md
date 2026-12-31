# ADR 0137: A Feed Read Can Give The Media Of Its Tracks

## Status
Proposed on 2026-12-31, for finding 4 of
[the request measurements](../reviews/index-request-measurements.md). The
orchestrator asked for this record on that date. No code exists.

- Bar: crosses repositories. musicindex-lib sends the request, and Rainbrook
  plays the first track from the answer.
- Uses: [ADR 0127](0127-a-client-reads-many-tracks-in-one-request.md) for the
  tracks after the limit. ADR 0044 §4 for a `v1` addition.

## Date
2026-12-31

## Context

A phone app opens a release with `GET /v1/feeds/{guid}?include=tracks,...`.
The rows of `tracks` give no enclosure URL, no enclosure type, no source
enclosures and no track artist. Thus the app cannot play the first track from
this answer. It sends `POST /v1/track-batch` for the tracks and waits for a
second answer.

These values come from the backup of 2026-12-30. The times are medians on a
test computer with no network delay:

| Release | Two or more requests today | One request with the media |
|---|---|---|
| 1 track | 1.1 ms | 0.86 ms |
| 6 tracks | 1.5 ms | 0.89 ms |
| 491 tracks | 45.8 ms, 1,016,168 bytes | 3.9 ms, 545,631 bytes |

The server time is small. The gain is one network round trip before the first
play. No test on a phone measured this gain.

The media made the first answer of the release with 491 tracks larger, from
215,013 to 545,631 bytes. That is about 673 bytes for each track. The app shows
the header of the page only after the full answer, so the header can come
later.

The test gave media for all tracks. It did not test a limit.

Of 8,598 music releases with tracks, 6 have more than 50 tracks and 2 have more
than 100. Of 38 podcast feeds with shown episodes, 3 have more than 100.

## Decision

### 1. The include name is `track_media`

`GET /v1/feeds/{guid}` accepts `track_media` in `include`. The name has an
effect only together with `tracks`. Without `track_media`, the answer does not
change.

| Option | Good points | Bad points |
|---|---|---|
| A. An optional include (selected) | A client that needs no media gets no larger answer | Two more words in the request |
| B. The fields on each `tracks` row at all times | No new name | Each client gets the larger answer |
| C. A new route for a release page | The answer can have a form for the page | A second form of the same feed, with its own rules |

### 2. A row with media has four more fields

The fields are `track_artist`, `enclosure_url`, `enclosure_type` and
`source_enclosures`. Each one has the same value as in
`GET /v1/feeds/{guid}/tracks/{track_guid}?include=source_enclosures`. A value
that is not known is null, and `source_enclosures` can be an empty list.

Each row keeps the effective `explicit` flag of ADR 0135 §3, with media and
without media. The four fields are sufficient to select and play a track. A
client that also needs the contributors, links, value blocks or time splits of
a track continues to read them with the track route.

### 3. The first 100 rows have media

The node gives the four fields on the first 100 rows of `tracks`, in the order
of the answer. A subsequent row does not have the fields. All rows stay in the
answer.

A client gets the media of a row in this sequence:

1. It uses the fields of the row when `source_enclosures` is there.
2. If not, it sends `POST /v1/track-batch` with `include=source_enclosures`,
   when the node gives the capability `track_batch` (ADR 0127 §5).
3. If the node does not give the capability or refuses the batch, the client
   reads the track route of the group.

The limit is the same as the limit of one batch (ADR 0127 §2). At the measured
mean of 673 bytes, 100 rows add about 67 KB. This is an estimate and not a byte
limit, because a track can have many enclosures.

| Option | Good points | Bad points |
|---|---|---|
| A. Media on the first 100 rows (selected) | The first tracks of each release have media. The count of rows with media has a limit | A client must accept an answer with two types of rows |
| B. No media when a feed has more than 100 tracks | All rows have one form | A large release gets no gain |
| C. Media on all rows | The client sends no batch | The answer has no size limit, and the header of a large release comes later |

### 4. One read gives the media

The node reads the enclosures of the rows with one SQL statement, not with one
for each track. The rows keep their order. The podcast group keeps its rule for
hidden episodes.

The URL rules of the track route apply. An `enclosure_url` that is not a web
URL becomes null. A nested source that is not a web URL is not in `sources`,
and the other sources keep their order.

### 5. The capabilities name the include

`GET /v1/node/capabilities` gives `track_media` in the include list of the feed
route, from the same list that the route reads (`FEED_INCLUDES`). A client that
does not find the name uses the batch route.

## Consequences

- A release needs one request before the first play, when one of its first 100
  rows can play. If those rows are all explicit or have no usable source, the
  client needs a batch.
- The include does not help a playlist, because the tracks of a playlist are in
  other feeds. The client continues to use the batch route.
- The answer of a release with 100 or more tracks is about 67 KB larger (estimate).

## Open Points

1. **The larger first answer.** No test shows the time to the header on a
   mobile network. Test the limit of 100 rows on a phone with a release of 100
   or more tracks. A smaller limit is a change of §3.
2. The lib session examines §3 for the client before the acceptance.

## Guards

Tests to write with the code:

- The four fields are equal to the fields of the single track route, also for a
  track with more than one source enclosure.
- A feed with 101 tracks gives media on 100 rows and no media on the last row.
- An explicit feed and an explicit track give `explicit: true` on rows with
  media and on rows without media.
- The answer without `track_media` does not change.
- The count of SQL statements does not increase with the count of tracks.
- The capabilities name `track_media`.
