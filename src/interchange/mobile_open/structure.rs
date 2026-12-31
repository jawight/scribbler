use std::collections::{HashMap, HashSet};

use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BaseHierarchy {
    Desktop,
    Mobile,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BinderItem {
    pub(super) id: Uuid,
    pub(super) depth: usize,
}

pub(super) struct Candidate<'a> {
    /// Binder items in preorder, including the mandatory roots.
    pub(super) items: &'a [BinderItem],
    /// One entry per identity with a top-level item data directory on this side.
    /// Resolve legacy numeric document names to stable identities before collecting.
    pub(super) data_directories: &'a HashSet<Uuid>,
}

pub(super) fn select_base(
    desktop: Candidate<'_>,
    mobile: Candidate<'_>,
    mobile_trash: Option<Uuid>,
    reference: Option<&[u8]>,
) -> BaseHierarchy {
    let desktop_positions = positions(desktop.items);
    let mut trash_depth = None;
    for item in mobile.items {
        if trash_depth.is_some_and(|depth| item.depth <= depth) {
            trash_depth = None;
        }
        if trash_depth.is_none()
            && !desktop_positions.contains_key(&item.id)
            && !mobile.data_directories.contains(&item.id)
        {
            return BaseHierarchy::Desktop;
        }
        if Some(item.id) == mobile_trash {
            trash_depth = Some(item.depth);
        }
    }

    let mobile_positions = positions(mobile.items);
    if let Some(reference) = reference.and_then(parse_reference) {
        if reference.compare_order {
            let desktop_score = sequence_score(&reference.items, &desktop_positions);
            let mobile_score = sequence_score(&reference.items, &mobile_positions);
            if desktop_score != mobile_score {
                return choose_mobile_if(mobile_score < desktop_score);
            }
        }
        let desktop_score = depth_changes(&reference.items, &desktop_positions);
        let mobile_score = depth_changes(&reference.items, &mobile_positions);
        if desktop_score != mobile_score {
            return choose_mobile_if(mobile_score > desktop_score);
        }
    }

    if desktop_positions
        .keys()
        .all(|id| mobile_positions.contains_key(id))
    {
        return BaseHierarchy::Mobile;
    }
    let directory_score = |candidate: &Positions| {
        desktop
            .data_directories
            .iter()
            .chain(mobile.data_directories)
            .filter(|id| candidate.contains_key(id))
            .count()
    };
    choose_mobile_if(directory_score(&mobile_positions) >= directory_score(&desktop_positions))
}

fn choose_mobile_if(mobile: bool) -> BaseHierarchy {
    if mobile {
        BaseHierarchy::Mobile
    } else {
        BaseHierarchy::Desktop
    }
}

type Positions = HashMap<Uuid, (usize, usize)>;

fn positions(items: &[BinderItem]) -> Positions {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| (item.id, (index, item.depth)))
        .collect()
}

struct Reference {
    items: Vec<BinderItem>,
    compare_order: bool,
}

fn parse_reference(bytes: &[u8]) -> Option<Reference> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut identities = HashSet::new();
    let mut items = Vec::new();
    for line in text.lines() {
        let entry = line.trim_start_matches('\t');
        let depth = line.len() - entry.len();
        let id = match entry.split_once('[') {
            Some((id, suffix)) => {
                let timestamp = suffix.strip_suffix(']')?;
                if timestamp.trim().is_empty() || timestamp.contains(['[', ']']) {
                    return None;
                }
                id.trim_end()
            }
            None => entry,
        };
        let id = Uuid::parse_str(id).ok()?;
        if !identities.insert(id) {
            return None;
        }
        items.push(BinderItem { id, depth });
    }
    (!items.is_empty()).then_some(Reference {
        items,
        compare_order: text.split('\n').nth(3).is_some(),
    })
}

fn sequence_score(reference: &[BinderItem], candidate: &Positions) -> (usize, usize) {
    let mut members = 0;
    let mut ordered_runs = 0;
    let mut previous_start = None;
    let mut run = None;

    for position in reference
        .iter()
        .map(|item| candidate.get(&item.id).map(|&(position, _)| position))
        .chain(std::iter::once(None))
    {
        if let Some((start, length)) = run {
            if position == Some(start + length) {
                run = Some((start, length + 1));
                continue;
            }
            if length >= 2 {
                members += length;
                ordered_runs += usize::from(previous_start.is_none_or(|previous| start > previous));
                previous_start = Some(start);
            }
        }
        run = position.map(|start| (start, 1));
    }
    (members, ordered_runs)
}

fn depth_changes(reference: &[BinderItem], candidate: &Positions) -> usize {
    reference
        .iter()
        .filter(|item| {
            candidate
                .get(&item.id)
                .is_some_and(|&(_, depth)| depth != item.depth)
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(letter: char) -> Uuid {
        Uuid::from_u128(letter as u128)
    }

    fn items(letters: &str) -> Vec<BinderItem> {
        letters
            .chars()
            .map(|letter| BinderItem {
                id: id(letter),
                depth: 0,
            })
            .collect()
    }

    fn directories(letters: &str) -> HashSet<Uuid> {
        letters.chars().map(id).collect()
    }

    fn reference(letters: &str) -> String {
        letters
            .chars()
            .map(|letter| format!("{}\n", id(letter)))
            .collect()
    }

    fn select(
        desktop: &[BinderItem],
        mobile: &[BinderItem],
        data: (&str, &str),
        trash: Option<char>,
        reference: Option<&[u8]>,
    ) -> BaseHierarchy {
        select_base(
            Candidate {
                items: desktop,
                data_directories: &directories(data.0),
            },
            Candidate {
                items: mobile,
                data_directories: &directories(data.1),
            },
            trash.map(id),
            reference,
        )
    }

    #[test]
    fn mdh_01_readiness_requires_data_for_new_items_outside_trash() {
        let mut desktop = items("ABTX");
        desktop[3].depth = 1;
        let mut mobile = items("CBATX");
        mobile[4].depth = 1;
        assert_eq!(
            select(&desktop, &mobile, ("", "C"), Some('T'), None),
            BaseHierarchy::Mobile
        );
        assert_eq!(
            select(&desktop, &mobile, ("", ""), Some('T'), None),
            BaseHierarchy::Desktop
        );

        let mut nested = items("BATXC");
        nested[3].depth = 1;
        nested[4].depth = 2;
        assert_eq!(
            select(&desktop, &nested, ("", ""), Some('T'), None),
            BaseHierarchy::Mobile
        );
        nested[4].depth = 0;
        assert_eq!(
            select(&desktop, &nested, ("", ""), Some('T'), None),
            BaseHierarchy::Desktop
        );
    }

    #[test]
    fn mdh_02_fewer_run_members_win() {
        let saved = reference("ABCDEF");
        let desktop = items("ABCDEF");
        let mobile = items("ABDECF");
        let parsed = parse_reference(saved.as_bytes()).unwrap();
        assert_eq!(sequence_score(&parsed.items, &positions(&desktop)), (6, 1));
        assert_eq!(sequence_score(&parsed.items, &positions(&mobile)), (4, 2));
        assert_eq!(
            select(&desktop, &mobile, ("", ""), None, Some(saved.as_bytes())),
            BaseHierarchy::Mobile
        );
    }

    #[test]
    fn mdh_03_fewer_ordered_runs_win_on_member_tie() {
        let saved = reference("ABCDEF");
        let desktop = items("CDABEF");
        let mobile = items("EFCDAB");
        let parsed = parse_reference(saved.as_bytes()).unwrap();
        assert_eq!(sequence_score(&parsed.items, &positions(&desktop)), (6, 2));
        assert_eq!(sequence_score(&parsed.items, &positions(&mobile)), (6, 1));
        assert_eq!(
            select(&desktop, &mobile, ("", ""), None, Some(saved.as_bytes())),
            BaseHierarchy::Mobile
        );
        assert_eq!(
            select(&mobile, &desktop, ("", ""), None, Some(saved.as_bytes())),
            BaseHierarchy::Desktop
        );
    }

    #[test]
    fn mdh_04_more_depth_changes_win_after_tie_or_with_short_reference() {
        let desktop = items("ABCD");
        let mut mobile = items("ABCD");
        mobile[1].depth = 1;
        for saved in [reference("ABCD"), reference("AB")] {
            assert_eq!(
                select(&desktop, &mobile, ("", ""), None, Some(saved.as_bytes())),
                BaseHierarchy::Mobile
            );
            assert_eq!(
                select(&mobile, &desktop, ("", ""), None, Some(saved.as_bytes())),
                BaseHierarchy::Desktop
            );
        }
        let names = ["ABC", "ACB"];
        let mut before = items(names[0]);
        let mut after = items(names[1]);
        before[1].depth = 1;
        after[2].depth = 1;
        assert_eq!(depth_changes(&before, &positions(&after)), 0);
        let mut changed = items("AB");
        changed[1].depth = 3;
        assert_eq!(depth_changes(&before, &positions(&changed)), 1);
    }

    #[test]
    fn mdh_05_matching_directories_count_per_side_and_tie_favors_mobile() {
        let desktop = items("ABDE");
        let mobile = items("ABC");
        assert_eq!(
            select(&desktop, &mobile, ("ADEX", "AC"), None, None),
            BaseHierarchy::Desktop
        );
        assert_eq!(
            select(&desktop, &mobile, ("ADX", "AC"), None, None),
            BaseHierarchy::Mobile
        );
    }

    #[test]
    fn mdh_06_mobile_containment_favors_mobile_without_reference() {
        assert_eq!(
            select(
                &items("ABCDEFG"),
                &items("GFEDCBA"),
                ("ABCDEFGX", ""),
                None,
                None
            ),
            BaseHierarchy::Mobile
        );
    }

    #[test]
    fn unreadable_reference_uses_fallback() {
        let desktop = items("ABDE");
        let mobile = items("ABC");
        let unmatched_bracket = format!("{} [unfinished", id('B'));
        let duplicate = reference("AA");
        for bytes in [
            b"".as_slice(),
            b"\xff",
            b"invalid",
            unmatched_bracket.as_bytes(),
            duplicate.as_bytes(),
        ] {
            assert!(parse_reference(bytes).is_none());
            assert_eq!(
                select(&desktop, &mobile, ("ADE", "AC"), None, Some(bytes)),
                BaseHierarchy::Desktop
            );
        }
    }

    #[test]
    fn bracketed_timestamps_leave_order_and_tab_depth_intact() {
        let saved = format!(
            "{} [2025-03-04 10:12:00]\r\n\t{}[2024-09-10]\r\n",
            id('A'),
            id('B')
        );
        let parsed = parse_reference(saved.as_bytes()).unwrap();
        assert_eq!(parsed.items.len(), 2);
        assert_eq!((parsed.items[0].id, parsed.items[0].depth), (id('A'), 0));
        assert_eq!((parsed.items[1].id, parsed.items[1].depth), (id('B'), 1));
    }

    #[test]
    fn terminal_line_feed_counts_toward_order_comparison_threshold() {
        let saved = reference("ABC");
        let mut desktop = items("ABC");
        desktop[1].depth = 1;
        let mobile = items("ACB");
        assert_eq!(
            select(&desktop, &mobile, ("", ""), None, Some(saved.as_bytes())),
            BaseHierarchy::Mobile
        );
        assert_eq!(
            select(
                &desktop,
                &mobile,
                ("", ""),
                None,
                Some(saved.trim_end_matches('\n').as_bytes()),
            ),
            BaseHierarchy::Desktop
        );
    }

    #[test]
    fn missing_and_gapped_identities_split_runs() {
        let saved = items("ABCDEFGH");
        assert_eq!(
            sequence_score(&saved, &positions(&items("ABXEFCG"))),
            (4, 2)
        );
    }
}
