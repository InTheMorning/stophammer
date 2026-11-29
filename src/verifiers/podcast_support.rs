//! Verifier: podcast feeds need value support or a funding link.

use crate::verifiers::v4v_payment::validate_routes;
use crate::verify::{IngestContext, Verifier, VerifyResult};

#[derive(Debug)]
pub struct PodcastSupportVerifier;

impl Verifier for PodcastSupportVerifier {
    fn name(&self) -> &'static str {
        "podcast_support"
    }

    fn verify(&self, ctx: &IngestContext) -> VerifyResult {
        let Some(feed) = &ctx.request.feed_data else {
            return VerifyResult::Pass;
        };
        // ADR 0114 §2.2: a funding link of the channel or of an item.
        let is_funding = |link: &crate::ingest::IngestLink| link.link_type == "funding";
        if feed.links.iter().any(is_funding)
            || feed
                .tracks
                .iter()
                .any(|track| track.links.iter().any(is_funding))
        {
            return VerifyResult::Pass;
        }
        if !feed.feed_payment_routes.is_empty()
            && validate_routes("feed", &feed.feed_payment_routes).is_ok()
        {
            return VerifyResult::Pass;
        }
        if feed.tracks.iter().any(|track| {
            !track.payment_routes.is_empty()
                && validate_routes("track", &track.payment_routes).is_ok()
        }) {
            return VerifyResult::Pass;
        }
        VerifyResult::Fail("no valid podcast:value block and no podcast:funding link".into())
    }
}
