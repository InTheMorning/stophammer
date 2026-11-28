# ADR 0110 Task 001: The Parser Holds The Medium Group Map

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §1
and §8.1 to §8.2.

Repository: `stophammer-parser`. The node and the crawler use this crate. Thus
this crate holds the map of ADR 0110 §1.5. The crawler uses the
crate by path. The node uses it at a fixed Git revision, so the node needs a
push of this commit before task 002 starts. The operator does the push.

Operator choice 2026-11-28 (main session, ADR 0110 §1.5 lets the task
select the crate): the map is in `stophammer-parser`.

## Goal

A new module `medium_group` gives the group of each `podcast:medium` value
and the default medium of each group. It also gives the reader type of the
`mediums` field of `/node/info`. No other code of the parser changes.

## Steps

1. Add `src/medium_group.rs` and `pub mod medium_group;` in `src/lib.rs`.
2. `pub enum MediumGroup { Music, Podcast }`, with these functions:
   - `name(self) -> &'static str`: `music` or `podcast`.
   - `from_name(&str) -> Option<MediumGroup>`: the exact lower-case name.
   - `mediums(self) -> &'static [&'static str]`: `["music", "musicL"]` or
     `["podcast", "podcastL"]`.
   - `default_medium(self) -> &'static str`: the first medium.
   - `ALL: [MediumGroup; 2]`.
3. `pub enum MediumClass { Group(MediumGroup), Publisher, NoGroup, Absent }`
   and `pub fn classify(raw_medium: Option<&str>) -> MediumClass`. The
   comparison ignores case and the white space at the two ends. An empty
   text is `Absent`. `publisher` is `Publisher`. A value of no group, for
   example `video`, is `NoGroup`.
4. `pub enum Admission { Open, List, Other(String) }` with
   `Admission::parse(&str)` and `as_str()`. `Other` keeps an admission value
   that this release does not know. A later record can add a third value
   (for example a rule-based admission), so a reader must not fail on it.
   The node refuses `Other` in its own environment (task 002). The crawler
   treats `Other` as not `open` (task 008).
5. `pub struct NodeMedium { group: String, admission: Admission }` with
   serde `Serialize` and `Deserialize`. `admission` reads and writes as a
   plain string. `pub fn node_mediums_or_default(Option<Vec<NodeMedium>>)`
   gives `[{"group": "music", "admission": "open"}]` for `None` (ADR 0110
   §8.2).
6. Doc comments name ADR 0110 §1.1 and §8.2. Update `AGENTS.md` "Where The
   Work Stands" with one paragraph for this module.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Medium group map | new | `stophammer-parser/src/medium_group.rs` | Searched `stophammer/src/medium.rs`, `stophammer-crawler/src/feed_skip.rs`, `stophammer-parser/src` and `~/build/musicindex-lib`: each holds only medium text tests for `music`, `publisher` and `musicL`. No group map exists |
| Crate module list | extend | `stophammer-parser/src/lib.rs` | The new module is a `pub mod`, as each other module |
| serde | reuse | `stophammer-parser/Cargo.toml` | The crate already uses serde for its types |

## Acceptance Criteria

Each criterion is mechanical. Each test goes in `tests/medium_group.rs`.

1. `classify` gives `Group(Music)` for `music`, `MUSIC`, ` musicL ` and
   `musicl`, `Group(Podcast)` for `podcast` and `podcastL`, `Publisher` for
   `Publisher`, `NoGroup` for `video`, `film` and `audiobook`, and `Absent`
   for `None` and `""`. Test: `classify_gives_the_group_of_each_medium`.
2. `default_medium` gives `music` and `podcast`. `from_name` gives `None`
   for `Music` and `video`. Test: `each_group_has_its_default_medium`.
3. A JSON `{"group":"podcast","admission":"rule"}` reads as
   `Admission::Other("rule")` and writes back the same JSON. Test:
   `an_unknown_admission_reads_as_other`.
4. `node_mediums_or_default(None)` gives one entry `music` with `Open`. Test:
   `an_absent_mediums_field_is_music_open`.
5. The gate passes in this crate: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.

## Handoff

The main session commits in `stophammer-parser`, then asks the operator for
a push of `stophammer-parser` main. The main session tells the orchestrator
about the new public module, because HitIt uses this crate.
