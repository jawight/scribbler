use super::*;

const DATE: &str = "12/14/26, 9:30 AM";

fn id(value: u128) -> Uuid {
    Uuid::from_u128(value)
}

fn item(value: u128, kind: &str, title: &str, children: &str) -> String {
    format!(
        "<BinderItem UUID=\"{}\" Type=\"{kind}\"><Title>{title}</Title><Children>{children}</Children></BinderItem>",
        id(value)
    )
}

fn doc(value: u128) -> String {
    item(value, "Text", "Document", "")
}

fn folder(value: u128, children: &str) -> String {
    item(value, "Folder", "Folder", children)
}

fn project(draft_id: u128, draft: &str, trash: &str, others: &str) -> String {
    let roots = [
        item(draft_id, "DraftFolder", "Draft", draft),
        item(2, "ResearchFolder", "Research", ""),
        item(3, "TrashFolder", "Trash", trash),
    ];
    format!(
        "<ScrivenerProject><Binder>{}{others}</Binder></ScrivenerProject>",
        roots.concat()
    )
}

fn plan(base: Side, desktop: String, mobile: String, directories: &[u128]) -> Plan {
    let desktop = Document::parse(&desktop).unwrap();
    let mobile = Document::parse(&mobile).unwrap();
    reconcile(
        base,
        &Hierarchy::read(desktop.root_element()).unwrap(),
        &Hierarchy::read(mobile.root_element()).unwrap(),
        &directories.iter().copied().map(id).collect(),
        DATE,
    )
}

#[test]
fn preceding_anchor_follows_its_move_to_a_folder_or_trash() {
    for side in [Side::Desktop, Side::Mobile] {
        for anchor_parent in [3, 20] {
            let source = project(1, &folder(10, &[doc(11), doc(12)].concat()), "", "");
            let anchor = doc(11);
            let destination = project(
                1,
                &[
                    folder(10, ""),
                    folder(20, if anchor_parent == 20 { &anchor } else { "" }),
                ]
                .concat(),
                if anchor_parent == 3 { &anchor } else { "" },
                "",
            );
            let result = match side {
                Side::Desktop => plan(side, destination, source, &[12]),
                Side::Mobile => plan(side, source, destination, &[12]),
            };
            assert_eq!(result.items[&id(anchor_parent)].children, [id(11), id(12)]);
            assert_eq!(
                result.items[&id(12)].payload,
                PayloadSource::Incoming(id(12))
            );
        }
    }
}

#[test]
fn next_anchor_requires_two_followers() {
    for following_count in [1, 2] {
        let mobile_children: String = (10..12 + following_count).map(doc).collect();
        let result = plan(
            Side::Desktop,
            project(1, &folder(4, &[doc(12), doc(20)].concat()), "", ""),
            project(1, &folder(4, &mobile_children), "", ""),
            &[11],
        );
        let expected = if following_count == 1 {
            [12, 20, 11]
        } else {
            [11, 12, 20]
        };
        assert_eq!(result.items[&id(4)].children, expected.map(id));
    }
}

#[test]
fn missing_grandparent_keeps_recovered_parent_and_child_together() {
    for grandparent_placed in [true, false] {
        let result = plan(
            Side::Desktop,
            project(
                1,
                &if grandparent_placed {
                    folder(4, "")
                } else {
                    String::new()
                },
                "",
                "",
            ),
            project(1, &folder(4, &folder(5, &doc(6))), "", ""),
            &[5, 6],
        );
        assert_eq!(result.items[&id(5)].children, [id(6)]);
        assert_eq!(result.items[&id(6)].record, RecordSource::Mobile(id(6)));
        if grandparent_placed {
            assert_eq!(result.items[&id(4)].children, [id(5)]);
            assert_eq!(result.roots, [1, 2, 3].map(id));
        } else {
            let conflicts = result.roots[2];
            let group = result.items[&conflicts].children[0];
            assert_eq!(result.items[&group].children, [id(5)]);
            assert!(!result.items.contains_key(&id(4)));
        }
    }
}

#[test]
fn conflict_location_and_untracked_payloads_have_distinct_identities() {
    let result = plan(
        Side::Desktop,
        project(1, "", "", ""),
        project(1, &folder(4, &item(5, "Text", "Mobile title", "")), "", ""),
        &[5, 6, 7],
    );
    let conflicts = result.roots[2];
    assert_eq!(result.roots, [id(1), id(2), conflicts, id(3)]);
    assert_eq!(result.items[&conflicts].record, RecordSource::Conflicts);
    let date = result.items[&conflicts].children[0];
    assert_eq!(
        result.items[&date].record,
        RecordSource::ConflictDate(DATE.to_owned())
    );
    let recovered = &result.items[&date].children;
    assert_eq!(recovered.len(), 3);
    assert_eq!(recovered[0], id(5));
    assert_eq!(result.items[&id(5)].record, RecordSource::Mobile(id(5)));
    for (index, uuid) in recovered.iter().copied().enumerate().skip(1) {
        assert_ne!(uuid, id(6));
        assert_ne!(uuid, id(7));
        assert_eq!(result.items[&uuid].record, RecordSource::Untracked);
        assert_eq!(
            result.items[&uuid].payload,
            PayloadSource::Incoming(id(index as u128 + 5))
        );
    }
}

#[test]
fn desktop_record_recovery_reuses_first_matching_group_and_nests_children() {
    let existing = [
        item(7, "Text", "Conflicts", ""),
        item(8, "Folder", "Conflicts", &item(9, "Folder", DATE, &doc(10))),
        item(11, "Folder", "Conflicts", &item(12, "Folder", DATE, "")),
    ]
    .concat();
    let result = plan(
        Side::Mobile,
        project(1, &folder(4, &doc(5)), "", ""),
        project(6, "", "", &existing),
        &[],
    );
    assert_eq!(result.items[&id(8)].children, [id(9)]);
    assert_eq!(result.items[&id(9)].children, [id(10), id(4)]);
    assert!(result.items[&id(12)].children.is_empty());
    assert_eq!(result.items[&id(4)].children, [id(5)]);
    assert_eq!(result.items[&id(5)].payload, PayloadSource::Desktop(id(5)));
    assert_eq!(result.obsolete_desktop, HashSet::from([id(1)]));
}

#[test]
fn incoming_and_desktop_payloads_recover_separately_when_both_placements_fail() {
    let result = plan(
        Side::Mobile,
        project(1, &item(4, "Text", "Desktop title", ""), "", ""),
        project(6, "", "", ""),
        &[4],
    );
    let conflicts = result.roots[2];
    let date = result.items[&conflicts].children[0];
    let recovered = &result.items[&date].children;
    assert_eq!(recovered.len(), 2);
    assert_ne!(recovered[0], id(4));
    assert_eq!(recovered[1], id(4));
    assert_eq!(
        result.items[&recovered[0]].record,
        RecordSource::Desktop(id(4))
    );
    assert_eq!(
        result.items[&recovered[0]].payload,
        PayloadSource::Incoming(id(4))
    );
    assert_eq!(result.items[&id(4)].payload, PayloadSource::Desktop(id(4)));
    assert_eq!(result.obsolete_desktop, HashSet::from([id(1)]));
}

#[test]
fn mobile_trash_promotes_children_and_keeps_desktop_matches_and_empty_directories() {
    let mobile_trash = [
        doc(10),
        folder(11, &[doc(12), folder(13, &doc(14))].concat()),
        doc(15),
    ]
    .concat();
    let result = plan(
        Side::Mobile,
        project(1, "", &doc(15), ""),
        project(1, "", &mobile_trash, ""),
        &[10, 12, 14],
    );
    assert_eq!(result.items[&id(3)].children, [10, 12, 14, 15].map(id));
    assert!(!result.items.contains_key(&id(11)));
    assert!(!result.items.contains_key(&id(13)));
    assert_eq!(result.items[&id(15)].payload, PayloadSource::Shared(id(15)));
    assert_eq!(
        result.items[&id(14)].payload,
        PayloadSource::Incoming(id(14))
    );
}

#[test]
fn fallback_placement_preserves_first_and_later_positions_and_root_items() {
    let result = plan(
        Side::Desktop,
        project(1, &folder(4, &doc(20)), "", ""),
        project(
            1,
            &folder(4, &[doc(6), doc(7), doc(8)].concat()),
            "",
            &doc(9),
        ),
        &[6, 8, 9],
    );
    assert_eq!(result.items[&id(4)].children, [6, 20, 8].map(id));
    assert_eq!(result.roots, [1, 2, 3, 9].map(id));
}

#[test]
fn content_copies_share_the_group_with_unique_recovery() {
    let desktop_xml = project(1, &doc(4), "", "");
    let mobile_xml = project(1, &[doc(4), folder(5, &doc(6))].concat(), "", "");
    let desktop_doc = Document::parse(&desktop_xml).unwrap();
    let mobile_doc = Document::parse(&mobile_xml).unwrap();
    let desktop = Hierarchy::read(desktop_doc.root_element()).unwrap();
    let mobile = Hierarchy::read(mobile_doc.root_element()).unwrap();
    let mut result = reconcile(
        Side::Desktop,
        &desktop,
        &mobile,
        &HashSet::from([id(6)]),
        DATE,
    );
    let copy = result.append_conflict_copy(
        &desktop,
        &mobile,
        RecordSource::Mobile(id(4)),
        PayloadSource::Incoming(id(4)),
    );
    let date = result.items[&result.roots[2]].children[0];
    assert_eq!(result.roots.len(), 4);
    assert_eq!(result.items[&date].children, [id(6), copy]);
    assert_eq!(result.items[&copy].record, RecordSource::Mobile(id(4)));
    assert_eq!(result.items[&id(4)].payload, PayloadSource::Shared(id(4)));
}
