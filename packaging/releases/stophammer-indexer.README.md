# stophammer-indexer

This bundle runs a Stophammer primary node.

Contents:

- `bin/stophammer`, the node.
- `systemd/stophammer-primary.service`.
- `env/primary.env.example`.
- The `sysusers.d` and `tmpfiles.d` files.

To install the bundle:

1. Copy `bin/*` to `/usr/bin`.
2. Copy `systemd/*` to `/usr/lib/systemd/system/`.
3. Copy `env/primary.env.example` to `/etc/stophammer/primary.env`.
4. Set `CRAWL_TOKEN` and `SYNC_TOKEN` in `/etc/stophammer/primary.env`.
5. Copy `sysusers.d/*` to `/usr/lib/sysusers.d/` and `tmpfiles.d/*` to `/usr/lib/tmpfiles.d/`.
6. Run `systemd-sysusers` and `systemd-tmpfiles --create`.
7. Start `stophammer-primary.service`.

Back up the signing key. The community nodes identify the primary by its key.
The operations manual of the repository gives each setting: https://github.com/InTheMorning/stophammer/blob/main/docs/operations.md
