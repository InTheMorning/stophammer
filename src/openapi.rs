#![expect(
    clippy::unreadable_literal,
    reason = "OpenAPI examples preserve raw timestamp and byte values to match the published API docs"
)]

//! `OpenAPI` document for the custom API explorer.
//!
//! The runtime docs UI is intentionally custom (`api.html`) so it can match the
//! project's existing visual design. This module generates the `OpenAPI` document
//! that powers that UI.

use serde_json::{Value, json};

use crate::{api, ingest, query, sync};

/// Returns the primary-node `OpenAPI` document.
#[must_use]
pub fn primary_document() -> utoipa::openapi::OpenApi {
    document(DocMode::Primary)
}

/// Returns the community/read-only `OpenAPI` document.
#[must_use]
pub fn readonly_document() -> utoipa::openapi::OpenApi {
    document(DocMode::Readonly)
}

/// Returns the embedded API explorer HTML.
#[must_use]
pub const fn api_explorer_html() -> &'static str {
    include_str!("../api.html")
}

#[derive(Clone, Copy)]
enum DocMode {
    Primary,
    Readonly,
}

fn document(mode: DocMode) -> utoipa::openapi::OpenApi {
    let mut doc: utoipa::openapi::OpenApi =
        serde_json::from_value(spec_value(mode)).expect("static OpenAPI document must be valid");
    let feed_track_item: utoipa::openapi::path::PathItem =
        serde_json::from_value(feed_track_path_item(mode))
            .expect("feed-scoped track path item must be valid");
    doc.paths.paths.insert(
        "/v1/feeds/{guid}/tracks/{track_guid}".into(),
        feed_track_item,
    );
    for (_, path, class) in api::ROUTE_CLASSES {
        if *class == api::RouteClass::MusicPath {
            if let Some(item) = doc.paths.paths.get(*path).cloned() {
                let group_path = path.replacen("/v1", "/music/v1", 1);
                doc.paths.paths.insert(group_path, item);
            }
            continue;
        }
        if *class != api::RouteClass::Group {
            continue;
        }
        let Some(item) = doc.paths.paths.get(*path).cloned() else {
            continue;
        };
        for group in stophammer_parser::medium_group::MediumGroup::ALL {
            // ADR 0110 §6.1: `/v1` stays for `music`, and each group also has
            // the path `/{group}/v1`.
            let group_path = path.replacen("/v1", &format!("/{}/v1", group.name()), 1);
            doc.paths.paths.insert(group_path, item.clone());
        }
    }
    doc
}

#[expect(
    clippy::too_many_lines,
    reason = "The static OpenAPI path map is easiest to audit as one contiguous definition"
)]
fn spec_value(mode: DocMode) -> Value {
    let mut paths = serde_json::Map::new();
    let mut track_batch_body = json_request_body(
        "Read the tracks of the given pairs.",
        json!({"tracks": [{"feed_guid": "feed-guid", "track_guid": "track-guid"}]}),
    );
    track_batch_body["content"]["application/json"]["schema"] =
        json!({"$ref": "#/components/schemas/TrackBatchRequest"});
    paths.insert(
        "/v1/track-batch".into(),
        json!({"post": operation(
            "Read a track batch",
            "Reads a maximum of 100 pairs in request order. Unknown pairs give a null track.",
            "Tracks",
            vec![include_query_param(query::TRACK_INCLUDES)],
            Some(track_batch_body),
            json!({
                "200": json_response(
                    "One result for each requested pair.",
                    envelope_schema(json!({"type": "array", "items": {"$ref": "#/components/schemas/TrackBatchResult"}})),
                    query_envelope_example(json!([])),
                ),
                "400": error_response("The body is invalid or has more than 100 pairs.")
            }),
            None,
        )}),
    );
    paths.insert(
        "/health".into(),
        json!({
            "get": operation(
                "Health check",
                "Liveness probe that returns plain text `ok`.",
                "Core",
                vec![],
                None,
                json!({
                    "200": text_response("Server is healthy.", "ok")
                }),
                None
            )
        }),
    );
    paths.insert(
        "/node/info".into(),
        json!({
            "get": operation(
                "Node public key and build values",
                "Returns this node's ed25519 public key and its build values: `version`, `git_revision` and `built_at` (musicindex ADR 0083 R-VERSION-3). An unknown value is null. `mediums` lists the medium groups of the node in the sequence of `NODE_MEDIUMS`, each with its `admission` value (ADR 0110 section 8.1). A reader takes an absent `mediums` as `music` with `open`.",
                "Core",
                vec![],
                None,
                json!({
                    "200": json_response(
                        "Node information.",
                        json!({ "$ref": "#/components/schemas/NodeInfoResponse" }),
                        json!({
                            "node_pubkey": "0805c402f021e6e0dfbb6b2f5d34628f7b166b075a0170e6e5e293c50b3b55e2",
                            "version": "0.21.1",
                            "git_revision": "a1b2c3d-dirty",
                            "built_at": "2026-09-25T10:30:45Z"
                        })
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/feeds/{guid}/tracks/{track_guid}/podcast-plays".into(),
        json!({
            "get": operation(
                "List podcast plays of a track",
                "Lists shown podcast episodes that play a music track.",
                "Tracks",
                vec![
                    path_param("guid", "string", "Music feed GUID."),
                    path_param("track_guid", "string", "Track GUID."),
                    limit_query_param("Maximum rows to return.", query::LIST_LIMIT_MAX),
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                ],
                None,
                json!({
                    "200": json_response(
                        "Podcast plays and counts.",
                        json!({ "$ref": "#/components/schemas/PodcastPlaysResponse" }),
                        json!({"data": [], "podcast_play_count": 0, "podcast_count": 0,
                            "pagination": {"cursor": null, "has_more": false}, "meta": {}})
                    ),
                    "400": error_response("The cursor is invalid."),
                    "404": error_response("The track is not found in the specified feed.")
                }),
                None
            )
        }),
    );
    paths.insert(
        "/sync/events".into(),
        json!({
            "get": operation(
                "Poll incremental events",
                "Paginated event log for community nodes to poll.",
                "Sync",
                vec![
                    query_param("after_seq", "integer", Some("int64"), false, "Return events with `seq > after_seq`."),
                    query_param("limit", "integer", Some("int64"), false, "Maximum events to return (capped at 1000).")
                ],
                None,
                json!({
                    "200": json_response(
                        "Incremental events page.",
                        json!({ "type": "object" }),
                        json!({
                            "events": [event_example()],
                            "has_more": false,
                            "next_seq": 42
                        })
                    ),
                    "403": error_response("Missing or invalid sync token.")
                }),
                Some(sync_security())
            )
        }),
    );
    paths.insert(
        "/sync/peers".into(),
        json!({
            "get": operation(
                "List sync peers",
                "Returns all known active peer nodes.",
                "Sync",
                vec![],
                None,
                json!({
                    "200": json_response(
                        "Known sync peers.",
                        json!({ "$ref": "#/components/schemas/PeersResponse" }),
                        json!({
                            "nodes": [{
                                "node_pubkey": "hex-ed25519-pubkey",
                                "node_url": "https://community-node.example.com/sync/push",
                                "last_push_at": 1710288000
                            }]
                        })
                    ),
                    "403": error_response("Missing or invalid sync token.")
                }),
                Some(sync_security())
            )
        }),
    );
    paths.insert(
        "/v1/feeds/recent".into(),
        json!({
            "get": operation(
                "List recent feeds",
                "Lists source feeds in recent-source order for provenance and debugging workflows.",
                "Feeds",
                vec![
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    limit_query_param("Maximum rows to return.", query::LIST_LIMIT_MAX),
                    include_query_param(query::FEED_LIST_INCLUDES),
                    query_param("medium", "string", None, false, "Optional feed medium filter. Defaults to `music`. Use `all` for every medium."),
                    query_param("stated_rel", "string", None, false, "With `medium=publisher`: keep only the rows with this role token in `stated_rels`. The value is lowercased (ADR 0068 sections 4 and 5). Gives the link facts."),
                    query_param("two_way_links", "string", None, false, "With `medium=publisher`: `none` keeps only the rows with `two_way_link_count` 0 (ADR 0068 section 4). Gives the link facts."),
                    query_param("artist_key", "string", None, false, "Keeps only the music releases that the `name` row of `GET /v1/artist-names` with this `key` counts, as on `GET /v1/feeds/by-name` (ADR 0089 section 1). Needs `medium=music`, and conflicts with `named_feed_guid`. A node without the capability `artist_newest` ignores it."),
                    query_param("named_feed_guid", "string", None, false, "Keeps only the music releases with a `named_feeds` entry for this GUID, at each rank, confirmed or not. Includes a release that names a feed the node does not hold. Needs `medium=music`, and conflicts with `artist_key` (ADR 0076 section 2)."),
                    query_param("reverse", "boolean", None, false, "`true` gives the oldest item first. A feed with no dated item still comes last. The cursor of a reversed page works only with `reverse=true`, and a cursor from the usual direction gives 400 (ADR 0084 sections 3, 6 and 9). Any other value than `true` or `false` gives 400.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Paginated recent feeds.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/FeedResponse" }
                        })),
                        query_envelope_example(json!([
                            {
                                "feed_guid": "feed-guid",
                                "feed_url": "https://example.com/feed.xml",
                                "title": "Recent Feed",
                                "explicit": false,
                                "declared_explicit": false,
                                "raw_medium": "music"
                            }
                        ]))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/feeds/playlist-publishers".into(),
        json!({
            "get": operation(
                "List playlist publishers",
                "Lists publisher feeds with confirmed playlists.",
                "Feeds",
                vec![
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    limit_query_param("Maximum rows to return.", query::LIST_LIMIT_MAX)
                ],
                None,
                json!({"200": json_response("Playlist publishers.", envelope_schema(json!({"type":"array", "items":{"$ref":"#/components/schemas/PlaylistPublisherRow"}})), query_envelope_example(json!([])))}),
                None
            )
        }),
    );
    paths.insert(
        "/v1/feeds/by-url".into(),
        json!({
            "get": operation(
                "Get a feed by its URL",
                "Gives the GUID of the feed that one RSS URL names (ADR 0088). The node compares the URL as given, then with no fragment, with the other one of `http` and `https`, and with the trailing slash added or removed. For each form, the `feed_url` of a feed comes first, then the URL of a copy, then a URL that gave the GUID at an earlier ingest. The node does not follow the URL. Read the feed at `href`.",
                "Feeds",
                vec![
                    query_param("url", "string", None, true, "The RSS URL: an absolute `http` or `https` URL of at most 2048 bytes, with no user name or password.")
                ],
                None,
                json!({
                    "200": json_response(
                        "The feed that the URL names, and how the URL names it.",
                        envelope_schema(json!({ "$ref": "#/components/schemas/FeedUrlMatch" })),
                        query_envelope_example(json!({
                            "feed_guid": "feed-guid",
                            "href": "/v1/feeds/feed-guid",
                            "match": "feed_url",
                            "matched_url": "https://example.com/feed.xml"
                        }))
                    ),
                    "400": error_response("Missing or invalid `url` parameter."),
                    "404": json_response(
                        "No feed has the URL. Carries `superseded_by` when the URL names a GUID that a GUID change retired (ADR 0052 section 5).",
                        json!({ "$ref": "#/components/schemas/FeedSupersededBody" }),
                        json!({ "error": "feed not found", "superseded_by": "new-feed-guid" })
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/feeds/by-name".into(),
        json!({
            "get": operation(
                "List feeds by name",
                "Lists the feeds of one medium in the order of the stored sort key, then feed_guid (ADR 0070 section 2).",
                "Feeds",
                vec![
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    limit_query_param("Maximum rows to return.", query::LIST_LIMIT_MAX),
                    include_query_param(query::FEED_LIST_INCLUDES),
                    query_param("medium", "string", None, false, "Optional feed medium filter. Defaults to `music`. Use `all` for every medium."),
                    query_param("from", "string", None, false, "Starts the list at the first row whose sort key is equal to or after the sort key of this text. Ignored when `cursor` is present."),
                    query_param("stated_rel", "string", None, false, "With `medium=publisher`: keep only the rows with this role token in `stated_rels`. The value is lowercased (ADR 0068 sections 4 and 5, ADR 0085 section 1). Gives the link facts. One request examines at most 1,000 rows, so a page can be short or empty with `has_more` true (ADR 0085 section 2). A client sends this parameter only when `GET /v1/node/capabilities` lists `sort` (ADR 0085 section 3)."),
                    query_param("two_way_links", "string", None, false, "With `medium=publisher`: `none` keeps only the rows with `two_way_link_count` 0 (ADR 0068 section 4, ADR 0085 section 1). Gives the link facts. The scan limit and the capability rule of `stated_rel` apply."),
                    query_param("artist_key", "string", None, false, "Keeps only the music releases that the `name` row of `GET /v1/artist-names` with this `key` counts in `release_count` (ADR 0071 section 4). Needs `medium=music`. A key with no `name` row gives an empty list."),
                    query_param("named_feed_guid", "string", None, false, "Keeps only the music releases with a `named_feeds` entry for this GUID, at each rank, confirmed or not. Includes a release that names a feed the node does not hold. Needs `medium=music`, and conflicts with `artist_key` (ADR 0076 section 2)."),
                    query_param("reverse", "boolean", None, false, "`true` gives Z to A, with `feed_guid` in descending order. Then `from` starts at the last row whose sort key starts with the sort key of the text (ADR 0084 sections 3 and 7). The cursor of a reversed page works only with `reverse=true`, and a cursor from the usual direction gives 400 (section 9). Any other value than `true` or `false` gives 400.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Paginated feeds in sort-key order.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/FeedResponse" }
                        })),
                        query_envelope_example(json!([
                            {
                                "feed_guid": "feed-guid",
                                "feed_url": "https://example.com/feed.xml",
                                "title": "A Sorted Feed",
                                "raw_medium": "music",
                                "sort_name": "a sorted feed"
                            }
                        ]))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/hosts".into(),
        json!({
            "get": operation(
                "List hosts",
                "Lists each host of the feeds that a search of the group reads, with the number of feeds that have exactly that host, in the byte order of the host (ADR 0123 section 2). The node keeps the list in memory (ADR 0119). A node without the capability `host_list` gives 404.",
                "Feeds",
                vec![
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    limit_query_param("Maximum rows to return.", query::LIST_LIMIT_MAX),
                    query_param("from", "string", None, false, "Starts the list at the first host equal to or after this text in lower case. Ignored when `cursor` is present. The node does not stop the page at the end of a prefix.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Paginated host rows in host order.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/HostRow" }
                        })),
                        query_envelope_example(json!([
                            { "host": "wavlake.com", "feed_count": 7521 }
                        ]))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/artist-names".into(),
        json!({
            "get": operation(
                "List artist names",
                "Lists one row for each publisher feed and one row for each sort key of the releases of the name level, in the order of sort_name, then kind, then key (ADR 0070 sections 3 and 4).",
                "Feeds",
                vec![
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    limit_query_param("Maximum rows to return.", query::LIST_LIMIT_MAX),
                    include_query_param(query::ARTIST_NAME_INCLUDES),
                    query_param("from", "string", None, false, "Starts the list at the first row whose sort key is equal to or after the sort key of this text. Ignored when `cursor` is present."),
                    query_param("sort", "string", None, false, "`name` (default) or `date`. `date` gives the newest `newest_release_at` first, and a row with no date last, in each direction (ADR 0089 section 2). `from` needs `name`. A node without the capability `artist_newest` ignores it."),
                    query_param("stated_rel", "string", None, false, "Keeps only the `publisher` rows with this role token in `stated_rels`, the rows of `GET /v1/feeds/recent?medium=publisher` with the same value. A `name` row never matches (ADR 0091 section 1). A node without the capability `artist_role_filter` ignores it."),
                    query_param("two_way_links", "string", None, false, "`none` keeps only the `publisher` rows with `two_way_link_count` 0. A `name` row never matches (ADR 0091 section 1). A node without the capability `artist_role_filter` ignores it."),
                    query_param("reverse", "boolean", None, false, "`true` gives Z to A, with `sort_name`, `kind` and `key` in descending order. Then `from` starts at the last row whose sort key starts with the sort key of the text (ADR 0084 sections 3 and 7). The cursor of a reversed page works only with `reverse=true`, and a cursor from the usual direction gives 400 (section 9). Any other value than `true` or `false` gives 400.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Paginated artist-name rows in sort-key order.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/ArtistNameRow" }
                        })),
                        query_envelope_example(json!([
                            {
                                "kind": "name",
                                "explicit": null,
                                "name": "A Sorted Artist",
                                "sort_name": "a sorted artist",
                                "key": "a sorted artist",
                                "feed_guid": null,
                                "image_url": null,
                                "release_count": 1
                            }
                        ]))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/feeds/{guid}/route-history".into(),
        json!({
            "get": operation(
                "Get feed route history",
                "Returns each change of the payment recipients of a feed and its tracks, read from the signed event log (ADR 0053 section 4).",
                "Feeds",
                vec![
                    path_param("guid", "string", "Feed GUID.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Route-history entries, in `seq` order, the newest last.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/RouteHistoryEntry" }
                        })),
                        query_envelope_example(json!([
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
                        ]))
                    ),
                    "404": error_response("No event names a route set of this feed.")
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/feeds/{guid}/copies".into(),
        json!({
            "get": operation(
                "Get feed copies",
                "Returns each row of the ADR 0058 feed-copy summary of a feed: the URL, the two differences against the current record, guid_origin, the item titles and image, and the resolution when one exists.",
                "Feeds",
                vec![
                    path_param("guid", "string", "Feed GUID.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Feed-copy rows, in `first_seen` order.",
                        json!({ "$ref": "#/components/schemas/FeedCopiesResponse" }),
                        json!({
                            "data": [
                                {
                                    "url": "https://mirror.example.com/feed.xml",
                                    "first_seen": 1710288000,
                                    "last_seen": 1710300000,
                                    "title": "Mirror Feed",
                                    "differs_tracks": false,
                                    "differs_recipients": true,
                                    "guid_origin": false,
                                    "open": true,
                                    "feed_recipients": [{ "address": "attacker@ln.example", "split": 100 }],
                                    "track_recipients": {},
                                    "resolution": null
                                }
                            ],
                            "pagination": { "cursor": null, "has_more": false },
                            "meta": { "api_version": "v1", "node_pubkey": "hex-pubkey" },
                            "copies_over_limit": 0
                        })
                    ),
                    "404": error_response("Feed not found.")
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/feed-problems".into(),
        json!({
            "get": operation(
                "Get feed problems",
                &format!("Returns problems for exactly one URL, GUID or host (ADR 0129). Known kinds: {}. A client ignores an unknown kind.", crate::problems::KINDS.join(", ")),
                "Feeds",
                vec![
                    query_param("url", "string", None, false, "Feed URL, including an observed URL before a move."),
                    query_param("guid", "string", None, false, "Feed GUID."),
                    query_param("host", "string", None, false, "Stored host, with ASCII case ignored."),
                    limit_query_param("Maximum rows. The default is 50.", query::LIST_LIMIT_MAX),
                    query_param("cursor", "string", None, false, "Cursor of the previous page.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Problems in feed GUID sequence, then newest first. One host request examines a maximum of 500 feeds, so a host page can have fewer rows than the limit, or no row, while has_more is true.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/FeedProblemResponse" }
                        })),
                        query_envelope_example(json!([]))
                    ),
                    "400": error_response("Incorrect selector, URL or cursor."),
                    "404": json_response("Feed not found. A superseded feed can give superseded_by.", json!({"$ref": "#/components/schemas/FeedSupersededBody"}), json!({"error": "feed not found"}))
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/copies".into(),
        json!({
            "get": operation(
                "List records with an open copy",
                "Returns each record that has at least one open ADR 0058 copy, or a copies_over_limit counter above zero, newest first.",
                "Feeds",
                vec![
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    limit_query_param("Maximum rows to return, at most 100.", query::SEARCH_LIMIT_MAX)
                ],
                None,
                json!({
                    "200": json_response(
                        "Paginated list of records with an open copy.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/CopyRecordResponse" }
                        })),
                        query_envelope_example(json!([
                            {
                                "feed_guid": "feed-guid",
                                "feed_url": "https://example.com/feed.xml",
                                "title": "Victim Feed",
                                "copy_count": 1,
                                "copies_over_limit": 0,
                                "newest_first_seen": 1710300000
                            }
                        ]))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/guid-changes".into(),
        json!({
            "get": operation(
                "List GUID changes",
                "Returns an empty list. ADR 0106 §4 keeps this route for compatibility.",
                "Feeds",
                vec![
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    limit_query_param("Maximum rows to return, at most 100.", query::SEARCH_LIMIT_MAX)
                ],
                None,
                json!({
                    "200": json_response(
                        "Empty list of GUID changes.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/GuidChangeResponse" }
                        })),
                        query_envelope_example(json!([]))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/live-items".into(),
        json!({
            "get": operation(
                "List live items",
                "Returns the live-event rows of every public feed, with feed_guid, paged by feed_guid then live_item_guid (ADR 0064 section 6). `view` picks `now` (the default), `upcoming` or `all`; the raw filters status, live_value, ends_after and starts_after apply only with view=all.",
                "Live Items",
                vec![
                    query_param("view", "string", None, false, "`now` (the default), `upcoming` or `all`."),
                    query_param("status", "string", None, false, "With view=all only: pending, live or ended."),
                    query_param("live_value", "string", None, false, "With view=all only: set or none."),
                    query_param("ends_after", "integer", Some("int64"), false, "With view=all only: Unix seconds. Selects rows whose scheduled_end is after this time."),
                    query_param("starts_after", "integer", Some("int64"), false, "With view=all only: Unix seconds. Selects rows whose scheduled_start is after this time."),
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    limit_query_param("Maximum rows to return.", query::LIST_LIMIT_MAX)
                ],
                None,
                json!({
                    "200": json_response(
                        "Paginated list of live-event rows.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/LiveItemListResponse" }
                        })),
                        query_envelope_example(json!([
                            {
                                "feed_guid": "feed-guid",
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
                                "confirming_relay": true
                            }
                        ]))
                    ),
                    "400": error_response("Unknown view, unknown filter value, a raw filter with a view other than all, or an invalid cursor.")
                }),
                None
            )
        }),
    );
    paths.insert("/v1/feeds/{guid}".into(), feed_path_item(mode));
    paths.insert("/v1/tracks/{guid}".into(), track_path_item(mode));
    paths.insert(
        "/v1/recent-tracks".into(),
        json!({
            "get": operation(
                "List the newest tracks",
                "Lists tracks without the hidden mark from the path group by publication date, feed GUID, then track GUID, in descending order. ADR 0128.",
                "Tracks",
                vec![
                    limit_query_param("Maximum rows to return. The default is 50.", query::LIST_LIMIT_MAX),
                    query_param("cursor", "string", None, false, "Opaque pagination cursor. Keep the same request parameters between pages."),
                    include_query_param(query::TRACK_LIST_INCLUDES),
                    json!({"name": "max_per_release", "in": "query", "required": false,
                        "schema": {"type": "integer", "minimum": 1, "maximum": 200},
                        "description": "Maximum tracks of each feed in the full filtered list. Without this parameter, no release limit applies."})
                ],
                None,
                json!({"200": json_response(
                    "Paginated newest tracks.",
                    envelope_schema(json!({"type": "array", "items": {"$ref": "#/components/schemas/ArtistTrackItem"}})),
                    query_envelope_example(json!([]))
                )}),
                None
            )
        }),
    );
    paths.insert(
        "/v1/tracks".into(),
        json!({
            "get": operation(
                "List tracks by artist",
                "Returns all tracks whose `track_artist` matches the given name. Only ASCII letters match without regard to case. Paginated newest-first.",
                "Tracks",
                vec![
                    query_param("artist", "string", None, true, "The full artist name. Only ASCII letters match without regard to case: `øystein` does not find `Øystein`."),
                    limit_query_param("Maximum rows to return.", query::LIST_LIMIT_MAX),
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    include_query_param(query::TRACK_LIST_INCLUDES)
                ],
                None,
                json!({
                    "200": json_response(
                        "Paginated artist tracks.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/ArtistTrackItem" }
                        })),
                        query_envelope_example(json!([
                            {
                                "track_guid": "track-guid",
                                "feed_guid": "feed-guid",
                                "title": "Track Title",
                                "track_artist": "Artist Name",
                                "track_artist_sort": "Name, Artist",
                                "explicit": false,
                                "pub_date": 1710288000,
                                "duration_secs": 210,
                                "image_url": "https://example.com/cover.jpg",
                                "track_image_url": null,
                                "feed_image_url": "https://example.com/cover.jpg",
                                "track_number": 1,
                                "feed_title": "Album Title",
                                "release_artist": "Artist Name",
                                "release_artist_source": "itunes_author",
                                "created_at": 1710288000
                            }
                        ]))
                    ),
                    "400": error_response("Missing or invalid `artist` parameter.")
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/search".into(),
        json!({
            "get": operation(
                "Search feeds and tracks",
                "Full-text search. Each hit contains each word and each phrase of `q`.",
                "Search",
                vec![
                    query_param("q", "string", None, false, "Search words and phrases. A phrase is text in double quotes, and its words must be in sequence. A hit contains each word and each phrase. The last word matches as the start of a word, unless it is in double quotes. A hit in the title or in the artist name comes first, and in each group a hit with the whole word comes before a hit by prefix (ADR 0087). The sequence of the rows is the order, and `rank` does not give it. The node reads no operator or column filter in `q`. A request with no word and no phrase in `q` gives the rows that match its filters, newest first, with `rank` 0. It needs one positive filter or one exclusion (ADR 0123 section 1)."),
                    query_param("type", "string", None, false, "Filter by entity type: `feed`, `track`, `publisher` or `person`. A publisher feed matches only `type=publisher`. Without `medium`, `type=feed` and no `type` match music feeds. `medium` can also select playlist rows."),
                    limit_query_param("Maximum results to return.", query::SEARCH_LIMIT_MAX),
                    query_param("cursor", "string", None, false, "Opaque keyset pagination cursor. A cursor is valid only for a search of its own form: with `q`, or with no `q`. The other form gives 400."),
                    include_query_param(query::SEARCH_INCLUDES),
                    query_param("sort", "string", None, false, "`relevance`, `name` or `date`. The default is `relevance` with a word in `q`, and `date` with no word. `relevance` needs a word in `q`. `name` is A to Z by the sort key of the title. `date` is newest first by `newest_item_at` of a feed or a publisher, and by `pub_date` of a track. A row with no key comes last in each direction. With `sort=name` a row gives `sort_name`, and with `sort=date` a row gives `sort_date`, when the request sends that sort. `rank` keeps its value on each sort (ADR 0084 sections 2, 6 and 10)."),
                    query_param("reverse", "boolean", None, false, "`true` reverses the sort: Z to A for `name`, oldest first for `date`. `relevance` cannot reverse, also when it is the default sort. The cursor of a page works only with the sort and the direction that gave it, and any other cursor gives 400. Any other value than `true` or `false` gives 400 with the code `unsupported_sort` (ADR 0084 sections 3, 5 and 9)."),
                    query_param("medium", "string", None, false, "Comma-separated `music` and `musicL` feed media. With no `type`, this selects feed rows and keeps track rows. With `type=feed`, it selects feed rows. It is unsupported with `type=track` or `type=publisher` (ADR 0094 section 1).")
                ]
                .into_iter()
                .chain(search_filter_params())
                .collect(),
                None,
                json!({
                    "200": json_response(
                        "Search results.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/SearchResponseItem" }
                        })),
                        query_envelope_example(json!([
                            {
                                "entity_type": "feed",
                                "entity_id": "feed-guid",
                                "explicit": false,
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
                                "entity_id": "track-guid",
                                "explicit": true,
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
                            }
                        ]))
                    ),
                    "400": json_response(
                        "The query has no word, or a parameter is not valid. A filter error has a `code` (ADR 0080 section 4).",
                        json!({ "$ref": "#/components/schemas/SearchFilterErrorBody" }),
                        json!({
                            "error": "release is not supported for type=publisher",
                            "code": "unsupported_filter",
                            "filter": "release"
                        })
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/node/capabilities".into(),
        json!({
            "get": operation(
                "Read node capabilities",
                "Returns API version, capabilities, supported entity types, and valid include parameters. `source` gives the URL of the source, the license, the `version` and the `git_revision` of the running build (ADR 0131 section 1, AGPL-3.0 section 13). An unknown `git_revision` is null.",
                "Node",
                vec![],
                None,
                json!({
                    "200": json_response(
                        "Node capability document.",
                        json!({ "$ref": "#/components/schemas/CapabilitiesResponse" }),
                        json!({
                            "api_version": "v1",
                            "node_pubkey": "hex-pubkey",
                            "capabilities": ["query", "search", "sync", "push"],
                            "entity_types": ["feed", "track"],
                            "include_params": {
                                "feed": query::FEED_INCLUDES,
                                "track": query::TRACK_INCLUDES,
                                "track_list": query::TRACK_LIST_INCLUDES
                            },
                            "search_filters": search_filters_example(),
                            "list_filters": query::list_filter_capabilities(),
                            "medium_groups": ["music", "podcast"],
                            "source": {
                                "url": crate::SOURCE_URL,
                                "license": "AGPL-3.0-only",
                                "version": "0.26.0",
                                "git_revision": "abc1234"
                            }
                        })
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/node/publisher-feeds".into(),
        json!({
            "get": operation(
                "List publisher feed sources",
                "Returns the GUID, source URL, and last change time of each held publisher feed. This path gives no item or group (ADR 0110 section 8.4).",
                "Node",
                vec![
                    query_param("cursor", "string", None, false, "Opaque pagination cursor."),
                    query_param("limit", "integer", Some("int64"), false, "Maximum rows to return. Defaults to 50 and is capped at 200."),
                    query_param("reverse", "boolean", None, false, "Read the rows in reverse time and GUID order.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Publisher feed source page.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/PublisherFeedSourceResponse" }
                        })),
                        query_envelope_example(json!([{
                            "feed_guid": "publisher-feed-guid",
                            "feed_url": "https://example.com/publisher.xml",
                            "updated_at": 1710288000
                        }]))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/peers".into(),
        json!({
            "get": operation(
                "List public peers",
                "Lists all known peer nodes from the public peer table.",
                "Node",
                vec![],
                None,
                json!({
                    "200": json_response(
                        "Public peers.",
                        json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/PeerResponse" }
                        }),
                        json!([
                            {
                                "node_pubkey": "hex-pubkey",
                                "node_url": "https://community-node.example.com/sync/push",
                                "last_push_at": 1710288000
                            }
                        ])
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/publishers".into(),
        json!({
            "get": operation(
                "Search publisher text",
                "Lists non-empty publisher text values with feed and track counts.",
                "Publishers",
                vec![
                    query_param("q", "string", None, false, "Optional substring filter."),
                    limit_query_param("Maximum publishers returned.", query::SEARCH_LIMIT_MAX),
                    query_param("case_sensitive", "boolean", None, false, "Set to `true` for case-sensitive matching. Defaults to `false`.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Publisher facet results.",
                        envelope_schema(json!({
                            "type": "array",
                            "items": { "$ref": "#/components/schemas/PublisherSearchItem" }
                        })),
                        query_envelope_example(json!([
                            {
                                "publisher_text": "Wavlake",
                                "feed_count": 42,
                                "track_count": 500
                            }
                        ]))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/publishers/{publisher}".into(),
        json!({
            "get": operation(
                "Get publisher detail",
                "Returns feeds and tracks whose stored publisher text contains the path parameter. Matching is partial (substring); case-insensitive by default.",
                "Publishers",
                vec![
                    path_param("publisher", "string", "Publisher text to match (substring)."),
                    limit_query_param("Maximum feeds and tracks returned.", query::LIST_LIMIT_MAX),
                    query_param("case_sensitive", "boolean", None, false, "Set to `true` for case-sensitive matching. Defaults to `false`.")
                ],
                None,
                json!({
                    "200": json_response(
                        "Publisher detail response.",
                        envelope_schema(json!({ "$ref": "#/components/schemas/PublisherDetailResponse" })),
                        query_envelope_example(json!({
                            "publisher_text": "Wavlake",
                            "feeds": [{
                                "feed_guid": "feed-guid",
                                "feed_url": "https://example.com/feed.xml",
                                "title": "Feed Title",
                                "image_url": "https://example.com/cover.jpg",
                                "episode_count": 12,
                                "raw_medium": "music"
                            }],
                            "tracks": [{
                                "track_guid": "track-guid",
                                "feed_guid": "feed-guid",
                                "title": "Track Title",
                                "image_url": "https://example.com/track.jpg",
                                "track_image_url": "https://example.com/track.jpg",
                                "feed_image_url": "https://example.com/cover.jpg",
                                "duration_secs": 240,
                                "track_number": 1
                            }]
                        }))
                    )
                }),
                None
            )
        }),
    );
    paths.insert(
        "/v1/publisher-links/stats".into(),
        json!({
            "get": operation(
                "Get publisher link statistics",
                "Gives the number of listed publisher links, by resolution: `guid`, `feed_url` or `unresolved`. ADR 0049 section 8.",
                "Publishers",
                vec![],
                None,
                json!({
                    "200": json_response(
                        "Publisher link statistics.",
                        envelope_schema(json!({ "$ref": "#/components/schemas/PublisherLinkStatsResponse" })),
                        query_envelope_example(json!({
                            "listed_links": 40,
                            "resolved_by_guid": 10,
                            "resolved_by_feed_url": 25,
                            "unresolved": 5
                        }))
                    )
                }),
                None
            )
        }),
    );
    if matches!(mode, DocMode::Primary) {
        paths.insert("/ingest/admission/{group}".into(), json!({"put": operation("Set admission URLs", "Sets admitted URLs for a held group.", "Ingest", vec![path_param("group", "string", "Group name.")], Some(json_request_body("Update admission URLs.", json!({"crawl_token":"token", "urls":["https://example.com/feed.xml"]}))), json!({"200": json_response("Changed URLs.", json!({"$ref":"#/components/schemas/AdmissionUpdateResponse"}), json!({"added":[],"removed":[]})), "400":error_response("The URL list is empty."), "403":error_response("The crawl token is invalid."), "409":error_response("The group is not held with list admission.")}), None)}));
        paths.insert("/v1/admission/{group}/unlisted".into(), json!({"get": operation("List unlisted feeds", "Lists held feeds when the source URL is not admitted.", "Ingest", vec![path_param("group", "string", "Group name.")], None, json!({"200": json_response("Unlisted feeds.", json!({"type":"array","items":{"$ref":"#/components/schemas/UnlistedAdmissionFeed"}}), json!([])), "403":error_response("The admin token is invalid."), "409":error_response("The group is not held with list admission.")}), None)}));
        paths.insert(
            "/ingest/feed".into(),
            json!({
                "post": operation(
                    "Submit crawl data",
                    "Crawler submission endpoint. The node selects the verifier chain and limits from the group of podcast:medium. It refuses a feed with no group or a group that it does not hold, with a [medium_group] reason. A publisher feed needs a held music feed reference by GUID or source URL. Otherwise, it gets [publisher] publisher_not_named before its chain runs. VERIFIER_CHAIN_PUBLISHER defaults to feed_guid. A publisher feed can have at most 1,000 remote items. A larger list gets status 400 with a [publisher] reason. A music body over 2 MiB or a podcast body over 16 MiB gets status 413. A music feed can have at most 500 tracks, and a podcast feed can have at most 5,000 tracks (ADR 0112 section 1). The crawl token is supplied in the JSON body.",
                    "Ingest",
                    vec![],
                    Some(json_request_body(
                        "Crawler submission payload.",
                        ingest_request_example()
                    )),
                    json!({
                        "200": json_response(
                            "Ingest result. A counted refusal of a held feed includes `retire_pending: true` (ADR 0110 section 10). The node retires the feed with reason `source_refused` after a second refusal a minimum of 24 hours after the first. The answer of that retire does not include `retire_pending`. A `source_conflict` reason (ADR 0051 section 5) also carries `source_url`, the stored source URL of the held record. A GUID change at the source URL applies in place (ADR 0106). Its warning names the old and new GUIDs. A `source_blocked` reason (ADR 0057 sections 2 and 3) means the source URL matches a `podcast:block` tag that applies to this index. A request with no `feed_data` and an `http_status` of `404` or `410` reports a gone source URL (ADR 0067). A counted report gets the reason `source_gone_observed` on its first answer, or `source_gone` on a second answer 24 hours or more after the first, which retires the record. Each other gone report gets `source_gone_ignored` and changes nothing. A request with no `feed_data`, a `2xx` status and `parse_error` reports a body that does not parse (ADR 0121). The node counts it as a refusal of ADR 0110 section 10, with the reason `source_not_a_feed`. A report for a URL that the node does not hold gets `source_not_a_feed_ignored` and changes nothing. A `retired_source_conflict` reason means the GUID is held for its last source URL (ADR 0079 section 2).",
                            json!({ "$ref": "#/components/schemas/IngestResponse" }),
                            json!({
                                "accepted": true,
                                "reason": null,
                                "events_emitted": ["uuid-1", "uuid-2", "uuid-3"],
                                "no_change": false,
                                "warnings": [],
                                "source_url": null
                            })
                        ),
                        "400": error_response("Invalid ingest data. A publisher feed with more than 1,000 remote items gets a [publisher] reason."),
                        "413": error_response("The request body exceeds the limit of its group: 2 MiB for music, 16 MiB for podcast."),
                    }),
                    None
                )
            }),
        );
        paths.insert(
            "/sync/register".into(),
            json!({
                "post": operation(
                    "Register push endpoint",
                    "Community nodes announce their push URL to the primary. The primary verifies same-origin ownership through `GET /node/info` and stores the peer for future fan-out.",
                    "Sync",
                    vec![],
                    Some(json_request_body(
                        "Community-node registration payload.",
                        json!({
                            "node_pubkey": "hex-ed25519-pubkey",
                            "node_url": "https://community-node.example.com/sync/push",
                            "signed_at": 1773849600,
                            "signature": "hex-ed25519-signature"
                        })
                    )),
                    json!({
                        "200": json_response("Peer registered.", json!({ "$ref": "#/components/schemas/RegisterResponse" }), json!({ "ok": true })),
                        "400": error_response("Invalid signed payload or timestamp."),
                        "403": error_response("Missing or invalid sync token."),
                        "422": error_response("Rejected node URL or ownership verification failed.")
                    }),
                    Some(sync_security())
                )
            }),
        );
        paths.insert(
            "/sync/reconcile".into(),
            json!({
                "post": operation(
                    "Reconcile diverged state",
                    "Set-diff catch-up for nodes rejoining after downtime.",
                    "Sync",
                    vec![],
                    Some(json_request_body(
                        "Reconcile request payload.",
                        json!({
                            "node_pubkey": "hex-ed25519-pubkey",
                            "have": [
                                { "event_id": "uuid-1", "seq": 10 },
                                { "event_id": "uuid-2", "seq": 11 }
                            ],
                            "since_seq": 0
                        })
                    )),
                    json!({
                        "200": json_response(
                            "Reconcile result.",
                            json!({ "type": "object" }),
                            json!({
                                "send_to_node": [event_example()],
                                "unknown_to_us": [{ "event_id": "uuid-x", "seq": 99 }],
                                "has_more": false,
                                "next_seq": 99
                            })
                        ),
                        "400": error_response("Request exceeds reconcile limits."),
                        "403": error_response("Missing or invalid sync token.")
                    }),
                    Some(sync_security())
                )
            }),
        );
        paths.insert(
            "/v1/feeds/{guid}/tracks/{track_guid}".into(),
            feed_track_path_item(mode),
        );
        paths.insert(
            "/v1/blocks".into(),
            json!({
                "post": operation(
                    "Create a block",
                    "Blocks a feed GUID or an exact feed URL from ingest (ADR 0053 section 1). A pair the table already holds changes nothing and answers `409` with the existing `block_id`.",
                    "Blocks",
                    vec![],
                    Some(json_request_body(
                        "Block creation payload.",
                        json!({
                            "kind": "guid",
                            "value": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
                            "reason": "reported as spam",
                            "allowed_group": "music"
                        })
                    )),
                    json!({
                        "201": json_response(
                            "Block created.",
                            json!({ "$ref": "#/components/schemas/FeedBlock" }),
                            json!({
                                "block_id": "uuid",
                                "kind": "guid",
                                "value": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
                                "reason": "reported as spam",
                                "blocked_at": 1710288000
                            })
                        ),
                        "400": error_response("Empty `value` or `reason` after trim."),
                        "403": error_response("Missing or invalid admin token."),
                        "409": json_response(
                            "The kind/value pair already has a block.",
                            json!({ "$ref": "#/components/schemas/BlockConflictBody" }),
                            json!({ "block_id": "uuid" })
                        )
                    }),
                    Some(admin_only_security())
                ),
                "get": operation(
                    "List blocks",
                    "Lists every feed-block row, in `blocked_at` order.",
                    "Blocks",
                    vec![],
                    None,
                    json!({
                        "200": json_response(
                            "Block rows.",
                            json!({ "$ref": "#/components/schemas/ListBlocksResponse" }),
                            json!({
                                "blocks": [{
                                    "block_id": "uuid",
                                    "kind": "guid",
                                    "value": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
                                    "reason": "reported as spam",
                                    "blocked_at": 1710288000
                                }]
                            })
                        ),
                        "403": error_response("Missing or invalid admin token.")
                    }),
                    Some(admin_only_security())
                )
            }),
        );
        paths.insert(
            "/v1/blocks/{block_id}".into(),
            json!({
                "delete": operation(
                    "Delete a block",
                    "Removes a `feed_blocks` row and signs a `FeedUnblocked` event (ADR 0053 section 1). A missing row signs nothing.",
                    "Blocks",
                    vec![path_param("block_id", "string", "Block ID (UUID).")],
                    None,
                    json!({
                        "204": no_content_response("Block removed."),
                        "403": error_response("Missing or invalid admin token."),
                        "404": error_response("Block not found.")
                    }),
                    Some(admin_only_security())
                )
            }),
        );
        paths.insert(
            "/v1/retired-source-holds/{guid}".into(),
            json!({
                "delete": operation(
                    "Release a retired source hold",
                    "Releases the active retired source hold of one feed GUID (ADR 0079 section 3). The release keeps the row and sets its release time. The GUID is compared in lower case. The release signs no event, because the table is local to the primary.",
                    "Feeds",
                    vec![path_param("guid", "string", "Feed GUID.")],
                    None,
                    json!({
                        "204": no_content_response("Hold released."),
                        "403": error_response("Missing or invalid admin token."),
                        "404": error_response("No active hold for this GUID.")
                    }),
                    Some(admin_only_security())
                )
            }),
        );
        paths.insert(
            "/v1/feeds/{guid}/copies/resolve".into(),
            json!({
                "post": operation(
                    "Resolve a feed copy",
                    "The operator keeps the source or relocates the record to the copy's URL (ADR 0058 section 4). `relocate` calls the same relocation as `PATCH /v1/feeds/{guid}`: it clears `last_build_date` and `declared_self_url`, and signs a `FeedUpserted` event before the `FeedCopyResolved` event.",
                    "Feeds",
                    vec![path_param("guid", "string", "Feed GUID.")],
                    Some(json_request_body(
                        "Resolution payload.",
                        json!({
                            "url": "https://mirror.example.com/feed.xml",
                            "decision": "keep_source",
                            "reason": "confirmed this is an impersonation; keeping the held record"
                        })
                    )),
                    json!({
                        "200": json_response(
                            "Resolution applied. `event_ids` has one entry for `keep_source`, and two — `FeedUpserted` then `FeedCopyResolved` — for `relocate`.",
                            json!({ "$ref": "#/components/schemas/ResolveCopyResponse" }),
                            json!({ "event_ids": ["uuid-1", "uuid-2"] })
                        ),
                        "400": error_response("Empty reason, or decision is not \"keep_source\" or \"relocate\"."),
                        "403": error_response("Missing or invalid admin token."),
                        "404": error_response("Feed not found, or it has no copy row at that url."),
                        "409": error_response("decision is \"relocate\" and another record already holds the copy's url as its source URL.")
                    }),
                    Some(admin_only_security())
                )
            }),
        );
    }

    // ADR 0126 item 62: each list declares every shared field and its row types.
    let list_filters = query::list_filter_capabilities();
    for (route, by_type) in &list_filters {
        let operation = &mut paths
            .get_mut(&format!("/v1/{route}"))
            .expect("declared list path")["get"];
        let parameters = operation["parameters"]
            .as_array_mut()
            .expect("list parameters");
        for mut parameter in search_filter_params() {
            let name = parameter["name"].as_str().expect("filter name");
            if *route == "tracks" && name != "not_explicit" {
                continue;
            }
            let types = by_type
                .iter()
                .filter(|(_, fields)| fields.contains(&name))
                .map(|(row_type, _)| *row_type)
                .collect::<Vec<_>>()
                .join(", ");
            let scope = if types.is_empty() {
                "no list row type"
            } else {
                &types
            };
            if name == "not_explicit" {
                let scope = match *route {
                    "feeds/recent" | "feeds/by-name" => "This list accepts it with each medium.",
                    "tracks" => "This list uses it with the artist parameter.",
                    _ => "This list applies it before pagination.",
                };
                parameter["description"] = json!(format!(
                    "Use true to remove explicit rows. Send this field at most one time. {scope} ADR 0135."
                ));
                parameters.push(parameter);
                continue;
            }
            parameter["description"] = json!(format!(
                "{} On this list, applies to {scope}. Unsupported fields give unsupported_filter. ADR 0126 items 54 and 55.",
                parameter["description"]
                    .as_str()
                    .expect("filter description")
            ));
            parameters.push(parameter);
        }
        operation["responses"]["400"] = json_response(
            if *route == "tracks" {
                "The value of `not_explicit` is not `true`, or the field occurs more than one time. Other validation errors, such as an invalid cursor, have only `error`. ADR 0135."
            } else {
                "A filter is unsupported or invalid. Other list validation errors, such as an invalid cursor, have only `error`. ADR 0126 item 55."
            },
            json!({ "anyOf": [
                { "$ref": "#/components/schemas/SearchFilterErrorBody" },
                { "$ref": "#/components/schemas/ErrorBody" }
            ] }),
            match *route {
                "tracks" => {
                    json!({"error": "not_explicit must be true", "code": "invalid_filter", "filter": "not_explicit"})
                }
                "recent-tracks" => {
                    json!({"error": "role is not supported for this list", "code": "unsupported_filter", "filter": "role"})
                }
                _ => {
                    json!({"error": "min_duration is not supported for this list", "code": "unsupported_filter", "filter": "min_duration"})
                }
            },
        );
    }
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Stophammer API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Generated OpenAPI document for the custom Stophammer API explorer."
        },
        "tags": [
            { "name": "Core", "description": "Health and node identity endpoints." },
            { "name": "Ingest", "description": "Crawler ingestion endpoint." },
            { "name": "Sync", "description": "Primary/community replication protocol." },
            { "name": "Feeds", "description": "Feed query and mutation endpoints." },
            { "name": "Tracks", "description": "Track query and mutation endpoints." },
            { "name": "Search", "description": "Full-text search endpoints." },
            { "name": "Node", "description": "Node capability and public metadata endpoints." },
            { "name": "Publishers", "description": "Publisher facet search and detail endpoints." },
            { "name": "Blocks", "description": "Feed and URL block administration (ADR 0053 section 1)." },
            { "name": "Live Items", "description": "Live-event rows across every public feed (ADR 0064 section 6)." }
        ],
        "components": {
            "securitySchemes": {
                "AdminToken": {
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-Admin-Token"
                },
                "SyncToken": {
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-Sync-Token"
                }
            },
            "schemas": Value::Object(schemas_object())
        },
        "paths": Value::Object(paths)
    })
}

// ── `components.schemas` (ADR 0044) ─────────────────────────────────────────
//
// Each `ToSchema` type below is a JSON response type from `query`, `api`,
// `ingest` or `sync`. No response in this document references a schema by
// `$ref` yet; that comes in a later task. This section only publishes the
// schemas so a client can compare its own field expectations against them.

/// Builds `components.schemas` from every documented response type's
/// `utoipa::ToSchema` derive.
fn schemas_object() -> serde_json::Map<String, Value> {
    let mut schemas = Vec::new();
    schemas.extend(query::response_schemas());
    schemas.extend(api::response_schemas());
    schemas.extend(ingest::response_schemas());
    schemas.extend(sync::response_schemas());

    let mut map = serde_json::Map::new();
    for (name, schema) in schemas {
        let value = serde_json::to_value(schema).expect("utoipa schema serializes");
        map.insert(name, value);
    }
    // ADR 0106 removes the decision route; ADR 0044 keeps its published v1 schema.
    map.insert(
        "GuidChangeDecisionResponse".into(),
        json!({
            "type": "object",
            "properties": { "event_id": { "type": "string" } },
            "required": ["event_id"]
        }),
    );
    map
}

fn feed_path_item(mode: DocMode) -> Value {
    let mut item = serde_json::Map::new();
    item.insert(
        "get".into(),
        operation(
            "Get feed by GUID",
            "Returns a single feed by its `feed_guid`.",
            "Feeds",
            vec![
                path_param("guid", "string", "Feed GUID."),
                query_param("cursor", "string", None, false, "Opaque pagination cursor for included nested collections."),
                limit_query_param("Maximum nested rows to return.", query::LIST_LIMIT_MAX),
                include_query_param(query::FEED_INCLUDES),
                query_param("medium", "string", None, false, "Optional medium override used by shared query parsing.")
            ],
            None,
            json!({
                "200": json_response(
                    "Feed detail response.",
                    envelope_schema(json!({ "$ref": "#/components/schemas/FeedResponse" })),
                    query_envelope_example(json!({
                        "feed_guid": "feed-guid",
                        "feed_url": "https://example.com/feed.xml",
                        "title": "My Music Feed",
                        "release_artist": "Artist Name",
                        "release_artist_source": "itunes_author",
                        "publisher_feed_title": "Publisher Feed Title",
                        "copy_count": 0,
                        "pending_guid_change": null
                    }))
                ),
                "404": json_response(
                    "Feed not found. Carries `superseded_by`, the GUID that replaced this one, when a GUID change changed it in place (ADR 0106 §3).",
                    json!({ "$ref": "#/components/schemas/FeedSupersededBody" }),
                    json!({ "error": "feed not found", "superseded_by": "new-feed-guid" })
                )
            }),
            None,
        ),
    );

    if matches!(mode, DocMode::Primary) {
        item.insert(
            "patch".into(),
            operation(
                "Patch feed",
                "Updates a feed's mutable fields. Currently supports `feed_url` only, which relocates the record (ADR 0058 section 5). A relocation needs `reason`, and clears `last_build_date` and `declared_self_url`.",
                "Feeds",
                vec![path_param("guid", "string", "Feed GUID.")],
                Some(json_request_body(
                    "JSON Merge Patch payload. `reason` is required when `feed_url` is present.",
                    json!({
                        "feed_url": "https://new-feed-url.example.com/feed.xml",
                        "reason": "confirmed move to the new host"
                    }),
                )),
                json!({
                    "204": no_content_response("Feed updated."),
                    "400": error_response("feed_url is present with no reason, or an empty reason."),
                    "403": error_response("Missing or invalid admin token."),
                    "404": error_response("Feed not found."),
                    "409": error_response("Another record already holds feed_url as its source URL.")
                }),
                Some(admin_only_security()),
            ),
        );
        item.insert(
            "delete".into(),
            operation(
                "Retire feed",
                "Retires a feed and cascade-deletes its dependent data. In the same transaction, this also blocks the feed GUID and the stored feed URL (ADR 0053 section 1), unless `block=false` asks for no block.",
                "Feeds",
                vec![
                    path_param("guid", "string", "Feed GUID."),
                    query_param("block", "boolean", None, false, "Defaults to `true`. When `false`, retires with no block. Only the admin token may send `block=false`."),
                    query_param("block_except_group", "string", None, false, "Optional group allowed by the retirement block: music or podcast. Needs block=true.")
                ],
                None,
                json!({
                    "204": no_content_response("Feed retired."),
                    "403": error_response("Missing or invalid admin token."),
                    "400": error_response("Unknown block_except_group, or block_except_group needs block=true."),
                    "404": error_response("Feed not found.")
                }),
                Some(admin_only_security()),
            ),
        );
    }

    Value::Object(item)
}

fn track_path_item(mode: DocMode) -> Value {
    let mut item = serde_json::Map::new();
    item.insert(
        "get".into(),
        operation(
            "Get track by GUID",
            "Compatibility lookup by raw `track_guid`. Returns `409 Conflict` if multiple feeds publish the same track GUID; callers should retry the canonical feed-scoped route.",
            "Tracks",
            vec![
                path_param("guid", "string", "Track GUID."),
                include_query_param(query::TRACK_INCLUDES),
                limit_query_param("Maximum nested rows to return.", query::LIST_LIMIT_MAX),
                query_param("cursor", "string", None, false, "Opaque pagination cursor for included nested collections.")
            ],
            None,
            json!({
                "200": json_response(
                    "Track detail response.",
                    envelope_schema(json!({ "$ref": "#/components/schemas/TrackResponse" })),
                    query_envelope_example(json!({
                        "track_guid": "track-guid",
                        "feed_guid": "feed-guid",
                        "title": "Track Title",
                        "publisher_text": "Wavlake",
                        "track_artist": "Artist Name"
                    }))
                ),
                "404": error_response("Track not found."),
                "409": json_response(
                    "Track GUID is ambiguous across feeds.",
                    json!({ "$ref": "#/components/schemas/AmbiguousTrackGuidBody" }),
                    json!({
                        "error": "track_guid track-guid is ambiguous; retry with the canonical feed-scoped route",
                        "code": "ambiguous_track_guid",
                        "track_guid": "track-guid",
                        "candidates": [{
                            "feed_guid": "feed-guid",
                            "href": "/v1/feeds/feed-guid/tracks/track-guid"
                        }]
                    })
                )
            }),
            None,
        ),
    );

    if matches!(mode, DocMode::Primary) {
        item.insert(
            "patch".into(),
            operation(
                "Patch track",
                "Compatibility mutation by raw `track_guid`. Returns `409 Conflict` if the GUID is ambiguous across feeds; callers should retry the canonical feed-scoped route.",
                "Tracks",
                vec![path_param("guid", "string", "Track GUID.")],
                Some(json_request_body(
                    "JSON Merge Patch payload.",
                    json!({ "enclosure_url": "https://new-cdn.example.com/track.mp3" }),
                )),
                json!({
                    "204": no_content_response("Track updated."),
                    "403": error_response("Missing or invalid admin token."),
                    "404": error_response("Track not found."),
                    "409": json_response(
                        "Track GUID is ambiguous across feeds.",
                        json!({ "$ref": "#/components/schemas/AmbiguousTrackGuidBody" }),
                        json!({
                            "error": "track_guid track-guid is ambiguous; retry with the canonical feed-scoped route",
                            "code": "ambiguous_track_guid",
                            "track_guid": "track-guid",
                            "candidates": [{
                                "feed_guid": "feed-guid",
                                "href": "/v1/feeds/feed-guid/tracks/track-guid"
                            }]
                        })
                    )
                }),
                Some(admin_only_security()),
            ),
        );
    }

    Value::Object(item)
}

fn feed_track_path_item(mode: DocMode) -> Value {
    let mut item = serde_json::Map::new();
    item.insert(
        "get".into(),
        operation(
            "Get track by feed and GUID",
            "Canonical track lookup by parent `feed_guid` plus raw source `track_guid`.",
            "Tracks",
            vec![
                path_param("guid", "string", "Parent feed GUID."),
                path_param("track_guid", "string", "Track GUID."),
                include_query_param(query::TRACK_INCLUDES),
                limit_query_param("Maximum nested rows to return.", query::LIST_LIMIT_MAX),
                query_param(
                    "cursor",
                    "string",
                    None,
                    false,
                    "Opaque pagination cursor for included nested collections.",
                ),
            ],
            None,
            json!({
                "200": json_response(
                    "Track detail response.",
                    envelope_schema(json!({ "$ref": "#/components/schemas/TrackResponse" })),
                    query_envelope_example(json!({
                        "track_guid": "track-guid",
                        "feed_guid": "feed-guid",
                        "title": "Track Title",
                        "publisher_text": "Wavlake",
                        "track_artist": "Artist Name"
                    }))
                ),
                "404": error_response("Track not found in the specified feed.")
            }),
            None,
        ),
    );

    if matches!(mode, DocMode::Primary) {
        item.insert(
            "patch".into(),
            operation(
                "Patch track by feed and GUID",
                "Canonical mutation route for a track scoped by parent `feed_guid` and raw source `track_guid`. Currently supports `enclosure_url` only.",
                "Tracks",
                vec![
                    path_param("guid", "string", "Parent feed GUID."),
                    path_param("track_guid", "string", "Track GUID.")
                ],
                Some(json_request_body(
                    "JSON Merge Patch payload.",
                    json!({ "enclosure_url": "https://new-cdn.example.com/track.mp3" }),
                )),
                json!({
                    "204": no_content_response("Track updated."),
                    "403": error_response("Missing or invalid admin token."),
                    "404": error_response("Track not found in the specified feed.")
                }),
                Some(admin_only_security()),
            ),
        );
        item.insert(
            "delete".into(),
            operation(
                "Remove track from feed",
                "Deletes a single track from its parent feed.",
                "Tracks",
                vec![
                    path_param("guid", "string", "Parent feed GUID."),
                    path_param("track_guid", "string", "Track GUID."),
                ],
                None,
                json!({
                    "204": no_content_response("Track removed."),
                    "403": error_response("Missing or invalid admin token."),
                    "404": error_response("Track not found or does not belong to the feed.")
                }),
                Some(admin_only_security()),
            ),
        );
    }

    Value::Object(item)
}

fn operation(
    summary: &str,
    description: &str,
    tag: &str,
    parameters: Vec<Value>,
    request_body: Option<Value>,
    responses: Value,
    security: Option<Value>,
) -> Value {
    let mut operation = serde_json::Map::new();
    operation.insert("tags".into(), json!([tag]));
    operation.insert("summary".into(), json!(summary));
    operation.insert("description".into(), json!(description));
    operation.insert("responses".into(), responses);
    if !parameters.is_empty() {
        operation.insert("parameters".into(), Value::Array(parameters));
    }
    if let Some(request_body) = request_body {
        operation.insert("requestBody".into(), request_body);
    }
    if let Some(security) = security {
        operation.insert("security".into(), security);
    }
    Value::Object(operation)
}

fn path_param(name: &str, schema_type: &str, description: &str) -> Value {
    json!({
        "name": name,
        "in": "path",
        "required": true,
        "description": description,
        "schema": { "type": schema_type }
    })
}

fn query_param(
    name: &str,
    schema_type: &str,
    format: Option<&str>,
    required: bool,
    description: &str,
) -> Value {
    let mut schema = serde_json::Map::new();
    schema.insert("type".into(), json!(schema_type));
    if let Some(format) = format {
        schema.insert("format".into(), json!(format));
    }
    json!({
        "name": name,
        "in": "query",
        "required": required,
        "description": description,
        "schema": Value::Object(schema)
    })
}

/// One query parameter for each name of `query::SEARCH_FILTERS`.
///
/// ADR 0080 §7: the description of each parameter names the types that apply
/// it and says whether it can repeat. The table is the one that the handler
/// reads.
fn search_filter_params() -> Vec<Value> {
    query::SEARCH_FILTERS
        .iter()
        .map(|filter| {
            let types = filter
                .types
                .iter()
                .map(|t| format!("`{t}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let repeat = if filter.repeats() {
                "It can repeat, and each value is one exclusion."
            } else {
                "It cannot repeat."
            };
            if filter.name == "not_explicit" {
                let mut parameter = query_param(
                    filter.name,
                    "string",
                    None,
                    false,
                    &format!("Use true to remove explicit rows. Applies to {types}. Send this field at most one time. This field does not count toward the limit of 10 exclusions. Use a search word or another qualifying filter with it. ADR 0135."),
                );
                parameter["schema"]["enum"] = json!(["true"]);
                parameter["example"] = json!("true");
                return parameter;
            }
            let kind = match filter.name {
                "npub" => "Exact stored `nostr_npub` value of a person feed. ADR 0130 section 5.".to_owned(),
                "website" => "Stored website of a person feed. The match ignores `http` or `https` and one trailing `/`. ADR 0130 section 5.".to_owned(),
                "role" | "not_role" => "One role token, normalized as ADR 0049 section 6. The role set of a publisher feed is its `stated_rels`, plus `curator` for a confirmed playlist link whose two sides agree on `curator`. A feed with no role set does not match `role`, and `not_role` keeps it. ADR 0124.".to_owned(),
                "agreed_role_other_than" => "One role token, normalized as ADR 0049 section 6. Keeps a publisher feed whose `agreed_roles` holds a minimum of one token that is not this value. `artist` keeps a feed with `agreed_roles` `[\"label\"]` or `[\"artist\", \"label\"]`, and removes a feed with `[\"artist\"]` or `[]`. ADR 0133.".to_owned(),
                "kind" => "List of `album`, `ep`, `single` and `unknown`, with commas. The kinds are an OR. `unknown` also matches a feed with no kind. The ingest sets `unknown` for each feed now.".to_owned(),
                "tracks" | "min_tracks" | "max_tracks" => "Integer from 0. Compared with the track count of the feed. Each limit is included.".to_owned(),
                "not_tracks" => "Integer from 0. Removes each row whose feed has this track count. The node stores an unknown count as 0, so `not_tracks=1` keeps a feed with no known count.".to_owned(),
                "after" | "before" => "Day in the form `YYYY-MM-DD`, in UTC. Compared with the newest item date of a feed, or the date of a track. `after` matches from 00:00:00 of the day. `before` matches to 23:59:59 of the day. A row with no date does not match.".to_owned(),
                "min_duration" | "max_duration" => "Integer number of seconds from 0. Compared with the duration of a track. Each limit is included. A track with no duration does not match.".to_owned(),
                "host" | "not_host" => "Host name or address, with no scheme, path, port or user. Matches the host of the feed URL and its subdomains. The case and a trailing dot do not matter. A feed with no host does not match `host`, and `not_host` keeps it.".to_owned(),
                "title" | "not_title" => "Text filter of ADR 0080. Words and phrases, as in `q`. On a track it reads the title of the track or the title of its feed. Each word and each phrase can match either title, but a phrase in double quotes must match in one title (ADR 0085 section 4).".to_owned(),
                _ => "Text filter of ADR 0080. Words and phrases, as in `q`.".to_owned(),
            };
            query_param(
                filter.name,
                "string",
                None,
                false,
                &format!("{kind} ADR 0080 section 2. Applies to the types {types}. {repeat}"),
            )
        })
        .collect()
}

/// The `search_filters` example of `GET /v1/node/capabilities`: the filter
/// names of each type, from `query::SEARCH_FILTERS`.
fn search_filters_example() -> Value {
    let by_type: serde_json::Map<String, Value> = ["feed", "track", "publisher", "person"]
        .into_iter()
        .map(|entity_type| {
            let names: Vec<&str> = query::SEARCH_FILTERS
                .iter()
                .filter(|f| f.applies_to(entity_type))
                .map(|f| f.name)
                .collect();
            (entity_type.to_owned(), json!(names))
        })
        .collect();
    Value::Object(by_type)
}

/// An `include` query parameter that declares the names in `names`.
///
/// ADR 0071 §1c: the document declares each include name that a route acts
/// on. `names` is the constant that the route reads, so the description and
/// `x-include-names` cannot drift from the code. The route ignores an unknown
/// name.
fn include_query_param(names: &[&str]) -> Value {
    let listed = names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut param = query_param(
        "include",
        "string",
        None,
        false,
        &format!("Comma-separated include list. Supports {listed}. An unknown name is ignored."),
    );
    param["x-include-names"] = json!(names);
    param
}

/// A `limit` query parameter with `minimum: 1` and the given `maximum`.
///
/// musicindex request 4: the contract states the maximum of each `limit`.
/// `maximum` is `query::LIST_LIMIT_MAX` or `query::SEARCH_LIMIT_MAX`, the
/// same constant the code reads.
fn limit_query_param(description: &str, maximum: i64) -> Value {
    json!({
        "name": "limit",
        "in": "query",
        "required": false,
        "description": description,
        "schema": {
            "type": "integer",
            "format": "int64",
            "minimum": 1,
            "maximum": maximum
        }
    })
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "OpenAPI helper calls mostly pass temporary JSON values built inline"
)]
fn json_request_body(description: &str, example: Value) -> Value {
    json!({
        "required": true,
        "description": description,
        "content": {
            "application/json": {
                "schema": { "type": "object" },
                "example": &example
            }
        }
    })
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "OpenAPI helper calls mostly pass temporary JSON values built inline"
)]
fn json_response(description: &str, schema: Value, example: Value) -> Value {
    json!({
        "description": description,
        "content": {
            "application/json": {
                "schema": schema,
                "example": &example
            }
        }
    })
}

fn text_response(description: &str, example: &str) -> Value {
    json!({
        "description": description,
        "content": {
            "text/plain": {
                "schema": { "type": "string" },
                "example": example
            }
        }
    })
}

fn no_content_response(description: &str) -> Value {
    json!({
        "description": description
    })
}

fn error_response(description: &str) -> Value {
    json!({
        "description": description,
        "content": {
            "application/json": {
                "schema": { "$ref": "#/components/schemas/ErrorBody" },
                "example": { "error": description }
            }
        }
    })
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the callers build the data schema inline with json!, as json_response does"
)]
/// Creates an envelope schema for a `QueryResponse<T>` with the given data schema.
/// The envelope has three properties: `data` (the provided schema),
/// `pagination` (reference to `Pagination` schema), and `meta` (reference to `ResponseMeta` schema).
/// The three properties are required, because each field of `QueryResponse`
/// is always serialized (musicindex ADR 0125 R-API-3).
fn envelope_schema(data_schema: Value) -> Value {
    json!({
        "type": "object",
        "required": ["data", "pagination", "meta"],
        "properties": {
            "data": data_schema,
            "pagination": { "$ref": "#/components/schemas/Pagination" },
            "meta": { "$ref": "#/components/schemas/ResponseMeta" }
        }
    })
}

fn sync_security() -> Value {
    json!([{ "SyncToken": [] }])
}

fn admin_only_security() -> Value {
    json!([{ "AdminToken": [] }])
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "OpenAPI helper calls mostly pass temporary JSON values built inline"
)]
fn query_envelope_example(data: Value) -> Value {
    json!({
        "data": &data,
        "pagination": {
            "cursor": null,
            "has_more": false
        },
        "meta": {
            "api_version": "v1",
            "node_pubkey": "hex-pubkey"
        }
    })
}

fn event_example() -> Value {
    json!({
        "event_id": "uuid",
        "event_type": "feed_upserted",
        "payload": {
            "type": "feed_upserted",
            "data": {
                "feed": {
                    "feed_guid": "feed-guid",
                    "feed_url": "https://example.com/feed.xml",
                    "title": "My Music Feed"
                }
            }
        },
        "subject_guid": "feed-guid",
        "signed_by": "hex-pubkey",
        "signature": "hex-ed25519-signature",
        "seq": 42,
        "created_at": 1710288000,
        "warnings": [],
        "payload_json": "{\"feed\":{\"feed_guid\":\"feed-guid\"}}"
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "The ingest example mirrors the documented request shape and is clearer inline"
)]
fn ingest_request_example() -> Value {
    json!({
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
            "remote_items": [{
                "position": 0,
                "medium": "publisher",
                "remote_feed_guid": "artist-feed-guid",
                "remote_feed_url": "https://example.com/artist.xml",
                "rel": null
            }],
            "persons": [{
                "position": 0,
                "name": "Artist Name",
                "role": "vocals",
                "group_name": null,
                "href": "https://example.com/artist",
                "img": null,
                "npub": "npub1..."
            }],
            "entity_ids": [{
                "position": 0,
                "scheme": "nostr_npub",
                "value": "npub1..."
            }],
            "links": [{
                "position": 0,
                "link_type": "website",
                "url": "https://example.com/artist",
                "extraction_path": "feed.link"
            }],
            "feed_payment_routes": [{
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
            "tracks": [{
                "track_guid": "b2c3d4e5-f6a7-8901-bcde-f12345678901",
                "title": "Track Title",
                "pub_date": 1710288000,
                "duration_secs": 240,
                "enclosure_url": "https://example.com/track.mp3",
                "enclosure_type": "audio/mpeg",
                "enclosure_bytes": 3840000,
                "alternate_enclosures": [{
                    "position": 1,
                    "url": "https://example.com/track.flac",
                    "mime_type": "audio/flac",
                    "bytes": 12000000,
                    "rel": "alternate",
                    "title": "Lossless",
                    "is_default": false,
                    "bitrate": 1000000,
                    "height": null,
                    "lang": "en",
                    "codecs": null,
                    "sources": [{"uri": "https://example.com/track.flac", "content_type": "audio/flac"}],
                    "extraction_path": "track.podcast:alternateEnclosure[0]"
                }],
                "track_number": 1,
                "season": 1,
                "explicit": false,
                "description": "A great track",
                "author_name": "Track Artist",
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
                }],
                "transcripts": []
            }],
            "live_items": [{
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
                "value_time_splits": [],
                "transcripts": []
            }]
        }
    })
}
