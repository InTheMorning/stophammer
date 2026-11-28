# ADR 0109: Our Podcast Group Holds A Curated List

## Status
Proposed on 2026-11-27. No code is written. It uses
[ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md), which the operator
accepted on 2026-11-28.

On 2026-11-28 the operator asked for a rule-based admission of music podcasts
in place of a curated list. Thus this record waits for the rule-based
admission that the orchestrator writes. The admission source of §1.1 and §2
does not bind a change. A subsequent change of this record follows that
proposal. Until then, no task starts from this record.

On 2026-11-27 the operator decided two points, through the orchestrator
session. The research note
`musicindex-research/research_notes/aggregation/podcastindex-query-practices.md`
records them in its section "Operator choices" (commit `9590529`):

- The suite searches podcasts only in curated stophammer data. The suite
  does not query Podcast Index (PI) or its dump for podcast search. The
  design change below puts that data in the group `podcast` of our one node.
- A podcast on the curated list has a value block or a `podcast:funding` tag.

The same note records the operator answers to the earlier versions of this
record (commits `041aaca` and `16528e5`):

- The list is an OPML file that a third party keeps (section 2).
- A `podcast:funding` tag on one item also qualifies a podcast (section 3.1).
- The scope is audio only.

On 2026-11-27 the operator changed the design in the session of stophammer:

- stophammer is one general program (ADR 0110). Our running node holds the
  groups `music` and `podcast`. This record gives our configuration of the
  group `podcast`, its verifier and its list mode. It
  replaces the separate podcast node of the earlier versions.
- A feed with no `podcast:medium` is refused (ADR 0110 §1.4).
- The node gives no copy of the PI API. Podcast clients read
  `/podcast/v1` (ADR 0110 §6), which keeps more data than the PI format.

The orchestrator examined the earlier versions for gaps (musicindex-research
commits `10fa897`, `556064d` and `f046171`). ADR 0110 gives the result for
each item. Gaps S9 and S10 of `f046171` changed the former section 4.2 of
this record. ADR 0112 holds that section now.

On 2026-11-28 the operator chose, through the orchestrator session, that the
group `podcast` gets its ingest limits before the rule-based admission.
Thus [ADR 0112](0112-the-podcast-ingest-limits-and-the-push-batches.md)
holds the former section 4 and the context of the size of a long podcast.

- Revised: 2026-11-28. Section 4 and its context, alternative and checks
  moved to ADR 0112.
- Bar: crosses repositories (node, crawler and the suite podcast search). An
  agent can make the opposite choice by mistake: accept each podcast, or use
  `v4v_payment` for podcasts.
- Uses:
  - [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) for the groups,
    the admission list, the chain and the read path of each group.
  - [ADR 0082](0082-a-funding-link-is-a-source-link.md) for the funding link.
  - [ADR 0088](0088-a-feed-is-found-by-its-url.md) for the URL lookup.
  - [ADR 0098](0098-a-value-block-keeps-its-type-and-method.md) for the value
    block type.

## Date
2026-11-27

## Context

The crawler already crawls a fixed list. The mode `crawl` reads URLs from a
file, from arguments, from the environment or from stdin
(`stophammer-crawler/src/main.rs:239`). The files
`packaging/systemd/stophammer-crawl.service` and `stophammer-crawl.timer`
exist, but the node and the crawlers operate in Docker Compose
(`docker-compose.yml`). The Compose crawler services have no schedule.

The crawler follows the remote items of a feed only when the feed is
`music`, `publisher` or `musicL` (`stophammer-crawler/src/follow.rs:157`). It
follows an `itunes:new-feed-url` for each medium
(`stophammer-crawler/src/follow.rs:202`).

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

A feed with no `podcast:guid` is invalid (ADR 0074). `video` is in no group,
and a feed with no medium is in no group (ADR 0110 §1), so the node refuses
these feeds. Thus 12 feeds pass. The four feeds with no medium are
Accidentally Interesting, Bowl After Bowl, Millennial Media Offensive and Rare
Encounter. They pass when their publishers add `podcast:medium` `podcast`.

12 of the 19 feeds have a `podcast:valueTimeSplit` in one or more
items.

### The size of a long podcast

ADR 0112 gives the measures of the Bowl After Bowl feed and the push limits
of today.

## Decision

### 1. Our node holds the curated podcasts

1. Our primary has `NODE_MEDIUMS=music,podcast` and
   `MEDIUM_ADMISSION_PODCAST=list` (ADR 0110 §2, §3). Each `/v1` answer stays
   music only.
2. The group `podcast` is audio only. ADR 0110 §1 puts `video` in no group.
   A feed with no `podcast:medium` is refused (ADR 0110 §1.4).
3. Podcast clients read `/podcast/v1` on the host of our node (ADR 0110 §6).
   No second host is necessary.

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
   feed. It follows the `itunes:new-feed-url` of a podcast feed, and the
   recorded move keeps the moved feed admitted (ADR 0110 §3.3).
6. The list mode gets the flag `--every SECONDS`: after a pass, the crawler
   waits that time and starts the next pass. A new Compose service
   `crawler-list-podcast` runs the list mode with `--every 3600` and
   `restart: unless-stopped`, as the service `gossip` runs. Its environment
   file is `packaging/env/crawler-list-podcast.compose.env`, with an
   `.example` file beside the other crawler files.
7. The node gets a new episode at the first pass that ends after the
   publication, when the fetch of the feed succeeds. A podping filter for
   listed feeds is out of scope.
8. A publisher feed is not on the list. ADR 0110 §7.2a accepts a publisher
   feed only when a held music feed names it. Thus a publisher feed that
   lists only podcasts is refused, and `/podcast/v1` gives no publisher row
   (ADR 0110 open point 4).
9. The list mode does not crawl a URL that left the list. Thus ADR 0110 §10
   does not retire its feed. The operator finds the feed with
   `GET /v1/admission/podcast/unlisted` (ADR 0110 §3.9) and retires it by
   hand.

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
3. The default of `VERIFIER_CHAIN_PODCAST` (ADR 0110 §4.4) is
   `content_hash,feed_guid,podcast_support,enclosure_type`. The group selection
   of ADR 0110 §4.1 does the medium check, so the chain needs no medium
   verifier.

### 4. The ingest limits of the group `podcast`

ADR 0112 gives the limits of the group `podcast` and the tasks that end
before them.

### 5. Out of scope

- A podping filter for listed feeds.
- A podcast client in musicindex-lib.
- A copy of the PI API.

## Alternatives Considered

### A separate podcast node

The earlier versions of this record made a node with the scope `podcast`.
The operator wants one general program and one node for our music and our
podcasts (ADR 0110).

### Four PI routes under `/api/1.0/`

The earlier versions gave copies of four PI routes, so that a PI client
needed only a new base URL. The PI format has no place for the hosts with
their roles, the publisher links or the value time splits. The operator
removed the routes. `/podcast/v1` gives these data.

### A podroll as the list

A `podcast:podroll` entry names a feed by its `feedGuid`, and its `feedUrl`
is optional. The operator chose OPML.

### The list state in the crawler

The node must know the list to refuse a podcast that another crawler mode
submits. Thus the node keeps the list, and the crawler keeps none.

### The verifier `v4v_payment` for podcasts

It refuses a podcast with a funding tag and no value block, and a podcast with
a value block on some episodes only. The operator rule accepts both.

## Consequences

- **Our node keeps its music behavior.** `/v1` gives only music. The
  publisher answers change as ADR 0110 §7.9 gives.
- **The version.** A new verifier and the new crawler flags raise MINOR (ADR 0066 §4), in the same release as ADR 0110.
- **No refill pass (ADR 0077).** This record keeps no new value from a feed
  body.
- **The suite.** The podcast search of the suite calls `/podcast/v1/search`
  on our node. The orchestrator owns that change and selects the client.
- **Operator work.** `packaging/env/primary.compose.env` gets the variables of
  section 1.1. The operator starts the service `crawler-list-podcast`
  (section 2.6) after the tasks of ADR 0112.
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
  `value_time_splits` row. `/podcast/v1` gives the episode with the GUIDs of
  the split, and `/v1` does not give the episode.
- A publisher feed that lists only podcasts is refused.
- The crawler parses an OPML list into its URLs and sends them with
  `PUT /ingest/admission/podcast`. It writes the added and the removed URLs of
  the answer. A list read that fails or gives no URL stops the pass and sends
  no set.

Visual: none in stophammer. The podcast search screen of a suite app is a
visual check of that app.
