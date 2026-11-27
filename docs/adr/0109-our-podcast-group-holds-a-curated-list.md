# ADR 0109: Our Podcast Group Holds A Curated List

## Status
Proposed on 2026-11-27. No code is written. The operator accepts or changes
this record before a task starts. It uses
[ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md), which is also
Proposed. The two records are accepted together.

On 2026-11-27 the operator decided two points, through the orchestrator
session. The research note
`musicindex-research/research_notes/aggregation/podcastindex-query-practices.md`
records them in its section "Operator choices" (commit `9590529`):

- The suite searches podcasts only in a curated stophammer instance. The suite
  does not query Podcast Index (PI) or its dump for podcast search.
- A podcast on the curated list has a value block or a `podcast:funding` tag.

The same note records the operator answers to the first version of this
record (commit `041aaca`):

- The list is an OPML file that a third party keeps (section 2).
- A `podcast:funding` tag on one item also qualifies a podcast (section 3.1).
- The podcast query endpoint copies some routes of the PI API.

The same note records the answers to the second version (commit `16528e5`):

- The scope is audio only. A video version of an episode comes through
  `podcast:alternateEnclosure` (section 4.6).
- The operator confirmed the PI routes and the added item fields of
  section 4.
- The node gives no PI feed `id`. Clients use the feed GUID.

On 2026-11-27 the operator changed the design in the session of stophammer.
stophammer is one general program (ADR 0110). Our running node holds the
groups `music` and `podcast`. This record gives our configuration of the
group `podcast`, its verifier, its list mode and its PI routes. It replaces
the separate podcast node of the earlier versions. The operator also chose
that a feed with no `podcast:medium` is refused (ADR 0110 §1.3).

The orchestrator examined this version for gaps (musicindex-research commit
`10fa897`). This version corrects G8 (the admission route) and G10 (Docker
Compose in place of systemd).

- Bar: crosses repositories (node, crawler and the suite podcast search). An
  agent can make the opposite choice by mistake: accept each podcast, or use
  `v4v_payment` for podcasts.
- Uses:
  - [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) for the groups,
    the admission list and the chain of each group.
  - [ADR 0082](0082-a-funding-link-is-a-source-link.md) for the funding link.
  - [ADR 0088](0088-a-feed-is-found-by-its-url.md) for the URL lookup.
  - [ADR 0098](0098-a-value-block-keeps-its-type-and-method.md) for the value
    block type.

## Date
2026-11-27

## Context

The crawler already crawls a fixed list. The mode `crawl` reads URLs from a
file, from arguments, from the environment or from stdin
(`stophammer-crawler/src/main.rs:239`). The unit
`packaging/systemd/stophammer-crawl.service` starts it with `FEED_URLS`, and
`stophammer-crawl.timer` starts it each hour. The crawler follows the remote
items of a feed only when the feed is `music`, `publisher` or `musicL`
(`stophammer-crawler/src/follow.rs:157`). It follows an
`itunes:new-feed-url` for each medium (`stophammer-crawler/src/follow.rs:202`).

The verifier `v4v_payment` (archived ADR 0048) requires that each item
resolves to a valid `podcast:value` route. It does not accept a
`podcast:funding` tag. The parser gives each `podcast:funding` of the channel
as an `IngestFeedData.links` entry with `link_type = "funding"`. It gives each
`podcast:funding` of an item as an `IngestTrackData.links` entry of the same
type (ADR 0082). A funding tag with no URL gives no entry.

A podcast episode that plays songs often has `podcast:valueTimeSplit` rows
with a `remoteItem` to a music track. The table `value_time_splits` keeps that
link today.

The list file is "Small Group Scoop Shows". GitHub Pages serves it at
`https://chadfarrow.github.io/chadf-musicl-playlists/small-group-scoop-shows.opml`.
On 2026-11-27 this session read the file and the 19 feeds that it lists:

| Result | Feeds |
|---|---|
| No `podcast:guid`, no value block and no funding tag | 2 |
| `podcast:medium` is `video` | 1 |
| No `podcast:medium`, with a `podcast:guid` | 4 |
| `podcast`, with a channel value block | 11 |
| `podcast`, with a value block only on items and live items | 1 |

A feed with no `podcast:guid` is invalid (ADR 0074). `video` is in no group
(ADR 0110 §1.2), and a feed with no medium is in no group (ADR 0110 §1.3), so
the node refuses these feeds. Thus 12 feeds pass. The four feeds with no
medium are Accidentally Interesting, Bowl After Bowl, Millennial Media
Offensive and Rare Encounter. They pass when their publishers add
`podcast:medium` `podcast`. The counts of the medium are from a second read on
2026-11-27.

12 of the 19 feeds have a `podcast:valueTimeSplit` in one or more
items.

PI identifies a feed with an integer `id`. The table `feeds` has no integer
key: `feed_guid` is its primary key (`src/schema.sql:16`). The node keeps no
PI content (ADR 0081).

## Decision

### 1. Our node holds the curated podcasts

1. Our primary has `NODE_MEDIUMS=music,podcast` and
   `MEDIUM_ADMISSION_PODCAST=list` (ADR 0110 §2, §3). `music` stays the
   default group, so each `/v1` answer of today stays the same.
2. The group `podcast` is audio only. ADR 0110 §1 puts `video` in no group.
   A feed with no `podcast:medium` is refused (ADR 0110 §1.3).
3. The PI routes of section 4 are on the host of our node. No second host is
   necessary.

### 2. The crawler reads the curated list

1. The crawler gets a list mode: `--list-url URL --list-group podcast`. At
   the start of each pass, the crawler fetches the list. The list is an OPML
   file. Each `outline` with an `xmlUrl` gives one URL. The operator sets the
   URL of "Small Group Scoop Shows" (Context) in the environment file of the
   list service (item 6).
2. The crawler sends the URL set with `PUT /ingest/admission/podcast` (ADR 0110
   §3.5). Then it crawls each URL of the set. The node keeps the list. The
   crawler keeps no list state.
3. A list read that fails, that does not parse, or that gives no URL stops the
   pass with an error. The crawler then sends no set, and the node keeps the
   stored list. Thus a deleted or broken file does not look like a list where
   each feed left.
4. The crawler writes the added and the removed URLs of the node answer to the
   log and to the file of `--list-changes-output`. The operator decides
   whether to block a feed that left (ADR 0053 §2).
5. The follow walk does not change. It follows no remote item of a podcast
   feed. It follows the `itunes:new-feed-url` of a podcast feed, and the URL
   lookup of ADR 0088 keeps the moved feed admitted (ADR 0110 §3.3).
6. The node and the crawlers operate in Docker Compose
   (`docker-compose.yml`). Today the crawler services have no schedule. The
   list mode gets the flag `--every SECONDS`: after a pass, the crawler waits
   that time and starts the next pass. A new Compose service
   `crawler-list-podcast` runs the list mode with `--every 3600` and
   `restart: unless-stopped`, as the service `gossip` runs. Its environment
   file is `packaging/env/crawler-list-podcast.compose.env`, with an
   `.example` file beside the other crawler files.
7. The node gets a new episode at the first pass that ends after the
   publication, when the fetch of the feed succeeds. A podping filter for
   listed feeds is out of scope.

### 3. The verifier `podcast_support`

1. `podcast_support` accepts a feed when one of these conditions is true:
   - The channel has a valid `podcast:value` block.
   - An item has a valid `podcast:value` block.
   - The channel has a `podcast:funding` tag. The tag is an entry of
     `IngestFeedData.links` with `link_type = "funding"`.
   - An item has a `podcast:funding` tag. The tag is an entry of
     `IngestTrackData.links` with `link_type = "funding"`.

   A valid block has the meaning of `v4v_payment`: a minimum of one recipient
   with an address and a positive split. `podcast_support` calls the route
   check of `v4v_payment` (`validate_routes`,
   `src/verifiers/v4v_payment.rs:102`). The function becomes `pub(crate)`. The
   new verifier does not copy it.
2. `v4v_payment` does not apply to the group `podcast`. It requires a route for
   each item, and the operator rule asks for one value block or one funding
   tag.
3. The default of `VERIFIER_CHAIN_PODCAST` (ADR 0110 §4.3) is
   `content_hash,feed_guid,podcast_support,enclosure_type`. The group selection
   of ADR 0110 §4.1 does the medium check, so the chain needs no medium
   verifier.

### 4. The node copies four PI routes

The operator confirmed the route set and the added item fields on
2026-11-27.

1. A node that holds the group `podcast` serves four routes under
   `/api/1.0/`, with the parameter names and the response shapes of the PI
   documentation
   (`https://podcastindex-org.github.io/docs-api/pi_api.json`). The routes
   read only the group `podcast`:

   | Route | Parameters | Source in the node |
   |---|---|---|
   | `GET /api/1.0/search/byterm` | `q`, `max`, `val`, `clean`, `fulltext` | the `podcast` rows of the search index |
   | `GET /api/1.0/podcasts/byfeedurl` | `url` | the URL lookup of ADR 0088 |
   | `GET /api/1.0/podcasts/byguid` | `guid` | the `feeds` row of the GUID |
   | `GET /api/1.0/episodes/bypodcastguid` | `guid`, `since`, `max`, `fulltext` | the `tracks` rows of the feed, newest first |

2. The node does not copy `episodes/byfeedid`. It takes the integer PI `id`,
   and the node has no such value (Context). `episodes/bypodcastguid` is the
   PI route for the same answer by GUID.
3. The routes need no authentication. The node ignores the PI headers
   `X-Auth-Key`, `X-Auth-Date` and `Authorization`. A PI client that uses only
   the routes, the parameters and the fields of this section needs only a new
   base URL. The node accepts and ignores `aponly`, `similar` and `pretty`.
4. The node omits each PI field that it does not hold. Examples are `id`,
   `feedId`, `itunesId`, `categories`, `value.model.suggested`, the
   `query.id` of `podcasts/byguid` and the crawl times. A client identifies a
   feed by `podcastGuid`.
5. The main field sources:

   | PI field | Node value |
   |---|---|
   | `podcastGuid` | `feeds.feed_guid` |
   | `url` | `feeds.feed_url` |
   | `medium` | the stored `raw_medium` |
   | `value` | the first Lightning `podcast:value` block, in the PI shape `model` and `destinations` (ADR 0098) |
   | `funding` | the first channel funding link: `url`, and `label` as `message` |
   | `guid` of an item | `tracks.track_guid` |
   | `enclosureUrl`, `enclosureType`, `enclosureLength` | the primary enclosure |
   | `transcriptUrl` | the first transcript of the item |

6. Each item also gives three fields that PI does not document. A PI client
   ignores them.
   - `valueTimeSplits` gives each `value_time_splits` row of the item, with
     `remoteFeedGuid` and `remoteItemGuid`. This field carries the link from
     an episode to its songs.
   - `funding` gives the first funding link of the item, in the shape of the
     feed field. Thus a podcast that qualifies through an item funding tag
     (section 3.1) shows that tag.
   - `alternateEnclosures` gives each `source_item_enclosures` row of the
     item with `is_primary` false, in its stored sequence: `url`, `type`,
     `length`, `rel` and `title`. A video version of an audio episode comes
     through this field.

     The node keeps these rows today. The parser reads each
     `podcast:alternateEnclosure` (`stophammer-parser/src/engine.rs:1330`).
     The node stores it with the source `podcast_alternate_enclosure`
     (`src/api.rs:1435`). `GET /v1/tracks/{guid}?include=source_enclosures`
     already gives the rows. The field needs no parser change and no refill
     pass.
7. Each route keeps the envelope of its PI route. `status` is the text
   `true`. `search/byterm` gives `feeds`, `count` and `query` as text. The two
   `podcasts` routes give `feed` and `query` as an object.
   `episodes/bypodcastguid` gives `items`, `count` and `query` as an object.
8. `max` of `search/byterm` is limited to `SEARCH_LIMIT_MAX`
   (`src/query.rs:162`). `max` of `episodes/bypodcastguid` is limited to
   1000, the PI maximum, so a client can read each episode of a listed feed.
   The largest feed of the list has 469 items on 2026-11-27.
9. The PI documentation gives no example of a feed that is not found. This
   record defines it: status 200, `status` `true`, an empty `feed` or an
   empty `items`, and `count` 0. A GUID or a URL of a feed of the group
   `music` gives the same answer. A bad parameter gives status 400, `status`
   `false` and a `description`.
10. `val` selects the feeds with a value block of that type (ADR 0098).
    `val=any` selects each feed with a value block. A feed that qualifies only
    through a funding tag has no value block, so `val` omits it. `clean`
    omits each explicit feed. Without `fulltext`, the node cuts each text
    field to 100 words, as PI does.
11. A node that does not hold the group `podcast` gives 404 for these routes.
    The routes are a second contract of stophammer, adjacent to the
    MusicIndex API (ADR 0045). This record owns them.

### 5. Out of scope

- A PI client in stophammer or in musicindex-lib for podcast search.
- A podping filter for listed feeds.
- A `/v1` route with the name `episode`. The PI routes of section 4 give
  episodes to podcast clients.
- PI routes other than the four of section 4.

### 6. Open points

1. **The attributes of an alternate enclosure.** The node keeps the URL, the
   type, the length, `rel` and `title`. It keeps only the first `http` or
   `https` `podcast:source` as the URL. It does not keep the attributes
   `default`, `bitrate`, `height`, `lang` and `codecs`, or the other sources.

   The type is sufficient to find a video version. To give `height` or
   `bitrate`, the node needs new columns, a parser field, a migration and a
   refill pass (ADR 0077). Recommendation: no change now. A client request
   for one of these attributes is the trigger for a separate record.

## Alternatives Considered

### A separate podcast node

The earlier versions of this record made a node with the scope `podcast`.
The operator wants one general program and one node for our music and our
podcasts (ADR 0110).

### A podroll as the list

A `podcast:podroll` entry names a feed by its `feedGuid`, and its `feedUrl`
is optional. The node has no GUID resolver for podcasts, and the operator
chose no PI query. The operator chose OPML.

### The list state in the crawler

The earlier version kept the URL set in the fetch cache database of the
crawler. The node must know the list to refuse a podcast that another crawler
mode submits. Thus the node keeps the list, and the crawler keeps none.

### PI routes in place of the `/v1` routes

The crawler `refresh` mode and the tools read the `/v1` routes. They stay.

### The verifier `v4v_payment` for podcasts

It refuses a podcast with a funding tag and no value block, and a podcast with
a value block on some episodes only. The operator rule accepts both.

## Consequences

- **Our node keeps its music behavior.** `music` stays the default group.
- **The version.** A new verifier, the PI routes and the new crawler flags
  raise MINOR (ADR 0066 §4), in the same release as ADR 0110.
- **The contract guard.** A new fixture keeps the field names of the four PI
  routes.
- **No refill pass (ADR 0077).** This record keeps no new value from a feed
  body.
- **The suite.** The podcast search of the suite calls the PI routes of our
  node. The orchestrator owns that change and selects the client.
- **Operator work.** `packaging/env/primary.compose.env` gets the variables of
  section 1.1. The operator starts the service `crawler-list-podcast`
  (section 2.6).
- **Four listed feeds are refused today.** They have no `podcast:medium`. The
  list change report does not show them, because they stay on the list. The
  log of each refused ingest names the reason.
- **The list.** A change of the third-party file changes the feeds of the
  node at the next pass. The list change report is the only signal.

## Verification

Mechanical. Each criterion is a test:

- `podcast_support` accepts four feeds. Each feed has only one of these: a
  channel value block, an item value block, a channel funding link or an item
  funding link. It refuses a feed with none of them, and a feed whose only
  value block has no valid recipient.
- With `NODE_MEDIUMS=music,podcast` and no `VERIFIER_CHAIN_PODCAST`, a podcast
  feed runs the chain of section 3.3.
- Ingest a podcast with a split to a music track. The node stores the
  `value_time_splits` row and writes `podcast` and `episode` search rows. The
  episode gives no row with `include=publisher`.
- The crawler parses an OPML list into its URLs and sends them with
  `PUT /ingest/admission/podcast`. It writes the added and the removed URLs of
  the answer. A list read that fails or gives no URL stops the pass and sends
  no set.
- Each of the four PI routes gives the PI field names of the fixture.
  `podcasts/byguid` and `podcasts/byfeedurl` give the same feed. A request
  with PI auth headers gets the same answer. The GUID of a music feed gives
  `count` 0. On a node with no group `podcast`, each route gives 404.
- `episodes/bypodcastguid` gives three added item fields: `valueTimeSplits`
  for a split, `funding` for a funding link and `alternateEnclosures` for an
  alternate enclosure.
- `episodes/bypodcastguid` with `max=1000` gives each item of a feed with
  more than 100 items. An unknown GUID gives `count` 0.
- `search/byterm` with `val=lightning` omits a feed that has only a funding
  link.

Visual: none in stophammer. The podcast search screen of a suite app is a
visual check of that app.
