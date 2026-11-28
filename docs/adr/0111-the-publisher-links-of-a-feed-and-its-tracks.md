# ADR 0111: The Publisher Links Of A Feed And Its Tracks

## Status
Accepted on 2026-11-28. The operator accepted ADR 0110 through the
orchestrator session on 2026-11-28, and this record closes its open point 2.
This record makes no new decision. It restates each live rule of ADR 0038,
with each change from a subsequent ADR, and it names the owner of each change.

- Supersedes: [ADR 0038](archive/0038-item-level-publisher-remote-items.md),
  Publisher-Feed Handling: Item-Level `remoteItem` Extraction and Non-Music
  Listing Filter.
- Uses:
  - [ADR 0100](0100-the-search.md) items 7 to 9 for the search rows of a
    publisher feed and of a `musicL` feed.
  - [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §6 and §7 for the
    read path of each medium group and for a publisher feed as a container.
  - Archived [ADR 0049](archive/0049-publisher-relationships-are-rss-facts.md)
    for the publisher text of a Wavlake feed.

## Date
2026-11-28

## Context

ADR 0038 had three "Changed by" lines (ADR 0049, ADR 0071 §5 and ADR 0094)
and one revision in place. ADR 0110 §7.4 changes the source of the group of a remote
item. The global `CLAUDE.md` §Consolidate A Changed Decision requires one
current record before a fourth change. ADR 0110 open point 2 asked for this
record.

ADR 0100 items 7 to 9 restate the search rules of ADR 0038, ADR 0071
§5 and ADR 0094. This record does not restate them again.

## Decision

### 1. A track keeps its remote items

1. The parser reads each `podcast:remoteItem` that is a direct child of an
   `<item>`. It gives these items in `IngestTrackData.remote_items`. A
   `remoteItem` inside a `podcast:valueTimeSplit` stays only in the value
   time split.
2. `IngestTrackData.remote_items` has a serde default, so an older crawler
   that does not send the field stays correct.
3. The node keeps the items in `track_remote_items_raw`, with the position,
   the `medium` attribute, the remote feed GUID and the remote feed URL of
   each item.
4. Ingest replaces the full set of a track. The signed event is
   `track_remote_items_replaced`, and its `subject_guid` is the track GUID.

### 2. A track read gives its publisher view

1. `GET /v1/tracks/{guid}` takes `include=remote_items` and
   `include=publisher`.
2. The `publisher` view of a track has the shape of the `publisher` view of a
   feed. The node computes it from the remote items of that track.
3. An item-level publisher link adds to the feed-level link. It does not
   replace the feed-level link.

### 3. Remote items do not change the publisher text

1. `tracks.publisher` gets its text from the publisher text of its feed.
2. Ingest and the read views do not change a stored publisher text from a
   remote item of a track. A subsequent record that lets an item change
   the publisher text must give that change.
3. Archived ADR 0049 owns the publisher text of a Wavlake feed.

### 4. The publisher view of a feed

1. The `publisher` view of `GET /v1/feeds/{guid}` reads
   `feed_remote_items_raw`. It gives the direction of each link and the flags
   `reciprocal_declared` and `two_way_validated`.
2. A remote item with the attribute `publisher` names a publisher feed. This
   gives the `music_to_publisher` direction.
3. ADR 0110 §7.1 and §7.4 own the group of each other remote item. The group
   comes from the target feed, not from the `medium` attribute. ADR 0110
   §7.10 owns the back-link check.

### 5. A list gives the default medium of its path

1. With no `medium` parameter, `GET /v1/feeds/recent` gives only the feeds of
   the default medium. On `/v1` that medium is `music`. The route keeps the
   `medium` parameter. A container feed comes in the list only on an explicit
   request of the client.
2. `GET /v1/publishers` and `GET /v1/publishers/{publisher}` count and list
   only `music` feeds. The aggregate counts agree with the detail list.
3. ADR 0110 §6.4 owns the default medium of each other group path.
4. ADR 0100 items 7 to 9 own the search rows.
5. ADR 0110 §6.2 and §7.8 own the feeds that `GET /v1/feeds/{guid}` gives.
   That route gives `raw_medium` as the feed states it.

## Consequences

- `tests/adr0038_tests.rs` examines the track remote items, the
  `include=remote_items` and `include=publisher` reads, and the music filter
  of the lists. The test keeps its file name.
- The code of ADR 0038 is in a release. This record changes no code.
- ADR 0110 changes §4.3 and §5 in the code of its tasks. This record gives
  the rules after that change.

## Out of scope

- A change of `tracks.publisher` from item-level declarations.
- A list route for publisher and `musicL` container feeds.
- An identity graph for artists and publishers.
- An operator edit of item-level remote items.
