# ADR 0136: A Remote Split Gives Its Chapter Title

## Status
Accepted on 2026-12-25. The operator approved the design on that date, for
part 3 of [musicindex.org request 37](../plans/musicindex-open-requests.md).

- Bar: crosses repositories. The crawler, the node and the signed events
  change together, and the website shows the value.
- Changes: ADR 0073 §2 and §4: a remote split keeps and gives one more value.
- Uses: [ADR 0050](0050-the-crawler-revalidates-a-feed.md) for the cache file.
  [ADR 0054](archive/0054-a-fetch-reaches-only-public-feed-hosts.md) §1 for the
  fetch target. ADR 0044 §4 to add a field to `v1`.

## Date
2026-12-25

## Context

A remote `podcast:valueTimeSplit` names a song by its two GUIDs. When the
index does not hold the song, `remote_track_title` of the row is null
(ADR 0059 §7). A person then sees no song title.

The episode publisher frequently gives the title in the `podcast:chapters`
file of the episode. The parser reads the URL and the type of the file. No
repository part reads the file, and the node drops the URL.

These counts come from the backup of 2026-12-25 and from the chapters files on
the same date:

| Measurement | Result |
|---|---|
| Remote splits | 12,061 in 1,162 episodes of 40 feeds |
| Splits that name a track that the index does not hold | 1,415 in 687 episodes |
| Of the 687 episodes, those with a chapters file | 679 |
| Files that read correctly | 663. The largest has 60,396 bytes |
| Of the 1,415 splits, those with a titled chapter within 1 s | 1,365 (96%) |
| Of the 1,020 splits with a chapter title and an event log title, those that agree | About 98% |
| Longest chapter title | 147 characters |
| Most episodes with a remote split in one feed | 167 |

Some publishers add a hidden chapter (`"toc": false`) with the name of the
show at the time of a song. For 6 of the 1,415 splits, the hidden chapters
change the result of the match.

The hosts of about half of the files permit no read from a browser of a
different origin. Thus the website cannot read the files itself.

## Decision

### 1. The crawler reads the chapters file of an episode

The crawler reads the file when all of these conditions are true:

- The mode is `feed`, `refresh`, `gossip` or `podcastindex`. The modes
  `import` and `ndjson` read no chapters file.
- The crawler submits the feed body to the node.
- The episode has a remote split and a `chapters_url`. A live item is not an
  episode here.
- `chapters_type` is missing, or it contains `json` in each letter case.

ADR 0054 §1 applies to the URL and to each redirect hop. The decoded body has
a limit of 1 MiB. One time limit of 10 seconds applies to the full read of a
file, with its redirects and its body. The crawler waits 250 ms between two
files. After a `429`, it reads no more files with the host of that chapters URL
for that submission.

The body is a JSON object with the list `chapters`. The crawler ignores an
entry with no finite number in `startTime`, and an entry with no `title` text.
A number in text form, such as `"35"`, is a number here. A body that is
not such an object is a failed read. The crawler does not
repair JSON.

### 2. A cache limits the reads

The table `chapters_cache` of `feed_cache.db` keeps one row for each chapters
URL. The row holds the validators, the chapter list, the time of the last read
and the time of the last failure.

1. A row that is less than 24 hours old needs no request. For an older row,
   the crawler sends a conditional GET.
2. After a failed read, the crawler sends no request for 7 days.
3. One submission reads at most 20 files and uses at most 30 seconds for them.
   URLs with no row come first, then the episodes with the newest `pub_date`.
4. A `--force` pass ignores the wait of item 2. It has no limit on the number
   of files, and its time limit for one submission is 5 minutes. A second
   forced pass in the 24 hours of item 1 continues with the other files.
5. The crawler uses a chapter list only when its row is less than 24 hours old
   after the reads. An older list can remove a title that a different crawler
   sent.

A chapters read never stops a submission. The crawler sends the feed with the
titles that it has.

### 3. One rule selects the title

The crawler selects the title of a split from the chapters that start at most
1 second before or after `startTime` of the split:

The crawler compares the times in full milliseconds, so a binary fraction does
not change the result.

1. It takes the chapters that are not hidden. If there are none, it takes the
   hidden chapters.
2. It takes the nearest chapter. When two are at the same distance, it takes
   the first one in the file.
3. The title is the `title` text with no white space at its start and end. A
   title of more than 500 characters is no title.

When no chapter agrees, the split has no title. The crawler does not remove an
artist name from the title, and it does not compare the title with the index.

### 4. The submission states which episodes were read

The ingest request gets the optional field `chapter_titles`,
outside `feed_data`. Thus `feed_data` stays the output of the parser.

```json
"chapter_titles": [
  {
    "track_guid": "episode-164",
    "titles": [{"position": 12, "title": "My Man Hates Christmas"}]
  }
]
```

`position` is the index of the split in the `value_time_splits` list of the
episode. An entry in the list means that the crawler knows the chapters of the
episode. A split with no title in the entry has no chapter title. An episode
with a remote split and no `chapters_url` gives an entry with no titles.

An episode that is not in the list has no known answer, for example after a
failed read. The titles of one submission have at most 1 MiB of text. The
crawler leaves out each episode that is above this limit.

When a track GUID occurs more than one time in the feed, the entry is about the
last item with that GUID. The node keeps that item.

When the node answers `413` to a submission with
`chapter_titles`, the crawler sends the submission again without the field. It
writes this to the log, because the pass then gives no title for that feed.

### 5. The node keeps the title

Migration 0088 adds the nullable column `chapter_title` to
`value_time_splits`. The `ValueTimeSplit` model and the payload of
`TrackUpserted` get the optional field `chapter_title`. An earlier event has no
such field, and it applies with a null title.

- For an episode in `chapter_titles`, the node stores each given title on the
  remote split at that position, and null on each other remote split.
- For an episode that is not in the list, each split keeps the stored title of
  the split with the same `start_time_secs`, `remote_feed_guid` and
  `remote_item_guid`. Thus a failed read, `ndjson` and an earlier crawler
  remove no title. When the submission changes the GUID of the feed, the node
  reads the stored titles with the old GUID (ADR 0106 §2).
- The node trims each title. It drops a title that is empty or has more than
  500 characters. It drops a title for a local split and for a position or a
  track that the submission does not have.
- A changed title is a change of the track, so the node signs a new event.
- When a track GUID occurs more than one time, the node compares only the last
  item and signs an event only for that item. Before this change, it compared
  each item, so a community node could keep a different item.

### 6. The read gives the title with its source

Each row of `value_time_splits` gives `chapter_title`, the stored title or
null. The row gives it also when the index holds the track.

`remote_track_title` and the other summary fields do not change, and
`chapter_title` never fills one of them. A client that shows `chapter_title` says that the text comes from the episode chapters.

The title is a statement of the episode publisher, as the split is. Thus the
node gives it for each cause of the absence, also when a block removed the
song feed. Part 2 of request 37 is about facts from the removed feed, and it
does not apply to this field.

### 7. The node and the crawler ship in the same release

An earlier node ignores `chapter_titles` and keeps the hash of the body. It
then answers `no_change` to the same body, and the titles are lost until a
forced pass. Thus the operator deploys the node before the crawler.

An earlier community node applies the event and drops the field. It does not
apply the same event again after its upgrade. Thus each community node upgrades
before the refill pass. A community node that upgrades later gets the titles
when it syncs from the start with an empty database.

## Alternatives Considered

- **The website reads the chapters file.** About half of the files permit no
  such read. Each client also needs its own match rule.
- **The node gives the title of the event log.** The log has a title for 76%
  of the 1,415 splits, and for no track that the index never held. This stays
  possible for parts 1 and 2 of request 37, for the feed URL and the image.
- **The parser output holds the title.** The parser reads one feed body and
  makes no request. A title in its output can come only from a second source.
- **The node matches the chapters.** The request then holds each chapter list,
  and the node reads a second source format.

## Consequences

- With the measured data, 1,365 of the 1,415 rows with no song get a title.
- A title can be incorrect. A chapter can name the show or hold the artist and
  the title. The label of §6 tells the person the source.
- A change of only the chapters file does not change the feed body, and the
  node answers `no_change` to an equal body. The index gets the new title when
  the feed body changes, or at a forced pass. The same limit applies to an
  episode after a failed read. A new episode changes the body, so a feed in
  production corrects its titles at that time.
- A submission can wait at most 30 seconds more, and 5 minutes more in a forced
  pass. The crawler holds the permit of the feed host during that time, so
  other feeds of that host wait.
- **The refill pass (ADR 0077 §1).** A stored episode has no title. After the
  deploy, the operator runs `stophammer-crawler --force feed` with the URLs of
  the feeds that have a remote split. On the backup of 2026-12-26, these are 40
  of 10,487 feeds, with 1,162 episodes. The pass submits the kept body after a
  `304`, so it needs no `--no-revalidate`. The node signs a new event for each
  episode that gets a title. A forced `refresh` is not the refill pass: it reads
  each feed of the groups with open admission, and it does not read the group
  `podcast`, which has a list.
- **The refill check (ADR 0077 §1).** On a backup after the pass, this query
  counts the splits with a song that the index does not hold. The second count
  is more than 80% of the first count, which was 1,415 on 2026-12-25.

  ```sql
  SELECT count(*), count(chapter_title) FROM value_time_splits v
  WHERE form = 'remote' AND remote_item_guid IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM tracks t
      WHERE t.feed_guid = v.remote_feed_guid
        AND t.track_guid = v.remote_item_guid);
  ```

  The next read gives `chapter_title` "My Man Hates Christmas" on the split with
  the `start_time` 3316.377:

  ```text
  /podcast/v1/feeds/ac746d09-7c3b-5bcd-b28a-f12d6456ca8f/tracks/b9f7f045-8d74-40d9-9a01-6816fa78067c?include=value_time_splits
  ```

  `AGENTS.md` names the pass in "Open Checks" from the deploy
  until the check passes (ADR 0077 §2).
- The website change belongs to musicindex. musicindex ADR 0019 item 4 owns the
  row "Track no longer indexed".
- The node test `tests/adr0136_chapter_title_tests.rs` and the crawler tests of
  `src/chapters.rs` are the mechanical checks. No visual criterion applies in
  these repositories.
