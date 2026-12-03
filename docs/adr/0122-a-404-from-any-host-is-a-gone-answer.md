# ADR 0122: A 404 From Any Host Is A Gone Answer

## Status
Accepted on 2026-12-03 by the operator. On 2026-12-03 the operator said that
the node can find gone feeds and retire them for all hosts.

- Bar: opposite choice by mistake. ADR 0067 §2 and its
  "Alternatives Considered" reject a `404` from any host. Without this
  record, an agent keeps the host list.
- Changes: [ADR 0067](0067-a-gone-source-retires-its-feed.md) §2, §5 and
  the invariant about `SOURCE_GONE_HOSTS`.
- Uses: [ADR 0079](0079-a-retired-guid-returns-only-from-its-source.md) for
  the hold that lets a retired feed come back from its source URL.

## Date
2026-12-03

## Context

- On 2026-12-03 the node held the feed
  `c3f1618f-92c4-4994-bf25-5c986daa7e0c`, "Test Album" by "Test Artist",
  with a placeholder image. Its source URL on `musicsideproject.com` gave
  `404` with the body `{"error":"Feed not found"}`. The host deleted the
  feed. The crawler sends a gone report for each `404` (ADR 0067 §1). The
  node ignores the report, because the primary lists only `wavlake.com` in
  `SOURCE_GONE_HOSTS`. Thus the record stays in the index with no end.
- ADR 0067 rejected a `404` from any host for two reasons:
  - A fault of a host or of its CDN can answer `404` for a short time, and
    for many feeds at the same time.
  - A host can move a feed to a new path with no redirect.
- Since ADR 0067, ADR 0079 gives each retire with no block a hold. A held
  feed comes back at the next crawl that gets a body from its source URL.
  Thus a retire from a short fault is not permanent.
- A feed that moved with no redirect is stuck today. A body from the
  new URL with the same GUID gets `source_conflict` (ADR 0051 §5), and the
  record stays at the URL that gives `404`. After a retire, the new URL
  gets `retired_source_conflict`. In the two cases, the operator or a
  redirect from the publisher is necessary.
- ADR 0121 and ADR 0110 §10 also retire a held feed after two refusals
  from any host.

## Decision

### 1. A 404 counts from each host

The node accepts a gone report when:

- the URL is the stored source URL of a record (ADR 0051), with no redirect
  before the answer, and
- the status is `404` or `410`.

The count, the time of 24 hours, the retire with the reason `source_gone`,
the hold and the answers of ADR 0067 §2 and §3 do not change.

### 2. The setting is removed

The node does not read `SOURCE_GONE_HOSTS`. The code, the example env files
and the documents do not name it. An operator removes the line from the env
file of the primary.

### 3. The release

Only the node changes. The crawler already sends a gone report for each
`404`. The next candidate of 0.26.0 holds this change.

## Alternatives Considered

### Add each host to the list
Each host that deletes feeds would need an operator step, after a person
sees a stuck record. The index keeps dead records until then. Rejected.

### A value `*` for all hosts
The list then stays as a setting that no node uses for other hosts. The
operator selected one rule for all hosts. Rejected.

## Consequences

- A feed that its host deleted leaves the index after two `404` answers 24
  hours or more apart. A dead feed sends no podping, so the weekly `refresh`
  (ADR 0104 §1) usually gives the two answers, about 7 days apart.
- A host fault that answers `404` on two crawls 24 hours or more apart
  retires each feed that it touches. Each comes back at its next good crawl
  from its source URL (ADR 0079 §2).
- A feed that moved with no redirect leaves the index. Its new URL gets
  `retired_source_conflict` until the operator releases the hold.

## Invariants

- Only an answer from the stored source URL counts, with no redirect before
  it.
- One `404` or one `410` never retires a record.
- This rule writes no row in `feed_blocks`.
- An operator block of ADR 0053 is checked before this rule.

## Guards

- `tests/adr0067_source_gone_tests.rs`: a `404` from any host, then a second
  `404` 24 hours later, retires the record with `source_gone`.
