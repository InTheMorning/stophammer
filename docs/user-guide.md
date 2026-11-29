# User Guide

This guide is the shortest path to understanding what `stophammer` does, who it
is for, and how to use it without reading the whole repo.

## What Stophammer Is

`stophammer` is a quality-gated V4V music index with a small source-layer
exception for container feeds.

It accepts music RSS feeds from crawlers, verifies that they look like real
Podcasting 2.0 music feeds, stores the accepted data in SQLite, and republishes
the accepted mutations as a signed event log.

It is not:

- a general podcast directory
- a web crawler by itself
- a Lightning payment sender
- a generic metadata warehouse for every audio feed on the internet

It is primarily for feeds that declare `podcast:medium=music` and carry usable
V4V payment routes.

It also preserves `publisher` and `musicL` container feeds as source-layer API
data. Those container feeds remain visible in the source-first v1 model, but
they do not produce a separate canonical release/recording layer.

## Who Should Read What

If you are:

- an app developer: start here, then read [API.md](API.md)
- a primary/community operator: start here, then read [operations.md](operations.md)
- a data curator/reviewer: start here, then read [schema-reference.md](schema-reference.md)
- a verifier maintainer: start here, then read [verifier-guide.md](verifier-guide.md)

## The Basic Mental Model

There are three moving parts:

1. Crawlers discover or replay feeds and submit them to a primary node.
2. The primary verifies and stores accepted feeds, then signs resulting events.
3. Community nodes replicate those signed events and serve the same read API.

There are also two practical layers inside the database:

- source-first feed and track rows used by the public API
- preserved source evidence such as links, IDs, contributors, remote items,
  platform claims, enclosure variants, and transcripts

The old canonical release/recording public layer has been retired. Review and
debugging now happen directly against the source-first rows and preserved
evidence.

## Common Roles and Workflows

### I want to run a primary

Read the primary sections in [README.md](../README.md)
and [operations.md](operations.md).

You will need:

- a persistent `DB_PATH`
- a persistent `KEY_PATH`
- `CRAWL_TOKEN`
- `SYNC_TOKEN`
- optional `ADMIN_TOKEN`

The primary:

- accepts `POST /ingest/feed`
- signs accepted events
- fans out sync traffic to community nodes
- serves the full read API

To keep a known-bad feed out of the index, retire it with
`DELETE /v1/feeds/{guid}`, or write a block with `POST /v1/blocks`. The node
checks each block before the verifier chain (ADR 0053 §1). A block stays
until an operator deletes it. `BLOCKED_FEED_GUIDS` and `BLOCKED_FEED_URLS`
seed block rows at the start of the primary. Community nodes get each block
as a signed event and do not run verifiers. The section "A held feed gets a
counted refusal" in [operations.md](operations.md) tells what happens to a
feed over time.

### I want to run a community replica

Read the community sections in [README.md](../README.md)
and [operations.md](operations.md).

You will need:

- `NODE_MODE=community`
- `PRIMARY_URL`
- `NODE_ADDRESS`
- `SYNC_TOKEN`
- a persistent `DB_PATH`
- a persistent `KEY_PATH`

Community nodes do not ingest feeds directly. They replicate signed events from
the primary and serve a read-only version of the API.

### I want to build a client

Start with [API.md](API.md).

The public read surface is source-first:

- `/v1/search`
- `/v1/feeds/recent`
- `/v1/feeds/{guid}`
- `/v1/tracks/{guid}`
- `/v1/publishers`
- `/v1/publishers/{publisher}`

Source endpoints are the main endpoints:

- `/v1/feeds/{guid}`
- `/v1/tracks/{guid}`

Those are useful for provenance, source claims, platform links, and audit views.
Artist information is split between display fields and preserved source
evidence. `release_artist`, `track_artist`, feed images, and track images are
stored directly on feed/track rows. Entity-level npubs from
`podcast:txt purpose="npub"` are exposed through `source_ids`. Contributor
names, roles, `href`, `img`, and row-scoped `npub` attributes from
`podcast:person` are exposed through `source_contributors`. Stophammer does not
currently resolve those rows into a canonical artist or contributor profile.

`GET /v1/feeds/{guid}?include=remote_items,publisher` is the RSS-truth
debug view for publisher relationships. The `publisher` include reports
direction, resolution, and reciprocal validation directly from RSS. Stored
`publisher_text` is the trimmed `itunes:owner` name, with no host exception.
`publisher_feed_title` is the separate derived field for the title of the
named publisher feed. ADR 0049 section 5.

### I want to inspect or repair canonical data

ADR 0032 removed the resolver, backfill and review binaries. Examine the
source state through the HTTP API:

- [operations.md](operations.md)
- [ADR 0032](adr/0032-retire-resolver-and-review-runtime.md)
- [ADR 0034](adr/0034-adopt-rebuild-first-source-first-v1-music-schema.md)

## The Data Model in One Page

The main source entities are:

- `feed`
- `track`
- staged source claims such as links, IDs, contributors, release claims,
  platform claims, enclosure variants, and transcripts

Some compatibility tables still exist internally, especially around artist
credits, but the public v1 API does not expose a canonical
artist/release/recording graph.

For the detailed artist/contributor storage boundary, see
[artist-source-evidence.md](schema/artist-source-evidence.md).

So the general user flow is:

1. discover a source feed or track through search, recency, publisher facets, or
   direct GUID lookup
2. inspect preserved source/platform variants and payment-route evidence
3. inspect source claims if something looks wrong

## Everyday Commands

### Build the main binary

```bash
cargo build --release
./target/release/stophammer
```

### Start a primary locally

```bash
DB_PATH=./stophammer.db \
KEY_PATH=./signing.key \
CRAWL_TOKEN=change-me \
SYNC_TOKEN=change-me \
BIND=127.0.0.1:8008 \
./target/release/stophammer
```

### Inspect the node pubkey

```bash
curl http://127.0.0.1:8008/node/info
```

### Resolver-era maintenance tools

Resolver, backfill, and review binaries were retired. The current source-first
runtime keeps feed, track, and source-claim rows directly in the main node
database and exposes them through the main HTTP API.

For a quick source/search load check:

```bash
FEED_GUID=feed-guid-here ./tests/load_test.sh
FEED_GUID=feed-guid-here SEARCH_QUERY=artist-name ./tests/load_test.sh
```

### Run the strict local quality gate

```bash
cargo fmt -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --tests
```

## Documentation Map

Read next depending on what you need:

- quick architecture and startup: [README.md](../README.md)
- operator deployment and maintenance: [operations.md](operations.md)
- HTTP routes and payloads: [API.md](API.md)
- schema and source-first tables: [schema-reference.md](schema-reference.md)
- verifier chain behavior: [verifier-guide.md](verifier-guide.md)
- architecture history: [docs/adr](adr)
- wiki-style navigation: [wiki/Home.md](wiki/Home.md)
- manpages: [man](../man)
