-- The search index folds an apostrophe in a word, `&`, single letters with
-- a full stop between them, and the words `ft` and `featuring`
-- (src/search.rs, fold_search_text). The rows that the index holds have the
-- text without these folds.
-- This migration deletes each row of search_entities. It does not fill the
-- index. The repair ensure_search_index_text_columns in src/db.rs then
-- replaces the index and fills it from the source tables at the same open
-- (ADR 0046).
DELETE FROM search_entities;
