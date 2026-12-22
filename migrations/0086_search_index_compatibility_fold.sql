-- The search index folds a full-width form and a Latin ligature to their
-- compatibility form (src/search.rs, fold_search_text). The rows that the
-- index holds have the text without this fold.
-- This migration deletes each row of search_entities. It does not fill the
-- index. The repair ensure_search_index_text_columns in src/db.rs then
-- replaces the index and fills it from the source tables at the same open
-- (ADR 0046).
DELETE FROM search_entities;
