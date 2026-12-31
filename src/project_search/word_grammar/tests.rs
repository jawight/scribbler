use super::*;
use crate::{
    project::{Item, Kind, Project},
    project_search::{SearchCompileMode, SearchField, SearchScope, search},
};

const OPTIONS: SearchOptions = SearchOptions {
    additional_fields: Vec::new(),
    custom_toggle_from_all: false,
    scope: SearchScope::Draft,
    field: SearchField::Text,
    mode: SearchMatch::AllWords,
    order: crate::project_search::SearchOrder::Binder,
    case_sensitive: false,
    ignore_diacritics: false,
    exclude_trash: false,
    exclude_templates: false,
    compile_mode: SearchCompileMode::Both,
    selected_only: false,
    invert_results: false,
    find_duplicates: false,
};
const MODES: [SearchMatch; 2] = [SearchMatch::AnyWord, SearchMatch::AllWords];

fn add(project: &mut Project, root: usize, title: &str, body: &str, notes: &str) {
    let mut item = Item::new(title, Kind::Text);
    item.text = body.into();
    item.notes = Some(notes.into());
    project.items[root].children.push(item);
}

fn project() -> Project {
    let mut project = Project::new("Fixture");
    project.items[0].children.clear();
    project
}

fn base() -> Project {
    let mut project = project();
    for (title, body) in [
        ("A", "Lydia black car"),
        ("B", "Lydia Dovahkiin"),
        ("C", "Lydia Needs Proofing"),
        ("D", "Lydia Dovahkiin Needs Proofing"),
        ("E", "black old car"),
        ("F", ""),
    ] {
        add(&mut project, 0, title, body, "");
    }
    add(&mut project, 1, "I", "black car", "");
    project
}

fn hits(project: &Project, query: &str, options: SearchOptions) -> String {
    search(project, query, options.clone())
        .into_iter()
        .map(|item| item.title.as_str())
        .collect()
}

#[test]
fn pswg_t01_mixed_words_and_phrases() {
    let project = base();
    for (mode, expected) in [(SearchMatch::AnyWord, "ABCD"), (SearchMatch::AllWords, "A")] {
        assert_eq!(
            hits(
                &project,
                "Lydia \"black car\"",
                SearchOptions { mode, ..OPTIONS }
            ),
            expected
        );
    }
    assert_eq!(hits(&project, "black car", OPTIONS), "AE");
    assert_eq!(hits(&project, "\"black car\"", OPTIONS), "A");
}

#[test]
fn pswg_t02_negative_phrases_require_contiguous_text() {
    let mut project = base();
    add(&mut project, 0, "G", "Lydia Needs additional Proofing", "");
    for mode in MODES {
        assert_eq!(
            hits(
                &project,
                "Lydia -\"Needs Proofing\"",
                SearchOptions { mode, ..OPTIONS }
            ),
            "ABG"
        );
    }
}

#[test]
fn pswg_t03_exclusion_gates_and_inversion() {
    let project = base();
    for (mode, positive, negative, inverted) in [
        (SearchMatch::AnyWord, "A", "AEF", "BCD"),
        (SearchMatch::AllWords, "ABC", "ABCEF", "D"),
    ] {
        let options = SearchOptions { mode, ..OPTIONS };
        let exclusions = "-Dovahkiin -\"Needs Proofing\"";
        assert_eq!(
            hits(&project, &format!("Lydia {exclusions}"), options.clone()),
            positive
        );
        assert_eq!(hits(&project, exclusions, options.clone()), negative);
        assert_eq!(
            hits(
                &project,
                exclusions,
                SearchOptions {
                    invert_results: true,
                    ..options.clone()
                }
            ),
            inverted
        );
    }
}

#[test]
fn pswg_t04_terms_may_match_separate_selected_fields() {
    let mut project = base();
    project.items[0].children[0].notes = Some("Dovahkiin Needs Proofing".into());
    project.items[0].children[1].notes = Some("black car".into());
    let both = SearchOptions {
        field: SearchField::TextAndNotes,
        ..OPTIONS
    };
    let phrase = "Lydia \"black car\"";
    assert_eq!(hits(&project, phrase, both.clone()), "AB");
    assert_eq!(hits(&project, phrase, OPTIONS), "A");
    let exclusions = "Lydia -Dovahkiin -\"Needs Proofing\"";
    for (mode, cross_field, text) in [
        (SearchMatch::AnyWord, "", "A"),
        (SearchMatch::AllWords, "BC", "ABC"),
    ] {
        assert_eq!(
            hits(&project, exclusions, SearchOptions { mode, ..both.clone() }),
            cross_field
        );
        assert_eq!(
            hits(&project, exclusions, SearchOptions { mode, ..OPTIONS }),
            text
        );
    }
}

#[test]
fn pswg_t05_commas_and_attached_minus() {
    let mut project = project();
    for (title, body) in [
        ("A", "red-fox"),
        ("B", "red fox"),
        ("C", "-fox"),
        ("D", "fox"),
        ("E", "Lydia,black"),
        ("F", "Lydia black"),
    ] {
        add(&mut project, 0, title, body, "");
    }
    for mode in MODES {
        let options = SearchOptions { mode, ..OPTIONS };
        for (text, expected) in [
            ("Lydia,black", "EF"),
            ("Lydia black", "EF"),
            ("\"Lydia,black\"", "E"),
            ("red-fox", "A"),
            ("-fox", "EF"),
            ("--fox", "BDEF"),
            ("\"-fox\"", "AC"),
            ("- fox", "ABCD"),
            ("Lydia -", "EF"),
            ("Lydia", "EF"),
        ] {
            assert_eq!(hits(&project, text, options.clone()), expected, "{mode:?} {text}");
        }
    }
}

#[test]
fn pswg_t06_quote_pairing_and_literal_punctuation() {
    let mut project = project();
    for (title, body) in [
        ("A", "alphaomega"),
        ("B", "alpha"),
        ("C", "omega"),
        ("D", "black car"),
        ("E", "alphaomega black car"),
        ("F", "\"black car"),
        ("G", "“black car”"),
        ("H", "'black car'"),
        ("I", "alpha\\ black car"),
        ("J", "black,  car"),
        ("K", "−fox –fox"),
    ] {
        add(&mut project, 0, title, body, "");
    }
    for (text, expected) in [
        ("alpha\"black car\"omega", "E"),
        ("alpha-\"black car\"", "AB"),
        ("\"black car", "F"),
        ("“black car”", "G"),
        ("'black car'", "H"),
        (r#"alpha\"black car""#, "I"),
        ("\"black,  car\"", "J"),
        ("−fox\n–fox", "K"),
    ] {
        assert_eq!(hits(&project, text, OPTIONS), expected, "{text}");
    }
}

#[test]
fn pswg_t07_empty_query_empty_terms_and_empty_phrases() {
    let project = base();
    for (mode, empty_terms) in [
        (SearchMatch::AnyWord, ""),
        (SearchMatch::AllWords, "ABCDEF"),
    ] {
        let options = SearchOptions { mode, ..OPTIONS };
        for query in ["-", ",,,", " \n "] {
            assert_eq!(hits(&project, query, options.clone()), empty_terms);
        }
        assert_eq!(hits(&project, "", options.clone()), "");
        assert_eq!(hits(&project, "\"\"", options.clone()), "ABCDEF");
        assert_eq!(hits(&project, "-\"\"", options.clone()), "");
    }
}

#[test]
fn pswg_t08_substrings_case_and_diacritics() {
    let mut project = project();
    add(&mut project, 0, "A", "scatter", "");
    add(&mut project, 0, "B", "Cat", "");
    add(&mut project, 0, "C", "cát", "");
    for mode in MODES {
        for (case_sensitive, ignore_diacritics, positive, negative) in [
            (false, false, "AB", "C"),
            (true, false, "A", "BC"),
            (false, true, "ABC", ""),
            (true, true, "AC", "B"),
        ] {
            let options = SearchOptions {
                mode,
                case_sensitive,
                ignore_diacritics,
                ..OPTIONS
            };
            assert_eq!(hits(&project, "cat", options.clone()), positive);
            assert_eq!(hits(&project, "-cat", options.clone()), negative);
        }
    }
}

#[test]
fn pswg_t09_phrases_cannot_span_fields_and_honor_scope() {
    let mut project = project();
    add(&mut project, 0, "A", "black", "car");
    add(&mut project, 0, "B", "black car", "");
    add(&mut project, 1, "C", "black car", "");
    let options = SearchOptions {
        field: SearchField::TextAndNotes,
        ..OPTIONS
    };
    assert_eq!(hits(&project, "black car", options.clone()), "AB");
    assert_eq!(hits(&project, "\"black car\"", options.clone()), "B");
    assert_eq!(
        hits(
            &project,
            "\"black car\"",
            SearchOptions {
                scope: SearchScope::Project,
                ..options.clone()
            }
        ),
        "BC"
    );
}

#[test]
fn pswg_t10_duplicates_within_a_polarity() {
    let project = base();
    for mode in MODES {
        let options = SearchOptions { mode, ..OPTIONS };
        assert_eq!(
            hits(&project, "Lydia Lydia", options.clone()),
            hits(&project, "Lydia", options.clone())
        );
        assert_eq!(
            hits(
                &project,
                "-Dovahkiin -Dovahkiin -\"Needs Proofing\"",
                options.clone()
            ),
            hits(&project, "-Dovahkiin -\"Needs Proofing\"", options.clone())
        );
    }
    let query = WordQuery::parse("Lydia Lydia \"Lydia\" -Lydia -\"Lydia\"", &OPTIONS);
    assert_eq!(query.positive.len(), 1);
    assert_eq!(query.negative.len(), 1);
}

#[test]
fn wildcard_and_word_grammar_feed_duplicate_groups() {
    use crate::project_search::search_results;

    let mut project = project();
    for (title, body) in [
        ("A", "black car"),
        ("B", "black car"),
        ("C", "black car unique"),
        ("D", "black car archive"),
        ("E", "black car archive"),
        ("F", "black old car"),
        ("G", "black old car"),
    ] {
        add(&mut project, 0, title, body, "");
    }

    for mode in MODES {
        let ordinary = SearchOptions { mode, ..OPTIONS };
        let duplicates = SearchOptions {
            find_duplicates: true,
            ..ordinary.clone()
        };
        assert_eq!(hits(&project, "*", ordinary.clone()), "ABCDEFG");
        assert_eq!(hits(&project, "*", duplicates.clone()), "ABDEFG");

        let query = "\"black car\" -archive";
        assert_eq!(hits(&project, query, ordinary.clone()), "ABC");
        assert_eq!(
            search_results(&project, query, duplicates.clone(), &[])
                .into_iter()
                .map(|result| (result.item.title.as_str(), result.group))
                .collect::<Vec<_>>(),
            [("A", Some(0)), ("B", Some(0))]
        );
    }
}
