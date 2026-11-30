# ADR 0115 Task 001: The Podcast Play Query And Its Index

Owner: [ADR 0115](../adr/0115-a-song-gives-the-podcast-episodes-that-play-it.md)
§1 and §5.

Repository: `stophammer`. No other repository changes.

## Main Session Choices

Main session choices of 2026-11-30. They are not operator decisions.

- The rule of §1 is in a new module `src/podcast_plays.rs`. Tasks 002 and
  003 call it. No other file states the match rule.
- §1.2 second condition: "no held feed of a group has the GUID
  `remote_feed_guid`" is tested as "no row of `feeds` has that GUID". A
  publisher feed has no group, and a split that names it is not a song.
- §5.1: the measurement uses a generated database, because on 2026-11-30 no
  production database holds a podcast feed. The measurement on real data
  stays an open check after the deploy.

## Goal

1. One migration that adds the index of §5.1.
2. Three functions that give the plays of §1: a page of plays of one song,
   the two counts of one song, and the two counts of a set of songs.

## Files To Read

- `docs/adr/0115-a-song-gives-the-podcast-episodes-that-play-it.md`
- `src/schema.sql`: `value_time_splits` (line 159 to 180), `tracks.hidden`
  (line 88)
- `src/db.rs`: `MIGRATIONS` (line 146), `feed_group_condition` (line 1227),
  `insert_value_time_split` (line 1662), `feed_guid_is_indexed` (line 6092)
- `src/query.rs`: `encode_cursor` and `decode_cursor` (line 45 and 49),
  `ArtistDateCursor` and `parse_artist_date_cursor` (line 6526), which hold
  a date that can be null
- `migrations/0074_track_hidden.sql`, `tests/fixtures/migration_sha256.txt`
- `tests/adr0114_shown_episodes_tests.rs`: `state` (line 30),
  `podcast_payload` (line 128), `populated_state` (line 185)
- `tests/common/mod.rs`

## Files To Change

- `migrations/0075_vts_remote_item_index.sql` (new)
- `src/db.rs` (only the `MIGRATIONS` entry), `src/schema.sql`
- `tests/fixtures/migration_sha256.txt`
- `src/podcast_plays.rs` (new), `src/lib.rs`
- `tests/adr0115_podcast_plays_tests.rs` (new)
- `docs/reviews/adr-0115-index-measurement.md` (new)

## Do Not Touch

- `src/api.rs`, `src/query.rs`, `src/openapi.rs`, `docs/API.md`. Tasks 002
  and 003 change them.
- `stophammer-crawler/`, `stophammer-parser/`.
- `docs/adr/`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Migration runner | extend | src/db.rs | One new entry in `MIGRATIONS` (ADR 0046) |
| Group condition of a feed | reuse | src/db.rs | `feed_group_condition` selects the `music` and the `podcast` feeds |
| Opaque cursor helpers | reuse | src/query.rs | `encode_cursor` and `decode_cursor`. Task 002 encodes the cursor value of this task |
| Shown episode filter | reuse | src/schema.sql | `tracks.hidden = 0`, as `shown_filter` in src/query.rs writes it |
| Podcast play rule | new | src/podcast_plays.rs | Searched src/db.rs, src/query.rs, src/search.rs, src/music_podcast.rs and ~/build/musicindex-lib. `src/music_podcast.rs` tests known songs of an ingest body, not stored rows from a song |

## Steps

1. Write `src/podcast_plays.rs`. It takes a `rusqlite::Connection` and
   gives `Result<_, DbError>`.
   - `struct PlayRow` with the fields of ADR 0115 §2.2: `feed_guid`,
     `feed_title`, `feed_image_url: Option<String>`, `track_guid`, `title`,
     `pub_date: Option<i64>`, `entry_count: i64`,
     `first_start_time_secs: i64` (the lowest `start_time_secs`, cut down
     with `floor`).
   - `struct PlayCounts { podcast_play_count: i64, podcast_count: i64 }`.
   - `struct PlayCursor { pub_date: Option<i64>, feed_guid: String, track_guid: String }`.
   - `fn plays_page(conn, feed_guid, track_guid, after: Option<&PlayCursor>, limit) -> (Vec<PlayRow>, Option<PlayCursor>)`.
     The sequence of §2.3: `pub_date` the newest first, a null date after
     each dated row, then `feed_guid`, then `track_guid`. The second value is
     the cursor of the last row when more rows exist.
   - `fn play_counts(conn, feed_guid, track_guid) -> PlayCounts`.
   - `fn play_counts_for(conn, songs: &[(String, String)]) -> HashMap<(String, String), PlayCounts>`.
     One SQL statement for the full set. A song with no play gives
     `PlayCounts` of 0.
2. Use one SQL fragment for the match of §1.2 and §1.3 in the three
   functions:
   - The VTS row has `form = 'remote'` and a `remote_item_guid` that is not
     null and not `''`.
   - The episode is the `tracks` row of `source_feed_guid` and
     `source_track_guid`. It has `hidden = 0`. Its feed is in the group
     `podcast` (`feed_group_condition`).
   - The first condition: `remote_feed_guid` is `F` and `remote_item_guid`
     is `T`.
   - The second condition: `remote_item_guid` is `T`, no `feeds` row has the
     GUID `remote_feed_guid`, and exactly one `tracks` row of a `music` feed
     has the GUID `T`.
   - One episode gives one row, also with more than one matching entry.
3. Measure the index of §5.1:
   - Make a generated database with 2,000 music tracks, 200 podcast feeds
     and 50,000 remote VTS rows. Give one song 500 plays, and give one item
     GUID to 20 music tracks.
   - For each of the keys `(remote_item_guid)` and
     `(remote_item_guid, remote_feed_guid)`, record the `EXPLAIN QUERY PLAN`
     and the median time of 20 runs of the three functions.
     `play_counts_for` gets a set of 50 songs.
   - Select the key with the lower time. Write the result in
     `docs/reviews/adr-0115-index-measurement.md`.
   - Do not commit the generator as a test. Put it in the review as a code
     block.
4. Write `migrations/0075_vts_remote_item_index.sql` with the selected key and
   the name `idx_vts_remote_item`. Add the `MIGRATIONS` entry, the line of
   `tests/fixtures/migration_sha256.txt` and the index in `src/schema.sql`.

## Acceptance Criteria

Each criterion is mechanical. Each one is a test in
`tests/adr0115_podcast_plays_tests.rs`, except criterion 9. The fixtures
ingest feeds through the ingest path, as `tests/adr0114_shown_episodes_tests.rs`
does.

1. §1.1: an episode with three matching entries gives one `PlayRow` with
   `entry_count` 3, and `PlayCounts` of 1 and 1.
2. §1.2: an entry with an unknown `remote_feed_guid` and a unique
   `remote_item_guid` matches. When a second `music` track gets that item
   GUID, the entry matches no song.
3. §1.2: an entry with the GUID of a held `podcast` feed and the item GUID of
   one `music` track does not match that track.
4. §1.3: an entry with a null item GUID, an entry with `''` and a local entry
   give no play.
5. §1.4: a feed with a live item and an episode with the same GUID gives the
   plays of the episode only.
6. §1.5: a hidden episode gives no row and no count.
7. §1.6: the retirement of the second track of criterion 2 brings the play
   back. The ingest of a `music` feed with the GUID `remote_feed_guid`
   changes the match to the first condition.
8. §2.3: pages of 1 row over two episodes with the same `pub_date`, and over
   two episodes with no `pub_date`, give each row one time, in the sequence
   of step 1. `play_counts_for` gives the counts of `play_counts` for each
   song of a set of 3.
9. `tests/adr0023_migration_hash_tests.rs` and
   `tests/adr0046_schema_sql_tests.rs` pass with the new migration.
10. The gate of the crate passes.

## Test Commands

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Escalation Triggers

Stop and report to the main session in these cases:

- A test needs a change to a file of "Do Not Touch".
- The ingest stores a live item VTS entry in `value_time_splits`.
- Neither index key gives a plan without a full scan of
  `value_time_splits`.

## Prompt for lower-context coding model

You are implementing one bounded task from a larger plan.

Implement only this task. Do not redesign the architecture.

Read:
- docs/tasks/adr-0115-task-001-podcast-play-query.md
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
