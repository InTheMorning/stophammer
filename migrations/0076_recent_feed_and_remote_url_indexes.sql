-- The order of the recent feed list (`recent_feed_rows` in src/query.rs).
-- An index on plain `newest_item_at` does not agree with this order, so the
-- query sorted the rows in a temporary B-tree.
CREATE INDEX IF NOT EXISTS idx_feeds_recent
    ON feeds(COALESCE(newest_item_at, -1) DESC, feed_guid DESC);

-- A publisher lookup by the URL of a listed feed. Without this index each
-- lookup reads all rows of the table.
CREATE INDEX IF NOT EXISTS idx_feed_remote_items_url
    ON feed_remote_items_raw(remote_feed_url);
