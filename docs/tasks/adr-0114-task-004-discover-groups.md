# ADR 0114 Task 004: `gossip` And `import` Send No New Podcast

Owner: [ADR 0114](../adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md)
§6.

Repository: `stophammer-crawler`. It is its own commit, with the gate of
`stophammer-crawler/AGENTS.md`. It starts after task 003 is committed, because
the two tasks change the same crate.

## Main Session Choices

Main session choices of 2026-11-29. They are not operator decisions.

- The check runs after the parse and before the submission. Only then does
  the crawler know the medium and the `podcast:guid` of the body. The podping
  `medium` is optional (`GossipNotification`, `gossip.rs:69`), so the check
  does not use it.
- The crawler asks the node if it holds the feed with
  `GET /{group}/v1/feeds/{guid}`. Only status 200 sends the feed (§6.1). Each
  other answer, a 404, a server error or a timeout, does not send it. The
  next podping of the feed tries again.
- The caller gives the check as an explicit setting of the submission path.
  `gossip` and `import` set it for each submission, the follow feeds of
  `gossip` included. The other modes do not set it. The submission path does
  not guess the mode.
- A feed that the check does not send gets a stored outcome with the reason
  `not_discovered`. No skip rule reads it, so the crawler fetches the feed
  again at its next podping.

## Goal

1. A new crawler variable `DISCOVER_GROUPS`, with the default `music`.
2. `gossip` and `import` send a feed whose medium is in a group that is not in
   `DISCOVER_GROUPS` only when the node holds the feed.
3. `refresh`, `feed`, `ndjson` and the `podcastindex` pass do not read
   `DISCOVER_GROUPS`.

## Files To Read

- `docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md` §6
- `stophammer-crawler/AGENTS.md`
- `stophammer-crawler/src/node_mediums.rs` (`selects_medium`, line 71)
- `stophammer-crawler/src/feed_skip.rs` (`is_index_medium`, line 107)
- `stophammer-crawler/src/modes/gossip.rs`: `should_skip_feed` (line 310),
  the calls of `crawl_feed_report` (line 567 and line 931)
- `stophammer-crawler/src/modes/import.rs`: `is_audit_accepted_medium` (line
  791), `crawl_candidate` (line 989), `is_skip_known_non_music_for_groups`
  (line 1357)
- `stophammer-crawler/src/crawl.rs`: `ingest_cached_feed_report` (line 866)

## Files To Change

- `stophammer-crawler/src/node_mediums.rs` or a new module for the variable
- `stophammer-crawler/src/crawl.rs`, `stophammer-crawler/src/modes/gossip.rs`,
  `stophammer-crawler/src/modes/import.rs`
- `stophammer-crawler/AGENTS.md`, the environment of `gossip` and `import`
- `packaging/env/*.example` files of the gossip and import services, if they
  list the crawler variables

## Do Not Touch

- The node crate (`src/`, `tests/`), `stophammer-parser/`.
- `stophammer-crawler/src/modes/podcastindex.rs` and `refresh.rs`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Node groups | extend | stophammer-crawler/src/node_mediums.rs | It already knows the open groups. It gets the discover set |
| Submission path | extend | stophammer-crawler/src/crawl.rs | `ingest_cached_feed_report` has the parsed body before the submission. It gets the check setting from its caller |
| Stored outcome | reuse | stophammer-crawler/src/feed_skip.rs | `record_outcome` stores `not_discovered`. `should_skip` does not change |

## Acceptance Criteria

Each criterion is mechanical. Each one is an inline test of the crawler.

1. §6.2: with no `DISCOVER_GROUPS`, the discover set is `music`.
   `DISCOVER_GROUPS=music,podcast` gives the two groups. A name that is not a
   group gives a start-up error.
2. §6.1: `gossip` with the default sends a `podcast` body when the node gives
   200 for its GUID. It does not send the body when the node gives 404, a
   status 500 or no answer.
3. §6.1: `import` and a follow feed of `gossip` have the same results.
4. §6.1: `gossip` sends a `music` body with no request for its GUID.
5. §6.3: `refresh` sends a held `podcast` feed with the default
   `DISCOVER_GROUPS`. The tests of `refresh` pass with no change.
6. The gate of the crawler crate passes.

## Test Commands

```bash
cd stophammer-crawler
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Escalation Triggers

Stop and report to the main session in these cases:

- A submission of `gossip` or `import` does not go through a call that can
  give the check setting.
- A mode other than `gossip` and `import` must change its calls for this
  task.

## Prompt for lower-context coding model

You are implementing one bounded task from a larger plan.

Implement only this task. Do not redesign the architecture.

Read:
- docs/tasks/adr-0114-task-004-discover-groups.md
- docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md
- each file of "Files To Read" in the task file

Goal:
- The goal of the task file.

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
