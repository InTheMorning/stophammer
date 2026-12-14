ALTER TABLE source_contributor_claims ADD COLUMN target_feed_guid TEXT;
ALTER TABLE source_contributor_claims ADD COLUMN target_feed_url TEXT;
ALTER TABLE feed_remote_items_raw ADD COLUMN role TEXT;
ALTER TABLE feed_remote_items_raw ADD COLUMN group_name TEXT;
CREATE INDEX IF NOT EXISTS idx_source_entity_links_type_url ON source_entity_links(link_type, url);
CREATE INDEX IF NOT EXISTS idx_source_contributor_target_guid ON source_contributor_claims(target_feed_guid);
CREATE INDEX IF NOT EXISTS idx_source_contributor_target_url ON source_contributor_claims(target_feed_url);
