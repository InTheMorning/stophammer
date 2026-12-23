# ADR 0134: The Log Drops Its Repeated Replace Events

## Status
Accepted on 2026-12-23 by the operator, with option C.

`src/event_log.rs` holds the removal, and the `stophammer` command
`remove-repeated-events` runs it. The tests are in
`tests/write_amp_claim_layers_tests.rs`. The step ran on the primary on
2026-12-23 with `v0.26.0-rc.16`. It removed 340,843 of 682,374 events, and the
checks of §5 passed.

- Bar: difficult to change. A removed event can come back only from a backup.
- Uses:
  - [ADR 0116](0116-a-replace-event-with-no-change-is-not-written.md) for the
    seven source layers and the meaning of `observed_at`. Its item 4 asks for
    this record.
  - [ADR 0004](0004-signed-event-log.md) and
    [ADR 0036](0036-sign-event-sequence-numbers.md) for the signed event log
    and the signed sequence numbers.
  - [ADR 0112](0112-the-podcast-ingest-limits-and-the-push-batches.md) for
    the push batches.

## Date
2026-12-23

## Context

A repeated event is a `*_replaced` event of a source layer whose payload is
equal to the previous event of the same type and subject. The comparison
ignores each `observed_at` and the sequence of the rows. ADR 0116 stops new
repeated events. It does not remove the old ones.

The measurements use a copy of the backup `stophammer-20261223T065712Z.db`:

| Event type | Events | Repeated |
| --- | --- | --- |
| `source_platform_claims_replaced` | 159,683 | 141,587 |
| `source_entity_links_replaced` | 95,672 | 83,963 |
| `source_item_enclosures_replaced` | 91,388 | 78,997 |
| `source_release_claims_replaced` | 172,116 | 33,307 |
| `source_contributor_claims_replaced` | 2,194 | 1,710 |
| `source_entity_ids_replaced` | 873 | 733 |
| `source_item_transcripts_replaced` | 690 | 579 |
| All events of the log | 682,225 | 340,876 |

The count for release claims is not low because of a missed time field. Most
of the other release events have a new `last_build_date`, which is a fact of
the source.

| Database file | Bytes |
| --- | --- |
| Now | 2,070,896,640 |
| After `VACUUM INTO` with no removal | 2,042,503,168 |
| After the removal and `VACUUM INTO` | 1,167,695,872 |

The removal makes the file 44 % smaller. The time on the test computer was
38 s for the copy, 6 s for the delete, 20 s for `VACUUM INTO` and 3 s for
`integrity_check`. While other work used the same computer, the delete took
147 s. The disk of the primary was not measured.

## Options

| Option | Good points | Bad points |
| --- | --- | --- |
| A. No removal | No work and no risk. The log stays complete. | The file keeps approximately 0.9 GB of repeated data. A new node reads and verifies all of it. |
| B. Remove, and keep the first event of each group | `observed_at` of a new node is the time of the last change, as ADR 0116 defines it. | `observed_at` of a new node is not the value that the full log gives. The removal can take the event with the highest `seq`, and the primary then signs that number again. If a `feed_retired` event is in a group, the rows are lost. |
| C. Remove, and keep the last event of each group, while `primary` is stopped | A new node gets the same source rows, also `observed_at`. The highest `seq` stays. The old file is the return path. | The API gives no answer during the step. The log does not show each time that the primary saw an equal layer. |
| D. As C, but the running node removes the events in batches | The API answers during the delete. | The file becomes smaller only after a `VACUUM`, which needs the same stop. It needs more code. The return path is only a backup. |

## Decision

Option C.

### 1. The rule

1. A group is a sequence of repeated events of one type and one subject, with
   the event that they repeat. The removal keeps the last event of each group
   and deletes the others.
2. A `feed_retired` or `feed_guid_changed` event of the subject ends a group.
   This limit keeps 34 of the 340,876 events in the measurement.
3. The removal changes no other event. It signs no event again, and it gives
   no event a new `seq`.

### 2. The sequence numbers and the community nodes

1. Each event that stays keeps its `seq` and its signature. The log gets gaps
   in `seq`. ADR 0036 signs the number of each event, and it does not require
   that the numbers have no gap.
2. The event with the highest `seq` stays, so the primary uses no number again.
3. A node that is behind asks for the events after its cursor. The last event
   of each group is either in that answer, or the node already applied it.
   Thus the node gets the same rows.
4. A node that starts from zero reads fewer events. In the replay below, it
   applied 341,349 events and not 682,225.
5. `POST /sync/reconcile` names a removed event in `unknown_to_us` when a node
   sends it. The community node of this repository does not call that route.

### 3. The state of a new node

A replay applied the two logs to two empty nodes through the apply code of a
community node, with the signature checks. No event was rejected.

- The seven source tables are equal, also in `observed_at`.
- Each other table with node data is equal, also `search_entities` and the
  search text. The local event log, the sync state and `computed_at` of
  `entity_quality` are different, as expected.
- One of 40,236 quality scores is different. The reduced log gives the score
  of the primary, and the full log does not. Inference: the cause is the
  position of the batch limits, because a source event alone does not compute
  a score again. The defect is not from the removal.
- The replay of the full log took 768 s and the replay of the reduced log took
  190 s. Other work used the computer for part of that time, so the ratio is
  not exact.

### 4. Each node removes its own events

1. The removal is a local step of each operator. It makes no event, and the
   primary does not ask a community node to delete an event.
2. The primary does the step first. A new node then gets the short log.
3. The step is optional for a community node. Its rows do not depend on it. A
   community node gives each event its own local `seq`, and its sync cursor is
   the `seq` of the primary. The removal does not change that cursor.

### 5. The step

1. The primary runs a version that holds ADR 0116 in full. An earlier version
   makes repeated platform events again.
2. The operator makes a backup before the step and marks it. The mark is the
   folder `backups/keep/` in the checkout of the operator. The backup is the
   only copy of the removed events. It has no end date: it stays in that folder
   and in the backup server of that computer, and nothing removes it.
3. The step is an addition to "Compact the database of the primary" of
   [the operations guide](../operations.md). It examines the free disk space
   before it stops a service. With `gossip` and `primary` stopped, it does
   these steps:
   1. Write a copy of the database.
   2. Delete the repeated events in the copy.
   3. Write the new file from the copy with `VACUUM INTO`.
   4. Do the checks of item 5.
   5. Put the new file in the place of the old file.
4. The step needs free disk space for the copy, its `-wal` file and the new
   file. The largest `-wal` file was 969,370,112 bytes for the measured file, so
   the three files were 4.2 GB together. The delete is one transaction, and a
   transaction writes each page at most one time to the `-wal` file. Thus that
   file is at most approximately as large as the database, and the step asks
   for three times the size of the database and 512 MiB. A copy on a different
   computer is not an alternative, because the writes after the copy would be
   lost.
5. The checks are `integrity_check`, equal row counts for each table except
   `events`, an equal highest `seq`, and an equal set of the newest event of
   each type and subject.
6. The return path is the old file, as in the operations guide. A return after
   the start of `primary` removes the writes that came after the start.

## Consequences

- The database file of the primary becomes approximately 44 % smaller one
  time. ADR 0116 makes the subsequent growth slower.
- A backup, a copy and a first sync of a new node need less time and space.
- The log does not show each time that the primary saw an equal layer. An
  auditor can still verify each event that stays, and the marked backup holds
  the removed events.
