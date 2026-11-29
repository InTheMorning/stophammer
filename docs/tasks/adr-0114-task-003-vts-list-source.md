# ADR 0114 Task 003: The `podcastindex` Pass Reads The VTS List

Owner: [ADR 0114](../adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md)
§5.

Repository: `stophammer-crawler`. It is its own commit, with the gate of
`stophammer-crawler/AGENTS.md`. It does not need task 001 or task 002 to
build.

## Goal

1. When `GET /node/info` gives the group `podcast` with the admission `open`,
   each `podcastindex` pass also reads each page of
   `/podcasts/bytag?podcast-valueTimeSplit`.
2. The pass removes each URL with the PeerTube path of ADR 0114 Context:
   `/feeds/videos.xml?videoChannelId=` or
   `/feeds/podcast/videos.xml?videoChannelId=`.
3. The pass crawls each remaining URL of a feed that the node does not hold.
   The rules of ADR 0081 for a candidate apply. A failed candidate waits 7
   days. A refusal with a `[music_podcast]` reason is a failed candidate.
4. When the node does not hold an open group `podcast`, the pass does not
   request the VTS list.

## Files To Read

- `docs/adr/0114-a-music-podcast-is-admitted-by-its-known-songs.md` §5
- `docs/adr/0081-a-daily-pass-reads-the-podcastindex-music-list.md`
- `stophammer-crawler/AGENTS.md`
- `stophammer-crawler/src/modes/podcastindex.rs`: `classify` (line 91),
  `waits` (line 393), `run_pass` (line 543), `run` (line 682)
- `stophammer-crawler/src/modes/podcastindex_tag.rs`: `collect_tag_list`
  (line 73), `run` (line 142)
- `stophammer-crawler/src/podcastindex_api.rs`: `TagListRow` (line 170),
  `fetch_tag_page` (line 286)
- `stophammer-crawler/src/node_mediums.rs`

## Files To Change

- `stophammer-crawler/src/modes/podcastindex.rs`
- `stophammer-crawler/AGENTS.md`, the text of the `podcastindex` mode

## Do Not Touch

- The node crate (`src/`, `tests/`), `stophammer-parser/`.
- The music list rules of ADR 0081 and ADR 0104: the size checks, the URL
  differences and the table `music_list_url_differences`.
- `stophammer-crawler/src/modes/podcastindex_tag.rs`.
- `stophammer-crawler/src/modes/gossip.rs` and `import.rs`. Task 004 changes
  them.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| PI tag page fetch | reuse | stophammer-crawler/src/podcastindex_api.rs | `fetch_tag_page` already reads one page |
| Tag list pages | reuse | stophammer-crawler/src/modes/podcastindex_tag.rs | `collect_tag_list` is `pub`. The pass calls it with no change |
| Candidate selection and wait | extend | stophammer-crawler/src/modes/podcastindex.rs | The VTS rows join the candidates of the pass. `waits` does not change |
| Node groups | reuse | stophammer-crawler/src/node_mediums.rs | It tells if the group `podcast` is open |

## Acceptance Criteria

Each criterion is mechanical. Each one is an inline test in
`stophammer-crawler/src/modes/podcastindex.rs`.

1. §5.1: with an open group `podcast`, a pass requests the music list and the
   VTS list. With a node that holds only `music`, it requests only the music
   list.
2. §5.2: the pass removes the two PeerTube path forms and keeps other URLs of
   the same hosts.
3. §5.3: a VTS row whose feed the node holds is not a candidate. A VTS row
   with a stored refusal of less than 7 days is not crawled.
4. A VTS row with the same feed as a music list row gives one candidate.
5. When `collect_tag_list` gives a `stop_error` for the VTS list, the pass
   uses no VTS row of that pass, because the list is not complete. The pass
   logs the error, and the music list part of the pass continues.
6. The tests of the music list pass with no change.
7. The gate of the crawler crate passes.

## Test Commands

```bash
cd stophammer-crawler
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Escalation Triggers

Stop and report to the main session in these cases:

- The candidate type of the pass cannot hold a VTS row without a change to
  the music list rules.
- The pass cannot tell which feeds of the group `podcast` the node holds.

## Prompt for lower-context coding model

You are implementing one bounded task from a larger plan.

Implement only this task. Do not redesign the architecture.

Read:
- docs/tasks/adr-0114-task-003-vts-list-source.md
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
