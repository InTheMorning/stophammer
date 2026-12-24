# ADR 0135 Task 001: The Explicit Flag And The Filter `not_explicit`

Owner: [ADR 0135](../adr/0135-an-operator-marks-content-as-explicit.md) §2
to §4.

Repository: `stophammer`, branch `main`.

## Goal

Each row of §3 item 3 gives the effective explicit flag, and the shared filter
takes `not_explicit`. The two phone apps need both (musicindex ADR 0164
R-EXPLICIT-4).

This task has no operator marks. Thus §1, §3 item 5, §5, §6 and §7 are not in
its scope. Subsequent tasks hold them.

## Rules

1. A feed is explicit when `feeds.explicit` is set. A track is explicit when
   `tracks.explicit` or the `feeds.explicit` of its feed is set (§2).
2. Two functions in `src/db.rs` give the SQL expression of the effective flag:
   one for a feed alias, and one for a track alias with a feed alias. Each
   read and the filter use them. A null value of a missing row gives 0. The
   task of the marks then changes only these two functions.
3. `explicit` of `FeedResponse` and `TrackResponse` gives the effective flag.
   The new `declared_explicit` gives the stored value of the row. Only these
   two types have `declared_explicit`.
4. These types get `explicit: bool`: `ArtistTrackItem`, `TrackSummary`,
   `LiveItemResponse` and `LiveItemListResponse`. A live item gives the flag of
   its feed.
5. `SearchResponseItem` gets `explicit: Option<bool>`. The key is in each
   response. It is null only when the record of the row is gone.
6. `FeedRemoteItemResponse` gets `remote_explicit: Option<bool>`. With a
   `remote_item_guid`, it gives the flag of that track. With no
   `remote_item_guid`, it gives the flag of the named feed. It is null when
   the node does not hold that track or feed.
7. `PublisherResponse` gets `remote_explicit: Option<bool>`, the flag of the
   named feed, or null. Items 6 and 7 use the group rule of the other
   `remote_` fields. They add no database query.
8. `cover_image_urls` does not use the image of an explicit release, on a
   `publisher` row and on a `name` row, with a filter and with no filter.
9. The quality score does not change.
10. `not_explicit` applies to `feed`, `track`, `publisher` and `person`. Its
    only value is `true`. A different value and a second `not_explicit` give
    `invalid_filter`.
11. `not_explicit` is not in `exclusion_count` and not in `has_positive`. Thus
    a search with only this field gives `missing_positive_term`.
12. `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` take `not_explicit`
    with each `medium`, also with `all` and `person`. Each other filter field
    keeps its `unsupported_filter` answer there.
13. `GET /v1/tracks` takes `not_explicit` in its SQL, before the limit and with
    a cursor. The route continues to ignore the other field names, because
    `artist` is its own parameter. With no `not_explicit`, its SQL and its
    query plan do not change.
14. `list_filters` gets `"tracks": {"track": ["not_explicit"]}`. The table
    `SEARCH_FILTERS` gives the other entries.

## Base components

| Component | Status | Location | Reason |
| --- | --- | --- | --- |
| Table of the filter fields | extend | `src/query.rs` | One new row in `SEARCH_FILTERS`. `SearchFilterSpec::repeats` gives false for it. |
| Parser of the filter fields | extend | `src/query.rs` | `check_filter_types` and `parse_filter_fields` get the field and the exception of rule 12. |
| Values and conditions of the filter | extend | `src/search.rs` | `ValueFilters` gets one `bool`. `push_conditions`, `needs_feed` and `needs_track` read it for each `FilterRows` value. |
| Summary of a named feed and of a named track | extend | `src/query.rs` | `NamedFeedSummary` and `NamedTrackSummary` get the flag, so no query is new. |
| Images of a name row | extend | `src/query.rs` | `music_feed_artist_rows` gives no image for an explicit release. |
| List of the capabilities | extend | `src/query.rs` | `list_filter_capabilities` gets the entry `tracks`. |
| Document of the API | extend | `src/openapi.rs` | The parameter text and the examples, as for `agreed_role_other_than`. |
| Test setup | reuse | `tests/common/mod.rs` | The helpers make a database, feeds and tracks. |
| Test of a list filter | reuse | `tests/adr0126_list_filter_tests.rs` | The pattern for the requests and the capabilities. |

## Acceptance Criteria

Mechanical, in `tests/adr0135_explicit_flag_tests.rs`:

1. A track with the value false in a feed with the value true gives `explicit`
   true and `declared_explicit` false on the track read. A track with the value
   true in a feed with the value false does not change the feed.
2. Each type of rules 4 to 7 gives true and false correctly. A remote item
   that the node does not hold gives null. An entry that names an explicit
   track of a feed that is not explicit gives true.
3. A search row gives `explicit` for `feed`, `track`, `publisher` and `person`.
4. `cover_image_urls` holds no image of an explicit release on the search with
   `include=link_facts` and on `GET /v1/artist-names`.
5. With `not_explicit=true`, these requests give full pages with no explicit
   row, and a cursor walk gives each other row one time: the search with a word
   and each sort, `/v1/feeds/recent`, `/v1/feeds/by-name`, `/v1/tracks`,
   `/v1/recent-tracks`, `/v1/live-items` and `/v1/artist-names`. The
   `release_count` of a `name` row counts only the kept releases.
6. `medium=all` and `medium=person` take the field on the two feed lists.
   `medium=all&title=x` continues to give `unsupported_filter`.
7. `not_explicit=false`, `not_explicit=1`, an empty value and a second field
   give `invalid_filter`. The search with only the field gives
   `missing_positive_term`. The field with 10 exclusions gives `200`.
8. `search_filters` names the field for its four types. `list_filters` names
   it for each route, and `tracks` names only this field.
9. `tests/openapi_document_tests.rs`, the ADR 0044 guards and the query plan
   tests pass.

Visual: none in this repository.

## Documents

- `docs/API.md`: each new field, the changed meaning of `explicit`, the filter
  rows and the capabilities example.
- `tests/fixtures/v1-schema-fields.json` and `docs/openapi.json`, as
  `AGENTS.md` "New API Endpoint" gives.
- The main session changes `AGENTS.md` and the ADR.

## Checks

```bash
cargo build && cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

## Rules For The Delegate

- Read `AGENTS.md` and `/home/citizen/.agents/skills/asd-ste100/SKILL.md`
  first. Write each comment and each document text in that style.
- Do not commit. Do not run a Git write command. Do not change the ADR,
  `AGENTS.md` or a file outside this repository.
- Do not weaken an existing test. When a test compares a full row, add the new
  field to its expected value.
- Put large temporary files in `target/`, not in `/tmp`. Delete them at the
  end.
- Report the changed files, the result of each check and each open point.
