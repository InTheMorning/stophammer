# The Podcast Index Parser And stophammer-parser

Date: 2027-01-01. This record compares two feed parsers. It states no rule and
changes no code. The list at the end gives the decision of the operator on each task.

## Sources

| Name | Source | Commit |
|---|---|---|
| PI | `partytime_3`, the published parser of the Podcast Index (MIT) | `48922e7` |
| SH | `stophammer-parser` | `dd6f9fe` |
| CR | `stophammer-crawler`, which gives the body to SH | `18a03f9` |
| Node | `stophammer` | `f015852` |

A PI path is relative to `src/` of `partytime_3`. An SH path is relative to
`stophammer-parser/src/`. A CR path is relative to `stophammer-crawler/src/`.
A Node path starts at the root of this repository.

PI is a port of a JavaScript parser to Rust. It keeps the results of the
JavaScript XML library, which finds a tag by its literal prefix text. SH reads
a feed with the XML library `roxmltree` and a table of rules.

## Method

- Both programs parsed approximately 100 small feeds that were written for this
  comparison. PI ran with its `replay` command.
- Both programs parsed the test feeds of the PI repository.
- Both programs parsed 7,538 stored feed bodies from March 2026. These are feeds
  that an index already held, so the set contains few rejected feeds.
- A production backup of 2026-12-30 and a crawl record of March 2026 gave the
  counts of stored values and of parse errors.
- ChatGPT read the code of both parsers in two separate runs. The differences in
  the tables come from a test or from a read of the cited lines.

The mark **[I]** shows an inference. Each rating is a judgment for a music
index, so each rating is also an inference. The ratings are:

- **PI**: the PI behavior is better for the index.
- **SH**: the stophammer behavior is better for the index.
- **None**: the difference has no effect on the index.

## Results On Real Feeds

Both parsers accepted 7,522 of the 7,538 bodies. In these feeds, both gave
23,805 tracks, the same item GUIDs and the same enclosure URLs. No feed had a
repeated item GUID. SH rejected the other 16 feeds because they have no
`podcast:guid`. PI accepted them.

| Difference in the 7,522 feeds | Feeds | Items |
|---|---|---|
| Title: PI changed a number, or read a different `itunes:title` | 7 | 8 |
| Date: PI read it and SH gave none | 7 | 14 |
| Duration: PI gave 1800 and SH gave none | 5 | 41 |
| Enclosure type: PI guessed it and SH gave none | 5 | 41 |
| `explicit`: SH took the value of the channel | 2 | not counted |

Other counts:

- No body had an item or channel in which a `media:`, `podcast:` or `itunes:`
  element comes before the plain `title`, `guid` or `description`. Thus the SH
  defect in row 1 has no case in this set.
- No body had a split that is not an integer.
- In the backup, 7,651 of 12,150 remote value time splits have a start time
  with a fraction. PI rounds each of them.
- In the backup, 4 of 39,889 payment routes have a split of zero or less. They
  are in one feed.
- In the backup, 54 of 29,905 tracks have no date.
- The crawl record has approximately 1.78 million results and 80 XML errors.
  A DTD caused 19 errors, and text before the XML declaration caused 18. An
  unknown token caused 12, an incorrect name 10, and an unknown entity 7. Six
  bodies had no root. Eight had other causes. The record does not show
  how many of them PI can repair.
- In the PI test feeds, SH rejected 406 bodies with no `podcast:guid` and 70
  Atom bodies. PI parsed both groups.

## Differences

### Names And Text

| # | Input | PI | SH | Rating |
|---|---|---|---|---|
| 1 | `podcast:guid`, `media:title` or `media:description` comes before the plain `guid`, `title` or `description` | Reads the plain element (`tags/item/mod.rs:95`, `tags/item/title.rs:11`) | **Defect.** A rule with no namespace matches each namespace, so the first element gives the value (`engine.rs:568-575`, `profile.rs:110,120,311,321`). | PI |
| 2 | A prefix other than `podcast:` with the correct namespace URI | Does not read the element (`fxp/parser.rs:298,447`) | Reads it (`engine.rs:577-586`) | SH |
| 3 | A `podcast:` prefix that the feed does not declare | Reads the element | Rejects the full feed (`engine.rs:499-506`) | PI |
| 4 | A `podcast:` prefix with an incorrect URI | Reads the element | Does not read it, so the feed has no `podcast:guid` and is rejected (`check.rs:31`) | PI |
| 5 | A title or item GUID such as `001`, `2.0` or `0x10` | Changes it to `1`, `2` or `16`. A title `true` becomes empty (`fxp/value.rs:130`, `fxp/strnum.rs:22`) | Keeps the text (`engine.rs:589`) | SH |
| 6 | `itunes:title` in an item | Replaces the title (`tags/item/title.rs:17-20`) | The first element in the document gives the title, as in row 1 | None: one real feed |
| 7 | Two plain titles in an item | Gives an empty title | Gives the first title | SH |

### The Body Before The Parse, And Rejected Feeds

| # | Input | PI | SH and CR | Rating |
|---|---|---|---|---|
| 8 | A bare `&` in a text or in an enclosure URL, an HTML entity such as `&nbsp;`, no space before `xmlns:` | Repairs the text in four steps, and stops when the XML is valid (`fxp/ladder.rs:54`, `fxp/fixups.rs:4-34`). Step 3 changes each `&` of the body. | Rejects the feed. CR has no repair (`engine.rs:499-506`, CR `crawl.rs:541`). | PI |
| 9 | Space or an empty line before the XML declaration | Removes it (`ingest/mod.rs:21`) | Rejects the feed | PI |
| 10 | A control character that XML does not permit | Accepts the feed | Rejects the feed | PI |
| 11 | A DOCTYPE | Reads the feed and the entities of the DOCTYPE | Rejects the feed | PI for the feed. **[I]** The SH rule prevents attacks that expand entities. |
| 12 | A body that is not UTF-8 | Ignores the charset declaration. A Latin-1 letter becomes U+FFFD. | The same result (CR `crawl.rs:1381`) | None |
| 13 | Body size | 73,400,320 bytes (`feed.rs:34`) | 16 MiB after decompression (CR `crawl.rs:310`, ADR 0054 §2) | SH: it limits the memory |
| 14 | More than 1,000 items | Reads the first 1,000 and drops the others with no error (`feed.rs:247`) | SH reads all items. The node refuses a music feed of more than 500 tracks and gives the reason (Node `src/api.rs:3796`, `src/node_mediums.rs:32`). | SH |
| 15 | More than 100 levels of elements | Reads the feed. Its own limit is 5,000 (`fxp/parser.rs:39`) | Rejects the feed (`depth.rs:14`) | None |
| 16 | No `podcast:guid` | Accepts the feed. PI has its own feed ID. | Rejects the feed (`check.rs:31`, ADR 0074 §4) | SH: the GUID is the feed identity |
| 17 | No channel title | Accepts the feed | Rejects the feed (`check.rs:24`) | None |
| 18 | An Atom feed | Reads it (`feed.rs:391`, `tags/atom/`) | Rejects it: no `<channel>` (`engine.rs:508`) | None: PI reads no payment data from Atom |

Both parsers reject an unclosed tag, a repeated attribute and text after the
root element. Both accept a byte order mark.

### Item Identity

| # | Input | PI | SH and node | Rating |
|---|---|---|---|---|
| 19 | No item GUID, or an empty one | Uses the enclosure URL as the GUID (`tags/item/mod.rs:95-110`) | Drops the item (`check.rs:80-83`) | SH for identity: a new audio URL would make a new track. PI holds more items. |
| 20 | No enclosure, or an enclosure URL that is not HTTP | Drops the item (`tags/item/mod.rs:81-94`) | Keeps the item | SH: it keeps the data. One track in the backup has no enclosure. |
| 21 | No item title | Keeps an empty title | Drops the item (`check.rs:83`) | SH |
| 22 | Two `guid` elements in one item | Joins them as `g1,g2` | Uses the first | SH |
| 23 | Two items with the same GUID | Writes two insert statements. **[I]** The key of its table is `(feedid, guid)`, so the first row stays, unless the run updates the feed. | SH gives both items. The node key is the feed GUID and the track GUID, so the last item replaces the first (Node `src/db.rs:8093`). **[I]** No warning tells the author. | None for the stored set. A warning is absent. |
| 24 | `podcast:guid` of more than 36 characters | Writes no GUID row (`tags/channel/guid.rs:22-33`) | Keeps the text. The node accepts only a UUID (Node `src/verifiers/feed_guid.rs:19`). | None |

A `guid` that has an attribute and no text becomes `[object Object]` in PI, so
two such items have the same GUID. SH drops these items.

### Value Data

| # | Input | PI | SH | Rating |
|---|---|---|---|---|
| 25 | More than one `podcast:value` block | Keeps one: the last with the type `lightning`, or else the first (`tags/channel/value.rs:16`) | Keeps all blocks with an index (`engine.rs:689-741`, ADR 0098) | SH |
| 26 | A split of `50.5`, `50%` or a number with spaces | Gives 50.5, 50 and 50 | Gives 0 and keeps the text in `split_text` (`engine.rs:661-665`). The node refuses a feed with no positive split (Node `src/verifiers/v4v_payment.rs:101`). | PI, with no real case found |
| 27 | A recipient with no address | Keeps it (`tags/channel/value.rs:30`) | Drops it (`engine.rs:642`) | SH |
| 28 | `suggested` of a value block | Keeps it (`tags/channel/value.rs:82`) | Keeps it only in the raw tag list (`engine.rs:1549`) | None |
| 29 | A value time split with a fraction | Rounds the times and the percentage (`tags/item/value.rs:40-46`) | Keeps the fraction (`engine.rs:816-960`) | SH |
| 30 | A value time split with no duration | Drops it (`tags/item/value.rs:37`) | Keeps it with no duration | SH |
| 31 | A value time split with no `remotePercentage` | Gives 0 | Gives no value | SH |
| 32 | A value time split with local recipients | Loses the recipients and gives an empty remote row | Keeps the recipients (ADR 0073) | SH |
| 33 | A remote split with a feed URL and no feed GUID | Keeps the URL | Drops the split (`engine.rs:854-868`) | PI, for a small number of feeds **[I]** |
| 34 | `<podcast:remoteItem/>` with no attributes in a split | The `replay` program stops with exit code 1 | Drops the split and reads the feed | SH |

### The Other Podcast Tags

| # | Tag | PI | SH | Rating |
|---|---|---|---|---|
| 35 | `liveItem` | Needs an enclosure, uses its URL if there is no GUID, and drops an old ended item. An unknown status becomes `ended`. Gives no value data (`tags/channel/live_item.rs:12-50`, `tags/util.rs:248`). | Needs a GUID, a title and a status. Keeps the value data, each `liveValue` and each `contentLink` (`engine.rs:303-381`, `check.rs:114`). | SH |
| 36 | `medium` | Finds a part of the text, so `notmusic` becomes `music`. Lists of a different medium lose their `L` (`tags/util.rs:221`). | Keeps the raw text and compares the full value (`medium_group.rs:40`) | SH |
| 37 | `podroll` | Gives nothing for a podroll of one feed (`tags/channel/podroll.rs:35`). Eight of 74 real podrolls have one feed. | Keeps each entry (`engine.rs:1042`) | SH |
| 38 | `remoteItem` in the channel, `publisher` | Does not read them (`tags/channel/mod.rs:35-63`) | Reads them (`engine.rs:962-1107`) | SH |
| 39 | `alternateEnclosure`, `images`, `block`, `season`, `episode` | Does not read them (`tags/item/mod.rs:57-75`) | Reads them (`engine.rs:1373`, `engine.rs:747`) | SH |
| 40 | `txt` | Does not read it | Reads the purpose `npub`. Keeps the others in the raw tag list (`engine.rs:1201`). | SH |
| 41 | `funding` | Keeps the first (`tags/channel/funding.rs:10`) | Keeps all in the channel, the items and the live items (`engine.rs:1264-1300`) | SH |
| 42 | `person` | Adds `host` and `cast` to a channel person. Drops an item person with no attributes (`tags/item/person.rs:24`). | Keeps the stated text and the feed links (`engine.rs:1167`) | SH |
| 43 | `locked` | Reads `yes` only on an element with attributes (`tags/channel/locked.rs:9`) | Reads `yes` and `no`. Does not read `true` (`transform.rs:66`). | SH |
| 44 | `chapters`, `transcript` | Gives nothing for two `chapters` elements. Drops a transcript with no type (`tags/item/transcript.rs:16`). | Uses the first `chapters`. Keeps the transcript (`engine.rs:1502`). | SH |
| 45 | `soundbite`, `socialInteract`, `location` | Gives typed rows | Keeps them in the raw tag list. CR removes that list before it sends the feed (CR `crawl.rs:781`). | None now. PI, if a client wants previews or places. |

### The RSS And iTunes Tags

| # | Tag | PI | SH | Rating |
|---|---|---|---|---|
| 46 | `pubDate` with an incorrect weekday, no time zone, or only a date | Reads it (`jscompat/v8date.rs:845`) | Gives no date (`date.rs:28`) | PI |
| 47 | A date that no parser can read | Gives 0 | Gives no date | SH |
| 48 | Channel date from `lastBuildDate` | Uses it as the feed date (`tags/channel/pub_date.rs:8`) | Keeps the two apart (ADR 0043) | SH |
| 49 | `itunes:new-feed-url` | Keeps the first, but not if the element has an attribute | Keeps the first. CR can follow it (CR `follow.rs:231`, ADR 0052). | SH |
| 50 | `itunes:duration` that is not readable | Gives 1800 seconds (`tags/util.rs:161-177`) | Gives no duration (`duration.rs`) | SH |
| 51 | `itunes:explicit` absent in an item | Gives 0 | Uses the channel value (`engine.rs:409-412`) | SH |
| 52 | Enclosure with no type | Guesses it from the URL (`tags/util.rs:71`) | Gives no type | SH, because ADR 0025 keeps source values |
| 53 | `itunes:author` of an item | Does not read it | Reads it. The node uses it as the track artist. | SH |
| 54 | `description`, `itunes:summary`, `content:encoded` | The longer `content:encoded` replaces the text. Keeps the HTML (`tags/channel/description.rs:9-31`). | Uses `description`, then the summary. Removes the HTML. Does not read `content:encoded` (`profile.rs:115`). | None: one real feed has `content:encoded` |
| 55 | `itunes:block` | `yes` sets the feed to dead (`feed.rs:572`) | Does not read it. Reads `podcast:block` (ADR 0057). | None: one real feed has the tag |
| 56 | `itunes:category`, `generator`, owner email, `episodeType` | Reads them | Does not read them. The category is in 697 of the 7,538 bodies. | None now. PI, if the index lists genres. |
| 57 | WebSub links (`rel="hub"`) | Reads the hub and the self link (`tags/channel/pubsub.rs:9`) | Reads the self link only | None. 17 of the 7,538 bodies have a hub. |

## The Five Most Important Differences

1. A title, GUID or description from a different namespace can replace the plain
   element in SH (row 1). This is a defect in SH. The stored set has no case.
2. PI repairs small XML errors, and SH rejects the full feed (rows 3 and 8 to
   11). The crawl record has 80 XML errors in approximately 1.78 million
   results. PI can repair only a part of them **[I]**.
3. PI changes titles and GUIDs that look like numbers (row 5). SH keeps them.
   This occurred in the real feeds.
4. SH gives no date for a date with an incorrect weekday or no time zone
   (row 46). PI reads it. This occurred in 7 real feeds.
5. The two parsers use different identity and value rules. SH needs a
   `podcast:guid` and an item GUID, and PI needs an enclosure (rows 16, 19 and
   20). PI keeps one value block, rounds the time splits and loses the local
   recipients (rows 25 to 32).

For a music index, the value data and the identity rules of SH are better. The
body repair and the date rules of PI are better.

## Possible Tasks

The operator decided on each task on 2027-01-01. The rule of the operator is in
[ADR 0138](../adr/0138-a-value-that-breaks-the-specification-gets-a-public-warning.md)
§1: read a permitted value with no warning. Refuse a value that the
specification does not permit with a public reason, or read it with a public
warning. Never repair incorrect data silently.

1. Let a rule with no namespace match only an element with no namespace (row 1).
   Change the parser.
   Operator choice 2027-01-01: yes, as a defect correction.
2. Read a date with an incorrect weekday, and a date with no time zone as UTC
   (row 46). Change the parser.
   Operator choice 2027-01-01: yes, with a public warning. RSS 2.0 and RFC 822
   permit neither form.
3. Repair a small set of body errors before the parse: space before the XML
   declaration, a bare `&`, HTML entities and control characters (rows 8 to 10).
   Operator choice 2027-01-01: no. The parser does not repair a body. The
   problem list gives the error text and the position of each refused body of a
   held feed.
4. Accept the prefix `podcast:` when the feed does not declare it (row 3). The
   crawl record has no such error, so the priority is low.
   Operator choice 2027-01-01: not now. No real case was found.
5. Read a split that has a fraction, a percent sign or spaces (row 26). This
   needs a decision on the rounding. No real case was found.
   Operator choice 2027-01-01: not now.
6. Give a warning in `GET /v1/feed-problems` when two items have the same GUID
   (row 23). No real case was found.
   Operator choice 2027-01-01: not now.

Not recommended: the enclosure URL as the item GUID (row 19), the numeric change
(row 5), the guess of the enclosure type (row 52) and the DOCTYPE (row 11).

## Limits

- The stored bodies come from feeds that an index already held. The set cannot
  show how frequently a rejected feed occurs.
- The bodies are from March 2026.
- The tests of the PI repository did not run.
- The PI results come from `replay`. This comparison did not examine the
  database that PI writes to or the service that fetches its feeds.
