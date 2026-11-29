# ADR 0114 Task 002: A Client Sees Only The Shown Episodes

Owner: [ADR 0114](../adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md)
§4.

Repository: `stophammer`. It starts after task 001 is committed, because it
calls `src/music_podcast.rs`.

## Main Session Choices

Main session choices of 2026-11-29. They are not operator decisions. ADR 0114
§4.2 gives the field name to this task.

- The model `Track` (`src/model.rs:120`) gets the field `hidden: bool`, with
  `#[serde(default, skip_serializing_if = ...)]` so that `false` is not
  written. Thus each music event keeps the bytes of today, and a community
  node of an earlier version ignores the field.
- The table `tracks` gets the column `hidden INTEGER NOT NULL DEFAULT 0` in
  migration `0074`.
- `hidden` is never in a response body. A hidden track is not in a response.

## Goal

1. At each accepted ingest of a `podcast` feed, the primary calls the
   function of task 001 and sets `hidden` on each track. A whole feed has no
   hidden track.
2. A change of `hidden` alone gives a `TrackUpserted` event, as a change of a
   title does.
3. A community node applies `hidden` from the event. It does not calculate
   it.
4. Each route of `/podcast/v1` and `/podcast/v1/search` gives no hidden track
   (§4.3). Counts, limits and pages use only the shown tracks. The condition
   `hidden = 0` is in the SQL before each `LIMIT` and each cursor.
5. The primary write and the replica write of a track both write `hidden`.
   Each read that makes a `Track` reads `hidden`. `track_fields_changed`
   compares `hidden`.

## Files To Read

- `docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md` §4
- `src/music_podcast.rs` (task 001)
- `src/model.rs` (`Track`, line 120), `src/event.rs` (`TrackUpsertedPayload`,
  line 229)
- `src/api.rs`: `handle_ingest_feed` (line 3031), the call of
  `build_diff_events` (line 4389)
- `src/db.rs`: `build_diff_events` (line 4233), `track_fields_changed` (line
  3915), `build_track_upserted_event` (line 4950), `ingest_transaction`
  (line 7346), the track write near line 7746, and each row mapper that
  makes a `Track`
- `src/apply.rs`: `apply_single_event_inner` (line 117)
- `src/query.rs`: `group_routes` (line 8253), `get_track_rows_by_guid` (line
  2076), `get_track_row_for_feed` (line 2097), `build_feed_response` (line
  2670), `named_track_summary` (line 3309), `handle_publisher_search` (line
  7789), `handle_publisher_detail` (line 7824), `handle_artist_tracks` (line
  7991)
- `src/search.rs`: `rank_search` (line 882), `search_by_date_with_medium`
  (line 1108), `search_sorted_with_medium` (line 1314)
- AGENTS.md, "New Database Migration"
- `tests/adr0110_read_paths_tests.rs`, `tests/adr0073_split_store_tests.rs`
  (`apply_all`, line 422), `tests/common/mod.rs`

## Files To Change

- `migrations/0074_track_hidden.sql` (new),
  `tests/fixtures/migration_sha256.txt`, `src/schema.sql`, the `MIGRATIONS`
  array
- `src/model.rs`, `src/db.rs`, `src/api.rs`, `src/apply.rs`, `src/query.rs`,
  `src/search.rs`
- `docs/API.md`, `docs/schema-reference.md`
- `tests/adr0114_shown_episodes_tests.rs` (new)

## Do Not Touch

- `src/music_podcast.rs` and `src/verifiers/`. Report a necessary change.
- The response types and `tests/fixtures/v1-schema-fields.json`. `hidden` is
  not a response field.
- `stophammer-crawler/`, `stophammer-parser/`, `docs/adr/`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Shown episode rule | reuse | docs/tasks/adr-0114-task-001-music-podcast-verifiers.md | Task 001 writes `src/music_podcast.rs`. ADR 0114 §3.7 forbids a second copy |
| Track model and event | extend | src/model.rs | One field with a serde default |
| Diff of track events | extend | src/db.rs | `track_fields_changed` compares `hidden`. The two track writes write it |
| Event apply | extend | src/apply.rs | `TrackUpserted` writes the column |
| Group read path | extend | src/query.rs | The track reads of the group path add the condition |
| Search conditions | extend | src/search.rs | Each search order adds the condition |

## Acceptance Criteria

Each criterion is mechanical. Each one is a test in
`tests/adr0114_shown_episodes_tests.rs`.

1. §4.2: the primary ingests an "episodes only" feed. Each track that the
   function does not show has `hidden = 1`, and its `TrackUpserted` payload
   has `"hidden":true`.
2. §4.2: the payload of a track with `hidden = false` has no `hidden` key.
   A music ingest gives the payload bytes of the code before this task.
3. §4.2: a second ingest of the same feed has more known songs. It gives a
   `TrackUpserted` event for each track with a changed `hidden` value. It
   gives no event for the other tracks.
4. §4.2: a second node applies the events of the primary. Its `tracks.hidden`
   values are the same as on the primary. This includes an event where only
   `hidden` changed.
5. §4.3: `GET /podcast/v1/feeds/{guid}?include=tracks`,
   `GET /podcast/v1/feeds/{guid}/tracks/{track_guid}` and the track route by
   GUID give no hidden track. The direct read of a hidden track gives status
   404.
6. §4.3: `GET /podcast/v1/search` gives no hidden track in the text search
   (`rank_search`), the date order (`search_by_date_with_medium`) and the
   keyed order (`search_sorted_with_medium`). Each test uses a limit that is
   smaller than the count of hidden tracks, and reads the next page with the
   cursor. Each page is full of shown tracks.
7. §4.3: the `episode_count` of a feed on `/podcast/v1` is the count of its
   shown tracks. `build_feed_response` copies the stored count today (near
   line 2723).
8. Each `/v1` route gives the answer of the code before this task. The tests
   of `tests/adr0110_read_paths_tests.rs` pass with no change.
9. The gate of the crate passes.

## Test Commands

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Escalation Triggers

Stop and report to the main session in these cases:

- `build_diff_events` cannot see the result of the function, because it runs
  in a different phase from the verifier chain.
- A read of `/podcast/v1` gives a track through a path that this task does
  not name.
- The `episode_count` of `/podcast/v1` needs a change to the stored column
  `feeds.episode_count` or to a signed event.
- A test needs a change to a response type or to a file of "Do Not Touch".

## Prompt for lower-context coding model

You are implementing one bounded task from a larger plan.

Implement only this task. Do not redesign the architecture.

Read:
- docs/tasks/adr-0114-task-002-shown-episodes.md
- docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md
- each file of "Files To Read" in the task file

Goal:
- The goal of the task file.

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
