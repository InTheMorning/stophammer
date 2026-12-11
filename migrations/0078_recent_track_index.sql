-- The sequence of GET /v1/recent-tracks, and the same sequence in one release
-- for max_per_release (ADR 0128 section 6).
CREATE INDEX IF NOT EXISTS idx_tracks_recent ON tracks(COALESCE(pub_date, -1) DESC, feed_guid DESC, track_guid DESC);
CREATE INDEX IF NOT EXISTS idx_tracks_release_recent ON tracks(feed_guid, COALESCE(pub_date, -1) DESC, track_guid DESC) WHERE hidden = 0;
