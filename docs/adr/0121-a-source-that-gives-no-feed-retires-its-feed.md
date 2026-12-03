# ADR 0121: A Source That Gives No Feed Retires Its Feed

## Status
Accepted on 2026-12-02 by the operator. The operator asked for this record
on 2026-12-02: the node must be stricter about the feeds that it keeps. The
operator selected the scope of §1: each body that the parser refuses counts,
with or without a redirect.

- Bar: crosses modules and repositories. The crawler sends a new report and
  the node counts it. Without this record, an agent can keep the present
  behavior, where the crawler sends nothing for a body that does not parse.
- Changes: [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §10.2:
  a counted refusal can also come from a report with no feed body.
- Uses: [ADR 0067](0067-a-gone-source-retires-its-feed.md) for the form of a
  report with no `feed_data`, and ADR 0110 §10.3 to §10.5 for the count, the
  retire and the answer.
- Uses: [ADR 0079](0079-a-retired-guid-returns-only-from-its-source.md) for
  the hold that lets a retired feed come back from its source URL.

## Date
2026-12-02

## Context

- On 2026-12-02, two held music feeds of rssblue.com, "Payday Picks" and
  "Deck Darlings", gave `301` to `https://rssblue.com/`. That page gives
  `200` with `text/html`. Each feed has 0 tracks on the node.
- The crawler follows the redirect, and the parser refuses the body. The
  crawler records `parse_error` in its fetch cache and sends nothing to the
  node (`stophammer-crawler/src/crawl.rs:509`). Thus the node cannot count
  the answer, and the feed stays with no time limit.
- ADR 0067 counts only a `404` or a `410` with no redirect before it. ADR
  0110 §10 counts only a refusal of a request with a feed body. Neither rule
  applies to a body that does not parse.
- The parser refuses a body for one of four reasons
  (`stophammer-parser/src/error.rs:25`): the XML is not well-formed, the
  document has no `<channel>`, the channel has no `<title>`, or the channel
  has no `podcast:guid`.
- On 2026-12-02, the fetch cache of the crawler held 3,332 URLs with a
  redirect and the answer `parse_error`. Two of them were source URLs of
  held feeds, the two feeds above. The other URLs are feeds that the node
  does not hold.

## Decision

### 1. The crawler reports a body that does not parse

The `feed`, `refresh` and `gossip` modes send a report when the last answer
of a fetch is `200` and the parser refuses its body. The crawler parses a
body only after a `200`. The report is an ingest request with these values:

- `http_status` is the status of the last answer. The node counts each
  `2xx` status.
- `feed_data` is absent.
- `redirects` gives each hop, as for a body.
- `parse_error` is the text of the parser error. This field is new. Its
  presence makes the request a report of this section.

The `import` and `ndjson` modes send no report, because they fetch feeds
that the node does not hold. The `podcastindex` pass fetches through the
pipeline of the `feed` mode, so it sends the report as it sends the gone
report of ADR 0067. The node ignores a report for a URL that it does not
hold (§2). A fetch error, a `3xx` with no end, a `4xx` or a `5xx` sends no
report of this section. ADR 0067 keeps the `404` and the `410`.

### 2. The node counts the report as a refusal

The primary counts a report of section 1 as a refusal of ADR 0110 §10. The
request URL must be the stored source URL of a held record (ADR 0051). A
redirect before the last answer does not stop the count. A redirect to a
feed that parses is a move of ADR 0052. This section does not apply to it.

The count, the time of 24 hours and the answer `retire_pending` are those of
ADR 0110 §10.3 to §10.5. A refusal of §10 and a report of this section add
to the same count. Each tells that the source no longer gives a feed that the
node admits.

The primary checks a block of ADR 0053 first, as for a gone report. A report
for a URL that is not the source URL of a held record changes nothing.

### 3. The answers

- The first counted report: `accepted: false`, the reason
  `source_not_a_feed`, and `retire_pending: true`.
- The retire: `accepted: false`, the reason `source_not_a_feed`, and the ID
  of the `FeedRetired` event in `events_emitted`. The event has the reason
  `source_not_a_feed`. The node writes no row in `feed_blocks`, so ADR 0079
  §1 writes a hold.
- A report that the node does not count: `accepted: false` and the reason
  `source_not_a_feed_ignored`.

`FeedRetiredPayload.reason` is text, so the event schema does not change.

### 4. The crawler sends the report again

While the node answer for a URL is `retire_pending`, the crawler sends the
report at each fetch, also after a `304` or a body with no change. No skip
of the crawler applies to the URL in that time. This is the rule of ADR 0110
§10.5 for a report with no body. When a report gets no valid answer, the
crawler also sends it again at the next fetch.

At its first start with this release, the crawler clears each cached answer
`parse_error`. Thus a held feed that gave no feed before the deploy also gets
its counted reports.

### 5. The crawler and the node go together

A node without this record receives a request with no `feed_data` and a
`2xx` status, and does not count it. The crawler image of this record must
go with the node release.

## Invariants

- The node retires a held feed only after two counted answers from its
  source URL, 24 hours or more apart.
- A retire of this record writes no block.
- A report never changes a record that the node does not hold.

## Alternatives Considered

### Count only a redirect to a body that is not XML
This is the case of the two rssblue.com feeds. A `200` with HTML at the
feed URL, or an RSS body with no `podcast:guid`, then stays with no time
limit. The operator asked for a stricter node. Rejected.

### Retire at the first report
A fault of a host, for example a home page during a site move, would retire
each feed of the host at once. Rejected for the count of two.

### Count in the crawler
The node already keeps the count for ADR 0067 and ADR 0110 §10. Rejected,
for the same reason as in ADR 0067.

## Consequences

- A held feed whose source gives no feed retires after two crawls 24 hours
  or more apart. A dead feed sends no podping, so the weekly `refresh`
  (ADR 0104 §1) usually gives the two crawls. The retire then comes about
  7 days after the first counted report.
- A feed with a short fault, for example a challenge page with `200` on two
  crawls, can retire. The hold of ADR 0079 lets it come back from its source
  URL at its next good crawl. The `podcastindex` pass finds it again within
  3 hours when it is on the PodcastIndex music list (ADR 0081).
- A held feed that removes its `podcast:guid` retires. The node identifies a
  feed by that value, so it cannot admit the body.
- The ingest request gets the field `parse_error`, so the release raises
  MINOR (ADR 0066 §1).
- `docs/API.md`, the OpenAPI document and `docs/operations.md` give the two
  reasons and the field.
- The mechanical checks are a node test of the count, the retire and the
  ignored report, and a crawler test of the report and of the report after a
  `304`. No visual criterion applies.
