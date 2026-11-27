# ADR 0110: A Node Holds A Set Of Medium Groups

## Status
Proposed on 2026-11-27. No code is written. The operator accepts or changes
this record before a task starts.

On 2026-11-27 the operator gave the goal of this record in the session of
stophammer: stophammer is one general program. An operator selects the
mediums of a node. Our running node holds music and the curated podcasts of
ADR 0109. Another operator can run a node that holds each podcast of Podcast
Index (PI).

The operator chose these points in the same session:

- The node keeps each medium in the same tables, with a medium column. The
  node makes no table for each medium and no database file for each medium.
- Our running node holds the two groups `music` and `podcast`.
- A community node copies each medium of its primary.
- This record gives the general mechanism. ADR 0109 gives our podcast
  configuration and uses this record.
- A feed with no `podcast:medium` has no group, and each node refuses it. The
  goal is clean data with an explicit medium, not an index of each feed.

The orchestrator examined the first version for gaps (musicindex-research
`research_notes/aggregation/stophammer-adr-0110-gap-check.md`, commit
`10fa897`). This version corrects the gaps G1 to G13 of that note, and the gaps N1 and N2
of the review of commit `cc1a73a`.

Date: 2026-11-27

- Bar: crosses repositories (node, crawler and the suite clients), and is
  difficult to change later. Without this record, an agent can make a table
  for each medium, or can add a music read with no medium filter.
- Changes, when the operator accepts this record:
  - [ADR 0034](0034-adopt-rebuild-first-source-first-v1-music-schema.md): the
    source tables hold each group (section 5).
  - [ADR 0099](0099-the-lists-and-their-rows.md) item 20: the default of a list
    with no `medium` (section 6.2).
  - [ADR 0100](0100-the-search.md) items 7, 9 and 27: the row types
    `podcast` and `episode`, the value `podcast` of `medium`, the parameter
    `group` and the capability names (sections 6 and 7).
- Uses:
  - [ADR 0005](0005-pluggable-verifier-chain.md) and
    [ADR 0015](0015-verifier-plugin-architecture.md) for the verifier chain.
  - [ADR 0019](0019-tls-acme-let-s-encrypt.md) and archived
    [ADR 0051](archive/0051-feed-content-comes-from-its-source-url.md) §4 for
    the crawl token.
  - [ADR 0045](0045-governance-model-and-contract-ownership.md) for the
    contract.
  - [ADR 0066](0066-a-version-number-tells-what-to-upgrade.md) for the
    version.
  - [ADR 0075](0075-the-primary-is-the-only-peer-bootstrap.md) for community
    nodes.
  - [ADR 0088](0088-a-feed-is-found-by-its-url.md) for the URL lookup.
  - [ADR 0101](0101-a-publisher-feed-can-list-playlists.md) for the
    publisher rule.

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
- `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` use `music` when the
  request gives no `medium` (`src/query.rs:5254`, `src/query.rs:5588`).
  `medium=all` gives each medium (`src/query.rs:5251`, ADR 0047). The crawler
  mode `refresh` reads `/v1/feeds/recent?medium=all`
  (`stophammer-crawler/src/modes/refresh.rs:136`).
- The crawler mode `podcastindex` requests `medium=music` from PI
  (`stophammer-crawler/src/podcastindex_api.rs:162`).
- The crawler has its own medium list: `is_index_medium`
  (`stophammer-crawler/src/feed_skip.rs:75`) knows the three music mediums.
  `prior_medium_gate_skip` (`feed_skip.rs:53`) skips a URL with no time limit
  when its earlier refusal reason starts with `[medium_music]`.
- Suite clients find node features in `GET /v1/node/capabilities`
  (`src/query.rs:7432`, ADR 0100 item 27). No suite client reads
  `/node/info`.

The tables do not depend on music. On 2026-11-27 the newest production backup
had 8,560 `music` feeds, 1,819 `publisher` feeds, 30 `musicL` feeds and
27,699 `tracks` rows. No feed had a null `raw_medium`. `tracks` has no medium
column. A `tracks` row keeps the RSS facts of one `<item>`: title, enclosure,
date, duration, description and image.

Some reads assume that each row is music, and they have no medium filter:

- `GET /v1/tracks` lists the tracks of an artist name (`src/query.rs:7764`).
- The track count of the publishers route (`src/query.rs:7547`).
- `publisher_direction` (`src/query.rs:3891`) takes a remote item of medium
  `music` or `publisher` as a publisher link, and does not examine the medium
  of the feed.

The suite clients show each row that they get as music. The gap check names
the site, HitIt and Studio.

The Podcasting 2.0 specification gives `podcast` as the medium of a feed with
no `podcast:medium` tag. Most podcast feeds have no such tag. A music node
refuses a feed with no medium today (`medium_music`).

## Decision

### 1. A medium group is a set of mediums

1. A medium group is a set of `podcast:medium` values. The node compares the
   values without case. This record defines two groups:

   | Group | Mediums |
   |---|---|
   | `music` | `music`, `publisher`, `musicL` |
   | `podcast` | `podcast` |

2. A medium in no group has no admission. Examples are `video`, `film`,
   `audiobook` and `podcastL`. A later record adds a group.
3. A feed with no `podcast:medium` has no group. The node refuses it. The
   reason names this section and asks the publisher to add the tag. The node
   does not use the default `podcast` of the Podcasting 2.0 specification.
   Thus each stored feed has an explicit medium.
4. One module owns the map from a medium to its group. The node and the
   crawler use the same module. The task selects the crate that holds it. No
   other module compares a medium text with a group.
5. Each refusal of section 1.2, 1.3 or 4.1 has a reason that starts with
   `[medium_group]`. The crawler reads this prefix (section 8).

### 2. The operator selects the groups of a node

1. The environment variable `NODE_MEDIUMS` gives the groups of a primary, for
   example `music,podcast`. The default is `music`. A node with no
   `NODE_MEDIUMS` operates as it does today.
2. The first group of the list is the default group. It gives the default of
   the reads (section 6.2).
3. The node writes its group set to its database at the first start. The task
   selects the table that keeps the set. At a later start:
   - `NODE_MEDIUMS` can add a group after the first group.
   - When `NODE_MEDIUMS` removes a group that has a feed, the node does not
     start.
   - When `NODE_MEDIUMS` changes the first group, the node does not start. A
     change of the default changes the answer of each list read with no
     parameter.

   Each error names this section.
4. A community node has no `NODE_MEDIUMS`. When the variable is set on a
   community node, the node does not start. At each start, before it applies
   an event, the community node reads the groups of its primary from
   `/node/info` (section 7) and stores them. Today the node reads
   `/node/info` only when `PRIMARY_PUBKEY` is not set (`src/main.rs:271`).
   The group read does not depend on `PRIMARY_PUBKEY`.

   When the read fails and a stored set exists, the node uses the stored set
   and logs a warning. Thus a community node with `PRIMARY_PUBKEY` still
   starts when the primary is not available, as today. When the read fails at
   the first start, no stored set exists, and the node does not start. The
   error names this section.
5. The apply of an event does not depend on the stored group set. A community
   node applies each `FeedUpserted` and `TrackUpserted` of its primary. When
   the primary adds a group, the community node stores the rows of the new
   group at once. Its defaults and its capabilities change at its next start.

### 3. Each group has an admission rule

1. The admission rule of a group is `open` or `list`. The environment variable
   `MEDIUM_ADMISSION_<GROUP>` sets it, for example
   `MEDIUM_ADMISSION_PODCAST=list`. The default is `open`.
2. `open`: the node accepts a feed of the group from each crawler mode.
3. `list`: the node accepts a feed of the group only when the URL of the feed
   is on the admission list of the group. A URL is on the list when one of
   these conditions is true:
   - The ingest request gives a URL of the list.
   - The URL lookup of ADR 0088 finds the `feed_guid` of the request from a
     URL of the list. Thus a feed that moved stays admitted.
4. The node keeps the admission list of each group in a new table. The list
   is not in the event log. A community node does not need it, because it runs
   no verifier.
5. `PUT /ingest/admission/{group}` replaces the list of a group. The body is
   `{"crawl_token": "...", "urls": [...]}`. The token is a body field, as in
   `POST /ingest/feed` (`src/ingest.rs:25`). Only the router of the primary
   has the route, and only the OpenAPI document of the primary gives it.
   - The answer gives each URL that the request added and each URL that it
     removed.
   - A wrong token gives status 403.
   - An empty `urls` list gives status 400 and keeps the stored list.
   - A group that the node does not hold, or that is not `list`, gives status
     409.
6. When a URL leaves the list, the node keeps the feed and its rows. The next
   ingest of the feed is refused. The operator decides whether to block the
   feed (ADR 0053 §2).
7. The admission check runs before the verifier chain, out of the chain list,
   as the crawl token check does (archived ADR 0051 §4). A `VERIFIER_CHAIN`
   value cannot remove it.

### 4. Each group has its verifier chain

1. The node selects the chain from the group of the `podcast:medium` of the
   request. A feed of a medium with no group, or of a group that the node does
   not hold, is refused (section 1.5).
2. `VERIFIER_CHAIN` stays the chain of the group `music`. Its default stays
   `content_hash,medium_music,feed_guid,v4v_payment,enclosure_type`.
3. `VERIFIER_CHAIN_<GROUP>` gives the chain of each other group, for example
   `VERIFIER_CHAIN_PODCAST`. The record of a group gives its default chain.
   ADR 0109 gives the default of `podcast`.
4. The node does not start in these conditions. Each error names this
   section:
   - The environment has `VERIFIER_CHAIN_MUSIC`. The chain of `music` is
     `VERIFIER_CHAIN`.
   - The environment has `VERIFIER_CHAIN_<GROUP>` or
     `MEDIUM_ADMISSION_<GROUP>` for a group that `NODE_MEDIUMS` does not hold,
     or for a group name that section 1.1 does not define.
   - A chain names a verifier that is not known, as today.
5. A feed that changes its medium to a different group gets the admission
   rule and the chain of the new group. When the node accepts it, the feed and
   its `tracks` rows change group in the same transaction. When the node
   refuses it, the stored rows do not change.

### 5. The tables hold each group

1. The node does not make a table for each medium. `feeds`, `tracks`,
   `value_time_splits`, `source_item_enclosures`, `source_item_transcripts`,
   `payment_routes` and the other source tables hold the rows of each group.
   An episode with a split to a song keeps the reference in
   `value_time_splits`, also when the episode and the song are in one node.
2. A migration adds `medium_group` to `feeds` and to `tracks`. The value is
   never null. The node writes it from the map of section 1.4 when it writes
   the feed. A `tracks` row copies the group of its feed. The migration fills
   the column from `raw_medium`. Indexes start with `medium_group` where a
   list read filters by group.
3. The events do not change. A community node computes `medium_group` from
   `raw_medium` when it applies `FeedUpserted` and `TrackUpserted`.
4. A view that only music builds reads only the group `music`. Examples are
   the artist names, the publishers, the named feeds, the publisher links, the
   playlist publishers and `GET /v1/tracks`. The three reads of Context get the
   filter. The implementation task finds each other read of this type.
5. The table and column names do not change. Their meaning for each group:

   | Name | Group `music` | Group `podcast` |
   |---|---|---|
   | `tracks` row | a track | an episode |
   | `release_artist` | the artist of the release | the author of the podcast |
   | `track_artist` | the artist of the track | the author of the episode |

   A rename to neutral names changes each query, each event and the contract.
   A later record decides it.
6. This record keeps no new value from a feed body. No refill pass (ADR 0077)
   is necessary.

### 6. The reads select a medium or a group

1. `medium` keeps its meaning: a comma list of medium names (ADR 0099 item 20,
   ADR 0100 item 9). `medium=music` selects only the medium `music`, as today.
   This record adds the value `podcast`. `all` keeps its meaning of ADR 0047:
   each medium of the node.
2. A list read with no `medium` and no `group` uses the default medium of the
   default group (section 2.2): `music` for the group `music`, `podcast` for
   the group `podcast`. On our node the default group is `music`, so each
   answer of today stays the same.
3. The new parameter `group` takes a comma list of group names. It selects each
   medium of the groups. A request can give `medium` or `group`, not the two.
   A request with the two gives `400 invalid_filter`.
4. A known medium or group that the node does not hold gives an empty result
   with status 200. An unknown value gives `400 invalid_filter`, as ADR 0100
   item 9 says today.
5. These list routes take `medium` and `group`: `GET /v1/feeds/recent`,
   `GET /v1/feeds/by-name`, `GET /v1/search` and `GET /v1/live-items`.
   `GET /v1/copies` and `GET /v1/guid-changes` are operator lists. They give
   each group and take no new parameter.
6. A read by identity (a GUID or a URL) gives the row of each group. Examples
   are `GET /v1/feeds/{guid}`, `GET /v1/tracks/{guid}` and
   `GET /v1/feeds/by-url`.
7. Each feed row, each track row and each search hit of a `/v1` response gets
   the field `medium_group`. A client that shows music examines it before it
   shows a row as music. The suite gets a task for each client. See
   Consequences.
8. The search index gets two row types for the group `podcast`: `podcast`
   and `episode`. This changes ADR 0100 item 7. The function
   `sync_source_read_models_for_feed` writes the two types. `FeedMediumScope`
   (`src/search.rs:684`) gets the field `podcast`.

   `/v1/search` reads the two types in two conditions: `medium` or `group`
   selects `podcast`, or the default group is `podcast`. On our node, a search
   with no `type` and no `medium` gives no podcast row. Thus no client of
   today gets a row type that it cannot open.
9. Each route keeps its response shape (ADR 0045), with the added field of
   item 7.

### 7. The node gives its groups

1. `NodeInfoResponse` (`src/api.rs:4672`) gets the field `mediums`, for
   example
   `[{"group": "music", "admission": "open"}, {"group": "podcast", "admission": "list"}]`.
   The sequence is the sequence of `NODE_MEDIUMS`. The community node and the
   crawler read this field.
2. A node of an earlier release gives no `mediums`. A reader takes an absent
   field as `[{"group": "music", "admission": "open"}]`.
3. `GET /v1/node/capabilities` gets the name `medium_groups` and the field
   `medium_groups` with the groups of the node. A client sends `group`, or a
   `medium` of a group other than `music`, only when the node lists
   `medium_groups` (a change of ADR 0100 item 27).
4. `entity_types` of the capabilities gives `podcast` and `episode` only on a
   node that holds the group `podcast`.

### 8. The crawler selects candidates by group

1. The crawler reads the groups of the node from `/node/info` at the start of
   each pass. It uses the map of section 1.4 in place of `is_index_medium`.
2. The discovery modes `gossip`, `podcastindex` and `import` select
   candidates only for each group with the admission `open`. Today they select
   only `music`. A node with `podcast` `open` gets podcast candidates from
   these modes.
3. `refresh` reads the feeds of each group with the admission `open`, with the
   parameter `group`. It does not refresh a group with the admission `list`.
   The list mode crawls that group (item 6). The comparison reader of
   `podcastindex` (`modes/podcastindex.rs:707`) uses the same groups.
4. `prior_medium_gate_skip` does not skip a URL whose medium is in a group
   with the admission `open`. A refusal reason with the prefix
   `[medium_group]` causes a skip only for a medium in no `open` group.
   The skip memory keeps rows with the earlier prefix `[medium_music]`
   (`stophammer-crawler/src/feed_skip.rs:59`). The rule reads the two
   prefixes in the same way. A task does not delete the match of the earlier
   prefix.
5. The modes `crawl` and `ndjson` do not change. The node refuses a feed that
   the admission rule does not accept.
6. The list mode of a group with the admission `list` reads the list, sends it
   with `PUT /ingest/admission/{group}` and crawls each URL. ADR 0109 gives the
   list mode of the group `podcast`.

### 9. Out of scope

- A proof that one SQLite file holds each feed and episode of PI. A node of
  that size is possible in this design, but no test examines it.
- A filter on a community node that keeps only some groups.
- Groups other than `music` and `podcast`.
- A rename of the tables.

## Alternatives Considered

### A table for each medium

A table `episodes` with its own events, enclosures, transcripts and splits is
a changed copy of the source item layer. Each fix then needs two changes. The
foreign key of `value_time_splits` needs a second form for an episode that
plays a song.

### A database file for each group

Each group gets its own SQLite file and one process opens all of them. The
file is then the filter, and no read needs a group filter. But the event log
and the sync need a new design, and a split from an episode to a song crosses
two files. A node that holds only podcasts has one file in each design, so the
separate file gives no scale benefit to it.

### A group name as a value of `medium`

The first version of this record let `medium=music` select the group `music`.
HitIt sends `medium=music` today and gets only the medium `music`. The group
would also give the publisher feeds and the playlists. A separate parameter
keeps each answer of today.

### The default `podcast` for a feed with no medium

The Podcasting 2.0 specification gives `podcast` to a feed with no
`podcast:medium`. A node that applies the default accepts each old podcast
feed, and that is the PI model of an index of each feed. The operator chose
explicit data. A publisher who adds the tag gets admission at the next crawl.

### A separate node for each group

The earlier version of ADR 0109 made a podcast node with the scope
`podcast`. It needs a second service, database, signing key and host for our
podcasts. The operator wants one node with the two groups.

### One verifier chain with medium rules in each verifier

Today `v4v_payment` and `content_hash` examine the medium inside the
verifier. A podcast rule in each music verifier mixes the rules of two groups
in each verifier. A chain for each group keeps each verifier for one group.

## Consequences

- **A music node keeps its behavior.** With no `NODE_MEDIUMS`, each default is
  the value of today. Two answers change. `medium=podcast` gives an empty
  result with status 200, not `invalid_filter`. Each row gets the field
  `medium_group`.
- **Three records change.** ADR 0034, ADR 0099 and ADR 0100 each get a
  "Changed by: ADR 0110" line when the operator accepts this record. The tests
  of `tests/adr0094_search_medium_tests.rs` that expect `invalid_filter` for
  `medium=podcast` change in the same task.
- **The version.** A new response field, new environment variables, a new
  route, a new parameter, new row types and a new `medium` value raise MINOR
  (ADR 0066 §4). The crawler and the node get the version together.
- **The contract guard.** `tests/fixtures/v1-schema-fields.json` and the
  OpenAPI document get `medium_group`, `group`, `medium_groups`, the new row
  types and the new `medium` value. The primary OpenAPI document gets the
  admission route.
- **The suite.** The orchestrator gives a task to each client that shows a
  row as music: the site, HitIt and Studio. The client examines
  `medium_group` (section 6.7). Until then, a read by identity can give a
  podcast row that the client shows as music.

## Verification

Mechanical. Each criterion is a test:

- With no `NODE_MEDIUMS`, the chain, the search answers and the defaults of
  `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` are the values of today.
  `medium=music` gives no publisher feed and no playlist.
- The medium map gives the group of each medium of section 1.1, and no group
  for `video` or for an absent medium.
- A node with `music,podcast` refuses a feed with no `podcast:medium`. The
  reason starts with `[medium_group]`.
- A node with `NODE_MEDIUMS=music` refuses a podcast feed with a reason that
  starts with `[medium_group]`.
- A node with `music,podcast` selects the chain from the medium. A podcast
  feed does not run `medium_music` or `v4v_payment`.
- With `MEDIUM_ADMISSION_PODCAST=list`, the node refuses a podcast whose URL
  is not on the list, and accepts it after `PUT /ingest/admission/podcast`
  adds the URL. A moved feed whose old URL is on the list is accepted.
- `PUT /ingest/admission/podcast` gives the added and the removed URLs. An
  empty list gives status 400 and keeps the stored list. A wrong token gives
  status 403. The community router has no such route.
- The start stops for each condition of sections 2.3, 2.4 and 4.4. A start
  that adds a group after the first group operates.
- **The music views give no podcast row.** A fixture holds music, publisher,
  `musicL` and podcast feeds, with a podcast episode by an author with the
  same name as a music artist. Each music view route of section 5.4 gives the
  same answer as the fixture with no podcast feed.
- On a node with `music,podcast`, `GET /v1/search` with no `type` and no
  `medium` gives no `podcast` or `episode` row. `group=podcast` gives them.
  `medium=music&group=music` gives `400 invalid_filter`.
- Each feed row, track row and search hit gives `medium_group`.
- A feed that changes from `music` to `podcast` and is accepted changes the
  `medium_group` of the feed and of each of its `tracks` rows.
- A community node applies a podcast `FeedUpserted` and writes
  `medium_group` `podcast`. It reads `mediums` from its primary also when
  `PRIMARY_PUBKEY` is set.
- A community node with a stored group set starts with a warning when the
  read of `/node/info` fails. At the first start, with no stored set, a failed
  read stops the start.
- `/node/info` gives `mediums`. A reader of an answer with no `mediums` gets
  the group `music` with `open`. `GET /v1/node/capabilities` gives
  `medium_groups`, and gives `podcast` and `episode` in `entity_types` only on
  a node with the group `podcast`.
- The crawler mode `refresh` on a node with `podcast` `list` reads only the
  group `music`. The mode `podcastindex` with a node of only `music` requests
  only `music`, as today. `prior_medium_gate_skip` does not skip a podcast URL
  on a node with `podcast` `open`. It skips a `video` URL with a reason of
  either prefix, `[medium_music]` or `[medium_group]`.

Visual: none.
