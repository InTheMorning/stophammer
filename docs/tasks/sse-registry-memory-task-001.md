# SSE Registry Memory Task 001: No Listener, No Stored Event

Owner: [ADR 0037](../adr/0037-defer-public-sse-route.md) for the internal
registry, and [ADR 0034](../adr/0034-adopt-rebuild-first-source-first-v1-music-schema.md)
§11 for its keys. This file records a defect correction and changes no
decision. The request is the orchestrator message of 2026-12-30.

Repository: `stophammer`, branch `main`.

## Defect

`SseRegistry` made a channel and a replay buffer for each feed that got an
event. No code removed them. Only a limit of 10,000 feeds applied, with no
limit in bytes. No public route reads the registry (ADR 0037), so no client
could use this memory.

A weekly `refresh` writes an event for most feeds, because `last_build_date`
changes. Thus the registry filled at each refresh and kept the memory until a
restart of the node.

## Correction

- The registry is in `src/sse.rs`. It makes a channel only for a feed that a
  listener subscribes to. It drops an event for each other feed.
- A feed that loses its last listener keeps its channel and its replay buffer
  for a minimum of 5 minutes. A client that connects again in that time gets the
  events that it missed.
- All replay buffers together have a limit of 16 MiB, `MAX_SSE_REPLAY_BYTES`.
  The size is an estimate of the memory. A feed with no listener loses its
  oldest events first.
- The limits of 100 events for each feed and of 10,000 feeds stay.

The three services `primary`, `gossip` and `podping-listener` have a memory
limit in `docker-compose.yml`. [The operations guide](../operations.md),
"Memory limits", gives the effect of a limit.

## Measurement

The 13,473 events of 2026-12-20 (UTC), the day of a weekly refresh, from a
database backup. The test program counts the bytes that the registry
allocates. It does not count the overhead of the allocator.

| State | Feeds in the registry | Memory |
| --- | --- | --- |
| Before, no listener | 8,602 | 435.7 MiB |
| After, no listener | 0 | 0 MiB |
| After, a listener on each feed, replay buffers only | 8,602 | 12.3 MiB |

An empty channel uses about 29 KB, which the last row does not count.

Operator choice: no ADR. The correction is in one module and changes no
decision. The request of 2026-12-30 gives the three rules of the correction.
The session selected 5 minutes and 16 MiB.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Registry | extend | `src/sse.rs` | It moves from `src/api.rs`, which exports the two names again. |
| Publish functions | extend | `src/api.rs` | `publish_events_to_sse` makes no frame for a feed that the registry does not track. |
| Service limits | extend | `docker-compose.yml` | Compose applies the two limits to a container. |

## Acceptance Criteria

Mechanical:

- `events_for_feeds_with_no_listener_store_nothing`: events for 10,100 feeds
  with no listener leave 0 feeds and 0 bytes.
- `the_replay_buffers_have_a_total_byte_limit`: the limit applies after each
  event, also with a listener on each feed.
- `a_listener_that_comes_back_in_time_gets_the_events_it_missed`.
- `a_feed_with_no_listener_is_removed_after_the_retention`.
- `a_feed_with_a_listener_is_never_removed_as_idle`.
- `the_byte_limit_takes_the_frames_of_a_feed_with_no_listener_first`.

Manual, open until a candidate with this change runs on the primary:

- The process memory of the primary does not increase by some hundred MiB at
  a weekly refresh and stay there. A test cannot prove this, because the result
  depends on the live node. The operations guide gives the command.

## Open Points

- **The writes of the `gossip` crawler.** A changed feed body goes to
  `feed_cache.db` two times, first as the body and then with the node answer.
  A measurement gave disk writes of 5.2 to 5.6 times the compressed size. Each
  podping also saves the stream position in a transaction of its own, with
  12 KiB of writes. A correction writes the body and the answer in one update,
  and saves the position less often. The orchestrator put this work off on
  2026-12-30. The code is in `stophammer-crawler`, in `src/feed_cache.rs`,
  `src/crawl.rs` and `src/modes/gossip.rs`.
- **The channels of a future public route.** 10,000 feeds with a listener use
  about 275 MiB for empty channels. The change that adds a public route
  (ADR 0037) must examine `SSE_CHANNEL_CAPACITY` and the limit of feeds.
