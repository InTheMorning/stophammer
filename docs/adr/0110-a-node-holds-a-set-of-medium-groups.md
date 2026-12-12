# ADR 0110: A Node Holds A Set Of Medium Groups

## Status
Accepted on 2026-11-28. The operator accepted this record through the
orchestrator session on 2026-11-28. Release 0.24.0
holds tasks 001 to 011. Section 12 gives the open points.
[The `/v1` comparison](../reviews/adr-0110-v1-comparison.md) gives the
result of §7.9 before the deploy.

- Changed by: [ADR 0121](0121-a-source-that-gives-no-feed-retires-its-feed.md),
  on 2026-12-02: §10.2 also counts a report of a body that does not parse.

Our deployment is one stophammer node. That node keeps music and podcasts in
one database, and it serves each medium on its own read path. We do not
operate a second node for podcasts. `NODE_MEDIUMS` lets each operator select
the mediums of a node, so a different operator can operate a node with other
mediums.

On 2026-11-27 the operator gave the goal of this record in the session of
stophammer: stophammer is one general program. An operator selects the
mediums of a node. Our running node holds music. The podcast configuration of
our node is in ADR 0114. Another operator can run a node that holds each Podcast Index (PI)
podcast with an explicit `podcast:medium`.

The operator chose these points in the same session:

- The node keeps each medium in the same tables. The node makes no table for
  each medium and no database file for each medium.
- Our running node holds the two groups `music` and `podcast`.
- A community node copies each medium of its primary.
- This record gives the general mechanism. ADR 0114 gives our podcast
  configuration and uses this record.
- A feed with no `podcast:medium` has no group, and each node refuses it. The
  goal is clean data with an explicit medium, not an index of each feed.
- Each group has its own read path. A read path never gives a row of another
  group. Music never comes through a podcast path, and a podcast never comes
  through a music path.
- Each path uses the same response format and the same code. The tables hold
  hosts, publishers, splits and value time splits for each group, so a
  podcast needs no other format.
- The node gives no copy of the PI API. The format of this node keeps more
  data than the PI format.
- The group is kept only on `feeds`.

On 2026-11-27 the operator made three more choices with the orchestrator
(musicindex-research
`research_notes/aggregation/stophammer-publisher-unresolved-targets.md` §6,
commit `5fbdac8`):

- Only the target feed gives the group of a publisher item. An item whose
  target feed the node does not hold is in no group.
- The node stores a valid publisher feed as a container with no group. A
  publisher feed shows in the path of a group only when the node holds a
  target feed of that group.
- Two refusals 24 hours or more apart retire a held feed with no block, as
  for a gone source (ADR 0067). The feed can come back from its source URL
  (ADR 0079).

On 2026-11-27 the operator answered gaps G6 and G9 of the container version
(musicindex-research `b04ea41`, section 4 of the container gap check):

- The refusal of 2026-11-16 in ADR 0103 stays. The node accepts a publisher
  feed only when a held music feed names it. The path for an artist with no
  release needs its own answer (open point 3).
- The operator retires a feed that left an admission list by hand. The node
  gives an operator read of these feeds (section 3.9).

The orchestrator examined the earlier versions:

- Gap check: `research_notes/aggregation/stophammer-adr-0110-gap-check.md`,
  commit `10fa897`.
- Independent review:
  `research_notes/aggregation/stophammer-adr-0110-independent-review.md`,
  commit `556064d`.
- Gap check of the revision:
  `research_notes/aggregation/stophammer-adr-0110-revision-gap-check.md`,
  commit `f046171`.
- Gap check of the container version:
  `research_notes/aggregation/stophammer-adr-0110-container-gap-check.md`,
  commit `b546e1e`.

The section "Review results" gives the result for each item.

Date: 2026-11-27

- Bar: crosses repositories (node, crawler and the suite clients), and is
  difficult to change later. Without this record, an agent can make a table
  for each medium, or can add a read with no group.
- Changes: [ADR 0034](0034-adopt-rebuild-first-source-first-v1-music-schema.md):
  the source tables hold each group (section 5).
- Changes: [ADR 0099](archive/0099-the-lists-and-their-rows.md): the lists read only
  the group of their path, and a publisher row gets its items from the target
  feeds (sections 6 and 7).
- Changes: [ADR 0100](0100-the-search.md) items 8 and 27: the search index
  holds the rows of each group that the node holds, and each path has its
  capabilities (sections 5.4, 6.5 and 8).
- Changes: [ADR 0101](0101-a-publisher-feed-can-list-playlists.md) §1 and §2:
  the node accepts a publisher feed with no check of the item attributes
  (section 7.2), and the crawler follows the items of each open group
  (section 9.7).
- Changes: [ADR 0102](0102-a-publisher-view-shows-its-playlists.md) §2: the
  back-link check reads the target feed of each item, not its attribute
  (section 7.10).
- Changes: [ADR 0079](0079-a-retired-guid-returns-only-from-its-source.md) §1:
  a retire of section 10 is a fourth path with no block, so it writes a hold.
- [ADR 0111](0111-the-publisher-links-of-a-feed-and-its-tracks.md) restates
  the live rules of ADR 0038 with the change of section 7.4.
- Uses:
  - [ADR 0005](0005-pluggable-verifier-chain.md) and
    [ADR 0015](0015-verifier-plugin-architecture.md) for the verifier chain.
  - [ADR 0019](0019-tls-acme-let-s-encrypt.md) and archived
    [ADR 0051](archive/0051-feed-content-comes-from-its-source-url.md) §4 for
    the crawl token.
  - [ADR 0045](0045-governance-model-and-contract-ownership.md) for the
    contract.
  - [ADR 0052](0052-a-source-moves-its-own-feed.md) and
    [ADR 0088](0088-a-feed-is-found-by-its-url.md) for a moved feed and the
    URL lookup.
  - [ADR 0066](0066-a-version-number-tells-what-to-upgrade.md) for the
    version.
  - [ADR 0067](0067-a-gone-source-retires-its-feed.md) for the pattern of
    the retire of a stale copy (section 10).
  - [ADR 0075](0075-the-primary-is-the-only-peer-bootstrap.md) for community
    nodes.
- Changed by: [ADR 0113](0113-a-block-can-apply-to-one-group.md)
- Changed by: [ADR 0115](0115-a-song-gives-the-podcast-episodes-that-play-it.md)

## Context

stophammer holds music feeds. The rule is in the code at these locations:

- `ChainSpec::DEFAULT` (`src/verify.rs:293`) names `medium_music`. That
  verifier accepts `music` and `musicL`, and `publisher` with a `music` or
  `musicL` item (`src/verifiers/medium_music.rs:27`). It refuses each other
  value and an absent value. For a publisher feed it reads only the `medium`
  attribute of the items. It finds no target feed.
- The node has one verifier chain for each feed (`src/verify.rs:283`).
- `src/medium.rs` knows only `music`, `publisher` and `musicL`.
- `sync_source_read_models_for_feed` (`src/db.rs:1732`) writes search rows
  only for these three mediums.
- `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` take one `medium` value
  and use `music` when the request gives none (`src/query.rs:5254`,
  `src/query.rs:5588`). They do not validate the value
  (`src/query.rs:4995`). `medium=all` gives each medium (ADR 0047). The
  crawler mode `refresh` reads `/v1/feeds/recent?medium=all`
  (`stophammer-crawler/src/modes/refresh.rs:136`).
- The crawler has its own medium list: `is_index_medium`
  (`stophammer-crawler/src/feed_skip.rs:75`). `prior_medium_gate_skip`
  (`feed_skip.rs:53`) skips a URL with no time limit when its earlier refusal
  reason starts with `[medium_music]`.
- `publisher_direction` (`src/query.rs:3891`) reads the `medium` attribute of
  a remote item. An item with no attribute gives no publisher link.
- `db::resolve_listed_feed` (`src/db.rs:6220`) finds the feed of a listed
  item by its GUID, then by an observed URL, then by the stored `feed_url`.
- Suite clients find node features in `GET /v1/node/capabilities`
  (`src/query.rs:7432`, ADR 0100 item 27).

The ingest and the crawler have these properties:

- A refusal of the verifier chain returns before each write
  (`src/api.rs:2815`). The held rows do not change, and the node records no
  refusal. Thus a held feed whose live feed now fails the chain stays with no
  time limit.
- Ingest drops the local tracks of a `musicL` feed only (`src/api.rs:3264`).
  A publisher feed keeps its tracks, and `v4v_payment` does not check it
  (`payment_exempt`).
- When the earlier node answer is `rejected` and the source gives `304`, the
  crawler does not send the feed again (`stophammer-crawler/src/crawl.rs:959`).
- A publisher feed gives the URL of an item only when the item has the
  attribute `music` or `musicL` (`stophammer-crawler/src/follow.rs:166`).
- The crawler skips a URL for seven days after a node `413` for a feed with
  no medium (`stophammer-crawler/src/feed_skip.rs:31-40`).
- `build_router` applies one body limit of 2 MiB to each route
  (`src/api.rs:1882`). The community push route has its own limits
  (`src/community.rs:52-55`).

The tables do not depend on music. `source_contributor_claims` keeps each
`podcast:person` with its role. `payment_routes`, `value_time_splits` and
`value_time_split_recipients` keep the splits of each feed.
`feed_remote_items_raw` keeps each `podcast:publisher` link.

The newest production backup (`stophammer-20261127T155152Z.db`) gives these
facts:

- 8,560 `music` feeds, 1,819 `publisher` feeds, 30 `musicL` feeds and 27,699
  `tracks` rows. No feed has a null `raw_medium`.
- 12 publisher feeds list music and podcasts. An example is Master's Scroll,
  with 107 music items and 12 podcast items.
- 3 publisher feeds have 9 remote items with no `medium` attribute. The
  Doerfels publisher feed has 4. Three of the four are music feeds in the
  index. The fourth (`them.xml`) is in the index through its URL, because the
  publisher feed gives a GUID that is not the GUID of the feed.
- 437 items of publisher feeds have no indexed target: 404 with the attribute
  `music` in 124 publisher feeds, 32 with `podcast` and 1 with `video`. Most
  of these targets are refused or gone at their source, so they do not wait
  for a crawl (decision note §2).
- 26 publisher feeds have no indexed target. 3 of them are test feeds. 7 of
  them are RicoReWi feeds, which are now music feeds with no payment route
  (decision note §4).
- The largest publisher feed has 143 remote items. 1 publisher feed has 1
  track.

Two reads have no medium filter today: `GET /v1/tracks` by artist name
(`src/query.rs:7764`) and the track count of the publishers route
(`src/query.rs:7547`).

The Podcasting 2.0 specification gives `podcast` as the medium of a feed with
no `podcast:medium` tag. Most podcast feeds have no such tag.

## Decision

### 1. A medium group is a set of mediums

1. A medium group is a set of `podcast:medium` values. The node compares the
   values without case. This record defines two groups. The first medium of
   a group is its default medium:

   | Group | Mediums |
   |---|---|
   | `music` | `music`, `musicL` |
   | `podcast` | `podcast`, `podcastL` |

2. `publisher` is in no group. A publisher feed is a container (section 7).
3. A medium in no group and not `publisher` has no admission. Examples are
   `video`, `film` and `audiobook`. A later record adds a group.
4. A feed with no `podcast:medium` has no group. The node refuses it. The
   reason names this section and asks the publisher to add the tag. The node
   does not use the default `podcast` of the Podcasting 2.0 specification.
5. One module owns the map from a medium to its group. The node and the
   crawler use the same module. The task selects the crate that holds it. No
   other module compares a medium text with a group.
6. Each refusal of section 1.3, 1.4 or 4.1 has a reason that starts with
   `[medium_group]`. The crawler reads this prefix (section 9).

### 2. The operator selects the groups of a node

1. The environment variable `NODE_MEDIUMS` gives the groups of a primary, for
   example `music,podcast`. The default is `music`. A node with no
   `NODE_MEDIUMS` operates as it does today, with the changes to publisher
   feeds of section 7.9.
2. The node writes its group set to its database at the first start. The task
   selects the table. When a later `NODE_MEDIUMS` removes a group that has a
   feed, the node does not start. The error names this section.
3. A community node has no `NODE_MEDIUMS`. When the variable is set on a
   community node, the node does not start. At each start, before it applies
   an event, the community node reads the groups of its primary from
   `/node/info` (section 8) and stores them. Today the node reads
   `/node/info` only when `PRIMARY_PUBKEY` is not set (`src/main.rs:271`).
   The group read does not depend on `PRIMARY_PUBKEY`.

   When the read fails and a stored set exists, the node uses the stored set
   and logs a warning. When the read fails at the first start, the node does
   not start. The error names this section.
4. The apply of an event does not depend on the stored group set. A community
   node applies each `FeedUpserted` and `TrackUpserted` of its primary. Its
   read paths change at its next start. Thus, after the primary adds a group,
   the community node holds the rows of that group. It serves no path for the
   group until it starts again.

### 3. Each group has an admission rule

1. The admission rule of a group is `open` or `list`. The environment variable
   `MEDIUM_ADMISSION_<GROUP>` sets it, for example
   `MEDIUM_ADMISSION_PODCAST=list`. The default is `open`.
2. `open`: the node accepts a feed of the group from each crawler mode.
3. `list`: the node accepts a feed of the group only in one of these
   conditions:
   - The ingest request gives a URL of the list.
   - The node recorded a move of the feed from a URL of the list (ADR 0052):
     a permanent redirect or an `itunes:new-feed-url`. Thus a feed that moved
     stays admitted.

   An observed URL alone does not admit a feed. A feed at a URL that is not
   on the list, with the `podcast:guid` of a listed feed, is refused.
4. The node keeps the admission list of each group in a new table. The list
   is not in the event log. A community node does not need it, because it runs
   no verifier.
5. `PUT /ingest/admission/{group}` replaces the list of a group. The body is
   `{"crawl_token": "...", "urls": [...]}`, as in `POST /ingest/feed`
   (`src/ingest.rs:25`). Only the router of the primary has the route, and
   only the OpenAPI document of the primary gives it.
   - The answer gives each URL that the request added and each URL that it
     removed.
   - A wrong token gives status 403.
   - An empty `urls` list gives status 400 and keeps the stored list. To stop
     a list group, the operator changes `MEDIUM_ADMISSION_<GROUP>` or
     `NODE_MEDIUMS`.
   - A group that the node does not hold, or that is not `list`, gives status
     409.
6. When a URL leaves the list, the node keeps the feed and its rows. The list
   mode does not crawl that URL again, so section 10 does not retire the feed.
   The operator finds the feed with the read of item 9, and retires or blocks
   it by hand (ADR 0053 §2).
7. The admission check runs before the verifier chain, out of the chain list,
   as the crawl token check does (archived ADR 0051 §4). A `VERIFIER_CHAIN`
   value cannot remove it.
8. The admission rule does not apply to a publisher feed (section 7.2).
9. `GET /v1/admission/{group}/unlisted` gives each held feed of a `list` group
   that the rule of item 3 does not admit now. Each row gives the GUID, the
   source URL, the title and the time of the last accepted ingest.
   - The route needs the admin token (ADR 0056). A group that the node does
     not hold, or that is not `list`, gives status 409.
   - The operator retires a feed of the answer with `DELETE /v1/feeds/{guid}`
     (ADR 0053), or blocks it (ADR 0053 §2).
   - Only the router of the primary has the route, because the list is local
     to the primary (item 4).

### 4. Each group has its verifier chain and its ingest limits

1. The node selects the chain from the group of the `podcast:medium` of the
   request. A feed of a medium with no group, or of a group that the node does
   not hold, is refused (section 1.6).
2. A publisher feed has no group. It does not take the admission rule, the
   chain or the limits of a group. Section 7.2 gives its chain and its limits.
3. `VERIFIER_CHAIN` stays the chain of the group `music`. Its default stays
   `content_hash,medium_music,feed_guid,v4v_payment,enclosure_type`.
   `medium_music` no longer receives a publisher feed.
4. `VERIFIER_CHAIN_<GROUP>` gives the chain of each other group, for example
   `VERIFIER_CHAIN_PODCAST`. The record of a group gives its default chain.
5. Each group has a maximum ingest size and a maximum number of items. The
   group `music` keeps the values of today: 2 MiB (`MAX_BODY_BYTES`,
   `src/api.rs:626`) and 500 items (`MAX_TRACKS_PER_INGEST`,
   `src/api.rs:630`). The record of a group gives its values.
   - The body limit of the router applies before the node knows the group.
     Thus only the route `POST /ingest/feed` gets the largest limit of the
     groups that the node holds, as a layer on that route. Each other route of
     the primary router keeps 2 MiB. The community router has no ingest route
     and keeps its limits.
   - After the parse, the ingest handler applies the limits of the group. A
     body larger than the size limit gives status 413. More items than the
     item limit give status 400, as for music today (`src/api.rs:3277`).
6. The node does not start in these conditions. Each error names this
   section:
   - The environment has `VERIFIER_CHAIN_MUSIC`. The chain of `music` is
     `VERIFIER_CHAIN`.
   - The environment has `VERIFIER_CHAIN_<GROUP>` or
     `MEDIUM_ADMISSION_<GROUP>` for a group that `NODE_MEDIUMS` does not hold,
     or for a group name that section 1.1 does not define.
   - A chain names a verifier that is not known, as today.
7. A feed that changes its medium gets the admission rule and the chain of its
   new medium. A change to or from `publisher` is a change of this type. When
   the node accepts the feed, the feed changes group. Its `tracks` rows follow,
   because they have no group column (section 5.2). When the node refuses the
   feed, the stored rows do not change, and section 10 applies.

### 5. The tables hold each group

1. The node does not make a table for each medium. `feeds`, `tracks`,
   `value_time_splits`, `source_item_enclosures`, `source_item_transcripts`,
   `payment_routes` and the other source tables hold the rows of each group.
   An episode with a split to a song keeps the reference in
   `value_time_splits`, also when the episode and the song are in one node.
2. A migration adds `medium_group` to `feeds`. The node writes it from the map
   of section 1.5 when it writes the feed. The value is null only for a
   publisher feed. The migration fills the column from `raw_medium`.
   - `tracks` gets no group column. A read gets the group of a track through
     its `feed_guid`, which is the key of `feeds`. Thus the `Track` struct
     and the signed `TrackUpserted` do not change.
   - An index on `feeds(medium_group)` serves the list reads.
3. The events do not change. A community node computes `medium_group` from
   `raw_medium` when it applies `FeedUpserted`.
4. The search index keeps a group column on each feed row and each track row.
   A `publisher` row has no group in that column. A search path gives a
   `publisher` row only when the join of section 7.6 finds one item of it in
   the group of the path. The row types of ADR 0100 item 7
   do not change. A new group adds no row type.
5. The table, column and value names do not change. Their meaning for each
   group:

   | Name | Group `music` | Group `podcast` |
   |---|---|---|
   | `tracks` row | a track | an episode |
   | `release_artist` | the artist of the release | the author of the podcast |
   | `track_artist` | the artist of the track | the author of the episode |
   | direction `publisher_to_music` | a publisher feed lists a music feed | a publisher feed lists a podcast feed |
   | direction `music_to_publisher` | a music feed names its publisher feed | a podcast feed names its publisher feed |
   | direction `publisher_to_playlist` | a publisher feed lists a `musicL` feed | not used |

   A rename changes each query, each event and the contract. A later record
   decides it.
6. This record keeps no new value from a feed body. No refill pass (ADR 0077)
   is necessary.

### 6. Each group has its read path

1. The node serves each route of the class `group` (item 7) once for each
   group that it holds:

   | Group | Path |
   |---|---|
   | `music` | `/v1/...`, and the same routes at `/music/v1/...` |
   | each other group | `/{group}/v1/...`, for example `/podcast/v1/...` |

   The routes of each path have the same names, parameters and response
   shapes (ADR 0045). A path of a group that the node does not hold gives
   status 404.
2. **A read route gives only the rows of the group of its path.** A feed of
   another group gives the answer of a feed that the node does not hold. For
   example, the GUID of a podcast feed at `GET /v1/feeds/{guid}` gives status
   404. A track row is in the group of its feed. A publisher feed is in a
   path only under the rule of section 7.6.
3. Each read function takes the group as a typed value, not as text. The
   router sets the value from the path. A read with no group does not compile.
   The two reads of Context get the filter in the same task.
4. The `medium` parameter keeps its rules of today in each path, for the
   mediums of the group of the path:
   - A list route takes one medium or `all`. With no `medium`, it uses the
     default medium of the group (section 1.1). On `/v1` that is `music`, as
     today. `all` gives each medium of the group, and the publisher feeds of
     section 7.6.
   - `GET /v1/search` keeps the rules of ADR 0100 item 9. On
     `/podcast/v1/search`, `medium` takes `podcast` and `podcastL` in place of
     `music` and `musicL`.
5. The search index holds the rows of each group that the node holds. This
   changes ADR 0100 item 8 for the group `podcast`. Each search path reads
   only the rows of its group.
6. A podcast episode can split a payment to a music track. The podcast path
   gives the `remoteItem` GUIDs of the split. It does not give the music
   track row. A client reads that row from `/v1`.
7. Each route has one of three classes:
   - `group`: the route gives rows of one group. The node serves it on each
     group path of item 1.
   - `node`: the route gives facts of the node, not rows of a group. The node
     serves it once, at its path of today.
   - `operator`: the route changes data or needs a token. The node serves it
     once, at its path of today. It acts on each group.

   | Route | Class |
   |---|---|
   | `GET /v1/feeds/{guid}` | group |
   | `GET /v1/feeds/{guid}/tracks/{track_guid}` | group |
   | `GET /v1/feeds/{guid}/route-history` | group |
   | `GET /v1/feeds/{guid}/copies` | group |
   | `GET /v1/copies` | group |
   | `GET /v1/guid-changes` | group, with an empty list on each path (ADR 0106) |
   | `GET /v1/live-items` | group |
   | `GET /v1/feeds/recent` | group |
   | `GET /v1/feeds/playlist-publishers` | group. It reads `musicL` feeds, so other paths give an empty list |
   | `GET /v1/feeds/by-name` | group |
   | `GET /v1/feeds/by-url` | group |
   | `GET /v1/artist-names` | group |
   | `GET /v1/tracks` | group |
   | `GET /v1/tracks/{guid}` | group |
   | `GET /v1/search` | group |
   | `GET /v1/node/capabilities` | group (section 8.3) |
   | `GET /v1/publishers` | group |
   | `GET /v1/publishers/{publisher}` | group |
   | `GET /v1/publisher-links/stats` | group |
   | `GET /v1/peers` | node |
   | `GET /node/info`, `GET /node/publisher-feeds` (section 8.4) | node |
   | `GET /health`, `GET /api`, `GET /api.html`, `GET /openapi.json` | node |
   | `GET /sync/events`, `GET /sync/peers` | node |
   | `POST /sync/reconcile`, `POST /sync/register`, `POST /sync/push` | operator |
   | `POST /ingest/feed`, `PUT /ingest/admission/{group}` | operator |
   | `DELETE` and `PATCH /v1/feeds/{guid}` | operator |
   | `PATCH` and `DELETE /v1/feeds/{guid}/tracks/{track_guid}` | operator |
   | `PATCH /v1/tracks/{guid}` | operator |
   | `POST /v1/feeds/{guid}/copies/resolve` | operator |
   | `GET` and `POST /v1/blocks`, `DELETE /v1/blocks/{block_id}` | operator |
   | `DELETE /v1/retired-source-holds/{guid}` | operator |
   | `GET /v1/admission/{group}/unlisted` (section 3.9) | operator |

   A new route gets a class in this table in the same change. A test compares
   the routes of the primary router and the community router with this table.
   Its failure message names this section.

### 7. A publisher feed is a container

1. The node finds the feed of each remote item of a publisher feed with
   `db::resolve_listed_feed`: by GUID, then by URL. The group of the item is
   the group of that feed.
2. The node accepts a publisher feed as a container. A container has no
   group. The node accepts it when all of these conditions are true:
   - The crawl token is correct.
   - A held feed of the group `music` names the publisher feed (item 2a).
   - The verifier chain of publisher feeds passes. The environment variable
     `VERIFIER_CHAIN_PUBLISHER` gives that chain. Its default is `feed_guid`.
     `content_hash` passes each publisher feed today
     (`src/verifiers/content_hash.rs:34`), so the default does not name it.
     Section 4.6 applies to the chain.
   - The body is 2 MiB or less, and the feed has 1,000 remote items or less.
     The largest publisher feed of the backup has 143. The handler applies
     these limits after the parse, because the route limit of a node with the
     group `podcast` is larger. A larger body gives status 413, and more
     items give status 400, as in section 4.5.

   The node does not read the `medium` attribute of the items for admission.
   The list rule of section 3.3 does not apply. A refusal of this item has a
   reason that starts with `[publisher]`. Section 10.2 does not count a
   refusal for a limit of this item. It counts the other refusals of this
   item.

   2a. A held feed of the group `music` names a publisher feed through its
   publisher reference, a remote item with the medium `publisher`. The
   reference gives the `podcast:guid` or the source URL of the publisher
   feed. This is the
   `music_to_publisher` link, which section 7.11 keeps.
   - The check compares the GUID and the source URL of the incoming
     publisher feed with the stored publisher references of the held music
     feeds. It does not use `db::resolve_listed_feed`, because that function
     finds only a held feed (`src/db.rs:6220-6250`). At the first ingest the
     node does not hold the publisher feed.
   - A remote item of the publisher feed that lists a held music feed does
     not name the publisher feed. A third party can list the GUID of each
     music feed, so only the music feed confirms its publisher.
   - The check runs before the verifier chain, out of the chain list, as the
     admission check of section 3.7 does. A `VERIFIER_CHAIN_PUBLISHER` value
     cannot remove it.
   - A feed of another group does not name a publisher feed. Thus a
     publisher feed that lists only podcasts is refused (open point 4).
   - The refusal has the fixed reason `[publisher] publisher_not_named`. The
     crawler does not cache it as the node answer (section 9.9), and it skips
     the URL for 30 days (section 9.4). A music feed can name the publisher
     feed later, with no change to the publisher feed.

   On the backup, a held music feed names 1,768 of the 1,819 publisher feeds.
   The other 51 retire under section 10. 26 of them are the feeds of item 9.
   The other 25 list held music feeds, but these music feeds do not name
   them. A publisher feed that
   arrives before each of its music feeds is refused. The crawler reaches it
   again from the publisher reference of a music feed (section 9.7).
3. Ingest drops the local tracks and live items of a publisher feed, as it
   does for a `musicL` feed (`src/api.rs:3264`). The one publisher track of
   the backup leaves at the next ingest of its feed. A publisher feed has no
   group, so no path gives that track before then.
4. The `medium` attribute of a remote item does not give the group. An item
   with no attribute, or with an attribute that does not agree with the
   target feed, gets the group of the target feed. The attribute `publisher`
   keeps its meaning: the item names a publisher feed.
5. An item that the resolver cannot find is in no group. No path gives it.
   It appears when the node indexes the target feed.
6. A publisher feed is in a path when one of its items is in the group of the
   path. Each publisher row of a path gives only the items of that group,
   and its counts count only those items.
   - Each read computes this when it runs. It joins the items to the resolver
     of item 1. The node stores no group of a publisher feed and no group of
     an item.
   - Thus no write is necessary when a target feed arrives, retires, changes
     group or gets a new observed URL. The next read gives the new result.
   - This applies to the feed reads, the lists, the search, the counts and
     the publisher routes.
   - A community node reads in the same way. It holds `feeds` and
     `feed_url_observations` from the events (`src/apply.rs:193`), and it
     runs no admission.
7. The `podcast:podroll` items of a feed follow the same rule.
8. A publisher feed with no held target is in no path. `GET /v1/feeds/{guid}`
   gives status 404 for it. The node keeps it until section 10 retires it,
   and the crawler finds it through `GET /node/publisher-feeds`
   (section 8.4). A held publisher feed that item 2a no longer accepts gets
   counted refusals, so it retires after two crawls 24 hours or more apart.
9. This changes the publisher answers of `/v1` today:
   - An item with no `medium` attribute and a music target feed now gives a
     `publisher_to_music` row. On the backup, the Doerfels publisher gains
     three releases.
   - An item with no indexed target gives no row. On the backup, 404 rows
     with the attribute `music` in 124 publisher feeds leave `/v1`. Today
     each shows its GUID and its raw URL.
   - On the backup, 26 publisher feeds leave `/v1`. 3 of them are test feeds
     and 7 are the RicoReWi feeds of section 10.7. HitIt, musicindex.org and
     musicindex-studio read a publisher feed by GUID through `/v1`. They show
     "not found" for these feeds.
10. The back-link check changes ADR 0102 §2. The `music_to_publisher` row of
    a feed is confirmed when an item of the publisher feed resolves to that
    feed (item 1). The check does not read the attribute. `link_facts` counts
    the `publisher_to_music` rows of the path.
11. The `music_to_publisher` row of a feed keeps the GUID and the URL of its
    publisher feed, also when the publisher feed is in no path. The row is a
    fact of the feed that names it. A client that reads that GUID can get
    status 404 (item 8), as for a publisher feed that the node does not hold
    today.

### 8. The node gives its groups

1. `NodeInfoResponse` (`src/api.rs:4672`) gets the field `mediums`, for
   example
   `[{"group": "music", "admission": "open"}, {"group": "podcast", "admission": "list"}]`.
   The sequence is the sequence of `NODE_MEDIUMS`. The community node and the
   crawler read this field.
2. A node of an earlier release gives no `mediums`. A reader takes an absent
   field as `[{"group": "music", "admission": "open"}]`.
3. `GET /v1/node/capabilities` and each `/{group}/v1/node/capabilities` give
   the names of their path, and the field `medium_groups` with the groups of
   the node. `entity_types` does not change.
4. `GET /node/publisher-feeds` gives the GUID, the source URL and the time of
   the last change of each publisher feed that the node holds. It pages as
   `GET /v1/feeds/recent` does. The route gives no item and no group. Both
   routers serve it.

### 9. The crawler selects candidates by group

1. The crawler reads the groups of the node from `/node/info` at the start of
   each pass. It uses the map of section 1.5 in place of `is_index_medium`.
2. The discovery modes `gossip`, `podcastindex` and `import` select
   candidates for each group with the admission `open`, and publisher feeds.
   Today they select `music` and `publisher`.
3. `refresh` reads `feeds/recent?medium=all` of the path of each group with
   the admission `open`, and `GET /node/publisher-feeds`. It does not refresh
   a group with the admission `list`. The list mode crawls that group
   (item 6). The comparison reader of `podcastindex`
   (`modes/podcastindex.rs:707`) uses the same paths.
4. `prior_medium_gate_skip` does not skip a URL whose medium is in a group
   with the admission `open`. It skips a publisher feed only for the
   refusal of the next paragraph. A refusal for a medium in no `open` group
   causes a skip. The rule reads the
   prefixes `[medium_music]` and `[medium_group]` in the same way.

   A refusal `[publisher] publisher_not_named` (section 7.2a) causes a skip
   of 30 days. This also applies to a publisher feed that lists only
   podcasts (open point 4). Without the skip, `gossip` and `import` send the
   full body of each refused publisher feed at each crawl and each podping.
   A follow from the publisher reference of a music feed
   (`follow.rs:167`) does not read this skip. Thus a music feed that names
   the publisher feed later gives its admission at the next crawl of the
   music feed. Today each follow reads the skip list (`gossip.rs:759`).

   A refusal for an absent medium (section 1.4) causes a skip of 30 days.
   After that time, the next candidate crawls the feed again. Thus a
   publisher who adds the tag gets admission within 30 days in `gossip` and
   `import`, and at the next pass in the list mode.

   No skip of this item applies to a URL while section 10.5 applies to it.
5. The modes `crawl` and `ndjson` do not change. The node refuses a feed that
   the admission rule does not accept.
6. The list mode of a group with the admission `list` reads the list, sends it
   with `PUT /ingest/admission/{group}` and crawls each URL. Our node has no
   group with the admission `list` (ADR 0114 §1.1).
7. A publisher feed gives the URL of each item with no `medium` attribute.
   It also gives the URL of each item whose attribute is a medium of a group
   with the admission `open`. This changes ADR 0101 §2. The follow limit of 200 URLs for one
   publisher feed (ADR 0054 §3) does not change.
8. The crawler skips a URL for seven days after each node `413`, also for a
   feed with a medium. This changes the rule of `feed_skip.rs:31-40`, which
   applies only to a feed with no medium.
9. The crawler adds the full reason text `[publisher] publisher_not_named`
   (section 7.2a) to `UNCACHED_NODE_REASONS`
   (`stophammer-crawler/src/crawl.rs:980`). The function
   `is_uncached_node_answer` compares the full text (`crawl.rs:991-996`), so
   the value `publisher_not_named` alone does not match. After a `304`, the
   crawler then sends the kept body again. A refusal that section 10.2 counts for a held
   feed does not need an entry. Section 10.5 gives the same result while the
   retire waits.

### 10. A stale copy retires

1. A stale copy is a held feed whose live feed now fails the checks of the
   node. Today the stale copy stays with no time limit (Context).
2. The primary counts a refusal only when all of these conditions are true:
   - The request has a feed body.
   - The request URL is the stored source URL of a held record (ADR 0051), as
     in ADR 0067 §2.
   - The refusal comes from one of these: section 1.3, 1.4 or 4.1, the
     admission check of section 3.3, a verifier chain of section 4, or
     section 7.2.

   The primary does not count these refusals:
   - a wrong crawl token
   - a refusal for a limit of section 4.5 or 7.2
   - a block (ADR 0053, ADR 0057)
   - `retired_source_conflict` (ADR 0079 §2)
   - an error of the node.
3. The primary keeps the time of the first counted refusal of the record. The
   row is local to the primary and makes no event. An accepted ingest, or a
   `no_change` answer, from the source URL deletes the row. The task selects
   whether it extends `source_gone_answers` of ADR 0067 §2 or adds a table.
4. When a counted refusal comes 24 hours or more after the first, the primary
   retires the record. It uses the transaction and the signed `FeedRetired`
   event of ADR 0053 task 003, with the reason `source_refused`. It writes no
   row in `feed_blocks`. Thus ADR 0079 §1 writes a hold, and the feed comes
   back from its source URL when it passes the checks (ADR 0079 §2).
   Community nodes apply the retirement.

   `FeedRetiredPayload.reason` is text (`src/event.rs:222`), so the event
   schema does not change. The task adds the new reason to the ingest answer
   text of `src/openapi.rs:817` and to the table of `docs/API.md:384-394`.
5. The answer of a counted refusal tells the crawler that the record waits
   for retirement. The task selects the field name. Until the node gives
   another answer for the URL:
   - The crawler sends its kept body again after a `304`. Today it does not
     (`crawl.rs:959`).
   - No skip of section 9.4 applies to the URL.
6. At its first start with this release, the crawler clears each cached node
   answer `rejected`. A cleared answer is null, so the next `304` sends the
   kept body (`crawl.rs:959`). Thus a copy that was stale before the deploy
   also gets its counted refusals.
7. Example: the 7 RicoReWi feeds of the backup are publisher feeds. Each live
   feed is now a music feed with no payment route. `v4v_payment` refuses each
   one at its next crawl, and the second crawl 24 hours or more later retires
   it.

### 11. Out of scope

- A proof that one SQLite file holds each feed and episode of PI. A node of
  that size is possible in this design, but no test examines it.
- A filter on a community node that keeps only some groups.
- Groups other than `music` and `podcast`.
- A rename of the tables.
- An album that moved from a retired host with the same GUID. If such an
  album arrives, ADR 0079 §2 refuses it with `retired_source_conflict`
  (decision note §6.3). The node holds 123 retired GUIDs of one host that
  can cause this refusal. The check of decision note §8 (musicindex-research
  `07caa08`) found no such refusal.

### 12. Open points

1. **The operator routes.** Section 6.7 keeps each `node` and `operator`
   route at its path of today. Recommendation: no change now. A move to an
   operator path, out of the music contract, is a separate change.
2. **ADR 0038.** Closed on 2026-11-28.
   [ADR 0111](0111-the-publisher-links-of-a-feed-and-its-tracks.md) restates
   the live rules of ADR 0038 with the change of section 7.4, and ADR 0038 is
   in the archive.
3. **An artist with no release.** Archived ADR 0103 accepted a marked
   person publisher feed with no release. Musicindex ADR 0144 superseded it
   on 2026-12-12, and [ADR 0130](0130-the-index-holds-person-feeds-and-their-links.md)
   admits a person feed that a held feed names. The operator keeps the refusal of
   2026-11-16 of each publisher feed with no release. Section 7.2a refuses a
   marked feed that no held music feed names. The path for an artist with no
   release needs its own answer, and this record does not decide it.
4. **A publisher feed of podcasts.** Section 7.2a accepts only a publisher
   feed that a held music feed names. Thus `/podcast/v1` gives no publisher
   row. Recommendation: a later change lets a held feed of each group name a
   publisher feed, when the operator wants podcast publishers.
5. **The OpenAPI paths of each group.** Main session choice of 2026-11-28
   (task 006): the OpenAPI document gives the `/{group}/v1` paths of each
   group that the build knows, not only of the groups that the node holds.
   The document functions take no node state. A node that does not hold a
   group gives status 404 on its paths.
6. **The skip of a gossip follow.** Main session choice of 2026-11-28 (task
   009): `gossip` gives each follow URL of a notification the level
   `FollowLevel::Publisher`. At that level the crawler cannot tell a
   publisher reference of a music feed from a listed feed of a publisher
   feed. Thus no follow URL at that level reads the skip
   (`follow_reads_skip` in `src/modes/gossip.rs` of the crawler).

## Alternatives Considered

### A table for each medium

A table `episodes` with its own events, enclosures, transcripts and splits is
a changed copy of the source item layer. Each fix then needs two changes.

### A database file for each group

The file is then the filter. But the event log and the sync need a new
design, and a split from an episode to a song crosses two files. A node that
holds only podcasts has one file in each design, so the separate file gives
no scale benefit to it.

### One `/v1` path for each group, with a `group` parameter

The earlier version of this record added `group` and the search types
`podcast` and `episode` to `/v1`, with a default group for each node. Each
route then needs a rule for each group and each medium. The independent
review found three places where that rule was not complete (R3, R4 and R7).
A music client can also get a podcast row from a read by identity. A path for
each group removes these rules.

### A copy of the PI API for podcasts

The earlier ADR 0109 gave four PI routes under `/api/1.0/`. The PI format
has no place for the hosts with their roles, the publisher links or the value
time splits. The operator removed it.

### SQL views and a guard on the SQL text

The review recommended the views `music_feeds` and `music_tracks`, and a guard
that fails when a music query reads `feeds` or `tracks`. A typed group value
in each read function gives the same protection when the code compiles. A
check of the SQL text can block correct code.

### The group from the `medium` attribute when the target is not held

With this rule, an item with no held target gets the group of its attribute,
for a group with the admission `open`. Each `/v1` row of today stays. But
most of these targets are refused or gone at their source (decision note §2).
Thus about 400 rows stay on `/v1` with no later correction. The 12 City Radio
shows are podcasts with the attribute `music`. The operator chose the target
feed only.

### The admission of a group for a publisher feed

The earlier version gave a publisher feed the admission and the chain of the
first group of `NODE_MEDIUMS` that an item attribute names. The gap check
found four cases where that rule and the display rule disagree (S3). A
container with no group removes the four cases.

### A stored group for each publisher feed

The node can store the groups of a publisher feed, for example in the search
index. Then an ingest of a target feed must write each publisher feed that
lists it, and a community node needs the same writes. A join at read time
needs no such writes.

### The default `podcast` for a feed with no medium

A node that applies the default accepts each old podcast feed, and that is the
PI model of an index of each feed. The operator chose explicit data.

### A separate node for each group

It needs a second service, database, signing key and host for our podcasts.
The operator wants one node with the two groups.

## Consequences

- **The music answers change only for publisher feeds.** With no
  `NODE_MEDIUMS`, each `/v1` answer of today stays the same, with the
  publisher changes of section 7.9.
- **A held feed can now retire for a refusal.** Section 10 retires each held
  feed that fails the checks two times 24 hours apart. Examples are a music
  feed that loses its `podcast:medium` tag or its value block, and a podcast
  that loses its funding tag. Today such a feed stays with its old rows.
- **A publisher feed depends on its music feeds.** Section 10 can retire
  the last music feed that names a publisher feed. Or that music feed can
  remove its publisher reference. Then the publisher feed gets counted
  refusals. It retires 24 hours or more later.
- **Six records change.** ADR 0034, ADR 0099, ADR 0100, ADR 0101,
  ADR 0102 and ADR 0079 each have a "Changed by: ADR 0110" line. The line of
  ADR 0101 is its third. ADR 0111 replaces ADR 0038 (open point 2).
- **The version.** New paths, new environment variables, new routes and a
  new field of `/node/info` raise MINOR (ADR 0066 §4). The crawler and the
  node get the version together.
- **The contract guard.** The OpenAPI document gives the paths of each group.
  The primary OpenAPI document gives the admission route.
- **The suite.** No suite client changes for music, because no podcast row
  comes through `/v1`. A podcast client uses `/podcast/v1`. A client that
  reads `/podcast/v1` checks the path, not the medium. The musicindex-lib
  reader has one base URL, so it cannot resolve a remote item of a podcast
  feed. That is a later change of musicindex-lib.
- **Known costs for later:**
  - Each read of a publisher feed joins its items to the resolver. A node
    with many large publisher feeds can need an index for the join.
  - A publisher feed often arrives before its targets. Until the first
    target arrives, it is in no path (review F9).
  - A community node that keeps only some groups needs a group field in
    `TrackUpserted`, because a track gets its group from its feed (review F3).
  - No procedure retires the feeds of one group. With a feed in the group,
    the node does not start without the group (section 2.2, review F6).
  - A group has one list source. Two lists for one group need a source name
    in the admission route (review F7).
  - PI gives the medium `podcast` to a feed with no tag. The mode
    `podcastindex` on a node with an open group `podcast` then sends many
    feeds that the node refuses (review F8).
  - At PI scale, the event log has no compaction, and one SQLite writer
    serves each ingest (review F2).
  - An open podcast group sends many long first ingests. Thus each node with
    that group needs the push batches of ADR 0109 §4.2 (review F11).

## Review results

The result for each item of the independent review and of the gap checks of
the revisions (`f046171` and `b546e1e`):

| Item | Result |
|---|---|
| R1 | The Status names each PI podcast with an explicit medium. |
| R2, R3, R4, R7 | The `medium` rules of today stay inside each path (section 6.4). No `group` parameter and no new search type. |
| R5, R6 | No group column on `tracks` (section 5.2). |
| R8 | A skip of 30 days for an absent medium (section 9.4). |
| R9 | Only a recorded move admits a feed through its GUID (section 3.3). |
| R10 | The empty list (section 3.5), the test names and ADR 0109 Context. |
| F1 | A group column in the search index in place of new row types (section 5.4). |
| F2 | The N² rebuild and the ingest size are preconditions in ADR 0109. The rest is a known cost. |
| F3, F6, F7, F8 | Known costs. |
| F4 | No rename. Each path uses the same names. |
| F5 | A typed group value (section 6.3) and the test of Verification. |
| S1, S2 | The route table of section 6.7. The copies routes are `group` routes. |
| S3 | A publisher feed is a container (section 7.2), and section 7.2a gives its admission. |
| S4, S5 | The operator chose the target feed only. Section 7.9 names the loss, and section 8.4 gives the crawler a source. |
| S6, S7 | A join at read time (sections 5.4 and 7.6). |
| S8 | The large body limit is only on `POST /ingest/feed` (section 4.5). The crawler skips after each `413` (section 9.8). |
| S9, S10 | ADR 0109 §4.2. |
| S11 | ADR 0101 and ADR 0102 change (sections 7.2, 7.10 and 9.7). |
| S12 | The direction values in the table of section 5.5. |
| S13 | Section 2.4 and the tests of Verification. |
| F9, F11 | Known costs. |
| F10 | No change. A later group uses the same path rule. |
| G1 | ADR 0109 §4.2: pushes in sequence, and `prev_seq`. |
| G2 | The item limit keeps status 400 (sections 4.5 and 7.2). |
| G3 | Section 7.2 gives the status, and section 10.2 does not count it. |
| G4 | Section 10.6. |
| G5 | ADR 0079 is under Changes, and section 10.4 names the contract text. |
| G6 | Section 7.2a. The publisher reference of a held music feed must name the publisher feed. Open point 3 keeps the artist with no release open. |
| G11 | Section 7.2a compares the stored publisher references, not the resolver. |
| G12 | Section 9.9. |
| G13 | Consequences. |
| H1 | Section 9.9 lists the full reason text, and the test uses the text of the node. |
| H2 | Section 9.4: a skip of 30 days, with no skip for a follow from a music feed. The 30 days are the recommended value, and the operator can change them. |
| G7 | The default chain of section 7.2 is `feed_guid`. |
| G8 | Consequences. |
| G9 | The operator read of section 3.9. |
| G10 | Section 7.11. |

## Verification

Mechanical. Each criterion is a test:

- With no `NODE_MEDIUMS`, the chain and the answers of `/v1` stay the same,
  except the publisher answers of section 7.9. `/music/v1` gives the
  same answers as `/v1`. `/podcast/v1/...` gives status 404.
- The medium map gives the group of each medium of section 1.1, and no group
  for `publisher`, `video` or an absent medium.
- A node with `music,podcast` refuses a feed with no `podcast:medium`, and a
  node with `NODE_MEDIUMS=music` refuses a podcast feed. Each reason starts
  with `[medium_group]`.
- A node with `music,podcast` selects the chain from the medium. A podcast
  feed does not run `medium_music` or `v4v_payment`. A publisher feed runs
  only `VERIFIER_CHAIN_PUBLISHER`.
- A held music feed names a publisher feed. The first ingest of that
  publisher feed is accepted, also with only unresolved items. The test uses
  each of the GUID and the source URL of the publisher feed.
- A publisher feed is refused with `[publisher] publisher_not_named` in
  these cases: it lists only podcasts, it lists only held music feeds that
  do not name it, or no music feed names it. For a held publisher feed,
  section 10 counts the refusal.
- A publisher feed with 1,001 remote items gives status 400. A publisher body
  of 3 MiB gives status 413. Each reason starts with `[publisher]`, and
  section 10.2 does not count it.
- The ingest of a publisher feed with an item writes no track.
- With `MEDIUM_ADMISSION_PODCAST=list`, the node refuses a podcast whose URL
  is not on the list, and accepts it after `PUT /ingest/admission/podcast`
  adds the URL. A feed that moved from a listed URL with a permanent redirect
  is accepted. A feed at an unlisted URL with the GUID of a listed feed is
  refused. A publisher feed at an unlisted URL that a held music feed names
  is accepted.
- `PUT /ingest/admission/podcast` gives the added and the removed URLs. An
  empty list gives status 400 and keeps the stored list. A wrong token gives
  status 403. The community router has no such route.
- After a URL leaves the list, `GET /v1/admission/podcast/unlisted` gives its
  feed. A feed that moved from a listed URL is not in the answer. With no
  admin token the route gives status 403.
- An ingest larger than the limits of its group gives status 413. A music
  ingest with 501 items gives status 400, as today. A body of 3 MiB to
  `POST /sync/register` gives status 413 on a node with the group `podcast`.
- The start stops for each condition of sections 2.2, 2.3 and 4.6.
- **No path gives a row of another group.** A fixture holds music, `musicL`,
  podcast and publisher feeds. A podcast episode has an author with the same
  name as a music artist. A publisher lists music and podcasts. The test calls
  each `group` route of each path. It fails when a feed, a track, a search
  hit, a copy row or a publisher item of another group comes back.
- The routes of the primary router and of the community router agree with
  the table of section 6.7.
- A publisher item with no `medium` attribute and a music target gives a
  `publisher_to_music` row on `/v1`. An item whose target is not indexed gives
  no row on any path. A publisher that lists only podcasts is not in the `/v1`
  lists. A publisher feed with no held target gives 404 on each path, and
  `GET /node/publisher-feeds` gives it.
- A publisher feed arrives before its target. When the target arrives, the
  next read of each path gives the publisher row with no write to the
  publisher feed. When the target retires, the next read does not give it.
- The `music_to_publisher` row of a music feed is confirmed by a publisher
  item with no attribute that resolves to that feed.
- A feed that changes from `music` to `podcast` and is accepted leaves the
  `/v1` lists, and its tracks leave `/v1` with it.
- A held feed refused by `v4v_payment` from its source URL keeps its rows. A
  second refusal less than 24 hours later keeps them. A refusal 24 hours or
  more after the first retires the feed with the reason `source_refused`,
  writes a hold and writes no block. A limit refusal or a wrong token is not
  counted.
  An accepted ingest between the refusals deletes the first time.
- A community node applies a podcast `FeedUpserted` and writes
  `medium_group` `podcast`. It reads `mediums` from its primary also when
  `PRIMARY_PUBKEY` is set. With a stored group set, a failed read gives a
  warning. At the first start, a failed read stops the start. After its
  primary adds the group `podcast`, the community node gives no
  `/podcast/v1` until it starts again.
- `/node/info` gives `mediums`. A reader of an answer with no `mediums` gets
  the group `music` with `open`.
- The crawler mode `refresh` on a node with `podcast` `list` reads `/v1` and
  `GET /node/publisher-feeds`. It finds a publisher feed with no held target.
  `prior_medium_gate_skip` does not skip a podcast URL on a node with
  `podcast` `open`, or a publisher feed that the node did not refuse with
  `[publisher] publisher_not_named`. It skips a `video` URL with a reason
  of either prefix. It skips a URL refused for an absent medium for 30 days,
  and not after.
- The crawler follows a publisher item with no attribute, and does not follow
  an item with the attribute `podcast` on a node with `podcast` `list`.
- The crawler skips a URL for seven days after a node `413` for a feed with a
  medium. After its first start with this release, the crawler sends the kept
  body after a `304` for a URL whose cached answer was `rejected`.
- The crawler does not cache the node answer `[publisher] publisher_not_named`,
  and it sends the kept body after a `304`. The test uses the full reason
  text of the node answer. After this answer, `gossip` and `import` skip the
  URL for 30 days. A follow from the publisher reference of a music feed
  fetches the URL in that time.
- After a counted refusal, the crawler sends its kept body after a `304`, and
  no skip applies until the next node answer.

Visual: none.
