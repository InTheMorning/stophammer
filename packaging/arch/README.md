## Arch Packaging

This `PKGBUILD` makes three Arch Linux packages:

| Package | Contents |
|---|---|
| `stophammer-indexer` | The node as a primary, with `stophammer-primary.service` |
| `stophammer-node` | The node as a community node, with `stophammer-community.service` |
| `stophammer-crawler` | The crawler, with its units and timers |

`stophammer-indexer` and `stophammer-node` conflict. A host has only one of them.
`stophammer-crawler` can be on the same host as `stophammer-indexer`.

The `PKGBUILD` calls [scripts/publish-release.sh](../../scripts/publish-release.sh) to make the release tarballs.
Then it installs the contents of each tarball:

- The binaries go to `/usr/bin`.
- The units go to `/usr/lib/systemd/system`.
- The `sysusers.d` and `tmpfiles.d` files go to `/usr/lib`.
- The manual page `stophammer.1` goes into the two node packages.
- Each `env/*.env.example` file goes to `/etc/stophammer/` without `.example`. The package installs it as a configuration file, not as an example.

`/etc/stophammer/crawler-podcastindex.env` holds the PodcastIndex API secret. Only root can read it (ADR 0081 §2).

To build the packages, put the crawler repository at `../../stophammer-crawler` and the parser repository at `../../stophammer-parser`. Then run:

```bash
cd packaging/arch
makepkg -f
```

`scripts/build-arch-packages.sh` does the same from the root of the repository.
