# ADR 0110 Task 002: The Node Reads Its Groups And Keeps The Group Of A Feed

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §2,
§4.6, §5.2, §5.3, §8.1 and §8.2.

Repository: `stophammer`. It needs task 001 in a pushed commit of
`stophammer-parser`.

## Goal

The primary reads `NODE_MEDIUMS`, `MEDIUM_ADMISSION_<GROUP>` and
`VERIFIER_CHAIN_<GROUP>`, checks them at the start, and keeps its group set
in the database. `feeds` gets `medium_group`. `/node/info` gives `mediums`.
A community node reads and keeps the groups of its primary. No ingest rule
and no read changes in this task.

## Steps

1. `Cargo.toml`: move the `stophammer-parser` revision to the pushed commit
   of task 001. Update `Cargo.lock`.
2. A new module `src/node_mediums.rs` with `NodeMediums`: the ordered group
   set, the `Admission` of each group (from the parser module), and the
   chain text of each group. One function reads the environment and gives
   an error that names the section:
   - `NODE_MEDIUMS` unset gives `[music]`. An unknown group name, a repeated
     group or an empty list is an error (§2.1).
   - `MEDIUM_ADMISSION_<GROUP>` gives `open` or `list`. Each other value,
     also `Admission::Other`, is an error. The default is `open` (§3.1).
   - `VERIFIER_CHAIN_MUSIC` is an error. `VERIFIER_CHAIN_<GROUP>` or
     `MEDIUM_ADMISSION_<GROUP>` of a group that `NODE_MEDIUMS` does not hold,
     or of an unknown group name, is an error (§4.6).
   - `VERIFIER_CHAIN_PODCAST` must be set when `NODE_MEDIUMS` holds
     `podcast`. ADR 0110 §4.4 gives the default chain to the record of the
     group, and ADR 0109 is not accepted. The error names ADR 0110 §4.4.
3. A migration `migrations/0068_medium_groups.sql`, `src/schema.sql` and its
   line in `tests/fixtures/migration_sha256.txt`:
   - `feeds.medium_group TEXT`, null only for a publisher feed (§5.2).
   - The fill sets the column from `raw_medium` with the map of §1.1. Use
     the same lower-case comparison as `MediumClass`.
   - `CREATE INDEX idx_feeds_medium_group ON feeds(medium_group)`.
   - A table `node_medium_groups(position INTEGER PRIMARY KEY, medium_group
     TEXT NOT NULL UNIQUE, admission TEXT NOT NULL)` for the group set.
4. `src/db.rs`: each write of a `feeds` row sets `medium_group` from
   `medium_group::classify(raw_medium)`. This covers the ingest path and the
   apply of `FeedUpserted` (§5.3). `Feed` in `src/model.rs` does not get a
   new field on the wire, and the events do not change.
5. Primary start (`src/main.rs`, `run_primary`): read `NodeMediums`. Read the
   stored set. At the first start, write it. When the new set removes a
   group that has a row in `feeds`, stop with an error that names §2.2. Else
   write the new set. Put `NodeMediums` in `AppState`.
6. Community start (`run_community`): when `NODE_MEDIUMS` is set, stop with
   an error that names §2.3. At each start, before the first apply, read
   `mediums` from `{PRIMARY_URL}/node/info`, also when `PRIMARY_PUBKEY` is
   set. Store it in `node_medium_groups`. When the read fails and a stored
   set exists, log a warning and use the stored set. When the read fails and
   no stored set exists, stop with an error that names §2.3. Use
   `node_mediums_or_default` for an answer with no `mediums` (§8.2).
7. `NodeInfoResponse` gets `mediums: Vec<NodeMedium>` in the sequence of
   `NODE_MEDIUMS` (§8.1). A community node gives the stored set of its
   primary. Add the field to `tests/fixtures/v1-schema-fields.json` and to
   the OpenAPI schema.
8. Docs: `docs/operations.md` and `stophammer.env.example` give the three
   variables and the start errors. `docs/API.md` gives `mediums`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Medium group map | reuse | `stophammer-parser/src/lib.rs` | The module `medium_group` of task 001. No other module compares a medium text with a group (§1.5) |
| Chain text parse | extend | `src/verify.rs` | `ChainSpec` reads `VERIFIER_CHAIN` today. Each group chain uses the same parse and the same unknown-verifier error |
| Primary start | extend | `src/main.rs` | `run_primary` reads the other environment values |
| Community start | extend | `src/main.rs` | `run_community` already reads `/node/info` for `PRIMARY_PUBKEY` with retries. The group read uses the same client and retry |
| Node info answer | extend | `src/api.rs` | `NodeInfoResponse` and `handle_node_info` |
| Feed write | extend | `src/db.rs` | The feed upsert sets the new column |
| Event apply | reuse | `src/apply.rs` | The `FeedUpserted` arm calls the feed write of `src/db.rs` |
| Node config module | new | `src/node_mediums.rs` | Searched `src/main.rs`, `src/api.rs` and `src/verify.rs`: no module holds a group set. `AppState` fields are read in `main.rs` one at a time |
| Field removal guard | extend | `tests/fixtures/v1-schema-fields.json` | The recorded fields get `mediums` |

## Acceptance Criteria

Each criterion is mechanical. Each test goes in
`tests/adr0110_node_mediums_tests.rs`, except where the line names another
file.

1. The environment parse gives `[music open]` with no variables, and
   `[music open, podcast list]` for `NODE_MEDIUMS=music,podcast`,
   `MEDIUM_ADMISSION_PODCAST=list` and `VERIFIER_CHAIN_PODCAST=feed_guid`.
   Test: `node_mediums_parse_the_environment`.
2. The parse gives an error that names the section for each case: an
   unknown group, `VERIFIER_CHAIN_MUSIC`, `MEDIUM_ADMISSION_PODCAST` with
   `NODE_MEDIUMS=music`, `MEDIUM_ADMISSION_MUSIC=rule`, a chain with an
   unknown verifier, and `podcast` with no `VERIFIER_CHAIN_PODCAST`. Test:
   `node_mediums_refuse_each_bad_value`.
3. A start with `[music]` after a stored `[music, podcast]` with a podcast
   feed stops with an error that names §2.2. With no podcast feed, the start
   writes `[music]`. Test: `a_removed_group_with_a_feed_stops_the_start`.
4. The migration fills `medium_group`: `music` and `musicL` give `music`,
   `podcast` gives `podcast`, `publisher` gives null, `MUSIC` gives
   `music`. The migration tests and the hash guard pass. Test:
   `the_migration_fills_the_medium_group`.
5. An ingest of a music feed and the apply of a podcast `FeedUpserted` on a
   community database each write the group. Test:
   `a_feed_write_sets_the_medium_group`.
6. `/node/info` gives `mediums` in the sequence of `NODE_MEDIUMS`. Test:
   `node_info_gives_the_mediums`.
7. The community group read: with `PRIMARY_PUBKEY` set, the node still reads
   `mediums`. A failed read with a stored set gives a warning and uses the
   set. A failed read with no stored set stops the start. `NODE_MEDIUMS` on
   a community node stops the start. Test:
   `community_node_reads_the_groups_of_its_primary`. Make the read a
   function that takes the base URL, so a local test server can answer it.
8. With no `NODE_MEDIUMS`, each existing test passes with no change.
9. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.
