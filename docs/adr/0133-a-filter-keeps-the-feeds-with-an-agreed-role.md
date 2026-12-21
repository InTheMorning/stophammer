# ADR 0133: A Filter Keeps The Feeds With An Agreed Role

## Status
Accepted on 2026-12-21, on the request of the orchestrator for the operator
(musicindex ADR 0158 R-AGREED-3 items 4 and 6, musicindex `9532c39`).

- Bar: crosses repositories. The clients of musicindex ADR 0158 send the
  filter for the scope and the Browse group "Backstage".
- Changes: [ADR 0126](0126-the-lists-and-their-rows.md) item 53. The shared
  filter gets the positive field `agreed_role_other_than`.
- Changes: [ADR 0124](0124-a-search-filters-publisher-feeds-by-role.md) §4.
  The copy of the artist list also gives the agreed roles to the filter.
- Uses: ADR 0126 item 14 for `agreed_roles`, items 54 to 57 and 61 for the
  shared filter. ADR 0124 §3 for the value rules of a role token. ADR 0100
  item 22 for a search with no `q`. ADR 0044 §4 for a `v1` addition.

## Date
2026-12-21

## Context

musicindex ADR 0158 makes "Backstage" a search scope and a Browse group in
each client. It holds each publisher feed with an agreed role that is not
`artist`. An agreed role is a token of `agreed_roles` (ADR 0126 item 14): a
`rel` word that the two sides of a confirmed link both give.

Before this ADR, no filter gave this set:

- `role` and `not_role` (ADR 0124 §3) read the role set of ADR 0124 §1. That
  set holds `stated_rels`, the words of the publisher side only. It does not
  hold the agreed words.
- `not_role=artist` removes a feed with the roles `artist` and `label`. That
  feed is in "Backstage" (musicindex ADR 0158 R-AGREED-3 item 3).

Thus each client read `type=publisher&include=link_facts` and kept the rows
of the set itself. A page of the scope could be short or empty while more
feeds matched. The scope count of musicindex ADR 0118 R-QUERY-9 counts the
rows of the first page, so the count was also too low.

## Decision

### 1. The field `agreed_role_other_than`

- The value is one role token. The value rules of ADR 0124 §3 apply. A value
  that gives no token or more than one token gives `400` with
  `invalid_filter`.
- The field keeps a `publisher` row when its `agreed_roles` holds a minimum
  of one token that is not the value.
- Example: `agreed_role_other_than=artist` keeps a feed with
  `agreed_roles` `["label"]`, `["studio"]` or `["artist", "label"]`. It does
  not keep a feed with `["artist"]` or `[]`.
- The field reads `agreed_roles` only. The token `curator` of ADR 0124 §2
  comes from a playlist link, so it is not in `agreed_roles`, and the field
  does not read it.

### 2. The field is a positive field of the shared filter

- It is a new row of the table of ADR 0126 item 53. The row type that
  applies it is `publisher`. Each other row type refuses it with
  `unsupported_filter` (ADR 0126 item 55, ADR 0100 item 17).
- `GET /v1/search` takes it with `type=publisher`. A request with only this
  field runs as a search with no `q` (ADR 0100 item 22).
- Each list of ADR 0126 item 53 whose rows are all `publisher` rows takes
  it: `GET /v1/feeds/recent?medium=publisher`,
  `GET /v1/feeds/by-name?medium=publisher` and
  `GET /v1/feeds/playlist-publishers`.
- `GET /v1/artist-names` refuses it with `unsupported_filter`, as it refuses
  `role`, because its `name` rows do not apply it (ADR 0126 item 55).
- The field does not repeat. It applies together with `role`, `not_role` and
  each other field. A row must agree with each field.
- `search_filters` and `list_filters` of `GET /v1/node/capabilities` list the
  field, because they read the same table (ADR 0126 item 61). A client sends
  the field only when the node lists it. No capability name is added.

### 3. The field reads the copy of the artist list

- The copy of ADR 0124 §4 also gives the agreed roles of each publisher feed.
  The build of the copy computes them with `link_facts`, the function of the
  `publisher` view. The node stores no table and no column for them.
- The search and the lists receive the GUIDs of the feeds that match, as for
  `role`. The page stays full, and the keyed cursors operate.
- A filter value can thus lag the newest write by the time of ADR 0124 §4.
  A publisher feed that is newer than the copy does not match.

### 4. No count field

The search gives no total for a scope, and this ADR adds none. With the
field, each page of the scope is full. Thus the count of R-QUERY-9 item 1
and its "+" are correct for the first page.

## Alternatives Considered

### A value of `role` that means "a role that is not artist"

`role` reads the role set of ADR 0124 §1, which holds the words of one side.
A second meaning of the same name would give two sets under one name.

### A field `backstage=true`

The node gives facts, and the client derives a type (ADR 0126 item 5).
"Backstage" is a name of the clients. A fact field stays true when the
clients change the group.

### The token `curator` of a playlist link in the set

musicindex ADR 0158 R-AGREED-3 item 2 puts a curator feed in the group only
when it has an agreed role. The clients read `agreed_roles`, which has no
playlist token. A different set on the node would make the node and a client
that filters a row disagree.

## Consequences

- A client reads the scope "Backstage" with
  `type=publisher&agreed_role_other_than=artist`, and gives the full page.
- The Browse group can read
  `GET /v1/feeds/by-name?medium=publisher&agreed_role_other_than=artist`.

## How This Decision Is Checked

### Mechanical

`tests/adr0133_agreed_role_filter_tests.rs` proves these rules:

- `GET /v1/search?type=publisher&agreed_role_other_than=artist` keeps a feed
  with an agreed `label`, and a feed with agreed `artist` and `label`. It
  removes a feed with only agreed `artist`, and a feed with no agreed role
  (§1).
- A request with only the field and `type=publisher` runs (§2).
- `type=feed` with the field gives `unsupported_filter`. A value with two
  tokens gives `invalid_filter` (§1 and §2).
- `GET /v1/feeds/recent?medium=publisher` and
  `GET /v1/feeds/by-name?medium=publisher` with the field keep the same feeds
  as the search. `GET /v1/artist-names` with the field gives
  `unsupported_filter` (§2).
- `search_filters` and `list_filters` list the field for `publisher` (§2).

The guards of ADR 0044 cover the parameter in the OpenAPI document.
