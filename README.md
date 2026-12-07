# Stophammer

Stophammer is a quality-gated V4V index for the `music` and `podcast` medium groups.

## Documentation

- Introduction and startup: [README.md](README.md)
- User guide: [docs/user-guide.md](docs/user-guide.md)
- Deployment and maintenance: [docs/operations.md](docs/operations.md)
- HTTP API: [docs/API.md](docs/API.md)
- Runtime API explorer: `GET /api`, with `GET /openapi.json`
- Schema: [docs/schema-reference.md](docs/schema-reference.md)
- Verifiers: [docs/verifier-guide.md](docs/verifier-guide.md)
- Publisher links: [docs/publisher-links-guide.md](docs/publisher-links-guide.md)
- Security guidelines: [docs/security-guidelines.md](docs/security-guidelines.md)
- Manual: [man/stophammer.1](man/stophammer.1)
- Index of decisions: [docs/adr/README.md](docs/adr/README.md)

## What Stophammer Is

Stophammer accepts RSS feeds from crawlers and checks them before it stores them.

- `music` admits feeds with `podcast:medium=music` and a `podcast:value` payment route that passes validation on each item.
- `podcast` admits audio podcasts by their known songs. `music_podcast` shows all episodes, selected episodes, or refuses the feed. An allow list can accept all episodes of a feed. [ADR 0114](docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md) gives the rule.

In the group `podcast`, the `podcast_support` verifier accepts a `podcast:value` block that passes validation or a `podcast:funding` tag.
Stophammer also keeps `publisher` and `musicL` container feeds.

The public model keeps feed and track rows and their source claims, links, IDs, remote items, enclosure variants and transcripts.

- `publisher` means publisher by default, with no host exception (archived ADR 0049 §5, which tests enforce).
- `publisher_text` is the trimmed `itunes:owner` name.
- `publisher_feed_title` is the derived title of a named publisher feed.
- Track rows inherit the publisher in `tracks.publisher`.

`NODE_MEDIUMS` sets the groups of a primary. The default is `music`.
Each group has an admission rule, a verifier chain and ingest limits. See [docs/operations.md](docs/operations.md).

## Architecture

```text
[crawler] -> POST /ingest/feed -> [primary] -> POST /sync/push -> [community nodes]
                                   ^
                              verifier chain
                              signs events
```

- Primary nodes ingest feeds, run verifiers, write SQLite, and sign events.
- Community nodes replicate the signed event log and serve read APIs.
- Crawlers are external untrusted processes. This repo does not schedule them.

The crawler runtime and importer live in the
[stophammer-crawler](stophammer-crawler/README.md) package directory, which is
also published as a release artifact.

## Build From Source

```bash
cargo build --release
```

Local commands:

```bash
./target/release/stophammer
NODE_MODE=community ./target/release/stophammer
```

CI runs these checks:

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Container Images

Build the indexer image and the node image:

```bash
docker buildx build --load --target stophammer-indexer -t stophammer-indexer .
docker buildx build --load --target stophammer-node -t stophammer-node .
```

If `buildx` is unavailable:

```bash
docker build --target stophammer-indexer -t stophammer-indexer .
docker build --target stophammer-node -t stophammer-node .
```

## Reference Compose Stack

The root [docker-compose.yml](docker-compose.yml) defines the current packaged stack:

- `primary`
- `live-relay` (MusicIndex live metadata relay)
- `podping-listener`
- `gossip`
- `import`
- `import-wavlake`
- `stophammer-crawler` (tools profile, one-shot feed crawl)

Copy the sample env files you actually use:

```bash
cp packaging/env/primary.compose.env.example packaging/env/primary.compose.env
cp packaging/env/live-relay.compose.env.example packaging/env/live-relay.compose.env
cp packaging/env/podping-listener.compose.env.example packaging/env/podping-listener.compose.env
cp packaging/env/crawler-feed.compose.env.example packaging/env/crawler-feed.compose.env
cp packaging/env/crawler-gossip.compose.env.example packaging/env/crawler-gossip.compose.env
cp packaging/env/crawler-import.compose.env.example packaging/env/crawler-import.compose.env
cp packaging/env/crawler-import-wavlake.compose.env.example packaging/env/crawler-import-wavlake.compose.env
cp packaging/env/crawler-podcastindex.compose.env.example packaging/env/crawler-podcastindex.compose.env
```

Primary configuration usually needs:

```bash
CRAWL_TOKEN=change-me
SYNC_TOKEN=change-me-too
ADMIN_TOKEN=optional-admin-token
```

Start the primary:

```bash
docker compose up -d --build primary
```

The MusicIndex live metadata relay, which serves `/v1/liveitems/*`:

```bash
docker compose up -d --build live-relay
```

It publishes on the host loopback at `127.0.0.1:8018`, so that a front-end
proxy can connect to it. A recreate removes each ephemeral live item and its broadcaster token.
A reserved live item survives when `ADMIN_TOKEN` is set and a volume holds
`/var/lib/musicindex-live-relay`. See `docs/operations.md`. Deploy prebuilt binaries
with [`deploy-live-relay.sh`](deploy-live-relay.sh). The source is in
[Live-Metadata-Relay](https://github.com/InTheMorning/Live-Metadata-Relay).

Optional bundled crawler services:

```bash
docker compose up -d podping-listener gossip
docker compose run --rm import
docker compose run --rm import-wavlake
docker compose --profile tools run --rm stophammer-crawler feed https://example.com/feed.xml
```

## Persistent Data

Keep these paths on storage that keeps data after a restart:

- `DB_PATH` for `stophammer.db`
- `KEY_PATH` for the node signing key

Keep the signing key to keep the node identity. Community nodes verify pushed events against that key.

## Community Nodes

Community nodes:

- do not ingest feeds
- do not use verifiers
- do not sign feed events

They read their groups from the primary. They replicate signed events and serve the read API from the local database.

## Current Public API Shape

`/v1` gives `music` rows. `/podcast/v1` gives `podcast` rows and only shown episodes.
Each path gives only rows of its group.

`GET /node/info` gives the groups in `mediums`.
`GET /api` gives the API explorer. `GET /openapi.json` gives its schema.
See [docs/API.md](docs/API.md) for routes and payloads.
