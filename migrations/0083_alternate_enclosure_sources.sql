-- Keep each alternate enclosure source (ADR 0132 section 2).
ALTER TABLE source_item_enclosures ADD COLUMN is_default INTEGER NOT NULL DEFAULT 0;
ALTER TABLE source_item_enclosures ADD COLUMN bitrate INTEGER;
ALTER TABLE source_item_enclosures ADD COLUMN height INTEGER;
ALTER TABLE source_item_enclosures ADD COLUMN lang TEXT;
ALTER TABLE source_item_enclosures ADD COLUMN codecs TEXT;
ALTER TABLE source_item_enclosures ADD COLUMN sources TEXT NOT NULL DEFAULT '[]';
UPDATE source_item_enclosures
SET sources = json_array(json_object('uri', url, 'content_type', NULL))
WHERE is_primary = 0;
