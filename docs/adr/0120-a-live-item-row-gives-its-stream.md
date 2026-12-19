# ADR 0120: A Live Item Row Gives Its Stream

## Status
Accepted on 2026-12-02. Rainbrook request of 2026-12-02. The operator chose on
2026-12-02 that stophammer gives the stream of a live item, and that Rainbrook
does not parse the RSS.

- Bar: crosses repositories. Rainbrook plays a live item from these fields and
  cites this record for their rule.
- Changes: [ADR 0064](0064-a-live-item-is-an-rss-fact.md) §6: each row gives
  three more fields.
- Changes: [ADR 0093](0093-a-live-item-gives-its-content-link-not-its-stream.md)
  §3: the reads of a live item give a stream field. `content_link` stays as
  ADR 0093 gives it.
- Changed by: [ADR 0132](0132-an-alternate-enclosure-keeps-each-source.md),
  on 2026-12-18: §2 entries give six more fields.
- Uses: [ADR 0054](archive/0054-a-fetch-reaches-only-public-feed-hosts.md)
  §4 for the web URL rule.

## Date
2026-12-02

## Context

The Rainbrook browser plays a live item from `GET /v1/live-items` and from
`live_items` of `GET /v1/feeds/{guid}`. A row of these reads gives no stream
URL. ADR 0093 §3 gives no stream field, and lets a client request decide one.

The node stores the stream. The ingest writes the `<enclosure>` and
each `podcast:alternateEnclosure` of a live item to `source_item_enclosures`,
with `entity_type` `live_item` and the `live_item_guid` as `entity_id`. The
`<enclosure>` row has `is_primary` true. Thus the change applies only to the
read. It needs no migration, no event and no crawler change.

## Decision

### 1. Each row gives the enclosure of the live item

Each row of `live_items` and of `GET /v1/live-items` gives these fields:

- `enclosure_url`: the URL of the stored row with `is_primary` true. The web
  URL rule of ADR 0054 §4 applies. The value is null when the live item has no
  enclosure, or when the URL is not an `http` or `https` URL.
- `enclosure_type`: the `type` of the same row. The value is null when the live
  item has no enclosure or the enclosure has no `type`.

The names are the names of the same fields of a track row.

### 2. Each row gives the alternate enclosures of the live item

Each row gives `alternate_enclosures`: a list with one entry for each stored
row with `is_primary` false, in the sequence of `position`. An entry has the
fields of an alternate enclosure of a track ingest: `position`, `url`,
`mime_type`, `bytes`, `rel`, `title` and `extraction_path`.

The read leaves out an entry with a URL that is not an `http` or `https`
URL. The list exists for a player, and an entry with no URL gives nothing to
play. The stored row stays as ADR 0025 requires. The list is empty when the live item
gives no alternate enclosure.

### 3. A row reads the enclosures of its own feed

A row reads only the enclosure rows of its own `feed_guid` and
`live_item_guid`. Two feeds with the same `live_item_guid` each give their own
stream.

## Consequences

- A client plays a live item from the row and parses no RSS.
- The feed read reads the enclosures of the feed with one query. The list
  route reads them with one query for each row, the same cost as `link`.
- A stream changes when the body of its feed changes, through the usual
  ingest. The index does not examine if a stream operates. The relay owns
  the real-time data of a stream (ADR 0064).
- The mechanical check is the node test
  `tests/adr0120_live_item_stream_tests.rs`. The contract fixture
  `tests/fixtures/v1-schema-fields.json` declares the fields. No visual
  criterion applies.
