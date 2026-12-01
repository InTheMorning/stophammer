# ADR 0118: `import` Runs On Request

## Status
Accepted on 2026-12-01 by the operator. The operator selected the branch
"stop" of ADR 0081 §10.

- Bar: crosses repositories (the packaging of `stophammer` and the crawler
  documents) and opposite choice by mistake (an agent can add an `import`
  timer again).
- Changes: [ADR 0030](0030-podcastindex-importer-durable-attempt-memory.md)
  and [ADR 0033](0033-music-first-import-cursor-and-conditional-snapshot-refresh.md).
  No timer starts the mode of these two records.
- Completes: [ADR 0081](0081-a-daily-pass-reads-the-podcastindex-music-list.md)
  §10.
- Evidence: [the measurement record](../reviews/adr-0081-import-gap-measurement.md).

## Date
2026-12-01

## Context

- `import` reads the PodcastIndex snapshot and fetches each row one time
  (ADR 0030, ADR 0033). The snapshot has no `medium` column, so the mode
  fetches each row to learn its medium.
- The `podcastindex` pass of ADR 0081 reads the music list of the
  PodcastIndex API each 3 hours. It crawls each listed feed that the node
  does not hold.
- ADR 0081 §10 counted each feed that `import` accepted and that the music
  list did not hold. A count of none or almost none stops the schedule of
  `import`.
- From 2026-10-31 to 2026-12-01, 251 passes ran on 32 days. `import` accepted
  12 feeds, and 11 of them were not in the music list. Each of the 11 was a
  `publisher` or a `musicL` feed when `import` accepted it. None added a
  track to the node. In the same window the pass accepted 88 feeds from the
  music list.

## Decision

### 1. No timer starts `import`

The packaging ships no `import` timer. `stophammer-import.service` and the
Compose services `import` and `import-wavlake` stay as one-shot units. The
operator starts each run.

### 2. `import` stays a manual tool

The rules of ADR 0030 and ADR 0033 apply to each run. The mode needs no API
key. Use it to fetch the full corpus again, for example after a loss of node
data.

A run must not start while a `podcastindex` pass runs, because the two modes
write `import_state.db`.

### 3. The pass keeps the count of ADR 0081 §10

The `podcastindex` pass continues to count the `import` acceptances that the
music list does not hold. After a manual run, the next pass gives the count
of that run in its report line and in `import_gap_rows`.

## Consequences

- The scheduled path from PodcastIndex to the node is the music list pass.
- A `publisher` or `musicL` feed that no held feed names, and that sends no
  podping, is not found. In the window of the measurement, 9 such feeds were
  found by `import`. None of them listed a feed that the node holds.
- No scheduled path finds a feed that has the medium `music` in its RSS and
  a different medium in PodcastIndex. The measurement found no such feed. On
  2026-11-02 the seven `ricorewi.de` feeds were `publisher` feeds. On
  2026-12-01 their RSS gives `music`, but they have no payment route.
- The operator removes the schedule of `import` on the host.

## Guards

No test guards section 1. The rule has not broken. The manual check: the
release manifest `packaging/releases/stophammer-crawler.manifest` lists no
`stophammer-import.timer`.
