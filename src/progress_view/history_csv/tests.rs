use super::*;
use crate::Workspace;
use scribbler::progress::Counts;
use std::{fs, path::Path};
use uuid::Uuid;

fn history<const N: usize>(rows: [(String, DailyCounts); N]) -> WritingProgress {
    let mut progress = WritingProgress::new();
    progress.daily_history.extend(rows);
    progress
}

fn day(
    draft_words: i64,
    elsewhere_words: i64,
    draft_chars: i64,
    elsewhere_chars: i64,
) -> DailyCounts {
    DailyCounts {
        draft: Counts {
            words: draft_words,
            characters: draft_chars,
        },
        elsewhere: Counts {
            words: elsewhere_words,
            characters: elsewhere_chars,
        },
        ..Default::default()
    }
}

#[test]
fn whc_t01_daily_fields_and_chronological_output() {
    let legacy = serde_json::from_str::<DailyCounts>(
        r#"{"draft":{"words":13,"characters":72},"elsewhere":{"words":4,"characters":21}}"#,
    )
    .unwrap();
    let history = history([
        (
            "2025-01-04".into(),
            DailyCounts {
                cumulative_draft: Some(Counts {
                    words: 500,
                    characters: 2700,
                }),
                session_target: Some(HistoryTarget {
                    amount: 1500,
                    unit: HistoryTargetUnit::Words,
                }),
                ..day(-4, -1, -17, -8)
            },
        ),
        ("2025-01-02".into(), legacy),
        ("".into(), day(100, 100, 100, 100)),
    ]);
    assert_eq!(
        history.daily_history.iter().next_back().unwrap().0,
        "2025-01-04"
    );
    let locale = Locale::new(Some("en_US"));
    let csv = render(&history, &ExportOptions::default(), &locale);
    assert_eq!(
        csv.as_bytes(),
        concat!(
            "Date,Draft Words,Elsewhere Words,Total Words,Cumulative Draft Words,",
            "Draft Characters,Elsewhere Characters,Total Characters,Cumulative Draft Characters,Session Target\n",
            "1/2/25,13,4,17,0,72,21,93,0,-\n",
            "1/4/25,-4,-1,-5,500,-17,-8,-25,2700,\"1,500 words\""
        ).as_bytes(),
    );
    assert_eq!(
        locale.target(HistoryTarget {
            amount: 1,
            unit: HistoryTargetUnit::Pages
        }),
        "1 page"
    );
    assert_eq!(
        locale.target(HistoryTarget {
            amount: 1500,
            unit: HistoryTargetUnit::Characters
        }),
        "1,500 characters"
    );
    let mut escaped = String::new();
    append_row(&mut escaped, &["Å, \"test\"\ntext\r".into()]);
    assert_eq!(escaped, "\"Å, \"\"test\"\"\ntext\r\"");
}

#[test]
fn whc_t02_monthly_signed_summaries() {
    let history = history([
        ("2025-01-02".into(), day(13, 4, 72, 21)),
        ("2025-01-04".into(), day(-4, -1, -17, -8)),
        ("2025-01-09".into(), DailyCounts::default()),
        ("2025-03-03".into(), day(2, -5, 7, -15)),
        ("2025-03-08".into(), day(-3, 3, -13, 8)),
    ]);
    let mut options = ExportOptions {
        monthly: true,
        ..Default::default()
    };
    let locale = Locale::new(Some("en_US"));
    assert_eq!(
        render(&history, &options, &locale),
        concat!(
            "Date,Writing Days,Draft Words,Draft Words Average,Draft Words Minimum,Draft Words Maximum,",
            "Elsewhere Words,Elsewhere Words Average,Elsewhere Words Minimum,Elsewhere Words Maximum,",
            "Total Words,Total Words Average,Total Words Minimum,Total Words Maximum,",
            "Draft Characters,Draft Characters Average,Draft Characters Minimum,Draft Characters Maximum,",
            "Elsewhere Characters,Elsewhere Characters Average,Elsewhere Characters Minimum,Elsewhere Characters Maximum,",
            "Total Characters,Total Characters Average,Total Characters Minimum,Total Characters Maximum\n",
            "01/2025,3,9,3,-4,13,3,1,-1,4,12,4,-5,17,55,18,-17,72,13,4,-8,21,68,23,-25,93\n",
            "03/2025,2,-1,-1,-3,2,-2,-1,-5,3,-3,-2,-3,0,-6,-3,-13,7,-7,-4,-15,8,-13,-7,-8,-5"
        )
    );
    options.monthly_fields = [[false; 3], [false, true, false]];
    options.monthly_statistics = [true, false, true];
    assert_eq!(
        render(&history, &options, &locale),
        "Date,Writing Days,Characters,Characters Average,Characters Maximum\n01/2025,3,13,4,21\n03/2025,2,-7,-4,8"
    );
}

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-history-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn whc_t03_minimal_output_and_empty_history() {
    let directory = TestDirectory::new();
    let history = history([("2025-01-02".into(), DailyCounts::default())]);
    let mut options = ExportOptions {
        monthly: false,
        daily_fields: [[false; 4]; 2],
        session_target: false,
        monthly_fields: [[false; 3]; 2],
        monthly_statistics: [false; 3],
        writing_days: false,
    };
    let daily = directory.path().join("daily.csv");
    let monthly = directory.path().join("monthly.csv");
    save("Project", &history, &options, |_| Some(daily.clone())).unwrap();
    options.monthly = true;
    save("Project", &history, &options, |_| Some(monthly.clone())).unwrap();
    let date = Date::from_calendar_date(2025, time::Month::January, 2).unwrap();
    assert_eq!(
        fs::read_to_string(daily).unwrap(),
        format!("Date\n{}", Locale::new(None).date(date))
    );
    assert_eq!(fs::read_to_string(monthly).unwrap(), "Date\n01/2025");
    save("Empty", &WritingProgress::new(), &options, |_| {
        panic!("empty history offered a destination")
    })
    .unwrap();
}

#[test]
fn whc_t04_cancel_and_failed_save() {
    let directory = TestDirectory::new();
    let progress = history([("2025-01-02".into(), DailyCounts::default())]);
    let mut workspace = Workspace::blank();
    workspace.project.title = "Project".into();
    workspace.project.targets = Some(progress.clone());
    let options = ExportOptions::default();
    let output = directory.path().join("exact-name.other");
    workspace.save_writing_history(&progress, &options, |suggestion| {
        assert_eq!(suggestion, "Project Writing History.csv");
        None
    });
    assert!(!output.exists());
    assert!(fs::read_dir(directory.path()).unwrap().next().is_none());
    assert!(workspace.problem.is_none());

    let locked = directory.path().join("locked");
    fs::create_dir(&locked).unwrap();
    let existing = locked.join("existing.csv");
    fs::write(&existing, "existing file").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let previous = fs::metadata(&locked).unwrap().permissions();
        workspace.save_writing_history(&progress, &options, |_| {
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
            Some(existing.clone())
        });
        fs::set_permissions(&locked, previous).unwrap();
    }
    #[cfg(not(unix))]
    workspace.save_writing_history(&progress, &options, |_| Some(locked.clone()));

    assert_eq!(fs::read_to_string(existing).unwrap(), "existing file");
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .starts_with("Could not export Writing History.")
    );
    workspace.save_writing_history(&progress, &options, |_| Some(output.clone()));
    assert!(workspace.problem.is_none());
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        render(&progress, &options, &Locale::new(None))
    );
    assert_eq!(workspace.project.targets, Some(progress));
}
