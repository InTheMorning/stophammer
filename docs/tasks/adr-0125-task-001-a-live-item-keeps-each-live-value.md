# ADR 0125 Task 001: A Live Item Keeps Each Live Value

Owner: [ADR 0125](../adr/0125-a-live-item-keeps-each-live-value.md).

Repositories: `stophammer-parser` (the folder `stophammer-parser/`, its own
Git repository) and `stophammer` (the node), branch `main` in each. The
crawler code does not change.

## Goal

The parser gives each `podcast:liveValue` of a live item as `live_values`.
The node keeps the list, replicates it in `LiveEventsReplaced` and gives it
on each live item row of `GET /v1/feeds/{guid}` and `GET /v1/live-items`.

Read ADR 0125 §1 to §6 before the first step. The ADR is the authority. Stop
and report when this file and the ADR disagree.

## Steps: The Parser

1. `stophammer-parser/src/types.rs`: add the struct `IngestLiveValue` with
   `uri: String` and `protocol: Option<String>`, with the same derive and
   `cfg_attr` lines as the other ingest types. Add the field
   `live_values: Vec<IngestLiveValue>` to `IngestLiveItemData`, after
   `live_value_protocol`, with `#[cfg_attr(feature = "serde", serde(default))]`.
   Change the doc comments of `live_value_uri` and `live_value_protocol`:
   they give the first entry of `live_values`.
2. `stophammer-parser/src/engine.rs`: change `extract_live_value` (line 590)
   to read each direct `podcast:liveValue` child in document order, with the
   trim and empty rules of ADR 0125 §1. Return the list. Set
   `live_value_uri` and `live_value_protocol` from the first entry
   (line 341). Do not limit the count in the parser. The node applies the
   limit of 8 (ADR 0125 §2).
3. `stophammer-parser/src/check.rs` (line 140): copy `live_values` as the
   other fields.
4. `stophammer-parser/tests/live_value.rs`: add these tests:
   - `two_live_values_are_read_in_feed_order`: a `socket.io` tag then a
     `musicindex` tag give two entries in that order. `live_value_uri` and
     `live_value_protocol` give the first.
   - `a_live_value_with_an_empty_uri_gives_no_entry`: a first tag with
     `uri=""` and a second tag with a `uri` give one entry, and
     `live_value_uri` gives the second tag.
   - `two_live_values_with_one_protocol_give_two_entries`.
   - The two existing tests also assert `live_values`.
5. Fix each other literal of `IngestLiveItemData` in the parser and in
   `stophammer-crawler/` that does not compile. Add no other crawler change.

## Steps: The Node

6. `migrations/0077_live_event_values.sql`: add the column
   `live_values TEXT NOT NULL DEFAULT '[]'` to `live_events`. The value is a
   JSON array of objects `{"uri": ..., "protocol": ...}`. Fill each row with
   a non-empty `live_value_uri` with one entry from `live_value_uri` and
   `live_value_protocol` (`json_array(json_object(...))`). Register the
   migration as the other migrations are registered, and extend
   `tests/migration_tests.rs` with the check of ADR 0125 for the fill.
7. `src/model.rs`: add `LiveValue { uri: String, protocol: Option<String> }`
   with `Serialize`, `Deserialize`, `Clone`, `Debug`, `PartialEq`, `Eq` and
   `ToSchema` when the other read types use it. Add
   `#[serde(default)] pub live_values: Vec<LiveValue>` to `LiveEvent`, with
   a doc comment that names ADR 0125 §3.
8. `src/ingest.rs` (line 254): add `#[serde(default)] pub live_values:
   Vec<IngestLiveValue>` to the node ingest DTO, with a node-side struct of
   the same shape. Do not depend on the parser type. The node uses the
   parser only for `medium_group`.
9. `src/live.rs`: add `pub const MAX_LIVE_VALUES: usize = 8;` and one
   function that gives the kept list of an item and its warning:
   - The list is `live_values` when it is not empty. When it is empty and
     `live_value_uri` is not empty, the list is one entry from
     `live_value_uri` and `live_value_protocol`. A crawler that predates
     ADR 0125 sends only the two single fields.
   - Keep the first `MAX_LIVE_VALUES` entries. Give one warning for the
     others that names the item and ADR 0125 §2.
   Add one function for an applied `LiveEvent` with an empty `live_values`
   and a `live_value_uri`: it fills one entry (ADR 0125 §3).
   Change `has_relay_link` only when a test shows a difference. ADR 0125 §6
   says that the result stays the same.
   Change `is_confirming_relay` callers to use a new function
   `row_has_confirming_relay(event, hosts)` that is true when any entry
   `uri` passes `is_confirming_relay` (ADR 0125 §6). Use it in each place
   that calls `is_confirming_relay` on `event.live_value_uri` (`src/query.rs`
   lines 2805 and 5071). Keep `is_confirming_relay` for one `uri`.
10. `src/api.rs` (line 4083): fill `live_values` with the function of step 9
    and add its warnings to the warnings of `select_live_items`.
11. `src/apply.rs` (line 176): before the store of a `LiveEventsReplaced`,
    fill an empty list with the function of step 9.
12. `src/db.rs`:
    - Extract one function that inserts one `LiveEvent` row, and use it in
      `replace_live_events_for_feed` (line 2640) and in the ingest
      transaction (line 7577). The two blocks are copies today. Write the
      list as JSON text.
    - Read the column in the three `SELECT` statements of `live_events`
      (lines 2413, 2465 and 2493) and in the list row of `src/query.rs`
      (line 5107). A JSON text that does not decode is a `DbError`.
    - `live_events_changed` (line 4111) also compares `live_values`.
13. `src/query.rs` `LiveItemResponse` (line 945): add
    `live_values: Vec<LiveValueResponse>` with `uri: String` and
    `protocol: Option<String>`, after `live_value_protocol`. Shape each
    `uri` with `live_value_uri_response`, and leave out an entry when it
    gives `None` (ADR 0125 §4). The doc comments name ADR 0125 §4 and say
    that the client selects the protocol. Change the doc comment of
    `confirming_relay` for ADR 0125 §6.
14. `src/openapi.rs` and `tests/fixtures/v1-schema-fields.json`: declare
    the new field and the new schema, as the guards of ADR 0044 require.
15. `docs/API.md`: in the two live item examples (near lines 1155 and 2145)
    add `live_values` with two entries, `socket.io` then `musicindex`. Near
    lines 1273 and 2174, add one short paragraph: the list, its sequence,
    the limit of 8, the read rule of each `uri`, that the client selects
    the protocol, and the change to `confirming_relay`. Name ADR 0125.
16. Add `tests/adr0125_live_values_tests.rs`. Use the helpers of
    `tests/adr0064_live_storage_tests.rs`, `tests/adr0064_live_feed_read_tests.rs`,
    `tests/adr0064_live_list_tests.rs` and
    `tests/adr0064_live_confirming_relay_tests.rs` as a model. Write one
    test for each node check of ADR 0125 "Checks". Each assertion message
    names ADR 0125 and the fix.
17. Update each other `LiveEvent` literal in `src/` and `tests/` that does
    not compile, with `live_values: Vec::new()` or the correct list.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Live value extraction | extend | `stophammer-parser/src/engine.rs` | `extract_live_value` already reads the first tag with the trim rules |
| Live item rules | extend | `src/live.rs` | ADR 0064 requires that the ingest and the reads call the same functions in this file |
| Live event row store | extend | `src/db.rs` | `replace_live_events_for_feed` and the ingest transaction write the rows; one insert function replaces the two copies |
| Read shape of a relay uri | reuse | `src/query.rs` | `live_value_uri_response` gives the ADR 0064 §4 read rule for each entry |
| Live item read row | extend | `src/query.rs` | `LiveItemResponse` serves both reads |
| Contract fixture | extend | `tests/fixtures/v1-schema-fields.json` | The ADR 0044 guard reads it |

## Checks

Mechanical. In `stophammer-parser/`:

- `cargo build && cargo test`
- `cargo clippy --all-targets -- -D warnings`
- `cargo fmt -- --check`

In `stophammer-crawler/`, because it builds the parser by path:

- `cargo build && cargo test`
- `cargo clippy --all-targets -- -D warnings`

In the node (repository root):

- `cargo build && cargo test --features test-util`
- `cargo clippy --all-targets --features test-util -- -D warnings`
- `cargo clippy --all-targets -- -D warnings`
- `cargo fmt -- --check`

No visual criterion applies.

## Rules For The Delegate

- Write prose in Simplified Technical English. Read
  `/home/citizen/.agents/skills/asd-ste100/SKILL.md` first.
- Do not commit in any repository. Leave the change in the working tree and
  report it.
- Change only the files of the steps above.
- Stop and report when a step needs a design choice that this file does not
  give.
