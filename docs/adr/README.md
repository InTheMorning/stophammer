# Current Decisions

Each ADR in this directory constrains a change today. This file is the answer
to what binds a change now.

`AGENTS.md` and every other document restate these rules and name the owner.
They do not create a rule. ADR 0045 owns this index and the governance model.

Status values come from the ADR file itself. This index does not judge a
status. See "Status Needs A Check" for the rows where the file and the code
disagree.

## Governance

| ADR | Scope | Status |
|---|---|---|
| [0001](0001-record-architecture-decisions.md) | ADRs record decisions. Sequential numbering, Nygard structure | Accepted |
| [0045](0045-governance-model-and-contract-ownership.md) | Adopts HitIt ADR 0061. Names the MusicIndex API owner. Covers the three repositories | Accepted |
| [0046](0046-migration-versions-are-array-positions.md) | A migration version is its array position. A skipped migration needs a repair, and the runner reports the condition | Accepted |

## Foundation And Storage

| ADR | Scope | Status |
|---|---|---|
| [0002](0002-rust-static-binary-core.md) | Rust for the core node binary | Accepted |
| [0003](0003-sqlite-wal-primary-store.md) | SQLite with WAL mode as the primary store | Accepted |
| [0024](0024-sqlite-wal-connection-pool.md) | SQLite WAL connection pool | Accepted |
| [0025](0025-source-claims-and-canonical-music-layers.md) | Source claims and canonical music layers. The canonical layers are superseded by ADR 0034 | Accepted in part |
| [0034](0034-adopt-rebuild-first-source-first-v1-music-schema.md) | Rebuild-first source-first v1 music schema. Search and quality stay. The compatibility artist credit leaves in two releases, §11 | Accepted |
| [0040](0040-store-track-identity-as-feed-scoped.md) | Track identity stored as feed-scoped | Accepted |
| [0041](0041-contributor-npub-source-evidence.md) | Contributor npub kept as source evidence | Accepted |

## Ingest, Parser And Crawlers

| ADR | Scope | Status |
|---|---|---|
| [0005](0005-pluggable-verifier-chain.md) | Pluggable verifier chain for feed ingest | Accepted |
| [0006](0006-crawlers-as-untrusted-clients.md) | Crawlers are separate, untrusted HTTP clients | Accepted |
| [0015](0015-verifier-plugin-architecture.md) | Verifier plugin architecture | Accepted |
| [0017](0017-canonical-rss-parser-crate.md) | Canonical RSS parser crate | Accepted. Amended on 2026-10-20: the crawler calls the parser as a library |
| [0064](0064-a-live-item-is-an-rss-fact.md) | A live item is an RSS fact. The relay owns the real-time path, and the index gives the relay link. No poll, no recording. A client reads live items per feed and across feeds. Supersedes ADR 0021 | Accepted. §6 amended on 2026-10-01: `in_now_view` and `in_upcoming_view` on each row. §6 amended on 2026-10-17: `link` on each row. `content_link` amended on 2026-11-09 by ADR 0093. §6 changed on 2026-12-02 by ADR 0120: the stream fields on each row. §3 and §6 changed on 2026-12-07 by ADR 0125: `live_values` on each row |
| [0030](0030-podcastindex-importer-durable-attempt-memory.md) | PodcastIndex importer durable attempt memory. A parse error, or a node `413` for a feed with no medium, waits 7 days in the shared skip list. No timer starts `import` (ADR 0118) | Accepted |
| [0031](0031-archive-backed-gossip-with-feed-memory.md) | Archive-backed gossip with durable feed memory | Accepted |
| [0033](0033-music-first-import-cursor-and-conditional-snapshot-refresh.md) | Music-first import cursor and conditional snapshot refresh. A refresh keeps its disk. No timer starts `import` (ADR 0118) | Accepted |
| [0047](0047-a-corrective-pass-reads-the-index.md) | A corrective pass takes its corpus from the node's feed list | Accepted |
| [0111](0111-the-publisher-links-of-a-feed-and-its-tracks.md) | The publisher links of a feed and its tracks. A track keeps its direct `remoteItem` children and gives `include=remote_items` and `include=publisher`. A remote item does not change the publisher text. With no `medium`, a list gives the default medium of its path, and the publisher routes count only `music` feeds. ADR 0100 owns the search rows, and ADR 0110 owns the group of a remote item. It makes no new decision. Supersedes ADR 0038 | Accepted |
| [0050](0050-the-crawler-revalidates-a-feed.md) | The crawler sends a conditional GET, keeps the last body, and uses it after a `304`. A `304` to a request with no conditional header is a fetch error, and a `304` after a permanent redirect submits the kept body (§3) | Accepted |
| [0073](0073-a-value-time-split-keeps-both-forms.md) | A value time split keeps the remote form and the local form of the specification, with the stated values. The `v1` response adds fields and removes none. Supersedes the `remotePercentage` skip of ADR 0011. ADR 0077 amends its consequences | Accepted. §2 and §4 changed on 2026-12-25 by ADR 0136: a remote split keeps and gives `chapter_title` |
| [0136](0136-a-remote-split-gives-its-chapter-title.md) | The crawler reads the `podcast:chapters` file of an episode with a remote value time split, with a cache and limits. The node keeps the title of the nearest chapter within 1 second, and each row of `value_time_splits` gives it as `chapter_title`. Changes ADR 0073 §2 and §4 (part 3 of musicindex.org request 37) | Accepted |
| [0098](0098-a-value-block-keeps-its-type-and-method.md) | Each `podcast:value` block keeps its `type`, its `method` and its index, and each recipient keeps the type that the feed gives. `payment_routes` gives only Lightning routes, and the new include `value_blocks` gives each block. A refill pass replaces the changed rows (research request of 2026-11-13) | Accepted |
| [0101](0101-a-publisher-feed-can-list-playlists.md) | A publisher feed can list `musicL` feeds. The node accepts it, and the publisher feed follows its playlists. A playlist follows its publisher reference. The skip store does not skip the earlier rejection. The read view does not change. Changes ADR 0049 §2 and ADR 0060 §5 | Accepted |
| [0130](0130-the-index-holds-person-feeds-and-their-links.md) | The index holds person feeds (`podcast:medium` `person`) and their credit links. A person feed enters only when a held feed names it (`[person] person_not_named`). The node stores both halves, and each credit gives `link_state` (`confirmed`, `role_from_release`, `claim`, `name`) and `role_agreement`. `include=credit_links`, `type=person` and the capability `person_feeds`. The crawler follows a credit to its person feed. Uses musicindex ADR 0144 | Accepted. No release holds it |
| [0102](0102-a-publisher-view-shows-its-playlists.md) | A publisher view shows its playlists. A publisher feed gives a `publisher_to_playlist` row, and a playlist confirms its publisher reference. A separate count, `confirmed_publisher` on a playlist row and `GET /v1/feeds/playlist-publishers`. Changes ADR 0049, ADR 0099 and ADR 0101 | Accepted |
| [0074](0074-a-feed-without-a-guid-is-invalid.md) | A feed body is valid only with a `podcast:guid`. The parser has no fallback GUID, and `import` and `ndjson` send none. Such a body is a crawler parse error with its medium, and the skip rules stay (§3b). A record with no source GUID stays, and ADR 0106 §1 applies when its source adds one (§4). Supersedes the GUID section of ADR 0011 | Accepted |
| [0077](0077-a-new-body-value-states-its-refill-pass.md) | An ADR that keeps a new value from a feed body states a refill pass: the mode and flags, the feeds, and the check. `AGENTS.md` names the pass in "Open Items" until it runs. Amends ADR 0073 | Accepted |
| [0081](0081-a-daily-pass-reads-the-podcastindex-music-list.md) | A crawler pass at an interval of 3 hours reads the PodcastIndex music list in one API request. It crawls each feed that the node does not hold. It matches by GUID first, and stores no API content. A failed candidate waits 7 days. A 28-day measurement decided the schedule of `import` (§10, ADR 0118) | Accepted |
| [0104](0104-a-moved-feed-is-found-without-a-podping.md) | A weekly `refresh` finds each declared move. The `podcastindex` pass reports a held GUID whose list URL is on another host, and keeps the rows of the last pass. The operator decides each move. A `429` doubles the delay of its host, to at most 60 s. Changes ADR 0081 §4, §7, §8 and §9 | Accepted |
| [0118](0118-import-runs-on-request.md) | No timer starts `import`. The operator starts each run, for example after a loss of node data. The `podcastindex` pass keeps the gap count of ADR 0081 §10. Changes ADR 0030 and ADR 0033 | Accepted |
| [0082](0082-a-funding-link-is-a-source-link.md) | Each `podcast:funding` of a channel, an item or a live item is a `source_links` row of the type `funding`, with the node value as `label`. Each link row gives `label`. A forced `refresh` refills the corpus after the deploy | Accepted. Amended on 2026-11-09 by ADR 0093: a `content_link` link has a label |
| [0107](0107-a-feed-keeps-its-podroll.md) | The parser gives the channel `podcast:podroll` as its own field. The node keeps it in `feed_podroll_items`, sends it in `FeedRemoteItemsReplaced` and gives it with `include=podroll`. It is not a remote item. A forced `refresh` refills the corpus after the deploy | Accepted |
| [0062](0062-a-podping-is-never-dropped.md) | The gossip mode merges a podping inside the window of its URL, and never drops it. The window is 30 seconds, and doubles to at most 1 hour for a URL whose crawl changes nothing. `live` and `liveEnd` are not delayed. A refused connection to the node is sent again, and a dead cursor loop stops the crawler (§8) | Accepted |
| [0093](0093-a-live-item-gives-its-content-link-not-its-stream.md) | A live item gives the `href` of its first `podcast:contentLink` child element as `content_link`, and never its enclosure. Each content link is a `content_link` link row with a label. Migration 0064 clears each stored stream (research request of 2026-11-09) | Accepted. §3 changed on 2026-12-02 by ADR 0120: a live item row gives its stream |
| [0120](0120-a-live-item-row-gives-its-stream.md) | Each live item row of `GET /v1/feeds/{guid}` and `GET /v1/live-items` gives `enclosure_url`, `enclosure_type` and `alternate_enclosures` from the stored enclosures of the live item. Changes ADR 0064 §6 and ADR 0093 §3 (Rainbrook request of 2026-12-02) | Accepted. §2 changed on 2026-12-18 by ADR 0132: each entry gives six more fields |

## HTTP API And Contract

| ADR | Scope | Status |
|---|---|---|
| [0022](0022-fts5-search-architecture.md) | FTS5 search with a companion table. ADR 0078 changed its columns, its update step and its contentless mode, and ADR 0100 restates the change | Accepted |
| [0100](0100-the-search.md) | The search. One current ADR for the index, the row types `feed`, `track`, `publisher` and `playlist`, the text of `q` with phrases and a prefix last word, the rank groups, the filters, the exclusions, the error codes, a search with no `q`, `medium` and the hit fields. It makes no new decision. Supersedes ADRs 0078, 0080, 0086, 0087 and 0094, ADR 0071 §5 and ADR 0085 §4 to §6 | Accepted. Items 9, 21, 22 and 27 changed on 2026-12-03 by ADR 0123: a request with only exclusions runs. Items 15, 16, 18, 19 and 27 changed on 2026-12-05 by ADR 0124: `type=publisher` takes `role` and `not_role`. Item 19 revised on 2026-12-25: `not_tracks` |
| [0123](0123-a-search-can-hold-only-exclusions.md) | A request of `GET /v1/search` with one or more exclusions and no positive term runs, newest first. `GET /v1/hosts` gives each host of the feeds of a group with its feed count, in host order, from a list in memory. The capabilities `search_exclusion_only` and `host_list` name them. Changes ADR 0100 items 9, 21, 22 and 27 and ADR 0119 §1 (orchestrator request of 2026-12-03) | Accepted |
| [0124](0124-a-search-filters-publisher-feeds-by-role.md) | `GET /v1/search?type=publisher` takes `role` and `not_role`. The role set of a publisher feed is its `stated_rels`, plus `curator` for a confirmed playlist link whose two sides agree on `curator` (musicindex ADR 0081 R-CURATOR-3 item 5). The search reads the role sets from the copy of the artist list. The capability `search_role_filter` names it. Changes ADR 0100 items 15, 16, 18, 19 and 27 and ADR 0119 §1 (orchestrator request of 2026-12-05) | Accepted. §4 changed on 2026-12-21 by ADR 0133: the copy also gives the agreed roles |
| [0125](0125-a-live-item-keeps-each-live-value.md) | A live item keeps each `podcast:liveValue` in feed sequence, at most 8. Each live item row gives `live_values`, a list of `uri` and `protocol`. `live_value_uri` and `live_value_protocol` give the first value. The client selects the protocol. Changes ADR 0064 §3 and §6 (orchestrator request of 2026-12-07, Studio ADR 0323 item 3) | Accepted |
| [0088](0088-a-feed-is-found-by-its-url.md) | `GET /v1/feeds/by-url` gives the GUID of the feed that one RSS URL names: the `feed_url`, a copy URL or an observed URL, in five forms of the URL, with no fetch. §1a adds the music form of a short Wavlake URL. The capability `feed_by_url` names it (musicindex.org request 27) | Accepted |
| [0037](0037-defer-public-sse-route.md) | The public SSE route is deferred | Accepted |
| [0039](0039-feed-scoped-track-identity-routes.md) | Feed-scoped public track identity routes | Accepted |
| [0059](0059-an-entry-that-names-a-feed-gives-its-summary.md) | Each `publisher` and `remote_items` entry gives the title, the image, the artist and the track count of the feed it names, as `remote_*` fields | Accepted. §5 amended on 2026-10-01: an entry that names a track gives its summary. §6 and §7 amended on 2026-10-25: a copies row and a live row give the image of their feed, and a remote value time split gives its summary |
| [0061](0061-a-publisher-read-counts-its-listed-artists.md) | A publisher read gives its confirmed and unconfirmed artists. An album shows only the publishers it names. The index derives no artist or label kind | Accepted |
| [0127](0127-a-client-reads-many-tracks-in-one-request.md) | `POST /v1/track-batch` reads a maximum of 100 pairs of feed GUID and track GUID. Each result is the object of the single track route, in the request order. A pair with no track gives a null `track`, and `superseded_by` when ADR 0106 §3 applies. The capability name is `track_batch` (orchestrator request of 2026-12-10) | Accepted |
| [0128](0128-a-list-gives-the-newest-tracks.md) | `GET /v1/recent-tracks` lists the tracks of the group, newest `pub_date` first, with a cursor. `max_per_release` limits the tracks of each feed in the full list. The list takes the shared filter with the row type `track`. The capability name is `recent_tracks`. Changes ADR 0126 items 53, 54 and 61 (orchestrator request of 2026-12-10) | Accepted |
| [0137](0137-a-feed-read-can-give-the-media-of-its-tracks.md) | `GET /v1/feeds/{guid}` accepts the include `track_media`. With `tracks`, the first 100 rows give `track_artist`, `enclosure_url`, `enclosure_type` and `source_enclosures`, so a client can play a release after one request. A client reads the media of the other rows with `POST /v1/track-batch` (orchestrator request of 2026-12-31) | Proposed |
| [0129](0129-a-feed-url-gets-its-list-of-problems.md) | `GET /v1/feed-problems` lists each problem that the node detects for one feed, by `url` or `guid`, or for each feed of a `host`. Each row has a `kind` from an open set: `waiting_link` (a one-sided row of the `publisher` view of another feed), the kinds of the ingest warnings, and the source answers of the primary. A feed that moved is found by each of its URLs (ADR 0088). The capability name is `feed_problems` (orchestrator request of 2026-12-12, Studio ADR 0330) | Accepted |
| [0138](0138-a-value-that-breaks-the-specification-gets-a-public-warning.md) | The parser reads a permitted value with no warning. A value that the specification does not permit is refused with a public reason or read with a public warning, and is never repaired silently. `incorrect_date` rows of `GET /v1/feed-problems` give each incorrect RSS date. `source_answer.error` gives the error text of a refused body. Changes ADR 0129 §3, §5 and §6 | Accepted |
| [0131](0131-a-node-names-its-source.md) | `GET /v1/node/capabilities` gives `source`: the source URL, the license, the version and the `git_revision` of the build, for AGPL-3.0 section 13. The public primary runs a commit that is on GitHub, with no `-dirty` (operator decision of 2026-12-16) | Accepted. No release holds it |
| [0132](0132-an-alternate-enclosure-keeps-each-source.md) | The parser and the node keep `default`, `bitrate`, `height`, `lang`, `codecs` and each source with its `contentType` of a `podcast:alternateEnclosure`. An entry of `alternate_enclosures` of a live item and of `source_enclosures` of a track gives them. Changes ADR 0120 §2 (orchestrator request of 2026-12-18) | Accepted. No release holds it |
| [0133](0133-a-filter-keeps-the-feeds-with-an-agreed-role.md) | The shared filter gets the positive field `agreed_role_other_than` for `publisher` rows: it keeps a feed whose `agreed_roles` holds a token that is not the value. The search and the lists read it from the copy of the artist list. Changes ADR 0126 item 53 and ADR 0124 §4 (orchestrator request of 2026-12-21, musicindex ADR 0158) | Accepted. No release holds it |
| [0126](0126-the-lists-and-their-rows.md) | The lists and their rows. One current ADR for the release lists, the artist list, the link facts, `named_feeds`, `artist_key`, `release_track_counts`, the identity key and the order key, `sort` and `reverse` on the four routes, and the shared filter: the five list routes take the filter fields of the search, apply them before the page, refuse a field that they cannot apply, and the capabilities give `list_filters`. Items 1 to 52 keep the numbers of ADR 0099. Supersedes ADR 0099 and restates the changes of ADRs 0102, 0110 and 0119. Changes ADR 0119 §2 (orchestrator request of 2026-12-09) | Accepted. Items 53, 54 and 61 changed on 2026-12-10 by ADR 0128: `GET /v1/recent-tracks` takes the filter. Items 14 and 30 revised on 2026-12-21: `cover_image_urls`. Item 53 changed on 2026-12-21 by ADR 0133: `agreed_role_other_than`. Item 53 revised on 2026-12-25: `not_tracks`. Items 49 and 51 revised on 2026-12-31: `remote_release_date` |
| [0119](0119-a-list-in-memory-is-built-in-the-background.md) | The node keeps the artist list and the rows of `GET /v1/feeds/playlist-publishers` in memory. A read uses the current copy and builds only when no copy exists. A task builds a stale copy again, at most one time in 30 seconds. Changes ADR 0099 item 36, which ADR 0126 restates, and ADR 0102 §6 | Accepted. §1 changed on 2026-12-03 by ADR 0123: the host list is a third list in memory. §1 changed on 2026-12-05 by ADR 0124: the copy of the artist list keeps the role sets. §2 changed on 2026-12-09 by ADR 0126: a read of a list with a filter also reads the index rows of the filter |
| [0069](0069-an-album-confirms-each-credit.md) | An album names one or more publishers inside `<podcast:publisher>`, and only a two-way link is confirmed. Each publisher row gives `album_names_as` and `album_names_rank` (§3a), and a publisher read gives `co_credited_feeds`. The bare-item credit is removed (§1a) | Accepted |
| [0076](0076-a-named-feed-entry-states-its-confirmation.md) | A `named_feeds` entry gives `two_way_validated`. `by-name` and `recent` take `named_feed_guid`, and search takes `include=link_facts` for a `publisher` row. Changes ADR 0071 §3 and ADR 0068 §5, which ADR 0099 restates. HitIt request 9 | Accepted |

## Identity, Signing And Security

| ADR | Scope | Status |
|---|---|---|
| [0004](0004-signed-event-log.md) | Nostr-style ed25519 signed event log. Sequence-number signing superseded by ADR 0036 | Accepted in part |
| [0026](0026-signed-peer-registration.md) | Signed peer registration | Accepted |
| [0027](0027-authenticate-sync-read-endpoints.md) | Authenticate sync read endpoints. The `X-Admin-Token` fallback is superseded by ADR 0028 | Accepted in part |
| [0036](0036-sign-event-sequence-numbers.md) | Sign event sequence numbers | Accepted |
| [0116](0116-a-replace-event-with-no-change-is-not-written.md) | The primary does not write a `*_replaced` event of a source layer when the payload, without `observed_at`, is equal to the current rows. The rows then keep their `observed_at`, which is the time of the last change of the layer. The events in the log do not change | Accepted. No release holds items 1 to 3 in full |
| [0134](0134-the-log-drops-its-repeated-replace-events.md) | The removal of the old replace events of a source layer that repeat the previous event with new times only. The last event of each group stays, with its `seq` and its signature. Each operator does the step on their own node while the node is stopped | Accepted |
| [0052](0052-a-source-moves-its-own-feed.md) | A feed moves by a permanent redirect, `itunes:new-feed-url` or its self link at its source URL, or by the operator. ADR 0083 amends it. ADR 0106 supersedes §4 and §5 | Accepted |
| [0117](0117-a-temporary-redirect-target-is-not-recorded.md) | After a `302`, `303` or `307` hop, the node records the source URL, not the target, for a new `feed_url`, the URL observation, the copy row and the node crawl cache. The crawler fetch cache keeps the same URL. Changes ADR 0049 §1 | Accepted |
| [0106](0106-a-feed-changes-its-guid-in-place.md) | A GUID change at the source URL applies at the first admitted submission, with no operator step, as in Podcast Index. The record keeps its row and changes its GUID in place. The old GUID gives `404` with `superseded_by`. Supersedes ADR 0052 §4 and §5 | Accepted |
| [0083](0083-a-feed-move-refuses-a-loop.md) | A move to a new URL goes on. A return to a URL that the record left needs a tag at each end, and it has a growing cooldown. A chain moves one hop in each pass. Amends ADR 0052 | Accepted. §5 amended on 2026-11-12 by ADR 0096: server variables set the cooldown, and by ADR 0097: shorter defaults |
| [0097](0097-a-feed-read-gives-the-end-of-its-return-wait.md) | The return cooldown defaults are 60 s, a limit of 1 h and a reset after 1 day. `GET /v1/feeds/{guid}` gives `return_wait_until`. No read when a wait ends: the publisher sends a podping. Amends ADR 0096 §1 | Accepted |
| [0096](0096-the-operator-sets-the-return-cooldown.md) | Three server variables set the wait, the limit and the reset of the return cooldown. Amends ADR 0083 §5 | Accepted. §1 amended on 2026-11-12 by ADR 0097: shorter defaults |
| [0095](0095-a-release-on-two-platforms-is-two-feeds.md) | Two feeds with different `podcast:guid` values are two records, also with the same release. The node joins no feeds by a match of content. It reads no PodcastIndex lookalike file, shows no PodcastIndex time and keeps no tag of a mirror (research requests of 2026-11-03 and 2026-11-04) | Accepted |
| [0053](0053-a-correction-stays-applied.md) | A block is a signed, replicated fact. An older copy does not replace a newer copy. Payment-recipient changes are visible | Accepted |
| [0067](0067-a-gone-source-retires-its-feed.md) | Two gone answers from the source URL, 24 hours apart, retire the feed. A `404` and a `410` count from any host (ADR 0122). ADR 0079 amends §4 | Accepted |
| [0079](0079-a-retired-guid-returns-only-from-its-source.md) | A retire with no block keeps a hold of the GUID and its source URL on the primary. A held GUID returns only from that URL, else `retired_source_conflict`. The operator can release a hold. Amends ADR 0057 §4 and ADR 0067 §4 | Accepted |
| [0121](0121-a-source-that-gives-no-feed-retires-its-feed.md) | A `2xx` answer from the source URL of a held feed, with a body that the parser refuses, is a refusal of ADR 0110 §10. The crawler reports it with `parse_error` and no `feed_data`. Two counted answers 24 hours apart retire the feed with the reason `source_not_a_feed`, with a hold and no block. Changes ADR 0110 §10.2 | Accepted |
| [0122](0122-a-404-from-any-host-is-a-gone-answer.md) | A `404` from the source URL counts as a gone answer of ADR 0067 from each host. The node does not read `SOURCE_GONE_HOSTS`. Changes ADR 0067 §2 and §5 | Accepted |
| [0056](0056-the-public-proof-flow-is-offline.md) | The public proof flow is removed. Each write route needs the admin token. Supersedes ADR 0018 | Accepted |
| [0055](0055-the-primary-fetches-what-it-signs.md) | Crawlers nominate URLs. A primary-controlled fetch worker is the only source of ingest content. Waits for a crawler outside the primary host, or a suspected token leak | Proposed |

## Nodes, Replication And Deployment

| ADR | Scope | Status |
|---|---|---|
| [0009](0009-community-node-mode.md) | Community node mode. Sequence-signing consequence superseded by ADR 0036, tracker registration by ADR 0075 | Accepted in part |
| [0075](0075-the-primary-is-the-only-peer-bootstrap.md) | The primary is the only peer bootstrap. A community node registers only with the primary. Supersedes ADR 0008 | Accepted |
| [0066](0066-a-version-number-tells-what-to-upgrade.md) | Semantic versions. PATCH for fixes, MINOR for additions and, before 1.0, for breaks. The notes say when community nodes upgrade first | Accepted |
| [0065](0065-a-release-promotes-its-candidate.md) | Only a candidate builds, and only on a commit that passed CI. A release tag publishes the files and images of its candidate on the same commits | Accepted |
| [0105](0105-a-release-publishes-a-debian-package-for-each-role.md) | A release also publishes a `.deb` for each role. `dpkg-deb` makes it from the role tarball, and the release workflow installs it on the runner. Cites musicindex ADR 0084. Changes ADR 0063 §3 | Accepted |
| [0063](0063-a-release-publishes-role-packages.md) | A release is one tag in each repository. It publishes role tarballs, Arch packages and images. Supersedes ADR 0010. ADR 0105 adds the `.deb` | Accepted |
| [0019](0019-tls-acme-let-s-encrypt.md) | TLS through ACME and Let's Encrypt. Three-tier node model | Accepted |
| [0032](0032-retire-resolver-and-review-runtime.md) | Retire the resolver and the review runtime | Accepted |
| [0110](0110-a-node-holds-a-set-of-medium-groups.md) | `NODE_MEDIUMS` gives the medium groups of a node (`music`, `podcast`), each with an admission rule (`open` or `list`), a verifier chain and ingest limits. The groups share the tables, with a `medium_group` column only on `feeds`. Each group has its own read path (`/v1` for music, `/podcast/v1`), and a path gives no row of another group. A publisher feed that a held music feed names is a container, and it shows in a path only with a held target feed of that group. Two refusals 24 h apart retire a stale copy. `/node/info` gives `mediums` | Accepted |
| [0112](0112-the-podcast-ingest-limits-and-the-push-batches.md) | The group `podcast` has an ingest limit of 16 MiB and 5,000 items, as constants. The crawler sends no `podcast_namespace`. The primary pushes in ordered batches of 1,000 events and 2 MiB, one queue for each peer, with `prev_seq`, and a community node refuses a gap with 409. A community node rebuilds the search rows one time for each batch. Uses ADR 0110 §4.5 | Accepted |
| [0113](0113-a-block-can-apply-to-one-group.md) | A `feed_blocks` row can name the one group that it allows (`allowed_group`). It refuses each submission when the declared medium is not in that group, and it stays after an admission. Its refusal is a counted refusal of ADR 0110 §10.2. `POST /v1/blocks`, `DELETE /v1/feeds/{guid}?block_except_group=` and `FeedBlocked` carry the group. Changes ADR 0053 §1 and ADR 0110 §10.2 | Accepted |
| [0135](0135-an-operator-marks-content-as-explicit.md) | An operator mark "explicit" for a feed or a track, in its own table and with signed events. Each row gives the effective flag, and the filter `not_explicit` removes the explicit rows. The removal of a track also blocks it. Changes ADR 0053 §1 and ADR 0126 items 14, 30 and 53 to 55 | Accepted |
| [0114](0114-a-music-podcast-is-admitted-by-its-known-songs.md) | Our node holds `music` and `podcast`, and the group `podcast` stays `open`. The verifier `music_podcast` admits a feed by its known songs: a whole feed, only its shown episodes, or a refusal. The node refuses to start when the chain does not hold it. `/podcast/v1` gives only the shown episodes. The `podcastindex` pass reads the PI VTS list, and `gossip` and `import` send no new podcast. Supersedes ADR 0109 | Accepted |
| [0115](0115-a-song-gives-the-podcast-episodes-that-play-it.md) | A song gives the shown podcast episodes that play it. One episode with one or more matching VTS entries is one play. `GET /v1/feeds/{guid}/tracks/{track_guid}/podcast-plays` lists the episodes, and `include=podcast_plays` gives the counts on the two track reads and the two track lists. Only the music path of a node with `podcast` serves them. Changes ADR 0110 §6.6 and §6.7 | Accepted |

## Archived

These files are in `docs/adr/archive/`. A later ADR supersedes each one, or a
test enforces each of its rules. Read them for research, not for a live rule.

| ADR | Scope | Superseded by, or the tests that own its rules |
|---|---|---|
| [0007](archive/0007-cloudflare-tracker-bootstrap.md) | Cloudflare Workers as tracker and bootstrap layer | ADR 0008 |
| [0008](archive/0008-cloudflare-tracker-implementation.md) | Cloudflare Workers tracker implementation | ADR 0075 |
| [0012](archive/0012-podping-listener.md) | Podping listener for real-time music feed discovery | The gossip mode in `stophammer-crawler` |
| [0013](archive/0013-bulk-importer.md) | PodcastIndex bulk importer | ADR 0030 |
| [0014](archive/0014-artist-resolution-aliases.md) | Artist resolution, alias table, merge operation, admin endpoints | ADR 0032 and ADR 0034 |
| [0020](archive/0020-sse-artist-follow-notifications.md) | SSE push notifications for artist follow | ADR 0037 and ADR 0036 |
| [0029](archive/0029-primary-resolved-replication-authority.md) | Primary resolver authority for replicated read models | ADR 0032 |
| [0018](archive/0018-proof-of-possession-mutations.md) | Proof-of-possession for feed and track mutations | ADR 0056 |
| [0010](archive/0010-distribution-and-deployment.md) | Distribution and deployment | ADR 0063 |
| [0021](archive/0021-live-events.md) | Live event support | ADR 0064 |
| [0035](archive/0035-add-track-level-publisher-text.md) | Track-level publisher text | ADR 0049 for the Wavlake clause. Tests enforce the rest: `tests/api_canonical_query_tests.rs` and `tests/adr0049_text_field_tests.rs` |
| [0038](archive/0038-item-level-publisher-remote-items.md) | Item-level `remoteItem` extraction and the non-music list filter. Changed by ADR 0049, ADR 0071 §5 and ADR 0094 | ADR 0111 |
| [0011](archive/0011-rss-crawler.md) | RSS crawler implementation | ADR 0072, ADR 0073 and ADR 0074. ADR 0073 §5 names the owner of each other section |
| [0042](archive/0042-query-responses-name-the-field-owner.md) | A query response field names its owner | Tests: `tests/adr0042_field_owner_tests.rs` |
| [0043](archive/0043-feed-publication-date-records-its-source-element.md) | A feed publication date records its source element | Tests: `tests/adr0043_release_date_tests.rs` and `stophammer-parser/tests/basic.rs` |
| [0051](archive/0051-feed-content-comes-from-its-source-url.md) | Only content from the stored source URL changes a feed record. Authentication is first and cannot be removed | Tests: `tests/adr0051_classify_tests.rs`, `tests/adr0051_source_url_tests.rs` and the crawler `src/crawl.rs` |
| [0057](archive/0057-a-feed-can-block-this-index.md) | A `podcast:block` at the source URL retires the feed, with no durable block. The slug of this index is `musicindex`. ADR 0079 amends §4 | Tests: `tests/adr0057_podcast_block_tests.rs` and `stophammer-parser/tests/blocks.rs` |
| [0058](archive/0058-a-copy-of-a-feed-is-public.md) | A mirror body with different tracks or payment routes is a public copy. The operator keeps the source or relocates. A relocation clears `last_build_date` and `declared_self_url`. At most 20 rows for each GUID. A copy row gives its item titles and image (§1c), its feed list compared by the resolved feeds (§1d), and the duration, enclosure URL and date of each item and the channel author (§1e) | Tests: the seven `tests/adr0058_*` files |
| [0028](archive/0028-require-dedicated-sync-token.md) | A dedicated sync token is required | Tests: `tests/sync_register_auth_tests.rs`, `tests/sync_reconcile_auth_tests.rs` and the `SyncAuth` tests in `src/community.rs` |
| [0044](archive/0044-api-contract-declares-its-fields.md) | The API contract declares its fields. A `v1` rename needs a version | Tests: `tests/adr0044_schema_refs_tests.rs`, `tests/adr0044_contract_guard_tests.rs` and `tests/adr0044_field_removal_tests.rs` |
| [0048](archive/0048-every-track-resolves-to-a-payment-route.md) | The V4V gate is track coverage, not a feed-level block | Tests: `tests/adr0048_track_coverage_tests.rs` |
| [0016](archive/0016-push-gossip-tracker-elimination.md) | Push-based gossip. Tracker elimination. The tracker sections are superseded by ADR 0075 | ADR 0075 for the tracker sections. Tests: `tests/adr0016_peer_rules_tests.rs`, `tests/push_delivery_retry_tests.rs` and the unit tests of `src/community.rs` |
| [0023](archive/0023-schema-migrations.md) | Versioned schema migrations | Tests: `tests/migration_tests.rs`, `tests/adr0023_migration_hash_tests.rs` and `tests/adr0023_open_db_order_tests.rs` |
| [0049](archive/0049-publisher-relationships-are-rss-facts.md) | A publisher relationship is a set of RSS facts. The crawler follows publisher links, and the node resolves a back-link by GUID or by an observed URL. A role is confirmed only when both sides state the same set, and a link whose sides differ is not confirmed (§6a). Replaces the Wavlake exception of ADR 0035 | Tests: the `tests/adr0049_*` files, `stophammer-crawler/src/follow.rs` and `stophammer-crawler/src/modes/refresh.rs` |
| [0054](archive/0054-a-fetch-reaches-only-public-feed-hosts.md) | Each fetch of a URL from RSS or a podping reaches only public addresses, with body, redirect and follow limits. A non-web URL field is kept raw and not served. A link that starts with a host name and has no scheme reads as `https`, with a flag (§4a) | Tests: `tests/adr0054_*`, `tests/sync_register_ssrf_tests.rs`, `fetch-guard/tests/` of musicindex-lib (musicindex ADR 0104 R-LYRIC-9 item 2), `stophammer-crawler/src/fetch_guard.rs`, `src/crawl.rs` and `src/follow.rs`, and `stophammer-parser/tests/web_link.rs` for §4 and §4a, whose code is in the parser |
| [0060](archive/0060-a-list-feed-keeps-its-items.md) | A `musicL` feed keeps `itemGuid`, `title` and its value block. Each entry gives its indexed track. The crawler follows a list, at most 1,000 URLs. Amends ADR 0049 §2 and ADR 0054 §3 | Tests: `tests/adr0060_list_items_tests.rs`, the list tests of `stophammer-parser/tests/regression.rs`, and `stophammer-crawler/src/follow.rs` and `src/feed_skip.rs` |
| [0072](archive/0072-a-feed-fetch-accepts-compression.md) | A feed fetch accepts `gzip` and `br`, and sends `Accept`. The snapshot download does not ask for compression. The hash is over the decoded body. A stored `ETag` with `-gzip` or `-br` is sent with its base tag, and a batch pass counts wasted `200` answers. Amends ADR 0050 §2 and §6 | Tests: `stophammer-crawler/src/crawl.rs`, `src/modes/batch.rs`, `src/modes/gossip.rs` and `src/modes/import.rs` |
| [0068](archive/0068-a-publisher-row-gives-its-link-facts.md) | A publisher row of `GET /v1/feeds/recent` gives `two_way_link_count`, `stated_rels`, `agreed_roles` and `confirmed_release_artists`, as role tokens over confirmed links (§5). Opt-in with `include=link_facts`. The filters `stated_rel` and `two_way_links=none` keep only matching rows (§4). ADR 0071 adds the facts to the two name lists, and ADR 0076 to a `publisher` search row | ADR 0099 |
| [0070](archive/0070-a-name-list-gives-each-identity-one-row.md) | `GET /v1/feeds/by-name` and `GET /v1/artist-names` give lists in name order, with one sort key in `sort_name`. The artist list gives one row for each publisher feed and one for each name of the name level, and merges no row by text. The node keeps the artist list in memory, and builds it again after a change, at most one time in 30 seconds (§4a). HitIt request 6 | ADR 0099 |
| [0071](archive/0071-a-list-row-links-what-it-names.md) | A list row links what it names: a feed title has its GUID, a count names its list, and a route declares each include (§1). The artist list gives link facts and `first_named_count`, a release row gives `named_feeds`, `by-name` takes `artist_key`, and search takes `type=publisher`. HitIt request 8 | ADR 0099, and ADR 0100 for §5 |
| [0078](archive/0078-a-search-index-row-holds-only-searchable-text.md) | The index holds only `name`, `title` and `description`, and keeps a copy of that text. A retire deletes each row type of the feed, a publisher hit gives the quality of its feed, and each word of `q` is an FTS5 phrase. One rebuild at the first open. Amends ADR 0022 | ADR 0100 |
| [0080](archive/0080-a-search-takes-phrases-and-field-filters.md) | `q` holds phrases in double quotes. Search takes filters by artist, title, release, kind, track count, date, duration and host, and `not_` exclusions. Three error codes name a filter error. A search with no `q` gives rows newest first, and `feeds` stores `feed_host`. Amends ADR 0078 §5 (HitIt request 10) | ADR 0100 |
| [0084](archive/0084-a-search-and-a-list-take-a-sort.md) | `GET /v1/search` takes `sort`: relevance, name or date. It and the three list routes take `reverse`. The defaults do not change. A track stores `title_sort`. Adds to ADR 0070 §2 and §3 and ADR 0080 §6 (HitIt request 15) | ADR 0099 |
| [0085](archive/0085-a-name-list-takes-the-role-filters.md) | `GET /v1/feeds/by-name` takes `stated_rel` and `two_way_links`. `title` on a track also reads the title of its feed. The node still infers no kind. Adds to ADR 0068 §4 and ADR 0070 §2, and amends ADR 0080 §2 (musicindex.org request 21, HitIt request 14) | ADR 0099 for §1 to §3, and ADR 0100 for §4 to §6 |
| [0086](archive/0086-a-search-matches-the-start-of-the-last-word.md) | The last word of `q` matches as a prefix, unless it is in double quotes. A hit with the whole word keeps its rank and comes first. The index does not change. Adds to ADR 0080 §1 and ADR 0078 §5 (research request of 2026-10-23) | ADR 0100 |
| [0087](archive/0087-a-search-orders-its-hits-by-field.md) | With `sort=relevance`, a hit with all words in the title or the artist name comes first, then a hit across the two, then each other hit. The offset goes only into `effective_rank`, and `rank` is the BM25 score. A search does less work per row. Amends ADR 0086 §2 (musicindex.org request 25) | ADR 0100 |
| [0089](archive/0089-an-artist-list-takes-newest-first.md) | `GET /v1/feeds/recent` takes `artist_key`, and `GET /v1/artist-names` takes `sort=date` with the row field `newest_release_at`. The capability `artist_newest` names them. Adds to ADR 0084 §3 and §11 and ADR 0071 §4 (musicindex ADR 0053) | ADR 0099 |
| [0090](archive/0090-a-name-sorts-by-a-folded-key.md) | A name list sorts by a folded order key: accents removed, numbers by value, and a `#` group before `A` for each name that does not start with a letter from `a` to `z`. `from=#` names the group. The identity key does not change. Amends ADR 0070 §1 and ADR 0084 §8 | ADR 0099 |
| [0091](archive/0091-an-artist-list-takes-the-role-filters.md) | `GET /v1/artist-names` takes `stated_rel` and `two_way_links`, and each `include=publisher` row of `GET /v1/feeds/{guid}` gives `newest_item_at`. §1a adds `release_artist` and `release_artist_source` to a publisher row of that list. The capabilities `artist_role_filter`, `artist_row_release_artist` and `publisher_row_date` name them (musicindex.org requests 28 and 29) | ADR 0099 |
| [0092](archive/0092-an-artist-row-counts-its-releases-by-track-count.md) | Each row with `two_way_link_count`, and each `name` row of `GET /v1/artist-names`, gives `release_track_counts`: the releases of its total for each `episode_count`. The node infers no kind. The capability `release_track_counts` names it (musicindex.org request 30) | ADR 0099 |
| [0099](archive/0099-the-lists-and-their-rows.md) | The lists and their rows: one current ADR for the release lists, the artist list, the link facts, the name keys and the sort, from 2026-11-14. ADRs 0102, 0110 and 0119 changed it | ADR 0126 |
| [0094](archive/0094-a-feed-hit-states-its-medium-kind-and-date.md) | `GET /v1/search` takes `medium`, and `music,musicL` adds the playlists to the feed rows. The index holds a playlist as the row type `playlist`. Each feed and publisher hit gives `medium`, `release_kind` and `newest_item_at`. The capabilities `search_medium` and `search_feed_summary` name them. Amends ADR 0071 §5 and ADR 0038 (musicindex.org requests 23 and 26, HitIt request 11 item 1) | ADR 0100 |
| [0108](archive/0108-the-node-caches-timed-lyrics-outside-the-event-log.md) | A node worker fetches, normalizes and caches the timed lyrics of each track, and `include=lyrics` gives them. No code held it | musicindex ADR 0104 R-LYRIC-6: a separate lyrics index keeps and serves the lyrics |
| [0103](archive/0103-a-marked-publisher-feed-is-a-person.md) | A publisher feed with a `podcast:txt` person mark is a person, with no release. No code held it | Musicindex ADR 0144 (musicindex commit `aef94c9`). [ADR 0130](0130-the-index-holds-person-feeds-and-their-links.md) has the index rules |
| [0109](archive/0109-our-podcast-group-holds-a-curated-list.md) | Our podcast group admits the feeds of a curated OPML list | ADR 0114 |

## Status Needs A Check

No recorded status disagrees with the code now.

Two files use a different status format. ADR 0039 and ADR 0040 give
`- Status:` in a list, and the rest use a `## Status` heading.

## ADR Workflow

This repo keeps architecture decision records in `docs/adr/`.

Use the ADR guidance and tooling curated at:

- https://adr.github.io/
- https://adr.github.io/adr-tooling/

For this repo, use the official Nygard-style
[`adr-tools`](https://github.com/npryce/adr-tools) command-line tool rather
than local custom scripts.

Install guidance from upstream:

- https://github.com/npryce/adr-tools/blob/master/INSTALL.md

Typical workflow:

```bash
adr help
adr list
adr new "Your decision title"
adr new -s 24 "Your replacement decision"
```

Notes for this repo:

- `.adr-dir` points `adr-tools` at `docs/adr/`
- ADRs live in `docs/adr/`, not the upstream default `doc/adr/`
- `docs/adr/templates/template.md` overrides the upstream default so new ADRs
  match this repo's current `# ADR NNNN: ...` plus `## Status` formatting
- the existing ADR set predates this standardization and is slightly mixed in
  formatting
- new ADRs should follow the `adr-tools` / Nygard shape unless we explicitly
  migrate to a different template family later
