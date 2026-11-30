# ADR 0115 Task 002: The Route Of The Podcast Plays

Owner: [ADR 0115](../adr/0115-a-song-gives-the-podcast-episodes-that-play-it.md)
§2.1 to §2.4, §3 and §4.

Repository: `stophammer`. No other repository changes.

Start this task after the main session commits task 001.

## Main Session Choices

Main session choices of 2026-11-30. They are not operator decisions.

- `read_routes` adds the route only in the music nest, and only when the node
  holds the group `podcast`. Thus the router of `/podcast/v1` and the router
  of a node without `podcast` do not have the route, and axum gives 404.
  The handler has no group check.
- `RouteClass` gets the variant `MusicPath` for the route of §4. The OpenAPI
  expansion gives a `MusicPath` route at `/v1` and `/music/v1` only.
- The OpenAPI document gives the route on each build, as ADR 0110 §12 point 5
  does for the group paths. A node without `podcast` gives 404.

## Goal

1. `GET /v1/feeds/{guid}/tracks/{track_guid}/podcast-plays` and
   `/music/v1/...` with the response of ADR 0115 §2.2.
2. `podcast_plays` in `capabilities` under the condition of §3.1.
3. The route class, the OpenAPI path, the schema fields and `docs/API.md`.

## Files To Read

- `docs/adr/0115-a-song-gives-the-podcast-episodes-that-play-it.md`
- `src/podcast_plays.rs` (task 001)
- `src/query.rs`: `QueryResponse`, `Pagination` and `ResponseMeta` (line 40
  to 146), `FeedCopiesResponse` (line 1087), which has a field beside `data`,
  `handle_get_feed_track` (line 4137), `handle_capabilities` (line 7658),
  `group_routes` (line 8285), `read_routes` (line 8328),
  `response_schemas` (line 8358)
- `src/api.rs`: `ROUTE_CLASSES` and `RouteClass` (line 2098)
- `src/openapi.rs`: `document` (line 40), `spec_value` (line 71)
- `src/node_mediums.rs`: `NodeGroups::holds` (line 162)
- `tests/adr0110_read_paths_tests.rs`: `state_with_groups` (line 105),
  `two_group_state` (line 130), `a_community_node_serves_a_new_group_after_a_restart`
  (line 797), `each_route_has_a_class` (line 857),
  `openapi_lists_each_group_path` (line 909)
- `tests/adr0044_contract_guard_tests.rs`, `tests/adr0044_schema_refs_tests.rs`,
  `tests/fixtures/v1-schema-fields.json`
- `docs/API.md`: line 2113 to 2125 and line 2647 to 2732

## Files To Change

- `src/query.rs`, `src/api.rs`, `src/openapi.rs`
- `tests/adr0110_read_paths_tests.rs` (only the handling of `MusicPath`)
- `tests/fixtures/v1-schema-fields.json`
- `tests/adr0115_podcast_plays_route_tests.rs` (new)
- `docs/API.md`, `api.html`

## Do Not Touch

- `src/podcast_plays.rs`, except a bug fix that you report.
- The include of ADR 0115 §2.5. Task 003 adds it.
- `migrations/`, `src/schema.sql`, `stophammer-crawler/`,
  `stophammer-parser/`, `docs/adr/`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Play query | reuse | docs/tasks/adr-0115-task-001-podcast-play-query.md | Task 001 makes `src/podcast_plays.rs` with the rule of §1. This task calls it |
| Query envelope | extend | src/query.rs | A response type with the two counts beside `data`, as `FeedCopiesResponse` does |
| Opaque cursor helpers | reuse | src/query.rs | `encode_cursor` and `decode_cursor` |
| Group read routes | extend | src/query.rs | `read_routes` adds the route to the music nest |
| Route classes | extend | src/api.rs | The variant `MusicPath` for ADR 0115 §4 |
| Group path expansion of OpenAPI | extend | src/openapi.rs | `document` gives a `MusicPath` route at `/v1` and `/music/v1` only |
| Capabilities | extend | src/query.rs | `handle_capabilities` applies the condition of §3.1 |

## Steps

1. In `src/query.rs`, add `PodcastPlaysResponse` with `data`,
   `podcast_play_count`, `podcast_count`, `pagination` and `meta`, and
   `PodcastPlayItem` with the row fields of ADR 0115 §2.2. Derive
   `ToSchema`, and register both in `response_schemas`.
2. Add `handle_podcast_plays`. It takes the path GUIDs and `limit` and
   `cursor` as the common query parameters. It runs the database read in
   `spawn_blocking` with the read pool:
   - An unknown song of the group `music` gives 404, with the text of
     `handle_get_feed_track`.
   - The cursor is the `PlayCursor` of task 001, encoded with
     `encode_cursor`. A cursor that does not decode gives 400, as other
     list routes do.
3. In `read_routes`, when `groups.holds(MediumGroup::Podcast)`, add the
   route `/feeds/{guid}/tracks/{track_guid}/podcast-plays` to the music nest
   only. Both `/v1` and `/music/v1` get it.
4. In `src/api.rs`, add `RouteClass::MusicPath` and the `ROUTE_CLASSES` row
   of the route. Change `each_route_has_a_class` and
   `openapi_lists_each_group_path` to accept the variant. Their failure
   messages name ADR 0110 §6.7 or ADR 0115 §4.
5. In `src/openapi.rs`, add the path to `spec_value` with a `$ref` to
   `PodcastPlaysResponse`. In `document`, give a `MusicPath` route at `/v1`
   and `/music/v1` only.
6. In `handle_capabilities`, add `podcast_plays` to `capabilities` when the
   condition of §3.1 is true. The handler needs the path group:
   take `Extension(group)` as `handle_get_track` does.
7. Add each new property to `tests/fixtures/v1-schema-fields.json`.
8. In `docs/API.md`, add a section after `GET /v1/feeds/{guid}/tracks/{track_guid}`
   with the route, the JSON example of ADR 0115 §2.2, the null fields, the
   sequence, the 404 cases and the capability. Add the capability to the
   capabilities section. Add the route to `api.html`.

## Acceptance Criteria

Each criterion is mechanical. Each one is a test in
`tests/adr0115_podcast_plays_route_tests.rs`, except where the line names a
different file.

1. §2.2: a song with plays in two podcasts gives the rows, a
   `podcast_play_count` and a `podcast_count` of the fixture, and the
   fields of §2.2 with their types.
2. §2.3: `limit=1` pages over three plays. Each page gives one row, the
   sequence of §2.3, and `has_more` false on the last page.
3. §2.4: an unknown song gives 404. A held song with no play gives an empty
   `data` and counts of 0. A podcast episode GUID at the music path gives
   404.
4. §3.1: on a node with `music` and `podcast`, `/v1/...` and `/music/v1/...`
   give 200, and `/podcast/v1/...` gives 404.
5. §3.1: on a node with `music` only, the route gives 404, and
   `/v1/node/capabilities` does not name `podcast_plays`.
6. §3.2: `/v1/node/capabilities` of a node with `podcast` names
   `podcast_plays`. `/podcast/v1/node/capabilities` does not name it.
7. §3.4: a community node with stored groups `music` and `podcast` gives the
   route. With `music` only, it gives 404. Use the pattern of
   `a_community_node_serves_a_new_group_after_a_restart`.
8. §4: `each_route_has_a_class` and `openapi_lists_each_group_path` pass. The
   OpenAPI document has the path at `/v1` and `/music/v1`, and not at
   `/podcast/v1`. These tests are in `tests/adr0110_read_paths_tests.rs`.
9. The three `adr0044` tests pass.
10. The gate of the crate passes.

## Test Commands

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Escalation Triggers

Stop and report to the main session in these cases:

- `handle_capabilities` cannot take the path group without a change to
  `node_routes`.
- A change to `RouteClass` breaks a test of a file that this task does not
  name.
- `src/podcast_plays.rs` needs a change that is not a bug fix.

## Prompt for lower-context coding model

You are implementing one bounded task from a larger plan.

Implement only this task. Do not redesign the architecture.

Read:
- docs/tasks/adr-0115-task-002-podcast-plays-route.md
- docs/adr/0115-a-song-gives-the-podcast-episodes-that-play-it.md
- each file of "Files To Read" in the task file

Goal:
- The steps of the task file.

Constraints:
- Write prose and comments in Simplified Technical English. The skill is
  /home/citizen/.agents/skills/asd-ste100/SKILL.md.
- Use the rust-dev skill for Rust code.
- Do not commit. Do not run a git command that writes. The main session
  examines the diff and commits.

Do not touch:
- The list "Do Not Touch" of the task file.

Acceptance criteria:
- The list "Acceptance Criteria" of the task file.

Test commands:
- The commands of the task file.

At the end, report:
1. files changed
2. tests run
3. behavior changed
4. deviations from task
5. unresolved concerns
