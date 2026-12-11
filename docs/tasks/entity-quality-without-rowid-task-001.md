# Task 001: A Score Read Needs One Page

Request of the orchestrator of 2026-12-11. The measurement is in
[the page reads of a first request](../reviews/first-request-page-reads.md).

## Goal

A first search reads fewer pages. No answer changes.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Migration runner | reuse | `src/db.rs` | It runs each migration in one transaction |
| Migration test seam | reuse | `tests/migration_tests.rs` | It applies the old files and runs one migration |
| Schema comparison test | extend | `tests/adr0046_schema_sql_tests.rs` | It did not compare `STRICT` and `WITHOUT ROWID` |
| Backup and copy step | reuse | `deploy.sh` | The new step uses the same form of `docker compose run` |

## Changes

1. Migration 0080 makes `entity_quality` a `WITHOUT ROWID` table. The delete
   triggers of `feeds` and `tracks` name the table, so `ALTER TABLE ... RENAME`
   of a new table fails. The migration puts the rows in a temporary table, drops
   the table and creates it again with its name.
2. `docs/operations.md`, "Compact the database of the primary", gives the
   operator step with `VACUUM INTO`.

Operator choice: the operator asked for the two changes in the candidate that
holds the [import gap scan](import-gap-scan-task-001.md) correction. The filter
of the title in `GET /v1/recent-tracks` does not change.

## Acceptance criteria

Mechanical, with a test:

- The migration keeps each row, each constraint and the result of the delete
  triggers: `migration_0080_keeps_the_rows_the_constraints_and_the_triggers`.
- An SQL error before the commit changes nothing, and a second run completes:
  `migration_0080_changes_nothing_when_it_fails_and_then_runs_again`. The stop
  of a process is in the next table.
- `src/schema.sql` gives the same table form as the migrations:
  `schema_sql_states_the_shape_that_the_migrations_build`.

Mechanical, with a check on a copy of the production database of 2026-12-11.
A test cannot hold that database:

| Check | Result |
| --- | --- |
| Rows of `entity_quality` before and after | 40,094 equal rows |
| `integrity_check` and `foreign_key_check` after | `ok`, 0 rows |
| 268 requests to `/v1/search` and `/v1/recent-tracks`, with words, types, mediums, limits and a second page | 239 answers with code 200, and the same text for all 268 |
| Open of the database with the migration, pages not in the file cache | 0.90 s. The same open with no migration: 1.04 s |
| Peak memory until the database is open | 88 MiB. With no migration: 81 MiB |
| Additional disk use | 4 MiB in the `-wal` file. The database file does not grow |
| 13 stops with `SIGKILL`, one of them during the commit | The old state with each row, or the new state with each row |
| 9 shortened forms of the `-wal` file | The old state, except for the complete file |
| A start after a stop | The migration completes, and `integrity_check` gives `ok` |
| The step of `docs/operations.md`, with the same text and a local path | The 268 answers are the same. It stops when `primary` runs, and when no database is at the path |
| The return and the interruption commands of that step | The old file is back. A second name of the same file is found and deleted |

The API does not answer before the migration is complete, because the node opens
the database before it listens. The deploy stops the services before this time.

`DROP TABLE` also removes the planner statistics of the table. The first
`PRAGMA optimize` after the start makes them again. Until then no query gets a
different plan, because each query in `src/search.rs` finds the row with the
full primary key.

`gpt-6-astra` reviewed the migration and the operator step, and found no defect
in the migration. Its points on the operator step and the tests are corrected,
with one exception: the step does not support a `DB_PATH` with an apostrophe.

## Return to the earlier candidate

`v0.26.0-rc.10` starts on the migrated database and gives the same 268 answers.
Its SQL names only the columns of the table. At each start it writes one `ERROR`
line of ADR 0046, because the database records version 74 and its code has 73
migrations. No backup is necessary for this return. A later start of the new
candidate runs no migration again.

## Open checks

- After the deploy, measure the first requests again.
- After the operator step, measure them again.
