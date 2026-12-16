# ADR 0131: A Node Names Its Source

## Status
Accepted on 2026-12-16, on the request of the orchestrator for the operator
(operator decision of 2026-12-16: stophammer offers its source to network
users under AGPL-3.0 section 13).

- Bar: crosses repositories. musicindex.org shows the source links, and a
  client can read the field of §1. Also opposite choice by mistake: an agent
  can remove the field as unused, and the operator then fails a license duty.
- Uses: musicindex ADR 0083 R-VERSION-1 and R-VERSION-3 for the build values.
  ADR 0044 §4 for a `v1` addition.

## Date
2026-12-16

## Context

stophammer uses the license AGPL-3.0-only. It contains code of a second author.
Thus the operator must obey section 13 for that code. Each user of the program
over a network must receive an offer of the source of the version that runs.

Before this ADR, no API response named the source. `GET /node/info` gives
`version`, `git_revision` and `built_at`, but not the URL of the source. The
orchestrator read `GET /v1/node/capabilities` on 2026-12-16 and found no source
field.

## Decision

### 1. The capabilities give `source`

`GET /v1/node/capabilities` gives the object `source`, on the primary and on a
community node, for each medium group:

| Field | Value |
|---|---|
| `url` | `https://github.com/InTheMorning/stophammer`, from `repository` in `Cargo.toml` |
| `license` | `AGPL-3.0-only`, from `license` in `Cargo.toml` |
| `version` | The crate version of the running build |
| `git_revision` | The short commit hash of the build, with `-dirty` for uncommitted changes, or null when the build had no value |

The build values come from `BUILD_INFO` (musicindex ADR 0083 R-VERSION-1), the
same values as `GET /node/info`. A client that does not know the field ignores
it (ADR 0044 §4).

### 2. The API description names the field

The description and the example of `GET /v1/node/capabilities` in
`src/openapi.rs` give `source`. `docs/openapi.json` is the generated copy.

### 3. The source of the running build is on GitHub

The public primary runs the source that `source` names:

1. A deploy of the public primary uses `./deploy.sh --release VERSION`. The
   release workflow builds the images from a tag on GitHub, so the commit of
   `git_revision` is on GitHub.
2. `--create` pushes `main` and the tags before it deploys. Without
   `--create`, the operator pushes the release commit and its tag before the
   deploy.
3. A deploy without `--release` builds on the machine of the operator. Before
   such a deploy to the public primary, the operator pushes the commit. The public
   primary does not run a build with `-dirty` in `git_revision`.

## Consequences

- `tests/adr0131_source_offer_tests.rs` enforces §1 and §2.
- §3 has no test. A deploy runs on the machine of the operator, and no test of
  this repository can see which commit is on GitHub. The manual check is in
  `docs/operations.md`, section "Deploy a release with Compose": after the
  deploy, the `git_revision` of `GET /node/info` has no `-dirty`, and the
  operator finds that commit on GitHub.
- musicindex.org shows a link to the source. It can read `source` of §1.
