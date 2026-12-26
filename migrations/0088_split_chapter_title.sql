-- Store the title from the episode chapters (ADR 0136 §5).
ALTER TABLE value_time_splits ADD COLUMN chapter_title TEXT;
