use super::*;

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn item(date: u64) -> ItemContent<'static> {
    ItemContent {
        body: None,
        notes: None,
        synopsis: None,
        binder_date: at(date),
        main_file_date: None,
        notes_date: None,
        synopsis_date: None,
    }
}

fn rich(
    bytes: &'static [u8],
    text: &'static str,
    notes: Option<&'static str>,
) -> RichText<'static> {
    RichText {
        bytes,
        text,
        linked_note_text: notes,
        annotated_body: None,
    }
}

#[test]
fn cache_gate_observes_participation_and_strict_date_ordering() {
    assert!(!needs_comparison(false, None, at(10)));
    assert!(!needs_comparison(true, Some(at(10)), at(10)));
    assert!(!needs_comparison(true, Some(at(11)), at(10)));
    assert!(needs_comparison(true, Some(at(9)), at(10)));
    assert!(needs_comparison(true, None, at(10)));
}

#[test]
fn one_sided_fields_and_empty_synopsis() {
    let mut desktop = item(10);
    let mut mobile = item(10);
    desktop.body = Some(rich(b"body", "body", Some("footnote")));
    mobile.notes = Some(rich(b"notes", "notes", None));

    assert_eq!(
        compare_content(&desktop, &mobile, Side::Mobile),
        ContentDecision::Fields(FieldSources {
            body: Some(Side::Desktop),
            notes: Some(Side::Mobile),
            synopsis: None,
        })
    );
    desktop.synopsis = Some("");
    mobile.synopsis = Some("Synopsis");
    assert_eq!(
        compare_content(&desktop, &mobile, Side::Desktop),
        ContentDecision::Fields(FieldSources {
            body: Some(Side::Desktop),
            notes: Some(Side::Mobile),
            synopsis: Some(Side::Mobile),
        })
    );
}

#[test]
fn equal_rich_bytes_keep_mobile_except_when_body_companion_is_missing() {
    let mut desktop = item(10);
    let mut mobile = item(10);
    desktop.body = Some(rich(b"body", "body", Some("desktop")));
    mobile.body = Some(rich(b"body", "body", Some("mobile")));
    desktop.notes = Some(rich(b"notes", "notes", Some("desktop")));
    mobile.notes = Some(rich(b"notes", "notes", None));

    assert_eq!(
        compare_content(&desktop, &mobile, Side::Desktop),
        ContentDecision::Fields(FieldSources {
            body: Some(Side::Mobile),
            notes: Some(Side::Mobile),
            synopsis: None,
        })
    );
    mobile.body = Some(rich(b"body", "body", None));
    assert_eq!(
        compare_content(&desktop, &mobile, Side::Mobile),
        ContentDecision::Fields(FieldSources {
            body: Some(Side::Desktop),
            notes: Some(Side::Mobile),
            synopsis: None,
        })
    );
}

#[test]
fn containment_selects_independent_fields_and_checks_linked_notes() {
    let mut desktop = item(10);
    let mut mobile = item(10);
    desktop.body = Some(rich(b"body1", "Opening. Addition.", Some("NOTE: one")));
    mobile.body = Some(rich(b"body2", "opening.", Some("note")));
    desktop.notes = Some(rich(b"notes1", "Research.", None));
    mobile.notes = Some(rich(b"notes2", "Research. Addition.", None));
    desktop.synopsis = Some("Synopsis");
    mobile.synopsis = Some("synopsis");

    for base in [Side::Desktop, Side::Mobile] {
        assert_eq!(
            compare_content(&desktop, &mobile, base),
            ContentDecision::Fields(FieldSources {
                body: Some(Side::Desktop),
                notes: Some(Side::Mobile),
                synopsis: Some(Side::Mobile),
            })
        );
    }

    desktop.body = Some(rich(b"body1", "Opening. Addition.", None));
    for base in [Side::Desktop, Side::Mobile] {
        assert_eq!(
            compare_content(&desktop, &mobile, base),
            ContentDecision::Conflict { shared: base }
        );
    }

    desktop.body = None;
    desktop.notes = Some(rich(b"notes1", "Research.", Some("standalone")));
    assert_eq!(
        compare_content(&desktop, &mobile, Side::Desktop),
        ContentDecision::Conflict {
            shared: Side::Desktop,
        }
    );
}

#[test]
fn reordered_paragraphs_and_bounded_insertions_resolve() {
    assert_eq!(
        containment(
            "Alpha paragraph\r\nBeta paragraph",
            "Beta paragraph\r\n\r\nAlpha paragraph\u{2029}Third paragraph"
        ),
        Some(Side::Mobile)
    );
    let shorter = "alpha beta gamma delta epsilon";
    let longer = "alpha beta new gamma delta epsilon";
    assert_eq!(containment(shorter, longer), Some(Side::Mobile));
    assert_eq!(containment(longer, shorter), Some(Side::Desktop));
    assert_eq!(
        containment(&[shorter; 6].join("\n"), longer),
        Some(Side::Mobile)
    );

    let six_unmatched = format!("{shorter}\none\ntwo\nthree\nfour\nfive");
    assert_eq!(containment(&six_unmatched, longer), None);
}

#[test]
fn bounded_rules_enforce_word_misses_gap_ratio_and_utf16_length() {
    assert!(bounded_match("aa bb cc dd", "aa bb inserted cc dd"));
    assert!(!bounded_match("a b c d", "a added b added c d"));
    assert!(bounded_match(
        "alpha beta gamma delta epsilon",
        "alpha beta new gamma new delta epsilon"
    ));
    assert!(!bounded_match(
        "abcdefghij klmnopqrs",
        "abcXdefghij klmXnopqrs"
    ));
    assert!(bounded_match(
        "abcdefghij klmnopqrst",
        "abcXdefghij klmXnopqrst"
    ));

    let at_limit = format!("{} aa inserted bb", "😀".repeat(42));
    assert_eq!(at_limit.encode_utf16().count(), 99);
    assert!(bounded_match("aa bb", &at_limit));
    assert!(!bounded_match("aa bb", &format!("x{at_limit}")));
    assert!(bounded_match("a b", "ax b"));
    assert!(!bounded_match("a b c", "ax bx cx"));
}

#[test]
fn recency_clamps_only_strictly_after_two_seconds() {
    let mut desktop = item(10);
    let mut mobile = item(11);
    desktop.synopsis = Some("desktop");
    mobile.synopsis = Some("mobile");
    desktop.main_file_date = Some(at(13));
    mobile.main_file_date = Some(at(11));

    assert_eq!(
        compare_content(&desktop, &mobile, Side::Desktop),
        ContentDecision::Conflict {
            shared: Side::Mobile
        }
    );
    desktop.main_file_date = Some(at(12));
    assert_eq!(
        compare_content(&desktop, &mobile, Side::Mobile),
        ContentDecision::Conflict {
            shared: Side::Desktop
        }
    );
    desktop.main_file_date = Some(at(11));
    assert_eq!(
        compare_content(&desktop, &mobile, Side::Desktop),
        ContentDecision::Conflict {
            shared: Side::Mobile
        }
    );

    mobile.binder_date = at(10);
    for base in [Side::Desktop, Side::Mobile] {
        assert_eq!(
            compare_content(&desktop, &mobile, base),
            ContentDecision::Conflict { shared: base }
        );
    }
}

#[test]
fn recency_uses_latest_eligible_file_or_falls_back_to_binder() {
    let mut desktop = item(10);
    let mut mobile = item(11);
    desktop.main_file_date = Some(at(9));
    desktop.notes_date = Some(at(11));
    desktop.synopsis_date = Some(at(12));
    mobile.main_file_date = Some(at(11));

    assert_eq!(
        newer_payload(&desktop, &mobile, Side::Mobile),
        Side::Desktop
    );
    desktop.synopsis_date = None;
    mobile.main_file_date = Some(at(10));
    assert_eq!(
        newer_payload(&desktop, &mobile, Side::Mobile),
        Side::Desktop
    );
    mobile.main_file_date = None;
    assert_eq!(
        newer_payload(&desktop, &mobile, Side::Desktop),
        Side::Mobile
    );
}
