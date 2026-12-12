# The Wavlake Address Change Of 2026-12

This file is advisory. It gives a measurement of 2026-12-11 and the check
after the next `refresh`. It makes no rule. ADR 0052 owns the move rules, and
ADR 0104 owns the URL differences of the `podcastindex` pass.

## What Wavlake Changed

Wavlake gives some feeds a new URL:

| Feed | Earlier URL | New URL |
| --- | --- | --- |
| Album | `https://wavlake.com/feed/music/{id}` | `https://feeds.wavlake.com/v1/album/naddr...` |
| Artist | `https://wavlake.com/feed/artist/{id}` | `https://feeds.wavlake.com/v1/channel/{hex}` |

For a moved album, the earlier URL answers `302` to the new URL. The feed at
the new URL has the same `podcast:guid`, and its self link is the new URL. An
album that did not move answers `200` at the earlier URL, with the earlier URL
as its self link.

## Measurement Of 2026-12-11

- The production backups give the count of album records at the new URL:
  0 on 2026-11-27, 10 on 2026-12-05, 393 on 2026-12-07 and 394 on
  2026-12-11. Most records moved in the `refresh` of 2026-12-06.
- 20 random album records at the earlier URL gave `200` with no redirect.
- The `podcastindex` pass of 2026-12-11 21:30 UTC gave 373 URL differences
  for records at the new album URL. For these records, the PodcastIndex list
  gives the earlier URL. These rows are not moves to make.

## Records That Did Not Move

Four album records are at the earlier URL. The PodcastIndex list gives their
new URL:

- `15227468-63d4-5f50-ac92-03bd21af3cd6`
- `136913dc-e514-5452-8d40-b97f424f02c5`
- `c312a8e8-ec57-522b-93cb-ba3c8ecb6789`
- `d6c422e2-2129-5288-a5b6-2411929a48e8`

Eight artist records are at the earlier URL, and their feed gives a channel
URL as its self link:

- `60c30362-5ef9-4d39-b108-0811afa2c06d`
- `ef17c175-3de7-45d0-aa36-65e8442ba545`
- `c1c7fd5f-e648-45c1-99b6-d0d56f49454c`
- `f4e6db2f-33f3-4075-a04a-8b3f31adade0`
- `18bcbf10-6701-4ffb-b255-bc057390d738`
- `06d8e11c-5069-4220-85ef-9e039b277cef`
- `42984f08-a9cd-4139-a433-a01f86190f7f`
- `81c43cdd-0d39-4ec9-929d-83771d3c3cc4`

For two of the artist records, the channel URL gave `200` with the same GUID.
Thus each condition of ADR 0052 §1 passes.

`move_target` in `src/api.rs` moves a record to its self link only when a
submission comes from the self link URL. A fetch of the earlier URL that
follows a `302` is an update of the record, and the redirect trigger needs
`301` or `308`. Inference, not proved: no fetch of the channel URL of these
eight records reached the node.

## Risk

Wavlake uses `302`, a temporary redirect. If Wavlake answers `404` at an
earlier URL before the node moves the record, ADR 0122 counts the answer as
gone. This is an inference. On 2026-12-11 no earlier URL gave `404`.

## Check After The `refresh` Of 2026-12-13

Find each of the twelve records above that stays at the earlier URL:

```sql
SELECT feed_guid, feed_url FROM feeds WHERE feed_guid IN (
  '15227468-63d4-5f50-ac92-03bd21af3cd6',
  '136913dc-e514-5452-8d40-b97f424f02c5',
  'c312a8e8-ec57-522b-93cb-ba3c8ecb6789',
  'd6c422e2-2129-5288-a5b6-2411929a48e8',
  '60c30362-5ef9-4d39-b108-0811afa2c06d',
  'ef17c175-3de7-45d0-aa36-65e8442ba545',
  'c1c7fd5f-e648-45c1-99b6-d0d56f49454c',
  'f4e6db2f-33f3-4075-a04a-8b3f31adade0',
  '18bcbf10-6701-4ffb-b255-bc057390d738',
  '06d8e11c-5069-4220-85ef-9e039b277cef',
  '42984f08-a9cd-4139-a433-a01f86190f7f',
  '81c43cdd-0d39-4ec9-929d-83771d3c3cc4'
) AND feed_url NOT LIKE 'https://feeds.wavlake.com/%';
```

If the eight artist records stay at the earlier URL, the node does not follow
this type of move. Then the crawler must fetch a declared self link that is
not the fetched URL. That change crosses the node and the crawler (ADR 0052
§2), so it needs a decision.
