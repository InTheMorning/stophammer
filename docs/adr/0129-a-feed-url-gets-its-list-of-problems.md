# ADR 0129: A Feed URL Gets Its List Of Problems

## Status
Accepted on 2026-12-12, on the request of the orchestrator for the operator.
The operator decided on 2026-12-12 that the owner of a feed URL gets a list
of each problem that the node can detect. The links that wait are one kind of
problem. The request lets stophammer select the path, the paging
and the row. The operator did not examine the form.

- Bar: crosses repositories. Studio, Rainbrook and the website read the
  route. Each client ignores a `kind` that it does not know.
- Changed by: [ADR 0138](0138-a-value-that-breaks-the-specification-gets-a-public-warning.md):
  §3 gets the kind `incorrect_date`, `warning` of §5 gets `track_guid`, and
  `source_answer` of §6 gets `error`.
- Uses:
  - [ADR 0088](0088-a-feed-is-found-by-its-url.md) §1, §1a and §2 for the
    feed of a URL.
  - [ADR 0111](0111-the-publisher-links-of-a-feed-and-its-tracks.md) §2 and
    §4 for the `publisher` view.
  - [ADR 0102](0102-a-publisher-view-shows-its-playlists.md) §1 for the
    direction `publisher_to_playlist`.
  - [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §6 and §7 for the
    groups of a path.
  - [ADR 0069](0069-an-album-confirms-each-credit.md) §1a for the publisher
    link of an album.
  - [ADR 0067](0067-a-gone-source-retires-its-feed.md) §2 and
    [ADR 0121](0121-a-source-that-gives-no-feed-retires-its-feed.md) for the
    answers of a source.
  - Archived [ADR 0049](archive/0049-publisher-relationships-are-rss-facts.md)
    §3 and §4 for the resolver and the two sides of a link.
  - ADR 0044 §4 for a `v1` addition.

## Date
2026-12-12

## Context

The node detects problems of a feed in three places, and no read gives them
to the owner of the feed.

- A publisher link has two sides. An album names a publisher feed, and the
  publisher feed lists the album. Each party writes only its own feed. When
  one side exists, the owner of the other feed does not know that a link
  waits. Studio ADR 0330 (musicindex-studio `41eea2e`, Proposed) adds an
  Inbox for these links. The `publisher` view of a feed starts at the links
  that the feed itself writes, so Studio must know the other feed first.
- An ingest gives warnings, for example for a URL that is not a web URL or
  for a move that the node refused. The node keeps the warnings with the
  events of that ingest. Only the crawler that sent the feed sees them.
- The primary counts the answers of a source that gives no feed. The feed
  retires after the count, and the owner sees no sign before that.

On the backup of 2026-12-11, the node held 30,364 feed-level remote items and
no track-level remote item. The largest number of albums that name one feed
was 170. `wavlake.com` was the host of 8,753 feeds. 15 feeds had a counted
answer of their source.

## Decision

### 1. The route is `GET /v1/feed-problems`

| Option | Good points | Bad points |
|---|---|---|
| A. `GET /v1/feed-problems` with `url`, `guid` or `host` (selected) | One route gives each kind of problem. One list has one page rule. An older node gives status 404 | One more route |
| B. `GET /v1/feeds/{guid}/waiting-links` and a route for each other kind | Each row has one shape | A client makes one request for each kind. Each new kind is a new route |
| C. `include=problems` on `GET /v1/feeds/{guid}` | No new route | An include has no cursor. A host has no feed read |

1. It is a `group` route, so each held group has it. A community node serves
   it. It needs no login (§8).
2. A request has one of `url`, `guid` and `host`. A request with none of
   them, or with two of them, gives status 400.
3. `url` names one feed. The node finds it with the forms and the sources of
   ADR 0088 §1, §1a and §2. An incorrect URL gives status 400. A URL that
   names no feed of the group gives status 404, with `superseded_by` when
   ADR 0088 §2 gives it.
4. `guid` names one feed. A feed that is not in the path of the group gives
   status 404.
5. `host` names each feed of the group whose stored host is that value. The
   comparison ignores ASCII case. A host with no feed gives an empty list.
6. `limit` and `cursor` have the rules of the other lists. The default of
   `limit` is 50 and the maximum is 200.
7. The capability name is `feed_problems`. `GET /v1/node/capabilities` also
   gives the kinds of §3 as `feed_problem_kinds`.

### 2. A feed that moved is found by each of its URLs

1. The sources of ADR 0088 §2 include the observed URLs. Thus a request with
   a URL that the feed left finds the feed, and a request with the current
   URL finds the same feed.
2. Each row gives the current `feed_url` of the feed. A client that sent an
   earlier URL sees the move from that value.
3. `host` reads only the stored host of the current URL. A feed that left a
   host is not in the list of that host.

### 3. The row and the kinds

Each row is one problem of one feed. A row is a condition that the owner
examines. It does not prove that the owner must change the feed. A waiting
link is a claim of a different feed, and the owner can refuse it. A music
feed can hold a video on purpose. The node keeps a limited number of live
items, so a dropped live item can be correct.

| Field | Value |
|---|---|
| `kind` | The kind of the problem |
| `feed_guid` | The GUID of the feed that has the problem |
| `feed_url` | The stored URL of that feed, or null when it is not a web URL (ADR 0054 §4) |
| `feed_title` | The title of that feed |
| `seen_at` | The time of the problem, in seconds. Each kind gives its rule |
| `waiting_link` | The object of §4, or null |
| `warning` | The object of §5, or null |
| `source_answer` | The object of §6, or null |

| `kind` | Object | Meaning |
|---|---|---|
| `waiting_link` | `waiting_link` | A different feed wrote one side of a publisher link, and this feed did not write its side |
| `non_web_url` | `warning` | A field of the feed holds a URL that is not a web URL. The node gives no such URL to a client |
| `move_refused` | `warning` | The source asked for a move to a URL that the record left, and the node refused the move (ADR 0083) |
| `live_item_dropped` | `warning` | The node did not keep a live item of the feed (ADR 0064 §4) |
| `video_enclosure` | `warning` | A track has an enclosure with a video type |
| `ingest_warning` | `warning` | A warning that has no kind of its own |
| `source_gone` | `source_answer` | The source URL of the feed gave a gone answer, such as status 404. The feed retires if this continues (ADR 0067) |
| `source_refused` | `source_answer` | The node refused the answer of the source URL. The body is not a feed (ADR 0121), or the feed does not pass an admission rule of the node (ADR 0110 §10). The feed retires if this continues |

`kind` is an open set. A subsequent record can add a value and an object. A
client ignores a row with a `kind` that it does not know.

### 4. A waiting link is a one-sided row of the `publisher` view of another feed

In this section, G is the feed of the row and O is another held feed.

1. The node finds each remote item that resolves to G with the resolver of
   archived ADR 0049 §3: by GUID, then by an observed URL, then by the stored
   URL. It reads the feed-level items and the track-level items.
2. An item of O gives a row when these conditions are true:
   - O is not G, and O is in the path of the group.
   - The `publisher` view of O, or of the track of O, gives a row for the
     item in this group. The same code makes the decision for the view and
     for this route.
   - That view row has `two_way_validated` false. Thus the side of G is
     missing.
3. A link with two sides and different role sets gives no row. The two sides
   exist, so the link does not wait. `role_agreement` of the `publisher` view
   shows that condition.
4. The items of one feed, or of one track, that have the same direction give
   one row. The row uses the item with the lowest position.
5. The node does not fetch a feed for this route. The client reads the hosted
   file of O before it shows a link.

The object `waiting_link`:

| Field | Value |
|---|---|
| `feed_guid` | The GUID of O |
| `feed_url` | The stored URL of O, or null when it is not a web URL |
| `feed_title` | The title of O |
| `feed_medium` | The stored medium of O, or null |
| `track_guid` | The GUID of the item of O that holds the link. Null for a link of the channel |
| `direction` | The direction of the link in the view of O |
| `rel` | The raw `rel` of the item of O, or null |

`direction` tells what G writes to confirm the link:

| `direction` | O wrote | G writes this to confirm |
|---|---|---|
| `music_to_publisher` | A publisher reference to G | A remote item that lists O |
| `publisher_to_music` | A remote item that lists G | A publisher reference to O in `<podcast:publisher>` |
| `publisher_to_playlist` | A remote item that lists G, and G is a `musicL` feed | A publisher reference to O in `<podcast:publisher>` |

`direction` is an open set. A subsequent record can add a value, for example
for a person link after podcast-namespace discussion #800. A client ignores a
row with a value that it does not know.

`seen_at` of a waiting link:

6. For a link of the channel, `seen_at` is the `created_at` of the newest
   `feed_remote_items_replaced` event of O. For a link of an item, it is the
   `created_at` of the newest `track_remote_items_replaced` event of that
   track. The newest event is the one with the highest sequence number. Two
   feeds can hold one track GUID, so the event of a track must name O. An
   event that names no feed is from an earlier release and is accepted.
7. The node writes such an event only when the set of items changes. Thus
   the index holds the link from that time or from an earlier time. The value
   is not the first time that the index saw the link.
8. When the node holds no such event, `seen_at` is the `created_at` of O.

### 5. A warning row comes from the newest ingest that changed the feed

1. An ingest writes its warnings on each event that it writes. An ingest
   that changes nothing writes no event.
2. The node reads the newest content event of the feed. A content event is
   an event that an ingest writes with its warning list. The node reads two
   sets: the content events that have the feed as their subject, and the
   `track_upserted` events that name the feed as the parent of their track.
   The event with the highest sequence number in the two sets gives the
   warnings. Each warning of that event gives one row, except the warnings
   of item 6. `seen_at` is the `created_at` of that event.
3. The node names the event types of the first set. It does not read each
   event that has the GUID of the feed as its subject, for two reasons. An
   ingest writes a URL observation after its content events and with no
   warning list. That event would hide the warnings of the same ingest. The
   subject of a track event is the GUID of the track, and a track of a
   different feed can have the GUID of this feed. The route adds no warning
   to an event, so the event log does not change.
4. Thus a warning stays in the list until an ingest changes the feed again.
   When the owner corrects the feed, that ingest writes an event without the
   warning. An ingest that changes only a track event other than
   `track_upserted` is not read, so the list can keep an old warning until
   the next change of the feed.
5. A refused move has two sources in the code. A redirect to a URL that the
   record left (ADR 0083 §6) puts its warning on the events of that ingest,
   and gives a `move_refused` row. A refused return (ADR 0083 §2) stops the
   ingest before a content event, so only the ingest answer holds its
   warning and this route gives no row for it. A row for that condition
   needs a stored state and is a subsequent step (§9).
6. Two warnings are not problems and give no row: the record of a move
   (`moved from`) and the record of a GUID change (`GUID changed from`).
7. One function gives the kind of a warning text. It is next to the
   functions that write the texts. A warning that it does not know gets the
   kind `ingest_warning`, so no warning is lost.

The object `warning`:

| Field | Value |
|---|---|
| `text` | The warning as the node stored it. It is English text for a log, not for a screen. A refused target that is not a web URL shows as `[not a web URL]` (ADR 0054 §4) |
| `field` | For `non_web_url`: the name of the field, for example `enclosure_url`. Otherwise null |
| `target_url` | For `move_refused`: the URL of the refused move, or null when it is not a web URL. Otherwise null |
| `live_item_guid` | For `live_item_dropped`: the GUID of the live item. Otherwise null |
| `reason` | For `live_item_dropped`: `unknown_status`, `duplicate_guid`, `no_relay_or_window`, `too_many_active` or `too_many_ended`. An open set. Otherwise null |

### 6. A source answer row comes from the count of the primary

1. The row reads `source_gone_answers` (ADR 0067 §2). The stored kind `gone`
   gives `source_gone`, and the stored kind `refused` gives
   `source_refused`.
2. `seen_at` is the time of the first counted answer. `status` is `0` for
   `source_refused`, also when the table keeps the status of an earlier
   `gone` answer.
3. The table is local to the primary. A community node gives no such row.

The object `source_answer`:

| Field | Value |
|---|---|
| `source_url` | The URL that gave the answer, or null when it is not a web URL |
| `status` | The last HTTP status. `0` for `source_refused` |
| `last_seen_at` | The time of the last counted answer, in seconds |

### 7. The sequence and the cursor

1. The feeds follow their `feed_guid`, in ascending byte sequence. Thus the
   rows of one feed are together.
2. In one feed, the row with the newest `seen_at` comes first. Rows with
   equal times follow `kind` and then a key of the row, in ascending byte
   sequence. The key holds the fields that make the row different from each
   other row of its kind.
3. The cursor names the last row. For `host`, the node reads the feeds after
   the feed of the cursor until the page is full.
4. One request with `host` examines a maximum of 500 feeds. When it stops at
   that limit, the page has `has_more` true and a cursor that names the next
   feed. Such a page can have fewer rows than `limit`, and it can be empty.
   A client reads pages until `has_more` is false. The limit keeps the time
   of one request small on a host with many feeds.

### 8. The route makes public data easier to collect

A waiting link comes from a public feed. Before this route, a party that
wanted each feed that names G had to read all feeds. With this route, it
makes one request. A warning and a source answer tell what the node saw in a
public feed or at a public URL. The route gives no data that the feeds and
their URLs do not show. The decision accepts this effect, and the route needs
no login.

### 9. Subsequent steps

1. Fetch failures and parse errors of a feed that the node does not hold are
   only in the skip database of the crawler
   (`stophammer-crawler/src/feed_skip.rs`). In a subsequent step, the crawler
   gives them to the node, and they become new kinds. A URL with such a
   failure names no feed today, so `url` gives status 404 for it.
2. The list is not complete. The node holds these conditions and gives no
   row for them. Each can become a kind through a subsequent record:
   - The open copies of a feed and a copy list that is full (ADR 0058).
   - A blocked feed (ADR 0053) and a retired feed with a hold (ADR 0079). A
     URL of such a feed gives status 404 today.
   - A link that has two sides with different role sets (§4 item 3).
   - A remote item of the feed that resolves to no held feed.
   - A URL that is not a web URL in a field that the ingest check of
     `src/api.rs` does not examine, such as a podroll URL.
3. A warning names a field or the first track, not each item that has the
   condition. A row for each item needs a stored check and is a subsequent
   step.
4. A refused return (§5 item 5) can become a row when the node stores that
   state.
5. Person links wait for podcast-namespace discussion #800.

## Alternatives Considered

### The first time that the index saw a link

The node could read each remote items event of O and find the oldest event of
the unbroken sequence that holds the link. That read parses each event
payload for each row. It stays an open point until a client needs the exact
time.

### A stored table of problems

A table would need a write when a target feed arrives, retires or gets a new
URL, and at each ingest. ADR 0110 §7.6 computes the group of an item at each
read for the same reason. A table is the correct place for the failures of
§9 item 1, which no read can compute. Rejected for the kinds of this record.

### A scan of the stored fields for each URL that is not a web URL

The scan would give the current condition with no event. It needs a read of
each table that holds a URL. The warnings give the same result after each
change of the feed. Rejected for this step.

## Consequences

- A feed that 170 albums name gives 170 candidate items. The read resolves
  each remote item of G one time, and then each candidate one time.
- A request with `host` computes the problems of each feed of the host until
  the page is full or the request is at its feed limit (§7 item 4). On a
  backup of 2026-12-11, `wavlake.com` has 8,753 feeds and 74 rows. A release
  build gave them in 18 pages. The slowest page took 238 ms, and all pages
  together took 3.7 seconds. Without the feed limit, one request took 2.5 to
  4 seconds.
- Migration 0081 adds two indexes. The index of `track_remote_items_raw` on
  `remote_feed_url` lets the URL step of §4 item 1 read only the matching
  rows. The index of `feeds` on `feed_host` and `feed_guid` gives the feeds
  of a host in the sequence of §7.
- A warning row can be old (§5 item 4).

## Guards

`tests/adr0129_feed_problems_tests.rs` examines the criteria of
`docs/tasks/adr-0129-task-002.md` and each defect that the reviews found.
It does not examine each rule of this record. One
test compares the waiting links with the one-sided rows of the `publisher`
views of the other feeds, so the two reads cannot disagree. One test gives
each warning that the node writes to the function of §5 item 7.
