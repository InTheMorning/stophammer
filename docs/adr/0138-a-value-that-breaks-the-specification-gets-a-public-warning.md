# ADR 0138: A Value That Breaks The Specification Gets A Public Warning

## Status
Accepted on 2027-01-01. The operator decided the rule of §1 and the two date
forms on that date. The orchestrator sent the decision. The stophammer session
selected the form of the warning and of the error text.

- Bar: crosses repositories. The parser writes the warning, the crawler sends
  it and the node gives it. HitIt and musicindex-lib use the same parser.
- Changes: [ADR 0129](0129-a-feed-url-gets-its-list-of-problems.md) §3, §5 and
  §6: a new kind, a new field of `warning` and a new field of `source_answer`.
- Uses: [ADR 0121](0121-a-source-that-gives-no-feed-retires-its-feed.md) for
  the report of a body that does not parse.
  [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) §10 for the count of
  a refusal. ADR 0044 §4 to add a field to `v1`.

## Date
2027-01-01

## Context

- The parser gave no date for a `pubDate` with an incorrect day of the week or
  with no time zone. The value was lost and no person could see why.
  [The parser comparison](../reviews/partytime-3-parser-comparison.md) found 14
  such items in 7 feeds.
- The parser read an ISO 8601 date in `pubDate` with no warning. RSS 2.0 does
  not permit that form.
- The node received the error text of a body that does not parse, and wrote it
  only to its log. A `source_refused` row did not tell the owner what to
  correct.

RSS 2.0 (rssboard.org), the channel element `pubDate`:

> All date-times in RSS conform to the Date and Time Specification of RFC 822,
> with the exception that the year may be expressed with two characters or four
> characters (four preferred).

RFC 822 §5.1 makes the day optional and the zone necessary:

```text
date-time   =  [ day "," ] date time        ; dd mm yy
                                            ;  hh:mm:ss zzz
time        =  hour zone                    ; ANSI and Military
```

RFC 822 §5.2:

> If included, day-of-week must be the day implied by the date specification.

Thus RSS 2.0 permits neither an incorrect day of the week nor a missing time
zone. RSS 2.0 does not name RFC 2822. RFC 2822 §3.3 has the same two rules.

## Decision

### 1. The rule

1. The parser reads a value that the specification permits, with no warning.
2. A value that the specification does not permit gets one of two results. The
   index refuses it with a public reason, or reads it with a public warning.
3. The parser never repairs incorrect data silently. It does not change a body
   before the XML parse.
4. This record applies the rule to the dates of §2 and to a refused body (§4).
   Another value gets the rule when a record or a task names it.

### 2. The dates

The rule applies to `pubDate` of the channel, of an item and of a live item,
and to `lastBuildDate` of the channel.

| `fault` | The text | The value |
|---|---|---|
| `incorrect_weekday` | A valid day name that is not the day of the date | The date and the time, with no use of the day name |
| `missing_time_zone` | A date and a time with no zone | The time, read as UTC |
| `not_rfc822` | An ISO 8601 time with a zone, or a number of Unix seconds | The time |
| `unreadable` | Each other text that is not empty | No value |

One date can have the first two faults. It then has two warnings. An empty
element has no value and no warning.

### 3. The warning

1. The feed data, each track and each live item have the list
   `date_warnings`. An entry has `field` (`pubDate` or `lastBuildDate`), `fault`
   and `text`, the text of the feed, with a maximum of 100 characters. A
   crawler that sends no list gives no warning.
2. The node makes one warning text from each entry. It names the channel, the
   track GUID or the live item GUID, the text of the feed and the exact error.
   For `missing_time_zone`, it says that the index read the time as UTC.
3. One ingest keeps the first 20 date warnings. One more warning gives the
   count of the others. Each event holds the full warning list, so a feed with
   many incorrect dates must not fill the event log.
4. The kind in `GET /v1/feed-problems` is `incorrect_date`. Its `warning` has
   `field`, `reason` (the `fault`), and `track_guid` or `live_item_guid`. Each
   of the two GUIDs is null for a date of the channel. `track_guid` is a new
   field of `warning`.

### 4. The error text of a refusal

1. `source_gone_answers` keeps the reason of the last counted refusal in
   `last_error`, with a maximum of 500 characters. For a body that does not
   parse, it is the error text of the parser. An XML error gives its line and
   its column. For a refusal of ADR 0110 §10, it is the reason of the node.
2. `source_answer` gives it as `error`. It is null for `source_gone`, and for a
   row that an earlier release wrote.
3. A gone answer removes the text.

### 5. The sequence of the deploy

The node goes before the crawler or with it. An older node ignores
`date_warnings`. An older crawler sends none.

## Alternatives Considered

### Repair a body before the XML parse
A repair of a bare `&` or of white space before the XML declaration keeps a
feed that is not well-formed. The owner then does not learn of the error, and
other clients refuse the feed. The operator refused it.

### No value for the two date forms, with a warning
This is a correct result of §1 also. The operator selected the read, because
the date is clear in each case.

## Consequences

- A warning shows after an ingest that changes the feed (ADR 0129 §5 item 4).
  A date that the index reads for the first time is such a change. An
  `unreadable` date of an item that the index holds is not a change, so its
  warning waits for the next change.
- A `source_refused` row needs a feed that the node holds. A refused body of a
  feed that the node does not hold gives no row (ADR 0129 §9 item 1).
- `start` and `end` of a live item are not RSS dates, so §2 does not apply. The
  Podcast Namespace owns their form. An unreadable value gives no warning today.
- After the deploy, a forced `feed` pass with `--no-revalidate` must read the
  feeds with a track that has no date. On the backup of 2026-12-30, the next
  query gives 16 feeds and 54 tracks. Some of these items can have no `pubDate`.

  ```sql
  SELECT f.feed_url, count(*) FROM tracks t JOIN feeds f USING (feed_guid)
  WHERE t.pub_date IS NULL GROUP BY f.feed_url;
  ```

  `AGENTS.md` names the pass in "Open Checks" until the check passes (ADR 0077
  §2).

## Guards

`tests/adr0138_public_warning_tests.rs` examines §3 and §4.
`stophammer-parser/tests/date_warnings.rs` examines §2. No visual criterion
applies.
