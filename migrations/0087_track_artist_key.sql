-- Store the order key of each track artist name, for GET /v1/tracks?artist=.
-- The route compared lower(track_artist), which changes only ASCII letters,
-- so `oystein berge` did not find `Øystein Berge`. SQLite cannot make the
-- order key, so the Rust fill in open_db sets each null value after this
-- migration runs. The new index takes the place of the index of migration
-- 0079, and has the same sequence.
ALTER TABLE tracks ADD COLUMN artist_key TEXT;
DROP INDEX IF EXISTS idx_tracks_artist_created;
CREATE INDEX IF NOT EXISTS idx_tracks_artist_key_created ON tracks(artist_key, created_at DESC, track_guid DESC);
