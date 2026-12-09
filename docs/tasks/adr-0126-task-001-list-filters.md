# ADR 0126 Task 001: The Lists Take The Shared Filter

Owner: [ADR 0126](../adr/0126-the-lists-and-their-rows.md) items 53 to 62.

Repository: `stophammer` (the node), branch `main`. The crawler and the
parser do not change.

## Goal

Five list routes take the filter fields of `GET /v1/search`, with one parser
and one table: `GET /v1/feeds/recent`, `GET /v1/feeds/by-name`,
`GET /v1/feeds/playlist-publishers`, `GET /v1/artist-names` and
`GET /v1/live-items`. The filter applies before the page. A list refuses a
field that it cannot apply. `GET /v1/node/capabilities` gives `list_filters`.

Read ADR 0126 items 52 to 62, and ADR 0100 items 15 to 21, before the first
step. The ADR is the authority. Stop and report when this file and the ADR
disagree. Do not change a rule of the search: each existing search test must
pass with no change.

## Steps

1. `src/query.rs`: move "Check 3" of `parse_search_request` into one
   function. "Check 3" is the loop that fills `crate::search::SearchFilters`.
   An example of the function is
   `parse_filter_fields(pairs, row_types) -> Result<SearchFilters, Box<Response>>`.
   It also applies "Check 2" for the row types that it gets.
   `parse_search_request` calls it. The errors, their sequence and their
   messages for the search do not change.
2. `SEARCH_FILTERS` stays the one table of ADR 0126 item 53. Change its doc
   comment: the search, the lists and the capabilities read it. Add no
   second table. A list applies a field when `applies_to(row_type)` is true
   for its row type of item 54.
3. `src/search.rs`: add one function that writes the filter conditions for a
   list query. Its input is the parsed filter, the row type and the group of
   the path. Its output is an SQL fragment and its bound values, for a query
   that has the feed in the alias `f` (`feeds`). Use the existing
   `ValueFilters::push_conditions`, `TextFilter::push_conditions` and
   `group_condition`. Add no second form of a condition. Do not make a list
   of each feed that the filter keeps (ADR 0126 item 56).
   - Join the index row with `LEFT JOIN search_entities e`. Use the row type
     `feed`, or `playlist` for a playlist medium, or `publisher`.
   - A value field reads `f`. A feed with no index row has no text. A
     positive text field does not keep it, and a text exclusion does not
     remove it. Thus a condition of the form `e.rowid NOT IN (...)` must
     accept a null `e.rowid`.
   - For a `publisher` row, the group comes from `group_condition`, as in
     the search (ADR 0110 §7.6). Do not drop a publisher feed of the path.
4. `role` and `not_role`: fill `role_feeds` and `not_role_feeds` from the
   copy of the artist list, as the search handler does. The search handler
   is in `query.rs`. Move that code into one function that the search and
   the lists call. The role set is the full set of ADR 0124 §1 and §2.
5. Each handler of the five routes reads the raw query (`RawQuery`) beside
   its typed query. It calls the parser of step 1 with the row type of
   ADR 0126 item 54:
   - `GET /v1/feeds/recent` and `GET /v1/feeds/by-name`: `feed` when the
     `medium` of the request has the index row type `feed` or `playlist`.
     `publisher` for `medium=publisher`. With `medium=all` or another
     medium, each field gives `unsupported_filter`.
   - `GET /v1/feeds/playlist-publishers` and `GET /v1/live-items`: as in the
     table of item 54.
   - `GET /v1/artist-names`: only the fields that apply to `feed` and also
     to `publisher`. Each other field gives `unsupported_filter`.
   A list request with no filter field gives the same response as now, with
   no extra database read.
6. `GET /v1/feeds/recent` and `GET /v1/feeds/by-name`: add the conditions of
   step 3 to the SQL of the route, before `LIMIT`. The conditions and
   `artist_key` or `named_feed_guid` apply together. `filtered_scan`
   (item 25) examines only the rows that the conditions keep.
7. `GET /v1/feeds/playlist-publishers`: read, in one query, which feeds of
   the rows of the copy the filter keeps. Use the conditions of step 3 with
   the GUIDs of the copy bound through `json_each`. Keep those rows before
   the cursor and `limit` select the page.
8. `GET /v1/artist-names` (ADR 0126 item 59):
   - A `publisher` row stays when the filter keeps its publisher feed, with
     the row type `publisher`. Its fields do not change.
   - A `name` row keeps the releases of `name_releases` that the filter
     keeps, with the row type `feed`. Read these releases, their track
     counts and their dates in one query. `release_count`,
     `release_track_counts` and `newest_release_at` come from the kept
     releases. A `name` row with no kept release is not in the response.
   - With `sort=date` and a filter, compute the dates first. Then sort all
     kept rows with the rules of item 40, and apply the cursor after that.
     The cursor holds the computed date. With `sort=name`, the sequence
     does not change.
   - With no filter, the read does not change, and the copy does not change.
9. `GET /v1/live-items`: add the conditions of step 3 to the query of
   `list_live_items`. They read the feed of the live item. Apply them in
   each `view`, before `limit`. `title` reads the title of the feed.
10. `handle_capabilities`: add `list_filters` with the shape of ADR 0126
    item 61, built from `SEARCH_FILTERS`. Do not write a field name by hand.
11. `src/openapi.rs`: declare each field on each of the five routes. Its
    description names the row types of item 54. The `400` of each route
    gives the body of ADR 0100 item 21. Add `list_filters` to the capabilities schema. Add each
    new property to `tests/fixtures/v1-schema-fields.json`. Write
    `docs/openapi.json` again with the command that
    `tests/openapi_document_tests.rs` gives.
12. `docs/API.md`: in the section of each of the five routes, give the
    fields, the row type and the errors. In the capabilities section, give
    `list_filters`. Cite ADR 0126.
13. `tests/adr0126_list_filter_tests.rs`: one test for each bullet of
    ADR 0126 "How This Decision Is Checked", "Mechanical", for items 53 to
    62. Use the helpers of `tests/common/mod.rs` and the patterns of
    `tests/adr0124_search_role_filter_tests.rs` and
    `tests/adr0123_exclusion_only_tests.rs`. A test of a copy calls the build
    directly (ADR 0119 "Consequences").

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Search filter table | reuse | `src/query.rs` | `SEARCH_FILTERS` gives each field and its row types. ADR 0126 item 53 makes it the one table |
| Search filter parser | extend | `src/query.rs` | Check 3 of `parse_search_request` moves into one function that the lists also call |
| Search filter conditions | extend | `src/search.rs` | `ValueFilters::push_conditions`, `TextFilter::push_conditions` and `group_condition` give each condition. Step 3 adds one function that writes them for a list query |
| Role sets of the artist list copy | reuse | `src/query.rs` | `ArtistNameList` holds `role_feeds` (ADR 0124 §4) |
| Artist list copy | reuse | `src/query.rs` | `ArtistNameList` holds `name_releases`. A read with a filter reads the kept releases from the database |
| GUID set binding in list SQL | reuse | `src/query.rs` | `artist_key_only_guids` binds a GUID set through `json_each`. Steps 7 and 8 bind the GUIDs of the copy in the same way |
| Filter error body | reuse | `src/api.rs` | `search_filter_error_response` gives the body of ADR 0100 item 21 |

## Checks

Mechanical:

- `cargo build && cargo test --features test-util`
- `cargo clippy --all-targets --features test-util -- -D warnings`
- `cargo clippy --all-targets -- -D warnings`
- `cargo fmt -- --check`

No visual criterion applies. The manual check of ADR 0126 items 56 and 59
runs after the deploy.

## Rules For The Delegate

- Write prose in Simplified Technical English. Read
  `/home/citizen/.agents/skills/asd-ste100/SKILL.md` first.
- Do not commit. Leave the change in the working tree and report it.
- Do not change files outside this list: `src/query.rs`, `src/search.rs`,
  `src/api.rs`, `src/openapi.rs`, `src/db.rs` only for `list_live_items`,
  `tests/fixtures/v1-schema-fields.json`, a capability fixture of
  `tests/fixtures/` when step 10 needs it, `docs/openapi.json`,
  `docs/API.md` and the new test file.
- Do not change an ADR. When the ADR is wrong or not clear, stop and report.
- Give each new rule in a code comment with its ADR item, for example
  `// ADR 0126 item 59`.
