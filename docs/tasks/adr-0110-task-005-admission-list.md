# ADR 0110 Task 005: A Group Can Admit Only The Feeds Of A List

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §3.

Repository: `stophammer`. It needs task 004.

## Goal

A group with `MEDIUM_ADMISSION_<GROUP>=list` accepts a feed only from a URL
of its list, or after a recorded move from a URL of the list. The primary
gives `PUT /ingest/admission/{group}` and
`GET /v1/admission/{group}/unlisted`. The deploy of our node keeps
`NODE_MEDIUMS` unset, so this task changes no answer of our node.

The admission type has the values `open` and `list` today. A subsequent
record can add a third value. Keep each match on the admission value in one
function of `src/node_mediums.rs`, so a new value is one change there.

## Steps

1. A migration, `src/schema.sql` and its hash line: a table
   `medium_admission_urls(medium_group TEXT NOT NULL, url TEXT NOT NULL,
   PRIMARY KEY (medium_group, url))`. The list is not in the event log
   (§3.4).
2. The admission check (§3.3) runs in `handle_ingest_feed` after the group
   check of task 003 and before the chain, out of the chain list (§3.7). For
   a `list` group, the feed is admitted when one of these is true:
   - The request URL is on the list of the group.
   - The node recorded a move of the feed from a URL of the list: a
     permanent redirect or an `itunes:new-feed-url` (ADR 0052). Find the
     table of the recorded moves in `src/db.rs`.
   An observed URL alone does not admit a feed. A feed at an unlisted URL
   with the `podcast:guid` of a listed feed is refused. The refusal reason
   starts with `[medium_group]`. A publisher feed skips this check (§3.8).
3. `PUT /ingest/admission/{group}` on the primary router only, with the body
   `{"crawl_token": "...", "urls": [...]}` (§3.5):
   - The answer gives `added` and `removed`.
   - A wrong token gives 403. An empty `urls` gives 400 and keeps the list.
   - A group that the node does not hold, or that is not `list`, gives 409.
   - Compare the token with `subtle::ConstantTimeEq`, as for
     `POST /ingest/feed`.
4. `GET /v1/admission/{group}/unlisted` on the primary router only (§3.9).
   It needs the admin token (ADR 0056). Each row gives `feed_guid`,
   `source_url`, `title` and the time of the last accepted ingest. A feed
   that moved from a listed URL is not a row. A group that the node does not
   hold, or that is not `list`, gives 409.
5. `src/openapi.rs`: the two routes are in the primary document only. Add
   the response types to `response_schemas()` and their fields to
   `tests/fixtures/v1-schema-fields.json`. Document the routes in
   `docs/API.md` and `api.html`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Crawl token check | reuse | `src/api.rs` | The check of `POST /ingest/feed` |
| Admin token check | reuse | `src/api.rs` | The check of the other admin routes (ADR 0056) |
| Recorded moves | reuse | `src/db.rs` | The rows that ADR 0052 writes for a redirect and an `itunes:new-feed-url` |
| Primary-only routes | extend | `src/api.rs` | `build_router` adds the two routes only in the primary branch |
| Primary OpenAPI document | extend | `src/openapi.rs` | `primary_document()` gives the two paths |

## Acceptance Criteria

Each criterion is mechanical. Each test goes in
`tests/adr0110_admission_list_tests.rs`.

1. With `MEDIUM_ADMISSION_PODCAST=list`, the node refuses a podcast whose URL
   is not on the list. After `PUT /ingest/admission/podcast` adds the URL,
   the node accepts it. Test: `a_list_group_admits_only_listed_urls`.
2. A feed that moved from a listed URL with a permanent redirect is
   accepted. A feed at an unlisted URL with the GUID of a listed feed is
   refused. Test: `only_a_recorded_move_keeps_the_admission`.
3. A publisher feed at an unlisted URL that a held music feed names is
   accepted. Test: `a_publisher_feed_skips_the_list`.
4. `PUT /ingest/admission/podcast` gives the added and the removed URLs. An
   empty list gives 400 and keeps the stored list. A wrong token gives 403.
   A group that is `open` gives 409. Test: `the_admission_route`.
5. After a URL leaves the list, `GET /v1/admission/podcast/unlisted` gives
   its feed. A feed that moved from a listed URL is not in the answer. With
   no admin token the route gives 403. Test: `the_unlisted_route`.
6. The community router has no admission route, and the readonly OpenAPI
   document has no admission path. Test:
   `the_community_router_has_no_admission_route`.
7. The ADR 0044 contract guards and the migration hash guard pass.
8. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.
