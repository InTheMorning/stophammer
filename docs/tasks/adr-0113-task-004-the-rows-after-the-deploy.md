# ADR 0113 Task 004: The Rows After The Deploy

Owner: [ADR 0113](../adr/0113-a-block-can-apply-to-one-group.md) §6.

Repository: `stophammer`. Start this task when the primary runs a release
with tasks 001, 002 and 003. The operator sends each request, because each
request needs the admin token. The agent writes the commands and does the
checks.

## Goal

The Phantom Power rows allow only the group `podcast`, and 12 Rods Tour
Eclipse has two rows that allow only the group `music`.

## Steps

1. Agent: read `GET /node/info` of the primary. Its version holds tasks 001
   to 003.
2. Agent: find the `block_id` of the four Phantom Power rows of ADR 0113
   Context. The operator sends `GET /v1/blocks`, or the agent reads the
   newest backup read-only. Write the four commands of step 3 with each
   `block_id`, the GUID or the URL, and the reason `retired`.
3. Operator: for each of the four rows, send
   `DELETE /v1/blocks/{block_id}`, and then `POST /v1/blocks` with the same
   `kind`, `value` and `reason` and `"allowed_group": "podcast"`.
4. Operator: send `POST /v1/blocks` two times for 12 Rods Tour Eclipse, with
   `"allowed_group": "music"`:
   - `kind` `guid`, `value` `fe36cad5-121c-5eed-a762-69da9da4f5c8`.
   - `kind` `url`, `value`
     `https://music.behindthesch3m3s.com/wp-content/uploads/12 Rods/12 Rods April 6/12 Rods/feed.xml`.
5. Agent: read the answer of `GET /v1/blocks` that the operator sends. Six
   rows hold a group: four with `podcast` and two with `music`.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Block routes | reuse | `src/api.rs` | `POST /v1/blocks`, `GET /v1/blocks` and `DELETE /v1/blocks/{block_id}` |
| Backup read | reuse | `backups/` | Read-only with `?immutable=1` |

## Acceptance Criteria

Each criterion is a manual check, because the rows exist only on the
primary.

1. The answer of step 5 gives the six rows with their groups.
2. No row of the Phantom Power feeds is without a group.

Visual criteria: none.
