# ADR 0132: An Alternate Enclosure Keeps Each Source

## Status
Accepted on 2026-12-18, on the request of the orchestrator for the operator
(operator decision of 2026-12-18 on the alternate sources research,
recommendation 1).

- Bar: crosses repositories. musicindex-lib selects a media source from these
  fields (musicindex ADR 0150 R-SOURCEORDER-1 and R-SOURCEORDER-3), and the
  parser, the node and the crawler change together.
- Changes: [ADR 0120](0120-a-live-item-row-gives-its-stream.md) §2: an entry
  gives six more fields.
- Uses: [ADR 0025](0025-source-claims-and-canonical-music-layers.md) for the
  raw source values. [ADR 0054](archive/0054-a-fetch-reaches-only-public-feed-hosts.md)
  §4 for the web URL rule. ADR 0044 §4 to add fields to `v1`.

## Date
2026-12-18

## Context

A `podcast:alternateEnclosure` gives the attributes `type`, `length`,
`bitrate`, `height`, `lang`, `title`, `rel`, `codecs` and `default`. Each
`podcast:source` child gives `uri` and `contentType`.

At parser `06c30c8` and node `38e1bad`, the parser reads `type`, `length`,
`rel`, `title` and each source URI. The node keeps one URL for each alternate
in `source_item_enclosures`. It drops `default`, `bitrate`, `height`, `lang`,
`codecs`, each source after the first, and each `contentType`.

musicindex ADR 0150 R-SOURCEORDER-1 puts an alternate with `default="true"`
before the enclosure. R-SOURCEORDER-2 tries the next source of a candidate
when a source fails. Thus a client needs `default` and each source.

The research `~/build/musicindex-research/research_notes/alternate-sources/README.md`
(research `b8aa523`) gives the field use. In the sample, 31 tags give
`bitrate` and 6 tags give `default="true"`. No sampled feed gives
`podcast:integrity`.

## Decision

### 1. The parser reads each attribute and each source

`IngestAlternateEnclosure` gains these fields. Each value is trimmed. An
empty value is the same as a missing value.

- `is_default`: `true` only when `default` is `true`. The parser ignores the letter case.
- `bitrate`: the `bitrate` value as an integer number of bits in each second. The
  parser rounds a decimal value. A value that is not a finite number of zero
  or more is null.
- `height`: the `height` value as an integer number of pixels. A value that is
  not an integer of zero or more is null.
- `lang`: the `lang` value.
- `codecs`: the `codecs` value.

`sources` becomes a list of objects. Each object gives `uri` and
`content_type`. `content_type` is the `contentType` value of the
`podcast:source`, or null. The list keeps each non-empty `uri`, with each
scheme, in the sequence of the feed. The rule for `url` does not change.

The parser does not read `podcast:integrity`.

### 2. The node keeps the values

Migration 0083 adds these columns to `source_item_enclosures`:
`is_default`, `bitrate`, `height`, `lang`, `codecs` and `sources`. `sources`
is a JSON list of the objects of §1. The row of the `<enclosure>` has
`is_default` false and an empty `sources` list. The migration gives each
stored alternate row a `sources` list with one object: its stored `url` and
a null `content_type`. Thus a read gives a source before the next crawl.

The ingest DTO, the model row and the payload of
`SourceItemEnclosuresReplaced` gain the six fields. A missing field takes its
empty value. Thus an earlier event applies with no change. A change of one of
the six fields is a change of the enclosures of the feed.

The node keeps each source with each scheme, as ADR 0025 requires. It keeps
each alternate with a `url`, also when the `url` is the URL of the enclosure
or of another alternate. The example of `default="true"` in the namespace
document names the enclosure file and gives a second source for it. Before
this ADR, the node dropped such an alternate.

### 3. The reads give the values

An entry of `alternate_enclosures` of a live item row (ADR 0120 §2), and an
entry of `source_enclosures` of a track read, give these fields:
`is_default`, `bitrate`, `height`, `lang`, `codecs` and `sources`.

`sources` gives only each source with an `http` or `https` URI, in feed
order. The web URL rule of ADR 0054 §4 applies to each URI. A source with a
different scheme stays in the stored row and is not in the read.

A track row of a list gives no alternate enclosure. A client reads them with
`include=source_enclosures` of the track read. Thus a list costs no query
more for each row.

### 4. The node and the crawler ship in the same release

The crawler sends the parser output. A node of an earlier release ignores the
new fields. A node of this release refuses a `sources` list of text
values. Thus the operator deploys the node and the crawler of the same
release.

## Consequences

- A client orders the candidates of an item and tries each source of a
  candidate (musicindex ADR 0150) with the index fields.
- musicindex-lib reads `sources` as a list of objects when it takes this
  parser revision.
- A stored row gets the new values when its feed is crawled again and the
  ingest finds a change, or in the refill pass. A community node needs this release to store the
  values. An earlier community node ignores the fields.
- **The refill pass (ADR 0077 §1).** A feed body that does not change gives
  the node no new values. After the deploy, the operator runs
  `stophammer-crawler --force --no-revalidate refresh`. The `refresh` mode
  reads each feed that the node holds. `--no-revalidate` makes the crawler
  fetch each body, and `--force` makes the node read a body whose hash it
  holds. The pass reads each feed, not only the feeds with a stored
  alternate row. Before parser `15f8e7d` of 2026-11-23, the parser dropped
  an alternate with no `url` attribute. On the backup of 2026-12-14, 8 of
  the 14 feeds with an alternate in the research sample have no stored
  alternate row.
- **The refill check (ADR 0077 §1).** After the pass, a backup gives
  `SELECT count(*) FROM source_item_enclosures WHERE is_primary = 0 AND sources <> '[]' AND (is_default = 1 OR bitrate IS NOT NULL)`.
  The count is more than zero when a feed gives `default` or `bitrate`.
  Also, `SELECT count(DISTINCT feed_guid) FROM source_item_enclosures WHERE is_primary = 0`
  gives each feed of the 14 of the research sample that still gives an
  alternate. The live item and track reads of one such feed give the values.
  `AGENTS.md` names the pass in "Open Checks" from the deploy until the check
  passes (ADR 0077 §2).
- The parser test `tests/alternate_enclosure.rs` and the node test
  `tests/adr0132_alternate_sources_tests.rs` are the mechanical checks. The
  contract fixture `tests/fixtures/v1-schema-fields.json` declares the
  fields. No visual criterion applies.
