-- The score of an entity is in the primary key index, so a search reads one
-- page for each hit and not two. The triggers that delete from entity_quality
-- keep its name, so a rename of a new table fails. The rows wait in a
-- temporary table, and the table gets its name again.
CREATE TEMP TABLE entity_quality_rows_0080 AS
SELECT entity_type, entity_id, score, computed_at FROM main.entity_quality;

DROP TABLE main.entity_quality;

CREATE TABLE main.entity_quality (
    entity_type TEXT NOT NULL,
    entity_id   TEXT NOT NULL,
    score       INTEGER NOT NULL DEFAULT 0,
    computed_at INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
) STRICT, WITHOUT ROWID;

INSERT INTO main.entity_quality (entity_type, entity_id, score, computed_at)
SELECT entity_type, entity_id, score, computed_at
FROM temp.entity_quality_rows_0080
ORDER BY entity_type, entity_id;

DROP TABLE temp.entity_quality_rows_0080;
