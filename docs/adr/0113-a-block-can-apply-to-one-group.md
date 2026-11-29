# ADR 0113: A Block Can Apply To One Group

## Status
Proposed on 2026-11-28. No code is written. Task 001 of this record does the
work, for the release after 0.23.0.

On 2026-11-28 the orchestrator session sent the proposal of
musicindex-research commit `870b201`
(`research_notes/aggregation/medium-bound-block-proposal.md`). The proposal
put a medium on a block. A check of the code found that a medium leaves the
other medium of the same group open (Context). The orchestrator chose a group
in place of a medium. The operator can change that choice before this record
is Accepted.

- Bar: crosses modules (the ingest check, the signed events and the apply of
  a community node) and difficult to change (a field of a signed event that
  each community node stores).
- Changes: [ADR 0053](0053-a-correction-stays-applied.md) §1: a block row can
  name a group.
- Changes: [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §10.2: a
  refusal by a block with a group is a counted refusal.

## Date
2026-11-28

## Context

### A block cannot follow a medium change

The operator retired two Phantom Power feeds on 2026-11-17, because they are
not music. Each feed declared the medium `music` at the retirement. The
backup of 2026-11-27 gives these rows:

| Feed | Feed GUID | Retirement | Rows |
|---|---|---|---|
| Phantom Power Business Hour | `e722d2b3-0a9a-5ecc-ba3f-a5de968c18d4` | `seq` 477071 | GUID row and URL row, reason `retired` |
| Phantom Power Music Review | `9a8ab3f7-3a8d-51cc-8a02-c17ce892ab40` | `seq` 477074 | GUID row and URL row, reason `retired` |

The operator wants such a feed to come back when its publisher declares a
correct medium. The tools of today cannot do this:

- A block of ADR 0053 §1 refuses the GUID and the URL with no condition. A
  medium change does not remove it.
- A retirement with `?block=false` writes a hold (ADR 0079 §1). The hold
  admits the feed again from its source URL. A feed that continues to declare
  `music` passes the music chain, and it comes back as music.

### A medium is not the unit of admission

ADR 0110 §1 maps each medium to a group. The group `music` holds the mediums
`music` and `musicL` (stophammer-parser `src/medium_group.rs:44`). A block
on the medium `music` does not match `musicL`. A publisher can change the
medium to `musicL`, and the group `music` then admits the feed with no check
by the operator. A block on the group closes that path.

### The code of today

- The ingest block check runs after the crawl token check and before the
  verifier chain (`src/api.rs:3101` to `:3125`). It reads the declared GUID,
  `source_url` and `canonical_url`, and `req.feed_data` is available there.
- `FeedBlockedPayload` (`src/event.rs:377`) has no `deny_unknown_fields`.
  A node verifies the signature over the stored `payload_json` string
  (`src/signing.rs:238`). Thus an earlier community node verifies an event
  with a new optional field, and it ignores the field.
- `feed_blocks` has `UNIQUE (kind, value)`.

## Decision

### 1. A block row can name a group

1. A row of `feed_blocks` gets the optional column `medium_group`. Its value
   is a group name of ADR 0110 §1, for example `music`. A row with no group
   is the block of ADR 0053 §1, and it does not change.
2. One kind and value pair still has at most one row (ADR 0053 §1).
3. The seed of ADR 0053 §2 (`BLOCKED_FEED_GUIDS`, `BLOCKED_FEED_URLS`)
   writes rows with no group.

### 2. A row with a group refuses only a body of that group

1. A row with a group matches a submission only when the declared medium of
   the feed body is in that group. The node uses the group map of
   ADR 0110 §1 on the parsed medium. A match gives the reason `blocked`, as
   ADR 0053 §1 states.
2. When the declared medium is in a different group, or has no group, the
   row does not match. The usual rules then apply: ADR 0110 §1.4, the
   admission of the group (§3) and its verifier chain (§4). Thus a medium
   change does not admit a feed by itself.
3. A request with no feed body cannot give a medium. An example is the gone
   report of ADR 0067 (`src/api.rs:2351`). A URL row with a group matches such
   a request, as a row with no group does.
4. The node keeps the row after an admission in a different group. Thus a
   change back to the blocked group is refused again.

### 3. A refusal by a row with a group is counted

This changes ADR 0110 §10.2. A refusal by a row with a group is a counted
refusal when the other conditions of §10.2 are true. A refusal by a row with
no group stays out of the count. Thus a held feed that declares the blocked
group again retires after two such refusals 24 hours or more apart
(ADR 0110 §10.4).

Without this item, a feed admitted in a different group stays in the index
while its live feed declares the blocked group again (§2 item 4).

### 4. The routes and the event

1. `POST /v1/blocks` accepts the optional field `medium_group`. A name that is
   not a group of ADR 0110 §1 gives status 400. `GET /v1/blocks` gives the
   field on each row.
2. `DELETE /v1/feeds/{guid}` accepts the query `block_group`. The GUID row and
   the URL row that the retirement writes then name that group.
   `block_group` with `block=false` gives status 400.
3. `FeedBlockedPayload` gets the optional field `medium_group`, with no value
   when the row has no group. The field is absent from the JSON when it has
   no value, so the payload of a row with no group does not change.
4. A community node stores the field. An earlier community node ignores it
   and holds a row with no group. A community node does not ingest, so the
   difference shows only in its `GET /v1/blocks` answer until it upgrades.

### 5. When a feed comes back

A feed with a row of the group `music` comes back only when two conditions
are true:

- The node holds the group of its new medium. Today the node holds only
  `music`, and it refuses a `podcast` feed (ADR 0110 §1.4 and §4.1).
- The admission of that group accepts the feed. For the group `podcast`, that
  is the rule-based admission that ADR 0109 Status names.

### 6. The rows of the Phantom Power feeds

After the deploy of this record, the operator changes the four rows of the
Context to rows with the group `music`. Task 001 gives the steps. The other
feeds of the proposal need no change: two were never in the index, and the
12 Rods feed has no block.

## Alternatives Considered

### A medium on the row

The proposal of `870b201`. A row on `music` leaves `musicL` open (Context).

### Delete the row at an admission in a different group

A publisher can change the medium, get admission, and then change it back.
The blocked group then admits the feed with no check by the operator.

### A block with no count

A refusal by a block is not counted today. Then a feed admitted in a
different group stays in the index while its live feed declares the blocked
group again.

## Consequences

- The operator can retire a feed that declares a wrong medium, and the feed
  can come back in the correct group without operator work.
- The block table and `FeedBlocked` get one optional field. By ADR 0066 §1,
  the release raises MINOR, and its notes name the field.
- A row with a group is counted by ADR 0110 §10.2. A row with no group is not
  counted, as today.

## Verification

Task 001 gives the tests. Each one is mechanical:

1. A GUID row with the group `music`. A submission that declares `music` gets
   `blocked`. A submission that declares `musicL` gets `blocked`. A
   submission that declares `podcast` gets the result of the group rules, not
   `blocked`.
2. A GUID row with no group. A submission that declares `podcast` gets
   `blocked`.
3. A held feed and a row with the group `music`. Two submissions from its
   source URL that declare `music`, 24 hours or more apart, retire the feed.
4. A community node applies a `FeedBlocked` event with a group. The node
   holds the row with the group.
5. The JSON of a `FeedBlocked` payload with no group is the same as before
   this record.
