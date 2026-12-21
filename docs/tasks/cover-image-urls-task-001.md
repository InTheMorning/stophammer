# Cover Image URLs Task 001: Release Covers On Publisher And Name Rows

Owner: [ADR 0126](../adr/0126-the-lists-and-their-rows.md) items 14 and 30,
revised on 2026-12-21.

Repository: `stophammer`, branch `main`.

## Goal

Each `publisher` row with link facts and each `name` row of
`GET /v1/artist-names` gives `cover_image_urls`. A client uses the list to
show a mosaic for a row with no own image (musicindex ADR 0021 R-ART-3 item
2, ADR 0040 R-ART-7 and ADR 0156 item 21, through `entity_artwork` of
musicindex-lib).

## Operator Choices

The orchestrator session sent the request for the operator on 2026-12-21.

1. Operator choice: the field name is `cover_image_urls`, with at most 4
   entries. The website proposed the name and the limit.
2. Operator choice, on the proposal of the main session: a `publisher` row
   gives the field only with `include=link_facts`, as each other link fact
   (ADR 0126 item 16). The values come from the rows of the `publisher` view
   that `link_facts` reads for the other facts, so no statement is added.
3. Operator choice, on the proposal of the main session: a `name` row gives
   the field with no include, as it gives `release_count`. The build of the
   artist list computes it.
4. Operator choice, on the proposal of the main session: no capability name
   is added. A node that does not give the field gives no key, and the client
   then shows its usual placeholder. The same applied to
   `one_way_link_count`.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Link facts of a publisher feed | extend | `src/query.rs` | `link_facts` and `LinkFacts` get the covers. Each row type with `two_way_link_count` gives them. |
| Build of the artist list | extend | `src/query.rs` | `build_artist_name_list` and `music_feed_artist_rows` give the covers of a `name` row. |
| Web URL check | reuse | `src/model.rs` | `model::web_url_or_none` from the parser (ADR 0054 §4). |
| Test setup of a publisher row | reuse | `tests/adr0076_search_link_facts_tests.rs` | The same helpers make the feeds and read the four routes. |

## Rules

- A `publisher` row: read the rows of `load_publisher` in their sequence.
  Take the `remote_feed_image_url` of the confirmed `publisher_to_music` rows,
  then of the confirmed `publisher_to_playlist` rows, then of the
  `publisher_to_music` rows of `one_way_link_count`. Use the predicates of
  `link_facts`. Skip a value that `web_url_or_none` refuses. Stop at 4. Do
  not remove a duplicate.
- A `name` row: take the `image_url` of the releases of `release_count`,
  newest `newest_item_at` first, then by `feed_guid`. A release with no date
  comes last. Skip a value that `web_url_or_none` refuses. Stop at 4. Do not
  remove a duplicate.
- A `publisher` row with no `include=link_facts` gives no key. A row of
  another medium gives no key.

## Acceptance Criteria

Mechanical:

1. A publisher feed with one confirmed album, one confirmed playlist and one
   one-way album gives the three image URLs in that sequence on
   `GET /v1/search`, `GET /v1/feeds/by-name`, `GET /v1/feeds/recent` and
   `GET /v1/artist-names`, each with `include=link_facts`.
2. A publisher feed with 5 confirmed albums with images gives 4 entries.
3. A linked album with no image gives no entry, and the list can be empty.
4. Without `include=link_facts`, a `publisher` row gives no
   `cover_image_urls` key.
5. A `name` row gives the images of its releases newest first, with no
   include, and at most 4.
6. `tests/openapi_document_tests.rs` passes with the field in
   `docs/openapi.json` and `tests/fixtures/v1-schema-fields.json`.

The tests are in `tests/adr0126_cover_image_urls_tests.rs`.

Visual: none in this repository. The website checks its mosaic.

## Query Cost

The `publisher` rows add no statement. `link_facts` reads the same rows of
the `publisher` view as before. The `name` rows add one column to the
statement of `music_feed_artist_rows` in the build. A read of the list reads
the copy in memory.
