# ADR 0130: The Index Holds Person Feeds And Their Links

## Status
Accepted on 2026-12-12. The operator decided on 2026-12-12 that the suite
uses person feeds, and that the index does its step first (musicindex ADR
0144 R-PEOPLE-12, musicindex commit `aef94c9`). The orchestrator session made
the choices Q1 to Q4 of the stophammer work list on 2026-12-12, within that
decision. This session selected the rest of the shape below. The node
commit `701c649` holds this record. On 2026-12-14 the operator accepted the
five choices of "Operator Choices" with no change.

- Bar: crosses repositories. The parser, the node and the crawler change
  together, and Studio, musicindex-lib and the apps read the fields.
- Uses:
  - musicindex ADR 0144 R-PEOPLE-1 to R-PEOPLE-9 for the format, musicindex
    commit `aef94c9`. ADR 0144 owns the format. This record owns only the
    index rules (R-PEOPLE-1 item 4).
  - musicindex ADR 0143 R-LINKSTATE-1 for the four state words.
  - [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §1.2 and §7.2
    for a feed with no group and its admission.
  - [ADR 0111](0111-the-publisher-links-of-a-feed-and-its-tracks.md) §2 and
    §4 for the `publisher` view, the model of the `credit_links` view.
  - Archived [ADR 0049](archive/0049-publisher-relationships-are-rss-facts.md)
    §3 for the resolver of a listed feed.
  - [ADR 0126](0126-the-lists-and-their-rows.md) item 14 for
    `two_way_link_count` and `one_way_link_count`.
  - ADR 0044 §4 for a `v1` addition.
- Task: [person-feeds-task-001](../tasks/person-feeds-task-001.md).
- Revised: 2026-12-12, on the request of the orchestrator for Studio ADR 0335
  items 13, 14, 18 and 20. §5 adds `include=credit_links` on the read of a
  work, and the `npub` and `website` filters of `type=person`. No code held
  the earlier text.
- Revised: 2026-12-13. §4 item 5 selects one half B row when more than one
  row matches a credit. No code held the earlier text.

Musicindex ADR 0144 supersedes
[ADR 0103](archive/0103-a-marked-publisher-feed-is-a-person.md). This record
is the index record that ADR 0144 asks for.

## Date
2026-12-12

## Context

Musicindex ADR 0144 makes person feeds a format of the suite. A person feed has
`podcast:medium` `person`, a `podcast:guid` and no regular items. A credit
(`podcast:person`) in a work names the entity feed with `feedGuid` and
`feedUrl`. That is half A. The entity feed lists the work with a
`podcast:remoteItem`, with an optional `itemGuid`, `role` and `group`. That is
half B.

On 2026-12-12 the main session read the parser, the node and the crawler:

- The parser reads `podcast:person` without `feedGuid` and `feedUrl`
  (`extract_persons` in `stophammer-parser/src/engine.rs`). It reads
  `podcast:remoteItem` without `role` and `group`.
- `medium_group::classify` gives `NoGroup` for `person`, so the node refuses a
  person feed.
- The node already gives the credits of a track with the item people in place
  of the channel people (`get_effective_source_contributor_claims_for_track`
  in `src/db.rs`). That is R-PEOPLE-7.
- `resolve_listed_feed` in `src/db.rs` resolves a GUID first and a URL
  second. That is R-PEOPLE-2.
- The node stores the channel value block of each feed in
  `feed_payment_routes`. A person feed needs no new table for its value
  block.
- The crawler follows a music feed to its publisher feed, and a publisher
  feed to its music feeds (`stophammer-crawler/src/follow.rs`). Nothing
  follows a credit.

## Decision

### 1. A person feed is in no group

`medium_group::classify` gives the class `Person` for the medium `person`,
ASCII case ignored. A person feed is in no medium group, as a publisher feed
(ADR 0110 §1.2). The node stores no item of a person feed. Its limit is the
body limit of a publisher feed.

### 2. A person feed enters when a held feed names it

The node admits a person feed only when one of these feeds names it with half
A:

- A held feed of a group that the node holds.
- A held publisher feed, with a channel `podcast:person`.

A credit names the person feed in one of two ways. Its `feedGuid` is the GUID
of the person feed, or its `feedUrl` is the source URL of the ingest. A person feed that no
held feed names gets the counted refusal `[person] person_not_named`.

A person with no credited work is thus not in the index. The orchestrator
accepted this on 2026-12-12: Studio writes the credit and the person feed
together.

The person feed uses the verifier chain of a publisher feed. The payment
verifier accepts a person feed with no value block.

### 3. The node stores the halves

- Half A: `source_contributor_claims` gets `target_feed_guid` and
  `target_feed_url`, from the new parser fields of `podcast:person`.
- Half B: `feed_remote_items_raw` gets `role` and `group_name`, from the new
  parser fields of `podcast:remoteItem`.
- The value block of a person feed goes into `feed_payment_routes`, as for
  each feed. The node never uses it for the route of a work (R-PEOPLE-8).
- The signed ingest event carries the new fields. A community node needs the
  parser version of the first node release that holds this record.

### 4. The state of a credit link

A credit link is one credit (half A) and the half B rows of its target feed.
The node computes it at each read, as for the `publisher` view.

1. Resolution: `resolve_listed_feed` gives `guid`, `feed_url` or
   `unresolved` for half A.
2. A half B row matches when it lists the work feed by GUID or URL. A row with
   no `itemGuid` matches each credit of that feed, on the channel and on each
   item. A row with `itemGuid` matches only the credits of that item
   (R-PEOPLE-4).
3. `role_agreement`:
   - `agree`: half B has a role, and it is the role of half A after the role
     normalization of `normalize_role` in `src/api.rs`.
   - `no_role`: half B has no role.
   - `conflict`: the two roles are different.
4. `link_state`, with the words of musicindex ADR 0143:
   - `confirmed`: both halves, with `agree`.
   - `role_from_release`: both halves, with `no_role` or `conflict`.
   - `claim`: one half only.
   - `name`: a credit with no `feedGuid` and no `feedUrl`.
5. More than one half B row can match one credit. An example is a person
   feed that lists one release two times, with two roles. The row with the
   best `role_agreement` sets the state, in this sequence: `agree`,
   `no_role`, `conflict`. If two rows have the same agreement, the row with
   `itemGuid` comes before the row with no `itemGuid`. `half_b_scope` gives
   the scope of the selected row.

   A person can have more than one role on a
   release, so a second role is not a conflict with the credit. The operator
   accepted this choice on 2026-12-14 (Operator Choices, item 5).

The exact match of roles is situational. It stays until musicindex ADR 0144
open question 2 has an answer. The row gives `role_agreement`, so a client can
use a different state for `conflict` if musicindex ADR 0144 open item 7 is
answered differently.

A person link is not a publisher link. A role conflict on a publisher link
gives no confirmed link (archived ADR 0049 §6a). A role conflict on a credit
link gives `role_from_release`.

### 5. The reads

- Each row of `include=source_contributors` gives `target_feed_guid`,
  `target_feed_url`, `target_resolution`, `resolved_feed_guid`,
  `target_medium`, `role_agreement`, `half_b_scope` and `link_state`. A
  credit with no target gives `link_state` `name` and null for each other
  field.
- `GET /v1/feeds/{guid}` of a person feed or a publisher feed takes
  `include=credit_links`. Each row is one work with its two halves and the
  fields of item 4. A relation between entities (R-PEOPLE-6) is a row with
  `rel`.
- `GET /v1/feeds/{guid}` of a work also takes `include=credit_links`. Each
  row is one entity feed with a half for this work: a credit of the work
  (half A), a listing in the entity feed (half B), or both. A row with half B
  only has `link_state` `claim`. Thus a client finds each person feed that
  lists a release, also with no credit in the release.
- The read of a person feed gives its value block through the existing
  `include=payment_routes`.
- `GET /v1/search` takes `type=person`. It finds a person feed by a word of
  its title. With `include=link_facts`, a person row gives
  `two_way_link_count` (both halves) and `one_way_link_count` (half B only),
  with the meaning of ADR 0126 item 14.
- `GET /v1/search?type=person` also takes `npub` and `website`, with or
  without `q`. `npub` matches a stored `nostr_npub` value of the person feed
  (`podcast:txt purpose="npub"`) exactly. The node does not decode a hex key.
  `website` matches a stored `website` link of the feed (the channel `link`
  or `atom:link rel="alternate"`). The match ignores the scheme `http` or
  `https` and one trailing `/`. Each person row gives `npubs` and
  `websites`, the stored values.
- `GET /v1/node/capabilities` names `person_feeds`.

### 6. The crawler

- The crawler selects the medium `person` for the import, as `publisher`.
- The skip store does not skip a person URL after a refusal. A person feed
  that a work names later enters at its next fetch.
- The crawler follows the `feedUrl` of a credit from a work to the person
  feed. It does not follow a person feed to the works that it lists. So only
  half A brings a person feed into the index.

## Alternatives Considered

### The person mark of ADR 0103

A `podcast:txt` mark tells that a publisher feed is a person. It gives no
half B, so it confirms no credit. Musicindex ADR 0144 supersedes it.

### Admit each person feed

The gossip crawler fetches each podping URL. Each person feed would then enter
the index, also one with no relation to music. The operator rejected the same
case for publisher feeds on 2026-11-16.

### Follow a person feed to its works

A person feed could then bring a work into the index. A work enters through
its own medium group. Rejected by the orchestrator on 2026-12-12.

### A role conflict gives no link, as on a publisher link

Musicindex ADR 0144 R-PEOPLE-5 gives `role_from_release` for a conflict.
The index gives the fact and the state of that record.

## Consequences

- The parser, the node and the crawler change in that order. The node pins
  the parser by a git revision, so the operator pushes the parser commit
  before the node commit.
- A community node with an older parser drops the new fields of an event. It
  needs the parser version of the node release.
- The index holds no person feed with no credited work.
- A client counts the credit states from the rows. No work row gives a count.

## Operator Choices

This session made these choices. The operator accepted each of them on
2026-12-14:

1. A person feed is in the read path of each group that holds a work that
   names it. A person feed named only by a publisher feed is in the music
   path.
2. No list route for person feeds, such as `/v1/publishers`. Search with
   `type=person` finds them.
3. No count of credit states on a work row (item N7 of the work list).
   The rows give each state.
4. A person feed that no held feed names any more stays until the refusal
   rule of ADR 0110 §10.2 retires it.
5. §4 item 5: the best agreement of the matching half B rows sets the state
   of a credit.

## Acceptance

Each criterion is mechanical. The task file gives the test of each one.

1. The parser gives the class `Person`, the `feedGuid` and `feedUrl` of a
   credit, and the `role` and `group` of a remote item.
2. A person feed that a held music feed names gives `200`. A person feed
   that no held feed names gets `[person] person_not_named`.
3. A credit link gives each `link_state` of §4 for the cases of R-PEOPLE-5
   and the two scopes of R-PEOPLE-4. A correct URL with an incorrect GUID
   also gives the link.
4. The value block of a person feed is in `include=payment_routes` of its
   read. It is not in the routes of a work that credits it.
5. `type=person` finds a person feed, and the capabilities name
   `person_feeds`.
6. The crawler skip rule and the follow rule of §6.
