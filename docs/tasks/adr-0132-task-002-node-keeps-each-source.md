# ADR 0132 Task 002: The Node Keeps And Gives Each Source

Owner: [ADR 0132](../adr/0132-an-alternate-enclosure-keeps-each-source.md).
Read the full ADR before the first step. This task does §2 and §3.
Also read [ADR 0120](../adr/0120-a-live-item-row-gives-its-stream.md).

Repository: `stophammer`, branch `main`. Change only the crate at the
repository root. Do not change `stophammer-parser/` or
`stophammer-crawler/`.

## Rules Of The Work

- Do not commit. Do not run a Git command that writes. Leave the change in
  the working tree and report it.
- Apply the skill `/home/citizen/.agents/skills/asd-ste100/SKILL.md` to each
  comment and document. Apply the `rust-dev` skill to the Rust code.
- `/tmp` is a RAM disk. Put no file of more than 100 MB there. Use `target/`
  for build output. Delete each temporary file that you make.
- Do not change `AGENTS.md`, an ADR or `docs/adr/README.md`. The main session
  owns them.
- If a step needs an architecture decision, stop and report.

## Goal

`source_item_enclosures` keeps `is_default`, `bitrate`, `height`, `lang`,
`codecs` and `sources`. The live item `alternate_enclosures` entries and the
track `source_enclosures` entries give them.

## Wire Form

The crawler sends each alternate enclosure in this JSON form. Each new field
can be missing.

```json
{
  "position": 0,
  "url": "https://a.example/x.mp3",
  "sources": [
    {"uri": "ipfs://abc", "content_type": "audio/mpeg"},
    {"uri": "https://a.example/x.mp3", "content_type": null}
  ],
  "mime_type": "audio/mpeg",
  "bytes": 100,
  "rel": null,
  "title": "Standard",
  "is_default": true,
  "bitrate": 128000,
  "height": null,
  "lang": "en",
  "codecs": null,
  "extraction_path": "entity.podcast:alternateEnclosure"
}
```

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Ingest DTO | extend | `src/ingest.rs` | `IngestAlternateEnclosure` gets the fields of the wire form. |
| Model row | extend | `src/model.rs` | `SourceItemEnclosure` is the row and the event payload item. |
| Row builder | extend | `src/api.rs` | `build_source_item_enclosures` copies the alternate fields. |
| Enclosure store | extend | `src/db.rs` | `get_source_item_enclosures_for_feed`, `get_source_item_enclosures_for_feed_entity`, `replace_source_item_enclosures_for_feed` and `source_item_enclosures_changed`. |
| JSON column | reuse | `src/db.rs` | `live_values_column` and the write of `live_values` are the form for a JSON list column. |
| Migration with a JSON fill | reuse | `migrations/0077_live_event_values.sql` | The form for an added JSON column and its fill. |
| Read builders | extend | `src/query.rs` | `live_item_stream`, `LiveItemAlternateEnclosureResponse`, `enclosure_response` and `SourceItemEnclosureResponse`. |
| Web URL rule | reuse | `src/model.rs` | `web_url_or_none`. |
| OpenAPI schema | extend | `src/openapi.rs` | The steps of "New API Endpoint" in `AGENTS.md`. |
| Contract field fixture | extend | `tests/fixtures/v1-schema-fields.json` | Each new property. |
| OpenAPI document | extend | `docs/openapi.json` | Written again with the command of `tests/openapi_document_tests.rs`. |
| Live item stream test | reuse | `tests/adr0120_live_item_stream_tests.rs` | Copy its ingest helpers and request form into the new test file. |

## Steps

1. Migration `migrations/0083_alternate_enclosure_sources.sql`. Add to
   `source_item_enclosures`: `is_default INTEGER NOT NULL DEFAULT 0`,
   `bitrate INTEGER`, `height INTEGER`, `lang TEXT`, `codecs TEXT` and
   `sources TEXT NOT NULL DEFAULT '[]'`. Fill `sources` of each row with
   `is_primary = 0` with
   `json_array(json_object('uri', url, 'content_type', NULL))`. Follow the
   steps "New Database Migration" of `AGENTS.md`: the `MIGRATIONS` array in
   `src/db.rs`, the line in `tests/fixtures/migration_sha256.txt` and
   `src/schema.sql`. Read how the migration tests compare `schema.sql` with
   the migrations before you write the column order.
2. `src/model.rs`: add the struct `SourceItemEnclosureSource` with
   `uri: String` and `content_type: Option<String>` (serde, `PartialEq`,
   `Eq`). Add to `SourceItemEnclosure`: `is_default: bool`,
   `bitrate: Option<i64>`, `height: Option<i64>`, `lang: Option<String>`,
   `codecs: Option<String>` and `sources: Vec<SourceItemEnclosureSource>`.
   Put `#[serde(default)]` on each new field, so an earlier event payload
   deserializes. Correct each construction of `SourceItemEnclosure` in
   `src/` and `tests/`.
3. `src/ingest.rs`, `IngestAlternateEnclosure`: add the fields of the wire
   form, each with `#[serde(default)]`. Add a DTO for one source with
   `uri` and `content_type` (`#[serde(default)]` on `content_type`).
4. `src/api.rs`, `build_source_item_enclosures`: the primary row gets the
   empty values. Each alternate row copies the six fields. The `url` and
   dedupe rules do not change.
5. `src/db.rs`: read and write the six columns in each function of the
   table. Encode `sources` as JSON text and decode it as
   `live_values_column` does. `source_item_enclosures_changed` compares the
   six fields.
6. `src/query.rs`: `LiveItemAlternateEnclosureResponse` and
   `SourceItemEnclosureResponse` get `is_default`, `bitrate`, `height`,
   `lang`, `codecs` and `sources`. A response source is
   `{uri, content_type}` with a new `ToSchema` type. `sources` gives only
   each source whose `uri` passes `web_url_or_none`, in stored order, with
   the URI that `web_url_or_none` gives. Each doc comment names ADR 0132 §3.
7. Register the new schema types in `src/openapi.rs`, add each new property
   to `tests/fixtures/v1-schema-fields.json`, and write `docs/openapi.json`
   again with the command that `tests/openapi_document_tests.rs` gives.
8. Documents: the live item and the track enclosure fields in `docs/API.md`.
   The six columns in `docs/schema-reference.md`. Name ADR 0132.
9. New test `tests/adr0132_alternate_sources_tests.rs`:
   - A track ingest with the wire form above. The track read with
     `include=source_enclosures` gives the six fields. `sources` gives only
     the `https` source.
   - A live item ingest with the same alternate. `GET /v1/feeds/{guid}` and
     `GET /v1/live-items` give the six fields in `alternate_enclosures`.
   - An ingest with no new field gives `is_default` false, nulls and an
     empty `sources` list.
   - A second ingest of the same feed that changes only `bitrate` writes a
     new `source_item_enclosures` event (the change detection).
   - An earlier `SourceItemEnclosuresReplaced` payload JSON without the new
     fields applies (deserialize the model row from such JSON).
   - The migration fill: in `tests/migration_tests.rs` or in the new file,
     a database at migration 0082 with one primary and one alternate row
     gives, after migration 0083, `[]` for the primary and one source with
     the stored `url` for the alternate. Use the helper form of the other
     migration tests.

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
2. `tests/openapi_document_tests.rs`, the ADR 0044 contract tests and the
   migration tests pass.
3. The gate of the crate passes.

Visual: none.
