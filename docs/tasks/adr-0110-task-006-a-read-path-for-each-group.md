# ADR 0110 Task 006: Each Group Has Its Read Path

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §5.4,
§6, §8.3 and §8.4.

Repository: `stophammer`. It needs task 005.

## Goal

The node serves each `group` route of the table of §6.7 at `/v1`, at
`/music/v1` and at `/{group}/v1` for each other group that it holds. Each
read gives only the rows of the group of its path. Each read function takes
the group as a typed value. A test compares the routes with the table.
Publisher rows keep the rule of today in this task. Task 007 changes them.

## Steps

1. `src/query.rs`: each read function of a `group` route takes a
   `MediumGroup` argument. The router sets the value from the path. A read
   with no group does not compile (§6.3).
   - A feed of another group gives the answer of a feed that the node does
     not hold (§6.2). A track is in the group of its feed. Join `tracks` to
     `feeds` on `feed_guid` and filter `feeds.medium_group`.
   - The two reads with no medium filter today get the filter: `GET
     /v1/tracks` by artist name and the track count of the publishers route
     (ADR 0110 Context).
   - The `medium` parameter keeps its rules in each path, for the mediums of
     the group (§6.4). With no `medium`, a list uses the default medium of
     the group. `all` gives each medium of the group.
   - `GET /v1/feeds/playlist-publishers` reads `musicL` feeds, so other
     paths give an empty list. `GET /v1/guid-changes` gives an empty list on
     each path.
2. The search index (§5.4, §6.5): `search_entities` gets a group column on
   each feed row and each track row. A `publisher` row has no group. Each
   search path reads only the rows of its group. On `/podcast/v1/search`,
   `medium` takes `podcast` and `podcastL`. `sync_source_read_models_for_feed`
   writes the rows of each group of the node. The migration fills the
   column from `feeds.medium_group`. Follow ADR 0100 item 2 for a rebuild.
3. The router (`build_router`, primary and community): nest the `group`
   routes once for each group of the node. A path of a group that the node
   does not hold gives 404. `node` and `operator` routes stay at their paths
   of today (§6.7). A community node uses the stored group set of its
   primary (task 002).
4. `GET /v1/node/capabilities` and each `/{group}/v1/node/capabilities` give
   the names of their path and the field `medium_groups` (§8.3).
   `entity_types` does not change.
5. `GET /node/publisher-feeds` on both routers (§8.4): the GUID, the source
   URL and the time of the last change of each held publisher feed. It pages
   as `GET /v1/feeds/recent` does. It gives no item and no group.
6. A route class table in code: each route of the primary router and of the
   community router has the class `group`, `node` or `operator` (§6.7).
   The test `each_route_has_a_class` fails for a route with no class. Its
   failure message names ADR 0110 §6.7 and tells the author to add the route
   to the table.
   Main session choice of 2026-11-28:
   - One function `group_routes()` gives the `group` routes with paths
     that do not start with `/v1`, for example `/feeds/{guid}`.
     `build_router` and `build_readonly_router` nest it once for each
     held group, with a layer `Extension(group)` on each nest.
   - A handler of a `group` route reads `Extension<MediumGroup>`. Each
     `db` or `query` read function that the handler calls takes
     `MediumGroup` as an argument. That argument is the compile check of
     §6.3. A test that calls each route on each path finds a missing layer.
   - The `operator` routes at `/v1/...` stay on the outer router. Axum
     0.8 merges two method sets on one path. If it does not, stop and
     report.
   - The work has two parts. Part A is steps 1, 2, 3 and 6, with
     criteria 1 to 5, 8 and 9. Part B is steps 4, 5 and 7, with
     criteria 6 and 7. The main session commits each part.
7. `src/openapi.rs`: the document gives the paths of each group of the node.
   Update `tests/fixtures/v1-schema-fields.json` for `medium_groups` and the
   new route. Document the paths in `docs/API.md` and `api.html`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Medium group type | reuse | `stophammer-parser/src/lib.rs` | `MediumGroup` of task 001 is the typed value |
| Read functions | extend | `src/query.rs` | Each handler of a `group` route gets the group argument |
| Search index | extend | `src/search.rs` | The index gets a group column. The row types of ADR 0100 item 7 do not change |
| Search index write | extend | `src/db.rs` | `sync_source_read_models_for_feed` |
| Router | extend | `src/api.rs` | `build_router` nests the group routes |
| Capabilities | extend | `src/query.rs` | `handle_capabilities` |
| Feed page cursor | reuse | `src/query.rs` | The cursor of `GET /v1/feeds/recent` pages `GET /node/publisher-feeds` |
| OpenAPI document | extend | `src/openapi.rs` | `spec_value()` gives the group paths |

## Acceptance Criteria

Each criterion is mechanical. Each test goes in
`tests/adr0110_read_paths_tests.rs`, except where the line names another
file.

1. With no `NODE_MEDIUMS`, each existing test passes. `/music/v1/...` gives
   the same answer as `/v1/...` for each `group` route of the fixture.
   `/podcast/v1/feeds/recent` gives 404. Test:
   `a_music_node_serves_v1_and_music_v1`.
2. **No path gives a row of another group.** A fixture on a node with
   `music,podcast` holds music, `musicL` and podcast feeds. A podcast episode
   has an author with the same name as a music artist. The test calls each
   `group` route of the route class table on each path. It fails when a
   feed, a track, a search hit or a copy row of another group comes back.
   Test: `no_path_gives_a_row_of_another_group`.
3. The GUID of a podcast feed at `GET /v1/feeds/{guid}` gives 404, and at
   `GET /podcast/v1/feeds/{guid}` gives 200. Test:
   `a_feed_read_gives_only_its_group`.
4. A feed that changes from `music` to `podcast` and is accepted leaves the
   `/v1` lists, and its tracks leave `/v1` with it. Test:
   `a_medium_change_moves_the_rows_to_the_other_path`.
5. The routes of the primary router and of the community router agree with
   the route class table. Test: `each_route_has_a_class`.
6. `/v1/node/capabilities` gives `medium_groups`. `GET /node/publisher-feeds`
   gives a publisher feed with no held target. Test:
   `node_routes_give_the_groups_and_the_publisher_feeds`.
7. A community node that applies a podcast `FeedUpserted` after its primary
   added `podcast` gives no `/podcast/v1` path until it starts again (§2.4).
   Test: `a_community_node_serves_a_new_group_after_a_restart`.
8. The ADR 0044 contract guards, the ADR 0100 search tests and the migration
   hash guard pass.
9. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.

## Open points

- Main session choice of 2026-11-28, open: the OpenAPI document gives the
  `/{group}/v1` paths of each group that the build knows, not only of the
  groups that the node holds. The document functions take no node state.
  A node that does not hold a group gives status 404 on its paths.
