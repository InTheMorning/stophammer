-- The artist name and the sequence of GET /v1/tracks?artist=.
CREATE INDEX IF NOT EXISTS idx_tracks_artist_created ON tracks(lower(track_artist), created_at DESC, track_guid DESC);
