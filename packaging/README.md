## Packaging Assets

This directory holds the files that a release installs on a host.
The release scripts, the Arch packages and the Debian packages read them.
Git keeps these files. No script makes them.

| Directory | Contents |
|---|---|
| `env/` | The environment files. See the next list. |
| `systemd/` | The systemd units and timers. |
| `sysusers.d/` | The service users and groups. |
| `tmpfiles.d/` | The state directories and their owners. |
| `releases/` | The contents of each release tarball. [releases/README.md](releases/README.md) tells how to make a release. |
| `arch/` | The Arch Linux `PKGBUILD`. [arch/README.md](arch/README.md) tells how to build it. |
| `debian/` | The `postinst`, `prerm` and `postrm` scripts of the Debian packages (ADR 0105). `scripts/build-deb-packages.sh` makes the packages from the release tarballs. |

The environment files have three types:

- `*.env.example` is for a host with systemd. Copy it to `/etc/stophammer/` and remove `.example`. The unit reads it as `EnvironmentFile=`.
- `*.compose.env.example` is a template for the Docker Compose stack of [docker-compose.yml](../docker-compose.yml).
- `*.compose.env` is your copy of a template. Git ignores it. It uses the `/data` paths of the container, not the `/var/lib` paths of a host.

The units in `systemd/` are:

| Unit | Role | Start |
|---|---|---|
| `stophammer-primary.service` | The primary node | Always on |
| `stophammer-community.service` | A community node | Always on |
| `stophammer-gossip.service` | The `gossip` crawler | Always on |
| `stophammer-podcastindex.service` | The `podcastindex` pass | `stophammer-podcastindex.timer`, each 3 hours |
| `stophammer-refresh.service` | The `refresh` pass | `stophammer-refresh.timer`, on Sunday at 03:00 |
| `stophammer-crawl.service` | A `crawl` of the URLs in `FEED_URLS` | `stophammer-crawl.timer`, each hour |
| `stophammer-import.service` | The `import` pass | The operator starts it (ADR 0118) |

`env/community.compose.env.example` is a template for a service that the root `docker-compose.yml` does not have.
The `stophammer-crawler` service uses `env/crawler-feed.compose.env.example` as its template.
