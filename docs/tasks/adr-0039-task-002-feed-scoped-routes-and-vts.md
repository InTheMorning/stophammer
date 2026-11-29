# ADR 0039 Task 002: Feed-Scoped Route Replace And VTS Source Feed

Owner: [ADR 0039](../adr/0039-feed-scoped-track-identity-routes.md).

Repository: `stophammer`, branch `adr0039-after-0.23.0`. This work is for the
release after 0.23.0. Source: musicindex-research commit `03ef5ad`,
`research_notes/aggregation/stophammer-shared-item-guid-questions.md`
section 4.

- Operator choice of 2026-11-28: delete the apply of a `RoutesReplaced`
  event with no `feed_guid`, and refuse such an event. Keep the
  `RoutesReplaced` type, so the event protocol does not change. The event
  log of the primary (530,514 events, `seq` 1 to 530,514) has no
  `routes_replaced` event.
- Operator choice of 2026-11-28: make `value_time_splits.source_feed_guid`
  NOT NULL, and remove each `OR source_feed_guid IS NULL` condition. The
  backup of 2026-11-27 has 55 VTS rows and no row with a NULL value.
- Main session choice of 2026-11-28, open: the migration gives a NULL row the
  feed GUID of its track when only one track has its item GUID. It deletes
  the row and its recipients in each other condition.

## Goal

A route replace and a VTS row always name one feed. A feed never changes the
payment routes or the VTS rows of another feed with the same item GUID.

## Steps

1. `src/apply.rs:138` to `:149`: when a `RoutesReplaced` event has no
   `feed_guid`, the apply gives an error with the existing error type of
   that function. The message starts with
   `ADR 0039: a RoutesReplaced event must name its feed_guid.` Apply no
   change to the database for that event.
2. Delete `db::replace_payment_routes` (`src/db.rs:1968`). Move its two
   tests to `db::replace_payment_routes_for_feed_track`:
   `tests/adr0098_route_type_store_tests.rs:266` and
   `tests/db_tests.rs:383`. Each test keeps what it examines.
3. Add `migrations/0072_vts_source_feed_not_null.sql` and its entry in the
   list of migrations in `src/db.rs`. The first line is
   `-- stophammer: foreign_keys=off` (`src/db.rs:317`).
   - First, give each NULL row the feed GUID, or delete it and its
     recipients, as the main session choice above says.
   - Rebuild `value_time_splits` with `source_feed_guid TEXT NOT NULL`. Keep
     each column, each `CHECK`, the foreign key and the two indexes. Copy
     each row with its `id`, because `value_time_split_recipients.split_id`
     refers to `value_time_splits(id)` with `ON DELETE CASCADE`
     (`src/schema.sql:184`).
   - Create `trg_tracks_cleanup_before_delete` again. Use the newest
     definition of the trigger (read `src/schema.sql:659` and the newest
     migration that creates it). Only remove `OR source_feed_guid IS NULL`
     from its two `value_time_splits` conditions. Do not change its
     `track_remote_items_raw` condition.
4. Make the same table and trigger change in `src/schema.sql`.
5. Remove `OR source_feed_guid IS NULL` from the five queries:
   `src/db.rs:1589`, `1723`, `2133`, `3236` and `7852`. Each condition
   becomes `source_feed_guid = ?1`.
6. Change `insert_value_time_split` (`src/db.rs:1656`) to take
   `source_feed_guid: &str`. Its two callers pass `Some(...)` now.
7. Add `tests/adr0039_feed_scoped_routes_vts_tests.rs` with these tests:
   - `a_routes_replaced_event_with_no_feed_guid_is_refused`: two feeds with
     one item GUID, each with routes. Apply a `RoutesReplaced` event with no
     `feed_guid`. The apply gives the error, and the routes of the two feeds
     do not change.
   - `the_vts_rows_of_one_feed_stay_when_the_other_feed_replaces_its_rows`:
     two feeds with one item GUID, each with VTS rows. Replace the VTS rows
     of one feed. The VTS rows and the recipients of the other feed do not
     change.
   - `migration_0072_keeps_the_split_ids_and_recipients`: make a database at
     migration 0071 with a VTS row and a recipient. Run the migrations. The
     row keeps its `id`, the recipient keeps its `split_id`, and an insert
     with a NULL `source_feed_guid` fails.
   - `migration_0072_resolves_a_null_source_feed`: one NULL row whose item
     GUID is in one feed gets that feed GUID. One NULL row whose item GUID is
     in two feeds is deleted with its recipients.
   Each assertion message names ADR 0039 and the fix.

## Base components

| Component | Status | Location | Reason |
|---|---|---|---|
| Migration runner | reuse | `src/db.rs` | `run_migrations` and the foreign key marker |
| Feed-scoped route replace | reuse | `src/db.rs` | `replace_payment_routes_for_feed_track` |
| VTS insert | extend | `src/db.rs` | `insert_value_time_split` takes `&str` |
| Test helpers | reuse | `tests/common/mod.rs` | The shared test database helpers |

## Acceptance Criteria

Each criterion is mechanical.

1. The four tests of step 7 pass.
2. `grep -n "source_feed_guid IS NULL" src/ migrations/0072_vts_source_feed_not_null.sql`
   finds only the NULL step of the migration.
3. `grep -n "fn replace_payment_routes(" src/` finds nothing.
4. The gate passes: `cargo build`, `cargo test`,
   `cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`.

Visual criteria: none.
