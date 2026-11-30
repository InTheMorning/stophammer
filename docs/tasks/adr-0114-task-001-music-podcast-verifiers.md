# ADR 0114 Task 001: The Verifiers Of The Group `podcast`

Owner: [ADR 0114](../adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md)
§1.4, §2 and §3.

Repository: `stophammer`. No other repository changes.

## Main Session Choices

Main session choices of 2026-11-29. They are not operator decisions.

- The rule of §3 is in a new module `src/music_podcast.rs`. The verifier
  `src/verifiers/music_podcast.rs` calls it, and task 002 calls it. No other
  file states a cutoff.
- The module reads `MUSIC_PODCAST_ALLOW_GUIDS` with one function. The value is
  a list of `podcast:guid` values, split on commas, with spaces trimmed and
  case ignored.

## Goal

1. Two new verifiers, `podcast_support` (§2.2) and `music_podcast` (§3).
2. The default chain of the group `podcast` (§2.1). Today the node gives an
   error when `VERIFIER_CHAIN_PODCAST` is not set
   (`src/node_mediums.rs:330`).
3. The start-up check of §1.4.

## Files To Read

- `docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md`
- `src/verify.rs`: `IngestContext` (line 95), `ChainSpec::KNOWN_VERIFIERS`
  (line 328), `parse_checked` (line 347), `build_chain` (line 403)
- `src/verifiers/mod.rs`, `src/verifiers/v4v_payment.rs` (`validate_routes`,
  line 102)
- `src/node_mediums.rs`: `NodeMediums::from_vars` (line 255 to 340)
- `src/ingest.rs`: `IngestFeedData` (line 113), `IngestTrackData` (line 134),
  `IngestValueTimeSplit` (line 328)
- `src/db.rs`: `feed_group_condition` (line 1225)
- `tests/adr0110_node_mediums_tests.rs`, `tests/verifier_tests.rs`,
  `tests/common/mod.rs`

## Files To Change

- `src/music_podcast.rs` (new), `src/lib.rs`
- `src/verifiers/podcast_support.rs` (new),
  `src/verifiers/music_podcast.rs` (new), `src/verifiers/mod.rs`,
  `src/verifiers/v4v_payment.rs` (only `pub(crate)` on `validate_routes`)
- `src/verify.rs`, `src/node_mediums.rs`
- `docs/verifier-guide.md`, `docs/operations.md`
- `tests/adr0114_music_podcast_tests.rs` (new)

## Do Not Touch

- `src/api.rs`, `src/apply.rs`, `src/event.rs`, `src/query.rs`, `src/search.rs`,
  `migrations/`, `src/schema.sql`. Task 002 changes them.
- `stophammer-crawler/`, `stophammer-parser/`.
- `docs/adr/`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Verifier trait and chain | extend | src/verify.rs | Two new names in `KNOWN_VERIFIERS` and two arms in `build_chain` |
| Route check of a value block | reuse | src/verifiers/v4v_payment.rs | ADR 0114 §2.2 calls `validate_routes` and does not copy it |
| Group chain settings | extend | src/node_mediums.rs | The default chain of `podcast` and the check of §1.4 |
| Group condition of a feed | reuse | src/db.rs | `feed_group_condition` selects the feeds of the group `music` |
| Known song rule | new | src/music_podcast.rs | Searched src/verifiers, src/verify.rs, src/db.rs and ~/build/musicindex-lib/fetch/src/splits.rs. No function counts the held songs of a feed body |

## Steps

1. Make `validate_routes` `pub(crate)`.
2. Write `src/music_podcast.rs`:
   - The five constants of ADR 0114 §3.4, with the names of the table.
   - `allow_guids_from_env()`.
   - A pure function that takes the feed body (`IngestFeedData`), the allow
     list and a known-song test. It gives one of three results: whole feed,
     episodes only with the set of shown `track_guid` values, or refused with
     the reason `no_song` or `too_few_episodes`. A whole feed shows each
     episode.
   - A function that makes the known-song test from a `rusqlite::Connection`
     (§3.1). It reads only feeds of the group `music`.
3. Write `podcast_support` (§2.2) and `music_podcast` (§3). `music_podcast`
   gives `Fail` with the text `no_song` or `too_few_episodes`, and `Pass` in
   the two other cases. The chain puts `[music_podcast]` before the text.
4. Add the two names to `KNOWN_VERIFIERS` and `build_chain`.
5. In `NodeMediums::from_vars`:
   - When `VERIFIER_CHAIN_PODCAST` is not set, use the default chain of §2.1.
   - When the group `podcast` is held with the admission `open` and its chain
     does not contain `music_podcast`, give this error:
     `ADR 0114 §1.4: the open group podcast needs music_podcast in VERIFIER_CHAIN_PODCAST. Add music_podcast to the chain.`
   - Delete the error text that names ADR 0109 (line 330 to 335).
6. Add `podcast_support` and `music_podcast` to the `VERIFIER_CHAIN` text of
   `docs/verifier-guide.md`. Add `MUSIC_PODCAST_ALLOW_GUIDS` and the default
   of `VERIFIER_CHAIN_PODCAST` to `docs/operations.md`.

## Acceptance Criteria

Each criterion is mechanical. Each one is a test in
`tests/adr0114_music_podcast_tests.rs`, except where the line names a
different file.

1. §3.5: the function gives "whole feed" for a body with 4 items. 3 items
   have 6 known songs, and 1 item has none.
2. §3.5: a body has 10 items. 1 item has 6 known songs and 2 items have 3.
   The function gives "episodes only" with only the 3 items that have 3 or
   more known songs.
3. §3.5: the function gives `too_few_episodes` for a body where each item has
   1 or 2 known songs, and `no_song` for a body with no known song.
4. §3.1: a song with an unknown `remote_feed_guid` and a `remote_item_guid` of
   a track of a held `music` feed is known. A `remote_feed_guid` of a held
   `podcast` feed is not known. A local VTS entry is not known.
5. §3.6: a feed on the allow list with no known song is a whole feed.
6. §2.2: `podcast_support` passes a feed with only an item funding link, and
   fails a feed with no value block and no funding link.
7. §1.4: `NodeMediums::from_vars` with `NODE_MEDIUMS=music,podcast` and a chain
   without `music_podcast` gives the error of step 5. With no
   `VERIFIER_CHAIN_PODCAST`, the chain is the default of §2.1. These two tests
   go in `tests/adr0110_node_mediums_tests.rs`.
8. The gate of the crate passes.

## Test Commands

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Escalation Triggers

Stop and report to the main session in these cases:

- A test needs a change to a file of "Do Not Touch".
- `feed_group_condition` cannot select the group `music` in the verifier
  connection.
- An existing test fails because the default podcast chain changed.

## Prompt for lower-context coding model

You are implementing one bounded task from a larger plan.

Implement only this task. Do not redesign the architecture.

Read:
- docs/tasks/adr-0114-task-001-music-podcast-verifiers.md
- docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md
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
