ALTER TABLE feed_blocks
ADD COLUMN allowed_group TEXT CHECK (
    allowed_group IS NULL OR allowed_group IN ('music', 'podcast')
);
