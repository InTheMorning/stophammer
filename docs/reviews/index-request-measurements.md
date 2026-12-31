# Index requests of the phone apps on 2026-12-31

These measurements test findings 4, 5, 10 and 11 of the inventory of phone requests.
The source is `musicindex-research/research_notes/performance/index-requests-2026-12-31.md`.
Each recommendation is an inference. The file and line counts for changes are estimates. This report makes no architecture decision.

- **4, confirmed.** A public release needs a second answer for the first track. A playlist also needs the other feeds.
- **5, confirmed.** My Stations read eight music rows and kept one in the test. Seven rows ended more than seven days before the test.
- **10, confirmed.** The node sent the full answer again. The last log entry for a feed cannot validate the answer.
- **11, confirmed.** One batch keeps one reader for the SQL of all pairs. Eight requests can use all eight readers.
  Two locks in memory management make parallel batches run almost in sequence.

## Measurement conditions

The test host had an AMD Ryzen 9 5900X with 12 cores and 24 hardware threads.
The node could use 12 hardware threads on CPUs 6 to 11 and 18 to 23.
The primary is a different, slower host. These times apply only to the test host.

The node was Stophammer 0.26.0, branch `main`, revision `5258b4a`.
The release binary used Rust 1.93.1 and the locked dependencies.
The client sources were musicindex-lib `22df047`, Rainbrook for iOS `92ba790` and Rainbrook for Android `3942ba3`.
Client references below start at these directories.

- For Rust, use `musicindex-lib/api/src/`.
- For iOS, use `xcode/rainbrook/Rainbrook/Core/`.
- For Android, use `rainbrook-android/app/src/main/java/org/rainbrook/rainbrook/`.

The scripts used a copy of `backups/stophammer-20261230T100026Z.db` and its WAL.
The only table for push subscribers was `peer_nodes` (`src/main.rs:296`, `src/db.rs:7480`).
The script deleted all rows in that table in the copy. The count was zero before and after the deletion.
Each primary used the same new test key, the two groups and an empty proxy environment.
No test used TLS, a crawler or a remote node.

### How to read the tables

Each sequence gives **first / p50 / p95 / maximum**. The last three values use only the repeats.
Each HTTP series used a new node start and 50 repeats after the first call or wave.
The scripts waited for all six list builds of ADR 0119 (`src/main.rs:234`, `src/query.rs:8213`).
They opened the TCP connections before the first call. They kept the connections open for the repeats.

The kernel file cache was warm after the copy, the SQL reads and the list builds.
This procedure does not measure a cold disk read or guarantee that each page stays in memory.

The scripts measured HTTP/1.1 on the loopback interface from the send through the last body byte.
The times exclude the phone, its network and its JSON processing.
Bytes refer to uncompressed answer bodies unless the heading specifies a POST body.
The scripts used the nearest rank for each percentile. Each table names its source scripts in `target/index-requests/`.
`tables.py` calculates the table values from the raw results.

The server summaries use time ranges and give the maximum of each range in milliseconds (`src/request_timing.rs:28`, `src/request_timing.rs:205`).
For example, the first music batch test with 100 different feeds and enclosures gave 51 answers with status 200 across two intervals.
The server maxima were 34 and 14 ms in `logs/batch-mix-100-E.log`.
The tables use the client clock for HTTP and other timers for SQL and reader use.

### Samples

`inventory.py` sorted feeds by the count of tracks that the node shows, then by feed GUID.
Of 8,598 music releases with tracks, the median had one track.
The small sample also represents that median. The second sample uses the median of the 2,611 releases with multiple tracks.

The large sample and the podcast sample have the most shown tracks in their groups.
The playlist is the lower median of 32 lists with entries after exclusion of the curator.
`samples.json` gives each full GUID and the batch pairs.

- `small` is Abstractions, one track.
- `median` is Thorsons, six tracks.
- `large` is GLOBAL FEDPILLED INDUSTRIAL COMPLEX, 491 tracks.
- `pod` is Mutton, Mead & Music, 167 shown episodes.
- `playlist` is Nate Johnivan & Bands, 160 different pairs.

## Finding 4. The first playable row

**Confirmed for an open with no local page.** The apps open the shared model
(`SearchListRunner.swift:538`, `page/PageModels.kt:116`).
The iOS function `resolved` waits until no row is pending (`SearchListRunner.swift:586`).
The group prefix is `/v1` for music and `/podcast/v1` for podcasts (`station.rs:89`).
The test allowed explicit items and used the usual information fields.

1. The client sends `GET {prefix}/feeds/{guid}` with no page limit.
   For a release, `include=tracks,remote_items,source_links,publisher,source_ids,source_contributors,value_blocks`.
   For a public playlist, `include=tracks,remote_items,source_links`.
   See `feed_page.rs:922`, `feed_page.rs:1051` and `feed_page.rs:1683`.
   The test sent literal commas. The apps encode them as `%2C` (`url.rs:8`).
2. The feed answer gives a header and track summaries with no cursor (`src/query.rs:2563`, `src/query.rs:3207`).
   The playlist gives remote summaries (`src/query.rs:3862`).
   The client removes duplicate keys and items that its visibility rule hides (`feed_page.rs:1106`, `feed_page.rs:1409`).
3. With `track_batch`, the client sends `POST {prefix}/track-batch?include=source_enclosures` for a maximum of 100 pairs at a time.
   It waits for one batch before the next. Without `track_batch` or after a refusal, it can read one track at a time.
   A selected track also uses its own GET (`feed_page.rs:669`, `feed_page.rs:867`, `feed_page.rs:1317`).

The summaries omit the enclosure URL, MIME type, `source_enclosures` and track artist.
The client needs a usable source after the media checks. A primary URL alone can suffice.
For full selection, it uses the other URLs, sources, position, type, title, default, bitrate, height, language, codecs and relation.
The row also uses the track credit, image, date, `duration_secs`, identifiers and explicit flag.
See `feed_page.rs:1436`, `feed_page.rs:1453`, `feed_page.rs:2025` and `src/query.rs:3397`.

A play can also read payment data (`boost/track_value.rs:64`). No test played audio.

The GET column uses a new start for each feed. The POST columns use the first batch after the GET in each sequence.
The script took the keys from the actual feed answer. All pairs gave tracks with primary URLs.
The total is the sum of the calls in each sequence before the script calculates percentiles.

`bench.py`

| Feed | GET bytes | GET ms | POSTs | First POST bytes | First POST ms |
| --- | --- | --- | --- | --- | --- |
| small | 3882 | 2.765 / 0.872 / 1.208 / 4.815 | 1 | 1807 | 0.459 / 0.328 / 0.360 / 0.412 |
| median | 6429 | 2.444 / 0.780 / 1.099 / 1.851 | 1 | 9711 | 1.034 / 0.779 / 0.972 / 1.948 |
| large | 215013 | 6.089 / 2.010 / 2.660 / 2.760 | 5 | 162367 | 9.465 / 8.792 / 9.500 / 10.883 |
| pod | 80184 | 5.804 / 1.403 / 2.185 / 2.195 | 2 | 252460 | 9.456 / 9.324 / 11.677 / 12.307 |
| playlist | 128413 | 7.884 / 6.106 / 6.254 / 6.646 | 2 | 160837 | 24.438 / 8.934 / 10.603 / 10.997 |

`bench.py`

| Feed | All POST bytes | All POST ms | Total bytes | Total ms |
| --- | --- | --- | --- | --- |
| small | 1807 | 0.459 / 0.328 / 0.360 / 0.412 | 5689 | 1.977 / 1.118 / 1.310 / 1.422 |
| median | 9711 | 1.034 / 0.779 / 0.972 / 1.948 | 16140 | 2.496 / 1.522 / 1.908 / 2.812 |
| large | 801155 | 44.992 / 43.318 / 47.661 / 51.110 | 1016168 | 49.305 / 45.762 / 50.179 / 53.561 |
| pod | 413912 | 15.807 / 15.927 / 19.346 / 21.029 | 494096 | 18.453 / 17.813 / 21.235 / 23.324 |
| playlist | 257302 | 35.383 / 14.544 / 16.944 / 17.984 | 385715 | 42.544 / 20.970 / 24.390 / 25.546 |

### One read for track media

The test copy accepted `media` with `tracks`. One SQL statement joined the tracks to the feed and left joined their enclosures.
It used the feed GUID, entity type and track GUID. It kept the hidden episode rule and the URL checks.
It grouped each track with its ordered source enclosures and added the enclosure URL, type and track artist.

The live query also reads all feed enclosures (`src/query.rs:2930`). That work stayed in the test.

The SQL counter gave the same total statement counts with and without media.
The counts were 66, 34, 15 and 16 for the four rows below.
Track sequence, explicit flags, track artists, primary media and source enclosures matched the batch answers.
These four feeds had no `podcast:alternateEnclosure` entries for tracks.

`bench.py`, `patch.py`

| Feed | Bytes with media | HTTP ms | Bytes saved |
| --- | --- | --- | --- |
| small | 4613 | 3285.485 / 0.863 / 0.989 / 3.122 | 1076 |
| median | 10851 | 7197.536 / 0.888 / 1.296 / 1.493 | 5289 |
| large | 545631 | 38.241 / 3.924 / 4.739 / 6.634 | 470537 |
| pod | 183160 | 167.376 / 1.997 / 2.507 / 2.788 | 310936 |

### Check of slow first requests

The first two media requests took seconds. The first checkout for the six-track feed took 7.44 µs.
The work after checkout took 7,197 ms (`logs/media-median.log`).

A subsequent check with `fincore` showed only 216,623 of 314,726 database pages in memory.
The script read the full file before a second series. All pages were in memory before and after that series.
The same bodies then took milliseconds. The cause of the first delays is open.

The first four rows repeat the media test. The next two show 10 pairs with enclosures and 100 pairs with payment routes.
The last row uses `ends_after` with a cutoff of 2026-12-24 at 00:00 UTC.

`repeat.py`, `bench.py`

| Call | Bytes | HTTP ms |
| --- | --- | --- |
| again-small | 4613 | 1.326 / 0.837 / 0.977 / 1.006 |
| again-median | 10851 | 1.301 / 0.789 / 1.013 / 1.264 |
| again-large | 545631 | 7.083 / 4.356 / 4.990 / 5.198 |
| again-pod | 183160 | 3.332 / 2.006 / 2.409 / 2.456 |
| again-10-E | 16070 | 1.821 / 1.099 / 1.265 / 1.327 |
| again-100-P | 139950 | 9.470 / 7.096 / 7.478 / 9.543 |
| since | 166 | 0.638 / 0.245 / 0.372 / 0.452 |

The fifth media sample was `v4vmusic.com Alternate Enclosure Test Feed`, GUID `96ab0911-79cd-59b0-bb99-22fbf51f319d`.
It had the most music track enclosures with `is_primary=0`.
The nine tracks and all 23 such enclosures matched the batch, with the same sequence and media fields.

`alternate.py`, `bench.py`, `patch.py`

| Step | Bytes | HTTP ms |
| --- | --- | --- |
| GET | 6415 | 1.974 / 0.668 / 1.043 / 1.349 |
| Batch | 29777 | 1.577 / 1.184 / 2.711 / 11.511 |
| Total | 36192 | 2.857 / 1.901 / 5.710 / 12.583 |
| Media | 25997 | 2.302 / 0.864 / 1.500 / 9.024 |

**Inference.** For the 491 tracks, one answer saved five HTTP calls and 470,537 bytes.
The phone can wait longer for the header because the first answer grows from 215,013 to 545,631 bytes.

At the same number of bytes for each shown episode, 5,000 episodes would give about 5.5 MB.
That projection includes the feed overhead many times. More sources can add more bytes.
The podcast limit of 5,000 applies at ingest (`src/node_mediums.rs:42`). The sample cannot give a safe phone limit.

**Recommendation.** Add an optional media include for music releases if phone tests confirm the benefit.
Use batches when the node does not advertise the media include.

Keep the playlist and podcast requests until tests examine remote keys and large episode counts.
The playlist in this test has no local tracks. A join on its own feed GUID gives no playable media.

Allow about 8 to 12 files and 400 to 650 lines across the node and shared client, plus generated schemas.
Only the optional answer changes. No new path is necessary. An ADR should specify the shared contract.

Risks include duplicate tracks, a different sequence for ties, exposure of hidden episodes and loss of enclosure sources.
The phone memory limit and time to first play on a mobile network remain open.

## Finding 5. My Stations and the live views

**Confirmed.** The database copy has 44 live rows from 23 feeds.
Music has 14 rows from six feeds, with three live, four pending and seven ended rows.
Podcasts have 30 rows from 17 feeds, with two live, six pending and 22 ended rows.
These are stored statuses. The views apply the clock and relay rules of ADR 0064 §6
(`src/live.rs:294`, `src/live.rs:316`).

The two apps pass follows and filter options to the shared client (`LiveTabModel.swift:51`, `live/LiveModel.kt:96`).
The interval is 60 seconds. With follows, My Stations sends three music requests in parallel.
The requests use `GET /v1/live-items` with `view=now`, `view=upcoming` and `view=all&status=ended`.

The client omits `limit`. The default is 50, with a maximum of ten pages for each followed section.
It follows each cursor in sequence. The catalog has no such page cap.
See `live_tab.rs:44`, `live_tab.rs:273`, `live_tab.rs:287`, `live_tab.rs:548`, `live_tab.rs:646`, `paging.rs:13` and `src/query.rs:5835`.

The music and podcast catalogs use the first two views. A podcast probe can add the two requests.
Saved feed stations also send bare feed GETs at the same interval (`station.rs:1177`, `station.rs:1222`).

The test omits those GETs and the probe. It uses no saved filter and permits explicit rows.
The only music row in `now` is explicit.

The table uses `m` for music and `p` for podcasts. The `ended` rows use the status filter.
The `all` rows use no status filter. Each answer fit one page.

`bench.py`

| View | Rows | Feeds | Bytes | HTTP ms |
| --- | --- | --- | --- | --- |
| m-now | 1 | 1 | 1511 | 1.653 / 0.422 / 0.739 / 0.838 |
| m-upcoming | 0 | 0 | 166 | 0.477 / 0.265 / 0.391 / 1.966 |
| m-ended | 7 | 4 | 7264 | 3.744 / 0.786 / 0.971 / 1.328 |
| m-all | 14 | 6 | 13209 | 4.049 / 1.670 / 3.371 / 3.967 |
| p-now | 1 | 1 | 1007 | 3.330 / 0.411 / 0.693 / 0.936 |
| p-upcoming | 1 | 1 | 1428 | 6.093 / 0.431 / 0.732 / 1.047 |
| p-ended | 22 | 12 | 21136 | 8.323 / 1.794 / 2.100 / 2.419 |
| p-all | 30 | 17 | 28524 | 4.952 / 2.331 / 3.115 / 3.724 |

The first SQL reads and decodes all matching rows after the cursor, with no SQL limit (`src/db.rs:2595`).
Rust tests the view, takes the page and constructs the cursor (`src/query.rs:6134`).
Each returned row needs three more statements for its link, enclosures and feed summary
(`src/query.rs:6029`, `src/query.rs:3741`, `src/db.rs:9226`).
The last column includes construction of all returned rows. It excludes JSON serialization.

The phase timers ran in the instrumented binary. Each GET body matched the release binary.
The times from different runs cannot be added to reconstruct HTTP time.

`bench.py`, `patch.py`

| View | First SQL µs | View µs | All row reads µs |
| --- | --- | --- | --- |
| m-now | 171.388 / 81.309 / 106.819 / 137.928 | 10.960 / 5.550 / 7.170 / 7.400 | 147.318 / 81.610 / 113.099 / 167.728 |
| m-upcoming | 160.488 / 92.049 / 123.039 / 145.868 | 0.640 / 0.280 / 0.450 / 1.220 | 0.610 / 0.110 / 0.150 / 0.470 |
| m-ended | 154.508 / 89.549 / 130.889 / 191.978 | 0.890 / 0.440 / 0.770 / 1.420 | 680.212 / 514.274 / 835.450 / 986.609 |
| m-all | 146.519 / 85.689 / 132.029 / 168.688 | 1.020 / 0.390 / 0.530 / 4.790 | 1782.799 / 1003.898 / 1121.207 / 1199.917 |
| p-now | 574.743 / 113.229 / 169.328 / 337.846 | 18.950 / 13.640 / 20.840 / 29.179 | 249.947 / 101.369 / 169.578 / 262.267 |
| p-upcoming | 432.695 / 99.478 / 161.018 / 175.258 | 0.790 / 0.340 / 0.480 / 0.490 | 164.109 / 90.439 / 153.578 / 396.975 |
| p-ended | 701.342 / 117.388 / 167.848 / 199.438 | 1.910 / 1.070 / 1.800 / 2.840 | 2105.666 / 1647.501 / 2469.041 / 2688.999 |
| p-all | 585.033 / 209.328 / 239.977 / 252.907 | 1.360 / 1.090 / 1.960 / 2.750 | 3443.100 / 4031.674 / 4575.127 / 4876.344 |

For the seven music rows with status `ended`, the median for row construction was about 73 µs for each row.
The phone removes duplicate live item GUIDs, checks the seven-day limit and selects followed feeds
(`live_tab.rs:319`, `live_tab.rs:720`, `live_tab.rs:811`, `live_tab.rs:891`).
The age check removed all seven ended rows. The client rule kept only the one current row in this example.

### A list of feed GUIDs

ADR 0126 items 53 to 62 apply feed conditions before the page in each view.
They can select a host, feed title, track count or explicit status.
The title is the feed title. No field takes a set of feed GUIDs.
`named_feed_guid` applies to other routes (`src/query.rs:190`, `src/query.rs:6174`, `src/query.rs:9758`, `src/search.rs:979`).

The prototype used `POST /v1/live-items` with the same query and a JSON array of GUIDs.
It added `le.feed_guid IN (SELECT value FROM json_each(?))` to the first SQL.
Each list began with `7ea30e6c-c7ba-5b81-a7be-6465c1591b7a`.

The other GUIDs were the first music feeds in GUID sequence with no live rows.
This holds the result constant as the list grows. It measures a sparse set of follows.
Each answer matched the corresponding GET rows after selection by GUID.

`bench.py`, `patch.py`

| GUIDs | View | POST bytes | Answer bytes | HTTP ms | First SQL µs |
| --- | --- | --- | --- | --- | --- |
| 1 | `now` | 40 | 1511 | 0.827 / 0.560 / 3.574 / 5.241 | 173.028 / 96.889 / 177.398 / 265.807 |
| 1 | upcoming | 40 | 166 | 1.316 / 0.390 / 0.456 / 0.754 | 199.428 / 90.829 / 101.859 / 124.798 |
| 1 | ended | 40 | 166 | 0.627 / 0.269 / 0.340 / 0.406 | 128.369 / 68.360 / 89.709 / 123.619 |
| 20 | `now` | 781 | 1511 | 0.757 / 0.377 / 0.415 / 0.420 | 128.078 / 73.939 / 93.439 / 98.469 |
| 20 | upcoming | 781 | 166 | 0.781 / 0.287 / 0.326 / 0.420 | 288.557 / 64.309 / 93.999 / 170.448 |
| 20 | ended | 781 | 166 | 0.882 / 0.288 / 0.392 / 0.435 | 207.357 / 71.210 / 98.059 / 126.338 |
| 100 | `now` | 3901 | 1511 | 50.344 / 0.438 / 0.626 / 2.276 | 205.198 / 82.309 / 145.818 / 188.638 |
| 100 | upcoming | 3901 | 166 | 5.855 / 0.300 / 0.358 / 0.369 | 165.998 / 79.439 / 125.678 / 136.989 |
| 100 | ended | 3901 | 166 | 1.876 / 0.336 / 0.701 / 0.881 | 184.698 / 84.149 / 132.158 / 228.648 |
| 500 | `now` | 19501 | 1511 | 2.435 / 0.562 / 0.980 / 2.226 | 307.787 / 178.148 / 301.536 / 376.535 |
| 500 | upcoming | 19501 | 166 | 2.175 / 0.619 / 1.429 / 2.036 | 507.054 / 291.587 / 508.904 / 674.313 |
| 500 | ended | 19501 | 166 | 2.288 / 0.421 / 0.792 / 1.650 | 272.366 / 176.388 / 284.897 / 303.417 |

`parallel.py`, `bench.py`

| GUIDs | Answer bytes | Three requests in parallel, ms |
| --- | --- | --- |
| GET | 8941 | 1.550 / 1.065 / 1.391 / 1.705 |
| 1 | 1843 | 1.380 / 0.580 / 1.448 / 4.095 |
| 20 | 1843 | 1.118 / 0.551 / 0.843 / 1.196 |
| 100 | 1843 | 3.088 / 0.557 / 1.463 / 2.000 |
| 500 | 1843 | 2.322 / 0.786 / 1.149 / 1.350 |

The three GETs returned 8,941 bytes. The three POSTs returned 1,843 bytes.
The phone would also send the list three times. At 100 GUIDs the three bodies alone added 11,703 bytes.
At 500 GUIDs a comma list would use 18,499 bytes before URL encoding or other parameters.

A proxy can reject that URL. The limit of the deployed path is unknown.
A JSON body needs a POST, with a count limit and a byte limit. It also discloses the follows to the node.

The prototype kept the sequence by feed GUID and live item GUID.
With four feeds and a limit of two, six pages gave the same 11 rows in sequence (`check.py`).
The cursor names the last returned pair. The client must send the same set and filters on each page.
A change of follows needs a new start. The clock can change between pages.

**Recommendation.** Keep the current API. This sample gives no basis for a new POST or an ADR.
Estimate zero files and zero lines.

The existing `view=all&status=ended&ends_after=1798070400` returned no rows in the `since` test.
This parameter alone cannot apply the phone rule. It omits rows with no end, where the phone uses the start.
See `src/query.rs:5927` and `live_tab.rs:891`.

**Open risk.** My Stations reads a maximum of ten pages of 50 rows for each view, then it stops.
When a view has more than 500 matches, the app can fail to show a followed row, and it gives no error.
This is an inference from the client code. The backup has 44 live rows, so the limit has no effect today.
Examine this finding again when a view has more than 250 rows. The orchestrator decided on no work on 2026-12-31.

**Not known.** The counts of follows, missing end times and live rows in each group on the primary remain open.
With more matches, a test of full pages could give a different result.

## Finding 10. Validators for feed and live answers

**Confirmed.** The iOS and Android index GETs set no explicit validator
(`MusicIndexAPI.swift:13`, `relay/HttpUrlConnectionTransport.kt:23`).
The handlers construct JSON (`src/query.rs:2580`, `src/query.rs:6208`).
The router and middleware apply body limits, CORS, rate limits and timing
(`src/api.rs:2159`, `src/main.rs:554`, `src/request_timing.rs:205`).

The HTTP answers had no `ETag`, `Last-Modified` or `Cache-Control`.
After 51 equal bodies for each GET, the script sent `If-None-Match: *` and
`If-Modified-Since: Tue, 01 Jan 2030 00:00:00 GMT` together.
Each feed and live GET in that test gave 200 and the same bytes.
The test excludes platform caches and deployed proxies.

### A counterexample with no write to the log

`check.py` read Pixel Palace (`d1dca4bb-1966-59d7-9aff-c1eda9f31fb7`) without includes, then the music view `now`.
The first live time is the first live call after the feed series.
For 0, the node had no confirming hosts. For 1, it had `CONFIRMING_RELAY_HOSTS=curiohoster.com`.

The key and the highest sequence, 705078, stayed the same.
The feed flag `confirming_relay` changed from `false` to `true`. The live view grew from one row to two.

`check.py`, `bench.py`

| GET | Host set | Bytes | HTTP ms | Hash prefix |
| --- | --- | --- | --- | --- |
| feed | 0 | 2614 | 1.212 / 0.433 / 0.582 / 0.635 | efa3f796cf36 |
| feed | 1 | 2611 | 0.947 / 0.487 / 0.636 / 0.964 | 0b86ab69574c |
| live | 0 | 1511 | 0.444 / 0.343 / 0.369 / 0.380 | 4704a3c5de40 |
| live | 1 | 2434 | 0.582 / 0.434 / 0.554 / 0.803 | 5c8ad974a0aa |

### Inputs that a feed sequence cannot cover

- **Clock and settings.** Each feed and live row uses the clock and relay hosts for the view flags.
  The `now` view can remove a live row one hour after its end. The `upcoming` view removes a pending row at its end.
  With no end, the pending cutoff is one hour after its start.
- **Feed wait and flags.** The flags can also change in `all`. The clock and cooldown settings determine when `return_wait_until` becomes null.
  See `src/live.rs:61`, `src/live.rs:270`, `src/live.rs:294`, `src/live.rs:316`, `src/query.rs:3085` and `src/db.rs:8682`.
- **Stored feed fields.** An accepted ingest writes `updated_at`, `last_build_date`, `release_artist_source`, counts and item dates.
  The check for feed changes omits these fields. A track or source change can write its own log entry.
  The feed check alone gives no guarantee (`src/api.rs:3947`, `src/api.rs:4503`, `src/db.rs:4092`, `src/db.rs:4815`, `src/db.rs:7887`).
- **Example.** For Abstractions, `updated_at` was 1798257641. The newest matching log time was 1797866838 (`check.log`).
- **Other feeds.** The publisher GUID and title depend on resolution by GUID, URL observations and stored URLs.
  These inputs also affect copy differences, open copy counts, remote items and podroll summaries.
  The index can add, move or remove a target. Its image, title, artist, item count and track details can change.
  See `src/query.rs:2606`, `src/query.rs:3305`, `src/query.rs:3862`, `src/db.rs:6192`, `src/db.rs:6327` and `src/db.rs:6840`.
- **Links and groups.** The listed works and incoming credits can change the group of a publisher or person.
  Other feeds affect role agreement, confirmation, artist lists, playlist counts, shared credits and contributor facts.
  Podcast play counts use shown episodes, splits, held groups and the uniqueness of a music track GUID.
  See `src/db.rs:1365`, `src/query.rs:3172`, `src/query.rs:3236`, `src/query.rs:3355`, `src/query.rs:11022` and `src/podcast_plays.rs:51`.
- **Blocks.** A block uses a block ID. The handlers do not read the block table directly.
  Creation of a block alone does not remove a held row. Retirement or deletion can remove a target or change a page.
- **Flags.** A track inherits the explicit flag of its feed.
  Remote flags can change with the target. Live rows use the parent flag and `not_explicit` can remove them.
  This revision has no operator override. See `src/api.rs:5808`, `src/db.rs:1342`, `src/query.rs:3884` and `src/search.rs:734`.
- **Live list.** A matching feed can change membership, the last pair, the cursor or `has_more`.
  Each row uses its parent title, image and flag, its links, streams, relay values, status and times.
  Feed filters can also read the search index. The live row uses no publisher agreement.
  See `src/db.rs:2613`, `src/query.rs:6022`, `src/query.rs:6143` and `src/search.rs:979`.
- **Representation.** The path, group, GUID and includes select the feed answer. An earlier GUID can give a replacement with 404.
  For live reads, the view, status, relay and time filters, shared filters, limit and cursor select the answer.
- **Node.** The envelope contains the API version and node public key. It omits the binary revision.
  A software change can change fields, URL checks or serialization with the same stored data.
  See `src/query.rs:148`, `src/query.rs:2540`, `src/query.rs:3191` and `src/query.rs:5825`.

### Lookup cost and frequency of changes

The SQL test used Python 3.14.10 and SQLite 3.54.1.
Each row starts with a new read connection, then 50 repeats with the statement cache.
Each result is one integer. The times include execution and retrieval.
`sql.json` gives each SQL statement and its full `EXPLAIN QUERY PLAN` output.

`inventory.py`

| Lookup | Sequence | SQL µs |
| --- | --- | --- |
| subject small | 656396 | 374.796 / 10.270 / 12.710 / 26.459 |
| subject median | 696442 | 127.049 / 12.700 / 13.790 / 20.590 |
| subject large | 447493 | 529.084 / 24.400 / 30.150 / 43.250 |
| log | 705078 | 29.879 / 3.580 / 3.790 / 4.770 |
| feed small | 656396 | 1233.366 / 221.887 / 266.437 / 280.707 |
| feed median | 696442 | 670.342 / 229.278 / 279.327 / 312.276 |
| feed large | 447984 | 1495.262 / 332.157 / 370.246 / 383.636 |

- The subject query uses `max(+seq)` with `subject_guid=?1`. The plan searches `idx_events_subject`.
  The large feed shows the error. Its last subject record was 447493. A track of that feed had sequence 447984.
- The feed query takes the maximum of five branches. It follows the feed mapping in `src/api.rs:196` for this data.
  The plan searches `idx_events_subject`, `idx_events_track_feed` and `idx_events_routes_feed`.
  It searches `idx_events_type` for track removals, remote track items and GUID changes, then scans the branch results.
  A payload scan in `check.py` confirmed all three maxima. See also `src/db.rs:6461` for the subject collision risk.
- The log query uses `max(seq)`. The plan searches the covering index `idx_events_seq_unique`.
  ADR 0119 uses this sequence for background list updates (`src/query.rs:8002`).

The copy held 364,235 events. The last full UTC day was 2026-12-29.
The 108 events that day had 10 different timestamps in seven different minutes.
On 2026-12-27 UTC, 9,500 events had 9,341 different timestamps in 280 different minutes (`inventory.py`).
These counts use `created_at`. They do not give commit times or the number of transactions.

Each new sequence changes a validator for the full log. This also applies to unrelated feeds.

### Hash of the full answer

The script timed `hashlib.sha256(body).digest()` after each HTTP read.
The times give only the cost of the hash.
With a matching hash, the node can send 304 without a body. The node must first read and serialize the answer.

`bench.py`

| Body | Bytes | SHA-256 µs |
| --- | --- | --- |
| get-small | 3882 | 29.299 / 4.420 / 6.200 / 10.750 |
| get-median | 6429 | 27.360 / 5.820 / 8.760 / 34.630 |
| get-large | 215013 | 129.289 / 98.138 / 122.659 / 124.039 |
| get-pod | 80184 | 54.449 / 38.419 / 49.939 / 52.789 |
| get-playlist | 128413 | 81.819 / 65.170 / 80.849 / 87.389 |
| m-now | 1511 | 12.110 / 3.300 / 4.110 / 5.150 |
| m-upcoming | 166 | 9.670 / 2.560 / 3.300 / 3.900 |
| m-ended | 7264 | 15.610 / 5.900 / 7.410 / 15.400 |
| p-now | 1007 | 10.800 / 2.980 / 3.800 / 37.509 |
| p-upcoming | 1428 | 11.870 / 3.769 / 4.070 / 14.490 |

**Recommendation.** Reject the feed and log sequences as validators.
If phone traffic measurements justify a change, test a body hash on the two GETs.
Use `If-None-Match` and 304 only with a stored body for the same node, path and query.
The client must keep that body and handle a missing copy.

Estimate 6 to 10 files and 250 to 450 lines for headers, client storage and tests.
This changes HTTP answers on existing paths. An ADR should specify the client and server rules.
The risk is reuse of stale or incorrect data. The hit rate and proxy behavior remain open.

## Finding 11. The SQL of a track batch

**Confirmed.** ADR 0127 §4 requires the same track reader as the individual GET.
One POST gets one reader and calls `read_feed_track` for each pair (`src/query.rs:4660`, `src/query.rs:4754`).
The handler releases the reader before HTTP serialization. The batch has a maximum of 100 pairs.

- `mix` uses the first 100 music feeds with tracks in GUID sequence and the first track GUID of each.
- `one` uses the first 100 track GUIDs of the large release. The shorter lists use the first 1 or 10 pairs.
- `N` has no include (`information.rs:928`).
- `E` uses `include=source_enclosures` (`feed_page.rs:897`).
- `P` uses `include=payment_routes` (`boost/episode_songs.rs:681`).

The playback GET can include payment data and media. For episodes it also uses local and remote splits
(`boost/track_value.rs:64`). The batch callers above do not send those combinations.

The release binary gave the HTTP times. A second binary counted statements with `SQLITE_TRACE_STMT` during each batch.

Each hit costs one track SELECT. E adds one enclosure SELECT.
P adds one payment SELECT and one feed SELECT if the track has no payment rows.
That fallback occurred for 10 of 100 mixed tracks and all 100 tracks of one feed.
See `src/query.rs:2400`, `src/query.rs:1846`, `src/query.rs:3444` and `src/query.rs:3529`.

`bench.py`, `patch.py`

| Set | Pairs | Include | Statements | Bytes | HTTP ms |
| --- | --- | --- | --- | --- | --- |
| mix | 1 | N | 1 | 1294 | 0.644 / 0.268 / 0.374 / 0.415 |
| mix | 1 | E | 2 | 1807 | 0.899 / 0.377 / 0.483 / 0.749 |
| mix | 1 | P | 3 | 1635 | 0.751 / 0.310 / 0.452 / 0.461 |
| mix | 10 | N | 10 | 10903 | 1.182 / 0.636 / 0.874 / 1.120 |
| mix | 10 | E | 20 | 16070 | 1888.477 / 1.316 / 4.408 / 6.099 |
| mix | 10 | P | 21 | 13616 | 1.799 / 0.946 / 1.025 / 1.168 |
| mix | 100 | N | 100 | 111353 | 6.685 / 4.246 / 5.405 / 7.591 |
| mix | 100 | E | 200 | 163634 | 34.495 / 9.581 / 12.745 / 16.684 |
| mix | 100 | P | 210 | 139950 | 257.411 / 7.540 / 8.994 / 13.820 |
| one | 1 | N | 1 | 1345 | 0.754 / 0.283 / 0.331 / 0.347 |
| one | 1 | E | 2 | 1822 | 0.908 / 0.338 / 0.475 / 0.505 |
| one | 1 | P | 3 | 1527 | 0.768 / 0.325 / 0.400 / 0.463 |
| one | 10 | N | 10 | 11824 | 1.217 / 0.663 / 0.960 / 1.004 |
| one | 10 | E | 20 | 16593 | 2.451 / 1.405 / 2.127 / 4.196 |
| one | 10 | P | 30 | 13644 | 1.927 / 1.067 / 1.198 / 1.550 |
| one | 100 | N | 100 | 114675 | 7.786 / 4.548 / 6.988 / 9.462 |
| one | 100 | E | 200 | 161721 | 12.133 / 8.498 / 12.435 / 13.008 |
| one | 100 | P | 300 | 132875 | 12.500 / 9.964 / 12.070 / 14.469 |

At 100 pairs, E had the highest median for the mixed set. P had the highest median for one feed.
A miss can add group and replacement checks (`src/query.rs:4669`). The counts above apply to hits.

### Parallel calls

The pool has eight readers and a five-second checkout limit (`src/db_pool.rs:104`, `src/db_pool.rs:148`).
Each wave sent N copies of the playlist GET or the 100-pair mixed E batch.
The GET gave 128,413 bytes. The POST gave 163,634 bytes.

The script sent one more call after the other sends, with a minimum of 0.5 ms from the start.
One connection served each call position. All calls in a wave finished before the next wave.

- With playlist load, the small call was a one-pair mixed N batch, 1,294 bytes.
  Alone it took 0.502 / 0.268 / 0.415 / 1.877 ms in the instrumented node.
- With batch load, the small call was the bare GET of Abstractions, 1,037 bytes.
  Alone it took 0.869 / 0.423 / 0.581 / 0.672 ms in that node.
- The first HTTP value uses the first send of wave one. Each repeat column uses all N calls in waves 2 to 51.
  Wave time includes the small call. The individual times include client scheduling.

`parallel.py`, `bench.py`

| Load | N | Call ms | Wave ms | Small HTTP ms |
| --- | --- | --- | --- | --- |
| feed | 1 | 8.247 / 6.578 / 7.888 / 8.624 | 8.267 / 6.593 / 7.903 / 8.639 | 1.150 / 0.274 / 0.807 / 1.712 |
| feed | 4 | 34.186 / 16.374 / 34.491 / 43.384 | 61.891 / 18.037 / 38.192 / 43.472 | 9.180 / 0.929 / 5.384 / 6.459 |
| feed | 8 | 29.815 / 11.010 / 14.123 / 22.677 | 31.822 / 13.709 / 17.737 / 22.745 | 22.966 / 0.796 / 8.079 / 10.536 |
| feed | 16 | 36.347 / 15.659 / 23.461 / 26.809 | 44.638 / 23.774 / 26.425 / 27.255 | 30.856 / 8.760 / 17.462 / 17.988 |
| feed | 32 | 23.964 / 25.967 / 43.254 / 49.245 | 71.689 / 44.313 / 47.979 / 51.849 | 3.370 / 1.092 / 37.490 / 40.288 |
| batch | 1 | 11.063 / 9.815 / 11.731 / 13.756 | 11.082 / 9.832 / 11.749 / 13.774 | 1.112 / 0.702 / 2.310 / 2.826 |
| batch | 4 | 44.459 / 33.188 / 37.954 / 39.453 | 44.472 / 34.093 / 39.110 / 39.673 | 3.050 / 1.389 / 2.051 / 2.265 |
| batch | 8 | 102.015 / 84.168 / 88.526 / 91.611 | 102.031 / 86.633 / 90.237 / 91.641 | 4.388 / 2.606 / 81.744 / 83.271 |
| batch | 16 | 96.031 / 109.815 / 175.308 / 180.625 | 193.697 / 173.943 / 180.206 / 180.843 | 185.637 / 3.038 / 103.345 / 155.062 |
| batch | 32 | 69.898 / 203.064 / 338.458 / 351.467 | 350.937 / 339.498 / 349.850 / 351.729 | 8.193 / 4.171 / 252.634 / 280.232 |

The instrumented copy measured checkout and work after checkout in the blocking task.
Peak counts the readers in use by the handlers. This count includes the small call. The timer excludes the time before the blocking task starts.

The first work and checkout values are for the first load call to complete its SQL in wave one.
The next values use all load calls in the 50 repeats. The small column uses one checkout each wave.
The small call can use a reader before some load calls. These runs do not guarantee queue position.

`parallel.py`, `bench.py`, `patch.py`

| Load | N | Peak | Checkout ms | Work ms | Small checkout ms |
| --- | --- | --- | --- | --- | --- |
| feed | 1 | 2 | 0.010 / 0.006 / 0.009 / 0.020 | 7.979 / 5.525 / 6.711 / 6.826 | 0.010 / 0.006 / 0.009 / 0.024 |
| feed | 4 | 5 | 0.008 / 0.006 / 0.009 / 0.045 | 10.700 / 8.914 / 12.489 / 14.775 | 0.008 / 0.006 / 0.008 / 0.018 |
| feed | 8 | 8 | 0.008 / 0.006 / 0.228 / 1.932 | 18.849 / 10.185 / 13.163 / 16.421 | 0.004 / 0.007 / 7.645 / 8.791 |
| feed | 16 | 8 | 0.007 / 0.999 / 13.697 / 16.849 | 20.541 / 9.631 / 14.303 / 18.690 | 31.898 / 0.007 / 16.809 / 17.984 |
| feed | 32 | 8 | 0.020 / 18.691 / 41.052 / 54.485 | 17.514 / 11.296 / 18.168 / 32.410 | 64.058 / 35.961 / 49.238 / 54.412 |
| batch | 1 | 2 | 0.009 / 0.007 / 0.008 / 0.093 | 11.362 / 9.071 / 11.383 / 11.970 | 0.011 / 0.006 / 0.008 / 0.008 |
| batch | 4 | 5 | 0.007 / 0.006 / 0.009 / 0.028 | 45.880 / 35.979 / 41.922 / 46.708 | 0.010 / 0.006 / 0.009 / 0.021 |
| batch | 8 | 8 | 0.007 / 0.006 / 1.888 / 5.317 | 96.806 / 84.992 / 92.391 / 96.336 | 0.013 / 0.007 / 83.184 / 85.049 |
| batch | 16 | 8 | 0.009 / 4.964 / 100.277 / 112.590 | 99.252 / 85.021 / 99.953 / 112.169 | 0.011 / 0.009 / 153.275 / 176.889 |
| batch | 32 | 8 | 0.012 / 107.398 / 270.842 / 300.148 | 89.262 / 83.860 / 99.267 / 113.995 | 90.356 / 0.008 / 260.376 / 293.415 |

All eight readers were in use together. The maximum measured checkout for these waves was 300.148 ms.
No checkout reached five seconds. All calls in the load tables gave 200.

With 32 batches, the p95 of the small GET was 252.634 ms.

The instrumented run gave a checkout p95 of 260.376 ms. The HTTP and checkout samples came from different runs.

### Rate limit

The default is 50 calls each second with a burst of 100 for one IP address (`src/api.rs:370`, `src/api.rs:429`).
Five waves of 32 mixed E batches with 100 pairs gave 160 answers with status 200 (`parallel.py`).
With 51 waves of 32 one-pair N batches, 103 gave 200 and 1,529 gave 429 (`repeat.py`).
The measurements used a rate and burst of 100,000 to prevent refusals.

### Check of prepared statements

A third binary used `prepare_cached` for the track, enclosure and two payment queries.
The reader cache holds 64 statements (`src/db_pool.rs:24`). All six 100-pair answer hashes matched.
The cache did not always reduce the times.

`cache.py`, `cached.py`, `bench.py`

| Set | Include | Bytes | HTTP ms |
| --- | --- | --- | --- |
| mix | N | 111353 | 11.194 / 7.643 / 11.622 / 12.612 |
| mix | E | 163634 | 11.526 / 8.732 / 10.312 / 10.946 |
| mix | P | 139950 | 33.962 / 16.516 / 19.600 / 25.369 |
| one | N | 114675 | 6.160 / 5.107 / 6.450 / 13.104 |
| one | E | 161721 | 17.071 / 8.738 / 10.655 / 16.761 |
| one | P | 132875 | 11.631 / 8.951 / 10.608 / 12.010 |

With 32 mixed E batches, the cached wave took 532.369 / 519.440 / 641.589 / 656.196 ms.
The small GET took 5.815 / 6.279 / 310.278 / 408.114 ms (`cached.py`, `parallel.py`).
Two more starts gave these results for one mixed E batch of 100 tracks.

`paired.py`, `bench.py`, `cache.py`

| Node | Bytes | HTTP ms |
| --- | --- | --- |
| control | 163634 | 10.647 / 8.858 / 12.394 / 18.997 |
| cached-control | 163634 | 18.143 / 10.784 / 18.222 / 18.858 |

The cache alone does not decrease the time of parallel batches. The next section gives the cause.

### The cause of the slow parallel batches

The main session added this section after the first report.
Eight parallel batches took approximately nine times as long as one batch, although eight readers did the work.
Two locks cause most of this time.

1. SQLite counts its memory use. Each SQLite allocation takes one lock that the full process shares.
   The setting `SQLITE_CONFIG_MEMSTATUS` controls this count, and it is on by default.
2. The release image uses Alpine, thus the musl C library (`Dockerfile`). SQLite uses the memory allocator of musl.
   That allocator also has one lock. The node uses mimalloc only for the Rust code.

A batch compiles its SQL again for each pair. The compilation makes many allocations.
An instrumented run used no include. The compilation of the track SQL took 2.8 ms of a batch of 4.1 ms.
With eight parallel batches, it took 23.5 ms. With the count off, it took 3.9 ms.

The table gives the median wave time in milliseconds for the mixed E batch of 100 pairs. Each cell gives two runs.
`count off` calls `sqlite3_config` before SQLite starts. `mimalloc for C` uses the `override` feature of the mimalloc crate.

`ab.py`, `ab_musl.py`

| C library | Change | 1 batch | 8 batches | 32 batches |
| --- | --- | --- | --- | --- |
| glibc | none | 10.4, 10.8 | 85.5, 92.7 | 335.8, 354.8 |
| glibc | count off | 9.0, 9.0 | 15.5, 15.6 | 55.8, 57.4 |
| glibc | `prepare_cached` | 12.3, 9.6 | 136.7, 131.9 | 520.8, 509.7 |
| glibc | `prepare_cached`, count off | 10.1, 12.9 | 16.9, 26.4 | 59.9, 67.7 |
| musl | none | 18.3, 16.9 | 199.4, 165.1 | 682.7, 774.3 |
| musl | count off | 12.8, 15.0 | 77.8, 99.6 | 326.9, 464.7 |
| musl | `prepare_cached`, count off | 13.0, 15.6 | 136.2, 217.0 | 435.0, 892.9 |
| musl | mimalloc for C | 10.1, 10.5 | 91.9, 107.9 | 370.9, 514.3 |
| musl | mimalloc for C, count off | 24.9, 9.5 | 39.4, 16.7 | 59.3, 71.9 |

An earlier pair of musl runs gave 176.3 and 163.3 ms for eight batches, and 77.1 and 75.2 ms with the count off.
Thus the release image needs the two changes together.
With the two changes, 32 parallel playlist reads took 74.6 and 47.0 ms. Without them they took 94.2 and 117.4 ms.

Other sessions used the host during these runs, so some values are too high.
The musl binary came from the musl target of Rust 1.93.1 on the test host, not from the Alpine image.
The effect on the primary is not measured. It depends on its processor count and on how many reads occur together.

### The change and its memory

The change sets the count to off and uses mimalloc for the C code
([task file](../tasks/sqlite-memory-locks-task-001.md)).
The first test of the change showed a higher peak of memory for writes. Mimalloc kept free memory for some time.
The value `MIMALLOC_PURGE_DELAY=0` returns free memory immediately, and the image sets it.

The table gives the peak resident memory from `os.wait4`, in MiB, and the median wave time in ms.
The two rows of times come from new runs with a low load on the host.

The test builds did not map the database file into memory. Thus the peak is near the `anon` value plus the program file.
Each build used musl. Each memory cell gives the median and then the range of the runs.

`sqlite-locks/repeat.py`, `sqlite-locks/show.py`

| Load | Runs | Before | Change, no delay value | Change, delay 0 |
| --- | --- | --- | --- | --- |
| 1,024 ingests, MiB | 6 | 175 (172 to 177) | 227 (220 to 235) | 167 (161 to 168) |
| 5,120 ingests, MiB | 2 | 185 (176 to 193) | not measured | 190 (187 to 192) |
| Parallel reads, MiB | 4 | 466 (444 to 493) | 426 (407 to 434) | 347 (302 to 373) |
| Timed waves, MiB | 3 | 336 (332 to 337) | 351 (345 to 357) | 262 (260 to 265) |
| 8 batches, ms | 3 | 163 | 13 | 14 |
| 32 batches, ms | 3 | 636 | 46 | 54 |

The answers of the variants had the same hashes.
With only the count off, 8 batches took 76 ms and 32 batches took 291 ms. Thus the two parts are necessary.
For 5,120 ingests, the ranges overlap. Two runs do not show a difference.

These points are open: the Alpine image, the `anon` value of its container, and the effect on the primary.
`src/` and the crawler do not read the SQLite memory count and set no heap limit.

## Reproduction

These commands start in the repository root.
The scripts in `target/index-requests/` retain the SQL, HTTP paths, bodies, timers and checks.
`bench.py` starts each binary with a new environment and stops it at the end of the test.
The second command block shows how the scripts start `base/node`. The scripts supply these settings automatically.

```sh
cd target/index-requests
bash prepare.sh
bash build.sh base >build.log 2>&1
bash build.sh probe >probe.log 2>&1
base/node --version
python3 inventory.py >inventory.log
python3 bench.py serial prototype trace >serial.log 2>&1
python3 parallel.py >parallel.log 2>&1
python3 check.py >check.log 2>&1
python3 -u repeat.py >repeat.log 2>&1
bash build.sh cached >cached-build.log 2>&1
python3 cached.py >cached.log 2>&1
python3 alternate.py >alternate.log 2>&1
python3 paired.py >paired.log 2>&1
python3 tables.py detail livepages batches pools validators extra cached
python3 more.py
bash vary_build.sh
python3 vary.py
python3 ab.py
python3 ab_musl.py
bash cleanup.sh
```

```sh
env -i BIND=127.0.0.1:18967 DB_PATH=test.db KEY_PATH=key NODE_MEDIUMS=music,podcast \
  CRAWL_TOKEN=local-test RUST_LOG=info REQUEST_TIMING_INTERVAL_SECS=1 TMPDIR="$PWD" \
  RATE_LIMIT_RPS=100000 RATE_LIMIT_BURST=100000 base/node
```

`build.sh` copies the source into each test directory. It sets `CARGO_TARGET_DIR` and `TMPDIR` in the measurement directory.
Cargo can skip a build when two copies have the same package and older file times.
Before each build, change the time of the source files. Then compare the hashes of the binaries.

For musl, add `--target x86_64-unknown-linux-musl` and set `CC_x86_64_unknown_linux_musl=musl-gcc`.

Only the test copies have changes. The release command is
`cargo build --manifest-path "$d/Cargo.toml" --locked --offline --release --bin stophammer`.
The two rate checks omit the rate variables. The SQL count uses `COUNT_SQL=1` only in the instrumented copy.

The tests stopped all nodes. The cleanup removed the database copy, its WAL, its shared memory file and the test key.
The file sizes and modification times of the three source files matched before and after the tests (`before.txt`, `after.txt`).
