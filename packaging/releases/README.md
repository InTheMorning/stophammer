## Release Assembly

This directory gives the contents of the release tarball of each role:

- `stophammer-indexer`
- `stophammer-node`
- `stophammer-crawler`

Each line of a `*.manifest` file gives a source file and its path in the tarball.

The assembly entrypoint is:

```bash
./scripts/assemble-release.sh
```

To build the tarballs and emit a checksum file for publishing:

```bash
./scripts/publish-release.sh
```

To smoke-check the produced tarballs locally:

```bash
./scripts/verify-release.sh
```

To build the Arch split packages from the committed `PKGBUILD`:

```bash
./scripts/build-arch-packages.sh
```

To verify the built Arch packages and their checksums:

```bash
./scripts/verify-arch-packages.sh
```

To build the Debian packages from the role tarballs, and to verify them
(ADR 0105):

```bash
./scripts/build-deb-packages.sh
./scripts/verify-deb-packages.sh
```

Tagged releases also publish GHCR images for the same three operator roles:

- `stophammer-indexer`
- `stophammer-node`
- `stophammer-crawler`

The release workflow also builds and uploads the matching Arch packages and
Debian packages as release assets, after a separate verification step.

By default, `assemble-release.sh` writes the tarballs to `dist/`.
It reads the node binary from `target/release` and the crawler binary from `stophammer-crawler/target/release`.

Expected tarball structure:

```text
stophammer-indexer-<version>/
  bin/
  env/
  systemd/
  sysusers.d/
  tmpfiles.d/
  README.md
  LICENSE
```

The manifests are the one source of the tarball contents.
The release workflow uses the same three roles for the container images.
