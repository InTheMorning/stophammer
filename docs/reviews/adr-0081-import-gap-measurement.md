# ADR 0081: The Measurement Of The `import` Gap

Date: 2026-12-01. This record gives the measurement of
[ADR 0081 §10](../adr/0081-a-daily-pass-reads-the-podcastindex-music-list.md).
It states no rule. [ADR 0118](../adr/0118-import-runs-on-request.md) gives
the decision.

## Method

- The operator copied `import_state.db` from the crawler volume on
  2026-12-01. The queries of task 011 of ADR 0081 read the copy in read-only
  mode.
- The node data is the backup `stophammer-20261201T132723Z.db`.
- On 2026-12-01, the agent fetched the RSS of each counted row one time and
  read it with `stophammer-parse`. The agent sent no request to the
  PodcastIndex API.

## The Window

| Measure | Value |
|---|---|
| First pass | 2026-10-31 18:01 UTC |
| Last pass | 2026-12-01 12:30 UTC |
| Passes | 251 |
| Days with a pass | 32 |
| Days with no pass | 0 |
| Passes with a count larger than 0 | 4 |
| Counted rows | 11 |
| `import` acceptances in the window | 12 |

The timer gives 8 passes each day. Five passes are manual runs: two on
2026-10-31, one on 2026-11-17 and two on 2026-11-30.

Eleven of the 12 acceptances are counted rows. The other acceptance was in
the music list of its pass, or it came after the last pass. The output does
not tell which.

## The Counted Rows

"Node medium" is the `raw_medium` of the node record. "RSS now" is the medium
of the RSS on 2026-12-01. "Albums held" gives the remote items of the record
that the node holds, of the remote items that the record lists. "Named by"
gives the node records that list this feed as a remote item.

| Pass | PodcastIndex ID | Feed | Node medium | RSS now | Albums held | Named by |
|---|---|---|---|---|---|---|
| 2026-11-02 00:30 | 8094600 | `ricorewi.de/musik/feed/a/giftkind.xml` | `publisher` | `music`, 183 items | 0 of 92 | 0 |
| 2026-11-02 00:30 | 8094603 | `ricorewi.de/musik/feed/a/kapitaen-kater.xml` | `publisher` | `music`, 15 items | 0 of 12 | 0 |
| 2026-11-02 00:30 | 8094604 | `ricorewi.de/musik/feed/a/love-united.xml` | `publisher` | `music`, 57 items | 0 of 20 | 0 |
| 2026-11-02 00:30 | 8094605 | `ricorewi.de/musik/feed/a/moderewi.xml` | `publisher` | `music`, 26 items | 0 of 11 | 0 |
| 2026-11-02 00:30 | 8094606 | `ricorewi.de/musik/feed/a/ricorewi.xml` | `publisher` | `music`, 33 items | 0 of 18 | 0 |
| 2026-11-02 00:30 | 8094607 | `ricorewi.de/musik/feed/a/slytheris.xml` | `publisher` | `music`, 19 items | 0 of 3 | 0 |
| 2026-11-02 00:30 | 8094608 | `ricorewi.de/musik/feed/a/strassenkind.xml` | `publisher` | `music`, 16 items | 0 of 10 | 0 |
| 2026-11-09 06:30 | 8099805 | `pc2.basspistol.com/dj-cricket/dj-cricket-pubfeed.xml` | `publisher` | `publisher` | 1 of 1 | 1 |
| 2026-11-15 06:30 | 8109201 | `camp.ddtbanaketak.com/m/A8DQOKafxi.rss` | `musicL` | `404` | 0 of 104 | 0 |
| 2026-11-15 06:30 | 8114462 | `podcasts.cityradioplayer.uk/city-radio-publisher/feed.xml` | `publisher` | `publisher` | 0 of 12 | 0 |
| 2026-11-22 06:30 | 8118324 | `www.boostmebuddy.com/feeds/publishers/npub177fz5zkm87jdmf0we2nz7mm7uc2e7l64uzqrv6rvdrsg8qkrg7yqx0aaq7.xml` | `publisher` | `publisher` | 2 of 2 | 2 |

The node holds each counted row. No row was a music feed when `import`
accepted it. Ten rows were `publisher` feeds, and one row was a `musicL`
feed. The music list of ADR 0081 holds only the medium `music`, so these rows
are not a gap of the music list.

### The Seven Ricorewi Feeds

- On 2026-11-02 the node took each feed as a `publisher` feed. The feeds
  listed album feeds at `ricorewi.de/musik/feed/r/`. The node holds none of
  the albums.
- On 2026-12-01 each feed states the medium `music` with the same GUID. Its
  items have HLS enclosures (`application/x-mpegURL`). The feeds have no
  `podcast:value` element. The album feed `feed/r/b743acef4821.xml` also has
  no `podcast:value` element.
- Inference: the `v4v_payment` verifier rejects each feed as a music feed,
  because no track and no channel has a payment route. Thus the node keeps
  the `publisher` record of 2026-11-02. The node logs were not read.

### The Other Four Rows

- Two `publisher` feeds are named by records that the node holds. A crawl of
  such a record follows the publisher link, so `import` was not necessary to
  find them.
- The `musicL` feed and the City Radio feed list no record that the node
  holds. The `musicL` feed gives `404` on 2026-12-01.

## The Music List Attempts

| Outcome | Count |
|---|---|
| `fetch_error` | 306 |
| `rejected` | 102 |
| `accepted` | 88 |
| `parse_error` | 48 |
| `no_change` | 1 |

In the same window the pass accepted 88 feeds from the music list, and
`import` accepted 12 feeds.

## Limits

- PodcastIndex can move a counted feed to the music list after its pass. The
  pass does not count it again.
- The examination reads each RSS on 2026-12-01, not on the day of the pass.
  The node record gives the medium on the day of the acceptance.
- The count includes only acceptances. A feed that `import` fetched and that
  the node rejected is not in the count.
