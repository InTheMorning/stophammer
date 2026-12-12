# Publisher Link Counts Task 001: Conflict Rows And One-Way Links

Owners: [ADR 0061](../adr/0061-a-publisher-read-counts-its-listed-artists.md)
§1 for the artist lists, and
[ADR 0126](../adr/0126-the-lists-and-their-rows.md) item 14 for the link
facts.

Repository: `stophammer`, branch `main`. The main session did this task.

## Goal

A row of a publisher feed lets a client tell three cases:

- A feed with one or more one-way links.
- A feed whose album links all have a role conflict.
- A feed with no album link.

A conflict row is in no artist list of the feed.

## Operator Choices

The orchestrator session sent the two requests for the operator on
2026-12-12.

1. Operator choice: a listed album with `role_agreement` `conflict` is not in
   `unconfirmed_release_artists` and not in `unconfirmed_release_artist_count`.
   The source is musicindex ADR 0132 item 84. Archived ADR 0049 §6a put that
   artist in the unconfirmed list. ADR 0061 §1 now states the rule.
2. Operator choice: each row with `two_way_link_count` also gives
   `one_way_link_count`. The source is open choice 6 of
   `docs/tasks/api-task-032.md` in musicindex-lib.
3. Operator choice (2026-12-12), on the proposal of the main session:
   the name is `one_way_link_count`. The request asked for the name that
   ADR 0068 suggests. ADR 0068 suggests no name, so the name follows
   `two_way_link_count`.
4. Operator choice (2026-12-12), on the proposal of the main session:
   `distinct_release_artist_count` and `distinct_release_artists` do not
   change. They count each album that names the feed, also an album with a
   role conflict. ADR 0061 §2 keeps their meaning, and they count a statement
   of the album, not a link.
5. Operator choice (2026-12-12), on the proposal of the main session:
   no count of one-way playlist links is added. The request named the album
   links only.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Artist lists of a publisher feed | extend | `src/query.rs` | `confirmed_and_unconfirmed_release_artists` skips a conflict row. |
| Link facts of a publisher feed | extend | `src/query.rs` | `link_facts` and `LinkFacts` get the one-way count. Each row type with `two_way_link_count` gives it. |
| Test setup of a publisher row | reuse | `tests/adr0076_search_link_facts_tests.rs` | `ingest`, `names`, `lists`, `search_row` and `by_name_row`. |

## Acceptance Criteria

Mechanical:

1. A publisher feed with one conflict row gives empty
   `confirmed_release_artists` and `unconfirmed_release_artists`, and the two
   counts are 0 (`a_conflict_row_is_in_no_release_artist_list`,
   `different_role_sets_are_not_a_confirmed_link`).
2. The rows of `GET /v1/search`, `GET /v1/feeds/by-name`,
   `GET /v1/feeds/recent` and `GET /v1/artist-names` give
   `one_way_link_count` 1 for a feed with one claim. They give 0 for a feed
   with one conflict row and for a feed with no album link
   (`one_way_link_count_tells_a_claim_from_a_conflict_and_from_no_link`).
3. Without `include=link_facts`, a row gives no `one_way_link_count` (the same
   test).
4. `tests/openapi_document_tests.rs` passes with the field in
   `docs/openapi.json` and `tests/fixtures/v1-schema-fields.json`.

Visual: none.

## Limits

- The node holds a publisher feed in a group only when the feed lists a held
  feed (ADR 0110 §7.6). So the test feed with no album link lists one
  playlist.
- An album that names the feed, and that the feed does not list, gives no row
  to the `publisher` view of the feed. It is not in `one_way_link_count`.
