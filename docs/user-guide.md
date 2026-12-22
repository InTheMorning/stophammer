# User Guide

This guide tells what Stophammer is and how its parts work together.
It gives the first steps for each type of user, and links to the reference documents.

## What Stophammer Is

Stophammer is an index of V4V (Value-for-Value) music.
It accepts RSS feeds from crawlers and examines each feed before it stores it.
It stores the accepted data in SQLite.

A node holds one or two medium groups:

- `music` admits a feed with `podcast:medium=music` or `musicL` when each item has a `podcast:value` payment route that passes validation. An item with no route of its own uses the feed-level route. A feed with no items needs a feed-level route that passes validation.
- `podcast` admits an audio podcast by the songs that it plays. The `music_podcast` verifier shows all episodes or selected episodes, or it refuses the feed. An allow list can admit all episodes of a feed. [ADR 0114](adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md) gives the rule.

In the group `podcast`, the `podcast_support` verifier also needs a `podcast:value` block that passes validation or a `podcast:funding` tag.

Stophammer also keeps two types of container feed:

- A `publisher` feed lists the albums of one publisher or artist. [The publisher links guide](publisher-links-guide.md) tells a feed author how to write these links.
- A `musicL` feed is a playlist. Search gives it as a `playlist` row.

## Who Should Read What

| Reader | Document |
|---|---|
| A developer of a client app | [API.md](API.md), and the section [Build a client](#build-a-client) |
| An operator of a node | [operations.md](operations.md) |
| A reviewer of stored data | [schema-reference.md](schema-reference.md) |
| A maintainer of a verifier | [verifier-guide.md](verifier-guide.md) |
| An author of a feed | [publisher-links-guide.md](publisher-links-guide.md) |

## How Stophammer Works

```text
[crawler] -> POST /ingest/feed -> [primary] -> POST /sync/push -> [community nodes]
```

1. A crawler finds a feed, fetches it and sends it to the primary node.
2. The primary runs its verifier chain on the feed. A verifier is one check, for example the check of the payment route.
3. The primary stores an accepted feed and signs an event for each change.
4. The primary sends each signed event to the community nodes.
5. A community node examines the signature of each event, applies the event and answers read requests.

A crawler is an independent program. [The crawler README](https://github.com/InTheMorning/stophammer-crawler/blob/main/README.md) gives its modes.

Each group has its own read path:

- `/v1` gives the rows of `music`. `/music/v1` gives the same answers.
- `/podcast/v1` gives the rows of `podcast`. It gives only the shown episodes.

A path gives only the rows of its group.

## The Data Model

The data has these types:

- A **feed** is one RSS feed, usually one album.
- A **track** is one item of a feed. The node identifies a track by its feed GUID and its track GUID.
- A **live item** is a `podcast:liveItem` of a feed. `GET /v1/live-items` lists them.
- A **source claim** is a value that the node read from the RSS of a feed or a track. Source claims include links, IDs, contributors, release claims, platform claims, enclosure variants and transcripts.

Stophammer keeps each raw source value ([ADR 0025](adr/0025-source-claims-and-canonical-music-layers.md)).
It does not make one artist profile or one contributor profile from these values.
A client can connect the values itself.
[artist-source-evidence.md](schema/artist-source-evidence.md) tells how the node stores artist data and contributor data.

The feed and track rows give the most frequent values directly:

- `release_artist` and `track_artist` give the artist names.
- `publisher_text` gives the trimmed `itunes:owner` name.
- `publisher_feed_title` gives the title of the feed that this feed names as its publisher. It is null when the node cannot find that feed.

A request with `include=` adds these values:

- `include=source_ids` adds `source_ids`. It gives each npub from `podcast:txt purpose="npub"`.
- `include=source_contributors` adds `source_contributors`. It gives the name, role, `href`, `img` and `npub` of each `podcast:person`.

When a feed changes its GUID, a read of the previous GUID gives `404` with `superseded_by`.
`superseded_by` gives the new GUID.

## Common Tasks

### Run a primary node

Read [README.md](../README.md) and [operations.md](operations.md) first.

Set these values:

- `DB_PATH` and `KEY_PATH`. Put the two files on storage that keeps data after a restart.
- `CRAWL_TOKEN`. A crawler sends this token with each feed. The primary does not start without it.
- `SYNC_TOKEN`. A community node sends this token. Without it, the sync routes give `403`.
- `ADMIN_TOKEN`, if you use the admin routes.
- `NODE_MEDIUMS`, to select the groups. The default is `music`.
- `MEDIUM_ADMISSION_<GROUP>`, to set `open` or `list` for each group. The default is `open`.

Each group has a verifier chain and ingest limits.
[The environment variables reference](operations.md#environment-variables-reference) gives each setting.

Back up the signing key. Community nodes identify the primary by its public key.

The admin routes need the `X-Admin-Token` header:

- `DELETE /v1/feeds/{guid}` retires a feed. By default, it also blocks the feed GUID and the feed URL.
- `POST /v1/blocks` blocks one feed GUID or one feed URL.
- `GET /v1/blocks` lists the blocks. `DELETE /v1/blocks/{block_id}` removes one block.

The primary examines the blocks before the verifier chain (ADR 0053 §1).
[operations.md](operations.md) gives the block settings and the counted refusals.

### Run a community node

Read [README.md](../README.md) and [operations.md](operations.md) first.

Set these values:

- `NODE_MODE=community`.
- `PRIMARY_URL`, the URL of the primary.
- `NODE_ADDRESS`, the public URL of this node. The primary sends events to this URL.
- `SYNC_TOKEN`, the same token as the primary.
- `PRIMARY_PUBKEY`, if `PRIMARY_URL` does not use HTTPS. With HTTPS, the node can read the key from the primary.
- `DB_PATH` and `KEY_PATH`, on storage that keeps data after a restart.

Do not set `NODE_MEDIUMS` on a community node. If you set it, the node does not start.
A community node reads its groups from its primary.

### Build a client

Read [API.md](API.md). Open `GET /api` on a node to try each read route.
`GET /openapi.json` gives the OpenAPI document.

Do these steps first:

1. Read `mediums` from `GET /node/info` to find the groups of the node.
2. Read `GET /v1/node/capabilities` to find the features of the node. Send a list filter only when `list_filters` names it.
3. Use `/v1` for `music` and `/podcast/v1` for `podcast`.

Each list answer has the fields `data`, `pagination` and `meta`.
To get the next page, send `pagination.cursor` as `cursor`, with the same parameters.
The `include` parameter adds data to a row, for example `include=payment_routes`.
Each read route is public. The node limits each IP address to 50 requests each second, with a burst of 100.

These routes are frequently necessary:

| Task | Route |
|---|---|
| Search feeds, tracks or publishers | `GET /v1/search?q=...` |
| List the newest feeds | `GET /v1/feeds/recent` |
| List the newest tracks | `GET /v1/recent-tracks` |
| Read one feed | `GET /v1/feeds/{guid}` |
| Read one track | `GET /v1/feeds/{guid}/tracks/{track_guid}` |
| Read a maximum of 100 tracks in one request | `POST /v1/track-batch` |
| List the tracks of an artist name | `GET /v1/tracks?artist=...` |
| List the live items | `GET /v1/live-items` |
| List the hosts of the feeds | `GET /v1/hosts` |

`GET /v1/feeds/{guid}?include=remote_items,publisher` gives the publisher links from the RSS.
The `publisher` include gives the direction of each link, its resolution and its two-way check.

## Commands

### Build the node

```bash
cargo build --release
```

### Start a primary on your computer

```bash
DB_PATH=./stophammer.db \
KEY_PATH=./signing.key \
CRAWL_TOKEN=change-me \
SYNC_TOKEN=change-me \
BIND=127.0.0.1:8008 \
./target/release/stophammer
```

The node makes `signing.key` at the first start.

### Examine the node

```bash
curl http://127.0.0.1:8008/node/info
```

The answer gives the public key, the revision, the build time and the groups of the node.

### Read data

```bash
curl 'http://127.0.0.1:8008/v1/feeds/recent?limit=5'
curl 'http://127.0.0.1:8008/v1/search?q=guitar&type=track'
```

### Run a load test

The load test needs the `hey` program.

```bash
FEED_GUID=feed-guid-here ./tests/load_test.sh
FEED_GUID=feed-guid-here SEARCH_QUERY=artist-name ./tests/load_test.sh
```

### Run the gate before a commit

CI runs these checks.

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
cargo deny check advisories
```

## Documentation Map

- Introduction and startup: [README.md](../README.md)
- User guide: [docs/user-guide.md](user-guide.md)
- Deployment and maintenance: [docs/operations.md](operations.md)
- HTTP API: [docs/API.md](API.md)
- API explorer of a node: `GET /api`, with `GET /openapi.json`
- Schema: [docs/schema-reference.md](schema-reference.md)
- Verifiers: [docs/verifier-guide.md](verifier-guide.md)
- Publisher links: [docs/publisher-links-guide.md](publisher-links-guide.md)
- Crawler: [stophammer-crawler README](https://github.com/InTheMorning/stophammer-crawler/blob/main/README.md)
- Security guidelines: [docs/security-guidelines.md](security-guidelines.md)
- Manual: [man/stophammer.1](../man/stophammer.1)
- Index of decisions: [docs/adr/README.md](adr/README.md)
