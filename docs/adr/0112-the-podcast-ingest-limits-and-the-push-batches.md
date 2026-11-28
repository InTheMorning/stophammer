# ADR 0112: The Podcast Ingest Limits And The Push Batches

## Status
Proposed on 2026-11-28. No code is written. The operator decides the
acceptance.

On 2026-11-28 the operator chose, through the orchestrator session, that the
group `podcast` gets its own ingest limits before the rule-based admission.
This record takes §4 out of
[ADR 0109](0109-our-podcast-group-holds-a-curated-list.md), which stays
Proposed. It keeps the values of ADR 0109 §4. A check of the code found two
defects in the push rules of ADR 0109 §4.2. Section 3 gives the corrected
rules. The Context shows the code.

- Bar: crosses repositories (the node and the crawler) and crosses modules
  (the ingest, the push of the primary and the apply of a community node).
- Uses:
  - [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §4.5. It states
    that the record of a group gives the limits of that group.
  - [ADR 0009](0009-community-node-mode.md) for the push and the poll of a
    community node.

## Date
2026-11-28

## Context

### The size of a long podcast

On 2026-11-27 the ADR 0109 session parsed the Bowl After Bowl feed
(`https://feed.bowlafterbowl.com/feed.xml`) with `stophammer-parse`:

| Measure | Value | Limit of today |
|---|---|---|
| RSS body | 5.76 MB | 16 MiB in the crawler (`MAX_FEED_BODY_BYTES`, `stophammer-crawler/src/crawl.rs:281`) |
| Items | 469 | 500 for each ingest (`MAX_TRACKS_PER_INGEST`, `src/api.rs:630`) |
| Ingest JSON | 3.97 MB | 2 MiB (`MAX_BODY_BYTES`, `src/api.rs:626`) |

- `podcast_namespace` is 1.45 MB of the JSON. The node does not read it:
  `IngestFeedData` in `src/ingest.rs` has no such field.
- The crawler sends it. The crawler sends the parser output as `feed_data`,
  and the parser fills `podcast_namespace` for each feed
  (`stophammer-parser/src/engine.rs:154`). It skips the field only when the
  value is `None` (`stophammer-parser/src/types.rs:116`).
- Without `podcast_namespace`, the JSON is 2.52 MB. That is larger than
  2 MiB.
- The comment of `MAX_BODY_BYTES` gives its basis: "a feed with ~200
  tracks".
- A weekly podcast passes 500 items after about ten years.

On 2026-11-28 this session fetched the feed again: 5,756,605 bytes and 469
items. The feed has a `podcast:value` block and no `podcast:medium` tag.

### The push to community nodes

The primary sends the events of each write to each peer in one
`POST /sync/push`. Each write starts its own push task with `tokio::spawn`
(`src/api.rs:4160`, and eight more calls in `src/api.rs`). The community
push route accepts 1,000 events (`MAX_PUSH_EVENTS`, `src/community.rs:54`)
and 2 MiB (`MAX_PUSH_BODY_BYTES`, `src/community.rs:57`). After 10
consecutive failures (`MAX_PEER_FAILURES`, `src/db.rs:6800`), the primary
removes the peer from its push list.

The first ingest of a long podcast makes more than 1,000 events or more than
2 MiB. Today the community node refuses that push, and the primary counts a
failure.

A community node keeps one cursor: the largest seq that it applied
(`src/apply.rs:519-523`, `src/db.rs:6788`). Two push tasks can arrive in an
incorrect sequence. When a later push arrives first, the cursor moves past the
events of the earlier push. If the earlier push then fails, the poll starts
after the cursor, and the community node does not get those events. This is
a defect of today. The risk increases when one ingest makes many batches.

The poll (`GET /sync/events`) does not identify the peer. Each community node
sends the same `SYNC_TOKEN` (`src/api.rs:4188`). Thus the primary cannot know
when one peer polls. ADR 0109 §4.2 asked the primary to send no later batch
"until the peer polls". That rule cannot be built.

The poll gives 500 events in each page (`src/community.rs:514`). The
community node reads the response with no size limit (`src/community.rs:527`).

A community node rebuilds the search rows of a feed after each
`TrackUpserted` (`src/apply.rs:130`, `src/db.rs:1727`). A feed of N items then
costs about N² track writes on each community node. For 469 items, that is
about 110,000 writes.

## Decision

### 1. The limits of the group `podcast`

The group `podcast` has a maximum ingest size of 16 MiB and a maximum of
5,000 items. These are the values of ADR 0110 §4.5 for this group.

- 16 MiB is the maximum RSS body of the crawler. The ingest JSON is smaller
  than its RSS body when the crawler sends no `podcast_namespace`.
- The group `music` keeps 2 MiB and 500 items (ADR 0110 §4.5).
- The values are constants in the group table of the node. Open point 1
  asks if an environment variable must set them.

### 2. The crawler sends no `podcast_namespace`

The crawler sends no `podcast_namespace` in an ingest request. The node does
not read the field. The crawler keeps the parser output for its other uses.

### 3. The primary pushes in ordered batches

1. The primary divides the events of one write into push batches. Each batch
   has 1,000 events or less and a body of 2 MiB or less.
2. The primary keeps one push queue for each peer. It sends the batches of a
   peer one at a time, in the sequence of the event log. This replaces the
   separate push task of each write.
3. Each push gives `prev_seq`: the seq of the event before its first event.
4. A community node refuses a push with status 409 when `prev_seq` is larger
   than its cursor. A push with a `prev_seq` equal to or smaller than its
   cursor is applied, and the apply skips each event that it already holds,
   as today. The primary does not count a 409 as a peer failure.
5. After a failed batch or a 409, the primary drops the remaining batches of
   that write for that peer. The poll of the community node fills the gap.
   The next write gives a new push, and step 4 refuses it until the poll
   reaches it.
6. The primary does not push one event with a body larger than 2 MiB. It
   stops the push before that event, and the community node gets the event
   through its poll. The poll has no response size limit
   (`src/community.rs:527`).

Steps 4 and 5 correct ADR 0109 §4.2:
- ADR 0109 refused each `prev_seq` that is not the cursor. A push that comes
  after a poll then gets a 409 with no need. Step 4 refuses only a gap.
- ADR 0109 waited for the poll of the peer. Step 5 needs no peer identity.

### 4. A community node rebuilds the search rows one time for each batch

A community node rebuilds the search rows of a feed one time for each feed in
each applied batch. It does not rebuild them after each `TrackUpserted`. A
batch is one push or one page of `/sync/events`. A community node does not
know where one write ends, so the batch is the unit.

### 5. The sequence of the work

Sections 2, 3 and 4 end before the node gets the limits of section 1. A
release with the limits and without the batches sends pushes that each
community node refuses.

## Open points

1. **The values are constants.** Recommended choice, recorded as open: the
   values of section 1 are constants in the group table, with no environment
   variable. An operator changes them through a record and a release. The
   operator decides at the acceptance.

## Alternatives Considered

### The music limits for podcasts

2 MiB and 500 items have no incident for music. They refuse Bowl After Bowl
today, and a weekly podcast passes 500 items after about ten years.

### A larger community push limit

A larger push body for each community node delays the defect but does not
correct it. A feed with 5,000 items stays larger than each fixed push limit
that a small node can hold in memory. The order defect stays.

### Push only a notice, and let each peer poll

Each community node then polls after each write. This adds a request for
each write and each peer, and it removes the fast path of today.

## Consequences

- **Bowl After Bowl does not enter with this record alone.** The feed has no
  `podcast:medium` tag (Context), so ADR 0110 §1.4 refuses it. The node also
  holds the group `podcast` only when the operator sets
  `NODE_MEDIUMS=music,podcast`, and the admission of that group waits for
  the rule-based admission. This record makes the size of the feed fit.
- **Our node keeps its music behavior.** `NODE_MEDIUMS` stays unset, and the
  limits of `music` do not change.
- **A community node of an earlier release.** It ignores `prev_seq` and
  applies each push, as today. The batches still keep each push in its
  limits. The release notes tell community nodes to upgrade.
- **The version.** The push field `prev_seq` and the batches raise MINOR
  (ADR 0066 §4).
- **The ADR 0110 tasks.** Task 003 gets the values of section 1 from this
  record when the operator accepts it. Task 011 does sections 2 to 4.

## Verification

Mechanical. Each criterion is a test:

- A podcast ingest with 501 items and 3 MB of JSON is accepted. A podcast
  ingest with 5,001 items gives status 400. A podcast body larger than
  16 MiB gives status 413.
- The ingest request of the crawler has no `podcast_namespace`.
- The first ingest of a podcast with 5,000 items and 16 MiB of JSON gives
  push batches of 2 MiB or less, with 1,000 events or less. A community node
  applies each batch with status 200. The primary counts no peer failure.
- Two writes push to one peer in the sequence of the event log.
- A push with a `prev_seq` larger than the cursor gets status 409, and the
  primary counts no failure. The community node gets each event through its
  poll. A push with a `prev_seq` smaller than the cursor is applied.
- An event larger than 2 MiB is not pushed. The community node gets it
  through its poll.
- A community node that applies one batch with N items of one feed rebuilds
  the search rows of the feed one time.
