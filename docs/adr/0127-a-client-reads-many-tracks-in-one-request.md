# ADR 0127: A Client Reads Many Tracks In One Request

## Status
Accepted on 2026-12-10, on the request of the orchestrator for the operator
(musicindex-research `ff86b3f`,
`research_notes/performance/read-speed-brief.md`, part 2). The brief lets
stophammer select the path, the method, the form and the limit. The operator
did not examine these choices.

- Bar: crosses repositories. musicindex-lib sends the request, and its
  clients use it only when the node gives the capability name of §5.
- Uses: [ADR 0106](0106-a-feed-changes-its-guid-in-place.md) §3 for
  `superseded_by`. [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md)
  §6 for the groups of a path. ADR 0044 §4 for a `v1` addition.

## Date
2026-12-10

## Context

A playlist page reads each item with
`GET /v1/feeds/{guid}/tracks/{track_guid}`, one after the other. The sample
playlist of the brief has 2,086 items. The page took 35 s, and the rate limit
answered some calls with status 429. No route reads a list of tracks.

A track GUID is the raw item GUID of the feed. It is frequently a URL, and it
can contain each character, also a comma. Its length has no limit.

## Decision

### 1. The route is `POST /v1/track-batch`

| Option | Good points | Bad points |
|---|---|---|
| A. `POST /v1/track-batch` with a JSON body (selected) | Each GUID goes in the body with no escape rule. No limit of the URL length applies | A browser sends a preflight request. A shared cache does not keep the answer |
| B. `GET` with the pairs in the query | A cache can keep the answer | 100 pairs with URL GUIDs can be longer than the URL limit of a proxy |
| C. `POST /v1/tracks/batch` | The path is near `GET /v1/tracks/{guid}` | The path hides a track with the GUID `batch` from that route |
| D. `POST /v1/tracks` | No new path | A `POST` to a collection usually makes a resource |

The route only reads. It needs no token, and a community node serves it. It is
a `group` route, so each held group has it, for example
`POST /podcast/v1/track-batch`.

### 2. The request gives a list of pairs

The body is one JSON object:

```json
{
  "tracks": [
    { "feed_guid": "feed-guid-1", "track_guid": "track-guid-1" },
    { "feed_guid": "feed-guid-2", "track_guid": "track-guid-2" }
  ]
}
```

1. The list has a limit of 100 pairs. A longer list gives status 400 and no
   results.
2. An empty list gives status 200 and an empty `data`.
3. The query parameter `include` takes the names of the single route and has
   the same effect on each track.
4. The body limit is the default limit of the node, 2 MiB. A larger body
   gives status 400 and no results. The client then sends fewer pairs.

### 3. The answer has one result for each pair, in the request order

`data` is a list. Entry `n` is the result of pair `n`. A pair that occurs two
times gives two results. Each result has these fields:

- `feed_guid` and `track_guid`: the pair of the request.
- `track`: the same object as `data` of the single route with the same
  `include`, or null when the single route gives status 404.
- `superseded_by`: the new feed GUID when the single route gives status 404
  with `superseded_by` (ADR 0106 §3). In each other result it is null. The
  node does not give the track of the new feed.

A pair with no track is not an error of the request. The status stays 200.
`pagination` gives `has_more: false` and a null `cursor`.

### 4. One function reads the track for the two routes

The single route and the batch route call the same function for a pair. Thus
the group of the path, the hidden tracks of the group `podcast` and the link of
ADR 0106 §3 have one rule.

### 5. The capability name is `track_batch`

`GET /v1/node/capabilities` lists `track_batch` in `capabilities`. A client
that does not find the name uses the single route.

## Consequences

- One request counts as one request for the rate limit, and it can read 100
  tracks. The limit of 100 pairs is the only limit on that work.
- One batch holds one reader connection for its full time.

## Guards

`tests/adr0127_track_batch_tests.rs` examines each rule of §2 to §5.
`tests/adr0110_read_paths_tests.rs` examines the class and the group paths of
the route.
