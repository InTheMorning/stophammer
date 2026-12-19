# ADR 0132 Task 001: The Parser Reads Each Source

Owner: [ADR 0132](../adr/0132-an-alternate-enclosure-keeps-each-source.md).
Read the full ADR before the first step. This task does §1.

Repository: `stophammer-parser` (the folder `stophammer-parser/` of this
checkout, its own Git repository), branch `main`. Change only that crate.

## Rules Of The Work

- Do not commit. Do not run a Git command that writes. Leave the change in
  the working tree and report it.
- Apply the skill `/home/citizen/.agents/skills/asd-ste100/SKILL.md` to each
  comment and document. Apply the `rust-dev` skill to the Rust code.
- `/tmp` is a RAM disk. Put no file of more than 100 MB there. Use `target/`
  for build output. Delete each temporary file that you make.
- Do not change an ADR, `AGENTS.md` or a file outside `stophammer-parser/`.
- If a step needs an architecture decision, stop and report.

## Goal

`IngestAlternateEnclosure` gives `is_default`, `bitrate`, `height`, `lang`,
`codecs`, and `sources` as a list of objects with `uri` and `content_type`.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Alternate enclosure extraction | extend | `stophammer-parser/src/engine.rs` | `extract_alternate_enclosures` reads the element and its sources. Add the attributes there. |
| Alternate enclosure type | extend | `stophammer-parser/src/types.rs` | `IngestAlternateEnclosure` gets the new fields. |
| Alternate enclosure tests | extend | `stophammer-parser/tests/alternate_enclosure.rs` | The real feed form `themnshow.xml` already gives `bitrate`, `lang` and `default`. |

## Steps

1. `src/types.rs`: add the struct `IngestAlternateSource` with
   `uri: String` and `content_type: Option<String>`, with the same derive and
   `cfg_attr` serde lines as `IngestAlternateEnclosure`. Put
   `#[serde(default)]` on `content_type`.
2. `src/types.rs`, `IngestAlternateEnclosure`:
   - Change `sources` to `Vec<IngestAlternateSource>`. Keep
     `#[serde(default)]`.
   - Add `is_default: bool`, `bitrate: Option<i64>`, `height: Option<i64>`,
     `lang: Option<String>` and `codecs: Option<String>`. Put
     `#[serde(default)]` on each (through `cfg_attr`, as the other fields).
   - Each field has a doc comment that names ADR 0132 §1.
3. `src/engine.rs`, `extract_alternate_enclosures`:
   - Each source keeps its trimmed non-empty `uri` and its trimmed non-empty
     `contentType`. The rule for `url` does not change: the first source with
     a web URI, else the `url` attribute.
   - `is_default`: the trimmed `default` attribute equals `true` with
     `eq_ignore_ascii_case`.
   - `bitrate`: parse the trimmed value as `f64`. Keep it only when it is
     finite and zero or more. Round it to `i64`. A value larger than
     `i64::MAX` is null.
   - `height`: parse the trimmed value as `i64`. Keep it only when it is zero
     or more.
   - `lang` and `codecs`: the trimmed non-empty value.
   - Update the doc comment of the function.
4. Correct each other use of `sources` or of `IngestAlternateEnclosure`
   construction in the crate (`src/check.rs`, examples, tests, benches).
5. `tests/alternate_enclosure.rs`: update the existing assertions on
   `sources`. Add tests:
   - The `themnshow` form gives `is_default` true for the first entry and
     false for the second, `bitrate` 128000 and 64000, and `lang` `EN`.
   - An element with `bitrate="96000.6"`, `height="720"`, `codecs="opus"`,
     `default="TRUE"`, and two sources, the first with
     `contentType="audio/ogg"` and the scheme `ipfs`, the second with
     `https` and no `contentType`. Expect `bitrate` 96001, `height` 720,
     `is_default` true, two sources in feed order with their content types,
     and `url` the `https` source.
   - Bad values: `bitrate="fast"`, `bitrate="-5"`, `height="1.5"` and
     `height="-1"` each give null. An empty `lang=""` gives null.
   - A live item gives the same fields (copy the existing live item test
     form, if the file has one, else add one live item feed).

## Checks

Run in `stophammer-parser/`. Each check is mechanical.

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

Also run `cargo test --all-features` when the crate has a `serde` feature
that the default build does not enable.

## Acceptance Criteria

Mechanical:

1. `IngestAlternateEnclosure` exposes the five new fields and `sources` as
   `Vec<IngestAlternateSource>`. The new tests prove the values of step 5.
2. A JSON form without the new fields deserializes, with the empty values
   (a test with the `serde` feature).
3. The gate of the crate passes.

Visual: none.
