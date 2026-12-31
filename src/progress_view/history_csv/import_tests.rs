use super::*;
use crate::Workspace;
use scribbler::{
    interchange::import_scrivener_with_warnings,
    progress::{Counts, Goal, ResetPolicy, Scope, SparseDailyCounts},
    project::Project,
};
use std::{fs, path::Path, time::SystemTime};
use time::{
    OffsetDateTime, UtcOffset,
    macros::{datetime, offset},
};
use uuid::Uuid;

const TARGETS: &str = r#"
<ProjectTargets Notify="Yes">
  <DraftTarget Type="Pages" CountIncludedOnly="Yes" CurrentCompileGroupOnly="No"
    Deadline="2028-03-14 12:00:00 -0600" IgnoreDeadline="Yes"
    ShowOverrun="Yes" Buffer="2">34</DraftTarget>
  <SessionTarget Type="Characters" CountDraftOnly="No" AllowNegatives="Yes"
    NextResetDate="2028-03-13 05:30:00 -0600" ResetType="Never" ResetTime="05:30"
    DeterminedFromDeadline="Yes" WritingDays="2-4, 6"
    CanWriteOnDeadlineDate="No">260</SessionTarget>
  <PreviousSession Words="-3" Characters="18" Date="2028-03-12 10:00:00 -0600"/>
</ProjectTargets>
"#;

const DAYS: &str = r#"<WritingHistory>
  <Day dwc="-2" dcc="-9" s="55">2028-03-10</Day>
  <Day dwc="2" dtwc="0" dtcc="0" s="220" st="C">2028-03-11</Day>
  <Day dwc="3" dcc="12" dtwc="25452" dtcc="145695">2028-03-12</Day>
  <Day dwc="9" dtwc="0" s="2" st="p">2028-03-12</Day>
</WritingHistory>"#;

fn recent(date: &str, counts: &str) -> String {
    format!(r#"<RecentWritingHistory Date="{date}">{counts}</RecentWritingHistory>"#)
}

struct Package {
    root: PathBuf,
    sources: Vec<(PathBuf, Vec<u8>)>,
    document: Uuid,
}

impl Package {
    fn new(targets: &str, recent: &str, history: Option<&str>) -> Self {
        let root = std::env::temp_dir().join(format!("scribbler-wth-{}", Uuid::new_v4()));
        let [draft, research, trash, document] = std::array::from_fn::<_, 4, _>(|_| Uuid::new_v4());
        let data = root.join("Files/Data").join(document.to_string());
        fs::create_dir_all(&data).unwrap();
        let manifest = format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
            <BinderItem UUID="{draft}" Type="DraftFolder"><Title>Draft</Title><Children>
            <BinderItem UUID="{document}" Type="Text"><Title>A good page</Title></BinderItem>
            </Children></BinderItem>
            <BinderItem UUID="{research}" Type="ResearchFolder"><Title>Research</Title></BinderItem>
            <BinderItem UUID="{trash}" Type="TrashFolder"><Title>Trash</Title></BinderItem>
            </Binder>{targets}{recent}</ScrivenerProject>"#
        );
        let mut sources = vec![
            (root.join("Example.scrivx"), manifest.into_bytes()),
            (data.join("synopsis.txt"), b"Good synopsis".to_vec()),
        ];
        #[cfg(target_os = "macos")]
        sources.push((
            data.join("content.rtf"),
            br"{\rtf1\ansi Good text.}".to_vec(),
        ));
        if let Some(history) = history {
            sources.push((
                root.join("Files/writing.history"),
                history.as_bytes().to_vec(),
            ));
        }
        for (path, bytes) in &sources {
            fs::write(path, bytes).unwrap();
        }
        Self {
            root,
            sources,
            document,
        }
    }

    fn native_path(&self) -> PathBuf {
        self.root.join("Converted.scbr")
    }

    fn stage(&self) -> scribbler::interchange::ScrivenerImport {
        import_scrivener_with_warnings(&self.root).unwrap()
    }

    fn round_trip(&self, project: &Project) -> Project {
        let path = self.native_path();
        project.write(&path).unwrap();
        Project::read(path).unwrap()
    }

    fn check_source(&self) {
        for (path, bytes) in &self.sources {
            assert_eq!(fs::read(path).unwrap(), *bytes, "{}", path.display());
        }
    }

    fn check_content(&self, project: &Project) {
        let document = project.get(self.document).unwrap();
        assert_eq!(document.synopsis.as_deref(), Some("Good synopsis"));
        #[cfg(target_os = "macos")]
        assert_eq!(document.text, "Good text.");
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn wth_t01_goals_history_conversion_save_and_group_import() {
    let source = Package::new(TARGETS, "", Some(DAYS));
    let staged = source.stage();
    assert!(staged.warnings.is_empty());
    assert!(
        staged
            .project
            .targets
            .as_ref()
            .unwrap()
            .target_options
            .determined_from_deadline
    );
    assert_eq!(
        staged.project.targets.unwrap().current_session.counts,
        Counts::default()
    );

    let mut workspace = Workspace::blank();
    workspace.convert_external_project(&source.root);
    assert!(workspace.problem.is_none());
    assert!(workspace.path.is_none());
    source.check_content(&workspace.project);
    let path = source.native_path();
    assert!(workspace.save_project_at(path.clone(), false, false));
    let saved = Project::read(&path).unwrap();
    assert_eq!(saved.targets, workspace.project.targets);
    assert!(workspace.open_saved(saved, path));

    let progress = workspace.project.targets.as_ref().unwrap();
    assert_eq!(
        progress.writing_goal,
        Some(Goal {
            amount: 34,
            unit: Unit::Pages
        })
    );
    assert_eq!(
        progress.session_goal,
        Some(Goal {
            amount: 260,
            unit: Unit::Characters
        })
    );
    assert_eq!(progress.scope, Scope::IncludedWriting);
    assert!(progress.count_anywhere);
    assert!(progress.allows_negatives());
    let options = &progress.target_options;
    assert!(options.notify);
    assert!(!options.current_compile_group_only);
    assert!(!options.deadline_enabled);
    assert_eq!(
        options.deadline.as_deref(),
        Some("2028-03-14 12:00:00 -0600")
    );
    assert!(options.show_overrun);
    assert_eq!(options.overrun, 2);
    assert!(!options.determined_from_deadline);
    assert!(!options.can_write_on_deadline_date);
    assert_eq!(options.writing_days.as_deref(), Some(&[2, 3, 4, 6][..]));
    assert_eq!(
        progress
            .imported_session
            .as_ref()
            .unwrap()
            .next_reset
            .as_deref(),
        Some("2028-03-13 05:30:00 -0600")
    );
    let history = &progress.imported_daily_history;
    let missing_pair = &history["2028-03-10"][0];
    assert_eq!(missing_pair.draft_words, Some(-2));
    assert_eq!(
        (
            missing_pair.cumulative_words,
            missing_pair.cumulative_characters
        ),
        (None, None)
    );
    let zero_pair = &history["2028-03-11"][0];
    assert_eq!(
        (zero_pair.cumulative_words, zero_pair.cumulative_characters),
        (Some(0), Some(0))
    );
    let totals = &history["2028-03-12"][0];
    assert_eq!(
        (totals.cumulative_words, totals.cumulative_characters),
        (Some(25452), Some(145695))
    );

    let mut destination = Project::new("Destination");
    let mut existing = WritingProgress::new();
    existing.writing_goal = Some(Goal {
        amount: 14,
        unit: Unit::Words,
    });
    existing
        .daily_history
        .insert("2027-01-01".into(), DailyCounts::default());
    destination.targets = Some(existing.clone());
    destination.import_project(&workspace.project).unwrap();
    assert_eq!(destination.targets, Some(existing));
    source.check_source();

    let targets = TARGETS
        .replace("2-4, 6", "")
        .replace("Type=\"Pages\"", "Type=\"Unknown\"");
    let empty = Package::new(&targets, "", None)
        .stage()
        .project
        .targets
        .unwrap();
    assert_eq!(empty.target_options.writing_days, Some(vec![]));
    assert_eq!(empty.writing_goal.unwrap().unit, Unit::Words);
}

#[test]
fn wth_t02_snapshot_reconciliation_and_csv() {
    let targets = TARGETS.replace(
        "Words=\"-3\" Characters=\"18\"",
        "Words=\"8\" Characters=\"63\"",
    );
    let cases = [
        (
            "2028-03-12",
            "<DraftWordCount>4</DraftWordCount><DraftCharCount>20</DraftCharCount><OtherCharCount>-3</OtherCharCount>",
            Some([Some(4), Some(20), Some(0), Some(-3)]),
            false,
        ),
        (
            "2028-03-12",
            "<DraftWordCount>9</DraftWordCount>",
            Some([Some(9), None, None, None]),
            false,
        ),
        ("2028-03-12", "", Some([Some(0); 4]), false),
        (
            "2028-03-13",
            "<OtherWordCount>5</OtherWordCount>",
            Some([Some(9), None, None, None]),
            true,
        ),
        ("2028-03-13", "", Some([Some(9), None, None, None]), false),
    ];
    for (date, counts, expected, added) in cases {
        let source = Package::new(
            &targets,
            &recent(&format!("{date} 23:45:00 -1100"), counts),
            Some(DAYS),
        );
        let staged = source.stage();
        assert!(staged.warnings.is_empty());
        let progress = source.round_trip(&staged.project).targets.unwrap();
        let history = &progress.imported_daily_history;
        assert_eq!(history.contains_key("2028-03-13"), added);
        if added {
            assert_eq!(history["2028-03-13"][0].elsewhere_words, Some(5));
        }
        let duplicates = &history["2028-03-12"];
        assert_eq!(duplicates.len(), 2);
        assert_eq!(duplicates[0].draft_words, Some(3));
        let last = &duplicates[1];
        assert_eq!(
            [
                last.draft_words,
                last.draft_characters,
                last.elsewhere_words,
                last.elsewhere_characters
            ],
            expected.unwrap()
        );
        assert_eq!(last.cumulative_words, Some(0));
        assert_eq!(last.cumulative_characters, None);
        assert_eq!(
            last.session_target,
            Some(HistoryTarget {
                amount: 2,
                unit: HistoryTargetUnit::Pages
            })
        );
        let prior = progress
            .imported_session
            .as_ref()
            .unwrap()
            .prior
            .as_ref()
            .unwrap();
        assert_eq!((prior.words, prior.characters), (Some(8), Some(63)));

        let csv = render(
            &progress,
            &ExportOptions::default(),
            &Locale::new(Some("en_US")),
        );
        let lines: Vec<_> = csv.lines().collect();
        assert!(lines[1].ends_with(",55 words"));
        assert!(lines[2].ends_with(",220 characters"));
        assert!(lines[3].starts_with("3/12/28,3,"));
        assert!(lines[4].starts_with("3/12/28,"));
        assert!(lines[4].ends_with(",2 pages"));
        assert_eq!(lines.len(), if added { 6 } else { 5 });
        source.check_source();
    }
}

fn mountain(instant: OffsetDateTime) -> UtcOffset {
    if instant >= datetime!(2024-03-10 09:00 UTC) && instant < datetime!(2024-11-03 08:00 UTC) {
        offset!(-6)
    } else {
        offset!(-7)
    }
}

#[test]
fn wth_t03_first_open_reset_policy_and_native_reopen() {
    let cases = [
        (
            "Never",
            Some("05:30"),
            datetime!(2024-03-11 11:30 UTC),
            true,
            -3,
            18,
        ),
        (
            "ProjectClose",
            Some("05:30"),
            datetime!(2024-03-09 17:00 UTC),
            true,
            0,
            0,
        ),
        (
            "NextDay",
            Some("05:30"),
            datetime!(2024-03-10 06:59 UTC),
            true,
            -3,
            18,
        ),
        (
            "NextDay",
            Some("05:30"),
            datetime!(2024-03-10 07:00 UTC),
            true,
            0,
            0,
        ),
        (
            "Time",
            Some("05:30"),
            datetime!(2024-03-10 08:59 UTC),
            true,
            -3,
            18,
        ),
        (
            "Time",
            Some("05:30"),
            datetime!(2024-03-10 11:29 UTC),
            true,
            -3,
            18,
        ),
        (
            "Time",
            Some("05:30"),
            datetime!(2024-03-10 11:30 UTC),
            true,
            0,
            0,
        ),
        (
            "Midnight",
            None,
            datetime!(2024-03-10 06:59 UTC),
            true,
            -3,
            18,
        ),
        (
            "Midnight",
            None,
            datetime!(2024-03-10 07:00 UTC),
            true,
            0,
            0,
        ),
        ("Never", None, datetime!(2024-03-09 17:00 UTC), false, 0, 18),
    ];
    for (policy, time, now, negatives, words, characters) in cases {
        let time = time.map_or(String::new(), |value| format!(r#" ResetTime="{value}""#));
        let negatives = if negatives { "Yes" } else { "No" };
        let targets = format!(
            r#"<ProjectTargets>
            <SessionTarget ResetType="{policy}"{time} AllowNegatives="{negatives}">100</SessionTarget>
            <PreviousSession Words="-3" Characters="18" Date="2024-03-09 05:45:00 -0700"/>
        </ProjectTargets>"#
        );
        let source = Package::new(&targets, "", Some(DAYS));
        let mut project = source.stage().project;
        let progress = project.targets.as_mut().unwrap();
        let now = SystemTime::from(now);
        assert_eq!(
            progress.current_session.counts,
            Counts::default(),
            "{policy}"
        );
        progress.open_session_with_offset(now, mountain);
        assert_eq!(
            progress.current_session.counts,
            Counts { words, characters },
            "{policy}"
        );
        let settings = progress.imported_session.as_ref().unwrap();
        assert!(!settings.pending_first_open);
        if policy == "Midnight" {
            assert_eq!(settings.reset_policy, Some(ResetPolicy::ScheduledTime));
            assert_eq!(settings.reset_minute, Some(0));
        }
        let history = progress.imported_daily_history.clone();
        progress.reset_session_count();
        let mut reopened = source.round_trip(&project).targets.unwrap();
        reopened.open_session_with_offset(now, mountain);
        assert_eq!(reopened.current_session.counts, Counts::default());
        assert_eq!(reopened.imported_daily_history, history);
        assert_eq!(
            reopened.imported_session.unwrap().prior.unwrap().words,
            Some(-3)
        );
    }
}

#[test]
fn wth_t04_optional_corruption_and_sparse_rows() {
    let good = recent(
        "2028-03-12 00:00:00 -0700",
        "<DraftWordCount>4</DraftWordCount>",
    );
    let sparse = r#"<WritingHistory>
        <Day dwc="18">2028-02-30</Day>
        <Day dtwc="8">2028-03-10</Day>
        <Day dwc="9223372036854775808" dcc="0" dtwc="broken" dtcc="0">2028-03-11</Day>
    </WritingHistory>"#;
    for (history, warnings) in [(None, 0), (Some("<WritingHistory>"), 1), (Some(sparse), 3)] {
        let source = Package::new("", &good, history);
        let mut workspace = Workspace::blank();
        workspace.convert_external_project(&source.root);
        assert_eq!(workspace.problem.is_some(), warnings > 0);
        assert_eq!(source.stage().warnings.len(), warnings);
        source.check_content(&workspace.project);
        let progress = source.round_trip(&workspace.project).targets.unwrap();
        let records = &progress.imported_daily_history;
        assert_eq!(records["2028-03-12"][0].draft_words, Some(4));
        if history == Some(sparse) {
            assert_eq!(records.len(), 3);
            assert_eq!(
                records["2028-03-10"][0],
                SparseDailyCounts {
                    cumulative_words: Some(8),
                    ..Default::default()
                }
            );
            let row = &records["2028-03-11"][0];
            assert_eq!((row.draft_words, row.draft_characters), (None, Some(0)));
            assert_eq!(
                (row.cumulative_words, row.cumulative_characters),
                (None, Some(0))
            );
            let csv = render(
                &progress,
                &ExportOptions::default(),
                &Locale::new(Some("en_US")),
            );
            assert_eq!(csv.lines().nth(2).unwrap(), "3/11/28,0,0,0,0,0,0,0,0,-");
        }
        source.check_source();
    }

    for malformed in [
        recent("nonsense", "<DraftWordCount>4</DraftWordCount>"),
        recent(
            "2028-03-12 00:00:00 -0700",
            "<DraftWordCount>bad</DraftWordCount>",
        ),
        recent("2028-03-12 00:00:00 -0700", "<DraftWordCount/>"),
    ] {
        let source = Package::new("", &malformed, Some(DAYS));
        let staged = source.stage();
        assert_eq!(staged.warnings.len(), 1);
        assert_eq!(
            staged.project.targets.unwrap().imported_daily_history["2028-03-12"][1].draft_words,
            Some(9)
        );
        source.check_source();
    }
    let source = Package::new("", "", None);
    source.check_content(&source.stage().project);
    assert!(source.stage().project.targets.is_none());
    assert!(source.stage().warnings.is_empty());

    let manifest = source.root.join("Example.scrivx");
    let unreadable_required = b"<ScrivenerProject Version=\"2.0\"/>";
    fs::write(&manifest, unreadable_required).unwrap();
    assert!(import_scrivener_with_warnings(Path::new(&source.root)).is_err());
    assert_eq!(fs::read(manifest).unwrap(), unreadable_required);
}
