# ADR 0110 Task 010: Compare The `/v1` Answers Before The Deploy

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md)
§7.9 and §Verification.

Repository: `stophammer`. It needs tasks 001 to 009. The main session runs
this task, because each difference needs a decision.

## Goal

The deploy keeps `NODE_MEDIUMS` unset, so the node holds music only. Each
`/v1` answer of the new build must be the same as the answer of the current
build. Only the publisher answers of §7.9 can change. This task proves it on a copy
of the newest backup in `backups/`.

## Steps

1. Build two binaries: the current release commit of the node and the
   commit of the new build. Record the two hashes.
2. Copy the newest backup in `backups/` two times into the scratchpad. Do
   not write to the file in `backups/`.
3. Start each binary on its copy as a primary node (`NODE_MODE` unset),
   with a new signing key in the scratchpad and a different `BIND` port.
   The new build runs its migrations on its copy. Start the two nodes and
   run the comparison in one shell command, because the sandbox gives each
   command its own network.
4. Send the same list of requests to each node and keep each answer:
   - each `group` route of the route class table of task 006, with the GUIDs
     of 20 feeds, 20 tracks and 10 publisher feeds from the backup
   - each list with no parameter, with `medium=all` and with a cursor
   - `search` with five terms, and `/v1/tracks` by an artist name
   - `node/capabilities` and `openapi.json`
5. Compare the answers with `jq -S`. Ignore the fields that change at each
   start, for example a time of the answer. Write the ignored fields in the
   report.
6. Sort each difference into one of two lists:
   - a difference that §7.9 names
   - each other difference
7. The main session gives the two lists to the orchestrator. A difference of
   the second list stops the deploy until the operator decides.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Backup copies | reuse | `backups/` | The production copies. Read with `?immutable=1` or copy them first |
| Node start | reuse | `src/main.rs` | `run()` reads `DB_PATH`, `KEY_PATH` and `BIND` |
| Route class table | reuse | `src/api.rs` | Task 006 gives the list of `group` routes |

## Acceptance Criteria

Each criterion is mechanical.

1. The report gives the two build hashes, the backup file name, the number
   of requests and the ignored fields.
2. The report gives each difference with its route, its request and the two
   answers, in one of the two lists of step 6.
3. The comparison script is in the scratchpad, and the report gives its
   path. The script is not in the repository.

Visual criteria: none.

## Result

The comparison ran on 2026-11-28 with the builds `e6b0533` and `77c5d76`, on
`backups/stophammer-20261127T155152Z.db`. Of 109 requests, 101 gave the same
answer. The ignored field is `meta.node_pubkey`, because each node has its own
key. The differences that §7.9 names: 3 publisher feeds leave `/v1`, 404
unresolved publisher items leave the link count, and 9 items with no `medium`
attribute give new rows.

- Operator choice of 2026-11-28: accept 18 new publisher link rows from items
  with the medium `musicL`. They follow from §7.1, because `musicL` is in the
  music group.
- Operator choice of 2026-11-28: accept the new field `medium_groups` of
  `/v1/node/capabilities`, and the new OpenAPI paths and schemas. The
  OpenAPI document also lists `/podcast/v1` paths on a node that holds only
  music (the open point of task 006).
