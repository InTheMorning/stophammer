# stophammer-node

This bundle runs a Stophammer community node.
A community node copies the signed events of a primary and answers read requests.

Contents:

- `bin/stophammer`, the node.
- `systemd/stophammer-community.service`.
- `env/community.env.example`.
- The `sysusers.d` and `tmpfiles.d` files.

To install the bundle:

1. Copy `bin/*` to `/usr/bin`.
2. Copy `systemd/*` to `/usr/lib/systemd/system/`.
3. Copy `env/community.env.example` to `/etc/stophammer/community.env`.
4. Set `PRIMARY_URL`, `NODE_ADDRESS` and `SYNC_TOKEN` in `/etc/stophammer/community.env`.
   If `PRIMARY_URL` is not an `https` URL, also set `PRIMARY_PUBKEY` to the public key of the primary.
5. Copy `sysusers.d/*` to `/usr/lib/sysusers.d/` and `tmpfiles.d/*` to `/usr/lib/tmpfiles.d/`.
6. Run `systemd-sysusers` and `systemd-tmpfiles --create`.
7. Start `stophammer-community.service`.

Do not set `NODE_MEDIUMS`. The node reads its groups from the primary.
The operations manual of the repository gives each setting: https://github.com/InTheMorning/stophammer/blob/main/docs/operations.md
