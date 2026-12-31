use super::*;
use crate::{Project, Workspace, project_windows::ProjectWindows};
use eframe::egui::{ViewportCommand, ViewportId};
use scribbler::backup::{self, BackupConfig, Compression};

#[cfg(target_os = "macos")]
#[test]
fn aq_01_settings_enable_interval_and_persist_after_reopening() {
    use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};

    let directory = TempProfile::new();
    let path = directory.0.join("preferences.json");
    let mut preferences = Preferences::default();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut draw = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                if settings(ui, &mut preferences) {
                    preferences.write(&path).unwrap();
                }
            },
        )
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
    };
    let nodes = draw(vec![]);
    let toggle = nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Quit after inactivity"))
        .unwrap()
        .0;
    let (interval, node) = nodes
        .iter()
        .find(|(_, node)| node.numeric_value() == Some(30.0))
        .unwrap();
    assert!(node.is_disabled());
    let action = |action, target_node, data| {
        egui::Event::AccessKitActionRequest(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node,
            data,
        })
    };
    let nodes = draw(vec![action(Action::Click, toggle, None)]);
    assert!(
        nodes
            .iter()
            .any(|(id, node)| id == interval && !node.is_disabled())
    );
    draw(vec![action(
        Action::SetValue,
        *interval,
        Some(ActionData::NumericValue(10.0)),
    )]);
    let mut reopened = Preferences::read(&path).unwrap();
    assert!(reopened.automatic_quit);
    assert_eq!(reopened.automatic_quit_minutes, 10);
    let new_settings_window = egui::Context::default();
    let _ = new_settings_window.run_ui(Default::default(), |ui| {
        assert!(!settings(ui, &mut reopened));
    });
    assert_eq!(Preferences::read(&path).unwrap(), reopened);
}

#[test]
fn aq_02_activity_restarts_timeout_and_idle_requests_quit() {
    use egui::{Event, Modifiers, PointerButton, Pos2};

    let ctx = egui::Context::default();
    let mut workspace = Workspace::blank();
    workspace.startup = true;
    workspace.preferences.automatic_quit = true;
    workspace.preferences.automatic_quit_minutes = 1;
    let mut host = ProjectWindows::new(workspace);
    let timeout = Duration::from_secs(60);
    let start = Instant::now() - Duration::from_secs(59);
    host.check_automatic_quit(&ctx, start);
    eframe::App::raw_input_hook(
        &mut host,
        &ctx,
        &mut egui::RawInput {
            events: vec![Event::Text("typing".into())],
            ..Default::default()
        },
    );
    let activity = host.automatic_quit.last_activity.get().unwrap();
    assert!(activity > start);
    host.check_automatic_quit(&ctx, start + timeout);
    assert!(!host.root.approved_close);

    let pointer = Event::PointerMoved(Pos2::new(5., 5.));
    let button = |pressed| Event::PointerButton {
        pos: Pos2::ZERO,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let mut input = IdleTimer::default();
    assert!(!input.qualifies(&pointer));
    assert!(input.qualifies(&button(true)));
    assert!(input.qualifies(&pointer));
    assert!(input.qualifies(&button(false)));
    assert!(!input.qualifies(&pointer));
    for event in [
        Event::Zoom(1.2),
        Event::Rotate(0.5),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::Vec2::new(0., 3.),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        },
    ] {
        assert!(input.qualifies(&event));
    }

    host.automatic_quit
        .observe_input_at(&[pointer], activity + timeout);
    host.root.preferences.show_project_chooser = false;
    host.update_root_visibility(&ctx);
    assert_eq!(host.root_visible, Some(false));
    host.root.window.as_mut().unwrap().close_all_blocked = true;
    let output = ctx.run_ui(Default::default(), |ui| {
        host.check_automatic_quit(ui.ctx(), activity + timeout);
    });
    assert!(host.root.approved_close);
    assert!(
        output.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::Close)
    );
}

#[test]
fn aq_03_dialog_defers_and_guarded_quit_saves_edits_and_close_backup() {
    let profile = TempProfile::new();
    let path = profile.0.join("Idle.scbr");
    let backup_config = BackupConfig {
        destination: profile.0.join("Backups"),
        on_open: false,
        on_close: true,
        compression: Compression::None,
        retention: Some(2),
        dated_names: true,
        retention_disabled: false,
    };
    std::fs::write(&backup_config.destination, "occupied").unwrap();
    let project = Project::new("Idle");
    let id = project.id;
    project.write(&path).unwrap();
    let mut workspace = Workspace::blank();
    workspace.load(project, path.clone());
    workspace.preferences_path = Some(profile.0.join("preferences.json"));
    workspace.preferences.automatic_quit = true;
    workspace.preferences.automatic_quit_minutes = 1;
    workspace.preferences.backup = Some(backup_config.clone());
    let mut host = ProjectWindows::new(workspace);
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();

    host.root.show_preferences = true;
    let _ = ctx.run_ui(Default::default(), |ui| {
        eframe::App::ui(&mut host.root, ui, &mut frame)
    });
    let start = Instant::now();
    let due = start + Duration::from_secs(60);
    host.check_automatic_quit(&ctx, start);
    host.check_automatic_quit(&ctx, due);
    assert!(host.closing.is_none());
    host.root.show_preferences = false;
    let _ = ctx.run_ui(Default::default(), |ui| {
        eframe::App::ui(&mut host.root, ui, &mut frame)
    });

    host.root.project.items[0].children[0].text = "Pending edit".into();
    host.root.edited();
    host.check_automatic_quit(&ctx, due);
    let action = host.closing.as_ref().unwrap().action;
    let _ = ctx.run_ui(Default::default(), |ui| {
        assert_eq!(
            ProjectWindows::confirm_close(&mut host.root, action, ui.ctx()),
            None
        );
    });
    assert!(!host.root.approved_close);
    assert_eq!(Project::read(&path).unwrap().items[0].children[0].text, "");

    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![escape],
            ..Default::default()
        },
        |ui| {
            let result = ProjectWindows::confirm_close(&mut host.root, action, ui.ctx());
            assert_eq!(result, Some(false));
            host.resolve_close_step(result, ui.ctx());
        },
    );
    assert!(host.closing.is_none());
    assert!(host.root.dirty());
    let restarted = Instant::now();
    host.check_automatic_quit(&ctx, restarted);
    assert!(host.closing.is_none());
    host.check_automatic_quit(&ctx, restarted + Duration::from_secs(60));
    assert!(host.closing.is_some());
    assert!(host.root.manual_save(false));
    let _ = ctx.run_ui(Default::default(), |ui| {
        host.resolve_close_step(Some(true), ui.ctx())
    });
    assert!(!host.root.approved_close);
    assert!(host.closing.is_none());
    assert!(host.root.backup_location_error.take().is_some());
    assert_eq!(
        Project::read(&path).unwrap().items[0].children[0].text,
        "Pending edit"
    );

    std::fs::remove_file(&backup_config.destination).unwrap();
    std::fs::create_dir(&backup_config.destination).unwrap();
    host.check_automatic_quit(&ctx, Instant::now() + Duration::from_secs(60));
    let action = host.closing.as_ref().unwrap().action;
    let _ = ctx.run_ui(Default::default(), |ui| {
        let result = ProjectWindows::confirm_close(&mut host.root, action, ui.ctx());
        assert_eq!(result, Some(true));
        host.resolve_close_step(result, ui.ctx());
    });
    assert!(host.root.approved_close);
    let backups = backup::list_backups(&backup_config, id).unwrap();
    assert_eq!(backups.len(), 1);
    assert_eq!(
        Project::read(&backups[0].path).unwrap().items[0].children[0].text,
        "Pending edit"
    );
}

#[test]
fn aq_04_interval_input_and_timer_cover_unsupported_and_large_values() {
    for rejected in ["-1", "1.5", "two", "4294967296"] {
        assert_eq!(minutes_input(rejected), None);
    }
    assert_eq!(minutes_input("0"), Some(0.));
    assert_eq!(minutes_input("4294967295"), Some(f64::from(u32::MAX)));
    let mut preferences: Preferences = serde_json::from_str("{}").unwrap();
    assert!(!preferences.automatic_quit);
    assert_eq!(preferences.automatic_quit_minutes, 30);
    let mut timer = IdleTimer::default();
    let start = Instant::now();
    assert_eq!(timer.remaining(&preferences, start), None);
    preferences.automatic_quit = true;
    preferences.automatic_quit_minutes = 0;
    assert_eq!(
        timer.remaining(&preferences, start),
        Some(Duration::from_secs(60))
    );
    preferences.automatic_quit_minutes = u32::MAX;
    assert_eq!(
        timer.remaining(&preferences, start),
        Some(Duration::from_secs(u64::from(u32::MAX) * 60))
    );
}

struct TempProfile(std::path::PathBuf);

impl TempProfile {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("scribbler-idle-quit-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempProfile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
