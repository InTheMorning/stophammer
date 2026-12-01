# ADR 0117: A Temporary Redirect Target Is Not Recorded

## Status
Accepted on 2026-12-01 by the operator. Release 0.25.1 holds the code.
On 2026-12-01, with candidate 0.25.1-rc.4 in production, a crawl of the
Bandzoogle feed got a `200` through a new signed target. The node accepted
it and added no URL observation.

On 2026-12-01 the orchestrator session reported that feed
`c75ecbc8-b61c-42f9-a178-5cb4f3419171` stored a signed S3 URL as its
`feed_url`. The operator asked for a review and this record on the same day.
An independent ChatGPT review (`gpt-6-astra`, effort `high`) examined the
rule before the code. Section 4 gives its findings and the decision on each
one.

- Bar: crosses modules and repositories (the ingest handler, the verifier
  chain, the signed events and the crawler fetch cache) and opposite choice
  by mistake (a new recording path can take `canonical_url` again).
- Changes: archived [ADR 0049](archive/0049-publisher-relationships-are-rss-facts.md)
  §1. The node observes `canonical_url` only when it is the recorded URL of
  section 1.
- Uses:
  - [ADR 0052](0052-a-source-moves-its-own-feed.md) §2: a `302` or `307`
    hop is delivery only.
  - Archived [ADR 0051](archive/0051-feed-content-comes-from-its-source-url.md)
    for the classification of a submission.
  - Archived [ADR 0058](archive/0058-a-copy-of-a-feed-is-public.md) for the
    copy rows.
  - [ADR 0050](0050-the-crawler-revalidates-a-feed.md) for the fetch cache
    of the crawler.

## Date
2026-12-01

## Context

- The crawler follows each redirect itself. It sends the node three values.
  `source_url` is the URL that it requested. `canonical_url` is the URL at
  the end of the chain. `redirects` gives the status of each hop.
- A Bandzoogle feed answers `303` with a presigned S3 URL. The S3 URL holds
  a temporary AWS credential (`X-Amz-Security-Token`) and expires after
  some hours. Each fetch gives a new S3 URL.
- ADR 0052 §2 makes a `302` or `307` hop delivery only, but only for a move
  of a known record. Before this record, the node used `canonical_url` for
  each redirect type in these paths:
  - The `feed_url` of a GUID that is new to the node.
  - The URL observation of ADR 0049 §1, with a signed `FeedUrlObserved`
    event.
  - The copy row of ADR 0058, with a signed `FeedCopyObserved` event.
  - The node crawl cache, which the `content_hash` verifier reads to give
    `no_change`.
- Thus each crawl of such a feed signed a new event with a temporary
  credential and added a new observation row. The verifier did not find
  the last hash.
  A mirror behind such a redirect also added a new copy row for each crawl.
  The limit is 20 rows for each GUID.
- The backup of 2026-11-30 has 12,788 observations and 391 copy rows. No
  observation and no copy URL has a signature parameter. 1,947 observations
  are not the `feed_url` of their feed. A remote item names 483 of these
  URLs. Only 5 items resolve through an observation and through no GUID.
  The backup does not give which observations came from a temporary hop.

## Decision

### 1. The node records the recorded URL of a delivery

The rule covers each status that is not `301` or `308`, for example `302`,
`303` and `307`.

The recorded URL of a delivery is `canonical_url` when each hop is `301` or
`308`, or when the list of hops is empty. Otherwise it is `source_url`.
`IngestFeedRequest::recorded_url` gives it.

The node uses the recorded URL in these four paths:

1. The `feed_url` of a GUID that is new to the node.
2. The URL observation. The node also observes `source_url`, as before.
3. The copy row of a mirror. The node records a second copy row for
   `source_url` only when `source_url` is not the recorded URL.
4. The node crawl cache: the write after an ingest and the read of the
   `content_hash` verifier.

An empty list of hops keeps `canonical_url`, because a crawler from before
ADR 0052 sends no list.

### 2. The other paths keep the real URLs

These paths do not change, because each one makes a decision and records no
URL as an identity of the feed:

- The classification of a submission (ADR 0051, ADR 0106) compares both
  URLs with the stored source URL. With the recorded URL, a delivery from an
  old URL with a `302` to the stored source URL becomes a mirror, and the
  update stops.
- A URL block, a retired source and a source gone answer (ADR 0067) check
  the URLs as before.
- The permanent redirect trigger, the self link trigger and the
  `itunes:new-feed-url` trigger of ADR 0052 decide a move as before.
- A source platform claim takes `canonical_url`. The node makes a claim
  only for a known platform host, and its wire value `extraction_path` is
  `request.canonical_url`.
- The log lines of the ingest handler give both URLs.

### 3. The crawler fetch cache keeps the recorded URL

After a `200`, the fetch cache of the crawler keeps `canonical_url` as
`final_url` only when each hop is `301` or `308`. After a `302`, `303` or
`307` hop it keeps the requested URL.

A later `304` and an `ndjson` replay send the kept URL with no hops. The
node then takes the kept URL as the recorded URL. Thus the cache must not
keep a temporary target.

### 4. The findings of the independent review

The review agreed with sections 1 and 3. Each finding has a decision:

- The `ndjson` replay and the `304` path send a kept target with no hops.
  Section 3 corrects the cause.
- The node crawl cache and the `content_hash` verifier must change together.
  Section 1 item 4.
- The classification must keep both URLs. Section 2.
- The two copy calls must compare `source_url` with the recorded URL.
  Section 1 item 3.
- A platform claim and the log lines keep the target. Section 2 and the open
  points.
- Do not remove the query of a URL, and do not use a list of signature
  parameters. A query can tell two feeds apart, and a list cannot give a
  stable URL. This record uses neither.

## Consequences

- A URL that the node received only through a temporary hop is no longer a
  lookup alias. The crawler requests each URL that a feed lists, so the
  node observes that URL as `source_url` when the crawler fetches it.
- The rows and the events that exist do not change. A signed event cannot be
  removed.
- On 2026-12-01, before the deploy, the operator corrected the `feed_url`
  of feed `c75ecbc8-b61c-42f9-a178-5cb4f3419171` with the admin patch
  (ADR 0058 §5). The observation of its source URL gave the value.
- A fetch cache row that keeps a temporary target stays until the next `200`
  of that URL writes the row again.
- The requested URL itself can hold a credential. This record does not
  change that case.

### Open Points

1. A platform host that answers `302` to a second platform URL gives a claim
   with the target. No case is known.
2. The log lines give a signed target in full. The logs are local to the
   host.

## Guards

- `tests/adr0117_recorded_url_tests.rs` checks section 1 with six cases.
  Four cases send a new feed through a `302`, a `303`, a `307` and a `301`
  hop.
  One case sends the same body through a new signed target. One case sends
  a mirror through a `302` hop.
- The crawler test `the_cache_keeps_the_source_url_after_a_temporary_hop`
  in `stophammer-crawler/src/crawl.rs` checks section 3.
- `tests/adr0049_url_observation_tests.rs` checks that a delivery with no
  hops observes both URLs.
