CREATE INDEX IF NOT EXISTS idx_track_remote_items_url ON track_remote_items_raw(remote_feed_url);
CREATE INDEX IF NOT EXISTS idx_feeds_host_guid ON feeds(feed_host, feed_guid);
