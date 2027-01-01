# ADR 0126: The Lists And Their Rows

## Status
Accepted

- Accepted: 2026-12-09, on the request of the orchestrator for the operator
  (musicindex-research `4511aed`,
  `research_notes/search/global-host-filter-findings.md`, section
  "Orchestrator Check").
- Supersedes: [ADR 0099](archive/0099-the-lists-and-their-rows.md), The Lists
  And Their Rows. Items 1 to 52 of this ADR are items 1 to 52 of ADR 0099,
  with the changes of the three ADRs below. ADR 0099 had three "Changed by"
  lines, so the change of items 53 to 62 needs one current ADR for the area.
- Changed by: [ADR 0128](0128-a-list-gives-the-newest-tracks.md) §5 and §7,
  for items 53, 54 and 61. Accepted on 2026-12-10. `GET /v1/recent-tracks`
  takes the filter with the row type `track`.
- Changed by: [ADR 0133](0133-a-filter-keeps-the-feeds-with-an-agreed-role.md)
  §2, for item 53. Accepted on 2026-12-21. The shared filter gets the
  positive field `agreed_role_other_than` for the row type `publisher`.
- Changed by: [ADR 0135](0135-an-operator-marks-content-as-explicit.md) §3 and
  §4, for items 14, 30 and 53 to 55. Accepted on 2026-12-24. The lists take
  `not_explicit`, and `cover_image_urls` leaves out the explicit releases.
- Revised: 2026-12-12, on the request of the orchestrator for the operator
  (musicindex-lib `docs/tasks/api-task-032.md` open choice 6, musicindex ADR
  0143 state 3). Item 14 adds `one_way_link_count`. It is a `v1` addition
  (ADR 0044 §4).
- Revised: 2026-12-21, on the request of the orchestrator for the operator
  (musicindex ADR 0021 R-ART-3 item 2, ADR 0040 R-ART-7 and ADR 0156 item
  21). Items 14 and 30 add `cover_image_urls`, so a client can show a mosaic
  for a row with no own image. It is a `v1` addition (ADR 0044 §4).
- Revised: 2026-12-25, on the request of the orchestrator for the operator
  (musicindex ADR 0169 R-SINGLES-4 item 3). Item 53 adds the exclusion
  `not_tracks` of ADR 0100 item 19 for the row types `feed` and `track`. It is
  a `v1` addition (ADR 0044 §4).
- Revised: 2026-12-31, on the request of the orchestrator of that date, found
  by musicindex-lib. Item 49 adds `remote_release_date`, and item 51 adds its
  capability. It is a `v1` addition (ADR 0044 §4).
- Restates: the change of [ADR 0110](0110-a-node-holds-a-set-of-medium-groups.md)
  §6 and §7 to ADR 0099, in item 6. ADR 0110 stays current and owns the
  rules of the groups.
- Restates: the change of [ADR 0102](0102-a-publisher-view-shows-its-playlists.md)
  §3 and §7 to ADR 0099 items 14 and 51, in items 14 and 51.
- Restates: the change of [ADR 0119](0119-a-list-in-memory-is-built-in-the-background.md)
  to ADR 0099 item 36 and its invariant, in item 36.
- Changes: [ADR 0119](0119-a-list-in-memory-is-built-in-the-background.md)
  §2. A read with a filter of item 53 reads the index rows of the filter
  beside the copy (item 59).
- Restates: the change of ADR 0091 §2 to ADR 0059 §1, in item 49.
- Restates: the change of ADR 0092 to ADR 0076 §3, in item 14.
- Uses: [ADR 0049](archive/0049-publisher-relationships-are-rss-facts.md) for
  the `publisher` view, the role tokens (§6), the confirmed links (§6a) and the
  artist count (§7). [ADR 0061](0061-a-publisher-read-counts-its-listed-artists.md)
  for `confirmed_release_artists`.
  [ADR 0069](0069-an-album-confirms-each-credit.md) §3a for `album_names_rank`.
  [ADR 0076](0076-a-named-feed-entry-states-its-confirmation.md) for
  `two_way_validated` on a named feed entry, the filter `named_feed_guid` and
  the link facts of a search row.
  [ADR 0100](0100-the-search.md) for the search index, `q`, the filters, their
  value rules, the error body and the rank. This ADR does not change it.
  [ADR 0124](0124-a-search-filters-publisher-feeds-by-role.md) §1 to §4 for
  `role` and `not_role`.
  [ADR 0064](0064-a-live-item-is-an-rss-fact.md) §6 for
  `GET /v1/live-items`. ADR 0044 §4 for a `v1` addition.

## Date
2026-12-09

## Context

- ADR 0099 of 2026-11-14 was the one current ADR of the lists. ADR 0110,
  ADR 0102 and ADR 0119 then changed it. The global rule of
  `CLAUDE.md` §Consolidate A Changed Decision permits no fourth change.
- On 2026-12-09 the orchestrator sent a request that the operator approved.
  The lists must take the filter set of `GET /v1/search`, so that an app
  can apply one global filter, for example `-host:wavlake.com`, to each list.
- On 2026-12-09 the five list routes of item 53 ignored `not_host` and gave
  `200` with the same body. `ListQuery` in `src/query.rs` has no filter field.
- `GET /v1/hosts` gave 9,183 of 10,416 feeds (88.2%) with the hosts
  `wavlake.com` and `feeds.wavlake.com`.
- A filter in the client needs 14 requests on `GET /v1/feeds/by-name`, and 17
  requests on the publisher feeds, to fill a page of 20 rows. A search with
  `not_host` fills 20 rows with one request.
- The superseded ADRs keep their context, their evidence, their alternatives
  and their checks in `docs/adr/archive/`. The item map at the end of this ADR
  gives the item of each old section. A citation in code or in a test, for
  example "ADR 0099 item 36" or "ADR 0084 §9", resolves through that map.

## Decision

### Row Rules

1. A field that gives the title of another feed has a field in the same object
   that gives the GUID of that feed. A field `<prefix>feed_title` has the field
   `<prefix>feed_guid`. The guard of this rule holds the list of each pair with
   other names, for example `remote_feed_title` and `resolved_feed_guid` of a
   copy entry.
2. A field that counts items has a route or a filter that lists the same items.
   The decision that adds the count names that list. A review checks this rule,
   because the contract does not record which route lists a count.
3. The OpenAPI document declares each `include` name that a route acts on. The
   node ignores an unknown name, so a client that sends an old name gets no
   error.
4. Items 1 to 3 apply to each `v1` response. A new route follows them in its
   design.
5. The node gives facts, and the client derives a type. The node does not label
   a publisher feed as an artist or as a label (ADR 0061 §4). It does not
   decide that a name and a publisher feed are the same artist, and it does not
   split a credit such as "feat.". It infers no release kind (ADR 0100).
6. Each route, field, include, filter and parameter of this ADR is a `v1`
   addition (ADR 0044 §4). Each route is in the OpenAPI document with the
   schema of its row type.
   - Each route is a route of each group path (ADR 0110 §6.1). It gives only
     the rows of the group of its path (ADR 0110 §6.2).
   - `medium` takes one medium of the group or `all`. With no `medium`, a
     route uses the default medium of the group (ADR 0110 §6.4).
   - A `publisher` row of a path gives only the items of the group of the
     path, and its counts count only those items (ADR 0110 §7.6).

### The Name Keys

7. The identity key, `model::sort_key(text)`, is the text after the
   normalization of ADR 0049 §7:
   1. Remove the white space at the start and at the end.
   2. Replace each internal run of white space with one space.
   3. Change each character to Unicode lowercase.

   The identity key keeps a leading article such as "The", the punctuation and
   the accents.
8. The identity key makes these values: the `key` of a `name` row, the value
   of `artist_key`, the release groups of the artist list, and the artist count
   of ADR 0049 §7. The identity key does not depend on the order key.
9. The order key, `model::order_key(text)`, makes the key of each name
   sequence. It starts with the identity key and takes four steps:
   1. **Fold.** The key takes the NFKD decomposition. Then it removes each
      combining mark, so `ë` and `é` become `e`. A table changes the letters
      that have no decomposition: `ø` to `o`, `æ` to `ae`, `œ` to `oe`, `ß` to
      `ss`, `ł` to `l`, `đ` and `ð` to `d`, `þ` to `th` and `ı` to `i`.
   2. **Numbers.** Each run of ASCII digits gets zeros at its start, to 20
      digits. A longer run does not change. So `2` comes before `10`. NFKD
      changes a full-width digit into an ASCII digit first.
   3. **Group.** When the first character is not a letter from `a` to `z`, the
      key starts with `#`. Digits, symbols, emoji and other scripts are in this
      group. The group comes before `a`.
   4. The key keeps the leading article and the punctuation.

   An empty text gives an empty key, so an empty `from` names no position.
10. Two order keys compare by Unicode code point. This is the byte order of
    UTF-8 and the order of the SQLite `BINARY` collation. In the `#` group, the
    folded text gives the sequence.
11. `tests/fixtures/order-key-vectors.json` gives each input with its
    `sort_key` and its `order_key`. The vectors cover accents, the table of item
    9, digit runs, the `#` group, emoji, other scripts and the empty text. A
    test checks `model::sort_key` and `model::order_key` against each vector.
    A client that merges its own rows with the rows of the node makes the same
    key. musicindex-search holds the one client copy of the order key, and it checks
    that copy against this file. A change to the file needs an ADR, because each
    copy then changes.
12. `feeds.title_sort` and `tracks.title_sort` hold the order key of the title.
    - Each write of a feed or a track makes it. A Rust fill in `open_db` sets
      each null value. Migration 0063 sets each stored value to null, so that
      the fill writes the order key into each row that held the identity key.
    - `feeds.title_sort` has an index. `tracks.title_sort` has no index,
      because the search sorts after a join. An index does not change the API,
      so a subsequent change can add one for a slow query.
    - `title_lower` is not a name key, and it does not change. The search index
      and the event log do not hold a name key.
13. The crate `unicode-normalization` 0.1 gives the NFKD decomposition and the
    test for a combining mark. It brings `tinyvec` and `tinyvec_macros`. Their
    licenses are `(MIT OR Apache-2.0) AND Unicode-3.0` and
    `Zlib OR Apache-2.0 OR MIT`, and `deny.toml` allows each of them. `cargo deny`
    in CI checks the three crates.

### The Link Facts

14. The include name `link_facts` gives these fields on each row of a feed with
    the medium `publisher`. Each field counts only the confirmed links (ADR 0049
    §6a), except `one_way_link_count`:

    | Field | Value |
    |---|---|
    | `two_way_link_count` | The count of the confirmed links |
    | `one_way_link_count` | The count of the `publisher_to_music` rows with `two_way_validated` false |
    | `stated_rels` | The different role tokens of `publisher_rel` over the confirmed links, normalized as ADR 0049 §6 gives, and sorted |
    | `agreed_roles` | The different role tokens of the confirmed links with `role_agreement` `both`, sorted |
    | `confirmed_release_artists` | The value of ADR 0061 §1, over the confirmed links |
    | `release_track_counts` | Item 17 |
    | `two_way_playlist_link_count` | The count of the confirmed `publisher_to_playlist` rows (ADR 0102 §1 and §3) |
    | `cover_image_urls` | At most 4 values of `remote_feed_image_url` of the `publisher` view, in the sequence that follows the table |

    A one-way link has one side only. The feed lists an album, and the album
    does not name the feed or the node does not hold the album. A row with
    `role_agreement` `conflict` is two-way, so it is in neither count. Thus a
    row with the two counts at 0 has no album link, or only conflict rows.
    Some albums name the feed, and the feed does not list them. Such an album
    gives no row to the `publisher` view of the feed and is not in the count.

    `cover_image_urls` reads the rows of the `publisher` view in the sequence
    of the list of the feed. It takes the confirmed `publisher_to_music`
    rows first, then the confirmed `publisher_to_playlist` rows, then the
    one-way rows of `one_way_link_count`. It skips a row with no web image
    URL (ADR 0054 §4). It does not remove a duplicate URL, because the client
    does. The list is empty when no row gives an image.

    A playlist is not a release. A `publisher_to_playlist` row changes no other
    field of this table, no field of items 15 and 17, and no `release_count` or
    `newest_release_at` (ADR 0102 §3).

    `GET /v1/feeds/recent`, `GET /v1/feeds/by-name` and `GET /v1/artist-names`
    take the include. ADR 0076 §3 gives it on a `publisher` row of
    `GET /v1/search`.
15. With `include=link_facts`, each `publisher` row of `GET /v1/artist-names`
    also gives these fields:

    | Field | Value |
    |---|---|
    | `first_named_count` | The count of the confirmed links of `two_way_link_count` whose `album_names_rank` is 1 (ADR 0069 §3a) |
    | `release_artist`, `release_artist_source` | The values of `GET /v1/feeds/recent` for the same feed. Each can be null |

    `first_named_count` is a fallback. A client uses it only for a feed whose
    `agreed_roles` is empty. The node derives no artist from it.
16. Each value of items 14 and 15 is the value that
    `GET /v1/feeds/{guid}?include=publisher` gives for the same feed at the same
    time. The node computes it with the functions of the `publisher` view. A
    row of another medium gives none of the fields. Without the include, no row
    gives them, and the read costs the same as a read with no include. The
    node derives the facts at read time and does not store them. It computes
    them only for the `publisher` rows of the page, except in the build of the
    artist list (item 37).
17. `release_track_counts` is an object. Its key is a track count, as text. Its
    value is the number of releases with that track count. A track count with
    no release is absent. A row with no release gives `{}`.

    | Row | The releases | The sum of the values |
    |---|---|---|
    | A row with `two_way_link_count` | The confirmed links of `two_way_link_count` | `two_way_link_count` |
    | A `name` row of `GET /v1/artist-names` | The releases of `release_count`, the set of `artist_key` | `release_count` |

    A row with `two_way_link_count` gives the field only with
    `include=link_facts`. A `name` row gives it with no include, as it gives
    `release_count`.
18. The track count of a release is `feeds.episode_count`, the column that the
    filters `tracks`, `min_tracks` and `max_tracks` read (ADR 0100). On a
    confirmed link, the value is the `remote_episode_count` of the row (ADR 0059
    §1). The map of a row with `two_way_link_count` comes from the same rows as
    that count. On `GET /v1/artist-names`, the copy in memory holds the map and
    the count from the same rows. So the two agree, and each is at most 30
    seconds old (item 36).

### The Release Lists

19. `GET /v1/feeds/recent` gives the feeds newest first, by `newest_item_at`.
20. `GET /v1/feeds/by-name` gives the feeds of one medium in the order of
    `sort_name`, then of `feed_guid`. The default medium is `music`. Each row
    gives the fields of a row of `GET /v1/feeds/recent`, and `sort_name`. The
    route takes `limit` and `cursor` as the recent list does.
21. `GET /v1/feeds/by-name` and `GET /v1/artist-names` take `from`. The list
    then starts at the first row whose order key is equal to or after the order
    key of `from`. `from=O` starts at the first key at or after `o`, so
    "Øystein" is in its place among the `O` names. `from=#` starts the list at
    the `#` group. Each other `from` text that does not start with a letter is a
    position in the `#` group. A request with `cursor` ignores `from`.
22. Each row of the two release lists gives `publisher_feed_guid` beside
    `publisher_feed_title` (item 1). It is the GUID of the feed that gives the
    title, and it is null when the title is null.
23. The two release lists take `include=named_feeds`. With it, each row of a
    music feed gives `named_feeds`. It holds one entry for each
    `music_to_publisher` row of the `publisher` view of that feed, in the
    sequence of `album_names_rank`. Each entry gives the values of that row:

    | Field | Value |
    |---|---|
    | `publisher_feed_guid` | The GUID that the item names |
    | `remote_feed_title` | The title of that feed. Null when the node does not hold it |
    | `album_names_rank` | ADR 0069 §3a |
    | `role` | ADR 0049 §6 |
    | `role_agreement` | ADR 0049 §6a |
    | `two_way_validated` | ADR 0076 §1 |

    The list is empty when the album names no publisher feed. A row of another
    medium does not give `named_feeds`.
24. With `medium=publisher`, the two release lists take two filters:

    | Parameter | Rows that it keeps |
    |---|---|
    | `stated_rel=<value>` | Rows with the normalized `<value>` among the tokens of `stated_rels` |
    | `two_way_links=none` | Rows with `two_way_link_count` 0 |

    A raw value with a comma or with white space does not match as one string.
    Each filter gives the link facts on each row, as `include=link_facts` does.
    The two filters together keep the rows that agree with both. A filter with
    another medium, an empty `stated_rel`, or a `two_way_links` value that is
    not `none` gives `400`.
25. A filtered request examines the rows in the sequence of the route, and it
    examines at most 1,000 rows. At that limit, it gives the rows that it kept,
    and a cursor at the last row that it examined. So a page can hold fewer rows
    than `limit`, or none, and give `has_more` true. A client follows the cursor
    until `has_more` is false. The filter compares facts that a row gives, and
    it derives no type.
26. On `GET /v1/feeds/by-name`, the filters keep the sequence, `from`, the cursor
    and `reverse` of the route. The sequence of a filtered list is the sequence
    of the same list with no filter. A row of a filtered name list has the same
    link facts as the same row of `GET /v1/feeds/recent` with the same filter.
    A client sends the filters on this route only when the capabilities list
    `sort` (item 51). `GET /v1/feeds/recent` takes no name order.
27. The two release lists take `artist_key`. With it, a route gives only the
    music releases that the `name` row with that `key` counts in
    `release_count`. Each route reads that set from the copy in memory (item
    36), so the count and the list come from one build. The sequence, `limit`,
    `cursor` and `reverse` do not change. A key with no `name` row gives an
    empty list. `artist_key` with a `medium` other than `music`, or with
    `named_feed_guid`, gives `400`.
28. ADR 0076 §2 gives the filter `named_feed_guid` on the two release lists.

### The Artist List

29. `GET /v1/artist-names` gives one row for each artist identity of v4vmm ADR
    0084 Decision 7, in the order of `sort_name`, then `kind`, then `key`. Each
    row gives `kind`:

    | `kind` | One row for each | `name` | `key` |
    |---|---|---|---|
    | `publisher` | Feed with the medium `publisher` | The feed title | The feed GUID |
    | `name` | Identity key of the `release_artist` of a release of the name level (item 33) | The raw `release_artist` that the most releases of the row state. With a tie, the first raw value in code point order | The identity key |

30. Each row also gives these fields:

    | Field | Value |
    |---|---|
    | `sort_name` | The order key of the feed title for a `publisher` row, and of the `key` for a `name` row |
    | `feed_guid` | The feed GUID for a `publisher` row. Null for a `name` row |
    | `image_url` | The image of the publisher feed (ADR 0054 §4). Null for a `name` row |
    | `release_count` | The number of music releases of the name level with that key, for a `name` row. Null for a `publisher` row |
    | `newest_release_at` | Item 39 |
    | `release_track_counts` | Item 17, on a `name` row |
    | `cover_image_urls` | On a `name` row, the image of at most 4 releases of `release_count`. On a `publisher` row, item 14 |

    The releases of a `name` row give their images newest first, by
    `newest_item_at`, then by `feed_guid`. A release with no date comes last.
    The list skips a release with no web image URL (ADR 0054 §4), and it does
    not remove a duplicate URL. A `name` row gives the list with no include,
    as it gives `release_count`. The build of item 36 computes it, so a read
    reads no database row for it.

31. The node merges no `publisher` row and no `name` row with the same text. The
    same text can thus show in two rows. A `name` row is a fact about the text
    of the releases, and the response does not state that it is an artist.
32. The route takes `limit`, `cursor` and `from` as the release lists do.
33. A music release is of the name level when one of these conditions is true:
    - No item inside its `<podcast:publisher>` names a publisher feed that the
      node holds.
    - Each such link has `role_agreement` `both`, and its agreed role set does
      not include `artist` (ADR 0049 §6a).
34. A release with a link that is not confirmed stays out of the name level.
    This is also true when its first named feed has an agreed role without
    `artist`. The rule uses the `rel` facts, not the sequence of the named
    feeds.
35. The name level uses the link facts of the `publisher` view. The node has no
    second rule for it.
36. The node builds the full artist list with items 29 to 35 and keeps it in
    memory. ADR 0119 gives how the node builds the copy and how a read uses it:
    - The copy records the highest `seq` of the event log at the start of its
      build. When the highest `seq` changes, the copy is stale.
    - A page reads the current copy, also when the copy is stale. A page with
      no filter of item 53 reads no row of the list. Only the first read of a
      group after a start of the node waits for the first build.
    - A task of the node builds a stale copy again, at most one time in each
      30 seconds. A copy can thus be older than the last change by 30 seconds,
      plus one second and the time of one build.

    The node stores no derived table for the list.
37. The build computes the link facts of items 14 and 15 for each `publisher`
    row, with the functions of the `publisher` view. It also computes the dates
    of item 39 and the two sequences of item 40.
38. `GET /v1/artist-names` takes `stated_rel` and `two_way_links`, with the
    values of item 24. `stated_rel` keeps the rows with that role token in
    `stated_rels`, and `two_way_links=none` keeps the rows with
    `two_way_link_count` 0. An empty `stated_rel`, two role tokens, or another
    `two_way_links` value gives `400`. With a filter, the list gives only the
    `publisher` rows that match, so it gives no `name` row. The set of these
    rows is the set of `GET /v1/feeds/recent?medium=publisher` with the same
    filter. The filters work with `sort`, `reverse`, `from` and the cursor, and
    the cursor format does not change. A filtered page reads the rows of the
    sequence and skips each row that does not match.
39. `newest_release_at` is the newest `newest_item_at` of the releases of the
    row. For a `name` row, these are the releases of `artist_key`. For a
    `publisher` row, these are the music releases that name the feed, the set of
    `named_feed_guid` (ADR 0076 §2). The value is null when no such release has
    a date.
40. `GET /v1/artist-names` takes `sort`, with the value `name`, the default, or
    `date`. The build computes the two sequences.
    - `date` gives the newest `newest_release_at` first. The tie key is
      `sort_name`, `kind` and `key`, up.
    - A row with no date comes last in each direction.
    - With `reverse=true`, the oldest date comes first, and the tie key goes
      down.
    - `sort=date` with `from` gives `400`, because `from` names a letter.
      Another `sort` value gives `400`.
    - A cursor of `sort=date` works only with `sort=date`, and a cursor of
      `sort=name` only with `sort=name` (item 47).

### The Sort And The Direction

41. A filter selects the rows, and a sort puts them in a sequence. `q` and the
    filters decide which rows match. `sort` and `reverse` decide only the
    sequence. A filter does not change the rank of a row (ADR 0100).
42. `GET /v1/search` takes `sort`:

    | `sort` | Usual sequence | Key |
    |---|---|---|
    | `relevance` | Best match first | `effective_rank` (ADR 0100) |
    | `name` | A to Z | The order key |
    | `date` | Newest first | `newest_item_at` of a feed or a publisher, `pub_date` of a track |

    Each type of row uses the key of its own record. A feed and a publisher use
    `feeds.title_sort`, and a track uses `tracks.title_sort`. A request with no
    `type` merges feeds and tracks by the key. `relevance` needs a word in `q`.
43. `reverse=true` reverses the usual sequence:

    | Route | Usual sequence | With `reverse=true` |
    |---|---|---|
    | `GET /v1/feeds/recent` | Newest first | Oldest first |
    | `GET /v1/feeds/by-name` | A to Z | Z to A |
    | `GET /v1/artist-names` | A to Z, or newest first with `sort=date` | Z to A, or oldest first |
    | `GET /v1/search`, `sort=date` | Newest first | Oldest first |
    | `GET /v1/search`, `sort=name` | A to Z | Z to A |

    Oldest first uses the same key as newest first. `sort=relevance` does not
    reverse, and a client shows no reverse icon on it. The filters, the scan limit of item 25 and the fields of a row do
    not change with `reverse`.
44. A request with neither `sort` nor `reverse` gives the sequence and the
    response of the release before the sort. A search with a word in `q` has the
    default sort `relevance`. A search with no word has the default sort `date`.
45. Each search error of the sort uses the error body of ADR 0100. The checks of
    ADR 0100 run first, so `missing_positive_term` stays the first result of a
    request with no word and no positive filter.

    | Code | Condition |
    |---|---|
    | `unsupported_sort` | `sort` has a value that item 42 does not give, or `reverse` is not `true` or `false`. `filter` names the parameter |
    | `relevance_needs_word` | `sort=relevance`, and `q` has no word |
    | `relevance_cannot_reverse` | `reverse=true`, and the sort is `relevance`, also by default |

    `reverse` accepts only `true` and `false`. Each other value gives `400` on
    each route.
46. A row with no key comes after each row with a key, in the two directions,
    on `GET /v1/feeds/recent`, on `GET /v1/artist-names` and on search. So
    oldest first is not an exact mirror of newest first. The tie key follows the
    direction: `feed_guid` on the two release lists, `sort_name`, `kind` and
    `key` on the artist list, and `rowid` on search.
47. A cursor names the sort, the direction, the key and the tie key of its last
    row. A cursor with a different sort or direction than the request gives
    `400`. A cursor from before the sort has the default sort and the usual
    direction, so it stays valid. A cursor is valid only with the parameters of
    the request that gave it.
48. With `reverse=true`, `from` starts the list at the last row whose order key
    starts with the order key of `from`. When no key has that start, the list
    starts at the last row before that position. `from=#` gives the `#` group
    from its last row.

### The Publisher Rows Of A Feed Read

49. Each `include=publisher` row of `GET /v1/feeds/{guid}` gives
    `newest_item_at`: the `newest_item_at` of the named feed, from the same read
    as `remote_feed_title` (ADR 0059 §1). It is null when the node holds no feed
    for the entry, or when the feed has no dated item. On a
    `publisher_to_music` row it is the date of the newest track of the
    release. On a `music_to_publisher` row it is mostly null, because most
    publisher feeds have no dated item.

    Each row also gives `remote_release_date`: the `release_date` of the named
    feed, from the same read. It is null when the node holds no feed for the
    entry, or when the feed has no date. A client uses it for the year of a
    release. In the backup of 2026-12-30, publisher feeds list 1,469 music
    releases that the node holds. For 189 of them the two dates are different,
    and for 55 the year is different.

    The row gives no release kind. The ingest writes `unknown` as the
    `release_kind` of each feed, because the parser reads no element that
    states a kind. All 8,621 music feeds of that backup have this value. A
    `v1` field stays (ADR 0044), so the row gets one only after a feed element
    gives the value.
50. With `sort=name`, each search row gives `sort_name`. With `sort=date`, each
    search row gives `sort_date`, and the value is absent on a row with no date.
    A search with no `sort` does not give these fields.

### The Capabilities

51. `GET /v1/node/capabilities` names each addition of this ADR:

    | Name | Where | The addition |
    |---|---|---|
    | `link_facts` | `include_params` of the list routes | Items 14 to 18 |
    | `named_feeds` | `include_params` of the two release lists | Item 23 |
    | `name_lists` | `capabilities` | `GET /v1/feeds/by-name` and `GET /v1/artist-names` |
    | `sort` | `capabilities` | Items 41 to 48 and 50, and the filters of item 26 |
    | `artist_newest` | `capabilities` | `artist_key` on `GET /v1/feeds/recent`, and items 39 and 40 |
    | `artist_role_filter` | `capabilities` | Item 38 |
    | `artist_row_release_artist` | `capabilities` | `release_artist` and `release_artist_source` of item 15 |
    | `publisher_row_date` | `capabilities` | `newest_item_at` of item 49 |
    | `publisher_row_release_date` | `capabilities` | `remote_release_date` of item 49 |
    | `release_track_counts` | `capabilities` | Items 17 and 18 |
    | `playlist_links` | `capabilities` | `two_way_playlist_link_count` of item 14, and ADR 0102 §1 to §6 |
    | `list_filters` | A map of its own | Items 53 to 62 (item 61) |

    A client with no `release_track_counts` flag keeps the word "releases".
52. A list route ignores a parameter that it does not know. So a node with no
    such addition gives the usual list, with no error. A client sends a
    parameter of this ADR only when the node lists its name. Each list route
    knows each filter field of item 53, and item 55 gives its errors.

### The Shared Filter

53. One filter type holds the filter fields of the search and of the lists.
    The fields are the parameters of ADR 0100 items 15 and 19 and of
    ADR 0124 §3:

    - The positive fields `artist`, `title`, `release`, `kind`, `tracks`,
      `min_tracks`, `max_tracks`, `after`, `before`, `min_duration`,
      `max_duration`, `host`, `role` and `agreed_role_other_than`
      (ADR 0133).
    - The exclusions `not_q`, `not_artist`, `not_title`, `not_release`,
      `not_tracks`, `not_host` and `not_role`.

    These routes take the filter, in each group path: `GET /v1/feeds/recent`,
    `GET /v1/feeds/by-name`, `GET /v1/feeds/playlist-publishers`,
    `GET /v1/artist-names`, `GET /v1/live-items` and `GET /v1/recent-tracks`
    (ADR 0128). `GET /v1/search` keeps the rules of ADR 0100 and ADR 0124.

    - The value rules of ADR 0100 items 16, 19 and 20, and of ADR 0124 §3,
      apply on each route. The `host` rule is ADR 0100 item 20.
    - The code has one table of the fields. For each field, it gives the row
      types that apply the field (item 54). The search, the lists and the
      capabilities read this table.
    - A new filter field is a new row of this table. The decision that adds
      it names the row types that apply it. Thus the search and the lists get
      the field in the same change.
    - `medium` and `q` are not fields of the shared filter. A list keeps its
      own `medium` of item 6. `medium` of a search and `medium` of a list have
      different values. Thus a client does not copy the `medium` of a global
      filter into a list request.
54. A list applies the filter to one row type of ADR 0100 item 15. The
    column of that row type in that table gives the fields of the route. It
    also gives what each field reads:

    | Route | The record that the filter reads | Row type |
    |---|---|---|
    | `GET /v1/feeds/recent`, `GET /v1/feeds/by-name` | The feed of the row | `feed` when `medium` names a medium of the index row type `feed` or `playlist`. `publisher` when `medium=publisher` |
    | `GET /v1/feeds/playlist-publishers` | The publisher feed of the row | `publisher` |
    | `GET /v1/artist-names` | Each release of a `name` row. The feed of a `publisher` row (item 59) | The fields that apply to `feed` and also to `publisher` |
    | `GET /v1/live-items` | The feed of the live item | `feed` |
    | `GET /v1/recent-tracks` | The track of the row (ADR 0128 §5) | `track` |

    - `GET /v1/artist-names` gives two kinds of row in one list. Thus it
      applies only the fields that apply to the two row types: `artist`,
      `title`, `host`, `not_q`, `not_artist`, `not_title` and `not_host`.
    - `role` and `not_role` apply only to the row type `publisher`.
      `min_duration` and `max_duration` apply only to the row type `track`.
    - `GET /v1/feeds/recent` and `GET /v1/feeds/by-name` with `medium=all`, or
      with a medium that has no index row type, apply no field.
55. A list refuses a filter that it cannot apply. The body is the body of
    ADR 0100 item 21:

    | Code | Cause |
    |---|---|
    | `unsupported_filter` | The route, with its `medium`, does not apply the field (item 54) |
    | `invalid_filter` | The value is not correct, a positive field repeats, or the request has more than 10 exclusions |

    - `filter` gives the name of the field.
    - A list request with no filter field gives the usual list. The code
      `missing_positive_term` is only a code of the search.
    - A parameter that is not a filter field keeps the rule of item 52.
    - Thus a client never gets rows that a filter it sent did not reduce,
      from a node that gives `list_filters` (item 61). An older node ignores
      each field, so a client sends a field only when item 61 lists it.
56. The filter selects rows. It applies before the page:
    - The filter uses the conditions of the search. A value field reads the
      `feeds` row. A text field reads the index row of the feed. The role
      set and the group of a `publisher` row come from ADR 0124 §4 and
      ADR 0110 §7.6, as in the search.
    - A route that reads its rows with SQL adds the conditions to that
      query. A route that reads its rows from a copy in memory reads, in one
      query, which feeds of its rows the filter keeps. The node does not
      make a list of each feed that the filter keeps.
    - The route keeps each row whose record the filter keeps, before it
      counts `limit`.
    - A page thus holds `limit` rows when that many rows match. `has_more`
      is true only when a further row matches. The scan limit of item 25
      is the only exception (item 57).
    - The sequence, `sort`, `reverse`, `from` and the cursor format of each
      route do not change. A cursor is valid only with the parameters of the
      request that gave it (item 47). Item 59 gives the only exception, the
      date sequence of the artist list.
    - The filter adds no row and changes no field of a row. Item 59 gives
      the only exception, the counts, the dates and the covers of a `name`
      row.
    - A feed with no index row has no text for the filter. A positive text
      field does not keep it, and a text exclusion does not remove it. A
      value field reads its `feeds` row.
57. The filter applies together with each other parameter of the route:
    `stated_rel`, `two_way_links`, `artist_key`, `named_feed_guid`, `from`,
    `sort`, `reverse`, `include`, and the `view` and the filters of
    ADR 0064 §6.
    - The scan limit of item 25 applies only to `stated_rel` and
      `two_way_links`. It counts only the rows that the filter keeps. Thus,
      with these two parameters, a page can hold fewer rows than `limit`
      and give `has_more` true, as item 25 states.
    - On `GET /v1/live-items`, the filter applies in each `view`.
58. `GET /v1/feeds/playlist-publishers` keeps each row of its copy whose
    publisher feed the filter keeps. `role` keeps the feeds of the full role
    set of ADR 0124 §1 and §2, as on `GET /v1/feeds/recent?medium=publisher`.
59. On `GET /v1/artist-names`, the filter reads a different record for each
    kind of row:
    - A `publisher` row stays when the filter keeps its publisher feed, with
      the row type `publisher`. Its fields do not change. Thus, with
      `stated_rel` or `two_way_links`, the set of rows stays the set of
      `GET /v1/feeds/recent?medium=publisher` with the same filters
      (item 38).
    - A `name` row stands for its releases in the copy, the set of its
      `artist_key` (item 27). The row keeps the releases of that set that the
      filter keeps, with the row type `feed`.
    - `release_count`, `release_track_counts` and `newest_release_at` of a
      `name` row count only the kept releases. `cover_image_urls` of a
      `name` row gives only the images of the kept releases, with the rule
      of item 30. A `name` row with no kept release is not in the list.
    - The node reads the kept releases, their track counts and their dates in
      one read of the database at each request with a filter. The copy of
      item 36 does not change, and the node stores no filtered copy.
    - With `sort=date` and a filter, the node computes the dates of the
      `name` rows. Then it puts all kept rows in the sequence of item 40.
      After that, it applies the cursor. The cursor format does not change, and the
      cursor holds the computed date.
    - A `name` row with the key `K` and a filter gives the same releases as
      `GET /v1/feeds/recent?artist_key=K` with the same filter. This is true
      when the two reads use the same copy and no write occurs between them.
60. `GET /v1/live-items` keeps each live item whose feed the filter keeps.
    The sequence by `feed_guid` and `live_item_guid` does not change.
    `title` and `not_title` read the title of the feed, not the title of
    the live item.
61. `GET /v1/node/capabilities` gives `list_filters`, a map from each route
    of item 53 to a map from its row type to the names of its fields:

    ```json
    "list_filters": {
      "feeds/recent": {"feed": ["artist", "..."], "publisher": ["artist", "..."]},
      "feeds/by-name": {"feed": ["..."], "publisher": ["..."]},
      "feeds/playlist-publishers": {"publisher": ["..."]},
      "artist-names": {"feed": ["..."], "publisher": ["..."]},
      "live-items": {"feed": ["..."]},
      "recent-tracks": {"track": ["..."]}
    }
    ```

    - A route key is the path after the group prefix and `v1/`.
    - The map comes from the table of item 53. The handlers read the same
      table, so the map and the refusals of item 55 agree.
    - A client applies a global filter to a list request only with the
      fields that the map lists for that route and row type.
62. `/openapi.json` declares each field of item 53 on each route of item 53.
    Each description names the row types that apply it. The `400` of each
    route gives the error body of ADR 0100 item 21.
    `tests/fixtures/v1-schema-fields.json` holds each new property (ADR 0044).

## Alternatives Considered

### A list refuses each parameter that it does not know

The orchestrator recommended this rule. The search has it (ADR 0100
item 21). But item 52 permits a client to send a parameter that a list
ignores, and a client of today can do this. A refusal of each unknown name
can thus break a client that works now. It also does not protect a client
from an older node, which ignores each field. The capabilities of item 61
protect the client from the two nodes.

Item 55 refuses each field that the
node knows and the route does not apply.

### A filter after the read, with a scan limit

This is the method of `stated_rel` (item 25). Item 57 keeps it only for
`stated_rel` and `two_way_links`. A page can then be short or
empty with `has_more` true. With `not_host=wavlake.com`, about 88% of the
music feeds do not match, so most pages are short. The request asks for
full pages, as the search gives.

### The releases of a `publisher` row of the artist list

The filter could read the releases that name a publisher feed, as for a
`name` row. Then `not_host` would keep a publisher feed on the excluded host
when one of its releases has another host. The set of item 38 would also not
equal the set of `GET /v1/feeds/recent?medium=publisher`. Item 59 thus reads
the publisher feed.

### The counts of the artist list without the filter

A `name` row would then show releases that the global filter hides, and a
row whose releases all have the excluded host would stay. The orchestrator
recommended item 59.

### A filter in the client

Context gives the cost: 14 to 17 requests for one page of 20 rows.

## Consequences

- One current ADR holds the rules of the lists. A reader does not merge nine
  ADRs to find one rule.
- The code and the tests keep their citations of the superseded ADRs. The item
  map gives the item of each citation. Item N of ADR 0099 is item N of this
  ADR.
- An app can apply one global filter to the search and to the five lists,
  with the fields that item 61 lists for each route.
- A read of `GET /v1/artist-names` with a filter reads the database. It
  costs more than a read with no filter, which reads only the copy. With
  `sort=date`, it also sorts the kept rows.
- `GET /v1/artist-names` refuses `release`, `kind`, the track fields, the
  dates and `role`, because one of its two row types does not apply them.
- A new filter field of the search is also a field of the lists, unless its
  decision gives a different set of row types.

## Invariants

- A list row gives the same value as a read of the same feed at the same time.
- A row of a feed that is not a publisher feed gives no link fact.
- A cursor continues a list with no gap and no repeat when no write occurs.
- The artist list merges no `publisher` row and no `name` row by text.
- The artist list in memory is at most 30 seconds older than the last change of
  the event log. Add one second and the time of one build (ADR 0119 §3).
- A page of `GET /v1/artist-names` with no filter of item 53 reads no row of
  the list.
- With `stated_rel` or `two_way_links`, `GET /v1/artist-names` gives no `name`
  row, and its set equals the set of `GET /v1/feeds/recent?medium=publisher`
  with the same filter.
- A filter of item 53 never adds a row to a list.
- A list never gives `200` for a filter field that it does not apply.
- Each key of the `#` group comes before each key that starts with a letter. A
  run of digits sorts by its value, up to 20 digits.
- A row with no sort key comes last in each direction.
- The sum of `release_track_counts` is the total of its row.
- The node infers no release kind.

## How This Decision Is Checked

### Mechanical

These tests prove the items. Each file keeps the name of the ADR that added it.

| Items | Tests |
|---|---|
| 1, 3, 22 | `tests/adr0071_row_link_guard_tests.rs` |
| 7 to 12 | Unit tests of `order_key` in `src/model.rs`, `tests/adr0090_order_key_tests.rs` |
| 14 to 16 | `tests/adr0068_link_facts_tests.rs`, `tests/adr0076_search_link_facts_tests.rs`, `tests/adr0102_playlist_counts_tests.rs`, `tests/adr0071_artist_list_link_facts_tests.rs`, `tests/adr0091_role_filters_and_row_date_tests.rs` |
| 17, 18 | `tests/adr0092_release_track_counts_tests.rs` |
| `cover_image_urls` of 14 and 30 | `tests/adr0126_cover_image_urls_tests.rs` |
| 19 to 21 | `tests/adr0070_release_list_tests.rs`, `tests/adr0070_artist_list_tests.rs`, `tests/adr0090_order_key_tests.rs` |
| 23 | `tests/adr0071_named_feeds_tests.rs` |
| 24 to 26 | `tests/adr0068_link_fact_filter_tests.rs`, `tests/adr0085_name_filter_tests.rs` |
| 27 | `tests/adr0071_artist_key_tests.rs`, `tests/adr0089_artist_newest_tests.rs` |
| 29 to 37 | `tests/adr0070_artist_list_tests.rs`, `tests/adr0071_artist_list_link_facts_tests.rs` |
| 38 | `tests/adr0091_role_filters_and_row_date_tests.rs` |
| 39, 40 | `tests/adr0089_artist_newest_tests.rs` |
| 41 to 48, 50 | `tests/adr0084_sort_tests.rs`, `tests/adr0090_order_key_tests.rs` |
| 49 | `tests/adr0091_role_filters_and_row_date_tests.rs` |
| 51 | The capability tests of each file above |
| 53 to 62 | `tests/adr0126_list_filter_tests.rs` |

`tests/adr0126_list_filter_tests.rs` proves these rules:

- `not_host` and `host` on each route of item 53 keep only the rows whose
  record of item 54 matches. Two pages are full (items 54, 56, 58 and 60).
- A text field and an exclusion on `GET /v1/feeds/by-name` keep the
  sequence and the cursor of the route (item 56).
- `role` on `GET /v1/feeds/recent?medium=publisher` and on
  `GET /v1/feeds/playlist-publishers` keeps the feeds of the role set
  (items 54 and 58).
- `GET /v1/artist-names` with `not_host` leaves out a `name` row with no kept
  release and counts only the kept releases in `release_count`,
  `release_track_counts` and `newest_release_at`. The releases of a filtered
  `name` row equal the rows of `GET /v1/feeds/recent?artist_key=K` with the
  same filter (item 59).
- `GET /v1/artist-names` with `not_host` leaves out a `publisher` row whose
  publisher feed has that host, and keeps a `publisher` row whose feed has
  another host (item 59).
- `GET /v1/artist-names?sort=date` with a filter gives the rows in the order
  of the computed dates. Two pages give each row one time (item 59).
- A feed with no index row stays in a list with `not_title`, and it is not
  in a list with `title` (item 56).
- `role=curator` on `GET /v1/feeds/playlist-publishers` keeps a feed that a
  music link with the role `curator` gives (item 58).
- `GET /v1/live-items` with `not_host` leaves out the live items of a feed
  with that host, in each `view` (items 57 and 60).
- `min_duration` on each list, `role` and `kind` on `GET /v1/artist-names`, and each
  field with `medium=all` give `unsupported_filter`. A bad value, a repeated
  positive field and 11 exclusions give `invalid_filter` (item 55).
- A parameter that is not a filter field gives the usual list (item 52).
- `list_filters` lists, for each route and row type, the fields that the
  handler accepts (item 61).

The guards of ADR 0044 cover each parameter and field in the OpenAPI document
and in `tests/fixtures/v1-schema-fields.json`.

### Manual

Item 2: a review of each new count field. The contract does not record which
route lists a count, so a test cannot check it.

Item 13: `cargo deny` in CI checks the licenses of the three crates.

Item 39: for each row of the artist list on a copy of a backup,
`newest_release_at` must be the newest date of `db::get_feeds_naming_feed` for a
`publisher` row. A test cannot read that function on a copy of production data.
The check of 2026-11-08 found no difference in 2,090 rows.

Items 56 and 59: after the deploy, the main session reads
`GET /v1/feeds/by-name?not_host=wavlake.com&limit=20` and
`GET /v1/artist-names?not_host=wavlake.com&limit=20` on the primary. Each
must give 20 rows with no `wavlake.com` feed. It records the time of the
two reads in the ADR status.

### Visual

The v4vmm operator checks these:

- The v4vmm "Everything" scope shows the Library items and the Index items in
  one order.
- The v4vmm "Everything" scope shows a label feed apart from the artist feeds.
- The name level page of v4vmm shows its Index releases.

## Item Map

| Old | New |
|---|---|
| ADR 0068 §1 | Items 14 and 16. The raw values of §1 are role tokens since §5 |
| ADR 0068 §2 | Item 5 |
| ADR 0068 §3 | Item 16. The time check before the first deploy is in the archived ADR |
| ADR 0068 §4 | Items 24 and 25 |
| ADR 0068 §5 | Items 14 and 24 |
| ADR 0070 §1 | Items 7, 8, 10 and 12 |
| ADR 0070 §2 | Items 20 and 21 |
| ADR 0070 §3 | Items 29 to 32 |
| ADR 0070 §4 | Item 33 |
| ADR 0070 §4a | Item 36 |
| ADR 0070 §5 | Item 5 |
| ADR 0070 §6 | Items 6 and 51 |
| ADR 0071 §1, §1a to §1c | Items 1 to 4 |
| ADR 0071 §2 | Items 15 to 16 and 37 |
| ADR 0071 §3 | Items 22 and 23 |
| ADR 0071 §4 | Item 27 |
| ADR 0071 §5 | ADR 0100 |
| ADR 0071 §6 | Items 34 and 35 |
| ADR 0071 §7 | Items 6 and 51, and ADR 0100 item 27 for the search type |
| ADR 0084 §1 | Item 41 |
| ADR 0084 §2 | Item 42 |
| ADR 0084 §3 | Item 43 |
| ADR 0084 §4 | Item 44 |
| ADR 0084 §5 | Item 45 |
| ADR 0084 §6 | Item 46 |
| ADR 0084 §7 | Item 48 |
| ADR 0084 §8 | Item 12 |
| ADR 0084 §9 | Item 47 |
| ADR 0084 §10 | Item 50 |
| ADR 0084 §11 | Items 51 and 52 |
| ADR 0085 §1 | Items 24 and 26 |
| ADR 0085 §2 | Item 25 |
| ADR 0085 §3 | Item 26 |
| ADR 0085 §4 to §6 | ADR 0100 |
| ADR 0089 §1 | Item 27 |
| ADR 0089 §2 | Items 39 and 40 |
| ADR 0089 §3 | Item 51 |
| ADR 0090 §1 | Items 7 and 8 |
| ADR 0090 §2 | Items 9 and 10 |
| ADR 0090 §2a | Item 11 |
| ADR 0090 §3 | Items 12, 21, 30, 40 and 48 |
| ADR 0090 §4 | Item 12 |
| ADR 0090 §5 | Item 13 |
| ADR 0091 §1 | Item 38 |
| ADR 0091 §1a | Item 15 |
| ADR 0091 §2 | Item 49 |
| ADR 0091 §3 | Item 51 |
| ADR 0092 §1, §1a, §1b | Items 17 and 18 |
| ADR 0092 §2 | Item 51 |
| ADR 0099 item N | Item N, for each item from 1 to 52 |
| ADR 0102 §3 | Item 14 |
| ADR 0102 §7 | Item 51 |
| ADR 0110 §6 and §7, the change to ADR 0099 | Item 6 |
| ADR 0119, the change to ADR 0099 item 36 | Item 36 |
