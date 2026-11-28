-- ADR 0110 §2 and §5.2: keep the medium group of each feed and the group set
-- of the node.
--
-- `feeds.medium_group` is null only for a publisher feed. The fill follows the
-- map of ADR 0110 §1.1 and compares `raw_medium` without case.
ALTER TABLE feeds ADD COLUMN medium_group TEXT;

UPDATE feeds
SET medium_group = CASE lower(trim(raw_medium))
    WHEN 'music' THEN 'music'
    WHEN 'musicl' THEN 'music'
    WHEN 'podcast' THEN 'podcast'
    WHEN 'podcastl' THEN 'podcast'
    ELSE NULL
END;

CREATE INDEX idx_feeds_medium_group ON feeds(medium_group);

-- The group set of the node, in the sequence of NODE_MEDIUMS.
CREATE TABLE node_medium_groups (
    position     INTEGER PRIMARY KEY,
    medium_group TEXT NOT NULL UNIQUE,
    admission    TEXT NOT NULL
) STRICT;
