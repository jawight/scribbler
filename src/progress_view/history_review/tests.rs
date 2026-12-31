use super::*;
use scribbler::progress::{HistoryTargetUnit, SparseDailyCounts};
use std::{fs, path::PathBuf};

fn record(words: [i64; 2], characters: [i64; 2]) -> SparseDailyCounts {
    SparseDailyCounts {
        draft_words: Some(words[0]),
        elsewhere_words: Some(words[1]),
        draft_characters: Some(characters[0]),
        elsewhere_characters: Some(characters[1]),
        ..SparseDailyCounts::default()
    }
}

fn fixture() -> WritingProgress {
    let mut progress = WritingProgress::default();
    for (date, words, chars, cumulative, target) in [
        ("2025-01-02", [13, 4], [72, 21], None, None),
        (
            "2025-01-04",
            [-4, -1],
            [-17, -8],
            Some([500, 2700]),
            Some((1500, HistoryTargetUnit::Words)),
        ),
        (
            "2025-01-09",
            [0, 0],
            [0, 0],
            Some([500, 2700]),
            Some((200, HistoryTargetUnit::Characters)),
        ),
        ("2025-03-03", [2, -5], [7, -21], Some([502, 2707]), None),
        (
            "2025-03-08",
            [-3, 3],
            [-9, 12],
            Some([499, 2698]),
            Some((2, HistoryTargetUnit::Pages)),
        ),
    ] {
        let row = SparseDailyCounts {
            cumulative_words: cumulative.map(|values| values[0]),
            cumulative_characters: cumulative.map(|values| values[1]),
            session_target: target.map(|(amount, unit)| HistoryTarget { amount, unit }),
            ..record(words, chars)
        };
        progress
            .imported_daily_history
            .insert(date.to_owned(), vec![row]);
    }
    progress
}

fn month_row(rows: &[Row], date: &str) -> Row {
    *rows
        .iter()
        .find(|row| row.id == RowId::Month(parse_date(date).unwrap()))
        .unwrap()
}

fn month_details(row: Row) -> Aggregate {
    let Details::Month(summary) = row.details else {
        panic!("expected month");
    };
    summary
}

#[test]
fn whr_t01_grouping_units_and_project_preferences() {
    let mut progress = fixture();
    let mut review = Review::default();
    let options = progress.history_review;
    assert_eq!(options, HistoryReviewOptions::default());
    let (rows, _) = review.rows(&progress, options);
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[0].id, RowId::Month(parse_date("2025-03-01").unwrap()));
    assert_eq!(rows.iter().filter(|row| row.id.is_month()).count(), 2);

    let mut next = HistoryReviewOptions {
        grouping: HistoryGrouping::MonthsOnly,
        ..options
    };
    review.change_options(&progress, options, next);
    let (rows, _) = review.rows(&progress, next);
    assert_eq!(rows.len(), 2);
    let january = month_row(&rows, "2025-01-01");
    review.selected = Some(january.id);
    let before = next;
    next.statistic = MonthStatistic::Maximum;
    next.unit = HistoryUnit::Characters;
    review.change_options(&progress, before, next);
    let (rows, _) = review.rows(&progress, next);
    assert_eq!(review.selected, Some(january.id));
    assert_eq!(rows[1].counts, [55, 13, 68]);

    progress.history_review = next;
    let saved = serde_json::to_vec(&progress).unwrap();
    let reopened: WritingProgress = serde_json::from_slice(&saved).unwrap();
    assert_eq!(reopened.history_review, next);
    let mut review = Review::default();
    assert_eq!(review.selected, None);
    assert!(!review.ascending);
    assert_eq!(review.column, SortColumn::Date);

    review.selected = Some(january.id);
    next.grouping = HistoryGrouping::DaysOnly;
    review.change_options(&reopened, reopened.history_review, next);
    assert_eq!(review.selected, None);
    let (rows, _) = review.rows(&reopened, next);
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|row| !row.id.is_month()));
    let mut second = fixture();
    second.imported_daily_history.remove("2025-01-02");
    let old_project = serde_json::to_value(second).unwrap();
    assert!(old_project.get("history_review").is_none());
    let second: WritingProgress = serde_json::from_value(old_project).unwrap();
    assert_eq!(second.history_review, HistoryReviewOptions::default());
}

#[test]
fn whr_t02_signed_overall_and_selected_month_statistics() {
    let progress = fixture();
    let review = Review::default();
    let options = progress.history_review;
    let (rows, overall) = review.rows(&progress, options);
    assert_eq!(overall.days, 5);
    assert_eq!(overall.statistics(MonthStatistic::Average), [2, 0, 2]);
    let january = month_details(month_row(&rows, "2025-01-01"));
    assert_eq!(january.days, 3);
    assert_eq!(january.sums(), [9, 3, 12]);
    assert_eq!(january.statistics(MonthStatistic::Average), [3, 1, 4]);
    assert_eq!(january.statistics(MonthStatistic::Minimum), [-4, -1, -5]);
    assert_eq!(january.statistics(MonthStatistic::Maximum), [13, 4, 17]);
    let (rows, overall) = review.rows(
        &progress,
        HistoryReviewOptions {
            unit: HistoryUnit::Characters,
            ..options
        },
    );
    assert_eq!(overall.statistics(MonthStatistic::Average), [11, 1, 11]);
    let march = month_details(month_row(&rows, "2025-03-01"));
    assert_eq!(march.statistics(MonthStatistic::Average), [-1, -5, -6]);
    assert_eq!(march.statistics(MonthStatistic::Minimum), [-9, -21, -14]);
    assert_eq!(march.statistics(MonthStatistic::Maximum), [7, 12, 3]);
}

#[test]
fn whr_t03_sparse_day_details_duplicates_and_sorting() {
    let mut progress = fixture();
    for date in ["2025-01-01", "2025-01-31"] {
        progress
            .imported_daily_history
            .insert(date.into(), vec![SparseDailyCounts::default()]);
    }
    progress
        .imported_daily_history
        .get_mut("2025-01-04")
        .unwrap()
        .push(SparseDailyCounts {
            cumulative_characters: Some(0),
            session_target: Some(HistoryTarget {
                amount: 0,
                unit: HistoryTargetUnit::Characters,
            }),
            ..record([-4, -1], [20, 80])
        });
    let mut review = Review::default();
    let words = progress.history_review;
    let chars = HistoryReviewOptions {
        unit: HistoryUnit::Characters,
        ..words
    };
    let january_four = parse_date("2025-01-04").unwrap();
    for (options, cumulative_expected) in
        [(words, [Some(500), None]), (chars, [Some(2700), Some(0)])]
    {
        let (rows, _) = review.rows(&progress, options);
        let matching: Vec<_> = rows
            .iter()
            .filter(|row| row.id.date() == january_four)
            .collect();
        assert_eq!(matching.len(), 2);
        for (index, row) in matching.into_iter().enumerate() {
            assert_eq!(
                row.id,
                RowId::Day {
                    date: january_four,
                    record: index + 1
                }
            );
            let Details::Day { cumulative, target } = row.details else {
                panic!("expected day");
            };
            assert_eq!(cumulative, cumulative_expected[index]);
            assert_eq!(target.unwrap().amount, if index == 0 { 1500 } else { 0 });
            let target = display_target(target);
            assert!(if index == 0 {
                target.ends_with(" words")
            } else {
                target == "—"
            });
        }
        let march_eight = rows
            .iter()
            .find(|row| row.id.date() == parse_date("2025-03-08").unwrap())
            .unwrap();
        let Details::Day { target, .. } = march_eight.details else {
            panic!("expected day");
        };
        assert!(display_target(target).ends_with(" pages"));
        assert_eq!(target.unwrap().amount, 2);
    }
    for expected in [
        [
            "2025-03-01",
            "2025-03-08",
            "2025-03-03",
            "2025-01-01",
            "2025-01-31",
            "2025-01-09",
            "2025-01-04",
            "2025-01-04",
            "2025-01-02",
            "2025-01-01",
        ],
        [
            "2025-01-01",
            "2025-01-01",
            "2025-01-02",
            "2025-01-04",
            "2025-01-04",
            "2025-01-09",
            "2025-01-31",
            "2025-03-01",
            "2025-03-03",
            "2025-03-08",
        ],
    ] {
        let (rows, overall) = review.rows(&progress, words);
        assert_eq!(overall.days, 8);
        assert_eq!(
            rows.iter()
                .map(|row| row.id.date().to_string())
                .collect::<Vec<_>>(),
            expected
        );
        for (index, row) in rows.iter().enumerate() {
            if let Some(heading) = rows
                .iter()
                .position(|other| other.id == RowId::Month(month_start(row.id.date())))
            {
                assert!(heading <= index);
            }
        }
        review.sort_by(SortColumn::Date);
    }
    let selected = RowId::Day {
        date: january_four,
        record: 1,
    };
    review.selected = Some(selected);
    for scope in 0..3 {
        for ascending in [false, true] {
            review.sort_by(SortColumn::Counts(scope));
            let (rows, _) = review.rows(&progress, words);
            assert!(rows.windows(2).all(|pair| if ascending {
                pair[0].counts[scope] <= pair[1].counts[scope]
            } else {
                pair[0].counts[scope] >= pair[1].counts[scope]
            }));
            assert_eq!(
                rows.iter()
                    .filter(|row| row.id.date() == january_four)
                    .map(|row| row.id)
                    .next(),
                Some(selected)
            );
            assert_eq!(review.selected, Some(selected));
        }
    }

    let selected = RowId::Day {
        date: january_four,
        record: 2,
    };
    review.selected = Some(selected);
    let (rows, _) = review.rows(&progress, words);
    let index = rows.iter().position(|row| row.id == selected).unwrap();
    let (character_rows, _) = review.rows(&progress, chars);
    assert_ne!(character_rows[index].id, selected);
    review.change_options(&progress, words, chars);
    assert_eq!(review.selected, Some(character_rows[index].id));
}

#[test]
fn whr_t04_empty_review_and_independent_csv_export() {
    let mut empty = WritingProgress::default();
    empty
        .imported_daily_history
        .insert("2025-02-29".into(), vec![record([10, 20], [100, 200])]);
    let mut review = Review::default();
    let (rows, overall) = review.rows(&empty, empty.history_review);
    assert!(rows.is_empty());
    assert_eq!(overall.days, 0);
    assert_eq!(overall.statistics(MonthStatistic::Average), [0; 3]);
    assert_eq!(review.selected, None);
    assert!(!history_csv::has_dated_history(&empty));

    let progress = fixture();
    let daily = history_csv::ExportOptions::default();
    let mut monthly = daily.clone();
    monthly.monthly = true;
    let output = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!(".history-review-test-{}.csv", uuid::Uuid::new_v4()));
    let save = |history, options| {
        history_csv::save("Fixture", history, options, |_| Some(output.clone())).unwrap();
        let bytes = fs::read(&output).unwrap();
        fs::remove_file(&output).unwrap();
        bytes
    };
    let before_daily = save(&progress, &daily);
    let before_monthly = save(&progress, &monthly);

    let mut edited = progress.clone();
    edited.history_review.grouping = HistoryGrouping::MonthsOnly;
    edited.history_review.unit = HistoryUnit::Characters;
    review.change_options(&edited, progress.history_review, edited.history_review);
    review.sort_by(SortColumn::Counts(2));
    let (rows, _) = review.rows(&edited, edited.history_review);
    review.selected = Some(rows[0].id);
    assert!(review.selected.unwrap().is_month());
    assert_eq!(before_daily, save(&edited, &daily));
    assert_eq!(before_monthly, save(&edited, &monthly));
    assert_eq!(edited.daily_history, progress.daily_history);
    assert_eq!(
        edited.imported_daily_history,
        progress.imported_daily_history
    );
    let daily = String::from_utf8(before_daily).unwrap();
    assert!(
        daily.starts_with("Date,Draft Words,Elsewhere Words,Total Words,Cumulative Draft Words")
    );
    let rows: Vec<_> = daily.lines().skip(1).collect();
    assert_eq!(rows.len(), 5);
    for (row, expected) in rows.into_iter().zip([
        ",13,4,17,0,",
        ",-4,-1,-5,500,",
        ",0,0,0,500,",
        ",2,-5,-3,502,",
        ",-3,3,0,499,",
    ]) {
        assert!(row.contains(expected));
    }
    let monthly = String::from_utf8(before_monthly).unwrap();
    let rows: Vec<_> = monthly.lines().collect();
    assert!(rows[0].starts_with("Date,Writing Days,Draft Words,"));
    assert!(rows[1].starts_with("01/2025,3,9,"));
    assert!(rows[2].starts_with("03/2025,2,-1,"));
}
