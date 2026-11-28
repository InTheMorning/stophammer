// Rust guideline compliant (M-MODULE-DOCS) — 2026-03-09

//! Verifier: podcast:medium must be accepted.

use crate::medium;
use crate::verify::{IngestContext, Verifier, VerifyResult};

/// Rejects feeds where `podcast:medium` is not "music" or "musicL".
///
/// `musicL` feeds are playlist/container feeds. They are preserved at the
/// source layer, but downstream ingest suppresses local item materialization
/// and resolver participation.
#[derive(Debug)]
pub struct MediumMusicVerifier;

impl Verifier for MediumMusicVerifier {
    fn name(&self) -> &'static str {
        "medium_music"
    }

    fn verify(&self, ctx: &IngestContext) -> VerifyResult {
        match ctx
            .request
            .feed_data
            .as_ref()
            .and_then(|f| f.raw_medium.as_deref())
        {
            Some(raw_medium) if medium::is_music(Some(raw_medium)) => VerifyResult::Pass,
            Some(raw_medium) if medium::is_musicl(Some(raw_medium)) => VerifyResult::Pass,
            Some(other) => {
                VerifyResult::Fail(format!("medium is '{other}', expected 'music' or 'musicL'"))
            }
            None => {
                VerifyResult::Fail("podcast:medium absent — must be 'music' or 'musicL'".into())
            }
        }
    }
}
