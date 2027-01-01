# ADR 0138 Task 002: The Node Gives The Date Warnings And The Refusal Text

Owner: [ADR 0138](../adr/0138-a-value-that-breaks-the-specification-gets-a-public-warning.md)
§3 and §4. Read the full ADR first. Also read
[ADR 0129](../adr/0129-a-feed-url-gets-its-list-of-problems.md) §3, §5 and §6.

Change only the crate at the repository root. Another agent changes
`stophammer-parser/` and `stophammer-crawler/` at the same time. Do not change
them. The node does not need the new parser revision: it reads the JSON form.

## Rules Of The Work

- Do not commit. Do not run a Git command that writes.
- Apply `/home/citizen/.agents/skills/asd-ste100/SKILL.md` to comments and
  documents. Apply the `rust-dev` skill to the Rust code.
- `/tmp` is a RAM disk. Use `target/` for build output.
- Do not change `AGENTS.md`, an ADR or `docs/adr/README.md`.
- If a step needs an architecture decision, stop and report.

## The Specification

ADR 0138 "Context" gives the quotes of RSS 2.0 and RFC 822. The two date forms
are not permitted, so each one gets a public warning.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Ingest DTO | extend | `src/ingest.rs` | `date_warnings` on the feed, the track and the live item |
| Warning texts and kinds | extend | `src/problems.rs` | One text builder and one kind |
| Ingest | extend | `src/api.rs` | It collects the warnings |
| Refusal store | extend | `src/db.rs` | `record_source_refusal` and `SourceGoneAnswer` |
| Problem read | extend | `src/query.rs` | `WarningProblem` and `SourceAnswerProblem` |
| Problem tests | reuse | `tests/adr0129_feed_problems_tests.rs` | The form of the new tests |

## Steps

1. `src/ingest.rs`: add `IngestDateWarning { field: String, fault: String,
   text: String }`, and `date_warnings: Vec<IngestDateWarning>` with
   `#[serde(default)]` to the three types. `fault` is text, so an unknown value
   does not refuse an ingest.
2. `src/problems.rs`: add the kind `incorrect_date` at the end of `KINDS`.
   Write one text builder. Form:
   `incorrect date (missing_time_zone) in pubDate of track "GUID": "TEXT" has no time zone, the index read the time as UTC (ADR 0138)`.
   Use `of the channel` and `of live item "GUID"` for the two other places.
   Write the GUID and the text as JSON strings, so `classify` can read the GUID
   with no doubt. `classify` gives the field, the fault as `reason`, and the
   track GUID or the live item GUID. Write a clear sentence for each fault and
   a general one for an unknown fault. A malformed text stays `ingest_warning`.
3. `src/api.rs`: collect the warnings of the channel, the kept tracks and the
   kept live items next to `non_web_url_warnings`. Keep the first 20, then add
   one text with the count of the others (ADR 0138 §3 item 3). Put this in one
   function with a unit test.
4. Migration `migrations/0089_source_refusal_error.sql`: add `last_error TEXT`
   to `source_gone_answers`. Do the steps "New Database Migration" of
   `AGENTS.md`.
5. `src/db.rs`: `record_source_refusal` takes the error text, and cuts it to 500
   characters at a character boundary. `record_source_gone_answer` sets null.
   `handle_source_not_a_feed_report` gives `parse_error`.
   `handle_counted_source_refusal` gives the `reason` of the response.
6. `src/query.rs`: `warning.track_guid` and `source_answer.error`, null when
   there is no value. Each key is always present, as the other keys are.
7. Update `src/openapi.rs` if it names the kinds,
   `tests/fixtures/v1-schema-fields.json`, `docs/openapi.json` (with the command
   of `tests/openapi_document_tests.rs`), `docs/API.md` (the kind, the two
   fields, `reason`, the ingest field and the capability example) and
   `docs/schema-reference.md`. Change `docs/operations.md` if it describes a
   refusal with no error text.
8. Tests in `tests/adr0138_public_warning_tests.rs`.

## Acceptance Criteria

Each criterion is mechanical.

- An ingest with a date warning on a track gives one `incorrect_date` row with
  the feed GUID, `track_guid`, `field`, `reason` and a text that holds the text
  of the feed. For `missing_time_zone`, the text says UTC.
- The same test passes for the channel and for a live item, and for a GUID that
  holds quotes, colons and the words of the warning text.
- 25 date warnings give 20 rows `incorrect_date` and one row with the count 5.
- A report with `parse_error` `malformed XML: unknown entity reference 'x' at
  1:227` gives a `source_refused` row with that text in `source_answer.error`.
- A refusal of ADR 0110 §10 gives its reason in `error`.
- A gone answer after a refusal gives `error` null.
- An ingest with no `date_warnings` is accepted and gives no such row.
- The gate passes: `cargo build`, `cargo test`, `cargo clippy --all-targets --
  -D warnings` and `cargo fmt -- --check`.
