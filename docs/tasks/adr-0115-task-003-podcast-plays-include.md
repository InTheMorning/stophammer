# ADR 0115 Task 003: The Include Of The Podcast Play Counts

Owner: [ADR 0115](../adr/0115-a-song-gives-the-podcast-episodes-that-play-it.md)
§2.5 and §3.

Repository: `stophammer`. No other repository changes.

Start this task after the main session commits task 002.

## Main Session Choices

Main session choices of 2026-11-30. They are not operator decisions.

- One function `podcast_plays_allowed(group, &NodeGroups) -> bool` holds the
  condition of ADR 0115 §3.1. Task 002 puts the condition in `read_routes`
  and `handle_capabilities`. This task moves those two checks to the
  function, and the include reads it also.
- `TRACK_INCLUDES` and `FEED_INCLUDES` get `podcast_plays`. When the
  condition is false, the include arm does nothing, and the capabilities
  answer removes the name from `include_params`.
- `GET /v1/tracks` gets the include key `track_list` in `include_params`.
  Its only name is `podcast_plays`.
- The two count fields are `Option<i64>` with
  `#[serde(skip_serializing_if = "Option::is_none")]` on each track type.
  A read without the include gives no new key.

## Goal

`include=podcast_plays` gives `podcast_play_count` and `podcast_count` on
each track of the four reads of ADR 0115 §2.5, under the condition of §3.1.

## Files To Read

- `docs/adr/0115-a-song-gives-the-podcast-episodes-that-play-it.md`
- `src/podcast_plays.rs`: `play_counts` and `play_counts_for`
- `src/query.rs`: `ListQuery` and `ListQuery::includes` (line 168 and 218),
  `ArtistTracksQuery` (line 414), `FEED_INCLUDES` (line 441),
  `TRACK_INCLUDES` (line 644), `TrackSummary` (line 1116), `TrackResponse`
  (line 1149), `ArtistTrackItem` (line 1338), `build_feed_response` and its
  `"tracks"` arm (line 2680 and 2807), `build_track_response` (line 2954),
  `handle_capabilities` (line 7658), `handle_artist_tracks` (line 8021),
  `read_routes` (line 8328)
- `tests/adr0115_podcast_plays_route_tests.rs` (task 002)
- `tests/fixtures/v1-schema-fields.json`
- `docs/API.md`: line 901 to 977, line 2113 to 2375 and line 2647 to 2732

## Files To Change

- `src/query.rs`, `src/openapi.rs` (only the `include` parameter of
  `GET /v1/tracks`)
- `tests/fixtures/v1-schema-fields.json`
- `tests/adr0115_podcast_plays_include_tests.rs` (new)
- `docs/API.md`, `api.html`

## Do Not Touch

- `src/podcast_plays.rs`, except a bug fix that you report.
- The route of task 002, except the move of its condition to
  `podcast_plays_allowed`.
- `migrations/`, `src/schema.sql`, `stophammer-crawler/`,
  `stophammer-parser/`, `docs/adr/`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Play counts | reuse | docs/tasks/adr-0115-task-001-podcast-play-query.md | Task 001 makes `play_counts` and `play_counts_for` in `src/podcast_plays.rs` |
| Include parsing | extend | src/query.rs | `ListQuery::includes`, `TRACK_INCLUDES` and `FEED_INCLUDES` get one name |
| Single track builder | extend | src/query.rs | `build_track_response` gets one include arm |
| Feed track rows | extend | src/query.rs | The `"tracks"` arm of `build_feed_response` reads the counts of its rows in one call |
| Artist track list | extend | src/query.rs | `ArtistTracksQuery` gets `include`, and `handle_artist_tracks` reads the counts of its page in one call |
| Capabilities | extend | src/query.rs | `include_params` applies the condition of §3.1 |

## Steps

1. Add `podcast_plays_allowed` in `src/query.rs`. Change the checks of task
   002 in `read_routes` and `handle_capabilities` to call it.
2. Add `podcast_plays` to `TRACK_INCLUDES` and `FEED_INCLUDES`.
3. Add `podcast_play_count` and `podcast_count` to `TrackResponse`,
   `TrackSummary` and `ArtistTrackItem` as the choices above give them.
4. `build_track_response`: the arm calls `play_counts` when the condition is
   true. Give the builder the `NodeGroups` or a `bool`. Do not read the
   environment.
5. `build_feed_response`: when the request has `tracks` and `podcast_plays`
   and the condition is true, call `play_counts_for` one time with the GUIDs
   of all track rows.
6. `ArtistTracksQuery` gets `include: Option<String>`. `handle_artist_tracks`
   calls `play_counts_for` one time for the rows of the page. Add the
   `include` parameter to the OpenAPI path of `GET /v1/tracks`.
7. `handle_capabilities`: add `track_list` with `podcast_plays`. When the
   condition is false, remove `podcast_plays` from `feed`, `track` and
   `track_list`.
8. Add the new properties to `tests/fixtures/v1-schema-fields.json`.
9. In `docs/API.md`, add the include to the two track routes, to the feed
   `tracks` include and to `GET /v1/tracks`. Give the condition of §3.1 and
   the `track_list` key of the capabilities. Change `api.html` to agree.

## Acceptance Criteria

Each criterion is mechanical. Each one is a test in
`tests/adr0115_podcast_plays_include_tests.rs`.

1. §2.5: `GET /v1/tracks/{guid}?include=podcast_plays` and
   `GET /v1/feeds/{guid}/tracks/{track_guid}?include=podcast_plays` give the
   counts of the route of task 002 for the same song.
2. §2.5: `GET /v1/feeds/{guid}?include=tracks,podcast_plays` gives the counts
   on each track row. A track with no play gives counts of 0.
3. §2.5: `GET /v1/tracks?artist=...&include=podcast_plays` gives the counts on
   each row of the page.
4. §2.5: a list read of 3 tracks calls `play_counts_for` one time. Count the
   calls with a test counter, or examine the SQL trace of the connection.
5. §3.2: without `include=podcast_plays`, no track type gives the two keys.
6. §3.2: on `/podcast/v1`, on a node without `podcast`, and on a community
   node with stored group `music` only, the include gives no key, and
   `include_params` does not name `podcast_plays`.
7. §3.2: on `/v1` of a node with `podcast`, `include_params` names
   `podcast_plays` under `feed`, `track` and `track_list`.
8. The three `adr0044` tests and the tests of task 002 pass.
9. The gate of the crate passes.

## Test Commands

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Escalation Triggers

Stop and report to the main session in these cases:

- A client test or a fixture needs a new key on a read without the include.
- `build_track_response` has a caller that cannot give the condition.
- `src/podcast_plays.rs` needs a change that is not a bug fix.

## Prompt for lower-context coding model

You are implementing one bounded task from a larger plan.

Implement only this task. Do not redesign the architecture.

Read:
- docs/tasks/adr-0115-task-003-podcast-plays-include.md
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
