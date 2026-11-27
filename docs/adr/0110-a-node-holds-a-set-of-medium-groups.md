# ADR 0110: A Node Holds A Set Of Medium Groups

## Status
Proposed on 2026-11-27. No code is written. The operator accepts or changes
this record before a task starts.

On 2026-11-27 the operator gave the goal of this record in the session of
stophammer: stophammer is one general program. An operator selects the
mediums of a node. Our running node holds music and the curated podcasts of
ADR 0109. Another operator can run a node that holds each Podcast Index (PI)
podcast with an explicit `podcast:medium`.

The operator chose these points in the same session:

- The node keeps each medium in the same tables. The node makes no table for
  each medium and no database file for each medium.
- Our running node holds the two groups `music` and `podcast`.
- A community node copies each medium of its primary.
- This record gives the general mechanism. ADR 0109 gives our podcast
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
- A publisher feed belongs to each group of the feeds that it lists. The
  target feed gives the group of a listed item.

The orchestrator examined the earlier versions for gaps
(musicindex-research `research_notes/aggregation/stophammer-adr-0110-gap-check.md`,
commit `10fa897`) and gave an independent review
(`research_notes/aggregation/stophammer-adr-0110-independent-review.md`,
commit `556064d`). This version uses the operator answers to that review. The
section "Review results" gives the result for each item.

Date: 2026-11-27

- Bar: crosses repositories (node, crawler and the suite clients), and is
  difficult to change later. Without this record, an agent can make a table
  for each medium, or can add a read with no group.
- Changes, when the operator accepts this record:
  - [ADR 0034](0034-adopt-rebuild-first-source-first-v1-music-schema.md): the
    source tables hold each group (section 5).
  - [ADR 0099](0099-the-lists-and-their-rows.md): the lists read only the
    group of their path, and a publisher row gets its items from the target
    feeds (sections 6 and 7).
  - [ADR 0100](0100-the-search.md) items 8 and 27: the search index holds
    the rows of each group that the node holds, and each path has its
    capabilities (sections 6.5 and 8).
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
  - [ADR 0075](0075-the-primary-is-the-only-peer-bootstrap.md) for community
    nodes.

## Context

stophammer holds music feeds. The rule is in the code at these locations:

- `ChainSpec::DEFAULT` (`src/verify.rs:293`) names `medium_music`. That
  verifier accepts `music` and `musicL`, and `publisher` with a `music` or
  `musicL` item (`src/verifiers/medium_music.rs:27`). It refuses each other
  value and an absent value.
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
  item by its GUID, and then by its URL.
- Suite clients find node features in `GET /v1/node/capabilities`
  (`src/query.rs:7432`, ADR 0100 item 27).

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

2. `publisher` is in no group. Section 7 gives the groups of a publisher
   feed.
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
   `NODE_MEDIUMS` operates as it does today.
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
   read paths change at its next start.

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
6. When a URL leaves the list, the node keeps the feed and its rows. The next
   ingest of the feed is refused. The operator decides whether to block the
   feed (ADR 0053 §2).
7. The admission check runs before the verifier chain, out of the chain list,
   as the crawl token check does (archived ADR 0051 §4). A `VERIFIER_CHAIN`
   value cannot remove it.

### 4. Each group has its verifier chain and its ingest limits

1. The node selects the chain from the group of the `podcast:medium` of the
   request. A feed of a medium with no group, or of a group that the node does
   not hold, is refused (section 1.6).
2. A publisher feed takes the admission rule and the chain of the first group
   of `NODE_MEDIUMS` that one of its remote items names with its `medium`
   attribute. Today `medium_music` accepts a publisher feed with a `music` or
   `musicL` item, so each publisher feed of today gets the chain of `music`.
   A publisher feed with no such item is refused.
3. `VERIFIER_CHAIN` stays the chain of the group `music`. Its default stays
   `content_hash,medium_music,feed_guid,v4v_payment,enclosure_type`.
4. `VERIFIER_CHAIN_<GROUP>` gives the chain of each other group, for example
   `VERIFIER_CHAIN_PODCAST`. The record of a group gives its default chain.
5. Each group has a maximum ingest size and a maximum number of items. The
   group `music` keeps the values of today: 2 MiB (`MAX_BODY_BYTES`,
   `src/api.rs:626`) and 500 items (`MAX_TRACKS_PER_INGEST`,
   `src/api.rs:630`). The record of a group gives its values.

   The body limit of the router applies before the node knows the group. Thus
   the router uses the largest limit of the groups that the node holds. After
   the parse, the ingest handler applies the limits of the group, with status
   413.
6. The node does not start in these conditions. Each error names this
   section:
   - The environment has `VERIFIER_CHAIN_MUSIC`. The chain of `music` is
     `VERIFIER_CHAIN`.
   - The environment has `VERIFIER_CHAIN_<GROUP>` or
     `MEDIUM_ADMISSION_<GROUP>` for a group that `NODE_MEDIUMS` does not hold,
     or for a group name that section 1.1 does not define.
   - A chain names a verifier that is not known, as today.
7. A feed that changes its medium to a different group gets the admission
   rule and the chain of the new group. When the node accepts it, the feed
   changes group. Its `tracks` rows follow, because they have no group
   column (section 5.2). When the node refuses it, the stored rows do not
   change.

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
   The row types of ADR 0100 item 7 do not change. A new group adds no row
   type.
5. The table and column names do not change. Their meaning for each group:

   | Name | Group `music` | Group `podcast` |
   |---|---|---|
   | `tracks` row | a track | an episode |
   | `release_artist` | the artist of the release | the author of the podcast |
   | `track_artist` | the artist of the track | the author of the episode |

   A rename changes each query, each event and the contract. A later record
   decides it.
6. This record keeps no new value from a feed body. No refill pass (ADR 0077)
   is necessary.

### 6. Each group has its read path

1. The node serves the read routes of `/v1` once for each group that it
   holds:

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
   404. A track row is in the group of its feed.
3. Each read function takes the group as a typed value, not as text. The
   router sets the value from the path. A read with no group does not compile.
   The two reads of Context get the filter in the same task.
4. The `medium` parameter keeps its rules of today in each path, for the
   mediums of the group of the path:
   - A list route takes one medium or `all`. With no `medium`, it uses the
     default medium of the group (section 1.1). On `/v1` that is `music`, as
     today. `all` gives each medium of the group, and the publisher feeds of
     section 7.
   - `GET /v1/search` keeps the rules of ADR 0100 item 9. On
     `/podcast/v1/search`, `medium` takes `podcast` and `podcastL` in place of
     `music` and `musicL`.
5. The search index holds the rows of each group that the node holds. This
   changes ADR 0100 item 8 for the group `podcast`. Each search path reads
   only the rows of its group.
6. A podcast episode can split a payment to a music track. The podcast path
   gives the `remoteItem` GUIDs of the split. It does not give the music
   track row. A client reads that row from `/v1`.
7. These routes are operator routes. They are out of the group rule and stay
   only at `/v1`: the write routes, `GET /v1/copies`,
   `GET /v1/guid-changes`, `/v1/blocks` and
   `/v1/retired-source-holds/{guid}`. They act on each group. Open point 1
   asks whether they move to an operator path.

### 7. A publisher feed belongs to each group that it lists

1. The node finds the feed of each remote item of a publisher feed with
   `db::resolve_listed_feed`: by GUID, then by URL. The group of the item is
   the group of that feed.
2. The `medium` attribute of a remote item does not give the group. An item
   with no attribute, or with an attribute that does not agree with the
   target feed, gets the group of the target feed. The attribute `publisher`
   keeps its meaning: the item names a publisher feed.
3. An item that the resolver cannot find is in no group. No path gives it.
   It appears when the node indexes the target feed.
4. A publisher feed is in a path when one of its items is in the group of the
   path. Each publisher row of a path gives only the items of that group,
   and its counts count only those items.
5. The `podcast:podroll` items of a feed follow the same rule.
6. This changes the publisher answer of `/v1` today. An item with no
   `medium` attribute and a music target feed now gives a
   `publisher_to_music` row. On the backup, the Doerfels publisher gains
   three releases.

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

### 9. The crawler selects candidates by group

1. The crawler reads the groups of the node from `/node/info` at the start of
   each pass. It uses the map of section 1.5 in place of `is_index_medium`.
2. The discovery modes `gossip`, `podcastindex` and `import` select
   candidates only for each group with the admission `open`. Today they select
   only `music`.
3. `refresh` reads `feeds/recent?medium=all` of the path of each group with
   the admission `open`. It does not refresh a group with the admission
   `list`. The list mode crawls that group (item 6). The comparison reader of
   `podcastindex` (`modes/podcastindex.rs:707`) uses the same paths.
4. `prior_medium_gate_skip` does not skip a URL whose medium is in a group
   with the admission `open`. A refusal for a medium in no `open` group
   causes a skip. The rule reads the prefixes `[medium_music]` and
   `[medium_group]` in the same way.

   A refusal for an absent medium (section 1.4) causes a skip of 30 days.
   After that time, the next candidate crawls the feed again. Thus a
   publisher who adds the tag gets admission within 30 days in `gossip` and
   `import`, and at the next pass in the list mode.
5. The modes `crawl` and `ndjson` do not change. The node refuses a feed that
   the admission rule does not accept.
6. The list mode of a group with the admission `list` reads the list, sends it
   with `PUT /ingest/admission/{group}` and crawls each URL. ADR 0109 gives the
   list mode of the group `podcast`.

### 10. Out of scope

- A proof that one SQLite file holds each feed and episode of PI. A node of
  that size is possible in this design, but no test examines it.
- A filter on a community node that keeps only some groups.
- Groups other than `music` and `podcast`.
- A rename of the tables.

### 11. Open points

1. **The operator routes.** Section 6.7 keeps the operator routes at `/v1`,
   where they act on each group. Recommendation: no change now. A move to an
   operator path, out of the music contract, is a separate change.
2. **ADR 0038.** ADR 0038 describes the publisher direction from the
   `medium` attribute, and it has three "Changed by" lines. Section 7.2
   changes that source. Before the operator accepts this record, one current
   record restates the live rules of ADR 0038 and names it as replaced.
   Recommendation: write that record in the same change as the acceptance.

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
in each read function gives the same protection when the code compiles, and a
check of the SQL text can block correct code.

### The group from the `medium` attribute of a remote item

The attribute is the label of a third party. The Doerfels publisher feed has
four items with no attribute, and three of them are music feeds in the index.
The target feed declares its own medium.

### The default `podcast` for a feed with no medium

A node that applies the default accepts each old podcast feed, and that is the
PI model of an index of each feed. The operator chose explicit data.

### A separate node for each group

It needs a second service, database, signing key and host for our podcasts.
The operator wants one node with the two groups.

## Consequences

- **A music node keeps its behavior.** With no `NODE_MEDIUMS`, each `/v1`
  answer of today stays the same, with one exception: a publisher row gains
  each item with no `medium` attribute whose target is a music feed
  (section 7.6).
- **Three records change.** ADR 0034, ADR 0099 and ADR 0100 each get a
  "Changed by: ADR 0110" line when the operator accepts this record. ADR 0038
  needs a consolidation first (open point 2).
- **The version.** New paths, new environment variables, a new route and a
  new field of `/node/info` raise MINOR (ADR 0066 §4). The crawler and the
  node get the version together.
- **The contract guard.** The OpenAPI document gives the paths of each group.
  The primary OpenAPI document gives the admission route.
- **The suite.** No suite client changes for music, because no podcast row
  comes through `/v1`. A podcast client uses `/podcast/v1`.
- **Known costs for later:**
  - A community node that keeps only some groups needs a group field in
    `TrackUpserted`, because a track gets its group from its feed (review F3).
  - No procedure retires the feeds of one group. With a feed in the group,
    the node does not start without the group (section 2.2, review F6).
  - A group has one list source. Two lists for one group need a source name
    in the admission route (review F7).
  - PI gives the medium `podcast` to a feed with no tag. The mode
    `podcastindex` on an open podcast node then sends many feeds that the node
    refuses (review F8).
  - At PI scale, the event log has no compaction, and one SQLite writer
    serves each ingest (review F2).

## Review results

The result for each item of the independent review:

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

## Verification

Mechanical. Each criterion is a test:

- With no `NODE_MEDIUMS`, the chain and the answers of `/v1` are the values
  of today, except the publisher rows of section 7.6. `/music/v1` gives the
  same answers as `/v1`. `/podcast/v1/...` gives status 404.
- The medium map gives the group of each medium of section 1.1, and no group
  for `publisher`, `video` or an absent medium.
- A node with `music,podcast` refuses a feed with no `podcast:medium`, and a
  node with `NODE_MEDIUMS=music` refuses a podcast feed. Each reason starts
  with `[medium_group]`.
- A node with `music,podcast` selects the chain from the medium. A podcast
  feed does not run `medium_music` or `v4v_payment`. A publisher feed with a
  `music` item runs the chain of `music`.
- With `MEDIUM_ADMISSION_PODCAST=list`, the node refuses a podcast whose URL
  is not on the list, and accepts it after `PUT /ingest/admission/podcast`
  adds the URL. A feed that moved from a listed URL with a permanent redirect
  is accepted. A feed at an unlisted URL with the GUID of a listed feed is
  refused.
- `PUT /ingest/admission/podcast` gives the added and the removed URLs. An
  empty list gives status 400 and keeps the stored list. A wrong token gives
  status 403. The community router has no such route.
- An ingest larger than the limits of its group gives status 413. A music
  ingest with 501 items gives status 413, as today.
- The start stops for each condition of sections 2.2, 2.3 and 4.6.
- **No path gives a row of another group.** A fixture holds music, `musicL`,
  podcast and publisher feeds. A podcast episode has an author with the same
  name as a music artist. A publisher lists music and podcasts. The test calls
  each read route of each path. It fails when a feed, a track, a search hit
  or a publisher item of another group comes back.
- A publisher item with no `medium` attribute and a music target gives a
  `publisher_to_music` row on `/v1`. An item whose target is not indexed gives
  no row on any path. A publisher that lists only podcasts is not in the `/v1`
  lists.
- A feed that changes from `music` to `podcast` and is accepted leaves the
  `/v1` lists, and its tracks leave `/v1` with it.
- A community node applies a podcast `FeedUpserted` and writes
  `medium_group` `podcast`. It reads `mediums` from its primary also when
  `PRIMARY_PUBKEY` is set. With a stored group set, a failed read gives a
  warning. At the first start, a failed read stops the start.
- `/node/info` gives `mediums`. A reader of an answer with no `mediums` gets
  the group `music` with `open`.
- The crawler mode `refresh` on a node with `podcast` `list` reads only
  `/v1`. `prior_medium_gate_skip` does not skip a podcast URL on a node with
  `podcast` `open`. It skips a `video` URL with a reason of either prefix. It
  skips a URL refused for an absent medium for 30 days, and not after.

Visual: none.
