// ADR 0126 items 14 and 30: `cover_image_urls` on a `publisher` row and on a
// `name` row.
//
// A `publisher` row with `include=link_facts` gives the image URLs of at most
// 4 linked releases: confirmed albums, then confirmed playlists, then one-way
// albums, each in the sequence of the rows. A `name` row of
// `GET /v1/artist-names` gives, with no include, the image URLs of its
// releases, newest `newest_item_at` first, a release with no date last. A
// value that is not a web URL is skipped, and no value is removed as a
// duplicate.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "adr0126-cover-image-urls-crawl-token";

fn state(db: Arc<Mutex<rusqlite::Connection>>) -> Arc<stophammer::api::AppState> {
    let signer = Arc::new(common::temp_signer("test-adr0126-cover-image-urls-signer"));
    let pubkey = signer.pubkey_hex().to_string();
    let spec = stophammer::verify::ChainSpec { names: vec![] };
    let chain = stophammer::verify::build_chain(&spec, TOKEN.to_string());
    Arc::new(stophammer::api::AppState {
        db: stophammer::db_pool::DbPool::from_writer_only(db),
        chain: Arc::new(chain),
        signer,
        node_pubkey_hex: pubkey,
        admin_token: "test-adr0126-cover-image-urls-admin-token".into(),
        sync_token: None,
        push_client: reqwest::Client::new(),
        push_subscribers: Arc::new(RwLock::new(HashMap::new())),
        push_queue: Arc::new(stophammer::api::PushQueue::default()),
        sse_registry: Arc::new(stophammer::api::SseRegistry::new()),
        skip_ssrf_validation: true,
        groups: common::test_groups_with_publisher_chain(),
        list_copies: stophammer::query::ListCopies::default(),
    })
}

async fn send(
    st: &Arc<stophammer::api::AppState>,
    method: &str,
    uri: &str,
    body: Option<&Value>,
) -> Value {
    if method == "POST"
        && uri == "/ingest/feed"
        && let Some(payload) = body
    {
        common::name_publisher_from_payload(
            &stophammer::api::build_router(Arc::clone(st)),
            payload,
        )
        .await;
    }
    let mut req = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(value) => {
            req = req.header("Content-Type", "application/json");
            Body::from(serde_json::to_vec(value).expect("serialize"))
        }
        None => Body::empty(),
    };
    let resp = stophammer::api::build_router(Arc::clone(st))
        .oneshot(req.body(body).expect("build request"))
        .await
        .expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert!(
        status.is_success(),
        "{method} {uri} failed with {status}: {json}"
    );
    json
}

fn img(name: &str) -> String {
    format!("https://img.example.com/{name}.jpg")
}

/// Ingests a feed with an optional image and artist, and one track when a
/// date is given.
async fn ingest(
    st: &Arc<stophammer::api::AppState>,
    guid: &str,
    medium: &str,
    artist: &str,
    image: Option<&str>,
    pub_date: Option<i64>,
    items: Value,
) {
    let url = format!("https://example.com/{guid}.xml");
    let tracks = match pub_date {
        Some(date) => json!([{
            "track_guid": format!("{guid}-track-01"),
            "title": format!("Track of {guid}"),
            "pub_date": date,
            "explicit": false,
            "payment_routes": [],
            "value_time_splits": []
        }]),
        None => json!([]),
    };
    let mut feed_data = json!({
        "feed_guid": guid,
        "title": format!("Title {guid}"),
        "raw_medium": medium,
        "explicit": false,
        "author_name": artist,
        "remote_items": items,
        "tracks": tracks
    });
    if let Some(image) = image {
        feed_data["image_url"] = json!(image);
    }
    let payload = json!({
        "canonical_url": url,
        "source_url": url,
        "crawl_token": TOKEN,
        "http_status": 200,
        "content_hash": format!("hash-{guid}"),
        "feed_data": feed_data
    });
    send(st, "POST", "/ingest/feed", Some(&payload)).await;
}

/// An item of a feed that names `publisher` inside `<podcast:publisher>`.
fn names(publisher: &str) -> Value {
    json!({
        "position": 0,
        "medium": "publisher",
        "remote_feed_guid": publisher,
        "remote_feed_url": format!("https://example.com/{publisher}.xml"),
        "publisher_reference": true,
    })
}

/// An item of a publisher feed that lists `guid`.
fn lists(position: i64, medium: &str, guid: &str) -> Value {
    json!({
        "position": position,
        "medium": medium,
        "remote_feed_guid": guid,
        "remote_feed_url": format!("https://example.com/{guid}.xml"),
    })
}

async fn data_row(st: &Arc<stophammer::api::AppState>, uri: &str, key: &str, guid: &str) -> Value {
    let body = send(st, "GET", uri, None).await;
    body["data"]
        .as_array()
        .expect("data is an array")
        .iter()
        .find(|row| row[key] == guid)
        .unwrap_or_else(|| panic!("no row for {guid} in {body} ({uri})"))
        .clone()
}

/// The four routes of a `publisher` row, each with `include=link_facts`.
async fn publisher_rows(st: &Arc<stophammer::api::AppState>, guid: &str, word: &str) -> Vec<Value> {
    vec![
        data_row(
            st,
            &format!("/v1/search?type=publisher&q={word}&include=link_facts"),
            "entity_id",
            guid,
        )
        .await,
        data_row(
            st,
            "/v1/feeds/by-name?medium=publisher&include=link_facts&limit=200",
            "feed_guid",
            guid,
        )
        .await,
        data_row(
            st,
            "/v1/feeds/recent?medium=publisher&include=link_facts&limit=200",
            "feed_guid",
            guid,
        )
        .await,
        data_row(
            st,
            "/v1/artist-names?include=link_facts&limit=200",
            "key",
            guid,
        )
        .await,
    ]
}

/// `pub-cover` lists, in this sequence: the one-way album `album-claim`, the
/// confirmed playlist `playlist-cover`, and the confirmed album
/// `album-confirmed`. The two confirmed feeds name `pub-cover`.
async fn stored_three_kinds() -> Arc<stophammer::api::AppState> {
    let st = state(common::test_db_arc());
    let claim = img("claim");
    ingest(
        &st,
        "album-claim",
        "music",
        "Claim Artist",
        Some(&claim),
        None,
        json!([]),
    )
    .await;
    ingest(
        &st,
        "playlist-cover",
        "musicL",
        "Curator",
        Some(&img("playlist")),
        None,
        json!([names("pub-cover")]),
    )
    .await;
    ingest(
        &st,
        "album-confirmed",
        "music",
        "Confirmed Artist",
        Some(&img("confirmed")),
        None,
        json!([names("pub-cover")]),
    )
    .await;
    ingest(
        &st,
        "pub-cover",
        "publisher",
        "Cover Label",
        None,
        None,
        json!([
            lists(0, "music", "album-claim"),
            lists(1, "musicL", "playlist-cover"),
            lists(2, "music", "album-confirmed"),
        ]),
    )
    .await;
    st
}

#[tokio::test]
async fn a_publisher_row_gives_confirmed_then_playlist_then_one_way_covers() {
    let st = stored_three_kinds().await;
    for row in publisher_rows(&st, "pub-cover", "Cover").await {
        assert_eq!(
            row["cover_image_urls"],
            json!([img("confirmed"), img("playlist"), img("claim")]),
            "ADR 0126 item 14: confirmed albums, confirmed playlists, then one-way albums: {row}"
        );
    }
}

#[tokio::test]
async fn a_publisher_row_gives_at_most_four_covers_with_no_dedup() {
    let st = state(common::test_db_arc());
    let mut listed = Vec::new();
    for n in 0..5 {
        let guid = format!("album-many-{n}");
        // Albums 0 and 1 share one image: no value is removed.
        let image = if n == 1 {
            img("many-0")
        } else {
            img(&format!("many-{n}"))
        };
        ingest(
            &st,
            &guid,
            "music",
            "Many Artist",
            Some(&image),
            None,
            json!([names("pub-many")]),
        )
        .await;
        listed.push(lists(n, "music", &guid));
    }
    ingest(
        &st,
        "pub-many",
        "publisher",
        "Many Label",
        None,
        None,
        Value::Array(listed),
    )
    .await;
    for row in publisher_rows(&st, "pub-many", "Many").await {
        assert_eq!(
            row["cover_image_urls"],
            json!([img("many-0"), img("many-0"), img("many-2"), img("many-3")]),
            "ADR 0126 item 14: 4 entries at most, in sequence, with a duplicate kept: {row}"
        );
    }
}

#[tokio::test]
async fn a_release_with_no_web_image_gives_no_entry() {
    let st = state(common::test_db_arc());
    ingest(
        &st,
        "album-bare",
        "music",
        "Bare Artist",
        None,
        None,
        json!([names("pub-bare")]),
    )
    .await;
    ingest(
        &st,
        "album-ftp",
        "music",
        "Ftp Artist",
        Some("ftp://example.com/cover.jpg"),
        None,
        json!([names("pub-bare")]),
    )
    .await;
    ingest(
        &st,
        "pub-bare",
        "publisher",
        "Bare Label",
        None,
        None,
        json!([
            lists(0, "music", "album-bare"),
            lists(1, "music", "album-ftp")
        ]),
    )
    .await;
    for row in publisher_rows(&st, "pub-bare", "Bare").await {
        assert_eq!(
            row["two_way_link_count"], 2,
            "both links are confirmed: {row}"
        );
        assert_eq!(
            row["cover_image_urls"],
            json!([]),
            "ADR 0126 item 14: no image and a non-web image give no entry, and the list is empty: {row}"
        );
    }
}

#[tokio::test]
async fn a_publisher_row_without_the_include_gives_no_cover_key() {
    let st = stored_three_kinds().await;
    let rows = [
        data_row(
            &st,
            "/v1/search?type=publisher&q=Cover",
            "entity_id",
            "pub-cover",
        )
        .await,
        data_row(
            &st,
            "/v1/feeds/by-name?medium=publisher&limit=200",
            "feed_guid",
            "pub-cover",
        )
        .await,
        data_row(
            &st,
            "/v1/feeds/recent?medium=publisher&limit=200",
            "feed_guid",
            "pub-cover",
        )
        .await,
        data_row(&st, "/v1/artist-names?limit=200", "key", "pub-cover").await,
    ];
    for row in rows {
        assert!(
            row.get("cover_image_urls").is_none(),
            "ADR 0126 item 16: without `include=link_facts`, a publisher row gives no key: {row}"
        );
    }
    let album = data_row(
        &st,
        "/v1/feeds/recent?medium=music&include=link_facts&limit=200",
        "feed_guid",
        "album-confirmed",
    )
    .await;
    assert!(
        album.get("cover_image_urls").is_none(),
        "a row of another medium gives no key: {album}"
    );
}

#[tokio::test]
async fn a_name_row_gives_release_covers_newest_first_with_no_include() {
    let st = state(common::test_db_arc());
    // Five releases of one name. The image names the date.
    for date in [300_i64, 100, 500, 200, 400] {
        let guid = format!("album-lumen-{date}");
        let image = img(&date.to_string());
        ingest(
            &st,
            &guid,
            "music",
            "Lumen Band",
            Some(&image),
            Some(date),
            json!([]),
        )
        .await;
    }
    let row = data_row(&st, "/v1/artist-names?limit=200", "key", "lumen band").await;
    assert_eq!(row["kind"], "name", "{row}");
    assert_eq!(row["release_count"], 5, "{row}");
    assert_eq!(
        row["cover_image_urls"],
        json!([img("500"), img("400"), img("300"), img("200")]),
        "ADR 0126 item 30: newest first, at most 4: {row}"
    );
}

#[tokio::test]
async fn a_name_row_puts_a_release_with_no_date_last_and_skips_a_bad_image() {
    let st = state(common::test_db_arc());
    let releases = [
        ("album-dusk-a", "dated-old", Some(100)),
        ("album-dusk-b", "undated", None),
        ("album-dusk-c", "dated-new", Some(900)),
        ("album-dusk-f", "dated-old", Some(100)),
    ];
    for (guid, name, date) in releases {
        let image = img(name);
        ingest(
            &st,
            guid,
            "music",
            "Dusk Duo",
            Some(&image),
            date,
            json!([]),
        )
        .await;
    }
    ingest(
        &st,
        "album-dusk-d",
        "music",
        "Dusk Duo",
        Some("ftp://example.com/x.jpg"),
        Some(950),
        json!([]),
    )
    .await;
    let row = data_row(&st, "/v1/artist-names?limit=200", "key", "dusk duo").await;
    assert_eq!(
        row["cover_image_urls"],
        json!([
            img("dated-new"),
            img("dated-old"),
            img("dated-old"),
            img("undated")
        ]),
        "ADR 0126 item 30: a release with no date is last, a non-web image is skipped, a duplicate stays: {row}"
    );
}

#[tokio::test]
async fn a_filtered_name_row_gives_only_the_covers_of_its_kept_releases() {
    let st = state(common::test_db_arc());
    for date in [300_i64, 100, 500, 200, 400] {
        let guid = format!("album-lumen-{date}");
        let image = img(&date.to_string());
        ingest(
            &st,
            &guid,
            "music",
            "Lumen Band",
            Some(&image),
            Some(date),
            json!([]),
        )
        .await;
    }
    let row = data_row(
        &st,
        "/v1/artist-names?limit=200&not_title=500&not_title=300",
        "key",
        "lumen band",
    )
    .await;
    assert_eq!(row["release_count"], 3, "{row}");
    assert_eq!(
        row["cover_image_urls"],
        json!([img("400"), img("200"), img("100")]),
        "ADR 0126 item 59: a filtered name row gives only the covers of its kept releases: {row}"
    );
}
