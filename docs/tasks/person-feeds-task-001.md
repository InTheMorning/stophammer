# Person Feeds Task 001: The Index Holds Person Feeds And Their Links

Owners: [ADR 0130](../adr/0130-the-index-holds-person-feeds-and-their-links.md)
for the index rules, and musicindex ADR 0144 (musicindex commit `aef94c9`) for
the format.

Repositories: `stophammer-parser`, `stophammer` and `stophammer-crawler`, each
on branch `main`. The main session reads each diff, runs the checks and makes
each commit. A delegate does not commit. Prose follows the shared STE skill at
`/home/citizen/.agents/skills/asd-ste100/SKILL.md`.

## Goal

The index admits a person feed that a held feed names. It gives the state of
each credit link: `confirmed`, `role_from_release`, `claim` or `name`.

## Operator Choices

The operator decided on 2026-12-12 that the suite uses person feeds, and that
the index goes first (musicindex ADR 0144 R-PEOPLE-12). The orchestrator
session made these choices on 2026-12-12, within that decision:

1. Q1: a person feed enters only when a held work or a held publisher feed
   names it with half A, by `feedGuid` or `feedUrl`. Otherwise the refusal is
   `[person] person_not_named`. No `podcast:txt` mark. ADR 0130 §2.
2. Q2: two roles agree on an exact match after `normalize_role`. This rule is
   situational until musicindex ADR 0144 open question 2 has an answer.
   ADR 0130 §4.
3. Q3: the node stores the value block of a person feed and gives it in the
   read of the person feed, for a direct payment. It never uses it for the
   route or the split of a work. ADR 0130 §3. This needs no new table.
4. Q4: ADR 0103 moves to the archive in the first commit that cites musicindex
   ADR 0144. Its status names musicindex commit `aef94c9`.
5. C3: the crawler follows a `feedUrl` of a credit from a work to the person
   feed. It does not follow a person feed to its works. ADR 0130 §6.
6. The sequence of the commits is the parser, then the node, then the crawler.
7. A person feed states its Nostr key as `podcast:txt purpose="npub"` with
   the bech32 form `npub1...`, and its website as the channel `link`. The
   index need not read `atom:link rel="me"`. Thus Phase 1 needs no other
   change. Musicindex ADR 0144 R-PEOPLE-9 gets this rule.
8. Studio converts a hex key to the `npub` form before the request. N9 adds
   no bech32 decode.

Musicindex ADR 0144 open item 7 is open for the operator. The rows give
`role_agreement`, so either answer works later.

The choices of the main session in ADR 0130 "Open Points" 1 to 4 are open for
the operator. They do not block this task.

## Phase 1: stophammer-parser

Files: `src/medium_group.rs`, `src/types.rs`, `src/engine.rs` and the parser
tests.

1. P1: `classify` gives `MediumClass::Person` for `person`, ASCII case ignored,
   after a trim.
2. P2: `IngestPerson` gets `feed_guid` and `feed_url`, from the attributes
   `feedGuid` and `feedUrl`, trimmed. An empty value gives `None`. Both fields
   have `serde(default)`, so an old event still reads.
3. P3: `IngestRemoteFeedRef` gets `role` and `group_name`, from the
   attributes `role` and `group` of `podcast:remoteItem`, trimmed, with
   `serde(default)`. Done in `stophammer-parser` `46a86ba`, with the crawler
   build fix `b92fcd3`.
4. P4: `rel` stays raw. The parser does not filter the `rel` values.
5. The parser version changes. The operator pushes the parser commit. The node
   pins that revision in Phase 2.

## Phase 2: stophammer

Files: `Cargo.toml`, `Cargo.lock`, `src/api.rs`, `src/db.rs`, `src/query.rs`,
`src/schema.sql`, a new migration, `src/verifiers/v4v_payment.rs`,
`src/medium.rs`, `docs/API.md`, `docs/openapi.json`,
`tests/fixtures/v1-schema-fields.json`, the new test file
`tests/adr0130_person_feeds_tests.rs` and `AGENTS.md`.

1. N1: the admission of ADR 0130 §1 and §2. A `Person` feed is a container
   with no items, the body limit of a publisher feed and the publisher verifier
   chain. `db::person_feed_is_named` finds half A in a held feed. The payment
   verifier accepts a person feed with no value block.
2. N2: a migration adds `target_feed_guid` and `target_feed_url` to
   `source_contributor_claims`, and `role` and `group_name` to
   `feed_remote_items_raw`. The ingest writes them.
3. N3 and N4: the credit link state of ADR 0130 §4, computed at the read.
   The resolver is `resolve_listed_feed`. A credit can point to a person feed
   or a publisher feed.
4. N5: the item people replace the channel people. The node already does
   this in `get_effective_source_contributor_claims_for_track`. No change.
5. N6: the reads of ADR 0130 §5: the new fields of
   `include=source_contributors`, `include=credit_links` on the read of an
   entity feed and of a work, `type=person` in search, and the capability
   `person_feeds`.
6. N7: on a person row with `include=link_facts`, `two_way_link_count` and
   `one_way_link_count`.
7. N8: `AGENTS.md` names the parser revision that a community node needs.
8. N9: `GET /v1/search?type=person` takes `npub` and `website` (ADR 0130
   §5). The search reads `source_entity_ids` (scheme `nostr_npub`, with its
   index on scheme and value) and `source_entity_links` (type `website`). The
   migration of N2 adds an index on `source_entity_links(link_type, url)`.
   Each person row gives `npubs` and `websites`. Orchestrator choice of
   2026-12-12, for Studio ADR 0335 item 20.

## Phase 3: stophammer-crawler

Files: `src/node_mediums.rs`, `src/feed_skip.rs`, `src/follow.rs`,
`src/crawl.rs` and their tests.

1. C1: `selects_medium` selects `person`.
2. C2: the skip rule does not skip a `person` URL after a refusal, as for
   `publisher`.
3. C3: `follow.rs` gives the `feedUrl` of each credit of a work. A person feed
   gives no URL to follow.
4. C4: a test parses a person feed body with a credit list.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Medium class | extend | `stophammer-parser/src/medium_group.rs` | `classify` gets the class `Person`. |
| Credit parse | extend | `stophammer-parser/src/engine.rs` | `extract_persons` reads `feedGuid` and `feedUrl`. The remote item parse reads `role` and `group`. |
| Publisher admission | extend | `src/api.rs` | The `Publisher` branch of the ingest gets a `Person` branch with the same limits. |
| Named check | extend | `src/db.rs` | `music_feed_names_publisher` is the model of `person_feed_is_named`. |
| Listed feed resolver | reuse | `src/db.rs` | `resolve_listed_feed`: GUID first, URL second. |
| Effective credits | reuse | `src/db.rs` | `get_effective_source_contributor_claims_for_track`. |
| Role normalization | reuse | `src/api.rs` | `normalize_role`. |
| Publisher view | extend | `src/query.rs` | `load_publisher` and `build_publisher_row` are the model of the `credit_links` rows. |
| Link facts | extend | `src/query.rs` | `link_facts` gives the person row counts. |
| Feed value block | reuse | `src/db.rs` | `get_feed_payment_routes_for_feed`. |
| Crawler follow | extend | `stophammer-crawler/src/follow.rs` | A new follow step from a credit. |
| Crawler skip rule | extend | `stophammer-crawler/src/feed_skip.rs` | The `publisher` exception gets `person`. |

## Acceptance Criteria

Mechanical:

1. Parser unit tests: `classify` gives `Person` for `person` and ` Person `.
   A credit gives `feed_guid` and `feed_url`, and an empty attribute gives
   `None`. A remote item gives `role` and `group`. An event with no new fields
   deserializes.
2. A router test: a person feed that a held music feed names gives `200`, and
   one that no held feed names gives `[person] person_not_named`. A person
   feed that only a publisher feed names gives `200`.
3. A router test for each row of musicindex ADR 0144 R-PEOPLE-5:
   `confirmed`, `role_from_release` with no role, `role_from_release` with a
   conflict, `claim` and `name`. Each row gives its `role_agreement`.
4. A router test for R-PEOPLE-4: a half B with no `itemGuid` confirms the
   channel credit and each item credit. A half B with `itemGuid` confirms only
   the credit of that item.
5. A router test: a credit with the correct `feedUrl` and an incorrect
   `feedGuid` gives `target_resolution` `feed_url` and the link.
6. A router test for R-PEOPLE-6: a band member link with `rel` `member` gives
   a `credit_links` row with `rel` on both feeds.
7. A router test: the value block of a person feed is in
   `include=payment_routes` of its read. The routes of a work that credits
   the person do not change.
8. A router test: `include=credit_links` on the read of a release gives two
   rows. One is a person feed with a credit and a listing (both halves). One
   is a person feed that only lists the release (`claim`).
9. A router test: `type=person&npub=npub1...` finds the person feed with
   that `podcast:txt purpose="npub"`. `type=person&website=` finds it with
   `http` in place of `https` and with a trailing `/`. A value with no match
   gives no row. Each row gives `npubs` and `websites`.
10. A router test: `type=person` finds the person feed. With
   `include=link_facts` it gives `two_way_link_count` and
   `one_way_link_count`. The capabilities name `person_feeds`.
11. `tests/openapi_document_tests.rs` passes with the new fields in
   `docs/openapi.json` and `tests/fixtures/v1-schema-fields.json`.
12. Crawler unit tests: the skip rule keeps a `person` URL, the follow step
    gives the `feedUrl` of a credit, and a person feed gives no follow URL.

Visual: none.

## Gate

In each repository: `cargo build && cargo test`,
`cargo clippy --all-targets -- -D warnings` and `cargo fmt -- --check`. In
stophammer, `tests/adr0045_governance_guards_tests.rs` also runs the ADR link
guard.

## Limits

- The node pins the parser by a git revision (`Cargo.toml`). Phase 2 needs
  the parser commit on GitHub. The operator does each push.
- A community node with an older parser drops the new event fields. It needs
  the parser revision of the node release (N8).
- A person feed with only a `feedGuid` credit and no `feedUrl` is found only
  through a podping or the PodcastIndex snapshot. The crawler has no URL to
  follow.
- `/tmp` is a RAM disk. A delegate puts large files in `target/` and deletes
  its temporary files.
