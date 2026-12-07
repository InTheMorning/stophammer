# ADR 0125: A Live Item Keeps Each Live Value

## Status
Accepted on 2026-12-07, on the request of the orchestrator for the operator.
The request routes item 3 of Studio ADR 0323
(musicindex-studio commit `1558ee5`), which the operator accepted on
2026-12-07.

- Bar: crosses repositories. The parser reads the tags, and the node keeps
  and serves them. The clients of musicindex-lib select a value by its
  protocol from the list of §4.
- Changes: [ADR 0064](0064-a-live-item-is-an-rss-fact.md) §3 and §6: a row
  keeps each `podcast:liveValue`, and a confirming relay can come from each
  value.
- Uses: [ADR 0054](archive/0054-a-fetch-reaches-only-public-feed-hosts.md)
  §4 through the read rule of `live_value_uri` (ADR 0064 §4).
- Uses: [ADR 0044](archive/0044-api-contract-declares-its-fields.md) for
  the contract of the new field.

## Date
2026-12-07

## Context

- Studio ADR 0323 writes two `podcast:liveValue` tags on a live item. The
  tag with `protocol="socket.io"` is first. The tag with
  `protocol="musicindex"` is second. A Podcasting 2.0 app reads the first
  tag. An app that knows `musicindex` selects that tag.
- Studio ADR 0323 item 3 writes at most one value for each protocol. A feed
  from a different publisher can have two values with one protocol.
- On 2026-12-07 the parser reads only the first direct `podcast:liveValue`
  child (`extract_live_value` in `stophammer-parser/src/engine.rs`). The
  node keeps one `live_value_uri` and one `live_value_protocol` on each
  `live_events` row. Thus the index loses the `musicindex` value, and a
  client cannot select it.
- The relay defines the form of a `musicindex` `uri` in a separate task.
  The index keeps the `uri` as the feed gives it, so it does not need that
  form.

## Decision

### 1. The parser reads each live value

The parser reads each direct `podcast:liveValue` child of a live item, in
the sequence of the feed. A value has a `uri` and a `protocol`. The parser
trims each attribute. It does not keep a tag with no `uri` or an empty
`uri`. An empty `protocol` gives no protocol. The parser keeps the letters of a
protocol as the feed gives them.

The parser gives the list as `live_values`. `live_value_uri` and
`live_value_protocol` stay. They give the first entry of the list, and no
value when the list is empty.

### 2. The ingest keeps at most 8 values for each item

The ingest keeps the first 8 values of a live item in feed sequence, and
gives a warning for the others. It does not remove a value when a different
value has the same protocol or the same `uri`. The feed is the fact, and a
client selects from it.

### 3. The node stores and replicates the list

The node stores the list on the `live_events` row, in feed sequence. Each
entry of `LiveEventsReplaced` gives the list as `live_values`. An event
that a node signed before this decision has no `live_values`. A node that
applies such an event makes a list from `live_value_uri` and
`live_value_protocol`, with one entry when `live_value_uri` has a value. A
change to the list is a change of the row, and emits `LiveEventsReplaced`.

### 4. Each read gives the list

Each row of `live_items` of `GET /v1/feeds/{guid}`, and each row of
`GET /v1/live-items`, gives `live_values`. It is a list of objects with the
fields `uri` and `protocol`, in feed sequence. The list is empty when the
item has no live value.

- Each `uri` goes through the read rule of `live_value_uri` (ADR 0064 §4).
  The read leaves out an entry when that rule removes its `uri`. A client
  cannot use an entry with no `uri`.
- `protocol` is the value of the feed, or null.
- `live_value_uri` and `live_value_protocol` stay for an older client. They
  give the first stored value, as before this decision.

### 5. The client selects the protocol

The index does not select a value, and it does not resolve a `uri`. A
client reads `live_values` and selects the protocol that it knows. Studio
ADR 0323 gives the selection of the Music Index clients: `musicindex`
first, then `socket.io`.

### 6. The relay link and the confirming relay use each value

- An item has a relay link when its list has an entry. This is the same
  result as a non-empty `live_value_uri` (ADR 0064 §4), because that field
  gives the first entry.
- A row has a confirming relay when the `uri` of an entry is an `https` URL
  on a host of `CONFIRMING_RELAY_HOSTS`. The rule of ADR 0064 §3 for one
  `uri` stays.
- The filter `live_value` of ADR 0064 §6 selects on the relay link, as
  before.

## Invariants

- The list of a row gives each kept value in feed sequence. The index does
  not sort it and does not remove a duplicate.
- `live_value_uri` and `live_value_protocol` equal the first stored entry.
- The index never calls a relay (ADR 0064).

## Alternatives Considered

- **Keep one value and select the `musicindex` protocol at ingest.**
  Rejected. The index would select for the client, and a Podcasting 2.0 app
  would lose the `socket.io` value.
- **One field for each known protocol.** Rejected. Each new protocol would
  need a new field and a new decision.
- **Remove a second value with the same protocol.** Rejected. Studio ADR 0323
  item 3 says that a feed from outside can have two. The index keeps the RSS
  truth, and the client decides.

## Consequences

- A migration adds the list to `live_events`. It fills the list of each
  stored row with a `live_value_uri` from that value and its protocol.
  Thus each read gives the same result before and after the next crawl.
- The parser, the node ingest DTO, the `live_events` table and the payload
  of `LiveEventsReplaced` gain the list. A community node needs the new
  version to store it. An older community node ignores the field and keeps
  the first value.
- The crawler sends the parser output to the node with no change of its own
  code. It needs a build with the new parser.
- The relay task of Studio ADR 0323 item 1 gives the form of a `musicindex`
  `uri`. A row gives that `uri` as the feed gives it.

## Checks

Mechanical. Each check is a test:

- Parser: a live item with a `socket.io` tag and a `musicindex` tag gives
  two entries in feed sequence, and `live_value_uri` gives the first. A tag
  with an empty `uri` gives no entry. Two tags with one protocol give two
  entries.
- Node: an ingest of a live item with two values stores the list, emits it
  in `LiveEventsReplaced`, and the two reads give it in feed sequence.
- Node: an ingest with 9 values keeps the first 8 and gives a warning.
- Node: an applied `LiveEventsReplaced` with no `live_values` gives a list
  with one entry from `live_value_uri`.
- Node: a change of only the second value emits a new `LiveEventsReplaced`.
- Node: an entry with a `javascript:` URL as its `uri` is not in the read
  list.
- Node: a row with its second `uri` on a listed host gives
  `confirming_relay: true`.
- Node: the migration gives a stored row with a `live_value_uri` a list with
  one entry.
- The guards of ADR 0044 pass with the new field.

No visual criterion applies.
