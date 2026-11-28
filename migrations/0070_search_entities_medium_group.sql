-- ADR 0110 §5.4: each feed row and each track row of the search index holds
-- the medium group of its feed. A `publisher` row has no group.
--
-- The fill copies `feeds.medium_group`. The entity ID of a track row is the
-- canonical JSON of the feed GUID and the track GUID, so the first element
-- names the feed.
ALTER TABLE search_entities ADD COLUMN medium_group TEXT;

UPDATE search_entities
SET medium_group = (
    SELECT f.medium_group FROM feeds f WHERE f.feed_guid = search_entities.entity_id
)
WHERE entity_type IN ('feed', 'playlist');

UPDATE search_entities
SET medium_group = (
    SELECT f.medium_group FROM feeds f
    WHERE f.feed_guid = json_extract(search_entities.entity_id, '$[0]')
)
WHERE entity_type = 'track' AND entity_id LIKE '["%';
