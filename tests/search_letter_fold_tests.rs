// Operator defect of 2026-12-22: the search for `Oystein` found nothing, and
// `Øystein` found the track.
//
// The `unicode61` tokenizer keeps a letter that has no Unicode decomposition.
// `search::fold_search_text` folds each such letter with the table of
// `model::fold_letter`, in the indexed text and in each `MATCH` value.
// Migration 0084 makes the repair fill the index of an existing database
// again.

mod common;

use stophammer::search;

fn ids(conn: &rusqlite::Connection, query: &str) -> Vec<String> {
    let mut ids: Vec<String> = search::search(conn, query, None, 20, None, None)
        .expect("search")
        .into_iter()
        .map(|hit| hit.entity_id)
        .collect();
    ids.sort();
    ids
}

fn add(conn: &rusqlite::Connection, id: &str, name: &str, title: &str) {
    search::populate_search_index(conn, "feed", id, name, title, "").expect("index row");
}

#[test]
fn a_query_with_o_and_a_query_with_o_slash_find_the_same_rows() {
    let conn = common::test_db();
    add(&conn, "feed-1", "Øystein Sunde", "Sloppenhopper");
    add(&conn, "feed-2", "oystein olsen", "Second");
    add(&conn, "feed-3", "Other Artist", "Third");

    let expected = vec!["feed-1".to_string(), "feed-2".to_string()];
    assert_eq!(ids(&conn, "oystein"), expected);
    assert_eq!(ids(&conn, "Oystein"), expected);
    assert_eq!(ids(&conn, "øystein"), expected);
    assert_eq!(ids(&conn, "Øystein"), expected);
    assert_eq!(ids(&conn, "ØYSTEIN"), expected);
}

#[test]
fn a_prefix_of_a_folded_word_finds_the_row() {
    let conn = common::test_db();
    add(&conn, "feed-1", "Øystein Sunde", "Sloppenhopper");

    assert_eq!(ids(&conn, "oys"), vec!["feed-1".to_string()]);
    assert_eq!(ids(&conn, "øys"), vec!["feed-1".to_string()]);
}

#[test]
fn ae_finds_the_ae_ligature_in_each_direction() {
    let conn = common::test_db();
    add(&conn, "feed-1", "Ærlig", "Første");
    add(&conn, "feed-2", "Aerlig", "Second");

    let expected = vec!["feed-1".to_string(), "feed-2".to_string()];
    assert_eq!(ids(&conn, "aerlig"), expected);
    assert_eq!(ids(&conn, "ærlig"), expected);
    assert_eq!(ids(&conn, "Ærlig"), expected);
}

#[test]
fn ss_finds_the_sharp_s_in_each_direction() {
    let conn = common::test_db();
    add(&conn, "feed-1", "Die Straße", "Erste");
    add(&conn, "feed-2", "Die Strasse", "Zweite");

    let expected = vec!["feed-1".to_string(), "feed-2".to_string()];
    assert_eq!(ids(&conn, "strasse"), expected);
    assert_eq!(ids(&conn, "straße"), expected);
    assert_eq!(ids(&conn, "STRASSE"), expected);
}

#[test]
fn a_letter_with_a_decomposition_keeps_the_rule_of_the_tokenizer() {
    let conn = common::test_db();
    add(&conn, "feed-1", "Beyoncé", "Halo");

    assert_eq!(ids(&conn, "beyonce"), vec!["feed-1".to_string()]);
    assert_eq!(ids(&conn, "beyoncé"), vec!["feed-1".to_string()]);
}

#[test]
fn a_phrase_in_double_quotes_folds_its_words() {
    let conn = common::test_db();
    add(&conn, "feed-1", "Øystein Sunde", "Sloppenhopper");
    add(&conn, "feed-2", "Sunde Øystein", "Second");

    assert_eq!(ids(&conn, "\"oystein sunde\""), vec!["feed-1".to_string()]);
}

#[test]
fn text_with_no_such_letter_does_not_change() {
    let text = "Beyoncé — 東京 MiXeD Case";
    assert!(matches!(
        search::fold_search_text(text),
        std::borrow::Cow::Borrowed(same) if same == text
    ));
}

#[test]
fn each_letter_of_the_table_folds_in_each_letter_case() {
    assert_eq!(search::fold_search_text("øæœßłđþðı"), "oaeoessldthdi");
    assert_eq!(search::fold_search_text("ØÆŒẞŁĐÞÐ"), "oaeoessldthd");
    // Only a letter of the table changes. The letter case of each other
    // character stays, and the tokenizer folds it.
    assert_eq!(search::fold_search_text("Øystein Sunde"), "oystein Sunde");
}

#[test]
fn the_migration_makes_the_repair_fill_an_existing_index_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("fold.db");
    {
        let conn = stophammer::db::open_db(path.to_str().expect("path"));
        // A row of the index that an earlier version wrote, with no fold.
        conn.execute(
            "INSERT INTO search_index(rowid, name, title, description) VALUES(1, 'Øystein', '', '')",
            [],
        )
        .expect("old index row");
        conn.execute(
            "INSERT INTO search_entities(rowid, entity_type, entity_id) VALUES(1, 'feed', 'old')",
            [],
        )
        .expect("old entity row");
        // The state before migration 0084, which is the last migration. Its
        // version is its position in the list (ADR 0046).
        conn.execute(
            "DELETE FROM schema_migrations \
             WHERE version = (SELECT MAX(version) FROM schema_migrations)",
            [],
        )
        .expect("remove the migration record");
    }
    let conn = stophammer::db::open_db(path.to_str().expect("path"));
    let entities: i64 = conn
        .query_row("SELECT COUNT(*) FROM search_entities", [], |row| row.get(0))
        .expect("count");
    assert_eq!(
        entities, 0,
        "migration 0084 deletes each row of search_entities, so the repair of \
         ensure_search_index_text_columns fills the index again"
    );
}
