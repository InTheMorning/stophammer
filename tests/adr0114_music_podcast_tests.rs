mod common;

use std::collections::HashSet;

use serde_json::{Value, json};
use stophammer::ingest::{IngestFeedData, IngestValueTimeSplit};
use stophammer::model::ValueTimeSplitForm;
use stophammer::music_podcast::{self, AdmissionResult, RefusalReason};

fn feed(song_counts: &[usize]) -> IngestFeedData {
    serde_json::from_value(feed_value(song_counts)).expect("feed data")
}

fn feed_value(song_counts: &[usize]) -> Value {
    let tracks: Vec<Value> = song_counts
        .iter()
        .enumerate()
        .map(|(episode, count)| {
            let splits: Vec<Value> = (0..*count)
                .map(|song| {
                    json!({
                        "start_time_secs": 0.0,
                        "remote_feed_guid": format!("remote-feed-{song}"),
                        "remote_item_guid": format!("song-{song}")
                    })
                })
                .collect();
            json!({
                "track_guid": format!("episode-{episode}"),
                "title": format!("Episode {episode}"),
                "explicit": false,
                "value_time_splits": splits
            })
        })
        .collect();
    json!({
        "feed_guid": "podcast-guid",
        "title": "Podcast",
        "explicit": false,
        "tracks": tracks
    })
}

#[test]
fn music_podcast_admission_uses_whole_feed_episodes_and_refusal_cutoffs() {
    let all = HashSet::new();
    assert_eq!(
        music_podcast::admission_result(&feed(&[6, 6, 6, 0]), &all, |_| Ok(true))
            .expect("whole feed"),
        AdmissionResult::WholeFeed
    );
    let AdmissionResult::EpisodesOnly(shown) =
        music_podcast::admission_result(&feed(&[6, 3, 3, 0, 0, 0, 0, 0, 0, 0]), &all, |_| Ok(true))
            .expect("episodes only")
    else {
        panic!("expected episodes only");
    };
    assert_eq!(
        shown,
        HashSet::from(["episode-0".into(), "episode-1".into(), "episode-2".into()])
    );
    assert_eq!(
        music_podcast::admission_result(&feed(&[1, 2]), &all, |_| Ok(true)).expect("refusal"),
        AdmissionResult::Refused(RefusalReason::TooFewEpisodes)
    );
    assert_eq!(
        music_podcast::admission_result(&feed(&[0, 0]), &all, |_| Ok(true)).expect("no song"),
        AdmissionResult::Refused(RefusalReason::NoSong)
    );
}

#[test]
fn allow_list_admits_whole_feed_without_known_songs() {
    let allow = HashSet::from(["podcast-guid".to_string()]);
    assert_eq!(
        music_podcast::admission_result(&feed(&[0]), &allow, |_| Ok(false)).expect("allow list"),
        AdmissionResult::WholeFeed
    );
}

#[test]
fn local_value_time_splits_are_not_known_songs() {
    let local = IngestValueTimeSplit {
        form: ValueTimeSplitForm::Local,
        start_time_secs: 0.0,
        duration_secs: None,
        remote_feed_guid: Some("feed".into()),
        remote_item_guid: Some("item".into()),
        remote_start_time_secs: None,
        remote_percentage: None,
        recipients: vec![],
        value_type: None,
        value_method: None,
        block_index: None,
    };
    assert!(!music_podcast::known_song(&common::test_db(), &local).expect("local is unknown"));
}

fn insert_feed(conn: &rusqlite::Connection, feed_guid: &str, group: &str) {
    conn.execute(
        "INSERT INTO feeds (feed_guid, feed_url, title, title_lower, feed_host, \
         raw_medium, medium_group, created_at, updated_at) \
         VALUES (?1, ?2, ?1, ?1, 'example.com', ?3, ?3, 1, 1)",
        rusqlite::params![feed_guid, format!("https://example.com/{feed_guid}"), group],
    )
    .expect("insert feed");
}

fn insert_track(conn: &rusqlite::Connection, track_guid: &str, feed_guid: &str) {
    conn.execute(
        "INSERT INTO tracks (track_guid, feed_guid, title, title_lower, pub_date, \
         duration_secs, created_at, updated_at) VALUES (?1, ?2, ?1, ?1, 1, 10, 1, 1)",
        rusqlite::params![track_guid, feed_guid],
    )
    .expect("insert track");
}

fn remote_split(feed_guid: Option<&str>, item_guid: Option<&str>) -> IngestValueTimeSplit {
    IngestValueTimeSplit {
        form: ValueTimeSplitForm::Remote,
        start_time_secs: 0.0,
        duration_secs: None,
        remote_feed_guid: feed_guid.map(Into::into),
        remote_item_guid: item_guid.map(Into::into),
        remote_start_time_secs: None,
        remote_percentage: None,
        recipients: vec![],
        value_type: None,
        value_method: None,
        block_index: None,
    }
}

/// ADR 0114 §3.1: a known song names a held `music` feed or a track of one.
#[test]
fn known_song_reads_only_held_music_feeds_and_tracks() {
    let conn = common::test_db();
    insert_feed(&conn, "music-feed", "music");
    insert_track(&conn, "music-song", "music-feed");
    insert_feed(&conn, "podcast-feed", "podcast");
    insert_track(&conn, "podcast-episode", "podcast-feed");

    let known =
        |split: &IngestValueTimeSplit| music_podcast::known_song(&conn, split).expect("lookup");
    assert!(known(&remote_split(Some("music-feed"), None)));
    assert!(known(&remote_split(
        Some("unknown-feed"),
        Some("music-song")
    )));
    assert!(!known(&remote_split(Some("podcast-feed"), None)));
    assert!(!known(&remote_split(
        Some("unknown-feed"),
        Some("podcast-episode")
    )));
    assert!(!known(&remote_split(None, None)));
}

fn support_request(feed_data: &Value) -> stophammer::ingest::IngestFeedRequest {
    serde_json::from_value(json!({
        "crawl_token": "",
        "canonical_url": "https://example.com/podcast.xml",
        "source_url": "https://example.com/podcast.xml",
        "http_status": 200,
        "content_hash": "hash",
        "feed_data": feed_data
    }))
    .expect("request")
}

/// ADR 0114 §2.2: a value block or a funding link of the channel or of an item.
#[test]
fn podcast_support_accepts_an_item_funding_link_and_refuses_no_support() {
    use stophammer::verifiers::podcast_support::PodcastSupportVerifier;
    use stophammer::verify::{IngestContext, Verifier, VerifyResult};

    let conn = common::test_db();
    let item_funding = support_request(&json!({
        "feed_guid": "podcast-guid",
        "title": "Podcast",
        "explicit": false,
        "tracks": [{
            "track_guid": "episode-0",
            "title": "Episode 0",
            "explicit": false,
            "links": [{"position": 0, "link_type": "funding", "url": "https://example.com/fund"}]
        }]
    }));
    let ctx = IngestContext {
        request: &item_funding,
        db: &conn,
        existing: None,
    };
    assert!(matches!(
        PodcastSupportVerifier.verify(&ctx),
        VerifyResult::Pass
    ));

    let no_support = support_request(&json!({
        "feed_guid": "podcast-guid",
        "title": "Podcast",
        "explicit": false,
        "tracks": [{"track_guid": "episode-0", "title": "Episode 0", "explicit": false}]
    }));
    let ctx = IngestContext {
        request: &no_support,
        db: &conn,
        existing: None,
    };
    assert!(matches!(
        PodcastSupportVerifier.verify(&ctx),
        VerifyResult::Fail(_)
    ));
}

/// ADR 0114 §3.5: the chain gives each refusal reason with one prefix.
#[test]
fn music_podcast_refusal_reasons_have_one_prefix() {
    use stophammer::verify::{ChainSpec, IngestContext, build_chain};

    let spec = ChainSpec::parse_checked("music_podcast").expect("chain");
    let chain = build_chain(&spec, "adr0114-token".to_owned());
    let conn = common::test_db();
    for song in 0..2 {
        let remote_feed = format!("remote-feed-{song}");
        insert_feed(&conn, &remote_feed, "music");
        insert_track(&conn, &format!("song-{song}"), &remote_feed);
    }

    for (song_counts, reason) in [
        (&[0_usize, 0][..], "[music_podcast] no_song"),
        (&[2, 2][..], "[music_podcast] too_few_episodes"),
    ] {
        let mut request = support_request(&feed_value(song_counts));
        "adr0114-token".clone_into(&mut request.crawl_token);
        let ctx = IngestContext {
            request: &request,
            db: &conn,
            existing: None,
        };
        let error = chain.run(&ctx).expect_err("refused feed");
        assert_eq!(error.0, reason);
    }
}
