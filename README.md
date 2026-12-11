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

Stophammer is an index of V4V (Value-for-Value) music.
It accepts RSS feeds from crawlers and examines each feed before it stores it.
A primary node signs an event for each accepted change. Community nodes copy these events and answer read requests.

A node holds one or two medium groups:

- `music` admits a feed with `podcast:medium=music` when each item has a payment route that passes validation. An item without a `podcast:value` block of its own uses the feed-level block. A feed with no items needs a feed-level block that passes validation.
- `podcast` admits an audio podcast by the songs that it plays. The `music_podcast` verifier shows all episodes or selected episodes, or it refuses the feed. An allow list can admit all episodes of a feed. [ADR 0114](docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md) gives the rule.

In the group `podcast`, the `podcast_support` verifier also needs a `podcast:value` block that passes validation or a `podcast:funding` tag.
Stophammer also keeps `publisher` feeds and `musicL` playlist feeds.

The node keeps each raw source value: feed and track rows, links, IDs, contributors, remote items, enclosure variants and transcripts.
[The user guide](docs/user-guide.md) describes the data model.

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
- The node does not trust a crawler. It examines each feed that a crawler sends.

## Repositories

Stophammer has three Git repositories. Each one is a separate Cargo crate.

| Directory | Repository | Purpose |
|---|---|---|
| `./` | [stophammer](https://github.com/InTheMorning/stophammer) | The node: ingest, signed events, sync and the read API |
| `./stophammer-crawler/` | [stophammer-crawler](https://github.com/InTheMorning/stophammer-crawler) | The crawler. [Its README](https://github.com/InTheMorning/stophammer-crawler/blob/main/README.md) gives its modes and settings |
| `./stophammer-parser/` | [stophammer-parser](https://github.com/InTheMorning/stophammer-parser) | The RSS parser. [Its README](https://github.com/InTheMorning/stophammer-parser/blob/main/README.md) gives its use |

The node reads the parser as a Git dependency at a fixed revision.
The crawler reads the parser from the directory `../stophammer-parser`.
To build the crawler, clone the two repositories into these directories:

```bash
git clone https://github.com/InTheMorning/stophammer-crawler stophammer-crawler
git clone https://github.com/InTheMorning/stophammer-parser stophammer-parser
```

The units in `packaging/systemd/` start the crawler passes. [docs/operations.md](docs/operations.md) lists the units and their timers.

## Build From Source

```bash
cargo build --release
```

Local commands:

```bash
CRAWL_TOKEN=change-me ./target/release/stophammer
NODE_MODE=community PRIMARY_URL=https://primary.example.org NODE_ADDRESS=https://node.example.org ./target/release/stophammer
```

A primary does not start without `CRAWL_TOKEN`. A community node does not start without `PRIMARY_URL` and `NODE_ADDRESS`.
Without `PRIMARY_PUBKEY`, a community node gets the public key from `GET {PRIMARY_URL}/node/info`. This discovery needs an `https` URL, or `ALLOW_INSECURE_PUBKEY_DISCOVERY=true` for local work.

CI runs these checks:

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
cargo deny check advisories
```

## Container Images

Build the indexer image and the node image.
The indexer image runs a primary. The node image sets `NODE_MODE=community` and runs a community node.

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
- `podcastindex` (tools profile, one pass of the PodcastIndex music list)
- `stophammer-crawler` (tools profile, one-shot feed crawl)

The services `import`, `import-wavlake` and `podcastindex` are also in the tools profile.
The services `crawler-init` and `podping-listener-init` set the owner of the data volumes.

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

Set these values in `packaging/env/primary.compose.env`. The example file has them as comments. The primary does not start without `CRAWL_TOKEN`.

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

This build does not make the relay binary. It copies a prebuilt binary `musicindex-live-relay` from the root of the repository.
[`deploy-live-relay.sh`](deploy-live-relay.sh) makes that binary as a static musl binary.

It publishes on the host loopback at `127.0.0.1:8018`, so that a front-end
proxy can connect to it. A recreate removes each ephemeral live item and its broadcaster token.
A reserved live item survives when `ADMIN_TOKEN` is set and a volume holds
`/var/lib/musicindex-live-relay`. See `docs/operations.md`. Deploy prebuilt binaries
with `deploy-live-relay.sh`. The source is in
[Live-Metadata-Relay](https://github.com/InTheMorning/Live-Metadata-Relay).

Optional bundled crawler services.
The `podcastindex` service needs `PODCASTINDEX_API_KEY` and `PODCASTINDEX_API_SECRET` from your PodcastIndex account in `packaging/env/crawler-podcastindex.compose.env`.

```bash
docker compose up -d podping-listener gossip
docker compose run --rm import
docker compose run --rm import-wavlake
docker compose run --rm podcastindex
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
