# ADR 0136 Task 001: The Node Keeps And Gives The Chapter Title

Owner: [ADR 0136](../adr/0136-a-remote-split-gives-its-chapter-title.md). Read
the full ADR before the first step. This task does the node part of §4, and §5
and §6. Also read
[ADR 0073](../adr/0073-a-value-time-split-keeps-both-forms.md).

Repository: `stophammer`, branch `main`. Change only the crate at the
repository root. Do not change `stophammer-parser/` or `stophammer-crawler/`.

## Rules Of The Work

- Do not commit. Do not run a Git command that writes. Leave the change in the
  working tree and report it.
- Apply the skill `/home/citizen/.agents/skills/asd-ste100/SKILL.md` to each
  comment and document. Apply the `rust-dev` skill to the Rust code.
- `/tmp` is a RAM disk. Put no file of more than 100 MB there. Use `target/`
  for build output. Delete each temporary file that you make.
- Do not change `AGENTS.md`, an ADR or `docs/adr/README.md`. The main session
  owns them.
- If a step needs an architecture decision, stop and report.

## Goal

The node takes `chapter_titles` in the ingest request and keeps the titles on
the remote splits. It signs them in `TrackUpserted`. Each row of
`value_time_splits` gives `chapter_title`.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Ingest DTO | extend | `src/ingest.rs` | `IngestFeedRequest` gets `chapter_titles`. |
| Split model | extend | `src/model.rs` | `ValueTimeSplit` is the row and the event payload item. |
| Split builder | extend | `src/api.rs` | `build_value_time_splits` maps the ingest splits. |
| Split store | extend | `src/db.rs` | `VALUE_TIME_SPLIT_COLUMNS`, `value_time_split_from_row`, `insert_value_time_split` and `track_payment_fields_changed`. |
| Split read | reuse | `src/db.rs` | `get_value_time_splits_for_feed_track` gives the stored titles. |
| Split response | extend | `src/query.rs` | `VtsResponse` and `vts_response_from_split`. |
| Contract field fixture | extend | `tests/fixtures/v1-schema-fields.json` | The new property of `VtsResponse`. |
| OpenAPI document | extend | `docs/openapi.json` | Written again with the command of `tests/openapi_document_tests.rs`. |
| Split tests | reuse | `tests/adr0073_split_store_tests.rs` | Its ingest and event helpers are the form for the new tests. |

## Steps

1. Migration `migrations/0088_split_chapter_title.sql`: add the column
   `chapter_title TEXT` to `value_time_splits`. Do the steps "New Database
   Migration" of `AGENTS.md`. Read how the tests compare `schema.sql` with the
   migrations before you write the column order. Examine
   `ensure_value_time_split_forms_schema` in `src/db.rs`: it runs migration
   0053 again on some databases, and the new column must stay correct there.
2. `src/ingest.rs`: add
   `chapter_titles: Vec<IngestEpisodeChapterTitles>` with `#[serde(default)]`
   to `IngestFeedRequest`. The type has `track_guid: String` and
   `titles: Vec<IngestChapterTitle>`. The second type has `position: usize` and
   `title: String`.
3. `src/model.rs`: add `chapter_title: Option<String>` to `ValueTimeSplit`,
   with `#[serde(default, skip_serializing_if = "Option::is_none")]`. Correct
   each construction in `src/` and `tests/`.
4. `src/db.rs`: read, write and compare the column.
5. `src/api.rs`: apply the rules of ADR 0136 §5 before `build_diff_events`
   runs. The event and the stored row must hold the same title.
   - Read the stored splits on the writer connection of the ingest. Do not
     read them when the episode is in `chapter_titles` or has no remote split.
   - Put the selection in one function with no database access, so a unit test
     can use it.
   - Use `stored_guid`, not the submitted feed GUID, to read the stored splits.
     The new splits and the event use the submitted GUID.
   - `ingest_transaction` keeps the last item of a repeated `track_guid`, but
     `build_diff_events` compares each item. Make `build_diff_events` use only
     the last item, and apply the titles to that item.
6. `src/query.rs`: add `chapter_title: Option<String>` to `VtsResponse`. Its
   comment names ADR 0136 §6. `LocalVtsResponse` does not change.
7. Add the property to `tests/fixtures/v1-schema-fields.json`. Write
   `docs/openapi.json` again.
8. Documents: the split rows and the ingest request in `docs/API.md`, and the
   column in `docs/schema-reference.md`. Name ADR 0136. In `docs/API.md`, say
   that a client gives the source of the text when it shows the title.
9. New test file `tests/adr0136_chapter_title_tests.rs`, with these cases:
   - An ingest with a title for position 1 gives the title on that row and null
     on the row at position 0. `remote_track_title` stays null for a track
     that the node does not hold.
   - A second ingest with a changed body and no `chapter_titles` keeps the
     title. This is also true when a new split comes first, so the positions
     change.
   - The same ingest with a changed `remote_item_guid` gives null.
   - An ingest with an entry and an empty `titles` list removes the title.
   - A forced ingest that changes only a title writes one new `TrackUpserted`
     event. An equal forced ingest writes none.
   - The node drops an empty title and a title of 501 characters, with no
     error. A title of 500 characters stays.
   - The node drops a title for a local split, for a position that the episode
     does not have, and for an unknown `track_guid`. It gives no error.
   - A `TrackUpserted` payload with no `chapter_title` applies with null. A
     payload with a title applies, and the read of the community node gives it.
   - A submission that changes the feed GUID and has no `chapter_titles` keeps
     the title.
   - A submission with two items of one `track_guid` writes one `TrackUpserted`
     event for that GUID. The event and the stored row hold the splits and the
     titles of the last item. An equal forced ingest writes no event.
   - `PATCH /v1/tracks/{guid}` of the enclosure keeps the title in its event.

## Checks

Run in the repository root. Each check is mechanical.

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Acceptance Criteria

Mechanical:

1. The tests of step 9 pass.
2. The migration tests, the ADR 0044 contract tests and
   `tests/openapi_document_tests.rs` pass.
3. The gate of the crate passes.

Visual: none.
