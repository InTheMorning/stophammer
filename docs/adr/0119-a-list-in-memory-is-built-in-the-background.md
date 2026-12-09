# ADR 0119: A List In Memory Is Built In The Background

## Status
Accepted on 2026-12-02 by the operator. musicindex.org requests 34 and 35.

- Bar: opposite choice by mistake. ADR 0099 item 36 tells a read to build
  the artist list and to wait for a build. ADR 0102 §6 tells the node to
  store no result. Without this record, an agent can keep a client read on
  the build path.
- Changes: [ADR 0099](archive/0099-the-lists-and-their-rows.md) item 36 and its
  invariant of the age of the artist list.
- Changes: [ADR 0102](0102-a-publisher-view-shows-its-playlists.md) §6, the
  last paragraph.
- Changed by: [ADR 0123](0123-a-search-can-hold-only-exclusions.md) §3,
  for §1. Accepted on 2026-12-03. The node keeps the host list of
  `GET /v1/hosts` as a third list in memory.
- Changed by: [ADR 0124](0124-a-search-filters-publisher-feeds-by-role.md) §4,
  for §1. Accepted on 2026-12-05. The copy of the artist list keeps the role
  set of each publisher feed, and the search reads it.
- Changed by: [ADR 0126](0126-the-lists-and-their-rows.md) items 56 and 59,
  for §2. Accepted on 2026-12-09. A read of a list with a filter also reads
  the index rows of the filter.
- Uses: ADR 0004 for the event log. Each change of a list row writes an
  event, so the highest `seq` tells when a copy is stale.

## Date
2026-12-02

## Context

- `GET /v1/feeds/playlist-publishers` (ADR 0102 §6) computes the confirmed
  links of each candidate feed at each read. On 2026-12-02 the first read
  took 2.3 to 2.9 s on the live node, and the next reads took 0.15 to 0.4 s
  (musicindex.org request 34). The website waits for this read on the
  Playlists browse.
- `GET /v1/artist-names` and `GET /v1/feeds/by-name?artist_key=` read the
  copy in memory of ADR 0099 item 36. When the copy is stale, the read of a
  client builds the list again and waits for the build. On 2026-12-02 one
  such read took 713 ms in Chromium (musicindex.org request 35).
- In both cases a client read does the work of a write. The work is the same
  for each client, so the node can do it one time, before a client asks.

## Decision

### 1. A list in memory has one copy for each group

The node keeps two lists in memory:

- The artist list of ADR 0099 items 29 to 37.
- The full sorted row set of `GET /v1/feeds/playlist-publishers`, with the
  rules of ADR 0102 §6. A request selects its page from the copy with
  `cursor` and `limit`.

Each copy records the highest `seq` of the event log at the start of its
build. When the highest `seq` changes, the copy is stale.

### 2. A client read does not build a copy that exists

A read uses the current copy, also when the copy is stale. It reads no row
of the list. Only the first read of a group after a start of the node, before
the first build ends, builds the copy and waits for it.

### 3. A background task builds a stale copy again

A task of the node reads the highest `seq` of the event log each second.
When a copy is stale, the task builds it again and then replaces the old
copy. During the build, a read gets the old copy.

- The task builds each copy at most one time in each 30 seconds. A copy can
  thus be older than the last change by 30 seconds. Add one interval of the
  task and the time of one build to this age.
- Only one build of a copy runs at a time.
- At a start, the task builds each copy of each held group at once.
- A primary node and a community node run the same task.

The node stores no derived table for either list.

## Alternatives Considered

### One SQL query for the playlist publisher rows

Request 34 names this option. A row gives the link facts of the `publisher`
view (ADR 0099 items 14 and 15) and the confirmed links of ADR 0102 §1.
These come from Rust functions that the other reads also use. A second
version of the rule in SQL can give a different value from the `publisher`
view. Rejected.

### A read that starts a build in the background

A stale read gives the old copy and starts a build. The copy then changes
only after a read. After a quiet hour, the first read gives a list that is
one hour old. Rejected.

### A build after each write, from the write path

The node writes events from several paths: ingest, the admin routes and the
push of a community node. Each path would need a call. A path that misses
the call leaves a stale copy. The `seq` of the event log covers each path.
Rejected.

## Consequences

- No client read waits for a build of a list after the first build.
- While changes arrive, the node builds the artist list about one time in
  30 seconds, also when no client reads it. On 2026-12-02 one read that
  built the list took 350 ms with curl. This record infers from that time
  a cost of about 1 percent of one CPU core.
- A test that writes and then reads a list again calls the build of §3
  directly. A test does not wait for the task.

## Guards

`tests/adr0070_artist_list_tests.rs` and
`tests/adr0102_playlist_publishers_route_tests.rs` prove these rules:

- A read of a stale copy gives the old copy and builds nothing (§2).
- A build of a stale copy replaces it, and a read then gives the change (§3).
- A build before the end of 30 seconds does not replace the copy (§3).
- A first read with no copy builds the copy (§2).

No test proves the interval of the task or the start of the task. The manual
check: after a deploy, the log of the node gives one build line for each
copy of each held group.
