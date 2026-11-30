# ADR 0114: A Music Podcast Is Admitted By Its Known Songs

## Status
Accepted on 2026-11-29 by the operator. The code is committed, and no
release holds it. The acceptance also decides §4.1 and §5. §10 gives the
operator decisions and the one open measurement.

On 2026-11-29 the orchestrator session asked the stophammer session to write
this record. The orchestrator writes no other proposal. The research note
`musicindex-research/research_notes/aggregation/dj-shows-with-value-time-splits.md`
records the operator choices in its section "Operator choices" (commit
`dbfcfff`).

- Revised: 2026-11-29. The operator decided §10 items 1, 3, 4 and 6.
- Supersedes: ADR 0109. This record restates each live rule of ADR 0109:
  §1.2 and §1.3 in §1, §2.5 in §8, §3 in §2, and §5 in §9. It replaces the
  list admission of ADR 0109 §1.1 and the list mode of ADR 0109 §2.
- Bar: crosses repositories (the node, the crawler and the suite podcast
  search) and opposite choice by mistake (an agent can admit each podcast, or
  use `MEDIUM_ADMISSION_PODCAST=list`).
- Uses:
  - [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md) for the groups,
    the admission rule, the chain and the read path of each group.
  - [ADR 0112](0112-the-podcast-ingest-limits-and-the-push-batches.md) for the
    ingest limits of the group `podcast`.
  - [ADR 0073](0073-a-value-time-split-keeps-both-forms.md) for the two forms
    of a value time split.
  - [ADR 0081](0081-a-daily-pass-reads-the-podcastindex-music-list.md) for the
    `podcastindex` pass.
  - [ADR 0082](0082-a-funding-link-is-a-source-link.md) for the funding link.

## Date
2026-11-29

## Context

### The operator choices

- 2026-11-27: a podcast of the group `podcast` has a value block or a
  `podcast:funding` tag. The group is audio only. The suite searches podcasts
  only in stophammer data, not in Podcast Index (PI).
- 2026-11-28: the group `podcast` uses a rule-based admission. The rule
  examines the value time splits (VTS) of a feed. The curated OPML list of
  ADR 0109 is not the admission method.
- 2026-11-28: the operator approved the rules and the default cutoffs of
  mockup 3, the artifact "Music Podcast Admission". §3 gives them.
- 2026-11-29: the group uses the admission `open` with a verifier in the
  chain. It does not use a third admission type `rule`.

### The sample

On 2026-11-28 `GET /podcasts/bytag?podcast-valueTimeSplit` of PI gave 612
feeds. 504 of them have the PeerTube path `/feeds/videos.xml?videoChannelId=`
or `/feeds/podcast/videos.xml?videoChannelId=`. These feeds have the medium
`video`, and their VTS entries have no `remoteItem`. The mockup judged the
other 108 feeds. Of the 2,901 song feeds that their VTS entries name, the
index knew 2,575.

The research note found that the sum of the VTS `duration` values is not a
safe measure. One episode had 342,508 seconds of songs in 8,874 seconds. The
mockup thus counts songs, not seconds.

### The code of today

- With no `MEDIUM_ADMISSION_PODCAST`, the admission of the group is `open`
  (`src/node_mediums.rs:308`). The admission check runs before the chain, and
  a chain value cannot remove it (ADR 0110 §3.7).
- A verifier gets a read-only database connection (`src/verify.rs:95`).
- The table `value_time_splits` keeps the form, `remote_feed_guid` and
  `remote_item_guid` of each VTS entry (`src/schema.sql:158`). The table
  `tracks` has an index on `track_guid` (`src/schema.sql:91`).
- The crawler mode `podcastindex-tag` reads each page of one PI tag list and
  writes NDJSON. It fetches no feed and sends nothing to the node
  (`stophammer-crawler/src/modes/podcastindex_tag.rs`).
- The crawler selects each medium of an open group for `gossip`, `import`,
  `refresh` and the `podcastindex` pass
  (`stophammer-crawler/src/node_mediums.rs:71`, crawler commit `93634db`).
  Thus with an open group `podcast`, `gossip` and `import` send each podcast
  feed that they find.

## Decision

### 1. Our node holds the group `podcast`

1. Our primary has `NODE_MEDIUMS=music,podcast`. `MEDIUM_ADMISSION_PODCAST`
   stays unset, so the admission is `open`. Each `/v1` answer stays music
   only.
2. The group `podcast` is audio only. ADR 0110 §1 puts `video` in no group. A
   feed with no `podcast:medium` is refused (ADR 0110 §1.4).
3. Podcast clients read `/podcast/v1` on the host of our node (ADR 0110 §6).
4. The node starts only when the chain of an open group `podcast` contains
   `music_podcast`. If not, it stops with a message that names this
   section. Thus a chain edit cannot admit each podcast.

### 2. The chain of the group `podcast`

1. The default of `VERIFIER_CHAIN_PODCAST` is
   `content_hash,feed_guid,podcast_support,music_podcast,enclosure_type`.
2. `podcast_support` accepts a feed when one of these conditions is true:
   - The channel or an item has a valid `podcast:value` block. A valid block
     has a minimum of one recipient with an address and a positive split.
     `podcast_support` calls `validate_routes` of `v4v_payment`
     (`src/verifiers/v4v_payment.rs:102`), which becomes `pub(crate)`. It does
     not copy it.
   - The channel or an item has a `podcast:funding` tag, which is a link with
     `link_type = "funding"` (ADR 0082).
3. `v4v_payment` does not apply to the group `podcast`. It requires a route
   for each item.

### 3. The verifier `music_podcast`

1. **A known song** is a VTS entry of the remote form (ADR 0073) in an item
   of the feed body. One of these conditions must be true:
   - The node holds a feed of the group `music` with the GUID
     `remote_feed_guid`.
   - A track of a held `music` feed has the GUID `remote_item_guid`.

   The verifier reads the entries from the ingest request, not from the
   tables. An item GUID is not unique across feeds (ADR 0040). A match in two
   or more `music` feeds gives one known song, because each match is
   music. The podcast path gives the `remoteItem` GUIDs and does not select a
   track (ADR 0110 §6.6).
2. A VTS entry of the local form does not count. The mockup calls it a
   "directly paid entry".
3. An episode is an item of the feed body. A live item is not an episode.
4. These constants hold the cutoffs:

   | Constant | Value | Meaning |
   |---|---|---|
   | `SHOW_EPISODE_SONGS` | 6 | A music show episode has this number of known songs or more. |
   | `FEED_MIN_SHOW_PART` | 50% | Music show episodes divided by all episodes. |
   | `FEED_MIN_SHOW_EPISODES` | 3 | The minimum number of music show episodes for a whole feed. |
   | `EPISODE_MIN_SONGS` | 3 | A shown episode has this number of known songs or more. |
   | `FEED_MIN_SHOWN_EPISODES` | 1 | The minimum number of shown episodes. |

   A change of a value is a change of this record.
5. The verifier gives one of three results:
   - **Whole feed**: the feed has `FEED_MIN_SHOW_EPISODES` or more music
     show episodes, and their part is `FEED_MIN_SHOW_PART` or more. Each
     episode is shown.
   - **Episodes only**: the feed is not a whole feed, and
     `FEED_MIN_SHOWN_EPISODES` or more episodes have `EPISODE_MIN_SONGS` or
     more known songs. Only those episodes are shown.
   - **Refused**: the verifier gives `Fail`. With no known song, the reason
     is `[music_podcast] no_song`. Else it is
     `[music_podcast] too_few_episodes`.
6. `MUSIC_PODCAST_ALLOW_GUIDS` holds a list of `podcast:guid` values. A feed
   on the list is a whole feed. The other verifiers of the chain also apply.
   Our primary sets `41aace28-8679-5ef1-9958-75cf76c2b5f0` (Into The
   Doerfel-Verse). The band of that show plays its own songs, and these songs
   have no VTS entries.
7. One function calculates the result and the set of shown episodes. The
   verifier and §4 call that function. No second copy of the rule exists.

### 4. A client sees only the shown episodes

1. The node keeps each item of an accepted feed, also a hidden episode.
2. At each accepted ingest of a `podcast` feed, the primary calculates the
   shown episodes with the function of §3.7. The signed event carries the
   result. A community node applies the result and does not calculate it
   (ADR 0004). The task that adds the field names it in the event and in
   `docs/API.md`.
3. Each route of `/podcast/v1`, and `/podcast/v1/search`, gives only the shown
   episodes. A hidden episode gives the answer of an episode that the node
   does not hold.
4. The result changes only at an accepted ingest of the feed. `content_hash`
   refuses a body with the bytes of the last accepted ingest
   (`src/verifiers/content_hash.rs:53`). Thus a crawl with no change of the
   bytes does not calculate the result again. Thus the result changes when
   the feed bytes change, or with `force_reingest`. A change of the group
   `music` alone does not change it. §10.6 gives the open point.

### 5. The `podcastindex` pass reads the VTS list

1. When the node holds an open group `podcast`, the `podcastindex` pass also
   reads each page of `/podcasts/bytag?podcast-valueTimeSplit`. It uses
   `fetch_tag_page` of `podcastindex_api.rs`, which the mode
   `podcastindex-tag` uses.
2. The pass removes each URL with the PeerTube path of the Context.
3. The pass crawls each URL of a feed that the node does not hold. The rules
   of ADR 0081 for a candidate of the music list apply. A failed candidate
   waits 7 days. A refusal with a `[music_podcast]` reason is a failed
   candidate.
4. The pass reads the list at its interval of 3 hours (ADR 0081 §1).

### 6. Other modes find no new podcast feed

1. `gossip` and `import` send a feed of the group `podcast` only when the node
   holds that feed. They send no new `podcast` feed.
2. The crawler variable `DISCOVER_GROUPS` gives the groups for which `gossip`
   and `import` send a new feed. The default is `music`. The `podcastindex`
   pass of §5 does not read it.
3. `refresh` reads the held feeds of each open group, as it does today.

### 7. The PI list is the only source of a new podcast

A podcast that is not on the PI VTS list does not come into the node, except
through `crawl` or `ndjson` that the operator starts. Those two modes do not
change (ADR 0110 §9.5).

### 8. The follow walk does not change

The crawler follows no remote item of a podcast feed. It follows the
`itunes:new-feed-url` of a podcast feed.

### 9. Out of scope

- A podping filter for podcast feeds.
- A podcast client in musicindex-lib.
- A copy of the PI API.

### 10. Operator decisions and open points

1. **The VTS follow.** The crawler can follow the `remoteItem` of each VTS
   entry of a podcast feed to its music feed. This increases the known songs.
   It changes §8. Operator decision of 2026-11-29: the crawler does not
   follow these entries.

   After the first `podcastindex` pass that reads the VTS list, count the
   refused feeds. Also count the VTS entries with a song that the node does
   not hold. A new record can add the follow from these counts. The counts
   are open.
2. **The owner of the allow list.** The operator keeps
   `MUSIC_PODCAST_ALLOW_GUIDS` in the environment file of the primary. A
   different owner or store needs a change of this record.
3. **Musician interviews.** An interview with 3 or more known songs is
   shown, for example "Sunday Brunch" of Plebchain Radio. Operator decision
   of 2026-11-29: the node shows such an episode. No rule identifies an
   interview.
4. **An age rule.** A feed with only old episodes passes as a new feed does.
   Operator decision of 2026-11-29: no age rule.
5. **Directly paid entries.** The mockup could count a local VTS entry as its
   duration divided by a number of minutes. The approved default is off, so
   §3.2 counts none.
6. **A new calculation of the shown episodes.** An accepted podcast feed with
   no new bytes keeps its result when the group `music` grows or a song feed
   retires (§4.4). A refused feed has no stored hash, so the node examines it
   again at each crawl. Most podcast feeds change at each new episode.
   Recommendation: no new pass now. If a result stays old for too long, a
   periodic `refresh` with `FORCE_REINGEST=true` for the held `podcast` feeds
   calculates it again. Operator decision of 2026-11-29: no new pass now.

## Consequences

- Nobody keeps a list of URLs. A new show on the PI VTS list that plays known
  songs comes into the node at the next pass.
- "Known" means that the node holds the song in the group `music`. Thus the
  podcast group grows when the music group grows.
- Each ingest of a podcast feed reads the database once for each VTS entry.
  Mutton, Mead & Music has approximately 2,000 entries.
- A feed with no `podcast:medium` stays refused, for example Bowl After Bowl.
  Its publisher must add the tag.
- The node holds no `podcast` feed today, so no refill pass is necessary
  (ADR 0077). The first pass after the deploy fills the group.
- When this record is accepted, the message of `src/node_mediums.rs:333`
  names this record in place of ADR 0109.

## Checks

Mechanical, each one a test:

1. §1.4: a start with an open group `podcast` and a chain without
   `music_podcast` fails, and the message names ADR 0114 §1.4.
2. §3: the function of §3.7 gives "whole feed", "episodes only" and
   "refused" for three fixture feeds, with the cutoffs of §3.4.
3. §3.1: a song with an unknown `remote_feed_guid` and a known
   `remote_item_guid` is known. A local VTS entry is not known.
4. §3.6: a feed on `MUSIC_PODCAST_ALLOW_GUIDS` with no known song is a whole
   feed.
5. §4.3: `/podcast/v1` does not give a hidden episode of an "episodes only"
   feed, and a community node gives the same episodes as the primary.
6. §5.2: the pass removes each URL with the PeerTube path.
7. §6.1: `gossip` with the default `DISCOVER_GROUPS` sends a held `podcast`
   feed and does not send a new one.

Visual: none.

## Alternatives Considered

### The admission type `rule`

A third admission type runs the rule before the chain, and a chain edit
cannot remove it (ADR 0110 §3.7). `/node/info` can also tell the crawler that
the group needs a source. But the node then has two places that refuse a feed.
The start-up check of §1.4 gives the same protection of the admission with
less code. §6.2 is not a protection. It is a crawler default that limits the
load. A crawler with `DISCOVER_GROUPS=music,podcast` sends more feeds, and
`music_podcast` refuses them.

### The curated list of ADR 0109

Nobody wants to keep the list. The rule finds the shows of the PI VTS list
with no person in the loop.

### The song share

The research note proposed the song time divided by the episode time. The sum
of the `duration` values is not safe, and many episodes have no
`itunes:duration`. The count of known songs needs neither value.

### Cutoffs in the environment

The mockup gave example variables for each cutoff. A cutoff changes what
the primary signs, so a change needs a record. ADR 0112 keeps its limits as
constants for the same reason.
