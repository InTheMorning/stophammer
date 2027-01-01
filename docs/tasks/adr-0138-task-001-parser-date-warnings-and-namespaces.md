# ADR 0138 Task 001: The Parser Gives Date Warnings And Compares Namespaces

Owner: [ADR 0138](../adr/0138-a-value-that-breaks-the-specification-gets-a-public-warning.md)
§1 to §3. Read it first, then `stophammer-parser/AGENTS.md`.

Change only `stophammer-parser/` and, for struct literals in tests,
`stophammer-crawler/`. Another agent changes the crate at the repository root
at the same time. Do not change it.

## Rules Of The Work

- Do not commit. Do not run a Git command that writes.
- Apply `/home/citizen/.agents/skills/asd-ste100/SKILL.md` to comments. Apply
  the `rust-dev` skill to the Rust code.
- `/tmp` is a RAM disk. Use `target/` for build output. Do not touch
  `stophammer-parser/target/audit` or `stophammer-parser/target/before.tsv`.
- Do not change `AGENTS.md` or a file in `docs/`.
- If a step needs an architecture decision, stop and report.

## The Specification

RSS 2.0, channel `pubDate`: "All date-times in RSS conform to the Date and Time
Specification of RFC 822, with the exception that the year may be expressed
with two characters or four characters (four preferred)."

RFC 822 §5.1: `date-time = [ day "," ] date time` and `time = hour zone`. The
day is optional. The zone is necessary.

RFC 822 §5.2: "If included, day-of-week must be the day implied by the date
specification."

RSS 2.0 does not name RFC 2822. RFC 2822 §3.3 has the same rules: `time =
time-of-day FWS zone`, and "the day-of-the-week (if included) MUST be the day
implied by the date". Thus each of the two forms is not permitted.

## Operator Choices

- Operator choice 2027-01-01: a rule with no namespace matches only an element
  with no namespace. It is a defect correction, so it has no ADR.
- Operator choice 2027-01-01: the parser reads the two date forms and gives a
  warning.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Namespace comparison | extend | `stophammer-parser/src/engine.rs` | `namespace_matches` |
| Rule table | extend | `stophammer-parser/src/profile.rs` | One fallback rule |
| Date parser | extend | `stophammer-parser/src/date.rs` | `parse_date` |
| Output types | extend | `stophammer-parser/src/types.rs` | The list of warnings |
| Required-field check | extend | `stophammer-parser/src/check.rs` | It copies each field |

## Steps

1. `namespace_matches`: `None` in the rule matches only an element with no
   namespace. Correct the comment of `Source::NestedText`, and the
   documentation of `Source` in `src/rule.rs` if it states the old behavior.
2. An item with only `itunes:title` must keep its title, or the check drops the
   item. Add the track rule `itunes:title` (phase `Itunes`, `DecodeEntities`)
   after the RSS `title` rule.
3. `src/types.rs`: add `IngestDateWarning { field: String, fault: DateFault,
   text: String }` and the enum `DateFault` with the four values of ADR 0138
   §2, in `snake_case` on the wire. Add `date_warnings: Vec<IngestDateWarning>`
   with `serde(default, skip_serializing_if = "Vec::is_empty")` to
   `IngestFeedData`, `IngestTrackData` and `IngestLiveItemData`. Export the two
   types in the same way as the other types.
4. `src/date.rs`: add `read_date(&str) -> DateReading` with the value and its
   faults. `parse_date` must use it, and its signature does not change. Thus
   `parse_date` also reads the two new forms. Only a day name of RFC 822
   (`Mon` to `Sun`, in each letter case) can be an `incorrect_weekday`. For a
   missing zone, the same text with ` +0000` must be a valid date. Keep one
   place that knows each form.
5. `start` and `end` of a live item must not change: they must not read the two
   new forms and they get no warning. Use a function that accepts only the
   earlier forms.
6. `src/engine.rs`: for each rule with `Transform::ParseDate`, add the warnings
   with the element name of the rule source as `field`. `text` is trimmed and
   has a maximum of 100 characters, cut at a character boundary.
7. Tests in `tests/namespace_rules.rs` and `tests/date_warnings.rs`.
8. Correct each struct literal in the crawler.

## Acceptance Criteria

Each criterion is mechanical.

- `podcast:guid` or `media:guid` before `guid` in an item gives the text of
  `guid`. `media:title` before `title` gives `title`, in the channel and in an
  item. `media:description` and `googleplay:description` before `description`
  give `description`. `media:title` with no `title` gives no title.
- `itunes:image` with a nested `url` gives no `rss_image_url`.
- An item with only `itunes:title` has that title. An item with the two has the
  RSS `title`, in each sequence.
- `Mon, 14 Nov 2023 20:33:33 -0400` gives the value of
  `Tue, 14 Nov 2023 20:33:33 -0400` and `incorrect_weekday`.
- `Tue, 05 Nov 2024 06:24:00` gives 1730787840 and `missing_time_zone`.
- `Mon, 05 Nov 2024 06:24:00` gives that value and the two faults.
- `2023-11-14T20:33:33Z` and `1699994013` in `pubDate` give a value and
  `not_rfc822`. `2023-11-14` and `Tue, 14 Nov 2023 24:00:00 GMT` give no value
  and `unreadable`.
- A correct date, a date with no day name, a date with a two-digit year and an
  empty element give no warning.
- A feed with no fault has no `date_warnings` key in its JSON.
- A live item `pubDate` gives a warning. Its `start` with no zone gives no
  value, as before.
- The gate of each of the two crates passes: `cargo build`, `cargo test`,
  `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.
