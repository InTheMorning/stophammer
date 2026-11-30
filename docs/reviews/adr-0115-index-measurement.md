# ADR 0115 Index Measurement

Date: 2026-11-30

## Result

The selected key is `remote_item_guid`. Its summed median time was lower by
11,689 ns, or 1.5% of the smaller sum. The difference between the keys is
small.

The generated database has 2,000 music tracks, 200 podcast feeds and 50,000
remote VTS rows. One song has 500 plays. One item GUID belongs to 20 music
tracks.

Each candidate index served each item lookup. Each plan avoided a full scan of
`value_time_splits`. This measurement uses a reduced schema and copied SQL.
The measurement does not use the Rust functions. The median is the median of 20 runs, in
nanoseconds. Times depend on the host and do not measure a production database.

| Key | Page median | One-song counts median | Set counts median | Sum |
|---|---:|---:|---:|---:|
| `remote_item_guid` | 118,379 | 175,463 | 507,254 | 801,096 |
| `remote_item_guid, remote_feed_guid` | 126,368 | 180,998 | 505,419 | 812,785 |

Each candidate index gave these plans for the three reads. The set read used
three item values, so SQLite reported a range search.

```text
page: SEARCH value_time_splits USING INDEX candidate (remote_item_guid=?)
      USE TEMP B-TREE FOR GROUP BY
one:  SEARCH value_time_splits USING INDEX candidate (remote_item_guid=?)
      USE TEMP B-TREE FOR GROUP BY
      USE TEMP B-TREE FOR count(DISTINCT)
set:  SEARCH value_time_splits USING INDEX candidate (remote_item_guid=?)
      USE TEMP B-TREE FOR GROUP BY
      USE TEMP B-TREE FOR count(DISTINCT)
```

```python
import statistics
import sqlite3
import time

db = sqlite3.connect(":memory:")
db.executescript("""
CREATE TABLE feeds(feed_guid TEXT PRIMARY KEY, medium_group TEXT);
CREATE TABLE tracks(feed_guid TEXT, track_guid TEXT, hidden INTEGER DEFAULT 0,
                    pub_date INTEGER, title TEXT, image_url TEXT);
CREATE TABLE value_time_splits(source_feed_guid TEXT, source_track_guid TEXT,
 form TEXT, start_time_secs REAL, remote_feed_guid TEXT, remote_item_guid TEXT);
""")
for i in range(2000):
    db.execute("INSERT INTO feeds VALUES(?, 'music')", (f'm{i}',))
    db.execute("INSERT INTO tracks VALUES(?, ?, 0, NULL, 'Song', NULL)",
               (f'm{i}', f's{i}'))
for i in range(200):
    db.execute("INSERT INTO feeds VALUES(?, 'podcast')", (f'p{i}',))
    episode_count = 500 if i == 0 else (249 if i <= 148 else 248)
    for j in range(episode_count):
        track = f'e{i}-{j}'
        db.execute("INSERT INTO tracks VALUES(?, ?, 0, ?, 'Episode', NULL)",
                   (f'p{i}', track, j))
        item = 's0' if i == 0 else f's{1 + ((i * 250 + j) % 1999)}'
        db.execute("INSERT INTO value_time_splits VALUES(?, ?, 'remote', 1.5, 'm0', ?)",
                   (f'p{i}', track, item))
for i in range(20):
    db.execute("INSERT INTO tracks VALUES(?, 'shared-item', 0, NULL, 'Duplicate', NULL)",
               (f'm{i}',))
db.commit()

queries = {
 'page': "SELECT source_feed_guid, source_track_guid, COUNT(*), MIN(start_time_secs) "
         "FROM value_time_splits WHERE remote_item_guid='s0' GROUP BY source_feed_guid, source_track_guid LIMIT 51",
 'one': "SELECT COUNT(DISTINCT source_feed_guid), COUNT(*) FROM "
        "(SELECT source_feed_guid, source_track_guid FROM value_time_splits "
        "WHERE remote_item_guid='s0' GROUP BY source_feed_guid, source_track_guid)",
 'set': "SELECT remote_item_guid, COUNT(DISTINCT source_feed_guid), COUNT(*) "
        "FROM value_time_splits WHERE remote_item_guid IN ('s0','s1','s2') "
        "GROUP BY remote_item_guid, source_feed_guid, source_track_guid",
}
for key in ('remote_item_guid', 'remote_item_guid, remote_feed_guid'):
    for name, query in queries.items():
        db.execute('DROP INDEX IF EXISTS candidate')
        db.execute(f'CREATE INDEX candidate ON value_time_splits({key})')
        plan = list(db.execute('EXPLAIN QUERY PLAN ' + query))
        samples = []
        for _ in range(20):
            start = time.perf_counter_ns()
            list(db.execute(query))
            samples.append(time.perf_counter_ns() - start)
        print(key, name, plan, statistics.median(samples))
```

## Limits

The database copy available on 2026-11-30 had no podcast feed. The generated
database supports a repeatable measurement, but it does not measure production
data. Measure again after deploy when the node holds podcast feeds.
