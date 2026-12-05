# ADR 0124 Task 001: The Search Filters Publisher Feeds By Role

Owner: [ADR 0124](../adr/0124-a-search-filters-publisher-feeds-by-role.md).

Repository: `stophammer`, branch `main`. Only the node changes.

## Goal

`GET /v1/search?type=publisher` takes `role` and `not_role`. The node keeps
the role set of each publisher feed in the copy of the artist list
(ADR 0119). The search SQL reads the GUIDs that match as one bound value. `GET /v1/node/capabilities` gives `search_role_filter`.

Read ADR 0124 §1 to §5 before the first step. The ADR is the authority. Stop
and report when this file and the ADR disagree.

## Steps

1. `src/query.rs` near `link_facts` (line 2578): add a function
   `fn role_set(rows: &[PublisherResponse], facts: &LinkFacts) -> BTreeSet<String>`.
   - It holds each token of `facts.stated_rels`.
   - It adds `curator` when a row of `rows` has all these conditions:
     `row.direction == "publisher_to_playlist"`, `is_confirmed_link(row)`,
     `row.role_agreement.as_deref() == Some("both")`, and
     `rel_tokens(publisher_rel)` holds `curator` (ADR 0124 §2).
   - The doc comment names ADR 0124 §1 and §2 and musicindex ADR 0081
     R-CURATOR-3 item 5.
2. `ArtistNameList` (line 6602): add the field
   `role_feeds: BTreeMap<String, Vec<String>>`, from each role token to the
   sorted GUIDs of the publisher feeds whose role set holds it. In
   `build_artist_name_list` (line 6650), keep the result of
   `load_publisher` in a variable, calculate `link_facts` and `role_set`
   from it, and fill the map. Do not call `load_publisher` two times for
   one feed. Add a method that gives the GUIDs of one token, or an empty
   slice.
3. `SEARCH_FILTERS` (line 502): add `role` and `not_role`, each with the
   types `&["publisher"]`. `repeats()` already makes `not_role` an
   exclusion.
4. `src/search.rs` `ValueFilters` (line 439): add
   `role: Option<String>`, `not_roles: Vec<String>`,
   `role_feeds: Option<Vec<String>>` and `not_role_feeds: Vec<String>`.
   - `has_positive` includes `role`.
   - `SearchFilters::exclusion_count` includes `not_roles.len()`.
   - `push_conditions`: when `role_feeds` is `Some`, push
     `e.entity_id IN (SELECT value FROM json_each(?N))` with the GUIDs as one
     JSON array text. When `not_role_feeds` is not empty, push
     `e.entity_id NOT IN (SELECT value FROM json_each(?N))`. Make sure that
     `e` is the alias of `search_entities` in each SQL form that calls
     `push_conditions` (the rank form, the date form and each keyed form).
     A publisher entity has its feed GUID in `entity_id`.
   - These two conditions need no join of `feeds`.
5. `parse_search_request` (line 7342), in the loop of check 3: read `role`
   and `not_role` with `rel_tokens(value)`. A result with exactly one token
   sets `role`, or pushes to `not_roles`. Any other result gives
   `invalid_filter` with the text "{name} must be one role token". Put the
   two names into `SEARCH_VALUE_FILTERS`, or add a separate branch before
   the text filters, whichever is smaller.
6. `handle_search` (line 7623): after the parse, when `role` is set or
   `not_roles` is not empty, read the copy with
   `state.list_copies.artist_names.get(&conn, group)` (as at line 7190, in
   the same blocking context as the search). Set `role_feeds` to the GUIDs
   of the `role` token. Set `not_role_feeds` to the union of the GUIDs of
   each `not_roles` token, without duplicates. A feed with no role set is in
   no list, so `not_role` keeps it.
7. Capabilities (line 8264): add `"search_role_filter"` with the comment
   `// ADR 0124 §5.` `search_filters` lists the new names through
   `SEARCH_FILTERS`.
8. `src/openapi.rs` `search_filter_params` (line 1547): add a match arm for
   `role` and `not_role`. Text: "One role token, normalized as ADR 0049
   section 6. The role set of a publisher feed is its `stated_rels`, plus
   `curator` for a confirmed playlist link whose two sides agree on
   `curator`. A feed with no role set does not match `role`, and
   `not_role` keeps it. ADR 0124." If `tests/fixtures/v1-schema-fields.json`
   or a capability fixture lists the capability names or the search
   parameters, add the new names there.
9. `docs/API.md`: in the search filter section, add `role` and `not_role`
   with one short paragraph on the role set, the lag of the copy (ADR 0119),
   and the capability `search_role_filter`.
10. Add `tests/adr0124_search_role_filter_tests.rs`. Use the helpers of
    `tests/adr0068_link_fact_filter_tests.rs` and
    `tests/adr0102_playlist_publishers_route_tests.rs` as a model for
    publisher feeds, music feeds, playlists and confirmed links. Ingest all
    rows before the first search, because the first read builds the copy
    (ADR 0119 §2). Tests:
    - `a_role_filter_keeps_only_the_feeds_with_the_token`: three publisher
      feeds, with `label`, `artist` and no role. `type=publisher&role=label`
      gives only the first. With `limit=1` and `sort=name`, two pages give
      only the feeds with the token and the cursor operates.
    - `curator_needs_a_playlist_link_that_agrees_on_curator`: a feed with a
      confirmed playlist link with `rel="curator"` on the two sides gives a
      row. A feed with a confirmed playlist link with `rel="artist"` on the
      two sides, a feed with `curator` on the publisher side only, and a
      feed whose playlist does not name it back give no row.
    - `not_role_removes_the_token_and_keeps_a_feed_with_no_role`: a request
      with only `type=publisher&not_role=label` gives `200` with the feeds
      that are not `label`, including the feed with no role.
    - `a_role_filter_on_another_type_is_unsupported`: `role` with no `type`
      and with `type=feed` give `unsupported_filter`.
    - `a_role_value_must_be_one_token`: an empty value and a value with two
      tokens give `invalid_filter`. A second `role` gives `invalid_filter`.
    - `eleven_exclusions_with_not_role_give_the_limit_error`.
    - `the_capabilities_name_the_role_filter`: `search_role_filter` is in
      the capabilities, and `search_filters` lists `role` and `not_role` for
      `publisher` and for no other type.
    - `the_role_set_matches_the_publisher_view`: for each feed of the tests,
      `role=TOKEN` gives the feed exactly when `stated_rels` of
      `GET /v1/feeds/{guid}?include=publisher` holds the token, or when the
      token is `curator` and that read gives a confirmed playlist link that
      agrees on `curator`.
    Each assertion message names ADR 0124 and the fix.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Link facts | reuse | `src/query.rs` | `link_facts`, `is_confirmed_link` and `rel_tokens` give the role tokens. ADR 0124 §1 forbids a second role rule |
| Artist list copy | extend | `src/query.rs` | `ArtistNameList` and `build_artist_name_list` already read `load_publisher` for each publisher feed. The copy gets the role map |
| List copy store | reuse | `src/query.rs` | `ListCopies` and `ListCopy::get` give the copy and the rules of ADR 0119 |
| Search filter table | extend | `src/query.rs` | `SEARCH_FILTERS` feeds the handler, the capabilities and the OpenAPI text |
| Search value filters | extend | `src/search.rs` | `ValueFilters::push_conditions` adds each value condition to each SQL form |

## Checks

Mechanical:

- `cargo build && cargo test --features test-util`
- `cargo clippy --all-targets --features test-util -- -D warnings`
- `cargo clippy --all-targets -- -D warnings`
- `cargo fmt -- --check`

No visual criterion applies. The manual check of ADR 0124 runs after the
deploy.

## Rules For The Delegate

- Write prose in Simplified Technical English. Read
  `/home/citizen/.agents/skills/asd-ste100/SKILL.md` first.
- Do not commit. Leave the change in the working tree and report it.
- Do not change files outside this list: `src/query.rs`, `src/search.rs`,
  `src/openapi.rs`, `tests/fixtures/v1-schema-fields.json`, a capability
  fixture of `tests/fixtures/` when step 8 needs it, `docs/API.md` and the
  new test file.
- Stop and report when a step needs a design choice that this file does not
  give.
