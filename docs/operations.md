# Operations Manual

This guide covers deploying, configuring, monitoring, and maintaining Stophammer nodes in production.

---

## Environment Variables Reference

### Core

| Variable | Default | Required | Description |
|----------|---------|----------|-------------|
| `NODE_MODE` | `primary` | No | `primary` or `community`. Determines which router and sync behavior the node uses. |
| `DB_PATH` | `stophammer.db` | No | Path to the SQLite database file. Use a persistent volume in Docker. |
| `KEY_PATH` | `signing.key` | No | Path to the ed25519 signing key. Generated on first start if absent. **Back this up.** |
| `BIND` | `0.0.0.0:8008` | No | Socket address to bind. Format: `ip:port`. |
| `CRAWL_TOKEN` | -- | **Yes** (primary) | Shared secret for crawler authentication. Compared in constant time (SHA-256). The node checks it before it reads the database, before `VERIFIER_CHAIN`, and before the content-hash shortcut ([ADR 0051](adr/archive/0051-feed-content-comes-from-its-source-url.md) section 4). The value must not be empty or white space only. The primary node does not start when the value fails this check. |
| `ADMIN_TOKEN` | `""` (empty) | No | Token for write-side admin endpoints (`X-Admin-Token` header). It is not accepted on sync endpoints. |
| `SYNC_TOKEN` | unset | No | Dedicated token for sync endpoints (`GET /sync/events`, `GET /sync/peers`, `POST /sync/register`, `POST /sync/reconcile`) via `X-Sync-Token`. If unset, those sync endpoints return 403. |
| `RUST_LOG` | `stophammer=info` | No | Tracing filter directive. Examples: `stophammer=debug`, `stophammer=trace`, `stophammer::api=debug,stophammer=info`. |

### TLS (ACME / Let's Encrypt)

See [ADR-0019](adr/0019-tls-acme-let-s-encrypt.md) for the full design.

| Variable | Default | Required | Description |
|----------|---------|----------|-------------|
| `TLS_DOMAIN` | unset | No | Domain (or IP) to provision a certificate for. If unset, the node starts in plain HTTP with a log warning. |
| `TLS_ACME_EMAIL` | -- | **Yes** when `TLS_DOMAIN` is set | Contact email registered with Let's Encrypt. |
| `TLS_CERT_PATH` | `./tls/cert.pem` | No | Path to store the provisioned certificate chain. |
| `TLS_KEY_PATH` | `./tls/key.pem` | No | Path to store the certificate private key (written with 0o600 permissions). |
| `TLS_ACME_STAGING` | `false` | No | Set to `true` to use the Let's Encrypt staging environment (for testing). |
| `TLS_ACME_ACCOUNT_PATH` | `./tls/acme-account.json` | No | Path to persist the ACME account credentials across restarts. |
| `TLS_ACME_DIRECTORY_URL` | unset | No | Custom ACME directory URL. Overrides `TLS_ACME_STAGING` when set. Useful for Pebble or other non-Let's-Encrypt test endpoints. |

### Community Mode

| Variable | Default | Required | Description |
|----------|---------|----------|-------------|
| `PRIMARY_URL` | -- | **Yes** (community) | Base URL of the primary node (e.g. `https://primary.example.com:8008`). |
| `PRIMARY_PUBKEY` | auto-discovered | No | Hex-encoded ed25519 pubkey of the primary. If omitted, fetched from `GET {PRIMARY_URL}/node/info` at startup with up to 10 retries. |
| `NODE_ADDRESS` | -- | **Yes** (community) | Publicly reachable URL of this node (e.g. `https://my-node.example.com:8008`). The primary pushes events to `{NODE_ADDRESS}/sync/push`. |
| `POLL_INTERVAL_SECS` | `300` | No | Seconds between fallback poll-loop iterations. |
| `PUSH_TIMEOUT_SECS` | `90` | No | Seconds of push silence before the fallback poll fires. |
| `ALLOW_INSECURE_PUBKEY_DISCOVERY` | `false` | No | Set to `true` to allow pubkey auto-discovery over plain HTTP. **Only for local development/Docker.** Production nodes must use HTTPS or set `PRIMARY_PUBKEY` explicitly. |

### Rate Limiting

| Variable | Default | Description |
|----------|---------|-------------|
| `RATE_LIMIT_RPS` | `50` | Requests per second per IP (token bucket refill rate). |
| `RATE_LIMIT_BURST` | `100` | Maximum burst size per IP. |
| `REQUEST_TIMING_INTERVAL_SECS` | `600` | Seconds between request time summaries. Set to `0` to disable all request timing. Invalid values use the default. |
| `SLOW_REQUEST_MS` | `500` | Slow request limit in milliseconds. Set to `0` to disable slow request lines. Invalid values use the default. |
| `TRUST_PROXY` | `false` | Set to `true` when behind a reverse proxy that sets `X-Real-IP $remote_addr`. The rate limiter then keys each client by `X-Real-IP`. It never reads `X-Forwarded-For`, because the client writes its first value. Set it only when the node listens on loopback. When `false` (default), the key is the TCP peer address. An IPv6 key is its /64 prefix. |

Request time lines contain no IP address, query string, header value or raw path.
Keys contain the method and route pattern, or `unmatched`.
The node excludes `/health`. Times end when the response headers return.
Each summary removes its measurements. Percentiles use fixed time buckets.

### Security

| Variable | Default | Description |
|----------|---------|-------------|
| `CORS_ALLOW_ORIGIN` | `*` (any) | Restrict CORS `Access-Control-Allow-Origin`. Set to a specific origin (e.g. `https://app.example.com`) in production. |

### Tuning

| Variable | Default | Description |
|----------|---------|-------------|
| `VERIFIER_CHAIN` | `content_hash,medium_music,feed_guid,v4v_payment,enclosure_type` | Comma-separated ordered list of quality verifiers to run on ingest. Primary only. `crawl_token` is not a correct name here. The node always checks the crawl token first ([ADR 0051](adr/archive/0051-feed-content-comes-from-its-source-url.md) section 4). `feed_blocklist` is not a chain name ([ADR 0053](adr/0053-a-correction-stays-applied.md) section 2). See the [Verifier Guide](verifier-guide.md). |
| `NODE_MEDIUMS` | `music` | Primary only. Comma-separated list of the medium groups that the node holds, for example `music,podcast`. The groups are `music` and `podcast`. The node stores the set. A later start that removes a group with feeds in the database stops with an error that names [ADR 0110](adr/0110-a-node-holds-a-set-of-medium-groups.md) section 2.2. A name that is not known, a name that occurs twice and an empty list stop the start (section 2.1). A community node stops at start when this variable is set, and it reads the groups of its primary from `GET /node/info` (section 2.3). |
| `MEDIUM_ADMISSION_<GROUP>` | `open` | Primary only. The admission rule of a group, for example `MEDIUM_ADMISSION_PODCAST=list`. The value is `open` or `list` (section 3.1). Any other value stops the start. The variable of a group that `NODE_MEDIUMS` does not hold, or of a group that does not exist, stops the start (section 4.6). |
| `VERIFIER_CHAIN_<GROUP>` | `content_hash,feed_guid,podcast_support,music_podcast,enclosure_type` for `podcast` | Primary only. The verifier chain of a group other than `music`, with the same names as `VERIFIER_CHAIN`. An open `podcast` group needs `music_podcast` ([ADR 0114](adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md) §1.4). `VERIFIER_CHAIN_MUSIC` stops the start, because the chain of `music` is `VERIFIER_CHAIN` (ADR 0110 section 4.6). An unknown verifier stops the start (ADR 0110 section 4.6). |
| `MUSIC_PODCAST_ALLOW_GUIDS` | empty | Primary only. Comma-separated `podcast:guid` values that admit a whole feed under [ADR 0114](adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md) §3.6. |
| `VERIFIER_CHAIN_PUBLISHER` | `feed_guid` | Primary only. The verifier chain for publisher container feeds. A name of a verifier that is not known stops the start (ADR 0110 section 4.6). |
| `BLOCKED_FEED_GUIDS` | empty | Optional comma-separated GUID list. At primary startup, the node seeds a `feed_blocks` row for each value with no existing row ([ADR 0053](adr/0053-a-correction-stays-applied.md) section 2). Removing a value from this list removes no block. The block stays until an operator deletes it through `DELETE /v1/blocks/{block_id}`. |
| `BLOCKED_FEED_URLS` | empty | Optional comma-separated URL list. The node seeds this list by the same procedure as `BLOCKED_FEED_GUIDS`. |
| `CONFIRMING_RELAY_HOSTS` | empty | Optional comma-separated host list. A live item's `podcast:liveValue` link is a confirming relay when its `uri` is an `https` URL on one of these hosts. The host compare does not see a difference between capital and small letters ([ADR 0064](adr/0064-a-live-item-is-an-rss-fact.md) section 3). The node reads this list one time, at start. A primary node and a community node each read it. |
| `MOVE_RETURN_WAIT_SECS` | `60` | Primary only. The wait in seconds after the first return of a feed record to a URL that it left. Each subsequent return doubles the wait. `0` removes each wait ([ADR 0096](adr/0096-the-operator-sets-the-return-cooldown.md)). [ADR 0097](adr/0097-a-feed-read-gives-the-end-of-its-return-wait.md) gives the defaults. The node reads it one time, at start. |
| `MOVE_RETURN_WAIT_LIMIT_SECS` | `3600` | Primary only. The limit of a return wait in seconds ([ADR 0096](adr/0096-the-operator-sets-the-return-cooldown.md)). |
| `MOVE_RETURN_COUNT_RESET_SECS` | `86400` | Primary only. After this many seconds with no return, the count of returns starts again ([ADR 0096](adr/0096-the-operator-sets-the-return-cooldown.md)). |

---

## Startup Modes

## Build and Install

### Build from source

```bash
cargo build --release
./target/release/stophammer
```

The `/node/info` endpoint gives the build values of musicindex ADR 0083: `version`, `git_revision` and `built_at`. `stophammer --version` prints the same values in one line. The `deploy.sh` script and the `Dockerfile` set `STOPHAMMER_GIT_REVISION` and `STOPHAMMER_BUILT_AT` before assembly. When one of the two is not set, `build.rs` reads Git and the clock. When you assemble the binary with no `.git` folder and no `STOPHAMMER_GIT_REVISION`, `git_revision` is null.

### Install a release

Each release gives three roles: `stophammer-indexer`, `stophammer-node` and
`stophammer-crawler`. The
[releases page](https://github.com/InTheMorning/stophammer/releases) holds a
tarball, an Arch package and a Debian package for each role, for x86_64. GHCR
holds an image for each role, for `linux/amd64` and `linux/arm64`.
[ADR 0063](adr/0063-a-release-publishes-role-packages.md) and
[ADR 0105](adr/0105-a-release-publishes-a-debian-package-for-each-role.md) own
this list.

These files describe the deployment assets:

- [docker-compose.yml](../docker-compose.yml)
- [packaging/README.md](../packaging/README.md)
- [packaging/releases/README.md](../packaging/releases/README.md)
- [packaging/systemd](../packaging/systemd)
- [packaging/env](../packaging/env)

Three scripts deploy from a local checkout to one VPS: `deploy.sh`,
`deploy-live-relay.sh` and `deploy-podping-listener.sh`. Each script reads
`VPS`, the SSH target, and `VPS_DIR`, the Stophammer folder on the VPS. It reads
them from the environment, or from `deploy.env` at the repository root. Git
ignores `deploy.env`. Copy [deploy.env.example](../deploy.env.example) to
`deploy.env` and set the values.

`deploy.sh --release` also needs `NODE_URL`, the public address of the primary,
to check `/node/info`. `deploy-live-relay.sh` uses `NODE_URL` for its health
check, and skips the check when no address is set. `GHCR_PREFIX` is optional. Its
default comes from the owner of the `origin` remote.

`deploy-podping-listener.sh` deploys the GHCR image of one commit of
podping-gossipwatcher. Push the commit to `main` of that repository first.
The script waits for the tag `sha-<commit>`, reads its digest and asks before
it changes the VPS. Then it writes the image, pinned by digest, to
`STOPHAMMER_PODPING_IMAGE` in `.env` and starts `podping-listener` and `gossip`
again. The script fails when the listener stopped or restarted in the first
15 seconds.

The default commit is `HEAD` of `../podping-gossipwatcher`. `--commit SHA`
gives a different commit. After the deploy, commit the same image as the
default in `docker-compose.yml`.

### Make a release

`scripts/create-release.sh VERSION` makes a candidate or a release of the three
repositories. It shows its steps and asks before the first change. A second run
with the same VERSION continues after the last completed step.

A VERSION such as `0.18.1-rc.1` is a candidate. The script sets the version in
each `Cargo.toml` and `Cargo.lock`, and pushes `main` of each repository. It
waits for CI, pushes the tags, and waits for the release workflow.

A VERSION such as `0.18.1` promotes the newest candidate of that version (ADR
0065). The script tags the commit of the candidate in each repository, and waits
for the release workflow. It makes no commit.

`./deploy.sh --release VERSION --create --backup` runs the script, and then
deploys the images. ADR 0066 section 4 gives the check that selects the version.
The script does not change `AGENTS.md` and does not write the release notes.

### Deploy a release with Compose

Pin the GHCR images in `.env` adjacent to `docker-compose.yml`, then pull and
restart. This runs the bytes that the release workflow built:

```bash
STOPHAMMER_INDEXER_IMAGE=ghcr.io/inthemorning/stophammer-indexer:0.2.0
STOPHAMMER_CRAWLER_IMAGE=ghcr.io/inthemorning/stophammer-crawler:0.2.0
```

```bash
docker compose pull primary gossip
docker compose up -d --no-build primary gossip
```

`/node/info` gives the commit of the candidate in `git_revision`, and the build
time in `built_at`. A promoted release is the same build as its candidate. The
`info.version` of `/openapi.json` gives the version.

**The source is on GitHub before the deploy (ADR 0131 §3).** The node offers
its source as AGPL-3.0 section 13 requires, and `source` of
`GET /v1/node/capabilities` names it. Thus the commit that runs must be on
GitHub:

1. `--create` pushes `main` and the tags before the deploy.
2. Without `--create`, push the release commit and its tag before the deploy.
   The release workflow builds the images only from a tag on GitHub.
3. A deploy without `--release` builds on your machine. Push that commit before
   a deploy to the public primary. Do not deploy a build with `-dirty`.

After the deploy, run this on your machine. The value must have no `-dirty`,
and the commit must be on GitHub:

```bash
curl -s "${NODE_URL}/node/info" | jq -r .git_revision
```

**Known risk.** `deploy.sh --release` stops `gossip` before `primary` (ADR 0062
section 8). It starts `gossip` again only after `primary` is healthy, because
`gossip` has `depends_on: primary: condition: service_healthy`. The remote script
runs with `set -euo pipefail`. If `primary` is unhealthy after its 12 retries, the
script stops, and `gossip` can stay stopped.

The risk occurred on 2026-12-01 with the candidate 0.25.1-rc.1. The primary
started too slowly, and `gossip` stayed stopped. The log line "opened the
database and ran the migrations" gives the time of the open.

After each release deploy, run this on the host, in the Compose folder:

```bash
docker compose ps --format '{{.Service}} {{.Image}} {{.Status}}'
```

`gossip` must show `Up` on the image of the new version, as `primary` does. If
`gossip` is missing or not `Up`, run `docker compose ps -a` and
`docker compose logs --tail 60 gossip`. When `primary` is healthy, start it with
`docker compose up -d --no-build gossip`.

### Container image

```bash
docker build -t stophammer .
```

If the Docker `buildx` plugin is installed, you can also use:

```bash
docker buildx build --load -t stophammer .
```

### Versioned deployment assets

The repository now ships versioned assets for the three operator roles:

- indexer / primary
- community node
- crawler

Asset roots:

- packaging asset index: [packaging/README.md](../packaging/README.md)
- release assembly layout: [packaging/releases/README.md](../packaging/releases/README.md)
- systemd units: [packaging/systemd](../packaging/systemd)
- env examples: [packaging/env](../packaging/env)
- service users: [packaging/sysusers.d](../packaging/sysusers.d)
- state dirs: [packaging/tmpfiles.d](../packaging/tmpfiles.d)
- production compose skeleton: [docker-compose.yml](../docker-compose.yml)

Release tarballs can be assembled with:

```bash
./scripts/assemble-release.sh
```

To produce the tarballs plus a checksum file suitable for a tagged release:

```bash
./scripts/publish-release.sh
```

To unpack and smoke-check the produced bundles before publishing:

```bash
./scripts/verify-release.sh
```

To build the Arch split packages into `dist/arch/`:

```bash
./scripts/build-arch-packages.sh
```

To verify the built Arch packages before publishing:

```bash
./scripts/verify-arch-packages.sh
```

To build the Debian packages into `dist/deb/` from the role tarballs, and to
verify them, a host needs `dpkg-deb`:

```bash
./scripts/build-deb-packages.sh
./scripts/verify-deb-packages.sh
```

Tagged releases also publish multi-arch OCI images to GHCR for:

- `stophammer-indexer`
- `stophammer-node`
- `stophammer-crawler`

Tagged releases also attach the Arch split packages and an
`SHA256SUMS-arch-<version>.txt` file to the GitHub release. They also attach the
Debian packages and an `SHA256SUMS-deb-<version>.txt` file.

The compose file intentionally uses runnable sample env files:

- [primary.compose.env.example](../packaging/env/primary.compose.env.example)
- [live-relay.compose.env.example](../packaging/env/live-relay.compose.env.example)
- [podping-listener.compose.env.example](../packaging/env/podping-listener.compose.env.example)
- [crawler-gossip.compose.env.example](../packaging/env/crawler-gossip.compose.env.example)
- [crawler-import.compose.env.example](../packaging/env/crawler-import.compose.env.example)
- [crawler-import-wavlake.compose.env.example](../packaging/env/crawler-import-wavlake.compose.env.example)
- [crawler-podcastindex.compose.env.example](../packaging/env/crawler-podcastindex.compose.env.example)

The community template is for a custom Compose service that the root stack does not have:

- [community.compose.env.example](../packaging/env/community.compose.env.example)

The `stophammer-crawler` service uses this template:

- [crawler-feed.compose.env.example](../packaging/env/crawler-feed.compose.env.example)

Copy them into local ignored `*.compose.env` files before using the compose stack.
The default stack has an in-network `podping-listener` service.
It uses the InTheMorning fork of `podping-gossipwatcher`.
The shared `podping-listener-data` volume holds the node key, peer cache and
`archive.db`. The `gossip` service reads the SSE stream at
`http://podping-listener:8089/events`.
One-shot `podping-listener-init` and `crawler-init` services fix named-volume ownership
before the long-running non-root containers start.

The stack publishes `primary` on `127.0.0.1:8008` and `podping-listener` on
`127.0.0.1:8089`. A client outside the host reaches the API only through the
reverse proxy. Set `TRUST_PROXY=true` in `primary.compose.env`, and make the
proxy set `X-Real-IP $remote_addr`. A Compose override file adds to a `ports`
list and does not replace it, so a change of a published port goes in
`docker-compose.yml`.

Each long-running service has `no-new-privileges` and drops each Linux
capability. `primary` and `gossip` also have a read-only root file system, and
write only to `/data` and to a `/tmp` tmpfs. The two init services keep only
`CHOWN`, `DAC_OVERRIDE` and `FOWNER`, which `chown -R` needs. A
`docker compose run --user root` of `primary` must add the same three
capabilities with `--cap-add` to write in `/data`.

**Memory limits.** `primary`, `gossip` and `podping-listener` have `mem_limit`
and `memswap_limit` in `docker-compose.yml`. `memswap_limit` is the total of
memory and swap. The limits count the file cache of the container too. A
service that comes to its limit goes through these steps:

1. The kernel removes file cache, and the service becomes slower.
2. The service uses swap, if `memswap_limit` is more than `mem_limit`.
3. The kernel stops the process, and `restart: unless-stopped` starts it again.

SQLite keeps each complete transaction of a stopped process and removes an
incomplete one. The podping listener reads its limit and restarts itself
before the kernel stops it. A changed limit makes a new container, so the
service restarts one time.

This command gives the process memory (`anon`) and the file cache (`file`) of
the primary in bytes. Only an increase of `anon` that stays can show a leak:

```bash
docker compose exec primary grep -E '^(anon|file) ' /sys/fs/cgroup/memory.stat
```

The node and SQLite use the mimalloc allocator. The image sets
`MIMALLOC_PURGE_DELAY=0`, so the allocator returns free memory immediately.
Keep this value. Without it, a write load used about 50 MiB more memory in a
test, with no better speed.

The listener keeps `ARCHIVE_RETENTION_DAYS` of podpings in `archive.db`, 30 by
default. After an outage, the `gossip` crawler replays the archive from its
cursor. If the cursor is older than the oldest podping that is left, the
crawler stops with an "archive gap" error. So a gossip outage longer than the
retention needs a new start: delete `gossip_state.db` and run a `refresh`
pass. A delete does not shrink `archive.db`. To get the disk space back once,
stop the listener and run `VACUUM` on the file.

**One-shot stophammer-crawler service (ad-hoc feed crawl):**

Run a single feed or set of feeds without defining a separate service:

```bash
docker compose --profile tools run --rm stophammer-crawler feed https://example.com/feed.xml
docker compose --profile tools run --rm stophammer-crawler feed --force https://example.com/feed.xml

# Replay NDJSON corpus without re-fetching
docker compose --profile tools run --rm stophammer-crawler ndjson --input /data/stored-feeds.ndjson

# Backfill new fields (e.g., transcripts) by replaying with --force (bypasses content-hash dedup)
docker compose --profile tools run --rm stophammer-crawler ndjson --input /data/stored-feeds.ndjson --force
```

This uses the tools profile and `stophammer-crawler` service with `entrypoint: ["stophammer-crawler"]`.
Both `CRAWL_TOKEN` and `INGEST_URL` must be set in `crawler-feed.compose.env`.

Container runtime contract:

- `stophammer` image:
  - binaries installed in `/usr/local/bin`
  - working directory `/data`
  - default command `stophammer`
- `stophammer-crawler` image:
  - binary installed in `/usr/local/bin`
  - working directory `/data`
  - default command `stophammer-crawler gossip`
- release automation publishes:
  - `ghcr.io/<owner>/stophammer-indexer`
  - `ghcr.io/<owner>/stophammer-node`
  - `ghcr.io/<owner>/stophammer-crawler`
- the indexer and node images share the same root Dockerfile and differ by
  release target/default role

Both images include `ca-certificates` so HTTPS sync/fetch behavior works without
extra image customization.

Shipped long-running units:

- `stophammer-primary.service`
- `stophammer-community.service`
- `stophammer-gossip.service`

Shipped example one-shot units:

- `stophammer-import.service`, with no timer (ADR 0118)
- `stophammer-podcastindex.service` + `stophammer-podcastindex.timer`
- `stophammer-crawl.service` + `stophammer-crawl.timer`
- `stophammer-refresh.service` + `stophammer-refresh.timer`

The Docker Compose stack also includes a one-shot `import` service. No timer
starts `import` ([ADR 0118](adr/0118-import-runs-on-request.md)). Run it
when you must fetch the full corpus again, for example after a loss of node
data. Edit `crawler-import.compose.env`, then run:

```bash
docker compose run --rm import
```

The Wavlake-specific import pass has its own one-shot service and env file:

```bash
docker compose run --rm import-wavlake
```

The pass over the PodcastIndex music list (ADR 0081) has its own
one-shot service. Follow these steps:

1. Copy `packaging/env/crawler-podcastindex.compose.env.example` to
   `packaging/env/crawler-podcastindex.compose.env`. Put the PodcastIndex
   values of `PODCASTINDEX_API_KEY` and `PODCASTINDEX_API_SECRET` in that
   file. Git ignores it. For systemd, use
   `/etc/stophammer/crawler-podcastindex.env`.
2. Set `PODCASTINDEX_DRY_RUN=1` for the first run. Then run:

   ```bash
   docker compose run --rm podcastindex
   ```

   The dry run sends no URL to the pipeline.
3. Read the report line on standard error. Its form is
   `podcastindex: rows=8601 held=8403 candidates=198 url_differences=2
   waiting=142 sent=56 accepted=56 rejected=0 import_gap=none`. A failed candidate waits 7 days.
4. Remove `PODCASTINDEX_DRY_RUN`, and start the timer
   `stophammer-podcastindex.timer`, or schedule the Compose command. ADR 0081
   §1 gives the interval of 3 hours. A pass must not start while `import`
   runs, because the two modes write `import_state.db`.

The pass counts each feed that a manual `import` run accepted and that the
music list does not hold (ADR 0081 §10). The report line gives the count as
`import_gap`.

The pass also reports each URL difference of ADR 0104 §2. A URL difference is
a list row with the GUID of a node feed and a URL on another host. The report
line gives `url_differences=N`, and the log gives one line for each row. The
table `music_list_url_differences` of `import_state.db` keeps the rows of the
last pass. "Find A Moved Feed" gives the steps for each row.

The `refresh` pass (ADR 0047) runs one time each week (ADR 0104 §1). It reads
each feed of the node, so the node finds each move that an old source
declares. For systemd, start `stophammer-refresh.timer`. It reads
`/etc/stophammer/crawler-feed.env`. For Compose, schedule this command:

```bash
docker compose run --rm stophammer-crawler refresh --feed-cache /data/feed_cache.db --failed-feeds-output /data/refresh_failed_feeds.txt
```

A pass takes some hours. On one pass, the Wavlake albums took approximately 2
hours 46 minutes at the default host delay.

The oneshot import/crawl units are examples only. They are not intended to be
enabled by default in the first packaging milestone.

### Primary Mode (default)

```
NODE_MODE=primary  (or omit — primary is the default)
```

The primary node:
- Accepts `POST /ingest/feed` from crawlers
- Checks the crawl token first, then runs the verifier chain on each submission ([ADR 0051](adr/archive/0051-feed-content-comes-from-its-source-url.md) section 4)
- Signs accepted events with its ed25519 key
- Fans out new events to all registered community nodes via `POST /sync/push`
- Serves the full API (read, write, admin, sync)
- Rejects a submission at the ingest check when its GUID or URL matches a `feed_blocks` row ([ADR 0053](adr/0053-a-correction-stays-applied.md) section 1). A row with a group lets a feed of that group pass ([ADR 0113](adr/0113-a-block-can-apply-to-one-group.md))

**Required env vars:** `CRAWL_TOKEN`

**Crawler deployment boundary:** Crawlers fetch untrusted URLs and should be treated as
an SSRF-exposed tier. Give them outbound access to public feed hosts and
`POST /ingest/feed` on the primary, but avoid broad access to internal services, cloud
metadata endpoints, admin paths, or the primary's signing/admin credentials. The
`CRAWL_TOKEN` only authenticates crawler submissions; it does not harden crawler-side
fetch behavior.

Example blocklist configuration:

```bash
BLOCKED_FEED_GUIDS=27293ad7-c199-5047-8135-a864fb546492,27293ad7-c199-5047-8135-a864fb546491
BLOCKED_FEED_URLS=https://feeds.podcastindex.org/100retro.xml,https://feeds.podcastindex.org/100retro_test.xml
VERIFIER_CHAIN=content_hash,medium_music,feed_guid,v4v_payment,enclosure_type
```

### Community Mode

```
NODE_MODE=community
```

The community node:
- Does NOT accept ingest requests
- Does NOT run verifiers
- Registers its push URL with the primary on startup
- Receives pushed events from the primary and verifies ed25519 signatures
- Falls back to polling if no push arrives within `PUSH_TIMEOUT_SECS`
- Serves the read-only HTTP API (queries, search, sync/events, sync/peers, node/info)
- Exposes `POST /sync/push` for the primary to deliver events

**Required env vars:** `PRIMARY_URL`, `NODE_ADDRESS`

### Startup Sequence (Community)

1. If `PRIMARY_PUBKEY` is not set, fetch the public key of the primary from
   `GET {PRIMARY_URL}/node/info` (at most 10 attempts, at intervals of 2 seconds)
2. Register push URL with the primary via `POST {PRIMARY_URL}/sync/register`
   and sign the registration payload with the community node key. The primary
   requires the submitted URL to end with `/sync/push`, checks that `signed_at`
   is fresh, and verifies same-origin `GET {NODE_ADDRESS}/node/info` returns
   the same `node_pubkey`.
3. Load persisted sync cursor from local DB
4. Enter the push-receive + fallback-poll loop

If `PRIMARY_URL` uses plain HTTP, auto-discovery is rejected unless you either
set `PRIMARY_PUBKEY` explicitly or set `ALLOW_INSECURE_PUBKEY_DISCOVERY=true`
for local development.

---

## TLS Setup

### Tier 1: Domain-based TLS (recommended)

For nodes with a public domain name:

```bash
TLS_DOMAIN=node.example.com \
TLS_ACME_EMAIL=admin@example.com \
CRAWL_TOKEN=secret \
BIND=0.0.0.0:8008 \
./stophammer
```

Requirements:
- Port 80 must be reachable from the public internet (for ACME http-01 challenge)
- DNS A/AAAA record pointing to the server's IP
- The ACME challenge server binds port 80 temporarily during provisioning

On startup, the node:
1. Checks if a valid certificate exists that is not in its renewal window
2. If not, provisions via ACME http-01 (temporary port 80 listener)
3. Starts HTTPS on the `BIND` port
4. Spawns a renewal task that checks every 12 hours. After a renewal, the
   server uses the new certificate with no restart.

The renewal window is the last third of the validity time, and at most 30
days. A 90-day certificate renews when it has fewer than 30 days left.

### Tier 2: IP-based TLS

For nodes with a public IP but no domain. Let's Encrypt supports IP address certificates (6-day validity). Set `TLS_DOMAIN` to the public IP address:

```bash
TLS_DOMAIN=203.0.113.42 \
TLS_ACME_EMAIL=admin@example.com \
CRAWL_TOKEN=secret \
./stophammer
```

A 160-hour certificate renews when it has fewer than 53 hours left, which is
after approximately 4.5 days. The order names the `shortlived` profile when the
ACME server offers it.

### Plain HTTP Fallback

When `TLS_DOMAIN` is not set, the node starts in plain HTTP with a warning:

```
WARN: TLS_DOMAIN not set -- node is serving plain HTTP.
      The admin token, the sync token, and the crawl token are
      transmitted unencrypted.
      Set TLS_DOMAIN and TLS_ACME_EMAIL for production use.
```

Plain HTTP is acceptable only for:
- Local development (`BIND=127.0.0.1:8008`)
- Docker-internal traffic (crawler -> primary on the same compose network)

### Reverse Proxy Alternative

If you prefer nginx or Caddy in front of the node, leave `TLS_DOMAIN` unset and set `TRUST_PROXY=true` so the node reads `X-Real-IP` from the proxy.

Example primary setup behind nginx:

```bash
TRUST_PROXY=true \
CRAWL_TOKEN=secret \
SYNC_TOKEN=change-me \
BIND=127.0.0.1:8008 \
./stophammer
```

Example nginx TLS termination:

```nginx
server {
    listen 80;
    server_name node.example.com;
    return 301 https://$host$request_uri;
}

server {
    listen 443 ssl http2;
    server_name node.example.com;

    ssl_certificate /etc/letsencrypt/live/node.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/node.example.com/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8008;
        proxy_http_version 1.1;

        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto https;
        proxy_set_header X-Forwarded-Host $host;
        proxy_set_header X-Forwarded-Port 443;

        # Useful for server-sent events
        proxy_buffering off;
    }
}
```

Notes:
- Keep `TLS_DOMAIN` unset when nginx terminates TLS.
- Set `TRUST_PROXY=true` so Stophammer uses `X-Real-IP` instead of the
  nginx loopback address for rate limiting. Without it, all clients share one
  rate limit.
- Binding Stophammer to `127.0.0.1:8008` keeps the plain-HTTP upstream private
  to the same host.
- The same pattern works for community nodes; proxy to the community node's
  local `BIND` address instead of the primary.

---

## MusicIndex Live Metadata Relay

The `live-relay` Compose service runs `musicindex-live-relay` from
[Live-Metadata-Relay](https://github.com/InTheMorning/Live-Metadata-Relay). It
serves the Podcasting 2.0 live item routes that broadcasters publish now-playing
value splits to.

### Routes

| Route | Purpose |
| --- | --- |
| `POST /v1/liveitems` | provision a live item; returns a one-time broadcaster token |
| `POST /v1/liveitems/{event_id}/metadata` | publish a live value payload |
| `GET /v1/liveitems/{event_id}/metadata` | the latest payload with its `seq` and `updated_at`; `404` when the event is dead |
| `GET /v1/liveitems/{event_id}/remoteValue` | latest payload for listening apps |
| `GET /v1/liveitems/{event_id}/events` | SSE stream |
| `GET /socket.io/*` | Socket.IO transport |
| `GET /v1/liveitems/health` | relay health |

Use `/v1/liveitems/health`, **not** the top-level `/health`, to check the relay.
On `api.musicindex.org` the top-level route belongs to `primary`, so `/health`
can return 200 while the relay is down.

### Ephemeral And Reserved Live Items

The relay has two classes of live item (relay ADR 0001):

- **Ephemeral.** `POST /v1/liveitems` makes one. It lives in memory only. A
  restart, a recreate or the idle TTL removes it and its broadcaster token.
  Its `event_id` then gives `404`, and an RSS live value link to it is dead.
- **Reserved.** The operator makes one with the relay admin token. The relay
  keeps its identity and its token hash in the SQLite file `STATE_FILE`. A
  restart restores the identity. It does not restore the snapshot, the display
  state or the images. Until the next publish, `remoteValue` gives `{}`.

A reserved item needs two settings:

- `ADMIN_TOKEN` in `packaging/env/live-relay.compose.env`, with the file mode
  `600`.
- A named volume at `/var/lib/musicindex-live-relay`. The VPS adds it in
  `docker-compose.override.yml`, which is not in this repository.
  `deploy-live-relay.sh` refuses a recreate when `ADMIN_TOKEN` is set and the
  volume is missing.

The runbook `docs/runbooks/reserved-live-items.md` of the relay repository has
the procedures to reserve, back up and recover. Do not recreate this service with unrelated
deploys. A recreate removes each ephemeral item.

### Deploy

```bash
./deploy-live-relay.sh
```

Builds a static musl binary from a local Live-Metadata-Relay checkout, ships it
to the VPS, builds the `musicindex-live-relay` stage of `Dockerfile.deploy`
there, sets `STOPHAMMER_LIVE_RELAY_IMAGE` in the remote `.env`, recreates the
service, and verifies `/v1/liveitems/health` through the public URL. It does
not verify when `RELAY_SKIP_VERIFY=1` or when it has no public URL.

Override the source checkout with `RELAY_SRC_DIR=`. The script refuses to run if
that path is not the `musicindex-live-relay` crate, and warns when the checkout
is dirty, since it ships the working tree rather than a named ref.

### Proxy Requirements

The container publishes on `127.0.0.1:8018` only. The front-end proxy needs
`/v1/liveitems`, `/v1/liveitems/`, and `/socket.io/` pointing there; all other
API routes continue to `primary`. The relay's README carries the reference
nginx locations.

Two settings matter beyond a plain `proxy_pass`: `proxy_http_version 1.1` with
`Upgrade`/`Connection` headers for Socket.IO, and `proxy_buffering off` for the
SSE stream. Without them `/health` still returns 200 while live updates stall.

Per-IP rate limiting is the proxy's job. `MAX_CREATES_PER_SEC` in
`packaging/env/live-relay.compose.env` is a global safety bound, not a
per-client limit. CORS is permissive at the relay so browser apps can consume
SSE directly; restrict it at the proxy if you need a stricter origin policy.

### Capacity

Three limits set the number of SSE streams that the relay can serve. Increase
the three limits together.

| Limit | Where | Note |
|---|---|---|
| `MAX_SSE_CONNECTIONS` | `packaging/env/live-relay.compose.env` | Default `1000`. It counts each SSE stream on the relay, for all events: `/events` and `/display/events`. At the limit the relay gives `503 max_sse_connections_reached`. |
| `worker_connections` | The nginx configuration of the host | nginx uses two connections for each proxied stream: one to the listener and one to the relay. |
| Open files (`nofile`) | The limits of the nginx and relay processes | Each connection uses one file descriptor. |

A listener of the private app opens one SSE stream today. With publisher ADR
0009 it opens two. The default thus serves about 1,000 listeners today, and
about 500 after ADR 0009, for all events together. Socket.IO streams do not
count against `MAX_SSE_CONNECTIONS`.

Each SSE location needs `proxy_buffering off` and a `proxy_read_timeout`
longer than the 15-second SSE heartbeat of the relay.

Open checks, recorded 2026-10-06:

- [ ] Read `worker_connections` with `sudo nginx -T | grep worker_`.
- [ ] Read the open-file limit of nginx with
  `cat /proc/$(pgrep -o nginx)/limits | grep 'open files'`.
- [ ] Make sure that each SSE location of the relay has `proxy_buffering off`
  and a `proxy_read_timeout` of more than 15 seconds.
- [ ] Select a value for `MAX_SSE_CONNECTIONS` that the two other limits can
  serve, and set it before a show with a large audience.

---

## Backup and Restore

### What to Back Up

| File | Purpose | Recovery Impact |
|------|---------|-----------------|
| `DB_PATH` (SQLite .db file) | All feeds, tracks, events, peer state | Lose everything; must resync from primary |
| `KEY_PATH` (signing.key) | ed25519 identity | Lose identity; community nodes reject new events |
| `TLS_CERT_PATH`, `TLS_KEY_PATH` | TLS certificate and key | Re-provisioned automatically on next start |
| `TLS_ACME_ACCOUNT_PATH` | ACME account credentials | New account created on next provisioning |
| `FEED_CACHE_DB` (`feed_cache.db`) | Validators and last body of each fetched feed | Loss means that the next pass fetches each body again. No restore is needed. |

### SQLite Backup Procedure

Stophammer uses SQLite in WAL (Write-Ahead Logging) mode. Safe backup options:

**Option 1: Copy while paused (simplest)**

```bash
# Stop the node
systemctl stop stophammer

# Copy the database files
cp stophammer.db stophammer.db.bak
cp stophammer.db-wal stophammer.db.bak-wal 2>/dev/null
cp stophammer.db-shm stophammer.db.bak-shm 2>/dev/null

# Restart
systemctl start stophammer
```

**Option 2: SQLite `.backup` command (online)**

```bash
sqlite3 stophammer.db ".backup /backups/stophammer-$(date +%Y%m%d).db"
```

This uses SQLite's built-in online backup API and is safe to run while the node is serving traffic.

**Option 3: File-system snapshot**

If running on ZFS, Btrfs, or LVM, take a filesystem-level snapshot. This is atomic and safe for WAL-mode SQLite.

### Local backups

`deploy.sh --backup` downloads the backup to `backups/` in the Stophammer
folder of your computer, and it compares the SHA-256 sums. When they are equal,
it keeps the newest three backups there, with the new one. It deletes the older
ones and shows the name of each one. `scripts/store-backup.sh` holds this rule.

- A backup is `stophammer-<UTC stamp>.db` with its `-wal` and `-shm` files. The
  script does not delete a file with a different name.
- If the download or the check fails, the script deletes nothing. The new files
  then stay in `backups/incoming-<UTC stamp>/`, and the backup stays on the VPS.
- To keep a backup with no end date, move its files to `backups/keep/`. The
  script does not read that folder, and it does not count those backups.

Before you do "Remove the repeated events of the log", move the backup from
before that step to `backups/keep/`. Its step 2 gives the command.

### Signing Key Backup

The signing key is critical. If lost, a new key is generated on next start and all existing community nodes will reject events signed by the new key.

```bash
cp signing.key signing.key.bak
# Store off-server (encrypted backup, vault, etc.)
```

### Restore

1. Stop the node
2. Replace `DB_PATH` with the backup
3. Replace `KEY_PATH` with the backed-up signing key
4. Start the node
5. Community nodes will catch up automatically via the fallback poll

---

## Maintenance Utilities

### gen_openapi

Dumps the Stophammer OpenAPI 3.1 document to stdout. Use this to generate a
static `openapi.json` for tooling, CI, or previewing the themed API explorer
without running a live server.

```bash
# Full spec (primary node — includes write/ingest routes)
./target/release/gen_openapi > openapi.json

# Read-only spec (community node — omits write/ingest routes)
./target/release/gen_openapi --readonly > openapi-readonly.json
```

Flags:

| Flag | Description |
|------|-------------|
| `--readonly` | Emit the read-only node spec. Default is the primary (full) spec. |

The live runtime serves one variant:

- `GET /openapi.json` — the full spec on a primary, the read-only spec on a
  community node
- `GET /api` and `GET /api.html` — the API explorer

### Load testing

```bash
FEED_GUID=feed-guid-here ./tests/load_test.sh
FEED_GUID=feed-guid-here SEARCH_QUERY=artist-name ./tests/load_test.sh
```

### Publisher Link Corrective Pass

`stophammer-crawler refresh` reads the feed list of each open group and
`GET /node/publisher-feeds` on the node (ADR 0110 §9.3). The feed list of the
group `music` is `GET /v1/feeds/recent?medium=all`. The mode then runs the
crawl pipeline over that corpus. ADR 0047 owns the mode.
Each feed with no dated item comes after each feed that has one. Before ADR
0047 task 002, the paging stopped at the first such feed. Now a `refresh` pass
reaches the publisher feeds, and it needs no separate list read from the
database.

The pass follows each publisher link that ADR 0049 section 2 describes, and
prints one summary line at the end:

```
publisher links: listed=8249 guid=767 feed_url=7316 unresolved=166
```

`listed` is the total number of listed links. `guid` and `feed_url` are the
links the node resolved, by each of the two methods. `unresolved` is the
number the node could not resolve. Watch `unresolved` across passes. A rise in
that count can show a change in a publisher feed's format.

The Wavlake album fetches took about 2 hours 46 minutes at the default host
delay, on the first pass after the crawler gained this feature. This time is a
measured fact from that one pass, not a guarantee for a later pass.

### Compact the database of the primary

`VACUUM` writes the database again and puts the pages of each table together.
A first request then reads fewer separate parts of the disk. The record is
`docs/reviews/first-request-page-reads.md`. This step is for the Docker Compose
stack. It is not necessary for a correct answer. New rows slowly mix the pages
again, so the step can be of use again after some months.

Use `VACUUM INTO`, which writes a second file while `primary` is stopped. Do
not run a plain `VACUUM` in the container:

| | `VACUUM INTO` and a new file | `VACUUM` in the live database |
| --- | --- | --- |
| Free space | The size of the database | Two times the size: one temporary file and the `-wal` file |
| Temporary file | None | In `/tmp`, which is memory in this container, unless `SQLITE_TMPDIR` names a folder in `/data` |
| API | No answer during the step | Answers reads |
| Writes | None, because `primary` is stopped | Each write waits for the lock and fails after its time limit |
| After a stop | The old file is not changed | SQLite returns to the old state |
| Return | The old file stays until you delete it | Only a backup |

The steps need `sqlite3` in the `primary` image. A release image has it. An
image that `deploy.sh` builds from `Dockerfile.deploy` does not have it.

The API gives no answer from step 2 to step 4. The time depends on the disk:
the step reads the full database two times and writes it one time. Do each
command in the Stophammer folder on the VPS.

1. Show the size of the database and the free disk space. This command changes
   nothing. The free space must be larger than the database and 512 MiB.

   ```bash
   docker compose exec -T primary /bin/sh -c 'ls -l "${DB_PATH:-/data/stophammer.db}"*; df -h /data' </dev/null
   ```

2. Stop `gossip` before `primary` (ADR 0062 section 8).

   ```bash
   docker compose stop gossip
   docker compose stop primary
   ```

3. Write the new file, examine it and put it in the place of the old file. The
   command must show `integrity_check of the new file: ok`, two equal groups of
   row counts, and `DONE`. If it shows `STOP: no database`, do not start
   `primary`, because it makes an empty database. Find the correct path first.
   If it shows a different `STOP`, the old database is in its place. Then go to
   step 4. If it ends with no `STOP` and no `DONE`, do "After an interruption"
   below before step 4.

   ```bash
   docker compose run -T --rm --no-deps --entrypoint /bin/sh primary -c '
       set -eu
       db="${DB_PATH:-/data/stophammer.db}"
       new="$db.vacuum"
       old="$db.before-vacuum"
       [ -s "$db" ] || { echo "STOP: no database at $db"; exit 1; }
       [ ! -e "$new" ] && [ ! -e "$old" ] || { echo "STOP: $new or $old exists"; exit 1; }
       sqlite3 "$db" "PRAGMA wal_checkpoint(TRUNCATE);"
       [ ! -e "$db-shm" ] || { echo "STOP: a process uses the database"; exit 1; }
       size=$(($(wc -c < "$db") / 1024))
       free=$(df -Pk "$(dirname "$db")" | tail -n1 | tr -s " " | cut -d" " -f4)
       echo "database ${size} KiB, free ${free} KiB"
       [ "$free" -gt $((size + 524288)) ] || { echo "STOP: not enough free space"; exit 1; }
       sqlite3 "$db" "VACUUM INTO '\''$new'\'';"
       check=$(sqlite3 "$new" "PRAGMA integrity_check;")
       echo "integrity_check of the new file: $check"
       [ "$check" = ok ] || { rm -f "$new"; echo "STOP: the new file is not correct"; exit 1; }
       count="SELECT (SELECT COUNT(*) FROM feeds), (SELECT COUNT(*) FROM tracks), (SELECT COUNT(*) FROM events), (SELECT COUNT(*) FROM entity_quality), (SELECT COUNT(*) FROM search_entities), (SELECT MAX(version) FROM schema_migrations);"
       before=$(sqlite3 "$db" "$count")
       after=$(sqlite3 "$new" "$count")
       echo "rows before $before, after $after"
       [ "$before" = "$after" ] || { rm -f "$new"; echo "STOP: the row counts are different"; exit 1; }
       for f in "$db-wal" "$db-shm" "$new-wal" "$new-shm" "$new-journal"; do
           [ ! -e "$f" ] || { rm -f "$new"; echo "STOP: $f exists"; exit 1; }
       done
       chmod "$(stat -c %a "$db")" "$new"
       sync
       ln "$db" "$old"
       mv -f "$new" "$db"
       sync
       ls -l "$db"*
       echo "DONE"
   ' </dev/null
   ```

   The container user of `primary` writes the new file, so the owner is
   correct. The command gives the new file the mode of the old file. The old
   file stays as `stophammer.db.before-vacuum`. The command stops if a `-wal` or
   `-shm` file is there, because such a file belongs to the old database or
   shows that a process uses the database.

4. Start `primary` before `gossip`.

   ```bash
   docker compose up -d --no-build primary
   docker compose up -d --no-build gossip
   ```

5. Examine the database that runs. The first line must be `ok`.

   ```bash
   docker compose exec -T primary /bin/sh -c 'sqlite3 -readonly "${DB_PATH:-/data/stophammer.db}" "PRAGMA integrity_check;"; ls -l "${DB_PATH:-/data/stophammer.db}"*' </dev/null
   docker compose logs --no-color --since 10m primary | grep -E "opened the database|ERROR"
   ```

6. Delete the old file only when step 5 is correct and the API answers.

   ```bash
   docker compose exec -T primary /bin/sh -c 'rm -v "${DB_PATH:-/data/stophammer.db}.before-vacuum"' </dev/null
   ```

To go back before step 6, stop the two services as in step 2. Then run this
command and do step 4. It removes each write that came after step 4.

```bash
docker compose run -T --rm --no-deps --entrypoint /bin/sh primary -c '
    set -eu
    db="${DB_PATH:-/data/stophammer.db}"
    old="$db.before-vacuum"
    [ -s "$db" ] && [ -s "$old" ] || { echo "STOP: a file is missing"; exit 1; }
    [ "$(stat -c %i "$db")" != "$(stat -c %i "$old")" ] || { echo "STOP: the two names give one file"; exit 1; }
    sqlite3 "$db" "PRAGMA wal_checkpoint(TRUNCATE);"
    for f in "$db-wal" "$db-shm"; do
        [ ! -e "$f" ] || { echo "STOP: $f exists"; exit 1; }
    done
    mv -f "$old" "$db"
    sync
    ls -l "$db"*
    echo "DONE"
' </dev/null
```

#### After an interruption

If step 3 ends with no `STOP` and no `DONE`, the file `stophammer.db` is
complete: it is the old file or the new file. But `stophammer.db.before-vacuum`
can be a second name of the same file, and then it is not a copy. Run this
command while `primary` is stopped. It deletes an incomplete new file and a
second name. Then do step 4.

```bash
docker compose run -T --rm --no-deps --entrypoint /bin/sh primary -c '
    set -eu
    db="${DB_PATH:-/data/stophammer.db}"
    old="$db.before-vacuum"
    [ -s "$db" ] || { echo "STOP: no database at $db"; exit 1; }
    rm -fv "$db.vacuum" "$db.vacuum-journal" "$db.vacuum.work"*
    if [ -e "$old" ] && [ "$(stat -c %i "$db")" = "$(stat -c %i "$old")" ]; then
        rm -v "$old"
        echo "DONE: the old database is in its place"
    elif [ -e "$old" ]; then
        echo "DONE: the new database is in its place"
    else
        echo "DONE: the old database is in its place"
    fi
' </dev/null
```

#### Remove the repeated events of the log

[ADR 0134](adr/0134-the-log-drops-its-repeated-replace-events.md) owns this
step. It removes the old replace events that repeat the previous event, and it
compacts the database in the same operation. It ran on the primary on
2026-12-23. It is optional on a community node. Use the steps above, with these
changes:

1. In place of step 1, run this check while `primary` runs. It changes nothing.
   It must show `DONE`. If it shows `STOP`, do not stop a service.

   ```bash
   docker compose exec -T primary /bin/sh -c '
       set -eu
       db="${DB_PATH:-/data/stophammer.db}"
       [ -s "$db" ] || { echo "STOP: no database at $db"; exit 1; }
       grep -q remove-repeated-events "$(command -v stophammer)" || { echo "STOP: this version does not have the command"; exit 1; }
       command -v sqlite3 >/dev/null || { echo "STOP: this image does not have sqlite3"; exit 1; }
       for f in "$db.vacuum" "$db.vacuum.work" "$db.before-vacuum"; do
           [ ! -e "$f" ] || { echo "STOP: $f exists"; exit 1; }
       done
       size=$(($(cat "$db" "$db-wal" 2>/dev/null | wc -c) / 1024))
       need=$((3 * size + 524288))
       free=$(df -Pk "$(dirname "$db")" | tail -n1 | tr -s " " | cut -d" " -f4)
       echo "database ${size} KiB, necessary ${need} KiB, free ${free} KiB"
       [ "$free" -gt "$need" ] || { echo "STOP: not enough free space"; exit 1; }
       echo "DONE"
   ' </dev/null
   ```

   The necessary space is for a copy, the `-wal` file of the copy and the new
   file. Each of them is at most approximately as large as the database. An
   earlier version does not know the command, and it starts a node instead.
   Thus the check looks for the command first.

2. Mark the backup from before the removal. It is the only copy of the removed
   events, and it has no end date. The backup that `deploy.sh --backup` made in
   the deploy of this version holds each repeated event, because this version
   makes no new one. If that deploy made no backup, make one first. Run this
   command in the Stophammer folder of the computer that holds `backups/`. It
   moves the newest backup to `backups/keep/`. The command must show the name of
   the correct backup.

   ```bash
   mkdir -p backups/keep
   newest="$(ls backups/stophammer-*Z.db | tail -n 1)"
   mv -nv "$newest"* backups/keep/
   ```

3. Do step 2 of the steps above. It stops `gossip` and `primary`.

4. In place of step 3, run this command. It must show the number of removed
   events, `checks of the new file: ok` and `DONE`. The rules of step 3 for
   `STOP` apply.

   ```bash
   docker compose run -T --rm --no-deps --entrypoint /bin/sh primary -c '
       set -eu
       db="${DB_PATH:-/data/stophammer.db}"
       new="$db.vacuum"
       old="$db.before-vacuum"
       [ -s "$db" ] || { echo "STOP: no database at $db"; exit 1; }
       [ ! -e "$old" ] || { echo "STOP: $old exists"; exit 1; }
       grep -q remove-repeated-events "$(command -v stophammer)" || { echo "STOP: this version does not have the command"; exit 1; }
       stophammer remove-repeated-events "$db" "$new" || { echo "STOP: the command failed"; exit 1; }
       for f in "$db-wal" "$db-shm" "$new-wal" "$new-shm" "$new-journal"; do
           [ ! -e "$f" ] || { rm -f "$new"; echo "STOP: $f exists"; exit 1; }
       done
       chmod "$(stat -c %a "$db")" "$new"
       sync
       ln "$db" "$old"
       mv -f "$new" "$db"
       sync
       ls -l "$db"*
       echo "DONE"
   ' </dev/null
   ```

   The command changes no event of the old file. It writes a copy, removes the
   events there and writes the new file from the copy. Then it compares the
   two files (ADR 0134 §5).

5. Do steps 4 to 6 of the steps above. The way to go back is also the same.

### Fetch Cache

`stophammer-crawler` keeps validators and the last body of each fetched feed
in `feed_cache.db`. ADR 0050 owns the cache. A normal crawl sends no ingest
after a `304` answer, because the node already holds that content. A
`--force` pass submits the kept body after a `304`, the same as after a `200`
answer.

Pass `--no-revalidate` for a host that sends a wrong `ETag`. The flag turns
off the conditional GET for that pass, so each fetch returns a full body. A
batch pass prints one summary line at the end:

```
fetch: ok=N not_modified=N rate_limited=N other=N wasted_200=N
```

`ok` counts `200`, `not_modified` counts `304`, `rate_limited` counts `429`,
and `other` counts each remaining result, including a failed connection.
`wasted_200` counts each `200` answer to a conditional request with a body
that did not change (ADR 0072 §6).

A host that answers `429` gets a longer delay (ADR 0104 §6). Each increase
writes one line, for example `crawl: host wavlake.com answered 429, delay now
3000 ms`. The delay is at most 60 s, and it falls after 20 fetches with no
`429`. Many such lines for one host tell you to set a larger `HOST_DELAY_MS`.

Read the summary line of a pass that runs in a container with this command:

```bash
docker logs <name> 2>&1 | grep '^fetch:'
```

The open question of ADR 0050 is not answered.
[The measurement record](reviews/adr-0050-second-pass-measurement.md) gives
the reason.

### Retired binaries

ADR 0032 removed the resolver, backfill and review binaries. Use the
source-first API:

- [ADR 0032](adr/0032-retire-resolver-and-review-runtime.md)
- [ADR 0034](adr/0034-adopt-rebuild-first-source-first-v1-music-schema.md)

---

## Monitoring

### Key Metrics to Watch

**Disk space (events table)**

A node adds events to the `events` table and changes none. Only the operator step "Remove the repeated events of the log" deletes events (ADR 0134). Each event is ~1-5 KB of JSON. At 10,000 events/day, expect ~10-50 MB/day of growth. Monitor the database file size:

```bash
ls -lh stophammer.db
```

**Sync lag (community nodes)**

Read the pages of `GET /sync/events` on the primary and on the community node. Start with `after_seq=0`. Send each `next_seq` as the next `after_seq` until `has_more` is `false`. Then compare the last `next_seq` values. A large gap indicates the community node is behind.

```bash
# Primary
curl -s -H "X-Sync-Token: $SYNC_TOKEN" \
  'http://primary:8008/sync/events?after_seq=0&limit=1000' | jq '{next_seq, has_more}'

# Community
curl -s -H "X-Sync-Token: $SYNC_TOKEN" \
  'http://community:8009/sync/events?after_seq=0&limit=1000' | jq '{next_seq, has_more}'
```

**Push failures**

Monitor logs for `fanout: push returned non-success` and `fanout: evicted peer from push cache`. Peers are evicted after 10 consecutive push failures.

**Health check**

```bash
curl -f http://localhost:8008/health
```

Returns `ok` with status 200. Use as a liveness probe in Docker, Kubernetes, or systemd.

**Peer status**

```bash
curl -s -H "X-Sync-Token: $SYNC_TOKEN" http://primary:8008/sync/peers | jq
```

Check `last_push_at` timestamps. `last_push_at` is the time of the last push that succeeded. A stale value means that the peer is down or unreachable, or that the primary had no new event.

---

## Disk Sizing Guidance

| Component | Growth Rate | Notes |
|-----------|------------|-------|
| SQLite database | ~1 MB per 1,000 ingested feeds | Includes feeds, tracks, routes, events, search index |
| Events table | ~3 KB per event | A node only adds events. ADR 0134 gives the one removal step |
| WAL file | Up to ~1 MB during writes | Checkpointed automatically by SQLite |
| Signing key | 32 bytes | Static |
| TLS certificates | ~5 KB | Renewed in place |
| Feed cache (`feed_cache.db`) | About 30 MB to 50 MB per 10,000 feeds | The 2026-04-03 snapshot is the source of this estimate |

For a deployment indexing 50,000 music feeds with ~500,000 tracks, expect the database to be 500 MB - 1 GB. The events table will be the largest component over time.

Recommendation: Start with 10 GB of disk. Add monitoring alerts at 80% utilization.

---

## Rolling Restart Procedure

### Single Node

```bash
systemctl restart stophammer
```

The node recovers its sync cursor from the database on startup. No data is lost.

### Primary + Community Network

1. **Restart community nodes first** (in any order). They will reconnect and catch up via fallback poll.
2. **Restart the primary last.** While the primary is down:
   - Community nodes cannot receive pushes
   - After `PUSH_TIMEOUT_SECS` (default 90s), they fall back to polling
   - A community node registers only at its start. The primary keeps its peers in the database, so it pushes to them again after its restart
3. To register a community node again, restart it after the primary is up.

**A code upgrade that adds a signed event type needs this order too.** Deploy
each community node before the primary node sends the new type. An old
community node cannot decode an event type it does not know. `FeedUrlObserved`
is one such type. ADR 0049 section 1 owns it.

### Docker Compose

```bash
# Restart one node at a time
docker compose restart community1
docker compose restart community2
docker compose restart primary
```

The root `docker-compose.yml` has no community service. `community1` and
`community2` are examples of the services of a custom stack.

---

## Common Issues and Fixes

### "CRAWL_TOKEN env var required"

The primary node requires `CRAWL_TOKEN`. Set it:

```bash
CRAWL_TOKEN=your-secret-token ./stophammer
```

### "PRIMARY_URL env var required in community mode"

Community nodes require `PRIMARY_URL` and `NODE_ADDRESS`. Set both:

```bash
NODE_MODE=community \
PRIMARY_URL=https://primary.example.org \
NODE_ADDRESS=https://this-node.example.org \
./stophammer
```

### "FATAL: cannot determine primary node public key"

The community node cannot reach `{PRIMARY_URL}/node/info` after 10 retries. Check:
- Is the primary running?
- Is the URL correct?
- Is there a firewall between the nodes?

Workaround: set `PRIMARY_PUBKEY` explicitly.

### "HTTPS required for pubkey auto-discovery"

Pubkey auto-discovery requires HTTPS to prevent MITM attacks. Either:
- Use an HTTPS `PRIMARY_URL`
- Set `PRIMARY_PUBKEY` explicitly
- For local dev only: `ALLOW_INSECURE_PUBKEY_DISCOVERY=true`

### "admin token not configured on this node"

All admin endpoints return 403 when `ADMIN_TOKEN` is empty. Set `ADMIN_TOKEN` to enable admin operations.

### "SYNC_TOKEN env var is not set" (community node warning)

Community nodes need `SYNC_TOKEN` to authenticate sync reads and writes with
the primary: `GET /sync/events`, `GET /sync/peers`, `POST /sync/register`, and
`POST /sync/reconcile`. `ADMIN_TOKEN` is not accepted on these sync endpoints.

### Push fan-out failures / peer eviction

Peers are evicted from the push cache after 10 consecutive failures. Common causes:
- Community node is down or unreachable
- Firewall blocking the push URL
- Community node's `NODE_ADDRESS` is wrong

Fix: restart the community node. It will re-register on next startup.

### "rate limit exceeded"

The node is returning 429 responses. Increase limits:

```bash
RATE_LIMIT_RPS=100 RATE_LIMIT_BURST=200 ./stophammer
```

Or if behind a proxy, set `TRUST_PROXY=true` and make the proxy set `X-Real-IP $remote_addr`. Then rate limiting uses the real client IP, not the proxy IP.

### Database mutex poisoned

A panic occurred in a database-accessing thread. The node must be restarted. This is a bug -- if reproducible, report it.

### TLS provisioning failed

Check that:
- Port 80 is reachable from the internet (ACME http-01 challenge)
- `TLS_DOMAIN` resolves to this server's IP
- You have not hit Let's Encrypt rate limits (50 certs/domain/week)

Use `TLS_ACME_STAGING=true` for testing to avoid rate limits.

### Search errors

`GET /v1/search` reads `q` as words (ADR 0078 §5). It gives 400 with the message "q has no word" when `q` has no word. The 400 message "invalid search query" is rare. The log line "search query rejected by FTS5" holds the SQLite text.

### Ingest gives `retired_source_conflict`

A retire with no block keeps a hold on the GUID of the record (ADR 0079). Only
the last source URL of the record can bring the GUID back. A new feed for the
GUID from a different URL gets `retired_source_conflict`, and the node writes
no row. The primary logs one warning with `feed_guid`, `held_url`,
`source_url` and `canonical_url`.

To admit the GUID from the new URL, release the hold:

```bash
curl -X DELETE -H "X-Admin-Token: $ADMIN_TOKEN" \
  https://<primary>/v1/retired-source-holds/<feed-guid>
```

The answer is `204` when the node releases the hold, and `404` when the GUID
has no active hold. The node keeps the row with the time of the release, so a
restart does not write the hold again. The release signs no event.

### A held feed gets a counted refusal

The primary counts a refusal only from the held source URL. It counts a feed
with a body when a medium check, admission check, verifier, or publisher check
refuses it. It ignores limits, blocks with no group, invalid crawl tokens, and node errors. A block with a group counts a refusal of a feed that is not in that group.

The first counted refusal keeps the feed and sets `retire_pending: true` in
the answer. A second counted refusal after 24 hours or more retires the feed
with reason `source_refused`, and its answer has no `retire_pending`. The
primary writes a hold and no block. An
accepted body or a `no_change` answer from the source URL clears the timer.

The primary stores the parser error or the node's `reason`, with a maximum of 500 characters (ADR 0138).
`GET /v1/feed-problems` gives this text in `source_answer.error`. A gone answer clears the text.

Time alone does nothing. The primary examines the timer only when a
submission arrives. ADR 0110 §10 owns these rules, and ADR 0053 §1 owns the
block.

| Submission | Feed in the index at this source URL? | Result |
|---|---|---|
| Its GUID or a URL matches a `feed_blocks` row with no group | any | `blocked`. Not counted. The row stays until an operator deletes it |
| Its GUID or a URL matches a `feed_blocks` row with a group, and the medium is not in that group | any | `blocked`. Counted as a refused row below. The row stays until an operator deletes it |
| Its GUID or a URL matches a `feed_blocks` row with a group, and the medium is in that group | any | The row lets the submission continue to the usual checks |
| A body that a medium, admission, verifier or publisher check refuses | no | Refused. Not counted, because no record can retire |
| The same | yes, no timer | Refused. The timer starts, and the answer has `retire_pending: true` |
| The same | yes, first refusal less than 24 hours before | Refused. The first time stays, and the answer has `retire_pending: true` |
| The same | yes, first refusal 24 hours or more before | The feed retires with `source_refused`. The primary writes a hold |
| A body that the node accepts, or a `no_change` answer | yes | The timer is deleted. A later refusal starts a new timer |
| A refusal for a limit, an incorrect crawl token, `retired_source_conflict` or a node error | any | Not counted |
| No body (a gone report) | any | The gone rules of ADR 0067 apply, not this count |
| No body, a `2xx` status and `parse_error` (a report of ADR 0121) | no | `source_not_a_feed_ignored`. Not counted |
| The same | yes | Counted as a refusal, with the reason `source_not_a_feed`. A second counted answer, 24 hours or more after the first, retires the feed with `source_not_a_feed`. The primary writes a hold |

Examples:

- A GUID block allows the group `music`. It blocks a `podcast` submission and
  counts the refusal for a held feed. It lets a `music` or `musicL` submission
  continue to the usual checks.
  To write this row, send `POST /v1/blocks` with `"allowed_group": "music"`.
  To write the two rows of a retirement with a group, send
  `DELETE /v1/feeds/{guid}?block_except_group=music`.
- A feed has a block row with reason `retired`. Its publisher corrects the
  medium. Each crawl still gets `blocked`, and nothing changes after
  24 hours. Delete the row with `DELETE /v1/blocks/{block_id}` to let the
  feed in again.
- A feed in the index changes its medium from `music` to `video` at 09:00.
  The crawl at 09:00 starts the timer. The crawl at 21:00 is refused, and the
  feed stays. The crawl at 09:30 on the next day retires it. When the feed
  declares `music` again and passes the chain, it comes back from its source
  URL.
- The same feed declares `music` again at 20:00, before its second refusal.
  The node accepts the body and deletes the timer. A refusal at 10:00 on the
  next day starts a new timer.

### Ingest warns `move to ... refused`

A record can leave a URL by a move or by an operator relocation. A later body
at that left URL can name the record back. This is a return. ADR 0083 owns the
rule, and `docs/API.md` gives the conditions. A return needs a tag at each end,
and a tag that the current source did not already carry when the record
arrived. A later return can also wait. The record stays at its source URL. The
answer is `source_conflict`, with this warning:

```text
move to <URL> refused: the record left that URL (ADR 0083)
```

A permanent redirect to a left URL during a wait gives an accepted answer with
the same warning. The node applies the body and keeps the source URL.

The primary logs one warning with `feed_guid` and `target_url`.

To end the refusal, use one of these steps:

1. The publisher changes the tag at the current source and names the left URL
   again. The left URL must have a tag that names itself. For a wait, the
   publisher waits for the end of the wait.
2. The operator relocates the record with `PATCH /v1/feeds/{guid}`. The
   relocation keeps each left URL, adds the URL that it leaves, and clears the
   arrival tag and the count of returns.

### Find A Moved Feed

ADR 0104 §5 owns these steps. The `podcastindex` pass keeps the URL
differences of its last pass. To read them on a Compose host, run this command:

```bash
sudo sqlite3 -readonly "$(docker volume inspect stophammer_crawler-data --format '{{.Mountpoint}}')/import_state.db" "SELECT podcastindex_id, feed_guid, node_url, list_url, datetime(pass_at, 'unixepoch') FROM music_list_url_differences ORDER BY feed_guid"
```

The host needs the `sqlite3` program. For systemd, the file is
`/var/lib/stophammer-crawler/import_state.db`.

For each row, do these checks:

1. Fetch the list URL. The feed must declare the same `podcast:guid` as the
   row.
2. Fetch the node URL. It must answer gone, or it must name the list URL.
3. Get a confirmation of the move from the publisher or from the new host.

When each check passes, move the record:

```bash
curl -sS -X PATCH -H "X-Admin-Token: $ADMIN_TOKEN" -H 'Content-Type: application/json' \
  -d '{"feed_url":"<list-url>","reason":"moved: <evidence>"}' \
  -w '\nHTTP %{http_code}\n' https://<primary>/v1/feeds/<feed-guid>
```

The answer must be `HTTP 204`. Then crawl the list URL with the `feed` mode.

A retired record is not in the node feed list. Its list row is a candidate,
and its fetch gets `retired_source_conflict`. To read these rows, run this
command:

```bash
sudo sqlite3 -readonly "$(docker volume inspect stophammer_crawler-data --format '{{.Mountpoint}}')/import_state.db" "SELECT podcastindex_id, feed_url, datetime(last_attempted_at, 'unixepoch') FROM music_list_attempts WHERE outcome_reason LIKE '%retired_source_conflict%' ORDER BY last_attempted_at DESC"
```

For each row, do the same checks. When each check passes, release the hold
("Ingest gives `retired_source_conflict`"). Then crawl the URL of the row with
the `feed` mode.

### Search index rebuild at the first start

The first open after the release of ADR 0078 replaces `search_index` and fills
it from the source tables. The log line "db: replaced the search index with the
text columns of ADR 0078" gives the feed count and the time. A second open
does not rebuild the index.
