# User Guide

This guide describes Stophammer and gives links for each task.

## What Stophammer Is

Stophammer accepts RSS feeds from crawlers, checks them and stores accepted data in SQLite.
The primary signs events for accepted changes.

- `music` admits feeds with `podcast:medium=music` and a `podcast:value` payment route that passes validation on each item.
- `podcast` admits audio podcasts by their known songs. `music_podcast` shows all episodes, selected episodes, or refuses the feed. An allow list can accept all episodes of a feed. [ADR 0114](adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md) gives the rule.

In the group `podcast`, the `podcast_support` verifier accepts a `podcast:value` block that passes validation or a `podcast:funding` tag.
Stophammer also keeps `publisher` and `musicL` container feeds.
`publisher` means publisher by default, with no host exception (archived ADR 0049 §5).
`publisher_text` is the trimmed `itunes:owner` name.
`publisher_feed_title` is the derived title of a named publisher feed.
Track rows inherit the publisher in `tracks.publisher`.

## Who Should Read What

- App developers: read [API.md](API.md).
- Node operators: read [operations.md](operations.md).
- Data reviewers: read [schema-reference.md](schema-reference.md).
- Verifier maintainers: read [verifier-guide.md](verifier-guide.md).

## The Basic Mental Model

1. Crawlers find or replay feeds and submit them to a primary node.
2. The primary checks and stores accepted feeds and signs events.
3. Community nodes replicate signed events and serve read requests.

A node can hold the `music` and `podcast` groups.
The read path `/v1` gives `music` rows. `/podcast/v1` gives `podcast` rows and only shown episodes.
Each path gives only rows of its group.
The database keeps feed and track rows and source data such as links, IDs, contributors and transcripts.

## Common Roles and Workflows

### I want to run a primary

Read [README.md](../README.md) and [operations.md](operations.md).
Set `NODE_MEDIUMS` to select the groups. The default is `music`.
Set `MEDIUM_ADMISSION_<GROUP>` to `open` or `list` for each group.
Each group has a verifier chain and ingest limits. The operations guide gives the settings.

The settings are:

- `DB_PATH` and `KEY_PATH` on storage that keeps data after a restart.
- `CRAWL_TOKEN` and `SYNC_TOKEN`.
- `ADMIN_TOKEN`, if necessary.

The primary accepts `POST /ingest/feed`, signs events and sends them to community nodes.
To remove a feed, use `DELETE /v1/feeds/{guid}`.
To block a feed, use `POST /v1/blocks`.
The primary checks blocks before the verifier chain (ADR 0053 §1).
See [operations.md](operations.md) for block settings and counted refusals.

### I want to run a community replica

Read [README.md](../README.md) and [operations.md](operations.md).
A community node gets its groups from its primary. Do not set `NODE_MEDIUMS` on a community node.

The settings are:

- `NODE_MODE=community`, `PRIMARY_URL`, `NODE_ADDRESS` and `SYNC_TOKEN`.
- `DB_PATH` and `KEY_PATH` on storage that keeps data after a restart.

The community node replicates signed events and serves read requests.

### I want to build a client

Read [API.md](API.md). Read `mediums` from `GET /node/info` to find the groups of the node.
Use `/v1` for `music` and `/podcast/v1` for `podcast`.

`GET /v1/feeds/{guid}?include=remote_items,publisher` gives RSS data for publisher links.
The `publisher` include gives direction, resolution and reciprocal validation from RSS.
The API also gives source claims, platform links and contributor data.

The feed and track rows hold `release_artist`, `track_artist` and the images.
`source_ids` gives each npub from `podcast:txt purpose="npub"`.
`source_contributors` gives the name, role, `href`, `img` and `npub` of each `podcast:person`.
Stophammer does not make one artist or contributor profile from these rows.

## The Data Model in One Page

The source entities include `feed`, `track` and source claims.
Source claims include links, IDs, contributors, release claims, platform claims, enclosure variants and transcripts.
See [artist-source-evidence.md](schema/artist-source-evidence.md) for artist and contributor storage.

1. Find a feed or track through search, recent feeds, publisher facets or a GUID.
2. Examine the source data and payment routes.
3. Examine source claims when the data is incorrect.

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

### Run a load check

```bash
FEED_GUID=feed-guid-here ./tests/load_test.sh
FEED_GUID=feed-guid-here SEARCH_QUERY=artist-name ./tests/load_test.sh
```

### Run the strict local quality gate

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Documentation Map

- Introduction and startup: [README.md](../README.md)
- User guide: [docs/user-guide.md](user-guide.md)
- Deployment and maintenance: [docs/operations.md](operations.md)
- HTTP API: [docs/API.md](API.md)
- Runtime API explorer: `GET /api`, with `GET /openapi.json`
- Schema: [docs/schema-reference.md](schema-reference.md)
- Verifiers: [docs/verifier-guide.md](verifier-guide.md)
- Publisher links: [docs/publisher-links-guide.md](publisher-links-guide.md)
- Security guidelines: [docs/security-guidelines.md](security-guidelines.md)
- Manual: [man/stophammer.1](../man/stophammer.1)
- Index of decisions: [docs/adr/README.md](adr/README.md)
