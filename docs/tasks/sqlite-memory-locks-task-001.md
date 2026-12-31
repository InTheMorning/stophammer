# SQLite Memory Locks Task 001: Parallel Reads Do Not Wait For An Allocator

Owner: none. This file records a defect correction and changes no decision.
The request is the orchestrator message of 2026-12-31 for finding 11 of
[the measurement report](../reviews/index-request-measurements.md).

Repository: `stophammer`, branch `main`, start commit `5258b4a`.

## Defect

Parallel reads run almost in sequence. Each SQLite allocation takes the lock
of the SQLite memory counter and the lock of the musl allocator. Read "The
cause of the slow parallel batches" in the report for the evidence.

## Correction

1. Set `SQLITE_CONFIG_MEMSTATUS` to off with `rusqlite::ffi::sqlite3_config`.
   Do this one time, before the first use of SQLite in the process. `main` in
   `src/main.rs` calls it before the command of ADR 0134 and before `run`.
2. Put the call in one public function in `src/db.rs`. It gives an error if
   SQLite does not return `SQLITE_OK`. `main` logs a warning for that error and
   continues, because the counter costs only speed.
3. The function is `unsafe`, because `sqlite3_config` is not safe when another
   thread uses SQLite. Each `unsafe` block has a `SAFETY` comment. No other new
   `unsafe` code is permitted in `src/`.
4. Add the feature `override` to `mimalloc` in `Cargo.toml`. A comment gives the
   reason. Do not update a dependency.
5. Set `MIMALLOC_PURGE_DELAY=0` in the runtime stage of `Dockerfile`. Without
   it, the write load used about 50 MiB more memory.

Operator choice: no ADR. No route and no answer changes. The orchestrator
decided on items 1 to 4 on 2026-12-31. The session added item 5 on that date,
because a higher memory value was not permitted.

## Read First

- `/home/citizen/.agents/skills/asd-ste100/SKILL.md`, for each comment and text.
- `/home/citizen/.agents/skills/rust-dev/SKILL.md`, for each Rust change.
- `AGENTS.md`, "Conventions".
- `target/index-requests/`: `prepare.sh`, `cleanup.sh`, `bench.py`,
  `parallel.py`, `ab_musl.py` and `vary_patch.py`.

## Files

- Change only `Cargo.toml`, `Cargo.lock` if Cargo needs it, `src/main.rs`,
  `src/db.rs` and `tests/sqlite_memory_counter_tests.rs`.
- Put each script, binary, copy and result in `target/index-requests/`.
- Do not commit, stage, stash or push. Do not change the report or this file.
- Do not read a file below `/proc`. A rule of this session denies it.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Process start | extend | `src/main.rs` | It calls the new function first. |
| Database module | extend | `src/db.rs` | It owns the SQLite settings of the node. |
| Allocator | extend | `Cargo.toml` | The feature `override` lets the C code use mimalloc. |
| Image | extend | `Dockerfile` | The runtime stage owns the environment of the node. |
| Load scripts | reuse | `target/index-requests/ab_musl.py` | It makes the waves of 1, 8 and 32 requests. |

## Memory Measurement

Compare the source of commit `5258b4a` with the changed source. Build each one
for `x86_64-unknown-linux-musl`, with `CC_x86_64_unknown_linux_musl=musl-gcc`
and no linker variable. Give each one its own copy of the source. Cargo can
skip a build when two copies have the same package and older file times. Thus
set the file times, and make sure that the two binaries have different hashes.

1. Run `prepare.sh` for the database copy. Run `cleanup.sh` at the end.
2. In the two test copies only, set the `mmap_size` of the readers to 0. Then
   the resident memory has almost no pages of the database file.
3. Read the peak resident memory of the node from `os.wait4` in Python
   (`ru_maxrss`). It is an upper limit for the `anon` value plus the program
   file. Also record it for a node that stops directly after its start.
4. Apply the same load to each build, on a new node: waves of 32 batches,
   32 playlist reads, and searches and list reads in parallel. Then use 128
   connections at the same time, because each thread can have its own heap.
5. Add a write load if it is possible with a small script: a minimum of 1,000 ingest
   requests for feeds in the copy. If it is not possible, say why.
6. Find out if the memory grows with time: run the load one time and five times,
   on new nodes. Do each measurement a minimum of two times, in alternating
   sequence, and give each value.
7. Run timed tests one after the other, not at the same time.

## Acceptance Criteria

Mechanical:

- `tests/sqlite_memory_counter_tests.rs`: after the function and a query,
  `sqlite3_memory_used` gives 0. A second call after SQLite started gives an
  error and no panic. The test has its own process.
- The two source changes keep each test Green.
- A musl build of the changed source starts, and `/node/info` gives 200.
- The median wave of 8 mixed batches is less than half of the wave of the
  unchanged musl build. The bodies of the two builds have the same hash.

Results: [the measurement report](../reviews/index-request-measurements.md),
"The change and its memory".

Manual, open until a computer with Docker runs it:

- The Alpine image of `Dockerfile` starts. The waves of 8 and 32 agree with
  the musl build. The sandbox of the session has no Docker.
- The `anon` value of the container with the same load.

## Report

Give the diff in short form, with each memory value with its load, and the wave
times. Name the commands and each check that did not run. Mark an inference as an inference.
