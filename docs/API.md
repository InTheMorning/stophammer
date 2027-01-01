# Stophammer API Reference

Base URL: `http(s)://<node>:<port>`

All responses are JSON unless otherwise noted. Error responses use the format:

```json
{"error": "human-readable message"}
```

Rate limiting applies to all endpoints except `/health`. When exceeded, the server returns `429 Too Many Requests`:

```json
{"error": "rate limit exceeded"}
```

Resolver status, diagnostics, and review endpoints were retired in Phase 1 of
the v4v music metadata refactor. This reference documents the surviving HTTP
surface.

---

## 1. Health & Info

The `/v1` paths serve the `music` group. The `/music/v1` paths give the same
answers. Each other held group uses `/{group}/v1`.

### GET /api and GET /api.html

Give the HTML API explorer.

### GET /openapi.json

Gives the OpenAPI document for the node mode.

### GET /health

Liveness probe. Returns plain text `ok`.

- **Authentication:** None
- **Response:** `200 OK` with body `ok` (text/plain)

---

### GET /node/info

Returns the ed25519 public key, the version, the git revision, the assembly time and the medium groups of this node.

- **Authentication:** None
- **Response:**

```json
{
  "node_pubkey": "0805c402f021e6e0dfbb6b2f5d34628f7b166b075a0170e6e5e293c50b3b55e2",
  "version": "0.26.0",
  "git_revision": "a1b2c3d-dirty",
  "built_at": "2026-09-25T10:30:45Z",
  "mediums": [
    { "group": "music", "admission": "open" },
    { "group": "podcast", "admission": "list" }
  ]
}
```

| Field | Type | Meaning |
|-------|------|---------|
| `node_pubkey` | string | Hex-encoded ed25519 public key of this node |
| `version` | string | The version of the node, from `Cargo.toml` |
| `git_revision` | string \| null | Short git commit hash, with `-dirty` suffix if the working tree has changes. Null if the node was not assembled by `deploy.sh`. |
| `built_at` | string \| null | ISO-8601 UTC timestamp of assembly. Null if the node was not assembled by `deploy.sh`. |
| `mediums` | array | The medium groups of the node, in the sequence of `NODE_MEDIUMS` ([ADR 0110](adr/0110-a-node-holds-a-set-of-medium-groups.md) section 8.1). Each entry has `group` and `admission` (`open` or `list`). A community node gives the groups of its primary. A reader takes an absent field as `music` with `open`. |

| Code | Meaning |
|------|---------|
| 200  | Success |

---

### GET /node/publisher-feeds

Lists held publisher feeds with no group or item data. It lists also a
publisher feed that is in no path, which `GET /v1/feeds/{guid}` answers with
status 404 (ADR 0110 section 7.8). The node gives the feed
GUID, source URL and last change time. The path uses the cursor, limit and
`reverse` parameters of `GET /v1/feeds/recent`.

**Response (`200 OK`):**

```json
{
  "data": [
    {
      "feed_guid": "publisher-feed-guid",
      "feed_url": "https://example.com/publisher.xml",
      "updated_at": 1710288000
    }
  ],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

| Code | Meaning |
|------|---------|
| 200  | Success |

---

## 2. Ingest

### PUT /ingest/admission/{group}

Sets the URL list for a held group with `list` admission. Only a primary has this route.
The JSON body has `crawl_token` and `urls`, an array of strings.
The answer has `added` and `removed`, each an array of URLs.

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | `urls` is empty |
| 403  | The crawl token is not valid |
| 409  | The node does not hold the group with `list` admission |

### GET /v1/admission/{group}/unlisted

Lists feeds in a held group when their source URLs are not on its list. Send the admin token in `X-Admin-Token`. A move from a listed URL keeps a feed out of this answer.
Only a primary has this route. The answer is an array.
Each row has `feed_guid`, `source_url`, `title` and `updated_at`, a Unix time.
A group that the node does not hold with `list` admission gives status 409.

### POST /ingest/feed

Crawler submission endpoint. Validates the feed through the verifier chain and, on success, writes the feed, tracks, payment routes, and events atomically.

- **Authentication:** Crawl token (in request body as `crawl_token`)
- **Available on:** Primary only
- **Max body size:** 2 MiB for the music group, 16 MiB for the podcast group
- **Max tracks per request:** 500 for the music group, 5,000 for the podcast group

The limits of each group are constant (ADR 0112 §1). The route accepts the
largest limit of the groups that the node holds. Then the node applies the
limit of the feed group. The node selects a verifier chain and limits from the group of `podcast:medium`.
The node refuses a feed with no group, or a group that it does not hold.
Each such reason starts with `[medium_group]` and cites ADR 0110.
The publisher feed has no group. A held music feed must name it by GUID or
source URL. Otherwise, the node refuses it with
`[publisher] publisher_not_named` before the publisher chain runs. The node
uses `VERIFIER_CHAIN_PUBLISHER` for publisher feeds. Its default is
`feed_guid`. A publisher feed can have at most 1,000 remote items. A larger
list gives status 400 with a reason that starts with `[publisher]`. A body
over the limit of its group gives status 413.

**Request body:**

```json
{
  "canonical_url": "https://feeds.example.com/my-music-feed",
  "source_url": "https://feeds.example.com/my-music-feed",
  "crawl_token": "your-crawl-token",
  "http_status": 200,
  "content_hash": "sha256-hex-of-feed-body",
  "redirects": [
    { "url": "https://feeds.example.com/my-music-feed", "status": 301 }
  ],
  "feed_data": {
    "feed_guid": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
    "title": "My Music Feed",
    "description": "A music podcast feed",
    "image_url": "https://example.com/cover.jpg",
    "language": "en",
    "explicit": false,
    "itunes_type": "serial",
    "raw_medium": "music",
    "author_name": "Artist Name",
    "owner_name": "Artist Name",
    "pub_date": 1710288000,
    "new_feed_url": null,
    "locked": false,
    "locked_owner": null,
    "remote_items": [
      {
        "position": 0,
        "medium": "publisher",
        "remote_feed_guid": "artist-feed-guid",
        "remote_feed_url": "https://example.com/artist.xml",
        "rel": null
      }
    ],
    "persons": [
      {
        "position": 0,
        "name": "Artist Name",
        "role": "vocals",
        "group_name": null,
        "href": "https://example.com/artist",
        "img": null,
        "npub": "npub1..."
      }
    ],
    "entity_ids": [
      {
        "position": 0,
        "scheme": "nostr_npub",
        "value": "npub1..."
      }
    ],
    "links": [
      {
        "position": 0,
        "link_type": "website",
        "url": "https://example.com/artist",
        "extraction_path": "feed.link"
      }
    ],
    "feed_payment_routes": [
      {
        "recipient_name": "Artist Name",
        "route_type": "node",
        "address": "02abc...lightning-pubkey",
        "custom_key": "7629169",
        "custom_value": "podcast-guid",
        "split": 100,
        "fee": false,
        "value_type": "lightning",
        "value_method": "keysend",
        "block_index": 0
      }
    ],
    "tracks": [
      {
        "track_guid": "b2c3d4e5-f6a7-8901-bcde-f12345678901",
        "title": "Track Title",
        "pub_date": 1710288000,
        "duration_secs": 240,
        "enclosure_url": "https://example.com/track.mp3",
        "enclosure_type": "audio/mpeg",
        "enclosure_bytes": 3840000,
        "alternate_enclosures": [
          {
            "position": 1,
            "url": "https://example.com/track.flac",
            "mime_type": "audio/flac",
            "bytes": 12000000,
            "rel": "alternate",
            "title": "Lossless",
            "extraction_path": "track.podcast:alternateEnclosure[0]"
          }
        ],
        "track_number": 1,
        "season": 1,
        "explicit": false,
        "description": "A great track",
        "author_name": "Track Artist",
        "remote_items": [
          {
            "position": 0,
            "medium": "publisher",
            "remote_feed_guid": "track-artist-feed-guid",
            "remote_feed_url": "https://example.com/track-artist.xml",
            "rel": null
          }
        ],
        "persons": [],
        "entity_ids": [],
        "links": [],
        "payment_routes": [{
          "recipient_name": "Artist Name",
          "route_type": "node",
          "address": "02abc...lightning-pubkey",
          "custom_key": "7629169",
          "custom_value": "podcast-guid",
          "split": 100,
          "fee": false,
          "value_type": "lightning",
          "value_method": "keysend",
          "block_index": 0
        }],
        "value_time_splits": [{
          "form": "local",
          "start_time_secs": 0,
          "duration_secs": 60,
          "value_type": "lightning",
          "value_method": "keysend",
          "block_index": 0,
          "recipients": [{
            "recipient_name": "Artist Name",
            "route_type": "node",
            "address": "02abc...lightning-pubkey",
            "custom_key": "7629169",
            "custom_value": "podcast-guid",
            "split": 100,
            "fee": false,
            "value_type": "lightning",
            "value_method": "keysend",
            "block_index": 0
          }]
        }]
      }
    ],
    "live_items": [
      {
        "live_item_guid": "live-item-guid",
        "title": "Tonight's Listening Party",
        "status": "pending",
        "start_at": 1710291600,
        "end_at": 1710298800,
        "content_link": "https://example.com/live",
        "pub_date": 1710291600,
        "duration_secs": null,
        "enclosure_url": null,
        "enclosure_type": null,
        "enclosure_bytes": null,
        "alternate_enclosures": [],
        "track_number": null,
        "season": null,
        "explicit": false,
        "description": "Live premiere stream",
        "author_name": "Artist Name",
        "persons": [],
        "entity_ids": [],
        "links": [],
        "payment_routes": [],
        "value_time_splits": []
      }
    ]
  }
}
```

`force_reingest` is an optional boolean with the default `false`. With `true`, the node does not
skip a feed with an unchanged content hash. `parse_error` is an optional string. It gives the parser
error when a `2xx` answer has a body that does not parse (ADR 0121 §1).

`feed_data` is `null` when the crawler could not parse the feed or received an HTTP error.
The node handles gone reports and parse error reports before the verifier chain.
Other submissions continue to the verifier chain.

`date_warnings` is an optional list on `feed_data`, each track, and each live item (ADR 0138).
Each entry has a `field` (`pubDate` or `lastBuildDate`), a `fault`, and the date `text` from the feed.
The node uses at most 100 characters of each date text.
The node keeps the first 20 date warnings and adds one warning with the count of the other date warnings.

`chapter_titles` is optional in the body of `POST /ingest/feed` (ADR 0136 §§4–5).
Each entry has a `track_guid` and a `titles` list. Each title has a
`position` in the episode's `value_time_splits` list, from 0, and `title`
text. If the feed repeats the track GUID, the entry applies to the last item.

An empty `titles` list removes the stored titles for that episode. If the
submission has no entry for an episode, the node compares its remote splits
with the stored splits. The node keeps a title when the start time, remote
feed GUID and remote item GUID agree. The node trims each title.
It drops empty titles and titles longer than 500 characters.
It also drops titles for local splits, unknown tracks and unknown positions.

`redirects` lists each redirect hop the crawler followed, from `source_url`
to `canonical_url`. Each hop has a `url` and an HTTP `status`. The list is
empty when the crawler followed no redirect. An older crawler sends no
`redirects` field. The node treats a missing field as an empty list (ADR
0052 sections 1 and 2).

The node records `canonical_url` when each hop is `301` or `308`. When one
hop has a different status, such as `302`, `303` or `307`, the node records `source_url` (ADR 0117). The
recorded URL is the `feed_url` of a new feed GUID, the URL observation, the
copy row and the key of the content hash check.

`new_feed_url` is the channel `itunes:new-feed-url` value. `locked` and
`locked_owner` come from `podcast:locked` and its `owner` attribute. The
node stores `locked` and `locked_owner` as facts only. These two fields do
not move a record (ADR 0052 section 3).

`remote_items` carries feed-level or track-level `podcast:remoteItem`
references exactly as seen in RSS. For a music feed or track that points to a
publisher feed, the relation hint is typically `medium="publisher"`. `persons`,
`entity_ids`, and `links` carry staged source claims from the parser. Track and
live-item payloads also support `alternate_enclosures`. `live_items` carries
parsed `podcast:liveItem` entries; `pending` and `live` rows are staged in
`live_events`, while `ended` rows with enclosures are promoted into normal
tracks.

Each `alternate_enclosures` entry can also give `is_default`, `bitrate`,
`height`, `lang`, `codecs` and `sources` (ADR 0132). Each source has `uri`
and an optional `content_type`. A missing `is_default` is `false`, and a
missing `sources` is an empty list. A live item can give `live_values`, a
list of entries with `uri` and an optional `protocol` (ADR 0125).

`rel` is the raw `rel` attribute on a remote item. The Podcast Namespace does
not specify `rel` on `podcast:remoteItem`. The API marks this value as
non-standard.

Text interpretation happens during ingest, not crawl. ADR 0049 section 5 owns
these rules:

- `publisher_text` is the trimmed `itunes:owner` name. The rule has no host
  exception. A Wavlake album reports `publisher_text` "Wavlake" because its
  `itunes:owner` name is "Wavlake".
- `release_artist` is the trimmed `itunes:author` name. When a feed states no
  `itunes:author`, `release_artist` is the `itunes:owner` name, unless that
  name is a known platform name such as "Wavlake". When neither value is
  usable, `release_artist` is "Unknown Artist".
- `release_artist_source` names the value that `release_artist` used:
  `itunes_author`, `itunes_owner`, or `placeholder`.

**Response (`200 OK`):**

```json
{
  "accepted": true,
  "no_change": false,
  "reason": null,
  "events_emitted": [
    "uuid-1",
    "uuid-2",
    "uuid-3"
  ],
  "warnings": ["[enclosure_type] track 'xyz' has video enclosure type 'video/mp4'"]
}
```

| Field | Type | Description |
|-------|------|-------------|
| `accepted` | bool | `true` when the feed was written to the database |
| `no_change` | bool | `true` when the content hash matched the cache (no write performed) |
| `reason` | string? | Rejection reason when `accepted` is `false` |
| `events_emitted` | string[] | UUIDs of events emitted, in emission order |
| `warnings` | string[] | Non-fatal verifier warnings stored with the events |
| `source_url` | string? | The stored source URL of the held record. Given only when `reason` is `source_conflict` (ADR 0051 section 5). Absent in each other answer |
| `retire_pending` | bool? | `true` when a counted refusal waits for a later retirement (ADR 0110 section 10.5). Absent in each other answer |

| Code | Meaning |
|------|---------|
| 200  | Accepted, rejected, or no-change (check `accepted` and `no_change` fields) |
| 400  | The body is not JSON. Or `feed_data` is missing after verification. Or the track count exceeds the limit of the feed group. Or a publisher feed has more than 1,000 remote items |
| 413  | The body exceeds the limit of its group, or the limit of a publisher feed or a person feed |
| 422  | The JSON body does not have the form of the request |
| 429  | Rate limit exceeded |
| 500  | Internal error |

**A block rejects the submission first (ADR 0053 section 1):**

The node checks a block table right after the crawl-token check. The check
reads the declared GUID and both URLs. A row with no group rejects each
matching submission. Its refusal is not counted. A row with a group rejects a
matching submission when its declared medium is not in that group, for example
`podcast` or `video` for a row with the group `music`. This refusal is
counted for a held feed (ADR 0110 §10.2, ADR 0113).

A medium in the group continues to the usual checks. A block does not expire.

| Value | Meaning | The crawler should |
|-------|---------|---------------------|
| `blocked` | An operator blocked this GUID or this URL | Not retry. An operator must remove the block first |

**A source URL can apply a `podcast:block` tag to this index (ADR 0057 sections 2 and 3):**

The node evaluates the channel-level `podcast:block` tags from the Podcasting 2.0
specification, in this sequence, over all the tags:

1. A tag with `id="musicindex"` and the value `no` admits the feed. This is
   true also when an unbounded `yes` is in the same feed.
2. A tag with `id="musicindex"` and the value `yes` blocks the feed.
3. A tag with no `id` and the value `yes` blocks the feed.

A tag with a different `id`, such as `podcastindex`, has no effect. The node
compares each value after trim, with no case sensitivity.

When an update submission has a matching tag, the node retires the record.
The node signs `FeedRetired` with `podcast_block`. No row is added to `feed_blocks`.
The primary keeps a hold on the GUID for the source URL. Only that URL can
bring the GUID back (ADR 0079 section 2).
When a new feed submission has a matching tag, the node makes no feed record.
No block rule applies to mirrors, record conflicts, or GUID changes.

The publisher can remove this restriction. Remove the tag, or change it to
`id="musicindex"` with value `no`.

`itunes:block` has no effect on this index. It addresses Apple Podcasts and the
podcast directories. A `podcast:block` `no` with no `id` also has no effect. It
names no service. These are the tags for each wish of a publisher:

| The publisher wants | The channel holds |
|---|---|
| Leave the podcast apps, and stay on this index | `<itunes:block>Yes</itunes:block>` |
| Leave this index only | `<podcast:block id="musicindex">yes</podcast:block>` |
| Leave every place | `<itunes:block>Yes</itunes:block>` and `<podcast:block>yes</podcast:block>` |
| Leave every place except this index | The two tags above, and `<podcast:block id="musicindex">no</podcast:block>` |

| Value | Meaning | The crawler should |
|-------|---------|---------------------|
| `source_blocked` | The source URL matches a block tag | Do not retry. The publisher must remove the block |

**A gone source URL retires the record on its second answer (ADR 0067):**

A crawler that gets `404` or `410` from a URL, with no redirect before it,
sends an ingest submission with that status and no `feed_data`. The node
accepts the submission only when the URL is the stored source URL of a
record. A `404` and a `410` count from each host (ADR 0122). The node keeps
the time of the first accepted submission of a record. A second accepted
submission, 24 hours or more after the first, retires the record.

The node signs `FeedRetired` with `reason` set to `source_gone`. It writes no
row to `feed_blocks`. An ingest of a body for the record clears the count. So
the feed can come back on a crawl after that. The primary keeps a hold on the
GUID for the source URL, so only that URL can bring the GUID back (ADR 0079
section 2).

| Value | Meaning | The crawler should |
|-------|---------|---------------------|
| `source_gone_observed` | The first accepted report of a gone source. Or a second report less than 24 hours after the first | Keep crawling. Report again on the next gone answer |
| `source_gone` | A second accepted report, 24 hours or more after the first. The record is retired | Stop crawling this URL |
| `source_gone_ignored` | The node did not accept the report. The URL is not a stored source URL. Or a redirect carried it. Or the canonical URL differs from the source URL | Nothing to do |

The node counts a refusal only when two conditions are true: the submission
has a body, and its URL is the stored source URL of a feed in the index
(ADR 0110 §10.2).

A counted refusal of a held feed includes `retire_pending: true`. A refusal
24 hours or more after the first retires the feed with reason
`source_refused`. The node writes a hold and no block. The answer of that
retire does not include `retire_pending`, because no record waits. An
accepted body or a `no_change` answer deletes the time of the first refusal.
The section "A held feed gets a counted refusal" of `docs/operations.md`
gives the full table.

**A source that gives no feed retires its feed (ADR 0121):**

A crawler that gets a `2xx` answer with a body that the parser refuses sends
an ingest submission with that status, no `feed_data` and `parse_error`, the
text of the parser error. A redirect before the answer does not stop the
report. The node counts the report as a refusal of ADR 0110 §10 when the
request URL is the stored source URL of a held record. A refusal and a report
add to the same count. The retire writes a hold and no block.

| Value | Meaning | The crawler should |
|-------|---------|---------------------|
| `source_not_a_feed` with `retire_pending: true` | The node counted the report. No retire occurred | Send the report again at each fetch |
| `source_not_a_feed` with no `retire_pending` | A second counted answer, 24 hours or more after the first. The record is retired | Stop crawling this URL |
| `source_not_a_feed_ignored` | The URL is not the stored source URL of a held record | Nothing to do |

**Feed retirement reasons:**

| `FeedRetired` reason | Meaning |
|---|---|
| `podcast_block` | The source body blocks this index |
| `source_gone` | The source URL returned two accepted gone reports a minimum of 24 hours apart |
| `source_not_a_feed` | Two counted answers from the source URL came a minimum of 24 hours apart, and the last answer was a body that does not parse |
| `source_refused` | Two counted refusals of the held source body came a minimum of 24 hours apart |
| `admin retired via API` | An operator retired the feed without a block |

**Submission reasons for source URLs (ADR 0051 section 2 and ADR 0106):**

The node checks each submission against the source URL of its record. Only
content from that URL can change the record.

| Value | Meaning | The crawler should |
|-------|---------|---------------------|
| `source_conflict` | The body came from a URL that is not the source URL of the held GUID | Fetch the source URL |
| `record_conflict` | The GUID belongs to a different record at this URL | Stop retrying. An operator must select the next step |
| `retired_source_conflict` | The GUID has an active hold for its last source URL (ADR 0079 section 2) | Fetch the held source URL |

`record_conflict` writes no row. `source_conflict` records the submitted URL
as an observation (ADR 0049 section 1) and writes a copy row (ADR 0058). These
writes do not change the record.

**A source URL can change its declared GUID (ADR 0106):**

A submission from the record's source URL changes a free new GUID in place.
The record keeps its row, source URL, tracks and payment routes. The node
applies the change in the ingest transaction and signs `FeedGuidChanged`
before the events for the body.

The response carries `accepted: true` and this warning:

```text
GUID changed from <old GUID> to <new GUID> (ADR 0106)
```

A new GUID held by another record gives `record_conflict`. A GUID change
applies only to the record whose source URL is `source_url`. If a different
record holds `canonical_url`, the answer is `record_conflict`. An active
retired source hold on the new GUID gives `retired_source_conflict`, unless
the hold names the source URL. A GUID block keeps its existing answer. A body
that blocks this index retires the record under its stored GUID. A body that
fails another verifier does not change the GUID.

A permanent redirect (`301` or `308`) from the source URL to a URL that
declares a free new GUID changes the GUID and moves the record to the new URL
in one transaction (ADR 0106 section 6). A declared `itunes:new-feed-url` or
self link with a new GUID at the new URL gives a new record (ADR 0106 section
7).

The old GUID gives `404` with `superseded_by` at the feed route and the track
route. The field gives the new feed GUID. `GET /v1/guid-changes` stays empty,
and `pending_guid_change` stays null for compatibility.

**A source URL can move a record (ADR 0052 sections 1 and 2):**

Three triggers move a record. Each move answers with `accepted: true` and
`source_url: null`, and each move names its trigger in `warnings`:
`moved from <old URL> to <new URL> (ADR 0052 <trigger>)`.

| Trigger | Sign the node needs |
|---|---|
| `self link` | A source ingest stored the first `self_feed` link of its body as the record's declared self URL. The next submission arrives at that URL |
| `new-feed-url` | A source ingest stored the body's `itunes:new-feed-url` value. The next submission arrives at that URL |
| `permanent redirect` | A submission arrives from the stored source URL, with one or more `redirects` hops, and each hop is `301` or `308`. `canonical_url` is not the stored source URL |

A source ingest stores the declared self URL and the declared
`new_feed_url`. An update submission, a new-feed submission and a move write
these two values. A move writes them from the body at the new URL, with the
`podcast:locked` fact. A mirror submission that does not move the record writes
none of them (ADR 0083 section 3).

The stored `feed_url` becomes the new URL, and the node applies the body as
an update, in the same transaction as the move. ADR 0056 removed the proof
flow, so a move no longer revokes a token. A submission at the URL before
the move then reads as a mirror, and gets `source_conflict`.

A self link or a `new_feed_url` value in a mirror body does not start a
move. Only a value a source ingest stored counts.

**A return needs a tag at each end (ADR 0083 sections 2, 5 and 6):**

ADR 0083 owns the rule. A left URL is a URL that the record left by a move or
by an operator relocation. A move to a URL that is not a left URL goes on. A
move to a left URL is a return. The node makes a return only when each of
these is true:

1. The trigger is `new-feed-url` of the current source. A self link cannot
   start a return.
2. The body at the left URL has a tag that names that left URL.
3. The tag of the current source is not the arrival tag. The arrival tag is
   the tag of the body that moved the record to its source URL. A real change
   of the tag at the source clears it.
4. No wait is active.

The first return has no wait. Each later return waits from the last return.
With the defaults of ADR 0097, the waits are 1 minute, 2 minutes, and then twice
as long, to a limit of 1 hour. After 1 day with no return, the count starts
again. Server variables can change these values (ADR 0096). A move to a URL that
is not a left URL never waits. `return_wait_until` of `GET /v1/feeds/{guid}`
gives the end of an active wait.

After a refusal, the record stays at its source URL. The answer is
`source_conflict`, and the node writes the usual copy row. The response carries
this warning:

```text
move to <URL> refused: the record left that URL (ADR 0083)
```

The refusal warning appears only with a new body hash. A mirror body with an
unchanged hash can still get `no_change`. A `permanent redirect` to a left URL
is a return that uses only the wait. During a wait, the node applies the body
as an update, keeps the source URL and gives the same warning. A `permanent
redirect` to a URL that is not a left URL moves with no wait.

A chain of URLs moves one hop in each pass. The source URL of the next pass is
the last URL of the previous pass. An accepted move keeps its warning
`moved from <old URL> to <new URL> (ADR 0052 <trigger>)`.

A redirect hop with status `302` or `307` does not start a move. The node
applies the body and keeps the source URL.

When the move target is the stored source URL of a different record, the
node answers `record_conflict`. It writes nothing.

**An older copy does not replace a newer copy (ADR 0053 section 3):**

The node examines `last_build_date` only for an update submission. It does
not apply this rule to a new feed, a mirror, or a self-link move, or a
new-feed-url move. A permanent-redirect move is an update submission, so
this rule applies to it too.

| Value | Meaning | The crawler should |
|-------|---------|---------------------|
| `stale_submission` | The submission and the stored record have a `last_build_date`. The submitted value is earlier than the stored value | Not retry. Fetch and send the current body |

`force_reingest` does not skip this rule. An equal `last_build_date` passes.
The node writes no row when it answers `stale_submission`.

**A non-web URL field warns (ADR 0054 section 4):**

The node checks each URL field of `feed_data` and of each track. These
fields are the feed image, the track image, the track enclosure, each
link, and each `podcast:remoteItem` URL. They are also each
`podcast:person` `href` and `img`, and each `podcast:transcript` URL. A
value with a scheme other than `http` or `https` adds a warning. Ten bad
values in the same field name give one warning, not ten:

```text
non-web URL in <field>
```

The submission applies as before. The raw value stays in the database. Only
a read route hides the value from a client (section 4 above).

---

## 3. Sync Protocol

### GET /sync/events

Paginated event log for community nodes to poll.

- **Authentication:** `X-Sync-Token`
- **Available on:** Primary and community

**Query parameters:**

| Parameter | Type | Default | Description |
|-----------|------|---------|-------------|
| `after_seq` | i64 | 0 | Return events with `seq > after_seq` |
| `limit` | i64 | 500 | Max events to return (capped at 1000) |

**Response (`200 OK`):**

```json
{
  "events": [
    {
      "event_id": "uuid",
      "event_type": "feed_upserted",
      "payload": { "type": "feed_upserted", "data": { "..." } },
      "subject_guid": "feed-guid",
      "signed_by": "hex-pubkey",
      "signature": "hex-ed25519-signature",
      "seq": 42,
      "created_at": 1710288000,
      "warnings": [],
      "payload_json": "{...}"
    }
  ],
  "has_more": false,
  "next_seq": 42
}
```

| Field | Type | Description |
|-------|------|-------------|
| `events` | Event[] | Events after the cursor, ordered by `seq` |
| `has_more` | bool | `true` when the page holds `limit` events. The next page can be empty |
| `next_seq` | i64 | `seq` of the last returned event, or `after_seq` when the page is empty. Use it as the next `after_seq` |

| Code | Meaning |
|------|---------|
| 200  | Events returned successfully |
| 403  | Invalid or missing `X-Sync-Token`, or `SYNC_TOKEN` is not configured |

---

### POST /sync/register

Community nodes announce their push URL with the primary. The primary stores the peer and begins pushing new events to it.

- **Authentication:** `X-Sync-Token`
- **Available on:** Primary only
- **Validation:**
  - `node_url` must end with `/sync/push`
  - the primary fetches same-origin `GET /node/info` without following redirects and requires its `node_pubkey` to match the signed payload
  - `signed_at` must fall within the primary's allowed clock-skew window

**Request body:**

```json
{
  "node_pubkey": "hex-ed25519-pubkey",
  "node_url": "https://community-node:8008/sync/push",
  "signed_at": 1773849600,
  "signature": "hex-ed25519-signature"
}
```

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `node_pubkey` | string | Yes | Ed25519 public key identifying the community node |
| `node_url` | string | Yes | Push endpoint URL the primary will POST `/sync/push` events to. Must end with `/sync/push` |
| `signed_at` | i64 | Yes | Unix timestamp included in the signed registration payload. Must be fresh enough to fall within the primary's allowed skew window |
| `signature` | string | Yes | Ed25519 signature over `{node_pubkey,node_url,signed_at}` using the community node's signing key |

**Response (`200 OK`):**

```json
{
  "ok": true
}
```

| Code | Meaning |
|------|---------|
| 200  | Registered successfully |
| 400  | Missing `signed_at` / `signature` pair, or `signed_at` outside the allowed skew window |
| 403  | Invalid or missing `X-Sync-Token`, or `SYNC_TOKEN` is not configured on the primary |
| 403  | Invalid registration signature |
| 422  | `node_url` rejected by SSRF validation, does not end with `/sync/push`, or fails same-origin `GET /node/info` ownership verification |

---

### POST /sync/push

Receives pushed events from the primary. Community nodes expose this endpoint; the primary calls it during fan-out.

- **Authentication:** None (events are verified by ed25519 signature against the known primary pubkey)
- **Available on:** Community only
- **Max body size:** 2 MiB
- **Max events per request:** 1,000

**Request body:**

```json
{
  "prev_seq": 42,
  "events": [ { "...Event..." } ]
}
```

`prev_seq` is optional. If it has a value above the current cursor, the community node returns `409`.
The community node applies a smaller or equal value. If this field is missing, the node applies the events as before.

**Response (`200 OK`):**

```json
{
  "applied": 5,
  "rejected": 0,
  "duplicate": 2
}
```

| Code | Meaning |
|------|---------|
| 200  | Batch processed |
| 400  | Batch exceeds 1,000 events |
| 409  | `prev_seq` is greater than the community node cursor. Poll sync fills the missing events. |

---

### GET /sync/peers

Returns all known active peer nodes. Acts as a built-in tracker -- a new node only needs the primary URL to discover the entire network.

- **Authentication:** `X-Sync-Token`
- **Available on:** Primary and community

**Response (`200 OK`):**

```json
{
  "nodes": [
    {
      "node_pubkey": "hex-ed25519-pubkey",
      "node_url": "http://community:8008/sync/push",
      "last_push_at": 1710288000
    }
  ]
}
```

| Code | Meaning |
|------|---------|
| 200  | Peer list returned successfully |
| 403  | Invalid or missing `X-Sync-Token`, or `SYNC_TOKEN` is not configured |

---

### POST /sync/reconcile

Set-diff catch-up for nodes rejoining after downtime. The community node sends the event IDs it already holds; the primary returns only what it is missing and flags any events unknown to the primary.

- **Authentication:** Same as `POST /sync/register` (`X-Sync-Token` required)
- **Available on:** Primary only
- **Max `have` entries:** 10,000

**Request body:**

```json
{
  "node_pubkey": "hex-ed25519-pubkey",
  "have": [
    { "event_id": "uuid-1", "seq": 10 },
    { "event_id": "uuid-2", "seq": 11 }
  ],
  "since_seq": 0
}
```

**Response (`200 OK`):**

```json
{
  "send_to_node": [ { "...Event..." } ],
  "unknown_to_us": [ { "event_id": "uuid-x", "seq": 99 } ],
  "has_more": false,
  "next_seq": 99
}
```

| Field | Type | Description |
|-------|------|-------------|
| `send_to_node` | Event[] | Events the requesting node is missing |
| `unknown_to_us` | EventRef[] | The entries of `have` that are not in the event references that the primary read: at most 50,000 after `since_seq` |
| `has_more` | bool | `true` when more than 50,000 event references are after `since_seq`, or when the primary read 10,000 events. Continue the reconcile pagination |
| `next_seq` | i64 | The highest `seq` of the event references that the primary read, or `since_seq` when it read none. Use it as the next `since_seq` when `has_more` is `true` |

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | `have` array exceeds 10,000 entries |
| 403  | Invalid or missing `X-Sync-Token`, or `SYNC_TOKEN` is not configured |

---

## 4. Query Envelope

All query endpoints are read-only and available on both primary and community nodes. Responses use a common envelope:

```json
{
  "data": "...",
  "pagination": {
    "cursor": "base64url-encoded-cursor-or-null",
    "has_more": false
  },
  "meta": {
    "api_version": "v1",
    "node_pubkey": "hex-pubkey"
  }
}
```

A query response does not carry a `javascript:`, `data:`, or other non-web
URL. The node checks each URL field it read from RSS. A value with a scheme
other than `http` or `https` becomes `null`.
[ADR 0054](adr/archive/0054-a-fetch-reaches-only-public-feed-hosts.md) section 4
owns this rule. The raw value stays in the database.

This rule has one difference for a `source_links` row of the type `website`
or `web_page`. A stored value with no scheme that names a host name reads
as `https://` and the value. The row then gives `url_scheme_added` as
`true`. ADR 0054 section 4a owns this rule.
A `funding` row follows section 4 only. [ADR 0082](adr/0082-a-funding-link-is-a-source-link.md)
section 4 owns this rule.

A `source_links` row gives `label`. For a `podcast:funding` tag, `label` holds
the node value of the tag. For each other link type, `label` is `null`. The
row has the `link_type` `funding` and the `source` `podcast_funding`. The
`extraction_path` is `feed.podcast:funding` for a feed, and
`entity.podcast:funding` for a track or a live item. ADR 0082 section 1 owns the link type.
ADR 0082 section 2 owns the label and the source.

### Common query parameters

| Parameter | Type | Default | Description |
|-----------|------|---------|-------------|
| `cursor` | string | none | Opaque base64url-encoded pagination cursor |
| `limit` | i64 | 50 | Results per page (clamped to 1--200) |
| `include` | string | none | Comma-separated list of nested data to include |

A route ignores an include name it does not know. It gives no error. It also
ignores a `limit` above the stated maximum, and returns the maximum instead.

The `/podcast/v1` routes return only shown episodes. A hidden episode gives
status 404 on a direct track read. Feed episode counts and search pages use
shown episodes only. ADR 0114 section 4 owns this rule.

---

### Explicit content

The `explicit` field shows the result of the rules in ADR 0135.
A feed is explicit when its stored flag is `true`.
A track is explicit when its stored flag or its feed's flag is `true`.
A live item gives the flag of its feed.
`FeedResponse` and `TrackResponse` also give the row's stored flag in
`declared_explicit`.
Track summaries and track list rows give `explicit`.

Search rows always give `explicit`. The value is null when the record is gone.
Feed remote-item rows give `remote_explicit` for the named track.
If the entry has no item GUID, the field gives the flag of the named feed.
Publisher link rows give `remote_explicit` for the named feed.
These remote flags are null when the named record is unavailable in the path group.
`confirmed_publisher` and `unconfirmed_publisher` of a playlist row give
`explicit` for the publisher feed, with the same null rule.
A `publisher` row of `GET /v1/artist-names` gives `explicit` for its feed.
A `name` row gives null, because it names no feed.

`not_explicit=true` removes explicit rows before pagination and counts.
The node applies the filter when you include it in the query.
An incorrect value or a second occurrence gives `invalid_filter`.
The limit of 10 exclusions does not include this field.
A search with only this field gives `missing_positive_term`.

## 5. Queries -- Feeds

### GET /v1/feeds/{guid}

Returns a single feed by its `podcast:guid`.

- **Authentication:** None
- **Include options:** `tracks`, `payment_routes`, `value_blocks`, `source_links`, `source_ids`, `source_contributors`, `source_platforms`, `source_release_claims`, `remote_items`, `podroll`, `publisher`, `credit_links`, `podcast_plays`

The `podcast_plays` include adds `podcast_play_count` and `podcast_count` to each track row from `include=tracks,podcast_plays`. The node gives these fields only when the music path holds `podcast` (ADR 0115 section 3).

**Publisher feeds and groups.** A publisher feed has no group of its own. The
group of an item of a publisher feed is the group of its target feed. The node
finds the target feed with the resolver `resolve_listed_feed`. The resolver
tries the GUID, then an observed URL, then the stored feed URL. The `medium`
attribute of the item does not give the group.

An item with no held target is in no group, and no path gives it. A publisher
feed is in a path when one of its items is in the group of that path. The node
computes this when it answers. A new target feed changes the answer with no
other write. ADR 0110 sections 5.4 and 7.4 to 7.11 own the rule. Each answer
about a publisher feed follows it:

- `GET /v1/feeds/{guid}` gives status 404 for a publisher feed that is in no
  path. The node holds the feed, and `GET /node/publisher-feeds` lists it.
- The `publisher`, `remote_items` and `podroll` includes of a publisher feed
  give only the items of the group of the path. An item with no held target is
  not in them. The node stores the item. It appears when the node indexes the
  target feed.
- A `podroll` entry of each feed follows the same rule. The read gives it only
  when its target feed is held and is in the group of the path.
- The counts of a publisher feed count only the items of the group of the
  path. These are the different, confirmed and unconfirmed release artists,
  `co_credited_feeds`, and the link facts of the list routes.
- A publisher feed that is in no path is not in `GET /v1/feeds/recent`,
  `GET /v1/feeds/by-name` or the `publisher` type of `GET /v1/search` on that
  path.
- The `music_to_publisher` row of a music feed keeps the GUID and the URL of
  its publisher feed. It does so also when that feed is in no path (ADR 0110
  section 7.11). The summary fields of the row, such as `remote_feed_title`,
  are null then.
- A `music_to_publisher` row is confirmed when an item of the publisher feed
  resolves to the music feed. The check does not read the `medium` attribute
  (ADR 0110 section 7.10).

**Response (`200 OK`):**

```json
{
  "data": {
    "feed_guid": "uuid",
    "feed_url": "https://...",
    "title": "Feed Title",
    "raw_medium": "music",
    "release_artist": "Artist Name",
    "release_artist_source": "itunes_author",
    "release_artist_sort": null,
    "release_date": 1710288000,
    "last_build_date": 1766049431,
    "release_kind": "unknown",
    "description": "...",
    "image_url": "https://...",
    "publisher_text": "Wavlake",
    "publisher_feed_title": "Publisher Feed Title",
    "publisher_feed_guid": "publisher-feed-guid",
    "language": "en",
    "explicit": false,
    "declared_explicit": false,
    "episode_count": 1,
    "newest_item_at": 1710288000,
    "oldest_item_at": 1710288000,
    "copy_count": 0,
    "created_at": 1710288000,
    "updated_at": 1710288000,
    "pending_guid_change": null,
    "return_wait_until": null,
    "tracks": [
      {
        "track_guid": "uuid", "title": "Track", "pub_date": 1710288000,
        "explicit": false,
        "duration_secs": 240,
        "image_url": "https://example.com/cover.jpg",
        "track_image_url": null,
        "feed_image_url": "https://example.com/cover.jpg",
        "track_number": null,
        "publisher_text": null
      }
    ],
    "payment_routes": [
      {
        "recipient_name": "Artist",
        "route_type": "node",
        "address": "02abc...",
        "custom_key": "7629169",
        "custom_value": "...",
        "split": 100,
        "fee": false
      }
    ],
    "value_blocks": [
      {
        "block_index": 0,
        "value_type": "lightning",
        "value_method": "keysend",
        "recipients": [
          {
            "recipient_name": "Artist",
            "route_type": "node",
            "address": "02abc...",
            "custom_key": "7629169",
            "custom_value": "...",
            "split": 100,
            "fee": false
          }
        ]
      },
      {
        "block_index": 1,
        "value_type": "usdc",
        "value_method": "eip3009",
        "recipients": [
          {
            "recipient_name": "Artist",
            "route_type": "address",
            "address": "eip155:8453:0x1111...",
            "custom_key": null,
            "custom_value": null,
            "split": 100,
            "fee": false
          }
        ]
      }
    ],
    "source_links": [
      {
        "entity_type": "feed",
        "entity_id": "uuid",
        "position": 0,
        "link_type": "website",
        "url": "https://artist.example.com",
        "url_scheme_added": false,
        "label": null,
        "source": "rss_link",
        "extraction_path": "feed.link",
        "observed_at": 1710288000
      },
      {
        "entity_type": "feed",
        "entity_id": "uuid",
        "position": 1,
        "link_type": "funding",
        "url": "https://artist.example.com/donate",
        "url_scheme_added": false,
        "label": "Support the artist",
        "source": "podcast_funding",
        "extraction_path": "feed.podcast:funding",
        "observed_at": 1710288000
      }
    ],
    "source_ids": [
      {
        "entity_type": "feed",
        "entity_id": "uuid",
        "position": 0,
        "scheme": "nostr_npub",
        "value": "npub1...",
        "source": "podcast_txt",
        "extraction_path": "feed.podcast:txt[@purpose='npub']",
        "observed_at": 1710288000
      }
    ],
    "source_contributors": [],
    "source_platforms": [
      {
        "platform_key": "wavlake",
        "url": "https://wavlake.com/feed/...",
        "owner_name": "Wavlake",
        "source": "feed_url",
        "extraction_path": "request.canonical_url",
        "observed_at": 1710288000
      }
    ],
    "source_release_claims": [
      {
        "entity_type": "feed",
        "entity_id": "uuid",
        "position": 0,
        "claim_type": "release_date",
        "claim_value": "1710288000",
        "source": "rss_pub_date",
        "extraction_path": "feed.pubDate",
        "observed_at": 1710288000
      }
    ],
    "remote_items": [
      {
        "position": 0,
        "medium": "publisher",
        "remote_feed_guid": "publisher-feed-guid",
        "remote_feed_url": "https://example.com/publisher.xml",
        "rel": null,
        "source": "podcast_remote_item",
        "remote_feed_title": "Label Name",
        "remote_feed_image_url": "https://example.com/label.jpg",
        "remote_release_artist": "Label Name",
        "remote_release_artist_source": "itunes_author",
        "remote_episode_count": 12,
        "remote_explicit": false
      }
    ],
    "publisher": [
      {
        "direction": "music_to_publisher",
        "remote_feed_guid": "publisher-feed-guid",
        "remote_feed_url": "https://example.com/publisher.xml",
        "remote_feed_medium": "publisher",
        "publisher_feed_guid": "publisher-feed-guid",
        "publisher_feed_url": "https://example.com/publisher.xml",
        "music_feed_guid": "uuid",
        "music_feed_url": "https://...",
        "music_names_publisher": true,
        "publisher_lists_music": true,
        "publisher_link_resolution": "guid",
        "publisher_link_observed_at": null,
        "reciprocal_declared": true,
        "reciprocal_medium": "music",
        "two_way_validated": true,
        "publisher_rel": "label",
        "music_rel": null,
        "role": "label",
        "role_source": "publisher_rel",
        "role_agreement": "one_side",
        "remote_feed_title": "Label Name",
        "remote_feed_image_url": "https://example.com/label.jpg",
        "remote_release_artist": "Label Name",
        "remote_release_artist_source": "itunes_author",
        "remote_episode_count": 12,
        "remote_explicit": false,
        "album_names_as": "publisher",
        "album_names_rank": 1,
        "newest_item_at": null,
        "remote_release_date": null
      }
    ],
    "live_items": [
      {
        "live_item_guid": "live-item-guid",
        "explicit": false,
        "title": "Tonight's Listening Party",
        "status": "pending",
        "content_link": "https://example.com/live",
        "scheduled_start": 1710291600,
        "scheduled_end": 1710298800,
        "live_value_uri": "https://relay.example.com/events/abc",
        "live_value_protocol": "socket.io",
        "live_values": [
          {"uri": "https://relay.example.com/events/abc", "protocol": "socket.io"},
          {"uri": "https://relay.example.com/musicindex/abc", "protocol": "musicindex"}
        ],
        "confirming_relay": true,
        "in_now_view": true,
        "in_upcoming_view": false,
        "link": "https://example.com/listening-party",
        "link_scheme_added": false,
        "enclosure_url": "https://stream.example.com/live.mp3",
        "enclosure_type": "audio/mpeg",
        "alternate_enclosures": [
          {
            "position": 1,
            "url": "https://stream.example.com/live.m3u8",
            "mime_type": "application/x-mpegURL",
            "bytes": null,
            "rel": null,
            "title": "HLS",
            "is_default": false,
            "bitrate": null,
            "height": null,
            "lang": null,
            "codecs": null,
            "sources": [],
            "extraction_path": "live_item.podcast:alternateEnclosure[0]"
          }
        ]
      }
    ]
  },
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "..." }
}
```

| Code | Meaning |
|------|---------|
| 200  | Success |
| 404  | Feed not found. Carries `superseded_by`, the GUID that replaced this one, when a GUID change changed it in place (ADR 0106 section 3) |

`raw_medium` is the verbatim channel-level `podcast:medium` value from RSS.
`remote_items` is the stored source-truth snapshot of feed-level
`podcast:remoteItem` declarations.
`podroll` gives the channel entries of `podcast:podroll` when requested
(ADR 0107). A podroll entry is not in `remote_items`.
An entry gives `position`, `medium`, `remote_feed_guid`, and
`remote_feed_url`. It also gives the named feed title, image URL, and release
artist when the node holds that feed. When the node does not hold that feed,
those summary fields are null.

`last_build_date` is the channel `lastBuildDate`: the time the feed file was
generated. It is not a release date, and a generator can rewrite it on every
fetch. ADR 0043 owns that boundary. `release_date` comes from the channel
`pubDate`, and from the oldest item when the channel publishes none.

`publisher_rel` and `music_rel` hold the raw `rel` value from the feed. A
value with a comma is a comma list, and a value with no comma is a list
separated by white space. `role` reads each side as
a set of roles and compares the two sets. The value of `role` is the set,
sorted and joined by `", "`. `role_source` is `"conflict"` when the two
sets differ, and `role` is then null. When neither side states a role, `role`
is null and `role_source` is `"default"`. ADR 0049 §6.

`role_agreement` tells whether the two sides agree on the role (ADR 0049
§6a):

| Value | Meaning |
|---|---|
| `"both"` | Both sides state a role, and the two role sets are equal |
| `"one_side"` | Only one side states a role |
| `"conflict"` | Both sides state a role, and the two role sets differ |
| `null` | No side states a role |

A row with `"conflict"` is not a confirmed link. It stays in the `publisher`
view with `two_way_validated` and each raw value, but no count uses it:
`confirmed_release_artists`, `unconfirmed_release_artists`,
`co_credited_feeds`, and the link facts of `GET /v1/feeds/recent`. Its artist
is in no artist list of the link (ADR 0061 §1).

`album_names_as` tells how the album names the publisher feed of the row
(ADR 0069 §1a and §3):

| Value | Meaning |
|---|---|
| `"publisher"` | The album names it inside `<podcast:publisher>`, or as the first bare channel `remoteItem` with `medium="publisher"` when it has no `<podcast:publisher>` |
| `null` | The album does not name it. The row is a listing by the publisher feed only |

Only an album item that `album_names_as` calls `"publisher"` is a publisher
link. Each other bare channel `remoteItem` with `medium="publisher"` stays in
`remote_items`, but it gives no `publisher` row. It also does not give
`publisher_feed_title` or `distinct_release_artists`.

`album_names_rank` gives the rank of the album's link to this publisher feed.
The node counts the `<podcast:publisher>` items of the album, in the
sequence of `position`. The first item gives rank 1, the second item gives
rank 2, and so on. The rank counts an item also when the node does not hold
its feed.

A row of an album read and a row of a publisher read give the same rank for
the same link. The rank is null when `album_names_as` is null. ADR 0069 §3a,
added 2026-10-18.

Each `remote_items` entry and each `publisher` entry gives five values of the
feed that it names. ADR 0059 owns them. A track read gives them too.

`live_items` lists each stored live-item row of the feed. It lists a
`pending` row, a `live` row and an `ended` row alike, sorted by
`live_item_guid`. `GET /v1/feeds/{guid}` always gives the key, also when the
list is empty. `GET /v1/feeds/recent` gives no `live_items` key. ADR 0064
section 6 scopes the field to this single-feed read.

`content_link` is the `href` of the first `<podcast:contentLink>` child
element of the live item. It is a page for a person, for example a web player
or a chat room. It is null when the live item has no content link. The
enclosure of a live item is its stream, and it is not given in `content_link`.
ADR 0093 owns this field.

`enclosure_url` and `enclosure_type` give the RSS `<enclosure>` of the live
item: its stream. `alternate_enclosures` gives each
`podcast:alternateEnclosure` of the live item, in feed order. An entry has
the same fields as an alternate enclosure of a track ingest. `enclosure_url`
is null when the live item has no enclosure, or when the URL is not an
`http` or `https` URL. The read leaves out an alternate enclosure with such
a URL. `alternate_enclosures` is empty when the live item gives none. ADR
0120 owns these fields.

Each live item alternate also gives `is_default`, `bitrate`, `height`,
`lang`, `codecs` and `sources` (ADR 0132 section 3).
`bitrate` is bits each second, and `height` is pixels.
`sources` gives objects with `uri` and nullable `content_type`, in stored sequence.
Only URIs that pass the web URL rule are in this list.
The node keeps sources with other schemes in its stored rows.
Missing values give `is_default` `false`, null attributes and an empty `sources` list.

`live_values` gives at most 8 values in feed sequence (ADR 0125).
The client selects the protocol. Each `uri` uses the read rule of
`live_value_uri`. The read removes an entry when the rule removes its `uri`.

`confirming_relay` is `true` when a stored value names an `https` URL on a
host of `CONFIRMING_RELAY_HOSTS` (ADR 0125 section 6).
A `live_value_uri` with no scheme is a bare identifier, and the read gives
it with no change. A `live_value_uri` with a scheme goes through the same web URL rule as `content_link`. ADR 0064
section 6 owns this field.

`in_now_view` is `true` when the `now` view of `GET /v1/live-items` gives
this row at the time of the read. `in_upcoming_view` is `true` when the
`upcoming` view gives it. `status` stays the value the feed gives. ADR 0064
section 6 owns these fields.

`link` is the RSS `<link>` of the live item. An Atom link does not give the
value. The web URL rules of ADR 0054 sections 4 and 4a apply to `link`. A
stored value with no scheme that names a host name reads as `https://` and
the value. The row then gives `link_scheme_added` as `true`.

`link` is null when the live item gives no `<link>`. `link_scheme_added` is
then `false`. ADR 0064 section 6 owns these fields.

| Field | Value |
|---|---|
| `remote_feed_title` | The `title` of the named feed |
| `remote_feed_image_url` | The channel image of the named feed. Null when it is not a web URL (ADR 0054 §4) |
| `remote_release_artist` | The `release_artist` of the named feed |
| `remote_release_artist_source` | The source of that `release_artist` |
| `remote_episode_count` | The `episode_count` of the named feed. Added 2026-10-18 |
| `newest_item_at` | The `newest_item_at` of the named feed, in Unix seconds. Only on a `publisher` entry. On a `publisher_to_music` row it is the date of the newest track of the release. On a `music_to_publisher` row it is the date of the publisher feed, which is null for most such feeds (ADR 0126 item 49) |
| `remote_release_date` | The `release_date` of the named feed, in Unix seconds: the channel `pubDate`, or the oldest item date when the channel gives no `pubDate`. Only on a `publisher` entry. Use it for the year of a release (ADR 0126 item 49) |

The named feed of a `publisher` entry is the album on a `publisher_to_music`
row, and the publisher on a `music_to_publisher` row. The node resolves the
named feed at each read: by GUID, then by URL (ADR 0049 §3). When the node
holds no feed for the entry, each of these values is null. Each key is
always in the entry.

Each response that carries a track reports artwork with three fields. ADR 0042
owns them.

| Field | Owner |
|---|---|
| `track_image_url` | the track alone. Null when the track asserts none |
| `feed_image_url` | the feed alone |
| `image_url` | resolved display artwork: the track's when it has one, the feed's when it does not |

`image_url` means the same thing on every route that returns a track. Use the
two owned fields to tell album artwork from track artwork, because matching
URLs do not show the difference.

Artist and contributor identity in v1 is source evidence, not a canonical
profile graph. `release_artist`, `track_artist`, and artwork fields are stored
display metadata on feeds and tracks. `source_ids` exposes entity-level IDs
such as `podcast:txt purpose="npub"` with `scheme = "nostr_npub"`.
`source_contributors` exposes `podcast:person` evidence including `href`,
`img`, and row-scoped `npub` attributes. These rows are not promoted into
`artists` table profile fields. For the full storage boundary, see
[artist-source-evidence.md](schema/artist-source-evidence.md).

ADR 0130 adds person feeds and credit links. A person feed has medium
`person`, no stored items and no medium group. A held work or a channel
credit of a publisher must name it. If no held feed names it, ingest gives
`[person] person_not_named`. Person feeds use the publisher body limit and
verifier chain. A value block is optional.

`persons` entries in an ingest accept `feed_guid` and `feed_url`.
`remote_items` entries of a feed also accept `role` and `group_name`.

In each `source_*` row, `observed_at` is the time of the last change of that
layer for the feed (ADR 0116). It is not the time of the last crawl.

Each `source_contributors` row also gives these fields:

| Field | Value |
|---|---|
| `target_feed_guid`, `target_feed_url` | The credit target from the source |
| `target_resolution` | `guid`, `feed_url` or `unresolved` |
| `resolved_feed_guid`, `target_medium` | The resolved feed and its medium |
| `role_agreement` | `agree`, `no_role` or `conflict` when the two halves match |
| `half_b_scope` | `feed` for no `itemGuid`, or `item` for an item match |
| `link_state` | `confirmed`, `role_from_release`, `claim` or `name` |

A credit with no target gives `name` and null for each other new field.
The resolver tries the GUID before the URL. A listing with no `itemGuid`
matches the channel and each item. A listing with `itemGuid` matches only
that item. Item credits replace channel credits when the item has credits.

The node normalizes roles with the existing role normalization.
Equal roles give `confirmed`. A missing listing role or a different role
gives `role_from_release`. One half gives `claim`.

When more than one listing matches, `agree` comes before `no_role`, then `conflict`.
Equal agreements
select an item listing before a feed listing. Equal scopes select the lowest
source position.

`include=credit_links` on a feed read gives the links of a work, person or
publisher. Each row gives `work_feed_guid`, `entity_feed_guid`, `item_guid`,
`half_a`, `half_b`, `rel` and the computed fields above.
`half_a` is a contributor row. `half_b` is a remote item row with its
raw `role` and `group_name`. A listing with no matching credit gives `claim`.
A relation between entities gives its `rel` on the two feed reads.

`include=payment_routes` gives the value block of the person feed.
The routes of a credited work do not use that block.

`GET /v1/search?type=person` finds person feeds by title.
It also accepts `npub` and `website`, with or without `q`.
`npub` matches a stored `nostr_npub` value. Each character must be equal.

`website` matches a stored website link, ignoring `http` or `https` and one trailing `/`.

Each person row gives `npubs` and `websites` with their stored values.
The website array omits a value with a scheme other than `http` or `https`.
The raw values stay in the database.

With `include=link_facts`, it gives `two_way_link_count` for the two halves
and `one_way_link_count` for a listing with no credit.
Each count uses the listings of that person feed. The capabilities include `person_feeds`.

For `musicL` container feeds, `raw_medium` is still stored and `remote_items`
remain visible, but local tracks are intentionally not materialized into the
`tracks` table.

A `remote_items` entry of a feed read also gives three values of the item that
it names. ADR 0060 owns them. A track playlist gives them.

| Field | Value |
|---|---|
| `remote_item_guid` | The `itemGuid` of the element. Null when it gives none |
| `remote_item_title` | The `title` of the element. Null when it gives none |
| `remote_track_guid` | The `track_guid` of the indexed track in the named feed with this `itemGuid`. Null when the index holds no such track |

The node finds the track at each read, in the feed that the entry resolves to
(ADR 0049 §3). Each key is always in the entry. The value block of a `musicL`
feed is kept as source data. `include=payment_routes` and
`include=value_blocks` on a `musicL` feed each give an empty list.

An entry with a `remote_track_guid` also gives three values of that track. ADR
0059 §5 owns them. They come from the same lookup, so they add no query.

| Field | Value |
|---|---|
| `remote_track_title` | The stored `title` of the track |
| `remote_track_duration_secs` | The stored duration of the track in seconds. Null when the track gives none |
| `remote_track_image_url` | The stored image of the item, not a resolved image. Null when the item gives none, or when the value is not a web URL (ADR 0054 §4) |

Each of the three is null when `remote_track_guid` is null. When
`remote_track_image_url` is null, a client can show `remote_feed_image_url`,
the image of the feed that holds the track.

`publisher` is a derived read-only view over those declarations. It reports
direction and reciprocal validation exactly from RSS and does not add any
canonical artist-confirmation layer in v1.

A publisher feed read also has two derived fields:

```json
{
  "data": {
    "feed_guid": "publisher-feed-guid",
    "title": "Publisher Feed",
    "raw_medium": "publisher",
    "distinct_release_artist_count": 2,
    "distinct_release_artists": ["Jimmy V", "Sir Libre"]
  }
}
```

`distinct_release_artist_count` and `distinct_release_artists` are derived.
They count only an album with a `release_artist` from `itunes:author`.
A "feat." credit can count as a different artist. A music feed read does not
have these two fields. ADR 0049 §7.

A publisher feed read also has four more derived fields:

```json
{
  "data": {
    "feed_guid": "publisher-feed-guid",
    "title": "Publisher Feed",
    "raw_medium": "publisher",
    "confirmed_release_artist_count": 1,
    "confirmed_release_artists": ["Jimmy V"],
    "unconfirmed_release_artist_count": 1,
    "unconfirmed_release_artists": ["Sir Libre"]
  }
}
```

`distinct_release_artist_count` and `distinct_release_artists` count the
albums that **name** this feed as their publisher. The count is the same when
this feed lists the album and when it does not.

`confirmed_release_artist_count` and `confirmed_release_artists` count only
the albums that this feed **lists**, and that also name it: a confirmed link.
A confirmed link is two-way, and its `role_agreement` is not `"conflict"`.
`unconfirmed_release_artist_count` and `unconfirmed_release_artists` give the
same count for a listed album that does not name this feed: a one-way link
from the publisher's side. A listed album with `role_agreement` `"conflict"`
names this feed, so it is in none of the four fields.

A listed album that does not resolve to an indexed feed is in no list. An
album that has `release_artist_source` set to `placeholder` gives no value to
the two lists. A music feed read does not have these four fields. ADR 0061
§1.

With `include=publisher`, a publisher feed read also gives
`co_credited_feeds` (ADR 0069 §4): each other publisher feed that a
confirmed album of this feed also confirms. For a label, these are the artist
feeds of its releases. For an artist, they are its labels.

```json
"co_credited_feeds": [
  { "feed_guid": "artist-feed-guid", "title": "Artist One", "roles": ["artist"], "album_count": 2 }
]
```

`roles` holds the different raw `rel` values that the shared albums give that
feed, sorted. It is empty when no album states one. The list is sorted by
`album_count`, highest first. A publisher feed that only lists an album, or
a feed that the album names but that does not list the album, is not in the
list. A link with `role_agreement` `"conflict"` is not in the list.
The node computes the list at read time. On the largest publisher feed of
2026-09-26, with 143 links, it adds about 160 ms to the read.

`publisher_feed_title` is derived. It is the title of the feed that this feed
names as its publisher. The node resolves the named link with
`resolve_listed_feed` and reads the title of the resolved feed. The field is
null when the feed names no publisher, or the resolver cannot place the link.
A one-way link, with no reciprocal declaration on the other side, still
resolves `publisher_feed_title`. ADR 0049 section 5.

`publisher_feed_guid` is the GUID of the feed that gives
`publisher_feed_title`, from the same resolution. It is null when the title is
null. ADR 0071 sections 1a and 3.

`copy_count` is derived. It is the number of open copies of this feed.
`GET /v1/feeds/{guid}/copies` lists each copy, open or not. ADR 0058 owns
`copy_count` and the two copy routes below.

`pending_guid_change` is always null (ADR 0106 section 4). The field stays for
compatibility under ADR 0044 rule 4.

`return_wait_until` is null, or the end of the active return wait in Unix
seconds. Before this time, the node refuses a move of the record back to a URL
that it left. A move to a different URL does not wait. Only this route gives
the field. A community node always gives null. ADR 0097 section 3 owns this field.

---

`GET /v1/feeds/recent` is the public recency listing for source-first v1.
The older canonical `/v1/recent` route has been retired.

| Code | Meaning |
|------|---------|
| 200  | Success |

---

### GET /v1/feeds/recent

The shared filters apply before pagination (ADR 0126 items 53 to 57).
Unsupported fields give `400` with `code=unsupported_filter` and the field name in `filter`.
Invalid values, duplicate positive fields, and more than 10 exclusions give `400` with `code=invalid_filter`.
A field can have multiple exclusions. Other unknown parameters keep the usual list behavior.

The filter row type is `feed` for a medium indexed as `feed` or `playlist`.
The row type is `publisher` for `medium=publisher`.
`not_explicit` applies to each medium, including `all` and `person` (ADR 0135).
With `medium=all`, `person`, or an unindexed medium, each other shared filter gives `unsupported_filter`.

| Row type | Shared fields |
|---|---|
| `feed` | `not_explicit`, `artist`, `title`, `release`, `kind`, `tracks`, `min_tracks`, `max_tracks`, `after`, `before`, `host`, `not_q`, `not_artist`, `not_title`, `not_release`, `not_tracks`, `not_host` |
| `publisher` | `not_explicit`, `artist`, `title`, `host`, `role`, `agreed_role_other_than`, `not_q`, `not_artist`, `not_title`, `not_host`, `not_role` |

Text reads the feed index row. Values read the feed row.
The value rules are the search rules of ADR 0100 items 16, 19, and 20.
The role rules are ADR 0124 section 3.
The filters apply together with `artist_key`, `named_feed_guid`, and the link fact filters.
Only `stated_rel` and `two_way_links` use the scan limit.

Lists source feeds in recent-source order for provenance/debugging workflows.

- **Authentication:** None
- **Constraint:** Defaults to feeds with `raw_medium = 'music'`. Pass
  `medium=musicL` to list `musicL` containers, `medium=publisher` for publisher
  feeds, or `medium=all` for every feed the index holds whatever its medium.
  `all` is what a corrective pass uses, because a pass that covers one medium
  silently omits the others. ADR 0047 owns that use.
- **Publisher feeds:** `medium=publisher` and `medium=all` give a publisher
  feed only when it is in the path (ADR 0110 section 7.6). The `link_facts`
  of its row count only the items of the group of the path.
- **Sequence:** the newest item comes first. A feed with no dated item, such
  as a publisher feed, comes after each feed that has one.
- **Query parameters:** common pagination/include params plus optional
  `medium`, `artist_key`, `named_feed_guid`, `reverse`, `stated_rel` and
  `two_way_links`.
- **`reverse`:** `reverse=true` gives the oldest item first. A feed with no
  dated item still comes last, as in the usual sequence. `feed_guid`, the
  tie key, then ascends. `reverse` accepts only `true` and `false`. Any
  other value gives `400`. ADR 0084 sections 3, 5 and 6.
- **`named_feed_guid`:** Keeps only the music releases with a `named_feeds`
  entry for this GUID, at each rank, confirmed or not. Includes a release
  that names a feed the node does not hold. Needs `medium=music`, and
  conflicts with `artist_key`. A GUID that no release names gives an empty
  list. ADR 0076 section 2.
- **`artist_key`:** Keeps only the music releases that the `name` row of
  `GET /v1/artist-names` with this `key` counts, newest item first. This is
  the set of `GET /v1/feeds/by-name?artist_key=<key>`. Needs `medium=music`,
  and conflicts with `named_feed_guid`. An unknown key gives an empty list.
  ADR 0089 section 1, with the capability `artist_newest`.
- **Include `link_facts`:** each publisher row gives the link facts below. A row
  of another medium gives none of them. Without the include, no row gives
  them. ADR 0068 owns this include, and ADR 0071 section 2 adds
  `first_named_count`.

| Field | Value |
|---|---|
| `two_way_link_count` | The count of confirmed links: the `publisher_to_music` rows of the `publisher` view with `two_way_validated` true and a `role_agreement` that is not `"conflict"` |
| `one_way_link_count` | The count of one-way links: the `publisher_to_music` rows of the `publisher` view with `two_way_validated` false. The album does not name this feed, or the node does not hold the album. A row with `"conflict"` is two-way, so it is in neither count. A playlist row and an album that names this feed without a row in its list are not in the count (ADR 0126 item 14) |
| `two_way_playlist_link_count` | The count of confirmed `publisher_to_playlist` links (ADR 0102 §3) |
| `cover_image_urls` | The image URLs of at most 4 linked releases. The sequence is: the `publisher_to_music` rows of `two_way_link_count`, then the confirmed `publisher_to_playlist` rows, then the rows of `one_way_link_count`. In each group, the sequence of the rows of the `publisher` view applies. The node skips explicit releases and rows without an image URL that uses HTTP or HTTPS. It does not remove a duplicate. The list can be empty (ADR 0126 item 14 and ADR 0135) |
| `stated_rels` | The role tokens of the `publisher_rel` values of the rows of `two_way_link_count`: lowercased, different values only, sorted. `"artist producer"` gives `"artist"` and `"producer"`. Empty when no such row states one |
| `agreed_roles` | The role tokens of the rows with `role_agreement` `"both"`, sorted. A role that only one side states is not in it |
| `confirmed_release_artists` | The same list as a read of that feed (ADR 0061 §1) |
| `first_named_count` | The count of the confirmed links whose album names this feed first, with `album_names_rank` 1. A fallback for a feed with an empty `agreed_roles`. The node derives no artist from it (ADR 0069 §3a, ADR 0071 §2) |
| `release_track_counts` | The confirmed links of `two_way_link_count` for each track count: an object from the `episode_count` of the album, as text, to the number of such albums. The values sum to `two_way_link_count`, and `{}` goes with 0. The node gives no release kind. A client applies its own rule (ADR 0092 §1) |

Each value comes from the rows that `GET /v1/feeds/{guid}?include=publisher`
gives for the same feed. The node splits a `rel` value into tokens as `role`
does (ADR 0068 §5). The node gives no type for a publisher. The client derives
it from these facts.

- **Include `named_feeds`:** each music row gives `named_feeds`, one entry
  for each feed that the release names inside `<podcast:publisher>`, in the
  sequence of `album_names_rank`. Each value is the value of the
  `music_to_publisher` row of `GET /v1/feeds/{guid}?include=publisher` for
  the same link. The list is empty when the release names no feed. A row of
  another medium gives no `named_feeds`. On a page of 200 rows, the include
  adds about 50 ms. ADR 0071 section 3 owns this include.

| Field | Value |
|---|---|
| `publisher_feed_guid` | The GUID that the item names |
| `remote_feed_title` | The title of that feed. Null when the node does not hold it, or when the publisher feed is in no path (ADR 0110 section 7.11) |
| `album_names_rank` | The rank of the item among the publisher items of the release (ADR 0069 §3a) |
| `role` | The role set of the link (ADR 0049 §6) |
| `role_agreement` | The agreement of the two sides on the role set (ADR 0049 §6a) |
| `two_way_validated` | `true` when the album names the feed and the feed lists the album (ADR 0049). A confirmed link also has a `role_agreement` that is not `"conflict"` (ADR 0076 §1) |

**Filters (ADR 0068 §4):** with `medium=publisher`, two filters keep only some
rows. Each filter gives the link facts above on each row.

| Parameter | Rows that it keeps |
|---|---|
| `stated_rel=<token>` | Rows with `<token>` in `stated_rels`. The node lowercases the value, so `Label` finds `label`. The value is one token |
| `two_way_links=none` | Rows with `two_way_link_count` 0 |

With both filters, a row must agree with both. One request examines at most
1,000 rows. At that limit, it gives the rows that it kept and a cursor after
the last examined row. So a page can hold fewer rows than `limit`, or no row,
with `has_more` true. Follow the cursor until `has_more` is false.

**Response:** Paginated array of feed objects.

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | A filter without `medium=publisher`, a `stated_rel` that is not one token, or a `two_way_links` value that is not `none`. `artist_key` with a `medium` other than `music`. `named_feed_guid` with a `medium` other than `music`, or with `artist_key`. A `reverse` value that is not `true` or `false`. A cursor with a direction that differs from `reverse` |

---

### GET /v1/feeds/by-name

The shared filters apply before pagination (ADR 0126 items 53 to 57).
Unsupported fields give `400` with `code=unsupported_filter` and the field name in `filter`.
Invalid values, duplicate positive fields, and more than 10 exclusions give `400` with `code=invalid_filter`.
A field can have multiple exclusions. Other unknown parameters keep the usual list behavior.

The filter row type is `feed` for a medium indexed as `feed` or `playlist`.
The row type is `publisher` for `medium=publisher`.
`not_explicit` applies to each medium, including `all` and `person` (ADR 0135).
With `medium=all`, `person`, or an unindexed medium, each other shared filter gives `unsupported_filter`.

| Row type | Shared fields |
|---|---|
| `feed` | `not_explicit`, `artist`, `title`, `release`, `kind`, `tracks`, `min_tracks`, `max_tracks`, `after`, `before`, `host`, `not_q`, `not_artist`, `not_title`, `not_release`, `not_tracks`, `not_host` |
| `publisher` | `not_explicit`, `artist`, `title`, `host`, `role`, `agreed_role_other_than`, `not_q`, `not_artist`, `not_title`, `not_host`, `not_role` |

Text reads the feed index row. Values read the feed row.
The value rules are the search rules of ADR 0100 items 16, 19, and 20.
The role rules are ADR 0124 section 3.
The filters apply together with `artist_key`, `named_feed_guid`, and the link fact filters.
Only `stated_rel` and `two_way_links` use the scan limit.

Gives the feeds of one medium. The sequence is the stored sort key, then
`feed_guid` (ADR 0070 section 2).

- **Authentication:** None
- **Constraint:** Defaults to feeds with `raw_medium = 'music'`. Pass
  `medium=publisher` for publisher feeds, or `medium=all` for every feed the
  index holds, whatever its medium. A publisher feed is in the answer only
  when it is in the path (ADR 0110 section 7.6).
- **Sort key:** The node makes the order key of ADR 0090 from `title`. It
  removes the white space at each end, joins each internal run of white space
  into one space, and makes the text lowercase. It removes each accent, so
  `ë` sorts as `e`, and it changes `ø` to `o`, `æ` to `ae` and `ß` to `ss`.
  It puts zeros before each run of digits, to 20 digits, so `2` comes before
  `10`.
- **The `#` group:** a title that does not start with a letter from `a` to
  `z` has a key that starts with `#`. Digits, symbols, emoji and other
  scripts are in this group, which comes before `A`.
- **A client copy of the key:** `tests/fixtures/order-key-vectors.json` gives
  each test input with its key. A client that makes the same key checks its
  function against that file (ADR 0090 section 2a).
- **Sort comparison:** Two sort keys compare by Unicode code point. This
  matches a byte comparison of UTF-8 text, and the SQLite `BINARY`
  collation. The node keeps a leading article such as "The", and it keeps
  punctuation.
- **Query parameters:** common pagination params plus optional `include`,
  `medium`, `from`, `stated_rel`, `two_way_links`, `artist_key`,
  `named_feed_guid` and `reverse`.
- **`stated_rel` and `two_way_links`:** The two filters of `GET
  /v1/feeds/recent` (ADR 0068 sections 4 and 5), with the same values and
  the same checks. They need `medium=publisher`. A filter gives the link
  facts on each row, and each row keeps `sort_name`. The sequence is the
  sequence of the same list with no filter. `from` and `reverse` work with a
  filter. ADR 0085 section 1.
- **Scan limit:** A filtered request examines at most 1,000 rows, the same
  limit as `GET /v1/feeds/recent`. At that limit, the cursor continues after
  the last examined row. So a page can hold fewer rows than `limit`, or no
  row, with `has_more` true. Follow the cursor until `has_more` is false. ADR
  0085 section 2.
- **Capability:** A node with no such change ignores `stated_rel` and
  `two_way_links` on this route, and it gives each publisher. A client sends
  them only when `GET /v1/node/capabilities` lists `sort`. ADR 0085 section 3.
- **Errors:** `400` for a filter without `medium=publisher`, a `stated_rel`
  that is not one token, a `two_way_links` value that is not `none`, and a
  filter with `artist_key` or `named_feed_guid`. A `medium` other than
  `publisher` with a filter gives `400`, where the route ignored the filter
  before ADR 0085.
- **`artist_key`:** Keeps only the music releases that the `name` row of
  `GET /v1/artist-names` with this `key` counts in `release_count`. The node
  reads the set from the copy in memory of that list, so the count and the
  list agree. A key with no `name` row gives an empty list. With a `medium`
  other than `music`, the route gives `400`. ADR 0071 section 4.
- **`named_feed_guid`:** Keeps only the music releases with a `named_feeds`
  entry for this GUID, at each rank, confirmed or not. Includes a release
  that names a feed the node does not hold. Needs `medium=music`, and
  conflicts with `artist_key`. A GUID that no release names gives an empty
  list. ADR 0076 section 2.
- **Include `link_facts`:** each publisher row gives the link facts of
  `GET /v1/feeds/recent` with the same include (ADR 0068, ADR 0071 section
  1c).
- **Include `named_feeds`:** each music row gives `named_feeds`, as on
  `GET /v1/feeds/recent` (ADR 0071 section 3).
- **`from`:** Starts the list at the first row with a sort key equal to or
  after the sort key of this text. `from=M` starts at the first title that
  starts with `m`, and a title that folds to `m` is among them. `from=#`
  starts at the `#` group. A request with `cursor` ignores `from`.
- **`reverse`:** `reverse=true` gives Z to A, with `feed_guid` in descending
  order. Then `from=M` starts at the last title that starts with `m`. When
  no title starts with the text, the list starts at the last row before its
  position. ADR 0084 sections 3 and 7.

Each row gives the fields of a row of `GET /v1/feeds/recent`, plus
`sort_name`: the order key of this row's `title` (ADR 0090). `GET
/v1/artist-names` and `sort=name` on `GET /v1/search` also give it.

**Response:** Paginated array of feed objects, each with `sort_name`.

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | A filter without `medium=publisher`, a `stated_rel` that is not one token, or a `two_way_links` value that is not `none`. A filter with `artist_key` or `named_feed_guid`. `artist_key` with a `medium` other than `music`. `named_feed_guid` with a `medium` other than `music`, or with `artist_key`. A `reverse` value that is not `true` or `false`. A cursor with a direction that differs from `reverse` |

---

### GET /v1/feeds/by-url

Gives the GUID of the feed that one RSS URL names (ADR 0088).
The node does not fetch the URL. Read the feed at `href`.

- **Authentication:** None
- **Query parameter:** `url`, required. An absolute `http` or `https` URL of at
  most 2,048 bytes, with no user name or password. Encode it as a query value.
- **Forms:** the node compares each form in this sequence, and the first match
  is the answer:
  1. The value as given, with no white space at each end.
  2. The parsed URL with no fragment. Parsing makes the scheme and the host
     lowercase, and removes a default port.
  3. The same URL with the other one of `http` and `https`.
  4. Forms 2 and 3 with the trailing slash of the path added or removed.
  5. For a URL of the host `wavlake.com` with the path `/feed/<uuid>` only:
     `https://wavlake.com/feed/music/<uuid>` (ADR 0088 section 1a).
- **The query string and the path keep their case and their text.** `?id=7` and
  `?id=8` are two URLs. Form 5 is the only rule for one host.
- **Sources:** for one form, the `feed_url` of a feed comes first, then the URL
  of a copy (ADR 0058), then a URL that gave the GUID at an earlier ingest
  (ADR 0049 section 1). A copy URL gives the indexed record, not the copy.
- A match whose feed the node no longer holds does not give that feed. The
  next match counts. When no match gives a held feed, and a GUID change
  changed one of the matches in place, the answer is `404` with
  `superseded_by` (ADR 0106 section 3).
- A community node gives the same answer, because the copies and the URL
  observations are signed events.

```json
{
  "data": {
    "feed_guid": "feed-guid",
    "href": "/v1/feeds/feed-guid",
    "match": "feed_url",
    "matched_url": "https://example.com/feed.xml"
  },
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

| Field | Description |
|---|---|
| `feed_guid` | The GUID of the feed |
| `href` | The path of the feed read |
| `match` | `feed_url`, `copy` or `observed_url` |
| `matched_url` | The form of the URL that matched |

| Status | Meaning |
|------|---------|
| 200  | A feed that the node holds has the URL |
| 400  | No `url`, or a value that is not a valid `http` or `https` URL of at most 2,048 bytes |
| 404  | No feed has the URL: `{"error": "feed not found"}`. It carries `superseded_by` when the URL names a GUID that changed in place (ADR 0106 section 3) |

---

### GET /v1/hosts

Gives each host of the feeds that a search of the group reads, with the
number of those feeds. ADR 0123 section 2 owns this route.

- **Authentication:** None
- **Rows:** A feed counts when it has a `feed`, `playlist` or `publisher` row
  in the search index of the group. A feed with no host does not count.
  `feed_count` counts only the feeds with exactly that host, so it is not the
  count of a `host` filter, which also matches each subdomain.
- **Sequence:** The byte order of `host`.
- **Query parameters:** `cursor`, `limit` and `from`. `from` starts the list
  at the first host equal to or after its text in lower case. A request with
  `cursor` ignores `from`. The node does not stop the page at the end of a
  prefix, so the client selects the hosts that start with its text.
- **Freshness:** The node keeps the list in memory (ADR 0119). A read can lag
  the newest write by 30 seconds, plus one second and the time of one build.
- **Capability:** `host_list`.

```json
{
  "data": [
    { "host": "feeds.fountain.fm", "feed_count": 354 },
    { "host": "wavlake.com", "feed_count": 7521 }
  ],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

---

### GET /v1/feeds/playlist-publishers

Lists confirmed playlist publishers from the stored copy (ADR 0102 section 6).
The sequence is newest playlist date first, then publisher feed GUID. Each key is descending.
`cursor` continues after its date and GUID. `limit` selects the maximum row count.
Each row gives the fields of a feed object and `newest_playlist_at`, all at the top level of the row.

The shared filters apply before pagination (ADR 0126 items 53 to 57).
Unsupported fields give `400` with `code=unsupported_filter` and the field name in `filter`.
Invalid values, duplicate positive fields, and more than 10 exclusions give `400` with `code=invalid_filter`.
A field can have multiple exclusions. Other unknown parameters keep the usual list behavior.

The filter row type is `publisher` (ADR 0126 items 54 and 58).
The shared fields are `not_explicit`, `artist`, `title`, `host`, `role`, `agreed_role_other_than`, `not_q`, `not_artist`, `not_title`, `not_host`, and `not_role`.
The fields read the publisher feed.
The role filter uses the full role set, with roles from music links (ADR 0124).
The filter selects rows from the copy before the cursor and limit apply.

### GET /v1/artist-names

The shared filters apply before pagination (ADR 0126 items 53 to 57).
Unsupported fields give `400` with `code=unsupported_filter` and the field name in `filter`.
Invalid values, duplicate positive fields, and more than 10 exclusions give `400` with `code=invalid_filter`.
A field can have multiple exclusions. Other unknown parameters keep the usual list behavior.

The shared fields are `not_explicit`, `artist`, `title`, `host`, `not_q`, `not_artist`, `not_title`, and `not_host`.
Each field applies to `feed` and `publisher` (ADR 0126 items 54 and 59).
A publisher row reads its publisher feed.
A name row keeps only releases that match, and recalculates `release_count`, `release_track_counts`, `newest_release_at`, and `cover_image_urls`.
A name row with no kept release is not in the response.

With `sort=date`, the computed dates determine the sequence before the cursor applies.
The shared filter does not change the stored copy.

Gives one `publisher` row for each feed with the medium `publisher`, and one
`name` row for each sort key of the releases of the name level. ADR 0070
sections 3 and 4 own this route.

- **Authentication:** None
- **Sequence:** The list follows `sort_name`, then `kind`, then `key`. Each
  step compares by code point value. When two rows share one `sort_name`,
  `kind` `name` comes before `kind` `publisher`.
- **The name level:** ADR 0049 section 6a owns `role_agreement` and the
  role tokens of a link. A release can open the name level two ways.
  First: no item of its `<podcast:publisher>` names a publisher feed that
  the node holds. Second: each such link has `role_agreement` `both`, with
  an agreed role set that excludes `artist`. The node derives no artist
  identity from this rule. A `name` row states a fact about a text, not a
  claim that the text names an artist.
- **Query parameters:** common pagination params plus optional `include`,
  `sort`, `from`, `reverse`, `stated_rel` and `two_way_links`. `from` and
  `reverse` work as on `GET /v1/feeds/by-name`.
- **`stated_rel` and `two_way_links`:** keep only the `publisher` rows whose
  link facts match, with the values and the `400` rules of
  `GET /v1/feeds/recent?medium=publisher`. A `name` row never matches. The
  filters work with each `sort`, `reverse`, `from` and the cursor, and a page
  reads no database row. ADR 0091 section 1, with the capability
  `artist_role_filter`.
- **`sort`:** `name`, the default, gives the sequence above. `date` gives the
  newest `newest_release_at` first, then `sort_name`, `kind` and `key`. A row
  with a null `newest_release_at` comes last. With `reverse=true`, the oldest
  date comes first, a row with no date still comes last, and the tie key goes
  down. `from` needs `name`, so `sort=date` with `from` gives `400`. Another
  value gives `400`. ADR 0089 section 2, with the capability `artist_newest`.
- **Cursor and sort:** a cursor of `sort=date` works only with `sort=date`, and
  a cursor of `sort=name` only with `name`. Each other case gives `400`.
- **Include `link_facts`:** each `publisher` row gives the link facts of
  `GET /v1/feeds/recent` with the same include, with the same values. A
  `name` row gives none of them. The node calculates them in the build of
  the copy in memory. ADR 0071 section 2.
- **`release_artist` and `release_artist_source`:** with `include=link_facts`,
  each `publisher` row also gives these two values of the feed, as
  `GET /v1/feeds/recent` gives them. Each can be null. A `name` row gives
  neither. ADR 0091 section 1a, with the capability
  `artist_row_release_artist`.
- **`from`:** Starts the list at the first row with a sort key equal to or
  after the order key of this text. `from=#` starts at the `#` group. A
  request with `cursor` ignores `from`.
- **`reverse`:** `reverse=true` gives Z to A, with `sort_name`, `kind` and
  `key` in descending order. `from` then starts at the last row whose sort
  key starts with the sort key of the text, as on `GET /v1/feeds/by-name`.
  ADR 0084 sections 3, 6 and 7.
- **Cursor and direction:** a cursor of a reversed page works only with
  `reverse=true`. A cursor of the usual direction works only without it.
  Each other case gives `400`. ADR 0084 section 9.
- **Freshness:** The node keeps the full list in memory (ADR 0119). A write
  to the event log makes the copy stale. A task of the node builds the copy
  again at most one time in each 30 seconds, and a read does not wait for
  it. A read of this route can lag the newest write by 30 seconds, plus one
  second and the time of one build.

Each row gives:

| Field | `kind` `publisher` | `kind` `name` |
|-------|---------------------|---------------|
| `name` | The feed title | The raw `release_artist` text that the most releases of the row state. A tie keeps the first text in code point order |
| `sort_name` | The order key of `name` (ADR 0090) | The order key of `key` (ADR 0090) |
| `explicit` | The effective flag of the feed (ADR 0135 §3) | `null` |
| `key` | The feed GUID | The sort key of the group: lowercase, with the accents kept. `artist_key` reads it |
| `feed_guid` | The feed GUID | `null` |
| `image_url` | The feed image, as a web URL | `null` |
| `release_count` | `null` | The number of name-level releases with this key. `GET /v1/feeds/by-name?artist_key=<key>` lists them |
| `newest_release_at` | The newest `newest_item_at` of the music releases that name this feed, the set of `named_feed_guid`. `null` when no such release has a date | The newest `newest_item_at` of the releases that the row counts, the set of `artist_key`. `null` when no such release has a date |
| `release_track_counts` | With `include=link_facts` only: the map of `GET /v1/feeds/recent` for the releases of `two_way_link_count` | Always: an object from an `episode_count`, as text, to the number of the releases of `release_count` with it. The values sum to `release_count` (ADR 0092 §1) |
| `cover_image_urls` | With `include=link_facts` only: the list of `GET /v1/feeds/recent` (ADR 0126 item 14) | Always: the image URLs of at most 4 of the releases of `release_count`, newest `newest_item_at` first, then by `feed_guid`. A release with no date is last. The node skips explicit releases and releases without an image URL that uses HTTP or HTTPS. It does not remove a duplicate (ADR 0126 item 30 and ADR 0135) |

The node does not merge a `publisher` row and a `name` row that share the
same text. The two rows can show together, each with its own `kind`.

**Response (`200 OK`):**

```json
{
  "data": [
    {
      "kind": "name",
      "explicit": null,
      "name": "A Sorted Artist",
      "sort_name": "a sorted artist",
      "key": "a sorted artist",
      "feed_guid": null,
      "image_url": null,
      "release_count": 1,
      "newest_release_at": 1710288000,
      "release_track_counts": { "1": 1 },
      "cover_image_urls": []
    },
    {
      "kind": "publisher",
      "explicit": false,
      "feed_guid": "publisher-guid",
      "name": "A Sorted Publisher",
      "sort_name": "a sorted publisher",
      "key": "publisher-guid",
      "image_url": "https://example.com/cover.jpg",
      "release_count": null,
      "newest_release_at": 1710288000
    }
  ],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | A `sort` that is not `name` or `date`, `sort=date` with `from`, a `reverse` value that is not `true` or `false`, or a cursor of another sort or direction |

---

### GET /v1/feeds/{guid}/route-history

Gives each change of the payment recipients of a feed and its tracks. The
route reads the signed event log. ADR 0053 section 4 owns this route. A
community node serves it too.

- **Authentication:** None
- **Sequence:** entries are in `seq` order, the newest last. The response
  holds at most 1,000 entries.
- **The recipient set:** the ordered list of `{ address, custom_key,
  custom_value, split }` of the routes. A keysend route to a shared node
  names the account in `custom_key` and `custom_value`. The response omits
  the two fields when the route has no custom record. The set excludes the
  name, the route type and `fee`. A change of one of those alone writes no
  entry.

**Response (`200 OK`):**

```json
{
  "data": [
    {
      "subject": "feed",
      "track_guid": null,
      "event_id": "event-id-1",
      "seq": 10,
      "changed_at": 1710288000,
      "old_recipients": null,
      "new_recipients": [{ "address": "a@ln.example", "split": 100 }]
    },
    {
      "subject": "feed",
      "track_guid": null,
      "event_id": "event-id-2",
      "seq": 15,
      "changed_at": 1710300000,
      "old_recipients": [{ "address": "a@ln.example", "split": 100 }],
      "new_recipients": [{ "address": "b@ln.example", "split": 100 }]
    }
  ],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

`subject` is `feed` or `track`. `track_guid` is null for the feed.
`old_recipients` is null for the first set an entry ever names.

| Code | Meaning |
|------|---------|
| 200  | Route-history entries |
| 404  | No event names a route set of this feed |

---

### GET /v1/feeds/{guid}/copies

Gives each `feed_copies` row of a feed. ADR 0058 owns this route.

- **Authentication:** None

**Response (`200 OK`):**

```json
{
  "data": [
    {
      "url": "https://mirror.example.com/feed.xml",
      "first_seen": 1710288000,
      "last_seen": 1710300000,
      "title": "Mirror Feed",
      "item_guids": ["item-guid-1", "item-guid-2"],
      "item_titles": ["Track One", null],
      "image_url": "https://mirror.example.com/cover.jpg",
      "item_durations": [185, null],
      "item_enclosure_urls": ["https://mirror.example.com/track-one.mp3", null],
      "item_pub_dates": [1710200000, null],
      "author": "Mirror Author",
      "differs_tracks": false,
      "differs_recipients": true,
      "differs_remote_items": false,
      "guid_origin": false,
      "open": true,
      "feed_recipients": [{ "address": "attacker@ln.example", "split": 100 }],
      "track_recipients": {},
      "remote_items": [
        {
          "medium": "publisher",
          "feed_guid": "host-id-of-the-label",
          "feed_url": "https://example.com/label.xml",
          "item_guid": null,
          "resolved_feed_guid": "label-feed-guid",
          "remote_feed_title": "Label Name",
          "remote_feed_image_url": "https://example.com/label.jpg",
          "remote_release_artist": "Label Name",
          "remote_release_artist_source": "itunes_author",
          "remote_episode_count": 12
        }
      ],
      "resolution": null
    }
  ],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" },
  "copies_over_limit": 0
}
```

| Code | Meaning |
|------|---------|
| 200  | Feed-copy rows, in `first_seen` sequence, earliest first |
| 404  | Feed not found |

A copy is a stored summary of a mirror body. The body carries the same
`podcast:guid`, at a URL that differs from the record's source URL.
`differs_tracks` compares the item GUIDs of the row against the feed's
current tracks. `differs_recipients` compares the feed-level recipient set,
and the recipient set of each shared track. `differs_remote_items` compares
the channel-level `remoteItem` entries of the row and of the record (ADR 0058
§1d). A row with no difference is an alias.

`open` is `true` when the row differs and has no resolution that holds. A
resolution holds while its digest matches the row's own `summary_digest`, and
while its list digest matches the list of the row. A resolution from before
release 0.8.0 has no list digest, and a change of the list does not open it.
A changed summary opens a resolved copy again.

`resolution` is `null` for a row with no resolution. A resolution is an
object with `decision`, `reason`, `resolved_at` and `current`. `resolved_at`
is a Unix time. `current` is `true` while the resolution holds.

`guid_origin` is `true` when the `UUIDv5` of the row's URL equals the feed
GUID. The node removes the scheme and one trailing slash from the URL before
it calculates the `UUIDv5`. This is an indication for the operator, not a
rule.

`copies_over_limit` counts a mirror body that named a new URL after the
feed's GUID held 20 rows (the ADR 0058 section 1a limit). This count is
local to the primary. A community node answers `0`.

`item_guids` gives the item GUIDs of the copy, in the sequence of the copy.
`item_titles` gives the title of each item in the same sequence. An item
with no title gives `null`. `image_url` gives the channel image of the copy.
It is `null` when the copy states none, or when the URL is not a web URL
(ADR 0054 §4). These three fields show a copy to a person. They do not change
`differs_tracks`, `differs_recipients` or a resolution (ADR 0058 §1c).

`item_titles` is `null` for a row that the node wrote before release 0.5.0.
The row gets its titles at the next submission from its URL.

`item_durations` gives the duration, in seconds, of each item, in the same
sequence. `item_enclosure_urls` gives the enclosure URL of each item, in the
same sequence. Each enclosure URL is `null` when the item states none, or
when the URL is not a web URL (ADR 0054 §4). `item_pub_dates` gives the
publication date of each item, in the same sequence.

`author` gives the channel `itunes:author` of the copy. It is `null` when
the copy states none. These four fields show a copy to a person. They do not
change `differs_tracks`, `differs_recipients` or a resolution (ADR 0058
§1e).

Each of the four fields is `null` for a row that the node wrote before this
change. The row gets its values at the next submission from its URL.

`remote_items` gives each channel-level `remoteItem` entry of the copy, in
the sequence of the copy. A publisher feed and a `musicL` feed list feeds
with these entries. An album names its publisher with them.

Each entry gives
the raw `medium`, `feed_guid`, `feed_url` and `item_guid`. `feed_url` is
`null` when the value is not a web URL. A host can write
its own ID as `feedGuid`, so `feed_guid` does not always identify a feed.

`resolved_feed_guid` is the indexed feed that the entry names, by its GUID or
by its URL, as a publisher link resolves (ADR 0049 §3). It is `null` when the
entry does not resolve. The five `remote_*` fields give the summary of that
feed (ADR 0059), and they are `null` when the entry does not resolve.

`differs_remote_items` compares the two lists by the resolved feeds, with the
`item_guid` of each entry. Two entries of a `musicL` feed with the same feed
and different `item_guid` values are two entries. An entry that does not
resolve compares by its raw `feed_guid` and `feed_url`. The sequence of the
entries is not a difference.

`remote_items` is `null` for a row that the node wrote before release 0.8.0,
and `differs_remote_items` is then `false`. The row gets its list at the next
submission from its URL.

The publisher of the copy chooses its titles and its image. Show the image of
an open copy only after a person asks for it.

`last_seen` is local to the primary. A community node answers `null`.

A row shows the copy at `last_seen`. The node reads a copy URL only when a
crawler sends it: from a podping, from a link that a crawler follows, or from
`import`. `refresh` does not read a copy URL. A later change to a copy that
none of these paths reaches makes no change to its row.

---

### GET /v1/feed-problems

Gives the problems that the node detects for a feed URL, a feed GUID or a host.
ADR 0129 owns this route. Each held group has the route. A community node also serves it.

- **Authentication:** None.
- **Selectors:** Supply one of `url`, `guid` and `host`. Zero or multiple selectors give status 400.
- **`url`:** An absolute HTTP or HTTPS URL. The forms and sources are those of `GET /v1/feeds/by-url`.
- **`guid`:** The GUID of one feed in the group of the path.
- **`host`:** The stored host of each feed. The node trims the value and ignores ASCII case.
- **Paging:** `limit` defaults to 50, with a range of 1 to 200. `cursor` selects the next page.
- **Host pages:** One `host` request examines a maximum of 500 feeds. A page can then have fewer rows than `limit`, or no row, while `has_more` is true. Read pages until `has_more` is false.
- **Response:** The standard `data`, `pagination` and `meta` envelope. `data` is an array of problem rows.
- **Errors:** An incorrect URL or cursor gives status 400. A URL or GUID that is not in the group gives status 404.

The URL errors and the 404 bodies are those of `GET /v1/feeds/by-url`, with `superseded_by`.
A host with no feed gives status 200 and an empty list.
The stored URL and each observed URL of a feed that moved find the same feed.
Each row gives its current `feed_url`. A host selects only the current stored host.

| Field | Value |
|---|---|
| `kind` | The kind of the problem |
| `feed_guid` | The GUID of the feed that has the problem |
| `feed_url` | The stored URL of that feed, or null when it is not a web URL (ADR 0054 §4) |
| `feed_title` | The title of that feed |
| `seen_at` | The time of the problem, in seconds. Each kind gives its rule |
| `waiting_link` | The object of §4, or null |
| `warning` | The object of §5, or null |
| `source_answer` | The object of §6, or null |

| `kind` | Object | Meaning |
|---|---|---|
| `waiting_link` | `waiting_link` | A different feed wrote one side of a publisher link, and this feed did not write its side |
| `non_web_url` | `warning` | A field of the feed holds a URL that is not a web URL. The node gives no such URL to a client |
| `move_refused` | `warning` | The source asked for a move to a URL that the record left, and the node refused the move (ADR 0083) |
| `live_item_dropped` | `warning` | The node did not keep a live item of the feed (ADR 0064 §4) |
| `video_enclosure` | `warning` | A track has an enclosure with a video type |
| `ingest_warning` | `warning` | A warning that has no kind of its own |
| `source_gone` | `source_answer` | The source URL of the feed gave a gone answer, such as status 404. The feed retires if this continues (ADR 0067) |
| `source_refused` | `source_answer` | The node refused the answer of the source URL. The body is not a feed (ADR 0121), or the feed does not pass an admission rule of the node (ADR 0110 §10). The feed retires if this continues |
| `incorrect_date` | `warning` | An RSS date breaks an RSS 2.0 rule (ADR 0138) |

`kind` is an open set. A subsequent record can add a value and an object. A
client ignores a row with a `kind` that it does not know.

A row is a condition that the owner examines. It does not prove that the owner must change the feed.
A waiting link is a claim of a different feed, and the owner can refuse it.
The list is not complete. ADR 0129 §9 names the conditions that give no row.

In the waiting link tables, G is the feed with the problem. O is the other feed.

The object `waiting_link`:

| Field | Value |
|---|---|
| `feed_guid` | The GUID of O |
| `feed_url` | The stored URL of O, or null when it is not a web URL |
| `feed_title` | The title of O |
| `feed_medium` | The stored medium of O, or null |
| `track_guid` | The GUID of the item of O that holds the link. Null for a link of the channel |
| `direction` | The direction of the link in the view of O |
| `rel` | The raw `rel` of the item of O, or null |

`direction` tells what G writes to confirm the link:

| `direction` | O wrote | G writes this to confirm |
|---|---|---|
| `music_to_publisher` | A publisher reference to G | A remote item that lists O |
| `publisher_to_music` | A remote item that lists G | A publisher reference to O in `<podcast:publisher>` |
| `publisher_to_playlist` | A remote item that lists G, and G is a `musicL` feed | A publisher reference to O in `<podcast:publisher>` |

`direction` is an open set. A subsequent record can add a value, for example
for a person link after podcast-namespace discussion #800. A client ignores a
row with a value that it does not know.

The client reads the hosted file of O before it shows a link. The node does not fetch a feed for this route.

For a channel link, `seen_at` uses the newest `feed_remote_items_replaced` event of O.
For a track link, it uses the newest `track_remote_items_replaced` event of that track.
Without such an event, it uses the creation time of O.
Items of one feed or track with the same direction give one row, from the lowest position.
A link with two sides gives no row, also when the two sides have different role sets.

The object `warning`:

| Field | Value |
|---|---|
| `text` | The warning as the node stored it. It is English text for a log, not for a screen. A refused target that is not a web URL shows as `[not a web URL]` |
| `field` | The field name for `non_web_url` or `incorrect_date`. Null for other kinds |
| `target_url` | For `move_refused`: the URL of the refused move, or null when it is not a web URL. Null for other kinds |
| `track_guid` | The GUID of the track for a track date warning. Null for other warnings |
| `live_item_guid` | The GUID of the live item for `live_item_dropped` or a live item date warning. Null for other warnings |
| `reason` | The code for `live_item_dropped` or the date fault for `incorrect_date`. Null for other kinds |

The drop reasons are `unknown_status`, `duplicate_guid`, `no_relay_or_window`, `too_many_active`, and `too_many_ended`.
The date faults include `incorrect_weekday`, `missing_time_zone`, `not_rfc822`, and `unreadable`.
The set of reasons is open.

The newest content event of the feed supplies the warnings (ADR 0129 §5 items 2 and 3).
A `track_upserted` event counts when it names the feed as the parent of its track.
The event with the highest sequence number supplies `seen_at` and the stored warning texts.
The records of a move and a GUID change give no problem row.

A warning stays until a subsequent ingest changes the feed.
A refused return to a URL that the record left writes no event, so it gives no row (ADR 0129 §5 item 5).
The warning text is for a log. A client uses the kind and its fields for screen text.

The object `source_answer`:

| Field | Value |
|---|---|
| `source_url` | The URL that gave the answer, or null when it is not a web URL |
| `status` | The last HTTP status. `0` for `source_refused` |
| `last_seen_at` | The time of the last counted answer, in seconds |
| `error` | The last counted refusal text, with a maximum of 500 characters. Null for gone answers and rows without stored text |

A counted `gone` answer gives `source_gone`. A counted `refused` answer gives `source_refused`.
Its `seen_at` is the first counted answer time. A community node has no local source answer rows.

Feeds follow `feed_guid` in ascending byte sequence.
In a feed, the newest `seen_at` comes first, then `kind` and the row key in ascending byte sequence.
The cursor identifies the last row, with its feed, time, kind and row key.

---

### GET /v1/copies

Gives each record with an open copy, or with a `copies_over_limit` counter
above zero. ADR 0058 owns this route.

- **Authentication:** None
- **Sequence:** newest first, by the newest `first_seen` of an open copy.
- **Query parameters:** `cursor`, and `limit`, at most 100.

**Response (`200 OK`):**

```json
{
  "data": [
    {
      "feed_guid": "feed-guid",
      "feed_url": "https://example.com/feed.xml",
      "title": "Victim Feed",
      "feed_image_url": "https://example.com/cover.jpg",
      "copy_count": 1,
      "copies_over_limit": 0,
      "newest_first_seen": 1710300000
    }
  ],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | The cursor is invalid |

`feed_image_url` is the channel image of the indexed feed, never the image of a
copy. It is null when the feed has no image or the image is not an `http` or
`https` URL. ADR 0059 section 6 owns this field.

`copy_count` is the number of open copies of the record. `newest_first_seen` is
null when the record has no open copy, and is listed only because its
`copies_over_limit` is above zero.

---

### GET /v1/guid-changes

Gives an empty list. The route stays for compatibility (ADR 0106 section 4).

- **Authentication:** None
- **Query parameters:** the route accepts `cursor` and `limit` and does not use them.

**Response (`200 OK`):**

```json
{
  "data": [],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

| Code | Meaning |
|------|---------|
| 200  | Success |

---

### GET /v1/live-items

The shared filters apply before pagination (ADR 0126 items 53 to 57).
Unsupported fields give `400` with `code=unsupported_filter` and the field name in `filter`.
Invalid values, duplicate positive fields, and more than 10 exclusions give `400` with `code=invalid_filter`.
A field can have multiple exclusions. Other unknown parameters keep the usual list behavior.

The filter row type is `feed` in each `view` (ADR 0126 item 60).
The shared fields are `not_explicit`, `artist`, `title`, `release`, `kind`, `tracks`, `min_tracks`, `max_tracks`, `after`, `before`, and `host`.
The exclusions are `not_q`, `not_artist`, `not_title`, `not_release`, `not_tracks`, and `not_host`.
The fields read the feed of the live item.
Thus `title` reads the feed title.
The filters apply together with the existing live view and raw filters.

Gives the live-event rows of every public feed. Each row also names its
`feed_guid`. ADR 0064 section 6 owns this route.

- **Authentication:** None
- **Sequence:** By `feed_guid`, then `live_item_guid`, ascending. The order does
  not depend on a value the feed controls.
- **Query parameters:**
  - `view`: `now` (the default), `upcoming`, or `all`.
  - `status`, `live_value`, `ends_after`, `starts_after`: raw filters. These
    apply only with `view=all`. A raw filter with another `view` gives `400`.
  - `cursor`, and `limit`, at most 200.

| View | Gives |
|---|---|
| `now` | Each `live` row with a confirming relay, or with no `scheduled_end`. Each other `live` row until one hour after its `scheduled_end`. |
| `upcoming` | Each `pending` row until its `scheduled_end`. A `pending` row with no `scheduled_end`, until one hour after its `scheduled_start`. A `pending` row with neither time is not in this view. |
| `all` | Each row. The raw filters below apply. |

| Filter | Values | Selects |
|---|---|---|
| `status` | `pending`, `live`, `ended` | Rows with that status |
| `live_value` | `set`, `none` | Rows with, or with no, a relay link |
| `ends_after` | Unix seconds | Rows whose `scheduled_end` is after the time |
| `starts_after` | Unix seconds | Rows whose `scheduled_start` is after the time |

**Response (`200 OK`):**

```json
{
  "data": [
    {
      "feed_guid": "feed-guid",
      "feed_title": "Feed Title",
      "feed_image_url": "https://example.com/cover.jpg",
      "live_item_guid": "live-item-guid",
      "explicit": false,
      "title": "Tonight's Listening Party",
      "status": "live",
      "content_link": "https://example.com/live",
      "scheduled_start": 1710291600,
      "scheduled_end": 1710298800,
      "live_value_uri": "https://relay.example.com/events/abc",
      "live_value_protocol": "socket.io",
      "live_values": [
        {"uri": "https://relay.example.com/events/abc", "protocol": "socket.io"},
        {"uri": "https://relay.example.com/musicindex/abc", "protocol": "musicindex"}
      ],
      "confirming_relay": true,
      "in_now_view": true,
      "in_upcoming_view": false,
      "link": "https://example.com/listening-party",
      "link_scheme_added": false,
      "enclosure_url": "https://stream.example.com/live.mp3",
      "enclosure_type": "audio/mpeg",
      "alternate_enclosures": []
    }
  ],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | An unknown `view`, an unknown filter value, a raw filter with a `view` other than `all`, or an invalid `cursor` |

Each row has the shape of a `live_items` entry of `GET /v1/feeds/{guid}`
(section 4), plus `feed_guid`, `feed_title` and `feed_image_url`.
`feed_title` and `feed_image_url` are of the indexed feed that `feed_guid`
names. Each is null when the node holds no such feed. `feed_image_url` is also
null when the image is not an `http` or `https` URL. The `title` of the row
stays the title of the live item. ADR 0059 section 6 owns these fields.

Each live item alternate also gives `is_default`, `bitrate`, `height`,
`lang`, `codecs` and `sources` (ADR 0132 section 3).
`bitrate` is bits each second, and `height` is pixels.
`sources` gives objects with `uri` and nullable `content_type`, in stored sequence.
Only URIs that pass the web URL rule are in this list.
The node keeps sources with other schemes in its stored rows.
Missing values give `is_default` `false`, null attributes and an empty `sources` list.

`live_values` gives at most 8 values in feed sequence (ADR 0125).
The client selects the protocol. Each `uri` uses the read rule of
`live_value_uri`. The read removes an entry when the rule removes its `uri`.

`confirming_relay` is `true` when a stored value names an `https` URL on a
host of `CONFIRMING_RELAY_HOSTS` (ADR 0125 section 6).
`in_now_view` and `in_upcoming_view` are `true` when the view of the same
name gives this row at the time of the read. `status` stays the value the feed gives. `link` is the RSS `<link>` of the live item, with
`link_scheme_added` set by the same rule as the single-feed read.
`enclosure_url`, `enclosure_type` and `alternate_enclosures` give the stream
of the live item by the same rule as the single-feed read (ADR 0120).

A client can ask the relay about a row with `confirming_relay: true`. It
sends `GET /v1/liveitems/{event_id}/metadata` to the relay. A `404` from the
relay means the event is dead: the stream ended, or the relay never held it.

---

## 6. Queries -- Tracks

### GET /v1/tracks

Lists tracks that have the artist name given in `artist`. The match is on the full name. It ignores the letter case, an accent, and a run of spaces, and it reads the letters `ø`, `æ`, `œ`, `ß`, `ł`, `đ`, `þ`, `ð` and `ı` as their ASCII letters: `oystein berge` finds `Øystein Berge`. The response is paginated newest first.

- **Authentication:** None
- **Parameters:** `artist`, required. `limit`, with the default 50 and the maximum 200. `cursor`, `include`, and `not_explicit`
- **Include options:** `podcast_plays`

The `podcast_plays` include adds `podcast_play_count` and `podcast_count` to each row. The node gives these fields only when the music path holds `podcast` (ADR 0115 section 3).
Without this include, the response has no count fields.

`GET /v1/tracks` applies `not_explicit` before the cursor and limit.
Use the same filter for each page.
`GET /v1/tracks` ignores other shared filter fields.

### GET /v1/recent-tracks

Lists the tracks of the path group without the hidden mark, newest first (ADR 0128).
A community node serves this list.
The row has the same fields and include names as `GET /v1/tracks`.

| Parameter | Default | Meaning |
|---|---|---|
| `limit` | 50 | Number of rows on each page, from 1 through 200 |
| `cursor` | none | Cursor from the page before this page |
| `include` | none | `podcast_plays`, with the rules of `GET /v1/tracks` |
| `max_per_release` | none | Maximum tracks of each feed in the full filtered list, from 1 through 200 |

- **Authentication:** None
- **Sequence:** Descending `pub_date`, then `feed_guid`, then `track_guid`.
- **Missing date:** The date key is `-1`.
- **Future date:** The track keeps its position from its stated date.
- **Hidden tracks:** No group gives these tracks.

The filter applies before `max_per_release` and pagination.
The release limit applies across all pages.
Keep the same parameters when you use a cursor.

| Row type | Shared filter fields |
|---|---|
| `track` | `not_explicit`, `artist`, `title`, `release`, `kind`, `tracks`, `min_tracks`, `max_tracks`, `after`, `before`, `min_duration`, `max_duration`, `host`, `not_q`, `not_artist`, `not_title`, `not_release`, `not_tracks`, `not_host` |

Each field reads the same values as `GET /v1/search?type=track`.
The date fields read `pub_date` of the track.
A value field also applies to a track with no index row.
A positive text field excludes such a track. A text exclusion keeps it.

| Code | Meaning |
|---|---|
| 200 | Paginated track rows |
| 400 | Invalid cursor or `max_per_release`, or a shared filter error |

Shared filter errors give `error`, `code` and `filter` (ADR 0126 item 55).
The code is `invalid_filter` for an invalid value.
The fields `role`, `not_role` and `agreed_role_other_than` give `unsupported_filter`.

### GET /v1/feeds/{guid}/tracks/{track_guid}

Canonical track lookup by parent `feed_guid` plus raw source `track_guid`.

- **Authentication:** None
- **Include options:** `payment_routes`, `value_blocks`, `value_time_splits`, `local_value_time_splits`, `source_links`, `source_ids`, `source_contributors`, `source_release_claims`, `source_enclosures`, `source_transcripts`, `remote_items`, `publisher`, `podcast_plays`

The `podcast_plays` include adds `podcast_play_count` and `podcast_count` to the track. The node gives these fields only when the music path holds `podcast` (ADR 0115 section 3).

**Response (`200 OK`):** same shape as `GET /v1/tracks/{guid}`.

| Code | Meaning |
|------|---------|
| 200  | Success |
| 404  | Track not found. A changed feed GUID also gives `superseded_by` (ADR 0106 section 3) |

### POST /v1/track-batch

Reads a maximum of 100 tracks in one request (ADR 0127). The route only reads.
The paths `/music/v1/track-batch` and `/podcast/v1/track-batch` give only the
tracks of their group.

- **Authentication:** None
- **Parameters:** `include`, with the options of `GET /v1/feeds/{guid}/tracks/{track_guid}`

**Request body:**

```json
{
  "tracks": [
    {"feed_guid": "feed-guid-1", "track_guid": "track-guid-1"},
    {"feed_guid": "old-feed-guid", "track_guid": "track-guid-2"}
  ]
}
```

**Response (`200 OK`):**

```json
{
  "data": [
    {"feed_guid": "feed-guid-1", "track_guid": "track-guid-1", "track": {"track_guid": "track-guid-1"}, "superseded_by": null},
    {"feed_guid": "old-feed-guid", "track_guid": "track-guid-2", "track": null, "superseded_by": "new-feed-guid"}
  ],
  "pagination": {"cursor": null, "has_more": false},
  "meta": {"api_version": "v1", "node_pubkey": "hex-pubkey"}
}
```

`data` has one result for each pair, in the order of the request. `track` is the
full `data` object of `GET /v1/feeds/{guid}/tracks/{track_guid}`. The example
shows one field of it. `track` is null when that route gives `404`.
`superseded_by` gives the new feed GUID of a changed feed GUID (ADR 0106
section 3).

| Code | Meaning |
|------|---------|
| 200  | Success, also when a pair has no track |
| 400  | The body has another form, more than 100 pairs, or more than 2 MiB |

### GET /v1/feeds/{guid}/tracks/{track_guid}/podcast-plays

Lists shown podcast episodes that play this music track. The node serves this endpoint on `/v1` and `/music/v1` when it holds `podcast`.

- **Authentication:** None
- **Parameters:** `limit`, with the default 50 and the maximum 200, and `cursor`

**Response (`200 OK`):**

```json
{
  "data": [{
    "feed_guid": "podcast-feed-guid",
    "feed_title": "Mutton, Mead & Music",
    "feed_image_url": "https://example.com/show.jpg",
    "track_guid": "episode-guid",
    "title": "Episode 112",
    "pub_date": 1764460800,
    "entry_count": 2,
    "first_start_time_secs": 1325
  }],
  "podcast_play_count": 41,
  "podcast_count": 9,
  "pagination": {"cursor": "opaque", "has_more": true},
  "meta": {"api_version": "v1", "node_pubkey": "hex-pubkey"}
}
```

`feed_image_url` and `pub_date` can be null. Other row fields cannot be null. Rows sort by `pub_date` newest first, then `feed_guid` and `track_guid`. Undated episodes follow dated episodes. The counts cover all pages.

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | The cursor is invalid |
| 404  | The song is not found in the specified music feed |

The endpoint gives 404 when the node does not hold `podcast`. A podcast episode GUID at this music path also gives 404.

---

### GET /v1/tracks/{guid}

Compatibility lookup by raw `track_guid`. If exactly one track matches, the
response is identical to the canonical feed-scoped route. If multiple feeds
publish the same `track_guid`, the endpoint returns `409 Conflict` with
canonical feed-scoped URLs for the caller to retry.

- **Authentication:** None
- **Include options:** `payment_routes`, `value_blocks`, `value_time_splits`, `local_value_time_splits`, `source_links`, `source_ids`, `source_contributors`, `source_release_claims`, `source_enclosures`, `source_transcripts`, `remote_items`, `publisher`, `podcast_plays`

The `podcast_plays` include adds `podcast_play_count` and `podcast_count` to the track. The node gives these fields only when the music path holds `podcast` (ADR 0115 section 3).

**Response (`200 OK`):**

```json
{
  "data": {
    "track_guid": "uuid",
    "feed_guid": "uuid",
    "title": "Track Title",
    "publisher_text": "Wavlake",
    "track_artist": "Artist Name",
    "track_artist_sort": null,
    "pub_date": 1710288000,
    "duration_secs": 240,
    "image_url": "https://example.com/track.jpg",
    "track_image_url": "https://example.com/track.jpg",
    "feed_image_url": "https://example.com/cover.jpg",
    "language": "en",
    "enclosure_url": "https://example.com/track.mp3",
    "enclosure_type": "audio/mpeg",
    "enclosure_bytes": 3840000,
    "track_number": 1,
    "explicit": false,
    "declared_explicit": false,
    "description": "...",
    "created_at": 1710288000,
    "updated_at": 1710288000,
    "feed_title": "Album Title",
    "release_artist": "Artist Name",
    "release_artist_source": "itunes_author",
    "payment_routes": [...],
    "value_time_splits": [
      {
        "block_index": 0,
        "value_type": "lightning",
        "value_method": "keysend",
        "start_time_secs": 0,
        "duration_secs": 60,
        "remote_feed_guid": "uuid",
        "remote_item_guid": "uuid",
        "remote_feed_title": "Album Title",
        "remote_feed_image_url": "https://example.com/album.jpg",
        "remote_release_artist": "Artist Name",
        "remote_release_artist_source": "itunes_author",
        "remote_episode_count": 10,
        "remote_track_guid": "uuid",
        "remote_track_title": "Track Title",
        "chapter_title": "Episode Chapter Title",
        "remote_track_duration_secs": 245,
        "remote_track_image_url": null,
        "split": 50,
        "start_time": 0.0,
        "duration": 60.0,
        "remote_start_time": null,
        "remote_percentage": 50.0,
        "position": 0
      }
    ],
    "local_value_time_splits": [
      {
        "block_index": 0,
        "value_type": "lightning",
        "value_method": "keysend",
        "position": 1,
        "start_time": 90.0,
        "duration": 30.0,
        "recipients": [
          {
            "recipient_name": "Co-host",
            "route_type": "node",
            "address": "02abc...lightning-pubkey",
            "custom_key": null,
            "custom_value": null,
            "split": 50,
            "fee": false
          }
        ]
      }
    ],
    "source_links": [
      {
        "entity_type": "track",
        "entity_id": "uuid",
        "position": 0,
        "link_type": "web_page",
        "url": "https://artist.example.com/song",
        "url_scheme_added": false,
        "label": null,
        "source": "rss_link",
        "extraction_path": "entity.link",
        "observed_at": 1710288000
      }
    ],
    "source_ids": [],
    "source_contributors": [
      {
        "entity_type": "track",
        "entity_id": "uuid",
        "position": 0,
        "name": "Artist Name",
        "role": "Vocals",
        "role_norm": "vocals",
        "group_name": null,
        "href": null,
        "img": null,
        "npub": "npub1...",
        "source": "podcast_person",
        "extraction_path": "track.podcast:person[0]",
        "observed_at": 1710288000
      }
    ],
    "source_release_claims": [],
    "source_enclosures": [
      {
        "entity_type": "track",
        "entity_id": "uuid",
        "position": 0,
        "url": "https://example.com/track.mp3",
        "mime_type": "audio/mpeg",
        "bytes": 3840000,
        "rel": null,
        "title": null,
        "is_primary": true,
        "is_default": false,
        "bitrate": null,
        "height": null,
        "lang": null,
        "codecs": null,
        "sources": [],
        "source": "enclosure",
        "extraction_path": "track.enclosure",
        "observed_at": 1710288000
      },
      {
        "entity_type": "track",
        "entity_id": "uuid",
        "position": 1,
        "url": "https://example.com/track.flac",
        "mime_type": "audio/flac",
        "bytes": 12000000,
        "rel": "alternate",
        "title": "Lossless",
        "is_primary": false,
        "is_default": false,
        "bitrate": 1000000,
        "height": null,
        "lang": "en",
        "codecs": null,
        "sources": [{"uri": "https://example.com/track.flac", "content_type": "audio/flac"}],
        "source": "podcast_alternate_enclosure",
        "extraction_path": "track.podcast:alternateEnclosure[0]",
        "observed_at": 1710288000
      }
    ],
    "source_transcripts": [
      {
        "entity_type": "track",
        "entity_id": "uuid",
        "position": 0,
        "url": "https://example.com/track-transcript.vtt",
        "mime_type": "text/vtt",
        "language": "en",
        "rel": null,
        "source": "podcast_transcript",
        "extraction_path": "track.podcast:transcript[0]",
        "observed_at": 1710288000
      }
    ]
  },
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "..." }
}
```

With `include=source_enclosures`, each track enclosure gives `is_default`,
`bitrate`, `height`, `lang`, `codecs` and `sources` (ADR 0132 section 3).
These fields use the same shape and web URL rule as live item alternates.
The primary enclosure has `is_default` `false`, null attributes and an empty `sources` list.
Track list rows do not include these fields.

Notes:

- `payment_routes` gives only the Lightning routes that a client can pay
  (ADR 0098 section 4). A route is in the list only when all these conditions
  are true: its block has the `value_type` `lightning` or null, its
  `route_type` is `node` or `lnaddress`, and a `node` route has an `address`
  of 66 hexadecimal characters. A track with no stored route gets the routes
  of its feed. A track with one or more stored routes does not get them, also
  when the conditions remove each route of the track. The same conditions
  apply to `payment_routes` of a feed.
- `value_blocks` gives each stored `podcast:value` block, on a feed and on a
  track (ADR 0098 section 4). Each block gives `block_index`, `value_type`,
  `value_method` and `recipients`. A recipient has the fields of a payment
  route, and `route_type` is the text of the feed, for example `address` in a
  `usdc` block. The node does not examine an address in this list. The blocks
  are in the sequence of `block_index`, and the recipients keep the sequence
  of the source. The rows from before ADR 0098 give one block with null in
  `block_index`, `value_type` and `value_method`, and that block is the first
  one. A track with no stored route gets the blocks of its feed. A block with
  only value time splits and no recipient is not in the list.
- Each row of `value_time_splits` and of `local_value_time_splits` gives
  `block_index`, `value_type` and `value_method` of its block. They are null
  for a row from before ADR 0098.
- `value_time_splits` lists only a row with `remote_feed_guid`. A local
  split gives no row here. `start_time_secs` and `duration_secs` give the
  stated value, cut down to an integer. `remote_item_guid` is `""` when
  the source gives none. `split` is the percentage that applies: 0 to 100,
  or 100 when the source gives none.
- The added fields `start_time`, `duration`, `remote_start_time` and
  `remote_percentage` give the stated values, with no default and no limit.
  A null value means the source gives none (ADR 0073 section 4).
- `position` is the number of the split in the feed sequence of the track,
  from 0. The rows of `value_time_splits` and of `local_value_time_splits`
  share the sequence. A split that the node drops can leave a gap in the
  numbers (ADR 0073 section 4).
- Each `value_time_splits` row gives `chapter_title`, the title from the
  episode chapters or null (ADR 0136 §6). A client that shows the title
  identifies the episode chapters as the source. `remote_track_title`
  comes from the indexed track.
- Each `value_time_splits` row also gives the summary of the feed that it
  names: `remote_feed_title`, `remote_feed_image_url`,
  `remote_release_artist`, `remote_release_artist_source` and
  `remote_episode_count`. It gives the summary of the track that it names:
  `remote_track_guid`, `remote_track_title`, `remote_track_duration_secs`
  and `remote_track_image_url`. These fields have the same meaning as the
  fields of a `remote_items` entry (ADR 0059 section 7).
- The node finds the feed of a split by `remote_feed_guid` only. A feed that
  is not indexed gives null in each of
  the nine fields. A `remote_item_guid` of `""` gives null in the four track
  fields. A track that is not indexed also gives null in them. An image is a
  web URL, or null.
- `local_value_time_splits` lists only a row with `recipients`. Each row
  gives `position`, `start_time`, `duration` and `recipients`, a list of
  payment routes. The list keeps the sequence of the source (ADR 0073
  section 4).
- `source_contributors` is preserved RSS-truth evidence from Podcast Namespace
  `person` extraction and related source parsing.
- If a track has no track-level contributor claims of its own, the API falls
  back to the parent feed's contributor claims. The inherited rows keep their
  original `entity_type` / `entity_id`, so clients can tell whether the claim
  came from the track or the feed.
- Stophammer does not yet expose a canonical contributor graph for tracks or
  recordings. `source_contributors` is a staged evidence layer, not a resolved
  contributor-identity model.
- Contributor `npub` from `podcast:person npub="..."` is available on that
  `source_contributors` row. Entity-level npubs published as
  `podcast:txt purpose="npub"` remain available through `source_ids`.
  Neither form creates a resolved contributor profile.

| Code | Meaning |
|------|---------|
| 200  | Success |
| 404  | Track not found |
| 409  | `track_guid` is ambiguous across feeds; retry with the canonical feed-scoped route |

**Ambiguous response (`409 Conflict`):**

```json
{
  "error": "track_guid track-guid is ambiguous; retry with the canonical feed-scoped route",
  "code": "ambiguous_track_guid",
  "track_guid": "track-guid",
  "candidates": [
    {
      "feed_guid": "feed-guid",
      "href": "/v1/feeds/feed-guid/tracks/track-guid"
    }
  ]
}
```

---

## 7. Queries -- Search

### GET /v1/search

Full-text search. A hit contains each word and each phrase of `q`. A phrase is
text in double quotes, and its words must be in sequence. A double quote with no
second double quote after it is part of its word. The index holds music feeds,
their tracks, publisher feeds, and `musicL` feeds as playlist rows (ADR 0094).

The search ignores the letter case and the accents of a word. It also reads
the nine letters that the order key of ADR 0090 changes as their ASCII
letters, in the index and in `q`: `ø` as `o`, `æ` as `ae`, `œ` as `oe`, `ß` as
`ss`, `ł` as `l`, `đ` as `d`, `þ` as `th`, `ð` as `d` and `ı` as `i`. Thus
`oystein` and `Øystein` find the same rows.

The search also changes these texts, in the index and in `q`:

- It removes an apostrophe that has a letter or a digit on each side, so
  `cant` and `can't` find `Can’t`.
- It reads `&` as the word `and`, so `Lock and Key` finds `Lock & Key`.
- It joins single letters that have a full stop between them, so `SLAB`
  finds `S.L.A.B.`.
- It reads the words `ft` and `featuring` as `feat`.
- It reads a full-width form and a Latin ligature as their plain letters, so
  `love` finds `ＬＯＶＥ` and `fire` finds `ﬁre`.

A word of only punctuation, such as the `-` of `Song - Remix`, is no word of
a text filter. A text filter with no other word gives 400.

- **Constraint:** A feed with `raw_medium = 'music'` is indexed as `feed`,
  and its tracks are indexed as `track`. A feed with `raw_medium =
  'publisher'` is indexed as `publisher`. A `musicL` feed is indexed as a
  `playlist` row (ADR 0094).

Default search includes:

- `feed`
- `track`

`type=publisher` gives only publisher feeds, in the row shape of a feed
result, with `entity_type` set to `publisher`. `type=feed`, `type=track`, and
a search with no `type` do not give a publisher feed (ADR 0071 section 5).

Search is source-first in the current runtime. Feed and track search results
align with the same public IDs exposed by the direct read endpoints.

A response gives each feed and each track one time. A track is identified by
its feed GUID and its track GUID.

Track search hits also include canonical disambiguators:

- `feed_guid` when `entity_type = "track"`
- `href` pointing at `GET /v1/feeds/{feed_guid}/tracks/{track_guid}`

A result also carries the values a client needs to show a row, so a list view
needs no call for each hit. ADR 0042 owns these fields.

- `title` is always given. It is null only when the indexed row is gone.
- `type=publisher` gives a publisher feed only when an item of it has a held
  target feed in the group of the path (ADR 0110 section 7.6).
- Feed results give `feed_image_url`, `release_artist`,
  `release_artist_source` and `episode_count`.
- Feed, publisher and person results give `medium`, `release_kind` and
  `newest_item_at`. `medium` keeps its stored capitalization. A null value does
  not remove these keys. Track results do not give these fields (ADR 0094).
- Track results give `feed_title`, `track_image_url`, `feed_image_url`,
  `pub_date`, `track_artist` and `duration_secs`.
- A summary field that is missing does not show if the value is missing in
  the full record.

- **Include `link_facts`:** each `publisher` row gives `two_way_link_count`,
  `one_way_link_count`, `cover_image_urls`, `two_way_playlist_link_count`,
  `stated_rels`, `agreed_roles`, `confirmed_release_artists`,
  `first_named_count` and `release_track_counts` (ADR 0092). The node
  calculates each value with the functions of
  `GET /v1/feeds/by-name?medium=publisher&include=link_facts`, over the same
  feed. A `feed` row and a `track` row give none of them. Without the
  include, a `publisher` row gives none of them. ADR 0076 section 3.

- **Authentication:** None

**Query parameters:**

| Parameter | Type | Default | Description |
|-----------|------|---------|-------------|
| `q` | string | none | Search words and phrases. A hit contains each word. The last word also matches as the start of a word, unless it is in double quotes. `q` has no operator or column filter. A request with no word in `q` needs one positive filter or one exclusion, and gives the rows newest first. Otherwise it gives 400 |
| `type` | string | feed/track | Filter by entity type: `feed`, `track`, `publisher` or `person` |
| `not_explicit` | `true` | none | Remove explicit rows of type `feed`, `track`, `publisher` or `person` (ADR 0135) |
| `npub` | string | none | The stored `nostr_npub` value with the same characters. Type `person` |
| `website` | string | none | Stored website link. The node ignores `http` or `https` and one trailing `/`. Type `person` |
| `limit` | i64 | 20 | Max results (capped at 100) |
| `cursor` | string | none | Keyset pagination cursor. A cursor of a search with `q` gives 400 on a search with no `q`, and the reverse |
| `include` | string | none | Comma-separated include list. Supports `link_facts` |
| `sort` | string | `relevance` with a word in `q`, `date` with no word | `relevance`, `name` or `date`. See the section on `sort` and `reverse` |
| `reverse` | boolean | `false` | `true` reverses `name` and `date`. `relevance` cannot reverse |
| `medium` | list | The main medium of the group of the path | Comma-separated `music` and `musicL` on the music path, or `podcast` and `podcastL` on the podcast path. It selects feed rows. With no `type`, track rows stay in the results. `type=track`, `type=publisher` and `type=person` give `400`. A playlist hit has `entity_type = "feed"` (ADR 0094) |
| `artist` | text | none | Each word and phrase must be in the artist. Types `feed`, `track` and `publisher` |
| `title` | text | none | Each word and phrase must be in the title. On a track, each word and phrase can be in the title of the track or in the title of its feed, but a phrase in double quotes must be in one title. Types `feed`, `track` and `publisher` |
| `release` | text | none | Each word and phrase must be in the title of the feed. Types `feed` and `track`. No filter now reads only the title of the track |
| `not_artist`, `not_title`, `not_release` | text | none | Remove each row that matches the value, in the field of the positive parameter. `not_title` on a track removes it by its own title and by the title of its feed |
| `not_q` | text | none | Remove each row that has each word and phrase in `name`, `title` or `description` |
| `kind` | list | none | Release kinds of the feed: `album`, `ep`, `single` and `unknown`, with commas. The kinds are an OR. Types `feed` and `track` |
| `tracks`, `min_tracks`, `max_tracks` | integer | none | Track count of the feed, from 0. Each limit is included. Types `feed` and `track` |
| `not_tracks` | integer | none | Remove each row whose feed has this track count, from 0. The node stores an unknown count as 0, so `not_tracks=1` keeps a feed with no known count. Types `feed` and `track` |
| `after`, `before` | date | none | A day as `YYYY-MM-DD` in UTC. Types `feed` and `track` |
| `min_duration`, `max_duration` | integer | none | Duration of a track in seconds, from 0. Each limit is included. Type `track` |
| `host` | host | none | The host of the feed URL, or a subdomain of it. `wavlake.com` matches `feeds.wavlake.com` and not `notwavlake.com`. Types `feed`, `track` and `publisher` |
| `not_host` | host | none | Remove each row whose feed host matches the value. A feed with no host stays. Types `feed`, `track` and `publisher` |
| `role` | token | none | Keep publisher feeds with the token in their role set. Type `publisher` only |
| `not_role` | token | none | Remove publisher feeds with the token in their role set. Multiple values are permitted. Type `publisher` only |
| `agreed_role_other_than` | token | none | Keep publisher feeds whose `agreed_roles` holds a minimum of one token that is not the value. Type `publisher` only (ADR 0133) |

The role set holds `stated_rels`, plus `curator` for a confirmed playlist link with `curator` on both sides (ADR 0124).
Each value must normalize to one role token with ADR 0049 section 6.
A feed with no role set does not match `role`, and `not_role` keeps it.
The artist list copy can lag writes by 30 seconds, plus one second and one build time (ADR 0119).
The capability `search_role_filter` names `role` and `not_role`.
`agreed_role_other_than=artist` keeps a feed with `agreed_roles` `["label"]`, `["studio"]` or `["artist", "label"]`.
It removes a feed with `["artist"]` or `[]`.
The field reads `agreed_roles` only, so the `curator` token of a playlist link does not count.
`search_filters` and `list_filters` list the field (ADR 0133).

**Prefix match (ADR 0086):**

- `q=jsmo` matches `jSmovie`, and `q=night dr` needs the whole word `night` and a
  word that starts with `dr`. `q="jsmo"` matches only the whole word.
- A hit with the whole word has the `rank` that it has with `q="jsmo"`. Each other
  hit has its BM25 score.
- A filter and an exclusion match whole words.

**Order of the hits with `sort=relevance` (ADR 0087):**

The node puts each hit in the first group that matches. Each rule applies to each
type.

1. All words of `q` are in the title, or all words of `q` are in the artist name.
2. All words of `q` are in the title and the artist name together.
3. Each other hit. This includes a match in the description.

In each group, a hit with the whole words comes before a hit by prefix. The score
and the quality weight then give the sequence.

The sequence of the rows is the order. `rank` is the BM25 score with no group and
no quality weight, so it is 0 or less, and it does not give the order. Do not sort
the rows by `rank`.

**Filters (ADR 0080 sections 2 to 4):**

- A text filter has words and phrases with the rules of `q`. A filter matches
  whole words. `artist=jsmo` does not match `jSmovie`. A filter selects rows
  and does not change `rank`.
- On a `track`, `artist` reads the track artist, and `release` reads the title
  of the feed of the track. On a `publisher`, `artist` and `title` read the
  publisher title.
- A value filter (ADR 0080 section 2) reads the stored feed of the hit, or the
  stored track of a `track` hit. `kind` reads the kind of the feed. The ingest
  sets `unknown` as the kind of each feed now, so `kind=unknown` matches each
  feed. `unknown` also matches a feed with no kind.
- `after` and `before` read the newest item date of a feed and the date of a
  track. `after` matches from 00:00:00 of its day. `before` matches to 23:59:59
  of its day. A row with no date, or a track with no duration, does not match.
- A value filter selects rows and does not change `rank`. A limit that is
  later or larger than its pair, for example `after` later than `before`,
  gives `200` with no rows.
- `host` and `not_host` read the host of the `feed_url` of the feed (ADR 0080
  section 5). The value is a host name or an address, with no scheme, path,
  port or user. A track reads the host of its feed. The case and a trailing
  dot do not matter. A feed whose URL has no host does not match `host`, and
  `not_host` keeps it.
- A positive filter cannot repeat. Each `not_` parameter except `not_explicit`
  can repeat, and each value is one exclusion. A request has at most 10
  exclusions.
- `not_explicit` cannot repeat and is not an exclusion (ADR 0135 section 4).
- A request with no `type` accepts a filter only when `type=feed` and
  `type=track` each apply it.
- A search with no `medium` reads no playlist row. `medium=musicL` selects
  playlist rows. With no `type`, it also keeps track rows.
- A playlist row follows the feed rules for text filters, value filters, host,
  quality and sort. `min_tracks=1` removes a playlist row.
- A parameter that the node does not know gives `400`. Remove an extra
  parameter, for example a cache key, from the request.
- A request with no word in `q`, no positive filter and no exclusion gives
  `missing_positive_term`. A positive filter is any filter that is not a `not_`
  parameter and not `medium`. `medium` and `not_explicit` are not exclusions
  (ADR 0123 section 1 and ADR 0135 section 4). A repeated `medium` gives `invalid_filter`
  (ADR 0100 item 9).

**A search with no `q` (ADR 0080 section 6):**

- A request with no word and no phrase in `q`, and one or more positive
  filters or exclusions, gives the rows of the index that match. A request
  with only exclusions, for example `not_host=wavlake.com`, gives each other
  row of its type (ADR 0123 section 1, capability `search_exclusion_only`). The rules of the index and
  of each filter do not change.
- The rows are newest first. The date of a `feed` row and of a `publisher` row
  is the newest item date of the feed. The date of a `track` row is its
  `pub_date`. A request with no `type` gives feeds and tracks in one list.
- A row with no date comes after each row with a date. Rows with the same date,
  or with no date, come in rowid order. Most publisher feeds have no date, so a
  search of `type=publisher` gives most of them in rowid order.
- `rank` is 0 on each row.
- The cursor holds the date and the rowid. It is valid only for a search with no
  `q`. A cursor of a search with `q` gives `400` with `invalid cursor format`
  on a search with no `q`, and the reverse.

**`sort` and `reverse` (ADR 0084):**

- `sort=relevance` is the rank order of a search with a word, and it is the
  default with a word in `q`. It needs a word in `q`.
- `sort=name` is A to Z by the order key of the title (ADR 0090), with the
  `#` group first. A
  `feed` row and a `publisher` row use the sort key of the feed. A `track` row
  uses `tracks.title_sort`. A request with no `type` merges feeds and tracks by
  this key.
- `sort=date` is newest first. A `feed` row and a `publisher` row use
  `newest_item_at`. A `track` row uses `pub_date`. It is the default with no
  word in `q`. Most publisher feeds have no date, so `type=publisher` gives
  most of them in rowid order.
- `reverse=true` gives Z to A for `name`, and oldest first for `date`. The tie
  key is `rowid`, and it follows the direction. A request with no word, with
  `reverse=true` and no `sort` gives `date`, oldest first.
- A row with no key comes last in both directions.
- `sort` and `reverse` select the order only. A filter never changes `rank`.
  With a word, `rank` keeps its value on each sort. With no word, `rank` is 0.
- With `sort=name`, each row gives `sort_name`. With `sort=date`, each row gives
  `sort_date`, and a row with no date gives none. A request that sends no
  `sort` gives neither field, also when its default sort is `date`.
- `reverse` accepts only `true` and `false`. A different value gives `400` with the
  code `unsupported_sort` and `filter` set to `reverse`.
- The cursor holds its sort and its direction. A cursor with another sort or
  another direction than the request gives `400`. The rank cursor and the `d`
  cursor stay valid for the default sort, with the usual direction. Another
  request gives a cursor that starts with `s.`, then an opaque value. Treat
  each cursor as opaque.
- With no index, each page of `sort=name` or `sort=date` reads and sorts its
  matching rows again. Use `relevance` for a live search.

A `400` for a filter has this body. `filter` gives the name of the parameter,
and is absent for `missing_positive_term`.

```json
{"error": "release is not supported for type=publisher", "code": "unsupported_filter", "filter": "release"}
```

| Code | Cause |
|------|-------|
| `unsupported_filter` | The type of the request does not apply the filter, or the node does not know the parameter |
| `invalid_filter` | A positive filter repeats, a value has no word or is not in its form, or the request has more than 10 exclusions |
| `missing_positive_term` | The request has no word and no phrase in `q`, no positive filter and no exclusion |
| `unsupported_sort` | `sort` is not `relevance`, `name` or `date`, or `reverse` is not `true` or `false` |
| `relevance_needs_word` | `sort=relevance` and `q` has no word |
| `relevance_cannot_reverse` | `reverse=true` and the sort is `relevance`, also by default |

The checks of ADR 0080 section 4 run first. So a request with no word, no
positive filter and no exclusion gives `missing_positive_term`, whatever its
`sort`.

**Response (`200 OK`):**

```json
{
  "data": [
    {
      "entity_type": "feed",
      "explicit": false,
      "entity_id": "feed-guid",
      "rank": -1.2,
      "quality_score": 10,
      "title": "Album Title",
      "feed_image_url": "https://example.com/cover.jpg",
      "release_artist": "Artist Name",
      "release_artist_source": "itunes_author",
      "episode_count": 12
    },
    {
      "entity_type": "track",
      "explicit": true,
      "entity_id": "track-guid",
      "feed_guid": "feed-guid",
      "href": "/v1/feeds/feed-guid/tracks/track-guid",
      "rank": -1.5,
      "quality_score": 0,
      "title": "Track Title",
      "feed_title": "Album Title",
      "track_image_url": null,
      "feed_image_url": "https://example.com/cover.jpg",
      "pub_date": 1710288000,
      "track_artist": "Artist Name",
      "duration_secs": 240
    },
    {
      "entity_type": "publisher",
      "explicit": false,
      "entity_id": "publisher-feed-guid",
      "rank": -1.1,
      "quality_score": 0,
      "title": "Publisher Name",
      "two_way_link_count": 3,
      "one_way_link_count": 1,
      "cover_image_urls": ["https://example.com/album-one.jpg"],
      "stated_rels": ["label"],
      "agreed_roles": ["label"],
      "confirmed_release_artists": ["Artist Name"],
      "first_named_count": 2
    }
  ],
  "pagination": { "cursor": "cursor-token", "has_more": true },
  "meta": { "api_version": "v1", "node_pubkey": "..." }
}
```

The last row needs `type=publisher&include=link_facts`.

| Code | Meaning |
|------|---------|
| 200  | Success |
| 400  | `q` has no word and the request has no positive filter and no exclusion, or a parameter is not valid |

---

### GET /v1/node/capabilities

`list_filters` maps each list route to its row types and accepted shared field names (ADR 0126 item 61).
The route keys are `feeds/recent`, `feeds/by-name`, `feeds/playlist-publishers`,
`artist-names`, `live-items`, `recent-tracks`, and `tracks`.
For `medium=all` or `medium=person` on the two feed lists, read the `feed` entry
to find `not_explicit`.
The artist list gives only the fields that the two row types apply.
A client sends shared list filters only when this map lists them.

Returns the node's capabilities, supported entity types, and valid `include`
parameters. `entity_types` lists each value of the `type` parameter of
`GET /v1/search`. `publisher` is the type of a publisher feed in the search
index (ADR 0071 section 5).

- **Authentication:** None

**Response (`200 OK`):**

```json
{
  "api_version": "v1",
  "node_pubkey": "hex-pubkey",
  "source": { "url": "https://github.com/InTheMorning/stophammer", "license": "AGPL-3.0-only", "version": "0.26.0", "git_revision": "a1b2c3d" },
  "medium_groups": ["music", "podcast"],
  "feed_problem_kinds": ["waiting_link", "non_web_url", "move_refused", "live_item_dropped", "video_enclosure", "ingest_warning", "source_gone", "source_refused", "incorrect_date"],
  "capabilities": ["query", "search", "sync", "push", "name_lists", "sort", "feed_by_url", "artist_newest", "artist_role_filter", "publisher_row_date", "publisher_row_release_date", "artist_row_release_artist", "release_track_counts", "search_feed_summary", "playlist_links", "search_medium", "search_exclusion_only", "host_list", "search_role_filter", "track_batch", "recent_tracks", "person_feeds", "feed_problems", "podcast_plays"],
  "entity_types": ["feed", "track", "publisher", "person"],
  "include_params": {
    "feed": ["tracks", "payment_routes", "value_blocks", "source_links", "source_ids", "source_contributors", "source_platforms", "source_release_claims", "remote_items", "podroll", "publisher", "credit_links", "podcast_plays"],
    "track": ["payment_routes", "value_blocks", "value_time_splits", "local_value_time_splits", "source_links", "source_ids", "source_contributors", "source_release_claims", "source_enclosures", "source_transcripts", "remote_items", "publisher", "podcast_plays"],
    "track_list": ["podcast_plays"],
    "feed_list": ["link_facts", "named_feeds"],
    "artist_list": ["link_facts"],
    "search": ["link_facts"]
  },
  "list_filters": {
    "feeds/recent": {"feed": ["not_explicit", "artist", "..."], "publisher": ["not_explicit", "artist", "..."]},
    "feeds/by-name": {"feed": ["not_explicit", "..."], "publisher": ["not_explicit", "..."]},
    "feeds/playlist-publishers": {"publisher": ["not_explicit", "..."]},
    "artist-names": {"feed": ["not_explicit", "..."], "publisher": ["not_explicit", "..."]},
    "live-items": {"feed": ["not_explicit", "..."]},
    "recent-tracks": {"track": ["not_explicit", "..."]},
    "tracks": {"track": ["not_explicit"]}
  },
  "search_filters": {
    "feed": ["not_explicit", "artist", "not_artist", "title", "not_title", "release", "not_release", "not_q", "kind", "tracks", "min_tracks", "max_tracks", "not_tracks", "after", "before", "host", "not_host"],
    "track": ["not_explicit", "artist", "not_artist", "title", "not_title", "release", "not_release", "not_q", "kind", "tracks", "min_tracks", "max_tracks", "not_tracks", "after", "before", "min_duration", "max_duration", "host", "not_host"],
    "publisher": ["not_explicit", "artist", "not_artist", "title", "not_title", "not_q", "host", "not_host", "role", "not_role", "agreed_role_other_than"],
    "person": ["not_explicit", "npub", "website"]
  }
}
```

`source` gives the source of the running build: `url`, `license`, `version` and
`git_revision`, which can be `null` (ADR 0131 §1).

`feed_list` gives the include names of `GET /v1/feeds/recent` (ADR 0068).

`search` gives the include names of `GET /v1/search` (ADR 0076 section 3).

`search_filters` gives the filter names of `GET /v1/search` for each type (ADR
0080 section 7). The handler and this list read one table.

`name_lists` marks `GET /v1/feeds/by-name` and `GET /v1/artist-names` (ADR
0070 section 6).

`sort` marks the parameter `reverse` on the three list routes and the
parameters `sort` and `reverse` on `GET /v1/search` (ADR 0084 section 11). A
node with no `sort` ignores `reverse` on a list route.

`artist_newest` marks `artist_key` on `GET /v1/feeds/recent`, and `sort` with
the field `newest_release_at` on `GET /v1/artist-names` (ADR 0089 section 3). A
node with no `artist_newest` ignores both parameters: it gives every release, or
the name sequence.

`artist_role_filter` marks `stated_rel` and `two_way_links` on
`GET /v1/artist-names` (ADR 0091 section 3). A node with no such flag ignores
both parameters, and gives each row.

`publisher_row_date` marks `newest_item_at` on each `include=publisher` row of
`GET /v1/feeds/{guid}` (ADR 0091 section 3).

`publisher_row_release_date` marks `remote_release_date` on the same rows
(ADR 0126 item 49). A node with no such flag does not give the field.

`artist_row_release_artist` marks `release_artist` and `release_artist_source`
on each `publisher` row of `GET /v1/artist-names` with `include=link_facts`
(ADR 0091 section 1a).

`release_track_counts` marks the field `release_track_counts` on each row with
`two_way_link_count`, and on each `name` row of `GET /v1/artist-names` (ADR 0092
section 2).

`search_feed_summary` marks `medium`, `release_kind` and `newest_item_at` on
each feed and publisher hit of `GET /v1/search` (ADR 0094 sections 2 and 3).

`search_medium` marks the `medium` parameter of `GET /v1/search` (ADR 0094
section 4). A client sends `medium` only when the node lists `search_medium`.

`search_exclusion_only` marks a request of `GET /v1/search` with only
exclusions (ADR 0123 section 1). A node with no such name gives
`missing_positive_term` for that request.

`host_list` marks `GET /v1/hosts` (ADR 0123 section 2). A node with no such
name gives `404` for the route.

`track_batch` marks `POST /v1/track-batch` (ADR 0127 section 5).
`recent_tracks` marks `GET /v1/recent-tracks` (ADR 0128 section 7).
`feed_problems` marks `GET /v1/feed-problems` (ADR 0129 section 1).
`feed_problem_kinds` gives the known problem kinds. A client ignores a kind that it does not know.

The `podcast_plays` value means that the node serves this read. The music path includes this value only when the node holds `podcast` (ADR 0115 section 3).

The `feed` and `track` entries name the include on feed and track reads.
The `track_list` entry gives include names for `GET /v1/tracks` and `GET /v1/recent-tracks`.

`feed_by_url` marks `GET /v1/feeds/by-url` (ADR 0088 section 4). A node with no
`feed_by_url` answers that path as a feed read of the GUID `by-url`, which gives
`404`.

`publisher_text` on a track read is source-first publisher text. A track
inherits the field from its parent feed at ingest. ADR 0035 and ADR 0049
section 5 own this rule.

A track read also carries `feed_title`, `release_artist`, and
`release_artist_source`, copied from the parent feed at read time.

---

### GET /v1/peers

Lists all known peer nodes from the `peer_nodes` table.

- **Authentication:** None

**Response (`200 OK`):**

```json
[
  {
    "node_pubkey": "hex-pubkey",
    "node_url": "http://community:8008/sync/push",
    "last_push_at": 1710288000
  }
]
```

---

## 8. Queries -- Publishers

Publisher queries group feeds and tracks by stored `publisher_text`. This is a
source-first publisher facet, not canonical artist identity.

### GET /v1/publishers

Lists non-empty publisher text values with feed and track counts.

- **Authentication:** None

**Query parameters:**

| Parameter | Type | Default | Description |
|-----------|------|---------|-------------|
| `q` | string | empty | Optional substring filter. `%` and `_` are escaped before the SQL `LIKE` match. |
| `limit` | i64 | 20 | Max publishers returned (clamped to 1--100) |
| `case_sensitive` | bool | `false` | Set to `true` to match publisher text case-sensitively. |

**Response (`200 OK`):**

```json
{
  "data": [
    {
      "publisher_text": "Wavlake",
      "feed_count": 42,
      "track_count": 500
    }
  ],
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

`has_more` is `true` when more publishers pass the filter than `limit`. This
route gives no cursor.

### GET /v1/publishers/{publisher}

Returns feeds and tracks whose stored publisher text contains the path
parameter. Matching is partial (substring); case-insensitive by default.

- **Authentication:** None

**Query parameters:**

| Parameter | Type | Default | Description |
|-----------|------|---------|-------------|
| `limit` | i64 | 50 | Max feeds and max tracks returned (clamped to 1--200) |
| `case_sensitive` | bool | `false` | Set to `true` to match publisher text case-sensitively. |

**Response (`200 OK`):**

```json
{
  "data": {
    "publisher_text": "Wavlake",
    "feeds": [
      {
        "feed_guid": "feed-guid",
        "feed_url": "https://example.com/feed.xml",
        "title": "Feed Title",
        "image_url": "https://example.com/cover.jpg",
        "episode_count": 12,
        "raw_medium": "music"
      }
    ],
    "tracks": [
      {
        "track_guid": "track-guid",
        "feed_guid": "feed-guid",
        "title": "Track Title",
        "image_url": "https://example.com/track.jpg",
        "duration_secs": 240,
        "track_number": 1,
        "track_image_url": "https://example.com/track.jpg",
        "feed_image_url": "https://example.com/cover.jpg"
      }
    ]
  },
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

### GET /v1/publisher-links/stats

Gives the number of listed publisher links of the path, by resolution. A
listed link is an item of a publisher feed with a held target feed in the group
of the path (ADR 0110 section 7.6). The `medium` attribute of the item has no
effect. An item with no held target is not a listed link. ADR 0049 section 8
owns this endpoint.

- **Authentication:** None

**Response (`200 OK`):**

```json
{
  "data": {
    "listed_links": 35,
    "resolved_by_guid": 10,
    "resolved_by_feed_url": 25,
    "unresolved": 0
  },
  "pagination": { "cursor": null, "has_more": false },
  "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" }
}
```

`listed_links` is the sum of `resolved_by_guid`, `resolved_by_feed_url` and
`unresolved`. `unresolved` is always 0, because an item with no held target is
in no group and is not a listed link. The `refresh` pass of the crawler reads
this endpoint after each run.

---

## 9. Mutations -- PATCH

PATCH endpoints use RFC 7396 JSON Merge Patch semantics. ADR 0056 removed
the public proof flow, so each one needs the admin token.

### PATCH /v1/feeds/{guid}

Updates a feed's mutable fields. Currently supports `feed_url` only. A
`feed_url` change is a relocation (ADR 0058 section 5): the node also clears
`last_build_date`, `declared_self_url` and `declared_new_feed_url`, in the
same transaction, and needs a `reason`.

- **Authentication:** Admin token (`X-Admin-Token`)
- **Available on:** Primary only

**Request body:**

```json
{
  "feed_url": "https://new-feed-url.example.com/feed.xml",
  "reason": "confirmed move to the new host"
}
```

`reason` is required with `feed_url`, and must not be empty after trim.

**Response:** `204 No Content` on success. Emits a `FeedUpserted` event, with
`reason` in its payload, and fans out to peers. A body with no `feed_url`
changes nothing and emits no event.

`declared_self_url` is local to the primary. It is not a field of the `Feed`
model. The `FeedUpserted` event does not carry it. A community node does not
clear its own copy of this column — it has none.

| Code | Meaning |
|------|---------|
| 204  | Updated |
| 400  | Missing `reason` when `feed_url` is given, or an empty `reason` after trim |
| 403  | Missing or invalid admin token |
| 404  | Feed not found |
| 409  | Another record already holds `feed_url` as its own source URL |

---

### PATCH /v1/tracks/{guid}

Compatibility mutation by raw `track_guid`. If exactly one track matches, the
update proceeds as before. If multiple feeds publish the same `track_guid`, the
endpoint returns `409 Conflict` with canonical feed-scoped URLs for the caller
to retry.

- **Authentication:** Admin token (`X-Admin-Token`)
- **Available on:** Primary only

**Request body:**

```json
{
  "enclosure_url": "https://new-cdn.example.com/track.mp3"
}
```

**Response:** `204 No Content` on success. Emits a `TrackUpserted` event and fans out to peers. A body with no `enclosure_url` changes nothing and emits no event.

| Code | Meaning |
|------|---------|
| 204  | Updated |
| 403  | Missing or invalid admin token |
| 404  | Track not found |
| 409  | `track_guid` is ambiguous across feeds; retry with the canonical feed-scoped route |

---

### PATCH /v1/feeds/{guid}/tracks/{track_guid}

Canonical mutation route for a track scoped by parent `feed_guid` and raw
source `track_guid`. Currently supports `enclosure_url` only.

- **Authentication:** Admin token (`X-Admin-Token`)
- **Available on:** Primary only

**Request body:** same as `PATCH /v1/tracks/{guid}`.

**Response:** `204 No Content` on success. Emits a `TrackUpserted` event and fans out to peers. A body with no `enclosure_url` changes nothing and emits no event.

| Code | Meaning |
|------|---------|
| 204  | Updated |
| 403  | Missing or invalid admin token |
| 404  | Track not found in this feed |

---

## 10. Admin and Diagnostics

Write-side mutation endpoints accept `X-Admin-Token` where documented. The
token is compared in constant time (SHA-256 hash comparison via
`subtle::ConstantTimeEq`).

If `ADMIN_TOKEN` is not configured on the node, `X-Admin-Token` authentication
returns `403`.

---

### Retired Resolver/Review Endpoints

The resolver status endpoint plus the review and diagnostics endpoints were
removed during Phase 1 resolver retirement. They no longer exist in the
runtime API.

The old admin artist merge and alias endpoints are also retired for the
source-first Phase 3 API. Artist-level canonical admin workflows are deferred
until there is an explicit artist claim/link model.

### DELETE /v1/feeds/{guid}

Retires a feed, cascade-deleting all its tracks, payment routes, and search index entries. Emits a `FeedRetired` event.

In the same transaction, this also blocks the feed GUID and the stored feed URL (ADR 0053 section 1). Each new block carries the reason `retired`. The route signs one `FeedBlocked` event for each new block. A pair with a block writes nothing more and signs no new event.

- **Authentication:** Admin token (`X-Admin-Token`)
- **Available on:** Primary only

**Query parameters:**

| Parameter | Type | Default | Description |
|-----------|------|---------|-------------|
| `block` | boolean | `true` | When `false`, retires with no block. The primary then keeps a hold on the GUID for the stored feed URL (ADR 0079 section 1) |
| `block_except_group` | string | none | `music` or `podcast`. The two block rows let this group pass (ADR 0113). Needs `block=true` |

**Response:** `204 No Content`

| Code | Meaning |
|------|---------|
| 204  | Feed retired |
| 400  | `block_except_group` is not `music` or `podcast`, or `block_except_group` is sent with `block=false` |
| 403  | Missing or invalid admin token |
| 404  | Feed not found |

---

### DELETE /v1/feeds/{guid}/tracks/{track_guid}

Removes a single track from a feed. Emits a `TrackRemoved` event.

- **Authentication:** Admin token (`X-Admin-Token`)
- **Available on:** Primary only

**Response:** `204 No Content`

| Code | Meaning |
|------|---------|
| 204  | Track removed |
| 403  | Missing or invalid admin token |
| 404  | Track not found, or track does not belong to the specified feed |

---

### POST /v1/blocks

Blocks one feed GUID or one exact feed URL from ingest (ADR 0053 section 1).
Signs one `FeedBlocked` event.

- **Authentication:** Admin token only (`X-Admin-Token`)
- **Available on:** Primary only

**Request body:**

```json
{
  "kind": "guid",
  "value": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
  "reason": "reported as spam"
}
```

| Field | Type | Description |
|-------|------|-------------|
| `kind` | string | `guid` or `url` |
| `value` | string | The GUID or the URL to block |
| `reason` | string | Why the operator blocked this value |
| `allowed_group` | string, optional | `music` or `podcast`. The row lets this group pass (ADR 0113) |

**Response (`201 Created`):** the new row.

```json
{
  "block_id": "uuid",
  "kind": "guid",
  "value": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
  "reason": "reported as spam",
  "blocked_at": 1710288000,
  "allowed_group": "music"
}
```

The response row can include `allowed_group`. The field is missing when the row has no group.

| Code | Meaning |
|------|---------|
| 201  | Block created |
| 400  | Empty `value` or empty `reason` after trim, or an unknown `allowed_group` |
| 403  | Missing or invalid admin token |
| 409  | The `kind` and `value` pair already has a block. The body carries `block_id` |

---

### GET /v1/blocks

Lists every block row, in `blocked_at` order.

- **Authentication:** Admin token only (`X-Admin-Token`)
- **Available on:** Primary only

**Response (`200 OK`):**

```json
{
  "blocks": [
    {
      "block_id": "uuid",
      "kind": "guid",
      "value": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
      "reason": "reported as spam",
      "blocked_at": 1710288000,
      "allowed_group": "music"
    }
  ]
}
```

Each response row can include `allowed_group`. The field is missing when the row has no group.

| Code | Meaning |
|------|---------|
| 200  | Block rows |
| 403  | Missing or invalid admin token |

---

### DELETE /v1/blocks/{block_id}

Removes a block row. Signs one `FeedUnblocked` event.

- **Authentication:** Admin token only (`X-Admin-Token`)
- **Available on:** Primary only

**Response:** `204 No Content`

| Code | Meaning |
|------|---------|
| 204  | Block removed |
| 403  | Missing or invalid admin token |
| 404  | Block not found |

---

### DELETE /v1/retired-source-holds/{guid}

Releases the active hold of one retired GUID (ADR 0079 section 3). The release
keeps the row and sets its release time. After the release, a submission of the
GUID from a different URL is admitted as a new feed. The GUID is compared in
lower case. The release signs no event, because the table is local to the
primary.

- **Authentication:** Admin token only (`X-Admin-Token`)
- **Available on:** Primary only

**Response:** `204 No Content`

| Code | Meaning |
|------|---------|
| 204  | Hold released |
| 403  | Missing or invalid admin token |
| 404  | No active hold for this GUID |

---

### POST /v1/feeds/{guid}/copies/resolve

The operator resolves an open copy of a feed (ADR 0058 section 4).

- **Authentication:** Admin token only (`X-Admin-Token`)
- **Available on:** Primary only

**Request body:**

```json
{
  "url": "https://mirror.example.com/feed.xml",
  "decision": "keep_source",
  "reason": "confirmed this is an impersonation; keeping the held record"
}
```

| Field | Type | Description |
|-------|------|-------------|
| `url` | string | The URL of the `feed_copies` row to resolve |
| `decision` | string | `keep_source` or `relocate` |
| `reason` | string | Why the operator picked this decision |

`keep_source` signs one `FeedCopyResolved` event. It carries the row's
current `summary_digest` and `remote_items_digest`. The record does not change.

`relocate` calls the relocation of `PATCH /v1/feeds/{guid}`, with the row's
own URL. This clears `last_build_date`, `declared_self_url` and
`declared_new_feed_url`, and signs one `FeedUpserted` event. It then signs one `FeedCopyResolved` event, in the
same transaction.

A resolution holds while the row's `summary_digest` stays the same, and while
its list digest matches the list of the row. When the copy changes, the row
opens again (ADR 0058 section 4).

**Response (`200 OK`):**

```json
{
  "event_ids": ["uuid-1", "uuid-2"]
}
```

`event_ids` has one entry for `keep_source`. It has two entries for
`relocate`: the `FeedUpserted` event, then the `FeedCopyResolved` event.

| Code | Meaning |
|------|---------|
| 200  | Resolution applied |
| 400  | Empty `reason`, or `decision` is not `keep_source` or `relocate` |
| 403  | Missing or invalid admin token |
| 404  | Feed not found, or it has no `feed_copies` row at that `url` |
| 409  | `decision` is `relocate`, and another record already holds `url` as its own source URL |

ADR 0058 section 4 owns four checks for the operator, before a `relocate`:

1. The new URL declares the same `podcast:guid` now. The operator fetches
   it.
2. No other record has the new URL as its own source URL.
3. Signs of a move back this up: a redirect or `itunes:new-feed-url` at the
   first URL, the self link of the new URL, `guid_origin`, and the first
   time the node saw each URL.
4. The payment recipients of the new URL belong to the same artist. The
   operator gets this fact from the artist, through a channel the requester
   does not control.

When a check fails, the operator picks `keep_source`. This decision changes
no payment route.

---


---

## 11. Event Types

Events are the atomic unit of replication. Each event is ed25519-signed by the primary node.
The signature covers `event_id`, `event_type`, `payload_json`, `subject_guid`,
`created_at`, and `seq`.

| Event Type | Subject GUID | Description |
|------------|-------------|-------------|
| `feed_upserted` | feed_guid | Feed created or metadata updated |
| `feed_retired` | feed_guid | Feed permanently removed |
| `track_upserted` | track_guid | Track created or metadata/routes changed |
| `track_removed` | track_guid | Track deleted from a feed |
| `artist_upserted` | artist_id | Artist created or display name changed. The log holds this event only before release 0.3.0 (ADR 0034 §11). A node applies nothing for it. |
| `routes_replaced` | track_guid | Track payment routes atomically replaced |
| `artist_merged` | target_artist_id | Two artists merged. No code emits this event. The log holds it only before release 0.3.0 (ADR 0034 §11). A node applies nothing for it. |
| `artist_credit_created` | artist_id | Multi-artist credit created. The log holds this event only before release 0.3.0 (ADR 0034 §11). A node applies nothing for it. |
| `feed_routes_replaced` | feed_guid | Feed-level payment routes replaced |
| `feed_remote_items_replaced` | feed_guid | Feed-level `podcast:remoteItem` snapshot replaced |
| `track_remote_items_replaced` | track_guid | Track-level `podcast:remoteItem` snapshot replaced |
| `feed_list_value_replaced` | feed_guid | The list values of a `musicL` feed replaced |
| `live_events_replaced` | feed_guid | Feed-level live-item snapshot replaced |
| `source_contributor_claims_replaced` | feed_guid | Feed-level staged contributor claims replaced |
| `source_entity_ids_replaced` | feed_guid | Feed-level staged entity IDs replaced |
| `source_entity_links_replaced` | feed_guid | Feed-level staged entity links replaced |
| `source_release_claims_replaced` | feed_guid | Feed-level staged release claims replaced |
| `source_item_enclosures_replaced` | feed_guid | Feed-level staged item enclosure snapshot replaced |
| `source_item_transcripts_replaced` | feed_guid | Feed-level staged item transcript snapshot replaced |
| `source_platform_claims_replaced` | feed_guid | Feed-level staged platform claims replaced |
| `feed_url_observed` | feed_guid | A URL gave this `podcast:guid` |
| `feed_blocked` | block_id | A feed GUID or URL was blocked from ingest |
| `feed_unblocked` | block_id | A blocked feed GUID or URL was unblocked |
| `feed_copy_observed` | feed_guid | A new or changed summary of a feed copy at a URL that is not the source (ADR 0058) |
| `feed_copy_resolved` | feed_guid | The operator resolved a feed copy with `keep_source` or `relocate` (ADR 0058) |
| `feed_guid_changed` | new_guid | A feed changed its GUID in place (ADR 0106 section 5) |
| `feed_guid_change_observed` | old_guid | Historical pending-change event. The node applies no change (ADR 0106 section 5) |
| `feed_guid_change_decided` | old_guid | Historical decision event. The node applies no change (ADR 0106 section 5) |
| `feed_guid_superseded` | old_guid | Historical event for an earlier GUID change (ADR 0052 section 5) |

---

## Authentication Summary

| Method | Header / Field | Used By |
|--------|---------------|---------|
| Crawl token | `crawl_token` in request body | `POST /ingest/feed`, `PUT /ingest/admission/*` |
| Sync token | `X-Sync-Token` header | `GET /sync/events`, `GET /sync/peers`, `POST /sync/register`, `POST /sync/reconcile` |
| Admin token | `X-Admin-Token` header | `DELETE /v1/feeds/*`, `DELETE /v1/feeds/*/tracks/*`, `PATCH /v1/feeds/*`, `PATCH /v1/tracks/*`, `PATCH /v1/feeds/*/tracks/*`, `POST /v1/feeds/*/copies/resolve`, `POST /v1/blocks`, `GET /v1/blocks`, `DELETE /v1/blocks/*`, `DELETE /v1/retired-source-holds/*`, `GET /v1/admission/*/unlisted` |

ADR 0056 took the public proof flow offline. Each `PATCH` route and each `DELETE` route in
this table needs the admin token. No route takes a bearer token.
