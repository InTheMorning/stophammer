# stophammer-crawler

This bundle runs the Stophammer crawler.
The crawler fetches feeds and sends them to a primary node.

Contents:

- `bin/stophammer-crawler`, the crawler.
- The systemd units and timers in `systemd/`.
- An environment file for each unit in `env/`.
- The `sysusers.d` and `tmpfiles.d` files.

| Unit | Start |
|---|---|
| `stophammer-gossip.service` | Always on. It reads the podping stream. |
| `stophammer-podcastindex.service` | `stophammer-podcastindex.timer`, each 3 hours |
| `stophammer-refresh.service` | `stophammer-refresh.timer`, on Sunday at 03:00. It reads `crawler-feed.env`. |
| `stophammer-crawl.service` | `stophammer-crawl.timer`, each hour, for the URLs in `FEED_URLS` |
| `stophammer-import.service` | The operator starts it. It has no timer. |

To install the bundle:

1. Copy `bin/*` to `/usr/bin`.
2. Copy `systemd/*` to `/usr/lib/systemd/system/`.
3. Copy each `env/*.example` file to `/etc/stophammer/`, and remove `.example` from the name.
4. Set `CRAWL_TOKEN` and `INGEST_URL` in each environment file.
5. Set `PODCASTINDEX_API_KEY` and `PODCASTINDEX_API_SECRET` in `crawler-podcastindex.env`.
6. Copy `sysusers.d/*` to `/usr/lib/sysusers.d/` and `tmpfiles.d/*` to `/usr/lib/tmpfiles.d/`.
7. Run `systemd-sysusers` and `systemd-tmpfiles --create`.
8. Make sure that the group `podping` exists. `stophammer-gossip.service` needs it, and the bundle does not make it.
9. Start the units that you use.

The crawler README gives each mode and each setting: https://github.com/InTheMorning/stophammer-crawler/blob/main/README.md
