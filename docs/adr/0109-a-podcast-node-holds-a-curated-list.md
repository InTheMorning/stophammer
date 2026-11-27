# ADR 0109: A Podcast Node Holds A Curated List

## Status
Proposed on 2026-11-27. No code is written. The operator accepts or changes
this record before a task starts.

On 2026-11-27 the operator decided two points, through the orchestrator
session. The research note
`musicindex-research/research_notes/aggregation/podcastindex-query-practices.md`
records them in its section "Operator choices" (commit `9590529`):

- The suite searches podcasts only in a curated stophammer instance. The suite
  does not query Podcast Index (PI) or its dump for podcast search.
- A podcast on the curated list has a value block or a `podcast:funding` tag.

This record gives the stophammer design for that instance. Section 9 gives
the open points.

- Bar: crosses repositories, and is difficult to change later. The scope
  changes the signed event log of a node, the MusicIndex API (ADR 0045) and
  the crawler. Without this record, an agent can put a second
  item table adjacent to `tracks`. An agent can also let one node hold music
  and podcasts.
- Uses: [ADR 0005](0005-pluggable-verifier-chain.md) and
  [ADR 0015](0015-verifier-plugin-architecture.md) for the verifier chain.
  [ADR 0045](0045-governance-model-and-contract-ownership.md) for the
  contract. [ADR 0066](0066-a-version-number-tells-what-to-upgrade.md) for the
  version. [ADR 0075](0075-the-primary-is-the-only-peer-bootstrap.md) for
  community nodes. [ADR 0082](0082-a-funding-link-is-a-source-link.md) for
  the funding link.

## Date
2026-11-27

## Context

stophammer holds music feeds. Three parts of the code make this rule:

- The verifier `medium_music` refuses a feed whose `podcast:medium` is absent
  or is not `music`, `publisher` or `musicL`. A publisher feed also needs a
  `music` or `musicL` item (ADR 0101 §1). `ChainSpec::DEFAULT`
  (`src/verify.rs:293`) names it.
- `sync_source_read_models_for_feed` (`src/db.rs:1732`) writes a search row
  only for a feed of medium `music`, `publisher` or `musicL`. It writes a
  track search row only for an item of a `music` feed.
- `FeedMediumScope` (`src/search.rs:684`) has only the fields `music` and
  `music_l`. The search parser refuses each other `medium` value with
  `invalid_filter` (`src/query.rs:6609`). `GET /v1/feeds/recent` and
  `GET /v1/feeds/by-name` use `music` when the request gives no `medium`
  (`src/query.rs:5254`, `src/query.rs:5588`).

The source item layer does not depend on music. The table `tracks` keeps the
RSS facts of each `<item>`. The tables `value_time_splits`,
`source_item_enclosures` and `source_item_transcripts` refer to a `tracks`
row: `value_time_splits` through a foreign key on `(feed_guid, track_guid)`,
the two other tables through `entity_type = 'track'`. The ingest request
already calls each item of each feed a track (`IngestFeedData.tracks`).

A podcast episode that plays songs often has `podcast:valueTimeSplit` rows
with a `remoteItem` to a music track. The table `value_time_splits` keeps that
link today.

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
`podcast:funding` tag. The parser gives each channel `podcast:funding` as an
`IngestFeedData.links` entry with `link_type = "funding"` (ADR 0082). A
funding tag with no URL gives no entry.

The Podcasting 2.0 specification gives `podcast` as the medium of a feed with
no `podcast:medium` tag. Most podcast feeds have no such tag.

## Decision

### 1. Each node has one scope

1. The environment variable `NODE_SCOPE` sets the scope of a node. The values
   are `music` and `podcast`. The default is `music`. A node with no
   `NODE_SCOPE` operates as it does today.
2. A node of scope `music` holds the mediums `music`, `publisher` and
   `musicL`. A node of scope `podcast` holds only podcasts: a feed with no
   `podcast:medium`, or with the value `podcast`.
3. One node never holds the two scopes. A link from an episode to a song is a
   GUID reference from the podcast node to the music node. The suite follows
   it.
4. A community node gets `NODE_SCOPE` too. It does not start when the scope of
   its primary is different (section 3).
5. The node writes its scope in its database at the first start. It does not
   start when `NODE_SCOPE` is different from the stored scope. An absent
   `NODE_SCOPE` on a database of scope `podcast` is a difference. The task
   selects the table that keeps the value.

### 2. The source item rows are the neutral item model

1. A `tracks` row is a source item: the RSS facts of one `<item>`. On a node
   of scope `podcast`, a source item is an episode. The table keeps its name.
   A rename changes each query, each event payload and the contract, and
   gives no new fact.
2. The node does not make a second item table. `value_time_splits`,
   `source_item_enclosures` and `source_item_transcripts` do not change. Their
   `track` reference means a source item. Thus the split of an episode keeps
   its `remoteItem` to a song with no schema change.
3. A podcast node keeps the same source rows as a music node, including the
   `source_release_claims` rows. These rows are source facts: description,
   language, image and dates. The artist credit tables do not exist
   (migration 47, ADR 0034 §11). On a podcast node, the fields
   `release_artist` and `track_artist` give the author of the podcast and of
   the episode.
4. A read that builds a music view gives nothing on a podcast node. The known
   path is the publisher view: `publisher_direction` (`src/query.rs:3891`)
   takes a remote item of medium `music` or `publisher` as a publisher link,
   and does not examine the medium of the feed. On a podcast node,
   `include=publisher` gives no row. The implementation task finds each other
   read of this type and puts it behind the scope.
5. The events do not change. `TrackUpserted` carries an episode on a podcast
   node. A community node of the same scope applies it as it does today.
6. The MusicIndex API (ADR 0045) is the contract of the two scopes. A podcast
   node serves the same routes and the same response shapes.
7. A route that reads only a music view, for example `GET /v1/artist-names`
   and `GET /v1/publishers`, gives an empty list on a podcast node. The client reads the scope from
   `/node/info` (section 3). The fields that a podcast node fills are a
   subset of the existing fields. This record adds no route.

### 3. `/node/info` gives the scope

1. `NodeInfoResponse` (`src/api.rs:4672`) gets the field `scope`, for example
   `{"medium": "podcast", "curated": true}`. `medium` is the value of
   `NODE_SCOPE`. `curated` is true when the operator sets
   `NODE_CURATED=true`. The node does not examine its crawler input, so
   `curated` is a statement of the operator.
2. A peer of an earlier release sends no `scope`. A reader takes an absent
   `scope` as `{"medium": "music", "curated": false}`.
3. A community node reads the `scope` of its primary at each start, before
   it applies an event. Today the node reads `GET {PRIMARY_URL}/node/info`
   only when `PRIMARY_PUBKEY` is not set (`src/main.rs:271`), and the parser
   reads only the key (`src/community.rs:363`). The scope read does not
   depend on `PRIMARY_PUBKEY`. When the medium is different from its own
   `NODE_SCOPE`, the node stops with an error that names this section.

### 4. The search index holds the podcasts of a podcast node

1. `sync_source_read_models_for_feed` writes a `feed` row for a feed of the
   scope medium of the node, and a `track` row for each item of that feed. On
   a podcast node, the scope medium is a feed with no `podcast:medium` or with
   `podcast`. On a music node, nothing changes.
2. `FeedMediumScope` gets the field `podcast`. The search parser accepts
   `medium=podcast`. On a podcast node, `podcast` selects the `feed` rows.
3. A `medium` value that names no medium of the node scope gives an empty
   result with status 200, for each row type. This includes the `track` rows,
   which a search with no `type` keeps today (`src/search.rs:906`). Examples:
   `medium=podcast` on a music node, and `medium=music` on a podcast node. A
   `medium` value of the node scope operates as today: the tests of ADR 0094
   (`tests/adr0094_search_medium_tests.rs`) do not change.
4. `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` use the scope medium of
   the node when the request gives no `medium`. On a podcast node, the filter
   `podcast` matches a feed with `raw_medium` absent or `podcast`. The node
   keeps `raw_medium` as the feed gives it, so an absent medium stays absent.
5. A feed hit gives the field `medium` with the stored `raw_medium`, as today
   (ADR 0094 §2). The value is null when the feed has no medium. A client of
   a podcast node takes null as `podcast`.

### 5. The crawler reads the curated list

1. The mode `crawl` gets a list input: `--list-url URL`. The crawler fetches
   the list at the start of each pass and crawls each feed URL of the list.
   This section uses the recommendation of section 9 item 1: an OPML file.
   Each `outline` with an `xmlUrl` gives one URL.
2. A `podcast:podroll` entry names a feed by its `feedGuid`, and its `feedUrl`
   is optional. A podcast node has no GUID resolver, and the operator chose no
   PI query. Thus a podroll list is usable only when each entry has a
   `feedUrl`. The crawler reports an entry with no URL and does not crawl it.
   The source of the list is open (section 9).
3. The follow walk does not change. It follows no remote item of a podcast
   feed, because the feed is not `music`, `publisher` or `musicL`. It follows
   the `itunes:new-feed-url` of a podcast feed, so a list pass finds a moved
   feed.
4. The schedule is the existing `stophammer-crawl.timer`: one pass each hour.
   A podcast node does not run the modes `gossip`, `podcastindex` and
   `import`. The node gets a new episode at the first pass that ends after
   the publication, when the fetch of the feed succeeds. A podping filter for
   listed feeds is out of scope.
5. A feed that leaves the list is not crawled again. The pass reports each URL
   that the last pass had and this pass does not have. The operator decides
   whether to block the feed (ADR 0053 §2). The node does not delete it
   automatically.

### 6. Two verifiers make the podcast rules

1. The verifier `medium_podcast` accepts a feed with no `podcast:medium` or
   with `podcast`. It refuses each other medium with a reason that names it.
2. The verifier `podcast_support` accepts a feed when one of these conditions
   is true:
   - The channel has a valid `podcast:value` block.
   - An item has a valid `podcast:value` block.
   - The channel has a `podcast:funding` tag. The tag is an entry of
     `IngestFeedData.links` with `link_type = "funding"`.

   A valid block has the meaning of `v4v_payment`: a minimum of one recipient
   with an address and a positive split. `podcast_support` calls the route check of
   `v4v_payment` (`validate_routes`, `src/verifiers/v4v_payment.rs:102`). The
   function becomes `pub(crate)`. The new verifier does not copy it.
3. `v4v_payment` does not apply. It requires a route for each item, and the
   operator rule asks for a value block or a funding tag on the podcast.
4. The default chain depends on the scope. Scope `music`:
   `content_hash,medium_music,feed_guid,v4v_payment,enclosure_type`, as today.
   Scope `podcast`:
   `content_hash,medium_podcast,feed_guid,podcast_support,enclosure_type`.
5. On a node of scope `podcast`, `VERIFIER_CHAIN` must name `medium_podcast`
   and `podcast_support`, and must not name `medium_music` or `v4v_payment`.
   On a node of scope `music`, `VERIFIER_CHAIN` must not name
   `medium_podcast` or `podcast_support`. Else the node does not start, and
   the error names this section. A music chain stays free to omit
   `medium_music`, as today.

### 7. Scope statements for other records

| ADR | Statement for a podcast node |
|---|---|
| 0034 | The source layer applies. The music read shape (release, recording, artist credit) applies only to a node of scope `music`. |
| 0038 | Applies only to a node of scope `music`. A podcast node refuses publisher and `musicL` feeds at the medium verifier. |
| 0031, 0062, 0081, 0104 | The modes `gossip`, `podcastindex` and the `refresh` move pass of a music node. A podcast node does not run `gossip` or `podcastindex`. |
| 0033, 0030 | The mode `import` of a music node. A podcast node does not run it. |
| 0048 (archived) | The verifier `v4v_payment` applies only to scope `music`. |

When the operator accepts this record, ADR 0034 and ADR 0038 each get a
"Changed by: ADR 0109" line with the statement of this table.

### 8. Out of scope

- A node that holds all of PI.
- A PI client in stophammer or in musicindex-lib for podcast search.
- A podping filter for listed feeds.
- A route or a response field with the name `episode`. Section 9 item 3 gives
  the alternative.

### 9. Open points

1. **The source of the curated list.** The operator decides it. The options
   are an OPML file that the operator keeps, or a feed with a
   `podcast:podroll`. Recommendation: OPML, because it gives each URL, and a
   podroll entry can have only a GUID (section 5.2). If the operator selects
   a podroll, section 5.1 and the crawler criterion change.
2. **A funding tag on an item only.** Section 6.2 accepts a channel funding
   tag. Recommendation: an item funding tag alone does not qualify a podcast,
   because the operator rule names the podcast.
3. **The names in the API.** Section 2.6 gives an episode in the track
   shape, and section 8 puts an episode route out of scope. The alternative
   is a route alias `GET /v1/episodes/{guid}` that reads the same rows, and
   then section 8 changes. Recommendation: no alias. One shape keeps one client parser in musicindex-lib.
4. **The host.** The operator decides where the podcast primary runs, and its
   domain. This record does not need the answer before the code tasks.

## Alternatives Considered

### Episodes in a second item table

A table `episodes` with its own events, enclosures, transcripts and splits is
a changed copy of the source item layer. Each fix to the item layer then needs
two changes. The foreign key of `value_time_splits` needs a second form. One
scope for each node removes the reason for a second table: no node mixes
music items and episodes.

### One node for music and podcasts

A mixed node puts episodes into each music read, and the music views need a
medium filter in each query. The sync of a community node has no filter. A
separate primary for each scope gives the separation through the signing key
and `PRIMARY_URL`, with no new code in the sync.

### A filter on peer sync

Not necessary. A community node follows one primary (ADR 0075), and no event
goes from one primary to another primary.

### The verifier `v4v_payment` for podcasts

It refuses a podcast with a funding tag and no value block, and a podcast with
a value block on some episodes only. The operator rule accepts both.

## Consequences

- **A music node keeps its behavior for each request that it accepts
  today.** With no `NODE_SCOPE`, each default is the value of today. One
  answer changes: `medium=podcast` on search gives an empty result with
  status 200, not `invalid_filter`.
- **The version.** A new response field (`scope`), new verifier names, a new
  `medium` value and a new crawler flag raise MINOR (ADR 0066 §4). The
  crawler and the node get the version together.
- **The contract guard.** `tests/fixtures/v1-schema-fields.json` gets `scope`
  in `NodeInfoResponse` if the fixture covers it, and the OpenAPI document
  gets `medium=podcast` and the field.
- **No refill pass (ADR 0077).** This record keeps no new value from a feed
  body. A podcast node starts empty, and a music node keeps its rows.
- **The suite.** The podcast search of the suite calls the podcast node
  through the same musicindex-lib client as the music node, with a different
  base URL. The orchestrator owns that change.
- **Operator work.** A podcast primary needs its own host or its own port, its
  own signing key, its own database and the crawl unit with `--list-url`.

## Verification

Mechanical. Each criterion is a test:

- With no `NODE_SCOPE`, `ChainSpec::DEFAULT` and the medium defaults of
  `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` are the values of today.
- With `NODE_SCOPE=podcast`, the default chain is the podcast chain of
  section 6.4. A `VERIFIER_CHAIN` that names `medium_music` stops the start.
- `medium_podcast` accepts a feed with no medium and a feed with `podcast`. It
  refuses `music`, `publisher` and `musicL`.
- `podcast_support` accepts three feeds: one with only a channel value block,
  one with only one item value block and one with only a channel funding
  link. It refuses a feed with none of them, and a feed whose only value block has
  no valid recipient.
- On a podcast node, ingest a podcast with a split to a music track. The node
  stores the `value_time_splits` row and writes `feed` and `track` search
  rows. An episode with a remote item of medium `music` gives no row with
  `include=publisher`.
- A node with a stored scope `podcast` and no `NODE_SCOPE` stops at start.
- On a podcast node, `GET /v1/search?medium=podcast` gives the feed, and
  `medium=music` gives no row of any type. On a music node, `medium=podcast`
  with no `type` gives an empty result with status 200, with no track row.
- `/node/info` gives `scope`. A community node whose `NODE_SCOPE` is different
  from the scope of its primary stops at start, also when `PRIMARY_PUBKEY` is
  set.
- The crawler parses an OPML list into its URLs. It reports a URL that left
  the list since the last pass.

Visual: none in stophammer. The podcast search screen of a suite app is a
visual check of that app.
