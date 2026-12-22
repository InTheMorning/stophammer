// Operator defect of 2026-12-22: the search for `Oystein` found nothing, and
// `Øystein` found the track.
//
// The `unicode61` tokenizer keeps a letter that has no Unicode decomposition.
// `search::fold_search_text` folds each such letter with the table of
// `model::fold_letter`, in the indexed text and in each `MATCH` value.
// Migration 0084 makes the repair fill the index of an existing database
// again.
//
// Orchestrator probe of 2026-12-22: `fold_search_text` also folds an
// apostrophe in a word, `&`, single letters with a full stop between them,
// and the words `ft` and `featuring`. Migration 0085 fills the index again.
//
// Audit item 17 of 2026-12-22: `fold_search_text` also reads a full-width
// form and a Latin ligature as their plain letters. Migration 0086 fills the
// index again.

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
        // Each migration that changes the fold has the same statement. The
        // runner executes the file of a migration that a database does not
        // have (ADR 0046).
        for migration in [
            include_str!("../migrations/0084_search_index_letter_fold.sql"),
            include_str!("../migrations/0085_search_index_word_fold.sql"),
            include_str!("../migrations/0086_search_index_compatibility_fold.sql"),
        ] {
            conn.execute(
                "INSERT INTO search_entities(rowid, entity_type, entity_id) \
                 VALUES(1, 'feed', 'old') ON CONFLICT DO NOTHING",
                [],
            )
            .expect("old entity row");
            conn.execute_batch(migration).expect("migration");
            let entities: i64 = conn
                .query_row("SELECT COUNT(*) FROM search_entities", [], |row| row.get(0))
                .expect("count");
            assert_eq!(
                entities, 0,
                "the migration deletes each row of search_entities"
            );
        }
    }
    let conn = stophammer::db::open_db(path.to_str().expect("path"));
    let entities: i64 = conn
        .query_row("SELECT COUNT(*) FROM search_entities", [], |row| row.get(0))
        .expect("count");
    assert_eq!(
        entities, 0,
        "search_entities stays empty at the next open, so the repair of \
         ensure_search_index_text_columns fills the index again"
    );
}

#[test]
fn an_apostrophe_in_a_word_does_not_divide_the_word() {
    let conn = common::test_db();
    add(&conn, "curved", "", "We Can\u{2019}t Have Nice Things");
    add(&conn, "straight", "", "That's How It Goes");
    assert_eq!(ids(&conn, "We Cant Have Nice Things"), ["curved"]);
    assert_eq!(ids(&conn, "We Can't Have Nice Things"), ["curved"]);
    assert_eq!(ids(&conn, "Thats How It Goes"), ["straight"]);
    assert_eq!(ids(&conn, "That\u{2019}s How It Goes"), ["straight"]);
    // An apostrophe that is not in a word stays a separator.
    assert_eq!(
        search::fold_search_text("rockin' 'n' roll"),
        "rockin' 'n' roll"
    );
}

#[test]
fn and_finds_an_ampersand_in_each_direction() {
    let conn = common::test_db();
    add(&conn, "sign", "", "Lock & Key");
    add(&conn, "word", "", "Salt and Stone");
    add(&conn, "joined", "", "Rock&Roll Heart");
    assert_eq!(ids(&conn, "Lock and Key"), ["sign"]);
    assert_eq!(ids(&conn, "Lock & Key"), ["sign"]);
    assert_eq!(ids(&conn, "\"Lock and Key\""), ["sign"]);
    assert_eq!(ids(&conn, "Salt & Stone"), ["word"]);
    assert_eq!(ids(&conn, "rock and roll"), ["joined"]);
}

#[test]
fn letters_with_a_full_stop_between_them_are_one_word() {
    let conn = common::test_db();
    add(&conn, "stops", "", "S.L.A.B.");
    add(&conn, "open", "", "Made in the U.S.A");
    assert_eq!(ids(&conn, "SLAB"), ["stops"]);
    assert_eq!(ids(&conn, "s.l.a.b."), ["stops"]);
    assert_eq!(ids(&conn, "usa"), ["open"]);
    // A letter before a longer word, and the full stops of a sentence, are
    // not such a run.
    assert_eq!(search::fold_search_text("A.HODL"), "A.HODL");
    assert_eq!(search::fold_search_text("I Am... Sasha"), "I Am... Sasha");
    assert_eq!(search::fold_search_text("wavlake.com"), "wavlake.com");
    assert_eq!(search::fold_search_text("Vol. 2"), "Vol. 2");
}

#[test]
fn ft_feat_and_featuring_are_the_same_word() {
    let conn = common::test_db();
    add(&conn, "ft", "", "Willow Brown (ft. Scream Mail)");
    add(&conn, "long", "", "Ash Row featuring Lena Voss");
    assert_eq!(ids(&conn, "Willow Brown feat Scream Mail"), ["ft"]);
    assert_eq!(ids(&conn, "Willow Brown featuring Scream Mail"), ["ft"]);
    assert_eq!(ids(&conn, "Willow Brown ft Scream Mail"), ["ft"]);
    assert_eq!(ids(&conn, "Ash Row ft. Lena Voss"), ["long"]);
    // A longer word that starts with the letters does not change.
    assert_eq!(search::fold_search_text("Feather Loft"), "Feather Loft");
}

#[test]
fn a_full_width_form_and_a_ligature_are_their_plain_letters() {
    let conn = common::test_db();
    add(&conn, "feed-1", "ＬＯＶＥ Band", "ﬁre and ﬂood");
    add(&conn, "feed-2", "Love Band", "Fire");
    add(&conn, "feed-3", "Other", "Third");

    let both = vec!["feed-1".to_string(), "feed-2".to_string()];
    for query in ["love", "ＬＯＶＥ", "ｌｏｖｅ", "fire", "ﬁre"] {
        assert_eq!(ids(&conn, query), both, "the query {query:?}");
    }
    assert_eq!(ids(&conn, "flood"), vec!["feed-1".to_string()]);
    assert_eq!(search::fold_search_text("ﬃ ﬆ １２"), "ffi st 12");
    assert_eq!(search::fold_search_text("Ａ＆Ｂ"), "A and B");
}
