-- stophammer: foreign_keys=off
-- ADR 0039: Each value time split has a source feed.
DELETE FROM value_time_split_recipients
WHERE split_id IN (
    SELECT v.id
    FROM value_time_splits AS v
    WHERE v.source_feed_guid IS NULL
      AND (SELECT COUNT(*) FROM tracks AS t WHERE t.track_guid = v.source_track_guid) != 1
);

UPDATE value_time_splits
SET source_feed_guid = (
    SELECT t.feed_guid FROM tracks AS t WHERE t.track_guid = value_time_splits.source_track_guid
)
WHERE source_feed_guid IS NULL
  AND (SELECT COUNT(*) FROM tracks AS t WHERE t.track_guid = value_time_splits.source_track_guid) = 1;

DELETE FROM value_time_splits WHERE source_feed_guid IS NULL;

DROP TRIGGER IF EXISTS trg_tracks_cleanup_before_delete;
CREATE TABLE value_time_splits_new (
    id                     INTEGER PRIMARY KEY,
    source_feed_guid       TEXT NOT NULL,
    source_track_guid      TEXT NOT NULL,
    position               INTEGER NOT NULL DEFAULT 0,
    form                   TEXT NOT NULL CHECK(form IN ('remote','local')),
    start_time_secs        REAL NOT NULL,
    duration_secs          REAL,
    remote_feed_guid       TEXT,
    remote_item_guid       TEXT,
    remote_start_time_secs REAL,
    remote_percentage      REAL,
    created_at             INTEGER NOT NULL,
    value_type             TEXT,
    value_method           TEXT,
    block_index            INTEGER,
    CHECK(form = 'local' OR remote_feed_guid IS NOT NULL),
    FOREIGN KEY (source_feed_guid, source_track_guid) REFERENCES tracks(feed_guid, track_guid)
) STRICT;

INSERT INTO value_time_splits_new (
    id, source_feed_guid, source_track_guid, position, form, start_time_secs,
    duration_secs, remote_feed_guid, remote_item_guid, remote_start_time_secs,
    remote_percentage, created_at, value_type, value_method, block_index
)
SELECT id, source_feed_guid, source_track_guid, position, form, start_time_secs,
       duration_secs, remote_feed_guid, remote_item_guid, remote_start_time_secs,
       remote_percentage, created_at, value_type, value_method, block_index
FROM value_time_splits;

DROP TABLE value_time_splits;
ALTER TABLE value_time_splits_new RENAME TO value_time_splits;
CREATE INDEX idx_vts_source ON value_time_splits(source_feed_guid, source_track_guid);
CREATE INDEX idx_vts_track_guid_only ON value_time_splits(source_track_guid);

CREATE TRIGGER trg_tracks_cleanup_before_delete
BEFORE DELETE ON tracks
FOR EACH ROW
BEGIN
    DELETE FROM value_time_split_recipients
    WHERE split_id IN (
        SELECT id FROM value_time_splits
        WHERE source_track_guid = OLD.track_guid
          AND source_feed_guid = OLD.feed_guid
    );

    DELETE FROM value_time_splits
    WHERE source_track_guid = OLD.track_guid
      AND source_feed_guid = OLD.feed_guid;

    DELETE FROM payment_routes
    WHERE track_guid = OLD.track_guid
      AND feed_guid = OLD.feed_guid;

    DELETE FROM track_remote_items_raw
    WHERE track_guid = OLD.track_guid
      AND (feed_guid = OLD.feed_guid OR feed_guid IS NULL);

    DELETE FROM entity_quality
    WHERE entity_type = 'track'
      AND (entity_id = OLD.track_guid OR entity_id = json_array(OLD.feed_guid, OLD.track_guid));
END;
