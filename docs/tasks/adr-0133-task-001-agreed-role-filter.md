# ADR 0133 Task 001: The Filter Of The Agreed Roles

Owner: [ADR 0133](../adr/0133-a-filter-keeps-the-feeds-with-an-agreed-role.md).

Repository: `stophammer`, branch `main`.

## Goal

The shared filter takes the positive field `agreed_role_other_than` for
`publisher` rows. It keeps a feed whose `agreed_roles` holds a minimum of one
token that is not the value. The search and the lists read the feeds from the
copy of the artist list.

## Operator Choices

1. Operator choice, on the proposal of the main session: the name is
   `agreed_role_other_than`, a fact filter. ADR 0133 "Alternatives
   Considered" gives the names that the main session refused.
2. Operator choice, on the proposal of the main session: no count field. The
   full page gives the scope count of musicindex ADR 0118 R-QUERY-9.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Table of the filter fields | extend | `src/query.rs` | One new row near `name: "role"`, with the row type `publisher` (ADR 0126 item 53). |
| Parse of a role token | reuse | `src/query.rs` | The `role` and `not_role` branch with `rel_tokens` gives the value rule (ADR 0124 §3). |
| Values of the filter | extend | `src/search.rs` | `SearchFilterValues` gets one field for the token. `has_positive` counts it. |
| Resolve of the role feeds | extend | `src/query.rs` | `resolve_filter_roles` intersects the GUIDs of the agreed roles with `role_feeds`. The SQL does not change. |
| Copy of the artist list | reuse | `src/query.rs` | The `publisher` rows of `ArtistNameList` hold `agreed_roles` from `link_facts`. |
| Test setup of a publisher row | reuse | `tests/adr0076_search_link_facts_tests.rs` | The helpers make confirmed links with a `rel` on the two sides. |

## Acceptance Criteria

Mechanical, in `tests/adr0133_agreed_role_filter_tests.rs`:

1. `GET /v1/search?type=publisher&agreed_role_other_than=artist` keeps a feed
   with agreed `label` and a feed with agreed `artist` and `label`. It removes
   a feed with only agreed `artist` and a feed with no agreed role.
2. A request with only the field and `type=publisher` gives `200`.
3. `type=feed` with the field gives `unsupported_filter`. The value
   `label artist` gives `invalid_filter`.
4. `GET /v1/feeds/recent?medium=publisher` and
   `GET /v1/feeds/by-name?medium=publisher` with the field keep the same
   feeds as the search. `GET /v1/artist-names` with the field gives
   `unsupported_filter`.
5. `search_filters` and `list_filters` of `GET /v1/node/capabilities` list
   the field for `publisher`.
6. `tests/openapi_document_tests.rs` and the ADR 0044 guards pass.

Visual: none in this repository.
