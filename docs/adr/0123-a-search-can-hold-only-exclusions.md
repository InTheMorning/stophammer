# ADR 0123: A Search Can Hold Only Exclusions, And A Route Lists The Hosts

## Status
Accepted on 2026-12-03, on the request of the orchestrator for the operator.

- Bar: crosses repositories. The website of musicindex sends the two
  requests only when the node gives the capability names of §1 and §2.
  musicindex ADR 0062 R-QUERY-17 item 2 waits for the route of §2.
- Changes: [ADR 0100](0100-the-search.md) items 9, 21, 22 and 27.
- Changes: [ADR 0119](0119-a-list-in-memory-is-built-in-the-background.md)
  §1, the set of lists in memory.
- Uses: ADR 0099 item 44 for the default sort of a request with no word.
  ADR 0044 for the contract.

## Date
2026-12-03

## Context

- On 2026-12-03 the operator asked for the results of the website query
  `-host:"wavlake.com"`. The website sends
  `GET /v1/search?type=feed&not_host=wavlake.com`, and the node gives `400`
  with `missing_positive_term` (ADR 0100 item 21).
- The same request with `after=1970-01-01&sort=date` gives rows. A broad
  positive filter thus already lists almost the full index. The rule of
  item 21 does not stop the cost of such a list. It only makes a client add a
  filter that has no meaning.
- ADR 0100 item 9 keeps `medium` out of the positive terms for the same
  reason: `medium` always has a value. An exclusion is different. A client
  sends it only when the user types it.
- No route gives the values of `feeds.feed_host` (ADR 0100 item 20). The
  website cannot suggest a host after `host:`. musicindex ADR 0062
  R-QUERY-17 item 2 waits for such a route.
- On the backup of 2026-12-03 12:51 UTC, the music group held 87 hosts for
  8,593 feeds with a search row. The query of §2 took 0.02 s of CPU time.

## Decision

### 1. A request with an exclusion and no positive term runs

- A request of `GET /v1/search` with one or more exclusions of ADR 0100
  item 19 runs. It needs no word in `q` and no positive filter, and it does
  not give `missing_positive_term`.
- Such a request is a search with no `q` (ADR 0100 item 22). Its default
  sort is `date`, and `sort=relevance` gives `relevance_needs_word`
  (ADR 0099 item 44).
- A request with no word, no positive filter and no exclusion gives
  `missing_positive_term`. `medium` is not an exclusion, so a request with
  only `medium` still gives `missing_positive_term` (ADR 0100 item 9).
- `GET /v1/node/capabilities` gives the name `search_exclusion_only`. A
  client sends a request with only exclusions when the node gives this
  name. An older node gives `missing_positive_term` for the request.

### 2. `GET /v1/hosts` lists the hosts of a group

- The route gives one row for each distinct host of the feeds that a search
  of the group reads. A feed counts when it has a `feed`, `playlist` or
  `publisher` row in the index of the group. A feed with no host does not
  count.
- Each row gives `host`, the value of `feeds.feed_host`, and `feed_count`,
  the number of such feeds with exactly that host. A count does not include
  the feeds of a subdomain, so it is not the count of a `host` filter.
- The rows come in the byte order of `host`.
- The route takes `from`, `limit` and `cursor`. The list starts at the first
  host equal to or after `from` in lower case. A request with `cursor`
  ignores `from`. `limit` has the default and the maximum of the other
  lists. The route takes no `sort` and no `reverse`.
- The client selects the hosts that start with its text. The node does not
  stop the page at the end of a prefix.
- The route is a route of each group path (ADR 0110 §6.1).
- `GET /v1/node/capabilities` gives the name `host_list`. A client reads the
  route only when the node gives this name.

### 3. The host list is a list in memory

The node keeps the rows of §2 as a third list of ADR 0119 §1. The rules of
ADR 0119 §2 and §3 apply to it. A row can thus lag the newest write by 30
seconds, plus one second and the time of one build.

## Alternatives Considered

### An exclusion with a positive term only

This is the rule of ADR 0100 item 21. A client can avoid it with a filter
that matches each row. Thus the rule costs work in each client and saves no
work in the node.

### A host list from a query at each read

The website reads the list at each key press after `host:`. A query at each
read groups each feed row. The copy in memory gives each read with no
database read. It uses the mechanism of ADR 0119.

### A host index on `feeds`

ADR 0100 item 20 keeps the column with no index. A list of 87 rows in memory
needs no index.

## Consequences

- A request with only exclusions can list almost the full index, as a
  request with `after=1970-01-01` already can. `limit` and the cursor bound
  each page.
- The background task of ADR 0119 builds one more copy for each held group.
- A client must not take `feed_count` as the count of a `host` search.

## Guards

`tests/adr0123_exclusion_only_tests.rs` proves these rules:

- A request with only exclusions gives `200`, newest first (§1).
- `sort=relevance` with only exclusions gives `relevance_needs_word` (§1).
- A request with no term and a request with only `medium` give
  `missing_positive_term` (§1).
- The capabilities give `search_exclusion_only` and `host_list` (§1, §2).
- `GET /v1/hosts` gives each host once with its count, in host order, and
  leaves out a feed with no index row (§2).
- `from`, `limit` and `cursor` give the pages of §2.
