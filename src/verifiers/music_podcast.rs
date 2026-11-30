//! Verifier: music podcasts must contain known songs.

use crate::music_podcast::{self, AdmissionResult, RefusalReason};
use crate::verify::{IngestContext, Verifier, VerifyResult};

#[derive(Debug)]
pub struct MusicPodcastVerifier;

impl Verifier for MusicPodcastVerifier {
    fn name(&self) -> &'static str {
        "music_podcast"
    }

    /// The chain puts `[music_podcast]` before the text, so the text has no
    /// prefix (ADR 0114 §3.5).
    fn verify(&self, ctx: &IngestContext) -> VerifyResult {
        let Some(feed) = &ctx.request.feed_data else {
            return VerifyResult::Pass;
        };
        match music_podcast::admission_result(
            feed,
            &music_podcast::allow_guids_from_env(),
            |split| music_podcast::known_song(ctx.db, split),
        ) {
            Ok(AdmissionResult::WholeFeed | AdmissionResult::EpisodesOnly(_)) => VerifyResult::Pass,
            Ok(AdmissionResult::Refused(RefusalReason::NoSong)) => {
                VerifyResult::Fail("no_song".into())
            }
            Ok(AdmissionResult::Refused(RefusalReason::TooFewEpisodes)) => {
                VerifyResult::Fail("too_few_episodes".into())
            }
            Err(error) => VerifyResult::Fail(format!("database error: {error}")),
        }
    }
}
