# Remaining Accepted Work Plan

Date: 2026-10-02. This plan states no rule. Each item names the ADR that owns
its rule.

## Scope

This plan holds open items of Accepted ADRs, and the research that can lead to
a decision. The list of the open checks is "Open Checks" in
[`AGENTS.md`](../../AGENTS.md). A Proposed ADR is not in scope: ADR 0055
waits for a crawler outside the host of the primary. Version control holds the
items that are complete.

## Items

| # | Item | Owner | Kind | Repositories | State |
|---|---|---|---|---|---|
| 9 | A station that runs 24 hours a day on a feed with `medium` `podcast` | None yet | Research, then a decision | Node | Below |
| 10 | A read at once after a `live` or `liveEnd` podping can get an old copy of the feed | ADR 0062 §4 | Measure, then a decision | Crawler | Below |

## Sequence

Items 9 and 10 at any time. Each needs a measurement and a decision before
code.

## Item 9: Stations On Podcast Feeds

A V4V music station that runs 24 hours a day usually has `medium` `podcast`.
A node with only the `music` group rejects such a feed. A node with the
`podcast` group admits it only by the rule of
[ADR 0114](../adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md). That
rule does not count a live item as an episode.
First collect sample feeds, for example from the relay or from the Podcast
Index API. Then decide if the index admits a `podcast` feed for its live items
only.

## Item 10: A Read From A Cache

A publisher can send a `live` or `liveEnd` podping before its host serves the
new feed. The crawler then reads the old feed, and no second podping comes.
First measure how often the crawl after such a podping gives `no_change`. Then
decide on a second read some minutes later, as an amendment of ADR 0062 §4.

## Not In This Plan

- The request of the slug `musicindex` in the namespace service slug list.
  ADR 0057 §1 makes it an operator step outside the code.
