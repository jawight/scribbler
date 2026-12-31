#[cfg(target_os = "macos")]
use scribbler::pdf_proof::Destination;

pub(super) mod automatic_quit;
mod help;
#[cfg(test)]
mod scrivener_open_tests;

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use eframe::{
    App,
    egui::{self, ViewportBuilder, ViewportCommand, ViewportId},
};

use super::{
    Action, CrossProjectBinderTarget, Item, Kind, Project, Workspace, project_creation::Template,
};

pub(super) struct OpenProject {
    pub path: PathBuf,
    pub template: Option<Template>,
}

enum ProjectSource {
    File,
    DesktopAfterMobile,
    AfterOwnership(Option<PathBuf>),
    Tutorial(Project),
    #[cfg(target_os = "macos")]
    Proof {
        project: Project,
        destination: Destination,
    },
}

#[derive(Default)]
pub(super) struct WindowState {
    pub open: Option<OpenProject>,
    pub open_desktop_after_mobile: Option<PathBuf>,
    pub open_after_ownership: Option<super::project_ownership::OwnershipOpen>,
    pub check_for_updates: bool,
    pub back_up_all: bool,
    pub tutorial_action: Option<super::help_view::TutorialAction>,
    pub quit: Option<bool>,
    pub close_all: bool,
    pub close_all_blocked: bool,
    pub secondary: bool,
    pub other_projects: bool,
    position: Option<egui::Pos2>,
    pub quitting: bool,
    pub drag_started: Option<Vec<uuid::Uuid>>,
    pub proxy_drag_started: Option<Vec<uuid::Uuid>>,
    pub binder_drop: Option<CrossProjectBinderDrag>,
    pub local_proxy_drop: Option<LocalProxyDrop>,
    proxy_drag_state: ProxyDragState,
}

#[derive(Default, PartialEq, Eq)]
enum ProxyDragState {
    #[default]
    Idle,
    Dragging,
    Canceled,
}

pub(super) struct LocalProxyDrop {
    pub ids: Vec<uuid::Uuid>,
    pub pointer: egui::Pos2,
    pub option: bool,
    pub released: bool,
}

pub(super) struct ProjectWindows {
    root: Workspace,
    root_visible: Option<bool>,
    scratch_pad: super::scratch_pad::ScratchPad,
    children: Vec<(ViewportId, Workspace)>,
    closing: Option<CloseProgress>,
    automatic_quit: automatic_quit::IdleTimer,
    drag: Option<NativeBinderDrag>,
    tutorial_reset: Option<help::Reset>,
    updates: super::updates::Check,
    screenshot: Option<PathBuf>,
    screenshot_requested: bool,
    #[cfg(target_os = "macos")]
    confirm_clear_favorites: Option<ViewportId>,
}

struct NativeBinderDrag {
    owner: ViewportId,
    ids: Vec<uuid::Uuid>,
    from_popup: bool,
}

struct CloseProgress {
    action: CloseAction,
    next: usize,
}

#[derive(Clone, Copy)]
enum CloseAction {
    CloseAll,
    Quit { reverse_policy: bool },
}

impl ProjectWindows {
    pub fn new(mut root: Workspace) -> Self {
        root.window = Some(WindowState::default());
        Self {
            scratch_pad: super::scratch_pad::ScratchPad::new(root.preferences_path.clone()),
            root,
            root_visible: None,
            children: Vec::new(),
            closing: None,
            automatic_quit: automatic_quit::IdleTimer::default(),
            drag: None,
            tutorial_reset: None,
            updates: super::updates::Check::configured(),
            screenshot: None,
            screenshot_requested: false,
            #[cfg(target_os = "macos")]
            confirm_clear_favorites: None,
        }
    }

    pub(super) fn capture_screenshot(&mut self, path: PathBuf) {
        self.root.preferences.show_project_chooser = true;
        self.root_visible = Some(true);
        self.screenshot = Some(path);
    }

    pub fn restore_children(&mut self, sessions: Vec<super::WorkspaceSession>) {
        for session in sessions {
            let mut workspace = Workspace::blank();
            workspace.startup = true;
            workspace.preferences = self.root.preferences.clone();
            workspace.diagnostics.enabled_at_launch = self.root.diagnostics.enabled_at_launch;
            workspace.preferences_path = self.root.preferences_path.clone();
            workspace.preferences_readable = self.root.preferences_readable;
            workspace.restore_project_session(session);
            self.root.preferences = workspace.preferences.clone();
            workspace.window = Some(WindowState {
                secondary: true,
                ..Default::default()
            });
            self.children
                .push((ViewportId::from_hash_of(uuid::Uuid::new_v4()), workspace));
        }
    }

    fn root_should_be_visible(&self) -> bool {
        !self.root.startup
            || self.root.problem.is_some()
            || self.root.mobile_open_prompt.is_some()
            || self.root.ownership_prompt.is_some()
            || self.root.upgrade.is_some()
            || self.root.show_preferences
            || self.root.show_help
            || self.root.project_creation.is_some()
            || self.tutorial_reset.is_some()
            || ((self.root.preferences.show_project_chooser || self.root.retry_startup_open)
                && self.children.is_empty())
    }

    fn update_root_visibility(&mut self, ctx: &egui::Context) {
        if self.root.approved_close {
            return;
        }
        let visible = self.root_should_be_visible();
        let previous = self.root_visible.replace(visible);
        if previous != Some(visible) {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(visible));
            if visible && previous == Some(false) {
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            }
        }
    }

    fn prune_closed_projects(&mut self, ctx: &egui::Context) {
        let count = self.children.len();
        self.children
            .retain(|(_, workspace)| !workspace.approved_close);
        if self.children.len() != count {
            ctx.request_repaint();
        }
    }

    fn begin_quit(&mut self, reverse_policy: bool, ctx: &egui::Context) {
        if self.closing.is_none() && self.scratch_pad.prepare_quit(ctx) {
            self.begin_close(CloseAction::Quit { reverse_policy }, ctx);
        }
    }

    fn check_automatic_quit(&mut self, ctx: &egui::Context, now: Instant) {
        if self.closing.is_some() || self.root.approved_close {
            return;
        }
        let Some(remaining) = self.automatic_quit.remaining(&self.root.preferences, now) else {
            return;
        };
        if !remaining.is_zero() {
            // Large intervals can outlast the platform event loop's scheduling range.
            ctx.request_repaint_after(remaining.min(Duration::from_secs(3600)));
            return;
        }

        #[cfg(target_os = "macos")]
        let favorite_prompt = self.confirm_clear_favorites.is_some();
        #[cfg(not(target_os = "macos"))]
        let favorite_prompt = false;
        if favorite_prompt
            || self.tutorial_reset.is_some()
            || self.updates.is_blocking()
            || self.scratch_pad.blocks_automatic_quit()
            // The hidden startup viewport can retain a stale dialog flag after
            // closing Settings. Its visibility is already derived from its dialogs.
            || Some(&self.root)
                .filter(|_| self.root_visible != Some(false))
                .into_iter()
                .chain(self.children.iter().map(|(_, workspace)| workspace))
                .any(|workspace| workspace.window.as_ref().unwrap().close_all_blocked)
        {
            ctx.request_repaint_after(Duration::from_secs(1));
            return;
        }

        self.automatic_quit.record_activity(now);
        self.begin_quit(false, ctx);
        if self.closing.is_some() && self.root.startup && self.children.is_empty() {
            self.resolve_close_step(Some(true), ctx);
        } else if self.closing.is_none() {
            ctx.request_repaint();
        }
    }

    fn begin_close_all(&mut self, ctx: &egui::Context) {
        if self.closing.is_some() || self.root.approved_close {
            return;
        }
        for (id, workspace) in std::iter::once((ViewportId::ROOT, &mut self.root)).chain(
            self.children
                .iter_mut()
                .map(|(id, workspace)| (*id, workspace)),
        ) {
            if workspace.window.as_ref().unwrap().close_all_blocked {
                workspace.status = "Finish the open dialog before closing all projects.".into();
                ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
                ctx.request_repaint_of(id);
                return;
            }
        }
        if !self.root.startup || !self.children.is_empty() {
            self.begin_close(CloseAction::CloseAll, ctx);
        }
    }

    fn begin_close(&mut self, action: CloseAction, ctx: &egui::Context) {
        // A hidden root has no project to confirm when all projects are in child windows.
        let next = usize::from(matches!(action, CloseAction::CloseAll) && self.root.startup);
        self.closing = Some(CloseProgress { action, next });
        self.drag = None;
        self.root.window.as_mut().unwrap().quitting = true;
        for (_, workspace) in &mut self.children {
            workspace.window.as_mut().unwrap().quitting = true;
        }
        let id = if next == 0 {
            ViewportId::ROOT
        } else {
            self.children[0].0
        };
        ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
        ctx.request_repaint_of(id);
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn resolve_close_step(&mut self, decision: Option<bool>, ctx: &egui::Context) {
        let Some(approved) = decision else { return };
        let closing = self.closing.as_mut().expect("active project close");
        if approved {
            closing.next += 1;
            if let Some((id, _)) = self.children.get(closing.next - 1) {
                ctx.send_viewport_cmd_to(*id, ViewportCommand::Focus);
                ctx.request_repaint_of(*id);
                ctx.request_repaint_of(ViewportId::ROOT);
                return;
            }

            let action = closing.action;
            if self.prepare_all_project_closes(ctx) {
                match action {
                    CloseAction::CloseAll => self.complete_close_all(ctx),
                    CloseAction::Quit { reverse_policy } => {
                        self.complete_quit(reverse_policy, ctx);
                        return;
                    }
                }
            }
        }

        self.closing = None;
        self.automatic_quit.record_activity(Instant::now());
        self.root.window.as_mut().unwrap().quitting = false;
        for (id, workspace) in &mut self.children {
            workspace.window.as_mut().unwrap().quitting = false;
            ctx.request_repaint_of(*id);
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn prepare_all_project_closes(&mut self, ctx: &egui::Context) -> bool {
        let workspaces = std::iter::once((ViewportId::ROOT, &mut self.root)).chain(
            self.children
                .iter_mut()
                .map(|(id, workspace)| (*id, workspace)),
        );
        for (id, workspace) in workspaces {
            if !workspace.prepare_project_close() {
                ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
                return false;
            }
        }
        true
    }

    fn complete_close_all(&mut self, ctx: &egui::Context) {
        let mut preferences = self.root.preferences.clone();
        for (id, workspace) in std::iter::once((ViewportId::ROOT, &mut self.root)).chain(
            self.children
                .iter_mut()
                .map(|(id, workspace)| (*id, workspace)),
        ) {
            if !workspace.startup {
                workspace.preferences = preferences;
                workspace.remember_reference_views();
                workspace.finish_project_close(ctx, id);
                preferences = workspace.preferences.clone();
            }
        }
        self.root.preferences = preferences;
        self.prune_closed_projects(ctx);
    }

    fn complete_quit(&mut self, reverse_policy: bool, ctx: &egui::Context) {
        let workspaces =
            std::iter::once(&self.root).chain(self.children.iter().map(|(_, workspace)| workspace));
        let sessions = workspaces
            .clone()
            .filter_map(Workspace::workspace_session)
            .collect();
        let reference_sessions: Vec<_> = workspaces
            .clone()
            .filter_map(Workspace::reference_panel_session)
            .collect();
        let copyholder_sessions: Vec<_> = workspaces
            .filter_map(Workspace::copyholder_session)
            .collect();
        self.root
            .preferences
            .reference_panels
            .extend(reference_sessions);
        self.root
            .preferences
            .copyholders
            .extend(copyholder_sessions);
        self.root
            .preferences
            .record_quit_sessions(sessions, reverse_policy);
        self.root.persist_preferences();
        self.root.approved_close = true;
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
    }

    fn confirm_close(
        workspace: &mut Workspace,
        action: CloseAction,
        ctx: &egui::Context,
    ) -> Option<bool> {
        #[cfg(target_os = "macos")]
        workspace.collect_external_research_edits(None);
        if !workspace.dirty() {
            return Some(true);
        }
        if workspace.saves_for_automatic_sync_on_close() {
            let saved = workspace.save(false);
            if saved || matches!(action, CloseAction::CloseAll) {
                return Some(saved);
            }
        }
        let mut decision = None;
        egui::Modal::new(egui::Id::new("guarded project close")).show(ctx, |ui| {
            ui.heading("Save project changes?");
            ui.label(&workspace.project.title);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    let saved = match action {
                        CloseAction::CloseAll => workspace.save_with_snapshots(false),
                        CloseAction::Quit { .. } => workspace.manual_save(false),
                    };
                    if saved {
                        decision = Some(true);
                    }
                }
                if ui.button("Discard Changes").clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(false);
                }
            });
            if let Some(problem) = &workspace.problem {
                ui.label(problem);
            }
        });
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            decision = Some(false);
        }
        decision
    }

    fn open(&mut self, requester: ViewportId, request: OpenProject, ctx: &egui::Context) {
        self.open_project(requester, request, ProjectSource::File, ctx);
    }

    #[cfg(target_os = "macos")]
    fn open_favorite(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.open(
            ViewportId::ROOT,
            OpenProject {
                path,
                template: None,
            },
            ctx,
        );
    }

    fn open_project(
        &mut self,
        requester: ViewportId,
        request: OpenProject,
        source: ProjectSource,
        ctx: &egui::Context,
    ) {
        fn matches(workspace: &Workspace, path: &std::path::Path) -> bool {
            workspace.path.as_ref().is_some_and(|active| {
                active == path || std::fs::canonicalize(active).ok().as_deref() == Some(path)
            }) || workspace
                .upgrade
                .as_ref()
                .is_some_and(|(_, active)| active == path)
        }

        let scrivener = request.template.is_none()
            && matches!(
                source,
                ProjectSource::File | ProjectSource::DesktopAfterMobile | ProjectSource::AfterOwnership(_)
            )
            && super::is_scrivener_project(&request.path);
        let active_path =
            std::fs::canonicalize(&request.path).unwrap_or_else(|_| request.path.clone());
        if !scrivener
            && let Some(id) = std::iter::once((ViewportId::ROOT, &self.root))
                .chain(self.children.iter().map(|(id, workspace)| (*id, workspace)))
                .find_map(|(id, workspace)| matches(workspace, &active_path).then_some(id))
        {
            if request.template.is_some() {
                let workspace = if requester == ViewportId::ROOT {
                    Some(&mut self.root)
                } else {
                    self.children
                        .iter_mut()
                        .find(|(id, _)| *id == requester)
                        .map(|(_, workspace)| workspace)
                };
                if let Some(workspace) = workspace {
                    workspace.problem =
                        Some("A project is already open at that destination.".into());
                }
            } else {
                #[cfg(target_os = "macos")]
                if let ProjectSource::Proof { destination, .. } = &source {
                    let workspace = if id == ViewportId::ROOT {
                        &mut self.root
                    } else {
                        &mut self
                            .children
                            .iter_mut()
                            .find(|(window, _)| *window == id)
                            .expect("the matching window is still open")
                            .1
                    };
                    if workspace.project.id != destination.project {
                        return;
                    }
                    Self::show_proof_item(workspace, destination);
                }
                ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
            }
            return;
        }
        let path = if scrivener || request.template.is_some() {
            request.path
        } else {
            active_path
        };
        let child_count = self.children.len();
        let requester = if requester == ViewportId::ROOT {
            &mut self.root
        } else if let Some((_, workspace)) =
            self.children.iter_mut().find(|(id, _)| *id == requester)
        {
            workspace
        } else {
            return;
        };
        let mut workspace = Workspace::blank();
        workspace.preferences = requester.preferences.clone();
        workspace.diagnostics.enabled_at_launch = requester.diagnostics.enabled_at_launch;
        workspace.preferences_path = requester.preferences_path.clone();
        workspace.preferences_readable = requester.preferences_readable;
        workspace.startup = true;
        let target = if requester.startup && requester.path.is_none() && requester.upgrade.is_none()
        {
            &mut *requester
        } else {
            &mut workspace
        };

        match source {
            ProjectSource::Tutorial(project) => {
                if !target.open_saved(project, path) {
                    let detail = target.problem.take().unwrap_or_default();
                    target.problem = Some(format!(
                        "Could not reopen the interactive tutorial. {detail}"
                    ));
                }
            }
            #[cfg(target_os = "macos")]
            ProjectSource::Proof {
                project,
                destination,
            } => {
                if target.open_saved(project, path) {
                    Self::show_proof_item(target, &destination);
                }
            }
            ProjectSource::DesktopAfterMobile => target.open_scrivener_copy(&path, true),
            ProjectSource::AfterOwnership(destination) => target.open_after_ownership_warning(
                super::project_ownership::OwnershipOpen { path, destination },
            ),
            ProjectSource::File => {
                if let Some(template) = request.template {
                    target.create_project(template, path);
                } else if scrivener {
                    target.open_scrivener_project(&path);
                } else {
                    target.open_native_project_at(path);
                }
            }
        }
        let recent_projects = target.preferences.recent_projects.clone();
        if !workspace.startup || workspace.upgrade.is_some() {
            let id = ViewportId::from_hash_of(uuid::Uuid::new_v4());
            let position = ctx
                .input(|input| input.viewport().outer_rect)
                .map(|rect| rect.min + egui::vec2(340.0 + (child_count % 3) as f32 * 30.0, 45.0));
            workspace.window = Some(WindowState {
                secondary: true,
                position,
                ..Default::default()
            });
            requester.preferences = workspace.preferences.clone();
            self.children.push((id, workspace));
        } else {
            if workspace.problem.is_some() {
                requester.problem = workspace.problem;
                requester.failed_project_path = workspace.failed_project_path;
            }
            if workspace.mobile_open_prompt.is_some() {
                requester.mobile_open_prompt = workspace.mobile_open_prompt;
            }
            if workspace.ownership_prompt.is_some() {
                requester.ownership_prompt = workspace.ownership_prompt;
            }
        }
        self.root.preferences.recent_projects = recent_projects;
    }
    #[cfg(target_os = "macos")]
    fn show_proof_item(workspace: &mut Workspace, destination: &Destination) {
        if let Some(id) = destination.item_in(&workspace.project)
            && workspace
                .open_automatic_editor_item(id, workspace.active_secondary, None)
                .is_none()
        {
            workspace.reference_panels.open(&workspace.project, &[id]);
        }
    }

    #[cfg(target_os = "macos")]
    fn open_proof(&mut self, destination: Destination, ctx: &egui::Context) {
        self.open_proof_with_access(destination, ctx, |path| {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Allow access to the Scribbler proof project")
                .add_filter("Scribbler project", &[super::PROJECT_EXTENSION]);
            if let Some(parent) = path.parent() {
                dialog = dialog.set_directory(parent);
            }
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                dialog = dialog.set_file_name(name);
            }
            dialog.pick_file()
        });
    }

    #[cfg(target_os = "macos")]
    fn open_proof_with_access(
        &mut self,
        destination: Destination,
        ctx: &egui::Context,
        allow_access: impl FnOnce(&std::path::Path) -> Option<PathBuf>,
    ) {
        if !super::is_native_project(&destination.path) {
            return;
        }
        let verified = match destination.read_project() {
            Err(scribbler::project::ProjectError::Io(error))
                if error.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                let Some(selected) = allow_access(&destination.path) else {
                    return;
                };
                if selected.canonicalize().ok().as_ref() != Some(&destination.path) {
                    return;
                }
                destination.read_project()
            }
            result => result,
        };
        // PDF proof exports require a saved project in the current format.
        let Ok((project, false)) = verified else {
            return;
        };
        self.open_project(
            ViewportId::ROOT,
            OpenProject {
                path: destination.path.clone(),
                template: None,
            },
            ProjectSource::Proof {
                project,
                destination,
            },
            ctx,
        );
    }
}

impl eframe::App for ProjectWindows {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        self.automatic_quit.observe_input(&input.events);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = std::time::SystemTime::now();
        self.root.tick_session_reset(ctx, now);
        for (_, workspace) in &mut self.children {
            workspace.tick_session_reset(ctx, now);
        }
        #[cfg(target_os = "macos")]
        {
            self.root.window.as_mut().unwrap().close_all |= super::project_open::take_close_all();
            if super::project_open::take_quit() {
                self.begin_quit(false, ctx);
                if matches!(
                    self.closing.as_ref().map(|closing| closing.action),
                    Some(CloseAction::Quit { .. })
                ) && self.root.startup
                    && self.children.is_empty()
                {
                    self.resolve_close_step(Some(true), ctx);
                }
            }
            if self.closing.is_none()
                && !self.root.approved_close
                && !ctx.input(|input| input.viewport().close_requested())
                && self.root.save_as.is_none()
                && self.root.project_creation.is_none()
                && self.root.service_clipping.is_none()
                && self.root.pending.is_none()
                && self.root.upgrade.is_none()
                && self.root.problem.is_none()
                && self.root.incoming_handoff.is_none()
                && self.root.page_setup.is_none()
                && self.root.clipping.is_none()
            {
                use super::project_open::{MenuCommand, take_menu_command};
                if let Some(command) = take_menu_command() {
                    match command {
                        MenuCommand::Settings => {
                            self.root.show_preferences = true;
                            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
                        }
                        MenuCommand::NewProject => self.root.request(Action::New, ctx),
                        MenuCommand::OpenProject => self.root.request(Action::Open, ctx),
                        MenuCommand::OpenFavorite(path) => self.open_favorite(path, ctx),
                        MenuCommand::ToggleFavorite(path) => {
                            use super::favorite_projects::{Favorites, storage};
                            if let Err(error) = storage()
                                .and_then(|location| Favorites::read(&location)?.toggle(&path, &location))
                            {
                                self.root.problem =
                                    Some(format!("Could not update Favorite Projects. {error}"));
                            }
                        }
                        MenuCommand::ClearFavorites(path) => {
                            let target = self.children.iter()
                                .find(|(_, workspace)| path.is_some() && workspace.path == path)
                                .map(|(id, _)| *id)
                                .or_else(|| (!self.root_should_be_visible()).then(|| {
                                    self.children.first().map(|(id, _)| *id)
                                }).flatten())
                                .unwrap_or(ViewportId::ROOT);
                            self.confirm_clear_favorites = Some(target);
                            ctx.request_repaint();
                        }
                    }
                } else if let Some(destination) = super::project_open::take_proof() {
                    self.open_proof(destination, ctx);
                } else if let Some(path) = super::project_open::take_path()
                    && self.root.path.as_ref() != Some(&path)
                {
                    self.open(
                        ViewportId::ROOT,
                        OpenProject {
                            path,
                            template: None,
                        },
                        ctx,
                    );
                }
            }
        }
        self.update_root_visibility(ctx);
        if self.children.is_empty()
            && (self.root_visible == Some(false)
                || ctx.input(|input| input.viewport().visible() == Some(false)))
        {
            self.check_automatic_quit(ctx, Instant::now());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if let Some(path) = &self.screenshot {
            let ctx = ui.ctx();
            let capture = ctx.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Screenshot {
                        viewport_id, image, ..
                    } if *viewport_id == ViewportId::ROOT => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(capture) = capture {
                let pixels: Vec<u8> = capture
                    .pixels
                    .iter()
                    .flat_map(|color| color.to_srgba_unmultiplied())
                    .collect();
                if let Err(error) = image::save_buffer_with_format(
                    path,
                    &pixels,
                    capture.width() as u32,
                    capture.height() as u32,
                    image::ColorType::Rgba8,
                    image::ImageFormat::Png,
                ) {
                    eprintln!("Could not save screenshot to {}: {error}", path.display());
                    std::process::exit(1);
                }
                self.root.approved_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            if !self.screenshot_requested && ctx.cumulative_frame_nr() >= 120 {
                self.screenshot_requested = true;
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            }
            ctx.request_repaint();
        }
        let pointer = self.drag.as_ref().and_then(|_| NativePointer::read());
        self.draw(ui, frame, pointer);
    }
}

impl ProjectWindows {
    fn draw(
        &mut self,
        ui: &mut egui::Ui,
        frame: &mut eframe::Frame,
        pointer: Option<NativePointer>,
    ) {
        let ctx = ui.ctx().clone();
        super::linguistic_focus::begin_frame(&ctx, self.root.preferences.linguistic_focus_fade);
        if super::reference_panels::take_quit_shortcut(&ctx) {
            self.begin_quit(false, &ctx);
        }
        let close_step = self
            .closing
            .as_ref()
            .map(|closing| (closing.next, closing.action));
        let mut close_decision = None;
        let reject_draft_hover = pointer.is_some()
            && self.root.preferences.suppress_draft_media_warning
            && self.drag.as_ref().is_some_and(|drag| {
                self.project_in_viewport(drag.owner).is_some_and(|project| {
                    !project.cross_project_binder_selection_fits_draft(&drag.ids)
                })
            });
        let mut next_drag = None;
        let mut popup_drag = None;
        let mut target = None;

        let window = self.root.window.as_mut().unwrap();
        window.other_projects = !self.children.is_empty();
        window.prepare_drop(
            &ctx,
            self.drag.as_ref(),
            pointer.as_ref(),
            reject_draft_hover,
        );
        self.root.ui(ui, frame);
        #[cfg(target_os = "macos")]
        super::favorite_projects::show_clear_dialog(&mut self.confirm_clear_favorites, &mut self.root, &ctx);
        let check = std::mem::take(&mut self.root.window.as_mut().unwrap().check_for_updates);
        if close_step.is_none() && !self.root.approved_close {
            self.updates.show(check, &ctx);
        }
        super::linguistic_focus::observe_window(&ctx);
        if let Some((0, action)) = close_step {
            close_decision = Self::confirm_close(&mut self.root, action, &ctx);
        }
        let title = if self.root.startup {
            "Scribbler"
        } else {
            &self.root.project.title
        };
        if ctx.input(|input| input.viewport().title.as_deref() != Some(title)) {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.into()));
        }

        let mut opens = Vec::new();
        let mut desktop_opens = Vec::new();
        let mut ownership_opens = Vec::new();
        let window = self.root.window.as_mut().unwrap();
        if window.collect_drag(ViewportId::ROOT, &mut next_drag, &mut target) {
            self.drag = None;
        }
        if let Some(ids) = window.proxy_drag_started.take() {
            popup_drag = Some((ViewportId::ROOT, ids));
        }
        if let Some(open) = window.open.take() {
            opens.push((ViewportId::ROOT, open));
        }
        if let Some(path) = window.open_desktop_after_mobile.take() {
            desktop_opens.push((ViewportId::ROOT, path));
        }
        if let Some(request) = window.open_after_ownership.take() {
            ownership_opens.push((ViewportId::ROOT, request));
        }
        let mut tutorial_action = window
            .tutorial_action
            .take()
            .map(|action| (ViewportId::ROOT, action));
        let mut quit_request = window.quit.take();
        let mut close_all_requested = std::mem::take(&mut window.close_all);
        let mut backup_request =
            std::mem::take(&mut window.back_up_all).then_some(ViewportId::ROOT);
        for (index, (id, workspace)) in self.children.iter_mut().enumerate() {
            workspace.preferences = self.root.preferences.clone();
            let window = workspace.window.as_mut().unwrap();
            window.other_projects = true;
            let position = window.position;
            let title = workspace
                .upgrade
                .as_ref()
                .map_or(&workspace.project.title, |(project, _)| &project.title);
            let mut builder = ViewportBuilder::default()
                .with_title(title)
                .with_inner_size([960.0, 680.0])
                .with_min_inner_size([800.0, 510.0]);
            if let Some(position) = position {
                builder = builder.with_position(position);
            }
            ctx.show_viewport_immediate(*id, builder, |ui, _| {
                let ctx = ui.ctx().clone();
                ctx.input(|input| self.automatic_quit.observe_input(&input.events));
                let window = workspace.window.as_mut().unwrap();
                window.prepare_drop(
                    &ctx,
                    self.drag.as_ref(),
                    pointer.as_ref(),
                    reject_draft_hover,
                );
                if super::reference_panels::take_quit_shortcut(&ctx) {
                    workspace.request(
                        Action::Quit {
                            reverse_policy: false,
                        },
                        &ctx,
                    );
                }
                if !workspace.approved_close {
                    self.root.find.swap_session(&mut workspace.find);
                    workspace.ui(ui, frame);
                    #[cfg(target_os = "macos")]
                    super::favorite_projects::show_clear_dialog(&mut self.confirm_clear_favorites, workspace, &ctx);
                    self.root.find.swap_session(&mut workspace.find);
                    let check =
                        std::mem::take(&mut workspace.window.as_mut().unwrap().check_for_updates);
                    if close_step.is_none() && !workspace.approved_close {
                        self.updates.show(check, &ctx);
                    }
                    super::linguistic_focus::observe_window(&ctx);
                }
                if let Some((next, action)) = close_step
                    && next == index + 1
                {
                    close_decision = Self::confirm_close(workspace, action, &ctx);
                }
            });
            self.root.preferences = workspace.preferences.clone();
            let window = workspace.window.as_mut().unwrap();
            if window.collect_drag(*id, &mut next_drag, &mut target) {
                self.drag = None;
            }
            if let Some(ids) = window.proxy_drag_started.take() {
                popup_drag = Some((*id, ids));
            }
            if let Some(open) = window.open.take() {
                opens.push((*id, open));
            }
            if let Some(path) = window.open_desktop_after_mobile.take() {
                desktop_opens.push((*id, path));
            }
            if let Some(request) = window.open_after_ownership.take() {
                ownership_opens.push((*id, request));
            }
            tutorial_action = window
                .tutorial_action
                .take()
                .map(|action| (*id, action))
                .or(tutorial_action);
            quit_request = window.quit.take().or(quit_request);
            close_all_requested |= std::mem::take(&mut window.close_all);
            if std::mem::take(&mut window.back_up_all) {
                backup_request = Some(*id);
            }
        }
        if self
            .root
            .find
            .draw_window(&ctx, &mut self.root.preferences.find_auto_close)
        {
            self.root.persist_preferences();
        }

        if self
            .root
            .find
            .formatting
            .draw(&ctx, &mut self.root.preferences)
        {
            self.root.persist_preferences();
        }

        let from_popup = popup_drag.is_some();
        if let Some((owner, ids)) = popup_drag.or(next_drag) {
            self.drag = Some(NativeBinderDrag {
                owner,
                ids,
                from_popup,
            });
        } else if pointer.is_some_and(|pointer| !pointer.down)
            && let (Some(drag), Some((target, placement))) = (self.drag.take(), target)
        {
            self.finish_drop(drag.owner, &drag.ids, target, placement, &ctx);
        }
        if self.drag.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }

        self.prune_closed_projects(&ctx);
        if let Some(requester) = backup_request
            && self.closing.is_none()
            && quit_request.is_none()
            && !close_all_requested
        {
            self.back_up_all_projects(requester);
            ctx.request_repaint();
        }
        self.updates.retain_owner(|owner| {
            (owner == ViewportId::ROOT && !self.root.approved_close)
                || self.children.iter().any(|(id, _)| *id == owner)
        });
        for (id, open) in opens {
            self.open(id, open, &ctx);
            ctx.request_repaint();
        }
        for (id, path) in desktop_opens {
            self.open_project(
                id,
                OpenProject {
                    path,
                    template: None,
                },
                ProjectSource::DesktopAfterMobile,
                &ctx,
            );
            ctx.request_repaint();
        }
        for (id, request) in ownership_opens {
            self.open_project(
                id,
                OpenProject { path: request.path, template: None },
                ProjectSource::AfterOwnership(request.destination),
                &ctx,
            );
            ctx.request_repaint();
        }
        if let Some(reverse_policy) = quit_request {
            self.begin_quit(reverse_policy, &ctx);
        } else if close_all_requested {
            self.begin_close_all(&ctx);
        }
        self.resolve_close_step(close_decision, &ctx);
        if self.closing.is_none() && !self.root.approved_close {
            if let Some((requester, action)) = tutorial_action {
                self.tutorial_action(requester, action, &ctx);
            }
            self.draw_tutorial_reset(&ctx);
            super::smart_clipboard::configure(&ctx, self.root.preferences.smart_copy_paste);
            self.scratch_pad.handle_open(&ctx);
            let projects: Vec<_> = std::iter::once(&self.root)
                .chain(self.children.iter().map(|(_, workspace)| workspace))
                .filter(|workspace| !workspace.startup && !workspace.approved_close)
                .map(|workspace| &workspace.project)
                .collect();
            if let Some(transfer) = self.scratch_pad.draw(&ctx, &projects) {
                let destination = std::iter::once(&mut self.root)
                    .chain(self.children.iter_mut().map(|(_, workspace)| workspace))
                    .find(|workspace| workspace.project.id == transfer.project);
                if let Some(workspace) = destination
                    && self.scratch_pad.transfer(transfer, &mut workspace.project)
                {
                    workspace.edited();
                }
            }
        }

        self.update_root_visibility(&ctx);
        self.check_automatic_quit(&ctx, Instant::now());
        if !self.root.approved_close
            && super::linguistic_focus::show(&ctx, &mut self.root.preferences)
        {
            self.root.persist_preferences();
        }
    }

    fn back_up_all_projects(&mut self, requester: ViewportId) {
        let mut preferences = self.root.preferences.clone();
        let mut saved = 0;
        let mut failures = Vec::new();
        let mut requester_workspace = None;
        let windows = std::iter::once((ViewportId::ROOT, &mut self.root)).chain(
            self.children
                .iter_mut()
                .map(|(id, workspace)| (*id, workspace)),
        );
        for (id, workspace) in windows {
            if !workspace.startup
                && !workspace.approved_close
                && let Some(path) = workspace.path.clone()
            {
                workspace.preferences = preferences.clone();
                if workspace.back_up_now() {
                    saved += 1;
                } else {
                    failures.push(path.display().to_string());
                }
                preferences = workspace.preferences.clone();
            }
            if id == requester && !workspace.approved_close {
                requester_workspace = Some(workspace);
            }
        }
        if let Some(workspace) = requester_workspace {
            workspace.status = match (saved, failures.is_empty()) {
                (0, true) => "No open saved projects to back up.".into(),
                (_, true) => format!("Project backups saved ({saved})."),
                (_, false) => format!(
                    "Project backups saved ({saved}). Failed: {}.",
                    failures.join(", ")
                ),
            };
        }
        self.root.preferences = preferences;
    }

    fn project_in_viewport(&self, viewport: ViewportId) -> Option<&Project> {
        if viewport == ViewportId::ROOT {
            Some(&self.root.project)
        } else {
            self.children
                .iter()
                .find_map(|(id, workspace)| (*id == viewport).then_some(&workspace.project))
        }
    }

    fn finish_drop(
        &mut self,
        source: ViewportId,
        ids: &[uuid::Uuid],
        target: ViewportId,
        placement: CrossProjectBinderTarget,
        ctx: &egui::Context,
    ) {
        if source == target {
            return;
        }
        let Some(source) = self.project_in_viewport(source).cloned() else {
            return;
        };
        let destination = if target == ViewportId::ROOT {
            &mut self.root
        } else if let Some((_, workspace)) = self.children.iter_mut().find(|(id, _)| *id == target)
        {
            workspace
        } else {
            return;
        };
        if destination.copy_cross_project_binder_drop(&source, ids, placement)
            || destination.draft_media_warning.is_some()
        {
            ctx.send_viewport_cmd_to(target, ViewportCommand::Focus);
        }
        ctx.request_repaint_of(target);
    }
}

impl WindowState {
    fn prepare_drop(
        &mut self,
        ctx: &egui::Context,
        drag: Option<&NativeBinderDrag>,
        pointer: Option<&NativePointer>,
        reject_draft_hover: bool,
    ) {
        self.binder_drop = None;
        self.local_proxy_drop = None;
        self.proxy_drag_state =
            if drag.is_some_and(|drag| drag.owner == ctx.viewport_id() && drag.from_popup) {
                ProxyDragState::Dragging
            } else {
                ProxyDragState::Idle
            };
        if let (Some(drag), Some(pointer)) = (drag, pointer) {
            if drag.owner != ctx.viewport_id() {
                self.binder_drop = pointer
                    .position_in(ctx)
                    .map(|position| CrossProjectBinderDrag::new(position, reject_draft_hover));
            } else if drag.from_popup {
                self.local_proxy_drop = pointer.position_in(ctx).map(|position| LocalProxyDrop {
                    ids: drag.ids.clone(),
                    pointer: position,
                    option: pointer.option,
                    released: !pointer.down,
                });
            }
        }
    }

    pub(super) fn cancel_proxy_drag_on_escape(&mut self, ctx: &egui::Context) {
        if self.proxy_drag_state == ProxyDragState::Dragging
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.proxy_drag_state = ProxyDragState::Canceled;
            self.local_proxy_drop = None;
        }
    }

    fn collect_drag(
        &mut self,
        id: ViewportId,
        next_drag: &mut Option<(ViewportId, Vec<uuid::Uuid>)>,
        target: &mut Option<(ViewportId, CrossProjectBinderTarget)>,
    ) -> bool {
        self.local_proxy_drop = None;
        if let Some(ids) = self.drag_started.take() {
            *next_drag = Some((id, ids));
        }
        if let Some(hit) = self.binder_drop.take().and_then(|drop| drop.hit) {
            *target = Some((id, hit.target));
        }
        std::mem::take(&mut self.proxy_drag_state) == ProxyDragState::Canceled
    }
}

pub(super) struct CrossProjectBinderDrag {
    pointer: egui::Pos2,
    reject_draft_hover: bool,
    previous: Option<egui::Rect>,
    hit: Option<BinderDropHit>,
}

struct BinderDropHit {
    target: CrossProjectBinderTarget,
    painter: egui::Painter,
    indicator: egui::Shape,
}

impl CrossProjectBinderDrag {
    fn new(pointer: egui::Pos2, reject_draft_hover: bool) -> Self {
        Self {
            pointer,
            reject_draft_hover,
            previous: None,
            hit: None,
        }
    }

    pub fn row(&mut self, ui: &egui::Ui, row: egui::Rect, previous_sibling: bool, item: &Item) {
        let previous = self.previous.replace(row);
        let clip = ui.clip_rect();
        if !clip.contains(self.pointer) {
            return;
        }
        let stroke = ui.visuals().selection.stroke;
        if previous_sibling && let Some(previous) = previous {
            let y = (previous.bottom() + row.top()) * 0.5;
            let gap = egui::Rect::from_min_max(
                egui::pos2(row.left(), y - 6.0),
                egui::pos2(clip.right(), (y + 6.0).min(row.center().y)),
            );
            if gap.contains(self.pointer) {
                self.hit = Some(BinderDropHit {
                    target: CrossProjectBinderTarget::Before(item.id),
                    painter: ui.painter().clone(),
                    indicator: egui::Shape::hline(row.left()..=clip.right(), y, stroke),
                });
                return;
            }
        }
        let band = row.height() / 4.0;
        let center = egui::Rect::from_min_max(
            row.left_top() + egui::vec2(0.0, band),
            egui::pos2(clip.right(), row.bottom() - band),
        );
        if self.hit.is_none()
            && matches!(item.kind, Kind::Folder | Kind::Text)
            && center.contains(self.pointer)
        {
            let outline =
                egui::Rect::from_min_max(row.left_top(), egui::pos2(clip.right(), row.bottom()));
            self.hit = Some(BinderDropHit {
                target: CrossProjectBinderTarget::Into(item.id),
                painter: ui.painter().clone(),
                indicator: egui::Shape::rect_stroke(outline, 2.0, stroke, egui::StrokeKind::Inside),
            });
        }
    }

    pub fn finish_hover(&mut self, destination: &Project) {
        if let Some(hit) = &self.hit {
            if self.reject_draft_hover
                && destination.cross_project_binder_target_is_in_draft(hit.target)
            {
                self.hit = None;
            } else {
                hit.painter.add(hit.indicator.clone());
            }
        }
    }
}

pub(super) struct NativePointer {
    pub down: bool,
    pub option: bool,
    #[cfg(target_os = "macos")]
    window_number: isize,
    #[cfg(target_os = "macos")]
    hit: Option<(egui::Rect, egui::Pos2)>,
}

#[cfg(target_os = "macos")]
const OPTION: usize = 1 << 19;

/// Holds the outcome of a single Quick Reference drag's native mouse release.
pub(super) struct NativeReleaseWatch {
    #[cfg(target_os = "macos")]
    state: std::rc::Rc<WatchedRelease>,
}

pub(super) enum NativeRelease {
    #[cfg(target_os = "macos")]
    At(NativePointer),
    Canceled,
}

#[cfg(target_os = "macos")]
impl NativeRelease {
    fn from_mouse_up(modifiers: usize, hit: impl FnOnce() -> NativePointer) -> Self {
        if modifiers & OPTION != 0 {
            Self::At(hit())
        } else {
            Self::Canceled
        }
    }
}

impl NativeReleaseWatch {
    #[cfg(target_os = "macos")]
    pub(super) fn start(ctx: &egui::Context, owner: ViewportId) -> Option<Self> {
        use std::{cell::Cell, rc::Rc};

        let window = eframe::macos_window_number(ctx)?;
        if !LOCAL_RELEASE_MONITOR.with(|monitor| {
            if !monitor.get() {
                monitor.set(Self::install_monitor());
            }
            monitor.get()
        }) {
            return None;
        }
        let state = Rc::new(WatchedRelease {
            window,
            owner,
            ctx: ctx.clone(),
            result: Cell::new(None),
        });
        WATCHED_RELEASE.with(|watched| watched.set(Rc::downgrade(&state)));
        Some(Self { state })
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn start(_ctx: &egui::Context, _owner: ViewportId) -> Option<Self> {
        None
    }

    #[cfg(target_os = "macos")]
    pub(super) fn take_release(&self) -> Option<NativeRelease> {
        self.state.result.take()
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn take_release(&self) -> Option<NativeRelease> {
        Some(NativeRelease::Canceled)
    }

    #[cfg(target_os = "macos")]
    fn install_monitor() -> bool {
        use block2::RcBlock;
        use objc2::{class, msg_send, runtime::AnyObject};
        use objc2_foundation::NSPoint;

        const LEFT_MOUSE_DOWN: usize = 1;
        const LEFT_MOUSE_UP: usize = 2;
        const MOUSE_BUTTON_EVENTS: usize = (1 << LEFT_MOUSE_DOWN) | (1 << LEFT_MOUSE_UP);
        let handler = RcBlock::new(|event: *mut AnyObject| {
            let active = WATCHED_RELEASE.with(|watched| watched.take().upgrade());
            if let Some(watch) = active {
                let result = unsafe {
                    let kind: usize = msg_send![event, type];
                    let number: isize = msg_send![event, windowNumber];
                    let window: *mut AnyObject = msg_send![event, window];
                    if kind == LEFT_MOUSE_UP && number == watch.window && !window.is_null() {
                        let modifiers: usize = msg_send![event, modifierFlags];
                        NativeRelease::from_mouse_up(modifiers, || {
                            let location: NSPoint = msg_send![event, locationInWindow];
                            let screen: NSPoint = msg_send![window, convertPointToScreen: location];
                            NativePointer::at_screen_point(screen, false, modifiers)
                        })
                    } else {
                        // A new press or a release delivered to a different
                        // window cannot finish the watched gesture.
                        NativeRelease::Canceled
                    }
                };
                watch.result.set(Some(result));
                watch.ctx.request_repaint_of(watch.owner);
            }
            event
        });
        // AppKit copies the local monitor block and continues dispatching the
        // returned event to the source window. No system-wide event tap is used.
        let monitor: *mut AnyObject = unsafe {
            msg_send![
                class!(NSEvent),
                addLocalMonitorForEventsMatchingMask: MOUSE_BUTTON_EVENTS,
                handler: &*handler
            ]
        };
        !monitor.is_null()
    }
}

#[cfg(target_os = "macos")]
struct WatchedRelease {
    window: isize,
    owner: ViewportId,
    ctx: egui::Context,
    result: std::cell::Cell<Option<NativeRelease>>,
}

#[cfg(target_os = "macos")]
thread_local! {
    static LOCAL_RELEASE_MONITOR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static WATCHED_RELEASE: std::cell::Cell<std::rc::Weak<WatchedRelease>> = const { std::cell::Cell::new(std::rc::Weak::new()) };
}

impl NativePointer {
    #[cfg(target_os = "macos")]
    pub(super) fn read() -> Option<Self> {
        use objc2::{class, msg_send};
        use objc2_foundation::NSPoint;

        // AppKit reports the real window under the mouse even while the press
        // keeps delivering events to the originating viewport.
        unsafe {
            let event = class!(NSEvent);
            let buttons: usize = msg_send![event, pressedMouseButtons];
            let modifiers: usize = msg_send![event, modifierFlags];
            let point: NSPoint = msg_send![event, mouseLocation];
            Some(Self::at_screen_point(point, buttons & 1 != 0, modifiers))
        }
    }

    #[cfg(target_os = "macos")]
    unsafe fn at_screen_point(
        point: objc2_foundation::NSPoint,
        down: bool,
        modifiers: usize,
    ) -> Self {
        use objc2::{class, msg_send, runtime::AnyObject};
        use objc2_foundation::NSRect;

        unsafe {
            let number: isize = msg_send![class!(NSWindow), windowNumberAtPoint: point, belowWindowWithWindowNumber: 0isize];
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let window: *mut AnyObject = msg_send![app, windowWithWindowNumber: number];
            let hit = if window.is_null() {
                None
            } else {
                let outer: NSRect = msg_send![window, frame];
                let inner: NSRect = msg_send![window, contentRectForFrameRect: outer];
                Some((
                    Self::outer_rect(outer),
                    egui::pos2(
                        (point.x - inner.origin.x) as f32,
                        (inner.origin.y + inner.size.height - point.y) as f32,
                    ),
                ))
            };
            Self {
                down,
                option: modifiers & OPTION != 0,
                window_number: number,
                hit,
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn read() -> Option<Self> {
        None
    }

    #[cfg(target_os = "macos")]
    fn outer_rect(outer: objc2_foundation::NSRect) -> egui::Rect {
        use objc2_foundation::NSRect;

        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGMainDisplayID() -> u32;
            fn CGDisplayBounds(display: u32) -> NSRect;
        }

        let screen = unsafe { CGDisplayBounds(CGMainDisplayID()) };
        egui::Rect::from_min_size(
            egui::pos2(
                outer.origin.x as f32,
                (screen.size.height - outer.origin.y - outer.size.height) as f32,
            ),
            egui::vec2(outer.size.width as f32, outer.size.height as f32),
        )
    }

    #[cfg(target_os = "macos")]
    fn matches_viewport(ctx: &egui::Context, outer: egui::Rect) -> bool {
        let Some(viewport) = ctx.input(|input| input.viewport().outer_rect) else {
            return false;
        };
        let viewport = viewport * ctx.zoom_factor();
        (viewport.min - outer.min).length() < 2.0 && (viewport.max - outer.max).length() < 2.0
    }

    #[cfg(target_os = "macos")]
    pub(super) fn position_in_owner(&self, ctx: &egui::Context) -> Option<egui::Pos2> {
        let (_, point) = self.hit?;
        (eframe::macos_window_number(ctx)? == self.window_number)
            .then_some(point / ctx.zoom_factor())
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn position_in_owner(&self, _ctx: &egui::Context) -> Option<egui::Pos2> {
        None
    }

    #[cfg(target_os = "macos")]
    fn position_in(&self, ctx: &egui::Context) -> Option<egui::Pos2> {
        let (outer, point) = self.hit?;
        Self::matches_viewport(ctx, outer).then_some(point / ctx.zoom_factor())
    }

    #[cfg(not(target_os = "macos"))]
    fn position_in(&self, _ctx: &egui::Context) -> Option<egui::Pos2> {
        None
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use crate::{InspectorTab, Preferences};

    #[cfg(target_os = "macos")]
    #[test]
    fn pdfp_t03_routes_an_external_destination_to_open_and_closed_projects() {
        let ctx = egui::Context::default();
        let directory =
            std::env::temp_dir().join(format!("scribbler-route-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory
            .canonicalize()
            .unwrap()
            .join("Draft café.scbr");
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let item = workspace
            .project
            .add_relative(Item::new("Linked", Kind::Text), Some(first))
            .unwrap();
        workspace.project.write(&path).unwrap();
        let destination = Destination {
            path: path.clone(),
            project: workspace.project.id,
            item,
        };
        let address = destination.url().unwrap();
        let destination = Destination::parse(&address).unwrap();

        assert!(workspace.open_saved(workspace.project.clone(), path.clone()));
        let mut host = ProjectWindows::new(workspace);
        host.open_proof_with_access(destination.clone(), &ctx, |_| panic!("project is readable"));
        assert!(host.children.is_empty());
        assert_eq!(host.root.selected, Some(item));
        assert_eq!(host.root.path.as_ref(), Some(&path));

        let mut start = Workspace::blank();
        start.startup = true;
        let mut host = ProjectWindows::new(start);
        host.open_proof_with_access(destination.clone(), &ctx, |_| panic!("project is readable"));
        assert!(host.children.is_empty());
        assert_eq!(host.root.path.as_ref(), Some(&path));
        assert_eq!(host.root.project.id, destination.project);
        assert_eq!(host.root.selected, Some(item));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pdfp_t04_access_denied_or_wrong_file_does_not_open() {
        use std::os::unix::fs::PermissionsExt;

        let ctx = egui::Context::default();
        let directory =
            std::env::temp_dir().join(format!("scribbler-denied-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let path = directory.join("Source.scbr");
        let workspace = Workspace::blank();
        workspace.project.write(&path).unwrap();
        let destination = Destination {
            path: path.clone(),
            project: workspace.project.id,
            item: workspace.selected.unwrap(),
        };
        let copy = directory.join("Copy.scbr");
        std::fs::copy(&path, &copy).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let asked = std::cell::Cell::new(false);
        let mut host = ProjectWindows::new(Workspace::blank());
        host.open_proof_with_access(destination.clone(), &ctx, |requested| {
            assert_eq!(requested, path);
            asked.set(true);
            None
        });
        assert!(asked.get());
        assert!(host.children.is_empty());
        assert!(host.root.path.is_none());
        host.open_proof_with_access(destination, &ctx, |_| Some(copy));
        assert!(host.children.is_empty());
        assert!(host.root.path.is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn approved_quit_allows_the_root_close_event_while_workspaces_are_frozen() {
        let ctx = egui::Context::default();
        let mut host = ProjectWindows::new(Workspace::blank());
        let mut frame = eframe::Frame::_new_kittest();
        host.begin_quit(false, &ctx);

        let mut close_input = egui::RawInput::default();
        close_input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let unapproved = ctx.run_ui(close_input.clone(), |ui| {
            eframe::App::ui(&mut host.root, ui, &mut frame);
        });
        assert!(
            unapproved.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::CancelClose)
        );

        let approved = ctx.run_ui(egui::RawInput::default(), |ui| {
            host.resolve_close_step(Some(true), ui.ctx());
        });
        assert!(
            approved.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Close)
        );

        let final_frame = ctx.run_ui(close_input, |ui| {
            eframe::App::ui(&mut host, ui, &mut frame);
        });
        assert!(
            !final_frame.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::CancelClose)
        );
    }

    #[test]
    fn editor_autocorrection_a01_project_windows_and_relaunch() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-corrections-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let first = directory.join("First.scbr");
        let second = directory.join("Second.scbr");
        let third = directory.join("Third.scbr");
        let preferences_path = directory.join("preferences.json");
        let mut legacy = Project::new("First");
        legacy.correct_spelling_automatically = true;
        legacy.check_spelling_while_typing = true;
        legacy.write(&first).unwrap();
        Project::new("Second").write(&second).unwrap();

        let mut root = Workspace::blank();
        root.preferences_path = Some(preferences_path.clone());
        root.open_project_at(first.clone());
        let mut host = ProjectWindows::new(root);
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                ..Default::default()
            };
            input.viewports.entry(viewport.ids.this).or_default();
            let _ = ctx.run_ui(input, viewport.viewport_ui_cb);
        });
        host.open(
            ViewportId::ROOT,
            OpenProject {
                path: second,
                template: None,
            },
            &ctx,
        );
        assert!(host.root.spelling_settings().automatic);
        assert!(!host.children[0].1.spelling_settings().automatic);

        // An explicit application choice takes precedence over the legacy project value.
        for automatic in [false, true] {
            let mut settings = host.root.spelling_settings();
            settings.automatic = automatic;
            host.root.apply_spelling_settings(settings);
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                eframe::App::ui(&mut host, ui, &mut frame);
            });
            assert_eq!(host.root.spelling_settings().automatic, automatic);
            assert_eq!(host.children[0].1.spelling_settings().automatic, automatic);
            assert!(host.root.spelling_settings().live);
            assert!(!host.children[0].1.spelling_settings().live);
            assert!(!host.root.dirty());
            assert_eq!(
                Preferences::read(&preferences_path)
                    .unwrap()
                    .correct_spelling_as_you_type,
                Some(automatic)
            );
        }
        host.open(
            ViewportId::ROOT,
            OpenProject {
                path: third.clone(),
                template: Some(Template::Blank),
            },
            &ctx,
        );
        assert!(host.children[1].1.spelling_settings().automatic);
        assert!(!host.children[1].1.spelling_settings().live);

        let mut reopened = Workspace::blank();
        reopened.preferences = Preferences::read(&preferences_path).unwrap();
        reopened.open_project_at(third);
        assert!(reopened.spelling_settings().automatic);
        assert!(!reopened.spelling_settings().live);
        assert!(
            Project::read(&first)
                .unwrap()
                .correct_spelling_automatically
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn editor_smart_typography_a04_defaults_and_independent_saved_project_choices() {
        use scribbler::preferences::Substitutions;

        let directory =
            std::env::temp_dir().join(format!("scribbler-punctuation-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let first = directory.join("First.scbr");
        let second = directory.join("Second.scbr");
        let ctx = egui::Context::default();
        let mut workspace = Workspace::blank();
        workspace.startup = true;
        let quotes_only = Substitutions {
            quotes: true,
            dashes_ellipses: false,
        };
        let dashes_only = Substitutions {
            quotes: false,
            dashes_ellipses: true,
        };
        workspace.preferences.punctuation.new_project = quotes_only;
        let mut host = ProjectWindows::new(workspace);
        host.open(
            ViewportId::ROOT,
            OpenProject {
                path: first.clone(),
                template: Some(Template::Blank),
            },
            &ctx,
        );
        assert_eq!(host.root.project.substitutions, quotes_only);

        host.root.preferences.punctuation.new_project = dashes_only;
        host.open(
            ViewportId::ROOT,
            OpenProject {
                path: second.clone(),
                template: Some(Template::Blank),
            },
            &ctx,
        );
        assert_eq!(host.root.project.substitutions, quotes_only);
        assert_eq!(host.children[0].1.project.substitutions, dashes_only);

        host.root.project.substitutions.dashes_ellipses = true;
        assert!(host.root.save(false));
        assert_eq!(
            Project::read(&first).unwrap().substitutions,
            Substitutions {
                quotes: true,
                dashes_ellipses: true,
            }
        );
        assert_eq!(Project::read(&second).unwrap().substitutions, dashes_only);
        assert_eq!(host.root.preferences.punctuation.new_project, dashes_only);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn spell_check_a01_project_choice_and_new_project_default() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-spelling-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let first = directory.join("First.scbr");
        let second = directory.join("Second.scbr");
        let third = directory.join("Third.scbr");
        let mut project = Project::new("First");
        project.check_grammar_with_spelling = true;
        project.correct_spelling_automatically = true;
        project.write(&first).unwrap();
        Project::new("Second").write(&second).unwrap();

        let mut root = Workspace::blank();
        let preferences_path = directory.join("preferences.json");
        root.preferences_path = Some(preferences_path.clone());
        root.open_project_at(first.clone());
        let mut host = ProjectWindows::new(root);
        let ctx = egui::Context::default();
        for (path, create) in [(&second, false), (&third, true)] {
            if create {
                let mut settings = host.root.spelling_settings();
                settings.live = true;
                host.root.apply_spelling_settings(settings);
                assert!(host.root.save(false));
            }
            host.open(
                ViewportId::ROOT,
                OpenProject {
                    path: path.clone(),
                    template: create.then_some(Template::Blank),
                },
                &ctx,
            );
        }

        assert!(!host.children[0].1.project.check_spelling_while_typing);
        assert!(host.children[1].1.project.check_spelling_while_typing);
        let reopened = Project::read(&first).unwrap();
        assert!(reopened.check_spelling_while_typing);
        assert!(reopened.check_grammar_with_spelling);
        assert!(reopened.correct_spelling_automatically);
        assert!(
            Preferences::read(&preferences_path)
                .unwrap()
                .new_project_check_spelling
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn startup_chooser_visibility_follows_preference_and_last_project_close() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-chooser-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let prefs = directory.join("preferences.json");
        let project = directory.join("Project.scbr");
        let second = directory.join("Second.scbr");
        Project::new("Project").write(&project).unwrap();
        Project::new("Second").write(&second).unwrap();
        let ctx = egui::Context::default();

        for enabled in [true, false] {
            let mut preferences = Preferences::default();
            preferences.show_project_chooser = enabled;
            preferences.write(&prefs).unwrap();

            let mut root = Workspace::blank();
            root.startup = true;
            root.preferences_path = Some(prefs.clone());
            let sessions = root.restore_session(None, false);
            let mut host = ProjectWindows::new(root);
            host.restore_children(sessions);
            assert_eq!(host.root_should_be_visible(), enabled);

            for path in [project.clone(), second.clone()] {
                host.open(
                    ViewportId::ROOT,
                    OpenProject {
                        path,
                        template: None,
                    },
                    &ctx,
                );
            }
            assert!(host.root_should_be_visible());
            assert_eq!(host.children.len(), 1);

            host.root.request_window_close(&ctx);
            assert!(host.root.startup);
            assert!(host.root.window.as_ref().unwrap().quit.is_none());
            assert!(!host.root_should_be_visible());
            host.children[0].1.request_window_close(&ctx);
            host.prune_closed_projects(&ctx);
            assert!(host.children.is_empty());
            assert_eq!(host.root_should_be_visible(), enabled);

            host.open(
                ViewportId::ROOT,
                OpenProject {
                    path: project.clone(),
                    template: None,
                },
                &ctx,
            );
            assert!(host.root_should_be_visible());
            assert!(!host.root.startup);
            host.root.request_window_close(&ctx);
            assert_eq!(host.root_should_be_visible(), enabled);
            assert!(host.root.window.as_ref().unwrap().quit.is_none());

            host.tutorial_reset = Some(super::help::Reset::OfferFreshCopy);
            assert!(host.root_should_be_visible());
            host.tutorial_reset = None;
            host.root.problem = Some("Could not open the project.".into());
            assert!(host.root_should_be_visible());
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn startup_help_clippings_a02_quit_restores_each_workspace_on_success() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-lifecycle-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let directory = std::fs::canonicalize(directory).unwrap();
        let preferences_path = directory.join("preferences.json");
        let paths = ["First", "Second", "Third"].map(|name| {
            let path = directory.join(format!("{name}.scbr"));
            Project::new(name).write(&path).unwrap();
            path
        });

        let ctx = egui::Context::default();
        let mut root = Workspace::blank();
        root.preferences_path = Some(preferences_path.clone());
        root.open_project_at(paths[0].clone());
        let mut host = ProjectWindows::new(root);
        host.open(
            ViewportId::ROOT,
            OpenProject {
                path: paths[1].clone(),
                template: None,
            },
            &ctx,
        );
        let second = host.children[0].0;
        host.open(
            second,
            OpenProject {
                path: paths[2].clone(),
                template: None,
            },
            &ctx,
        );
        assert_eq!(
            host.root.preferences.recent_projects.first(),
            Some(&paths[2])
        );

        let original_bytes = std::fs::read(&paths[0]).unwrap();
        host.root.project.title = "Pending first edit".into();
        host.root.edited();
        let child = &mut host.children[0].1;
        child.selected = Some(child.project.items[1].id);
        child.inspector = true;
        child.secondary = Some(child.project.items[0].id);
        child.cards = false;
        child.stacked = true;
        child.inspector_tab = InspectorTab::Snapshots;
        child.project.title = "Pending second edit".into();
        child.edited();
        let snapshots = std::iter::once(&host.root)
            .chain(host.children.iter().map(|(_, child)| child))
            .filter_map(Workspace::workspace_session)
            .collect::<Vec<_>>();

        host.root.request(
            Action::Quit {
                reverse_policy: true,
            },
            &ctx,
        );
        assert!(host.root.pending.is_none());
        let reverse_policy = host.root.window.as_mut().unwrap().quit.take().unwrap();
        host.begin_quit(reverse_policy, &ctx);
        assert!(host.root.window.as_ref().unwrap().quitting);
        host.resolve_close_step(Some(true), &ctx);
        host.resolve_close_step(Some(false), &ctx);

        assert_eq!(host.children.len(), 2);
        assert!(host.closing.is_none());
        assert!(!host.root.window.as_ref().unwrap().quitting);
        assert_eq!(host.root.project.title, "Pending first edit");
        assert!(host.root.dirty());
        assert!(!host.children[0].1.window.as_ref().unwrap().quitting);
        assert_eq!(host.children[0].1.project.title, "Pending second edit");
        assert!(host.children[0].1.dirty());

        host.begin_quit(false, &ctx);
        for _ in 0..3 {
            host.resolve_close_step(Some(true), &ctx);
        }
        assert!(host.root.approved_close);
        assert_eq!(std::fs::read(&paths[0]).unwrap(), original_bytes);
        let preferences = Preferences::read(&preferences_path).unwrap();
        assert_eq!(preferences.sessions, snapshots);

        let mut next_root = Workspace::blank();
        next_root.preferences_path = Some(preferences_path);
        let children = next_root.restore_session(None, false);
        let mut restored = ProjectWindows::new(next_root);
        restored.restore_children(children);
        assert_eq!(
            restored.root.workspace_session(),
            Some(snapshots[0].clone())
        );
        assert_eq!(
            restored.children[0].1.workspace_session(),
            Some(snapshots[1].clone())
        );
        assert_eq!(
            restored.children[1].1.workspace_session(),
            Some(snapshots[2].clone())
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[cfg(test)]
mod close_all_tests {
    use super::*;
    use scribbler::backup::{self, BackupConfig, Compression};

    struct Fixture {
        host: ProjectWindows,
        context: egui::Context,
        directory: PathBuf,
        paths: [PathBuf; 2],
    }

    impl Fixture {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("scribbler-close-all-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            let directory = directory.canonicalize().unwrap();
            let paths = ["First", "Second"].map(|name| {
                let path = directory.join(format!("{name}.scbr"));
                Project::new(name).write(&path).unwrap();
                path
            });
            let context = egui::Context::default();
            let mut root = Workspace::blank();
            root.preferences_path = Some(directory.join("preferences.json"));
            root.open_project_at(paths[0].clone());
            let mut host = ProjectWindows::new(root);
            host.open(
                ViewportId::ROOT,
                OpenProject {
                    path: paths[1].clone(),
                    template: None,
                },
                &context,
            );
            assert_eq!(host.children.len(), 1);
            Self {
                host,
                context,
                directory,
                paths,
            }
        }

        fn edit_projects(&mut self) {
            for workspace in [&mut self.host.root, &mut self.host.children[0].1] {
                workspace.project.items[0].children[0].text =
                    format!("{} edited", workspace.project.title);
                workspace.edited();
            }
        }

        fn approve_each(&mut self) {
            for _ in 0..2 {
                self.host.resolve_close_step(Some(true), &self.context);
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn cap_01_and_02_shortcut_closes_projects_and_reference_panels_and_keeps_saved_edits() {
        let mut fixture = Fixture::new();
        fixture.edit_projects();
        for workspace in [&mut fixture.host.root, &mut fixture.host.children[0].1] {
            let document = workspace.project.items[0].children[0].id;
            assert!(
                workspace
                    .reference_panels
                    .open(&workspace.project, &[document])
            );
            assert!(workspace.save_with_snapshots(false));
        }
        fixture.context.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                ..Default::default()
            };
            input.viewports.entry(viewport.ids.this).or_default();
            let _ = ctx.run_ui(input, viewport.viewport_ui_cb);
        });
        let mut frame = eframe::Frame::_new_kittest();
        let mut draw = |input| {
            fixture.context.run_ui(input, |ui| {
                fixture.host.draw(ui, &mut frame, None);
            })
        };
        let modifiers = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        let input = |modifiers| egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: Some(egui::Key::W),
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        draw(input(modifiers));
        draw(Default::default());
        let closed = draw(Default::default());
        assert!(fixture.host.root.startup);
        assert!(fixture.host.children.is_empty());
        assert!(
            fixture
                .host
                .root
                .reference_panels
                .open_items()
                .next()
                .is_none()
        );
        assert!(fixture.host.root_should_be_visible());
        assert!(
            !closed.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Close)
        );
        for (path, text) in fixture.paths.iter().zip(["First edited", "Second edited"]) {
            assert_eq!(Project::read(path).unwrap().items[0].children[0].text, text);
        }
    }

    #[test]
    fn cap_03_cancel_later_prompt_preserves_both_dirty_projects_and_their_saved_files() {
        let mut fixture = Fixture::new();
        fixture.edit_projects();
        fixture.host.begin_close_all(&fixture.context);
        fixture
            .host
            .resolve_close_step(Some(true), &fixture.context);
        fixture
            .host
            .resolve_close_step(Some(false), &fixture.context);
        assert!(fixture.host.closing.is_none());
        for (workspace, title) in [&fixture.host.root, &fixture.host.children[0].1]
            .into_iter()
            .zip(["First", "Second"])
        {
            assert!(!workspace.window.as_ref().unwrap().quitting);
            assert!(workspace.dirty());
            assert_eq!(
                workspace.project.items[0].children[0].text,
                format!("{title} edited")
            );
            assert_eq!(
                Project::read(workspace.path.as_ref().unwrap())
                    .unwrap()
                    .items[0]
                    .children[0]
                    .text,
                ""
            );
        }
    }

    #[test]
    fn cap_04_failed_close_backup_keeps_both_projects_open_until_retry() {
        let mut fixture = Fixture::new();
        fixture.edit_projects();
        let first_destination = fixture.directory.join("First Backups");
        let second_destination = fixture.directory.join("Second Backups");
        std::fs::create_dir(&first_destination).unwrap();
        std::fs::write(&second_destination, "occupied").unwrap();
        let config = BackupConfig {
            destination: second_destination.clone(),
            on_open: false,
            on_close: true,
            compression: Compression::None,
            retention: Some(1),
            dated_names: true,
            retention_disabled: false,
        };
        let root_id = fixture.host.root.project.id;
        let child_id = fixture.host.children[0].1.project.id;
        fixture.host.root.preferences.backup = Some(config.clone());
        fixture.host.root.project.backup_settings.custom_folder = Some(first_destination.clone());
        let child = &mut fixture.host.children[0].1;
        child.preferences.backup = Some(config.clone());
        assert!(fixture.host.root.save_with_snapshots(false));
        assert!(child.save_with_snapshots(false));

        fixture.host.begin_close_all(&fixture.context);
        fixture.approve_each();
        assert!(fixture.host.closing.is_none());
        assert!(!fixture.host.root.startup);
        let child = &mut fixture.host.children[0].1;
        assert!(child.backup_location_error.take().is_some());
        assert_eq!(child.project.items[0].children[0].text, "Second edited");
        let first_config = BackupConfig {
            destination: first_destination,
            ..config.clone()
        };
        assert_eq!(
            backup::list_backups(&first_config, root_id).unwrap().len(),
            1
        );

        std::fs::remove_file(&second_destination).unwrap();
        std::fs::create_dir(&second_destination).unwrap();
        fixture.host.begin_close_all(&fixture.context);
        fixture.approve_each();
        assert!(fixture.host.root.startup);
        assert!(fixture.host.children.is_empty());
        for (config, id, text) in [
            (first_config, root_id, "First edited"),
            (config, child_id, "Second edited"),
        ] {
            let entry = backup::list_backups(&config, id).unwrap().remove(0);
            assert_eq!(
                Project::read(entry.path).unwrap().items[0].children[0].text,
                text
            );
        }
    }
}

#[cfg(test)]
mod backup_batch_tests {
    use super::*;

    struct BackupBatchFolder(PathBuf);

    impl BackupBatchFolder {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .join(format!("scribbler-backup-batch-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for BackupBatchFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn batch_project(directory: &std::path::Path, name: &str) -> Workspace {
        let mut workspace = Workspace::blank();
        let project = Project::new(name);
        let path = directory.join(format!("{name}.scbr"));
        project.write(&path).unwrap();
        workspace.load(project, path);
        workspace.window = Some(WindowState::default());
        workspace
    }

    #[test]
    fn backup_all_projects_keeps_each_open_projects_recoverable_zip_at_its_retention_cap() {
        use crate::backup_view::BackupCommand;
        use scribbler::backup::{self, BackupConfig, Compression};

        let directory = BackupBatchFolder::new();
        let folder = &directory.0;
        let mut root = batch_project(folder, "A");
        let mut child = batch_project(folder, "B");
        let mut closed = batch_project(folder, "C");
        let destination_a = folder.join("Backups A");
        let destination_b = folder.join("Backups B");
        std::fs::create_dir(&destination_a).unwrap();
        std::fs::create_dir(&destination_b).unwrap();
        let config = BackupConfig {
            destination: destination_a.clone(),
            on_open: false,
            on_close: false,
            compression: Compression::Zip,
            retention: Some(1),
            dated_names: true,
            retention_disabled: false,
        };
        root.preferences.backup = Some(config.clone());
        child.project.backup_settings.custom_folder = Some(destination_b.clone());
        child.project.backup_settings.excluded = true;
        assert!(child.save(false));
        let ids = [root.project.id, child.project.id, closed.project.id];
        closed.approved_close = true;

        let mut host = ProjectWindows::new(root);
        let child_id = ViewportId::from_hash_of("B");
        host.children.push((child_id, child));
        host.children.push((ViewportId::from_hash_of("C"), closed));
        let mut unsaved = Workspace::blank();
        unsaved.window = Some(WindowState::default());
        host.children
            .push((ViewportId::from_hash_of("unsaved"), unsaved));
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                ..Default::default()
            };
            input.viewports.entry(viewport.ids.this).or_default();
            let _ = ctx.run_ui(input, viewport.viewport_ui_cb);
        });
        let mut frame = eframe::Frame::_new_kittest();
        let mut draw = |host: &mut ProjectWindows| {
            let _ = ctx.run_ui(Default::default(), |ui| host.draw(ui, &mut frame, None));
        };
        host.root.run_backup_command(BackupCommand::All);
        draw(&mut host);

        let mut config_b = config.clone();
        config_b.destination = destination_b;
        let first = [
            backup::list_backups(&config, ids[0])
                .unwrap()
                .remove(0)
                .path,
            backup::list_backups(&config_b, ids[1])
                .unwrap()
                .remove(0)
                .path,
        ];
        let update_body = |workspace: &mut Workspace, text: &str| {
            let id = workspace.project.items[0].children[0].id;
            workspace.project.get_mut(id).unwrap().text = text.into();
            workspace.edited();
        };
        update_body(&mut host.root, "A revised");
        update_body(&mut host.children[0].1, "B revised");
        assert!(host.root.save(false));
        assert!(host.children[0].1.save(false));
        host.children[0].1.run_backup_command(BackupCommand::All);
        draw(&mut host);
        for (index, (cfg, text)) in [(&config, "A revised"), (&config_b, "B revised")]
            .into_iter()
            .enumerate()
        {
            let entries = backup::list_backups(cfg, ids[index]).unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].compression, Compression::Zip);
            assert!(!first[index].exists());
            let restored = folder.join(format!("restored-{index}.scbr"));
            backup::recover_project(&entries[0], &restored).unwrap();
            assert_eq!(
                Project::read(restored).unwrap().items[0].children[0].text,
                text
            );
        }
        assert!(backup::list_backups(&config, ids[2]).unwrap().is_empty());
        assert_eq!(host.children[0].1.status, "Project backups saved (2).");
    }

    #[test]
    fn backup_all_projects_keeps_successes_when_a_destination_fails() {
        use scribbler::backup::{self, BackupConfig, Compression};

        let directory = BackupBatchFolder::new();
        let folder = &directory.0;
        let mut root = batch_project(folder, "A");
        let mut child = batch_project(folder, "B");
        let config = BackupConfig {
            destination: folder.join("Missing"),
            on_open: false,
            on_close: false,
            compression: Compression::None,
            retention: Some(1),
            dated_names: true,
            retention_disabled: false,
        };
        root.preferences.backup = Some(config.clone());
        let mut config_b = config.clone();
        config_b.destination = folder.join("Backups B");
        std::fs::create_dir(&config_b.destination).unwrap();
        child.project.backup_settings.custom_folder = Some(config_b.destination.clone());
        assert!(child.save(false));
        let ids = [root.project.id, child.project.id];
        let mut host = ProjectWindows::new(root);
        let child_id = ViewportId::from_hash_of("B");
        host.children.push((child_id, child));

        host.back_up_all_projects(child_id);

        assert_eq!(backup::list_backups(&config_b, ids[1]).unwrap().len(), 1);
        assert!(
            host.children[0]
                .1
                .status
                .starts_with("Project backups saved (1). Failed:")
        );
        assert!(host.children[0].1.status.contains("A.scbr"));
        std::fs::create_dir(&config.destination).unwrap();
        host.root.retry_backup_location();
        assert_eq!(backup::list_backups(&config, ids[0]).unwrap().len(), 1);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn favorite_projects_open_a_closed_project_and_reuse_its_window_after_retry() {
        use crate::favorite_projects::Favorites;

        let directory = std::env::temp_dir().join(format!("scribbler-favorite-open-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let first = directory.join("First.scbr");
        let second = directory.join("Second.scbr");
        let storage = directory.join("favorite-projects.json");
        Project::new("First").write_new(&first).unwrap();
        Project::new("Second").write_new(&second).unwrap();
        Favorites::read(&storage).unwrap().toggle(&first, &storage).unwrap();
        Favorites::read(&storage).unwrap().toggle(&second, &storage).unwrap();
        let mut root = Workspace::blank();
        root.open_project_at(first.clone());
        let mut host = ProjectWindows::new(root);
        let ctx = egui::Context::default();
        let bytes = std::fs::read(&second).unwrap();
        std::fs::write(&second, "invalid project data").unwrap();

        host.open_favorite(second.clone(), &ctx);
        assert!(host.root.problem.take().is_some());
        assert!(host.children.is_empty());
        assert_eq!(Favorites::read(&storage).unwrap().refresh(&storage).unwrap(), [first.clone(), second.clone()]);

        std::fs::write(&second, &bytes).unwrap();
        host.open_favorite(second.clone(), &ctx);
        assert_eq!(host.children.len(), 1);
        let id = host.children[0].0;
        assert_eq!(host.children[0].1.path.as_ref(), Some(&second));
        host.open_favorite(second.clone(), &ctx);
        host.open_favorite(first, &ctx);
        assert_eq!(host.children.len(), 1);
        assert_eq!(host.children[0].0, id);
        assert_eq!(std::fs::read(second).unwrap(), bytes);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn proj_01_project_creation_a01_blank_opens_with_editable_writing() {
        let folder = std::env::temp_dir().join(format!("scribbler-create-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("My Draft.scbr");
        let ctx = egui::Context::default();
        let mut root = Workspace::blank();
        root.startup = true;
        let mut host = ProjectWindows::new(root);
        choose_blank_and_create(&ctx, &mut host.root, Some(folder.join("My Draft")));
        let request = host.root.window.as_mut().unwrap().open.take().unwrap();
        host.open(ViewportId::ROOT, request, &ctx);
        assert_eq!(host.root.path.as_deref(), Some(path.as_path()));
        assert!(!host.root.startup);
        assert!(host.children.is_empty());
        assert_eq!(host.root.project.title, "My Draft");
        let items = &host.root.project.items;
        assert_eq!(
            items.iter().map(|item| item.kind).collect::<Vec<_>>(),
            [Kind::Draft, Kind::Research, Kind::Trash]
        );
        assert_eq!(items[0].children.len(), 1);
        let text = &items[0].children[0];
        assert_eq!(text.kind, Kind::Text);
        assert_eq!(host.root.selected, Some(text.id));
        let id = text.id;
        host.root.project.get_mut(id).unwrap().text = "First paragraph".into();
        assert!(host.root.save(false));
        let reopened = Project::read(&path).unwrap();
        assert_eq!(reopened.get(id).unwrap().text, "First paragraph");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn project_creation_a02_cancel_destination_preserves_workspace() {
        let mut root = Workspace::blank();
        root.startup = true;
        let original = root.project.clone();
        let ctx = egui::Context::default();
        let mut host = ProjectWindows::new(root);

        choose_blank_and_create(&ctx, &mut host.root, None);

        assert_eq!(host.root.project_creation, Some(Template::Blank));
        assert_eq!(host.root.project, original);
        assert!(host.root.window.as_ref().unwrap().open.is_none());
        assert!(host.root.path.is_none());
        assert!(host.root.preferences.recent_projects.is_empty());
        assert!(host.root.startup);
        assert!(host.children.is_empty());
    }

    #[test]
    fn project_templates_a02_open_destination_is_rejected() {
        let folder =
            std::env::temp_dir().join(format!("scribbler-open-template-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("Open.scbr");
        let ctx = egui::Context::default();
        let project = Project::new("Open");
        project.write_new(&path).unwrap();
        let mut root = Workspace::blank();
        assert!(root.open_saved(project.clone(), path.clone()));
        let mut host = ProjectWindows::new(root);
        host.open(
            ViewportId::ROOT,
            OpenProject {
                path: path.clone(),
                template: Some(Template::Essay),
            },
            &ctx,
        );
        assert!(
            host.root
                .problem
                .as_deref()
                .unwrap()
                .contains("already open")
        );
        assert!(host.children.is_empty());
        assert_eq!(Project::read(path).unwrap(), project);
        std::fs::remove_dir_all(folder).unwrap();
    }

    fn choose_blank_and_create(
        ctx: &egui::Context,
        workspace: &mut Workspace,
        destination: Option<PathBuf>,
    ) {
        workspace.proceed(Action::New, ctx);
        let mut prompt_count = 0;
        let mut render = |events| {
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.draw_project_creation(ui.ctx(), || {
                        prompt_count += 1;
                        destination.clone()
                    });
                },
            )
        };
        let _ = render(vec![]);
        let mut output = render(vec![]);
        // Switch selections before choosing Blank to exercise both chooser controls.
        for title in ["Essay", "Blank", "Create…"] {
            let position = label(&output, title);
            let _ = render(vec![
                Event::PointerMoved(position),
                button(position, true, Modifiers::NONE),
            ]);
            output = render(vec![button(position, false, Modifiers::NONE)]);
        }
        assert_eq!(prompt_count, 1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn copyholder_native_release_preserves_mouse_up_modifiers_and_coordinates() {
        let mut current_modifiers = OPTION;
        let position = egui::pos2(25.0, 40.0);
        let captured = NativeRelease::from_mouse_up(current_modifiers, || NativePointer {
            down: false,
            option: true,
            window_number: 24,
            hit: Some((egui::Rect::ZERO, position)),
        });
        current_modifiers = 0;
        let NativeRelease::At(release) = captured else {
            panic!("Option was down at mouse-up");
        };
        assert_eq!(release.window_number, 24);
        assert_eq!(release.hit.unwrap().1, position);
        assert!(matches!(
            NativeRelease::from_mouse_up(current_modifiers, || panic!("no drop hit needed")),
            NativeRelease::Canceled
        ));
    }

    use super::*;
    use crate::{Item, Kind};
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Shape};

    fn label(output: &egui::FullOutput, title: &str) -> Pos2 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == title => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing Binder row {title}"))
    }

    fn binder(
        ctx: &egui::Context,
        workspace: &mut Workspace,
        events: Vec<Event>,
        modifiers: Modifiers,
    ) -> egui::FullOutput {
        ctx.run_ui(
            RawInput {
                events,
                modifiers,
                ..Default::default()
            },
            |ui| workspace.navigator(ui),
        )
    }

    fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quick_search_a04_local_proxy_drop_accepts_research_and_draft_roots() {
        for (source_root, target_root) in [(0, 1), (1, 0)] {
            let ctx = egui::Context::default();
            let mut workspace = Workspace::blank();
            workspace.window = Some(WindowState::default());
            let source = Item::new("Search match", Kind::Text);
            let id = source.id;
            workspace.project.items[source_root].children.push(source);
            let title = workspace.project.items[target_root].title.clone();
            let shown = binder(&ctx, &mut workspace, vec![], Modifiers::NONE);
            let position = label(&shown, &title);
            let drag = NativeBinderDrag {
                owner: ViewportId::ROOT,
                ids: vec![id],
                from_popup: true,
            };
            let outer = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 680.0));
            let mut draw = |down| {
                let pointer = NativePointer {
                    down,
                    option: false,
                    window_number: 1,
                    hit: Some((outer, position)),
                };
                let mut input = RawInput::default();
                input
                    .viewports
                    .get_mut(&ViewportId::ROOT)
                    .unwrap()
                    .outer_rect = Some(outer);
                ctx.run_ui(input, |ui| {
                    let window = workspace.window.as_mut().unwrap();
                    window.prepare_drop(ui.ctx(), Some(&drag), Some(&pointer), true);
                    assert!(window.binder_drop.is_none());
                    workspace.navigator(ui);
                })
            };
            let hovering = draw(true);
            let stroke = ctx.global_style().visuals.selection.stroke;
            assert!(hovering.shapes.iter().any(|shape| {
                matches!(&shape.shape, Shape::Rect(rect) if rect.rect.contains(position) && rect.stroke == stroke)
            }));

            draw(false);
            assert!(
                workspace.project.items[target_root]
                    .children
                    .iter()
                    .any(|child| child.id == id)
            );
            assert!(
                workspace.project.items[source_root]
                    .children
                    .iter()
                    .all(|child| child.id != id)
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quick_search_a04_escape_cancels_native_popup_drag_before_drop() {
        use std::{cell::RefCell, rc::Rc};

        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let popup_events = Rc::new(RefCell::new(Vec::new()));
        let popup_output = Rc::new(RefCell::new(None));
        egui::Context::set_immediate_viewport_renderer({
            let popup_events = popup_events.clone();
            let popup_output = popup_output.clone();
            move |ctx, viewport| {
                let mut input = RawInput {
                    events: std::mem::take(&mut *popup_events.borrow_mut()),
                    viewport_id: viewport.ids.this,
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(304.0, 415.0),
                    )),
                    ..Default::default()
                };
                input.viewports.insert(
                    viewport.ids.this,
                    egui::ViewportInfo {
                        parent: Some(viewport.ids.parent),
                        ..Default::default()
                    },
                );
                *popup_output.borrow_mut() = Some(ctx.run_ui(input, viewport.viewport_ui_cb));
            }
        });
        let mut root = Workspace::blank();
        root.preferences.show_quick_search = false;
        let source = Item::new("Search match source", Kind::Text);
        let source_id = source.id;
        root.project.items[0].children.push(source);
        root.project.items[1].expanded = true;
        root.project.items[1]
            .children
            .push(Item::new("Drop folder", Kind::Folder));
        let mut host = ProjectWindows::new(root);
        let mut eframe = eframe::Frame::_new_kittest();
        let outer = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 680.0));
        let mut draw = |host: &mut ProjectWindows, events, pointer: Option<NativePointer>| {
            let mut input = RawInput {
                screen_rect: Some(outer),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .outer_rect = Some(outer);
            let mut pointer = pointer;
            ctx.run_ui(input, |ui| host.draw(ui, &mut eframe, pointer.take()))
        };
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let root_output = draw(
            &mut host,
            vec![key(egui::Key::G, Modifiers::CTRL | Modifiers::ALT)],
            None,
        );
        let destination = label(&root_output, "Drop folder");
        *popup_events.borrow_mut() = vec![Event::Text("Search match".into())];
        draw(&mut host, vec![], None);
        let start = label(
            popup_output.borrow().as_ref().unwrap(),
            "Search match source",
        );
        *popup_events.borrow_mut() = vec![
            Event::PointerMoved(start),
            button(start, true, Modifiers::NONE),
        ];
        draw(&mut host, vec![], None);
        *popup_events.borrow_mut() = vec![Event::PointerMoved(start + egui::vec2(25.0, 0.0))];
        draw(&mut host, vec![], None);
        assert_eq!(host.drag.as_ref().unwrap().ids, [source_id]);

        let before = host.root.project.clone();
        let pointer = |down| {
            Some(NativePointer {
                down,
                option: false,
                window_number: 1,
                hit: Some((outer, destination)),
            })
        };
        draw(&mut host, vec![], pointer(true));
        *popup_events.borrow_mut() = vec![key(egui::Key::Escape, Modifiers::NONE)];
        draw(&mut host, vec![], pointer(true));
        assert!(host.drag.is_none());
        label(popup_output.borrow().as_ref().unwrap(), "Search match");

        draw(&mut host, vec![], pointer(false));
        assert_eq!(host.root.project, before);
    }

    #[test]
    fn binder_a03_copies_selected_subtrees_across_project_viewports_at_a_gap() {
        assert_cross_project_binder_copy(None);
    }

    #[test]
    fn binder_a06_appends_selected_subtrees_to_collapsed_folder_and_text_rows() {
        for kind in [Kind::Folder, Kind::Text] {
            assert_cross_project_binder_copy(Some(kind));
        }
    }

    #[test]
    fn binder_a07_suppressed_media_hover_has_no_draft_target() {
        let ctx = egui::Context::default();
        let mut workspace = Workspace::blank();
        workspace.window = Some(WindowState::default());
        let draft_target = Item::new("Draft text target", Kind::Text);
        let draft_target_id = draft_target.id;
        workspace.project.items[0].expanded = true;
        workspace.project.items[0].children.push(draft_target);
        let research_target = Item::new("Research text target", Kind::Text);
        let research_target_id = research_target.id;
        workspace.project.items[1].expanded = true;
        workspace.project.items[1].children.push(research_target);

        let output = binder(&ctx, &mut workspace, vec![], Modifiers::NONE);
        let draft = label(&output, "Draft text target");
        let research = label(&output, "Research text target");
        for (pointer, suppress, expected_target) in [
            (draft, false, Some(draft_target_id)),
            (draft, true, None),
            (research, true, Some(research_target_id)),
        ] {
            workspace.window.as_mut().unwrap().binder_drop =
                Some(CrossProjectBinderDrag::new(pointer, suppress));
            let _ = binder(&ctx, &mut workspace, vec![], Modifiers::NONE);
            let mut hit = None;
            workspace
                .window
                .as_mut()
                .unwrap()
                .collect_drag(ViewportId::ROOT, &mut None, &mut hit);
            assert_eq!(
                hit,
                expected_target.map(|id| (ViewportId::ROOT, CrossProjectBinderTarget::Into(id)))
            );
        }
    }

    #[test]
    fn binder_a07_only_saves_suppression_after_ok() {
        let ctx = egui::Context::default();
        let mut workspace = Workspace::blank();
        let path =
            std::env::temp_dir().join(format!("scribbler-warning-{}.json", uuid::Uuid::new_v4()));
        workspace.preferences_path = Some(path.clone());
        workspace.draft_media_warning = Some(false);
        let dialog = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    workspace.draft_media_warning_dialog(ui.ctx());
                },
            )
        };
        let _ = dialog(&mut workspace, vec![]);
        let output = dialog(&mut workspace, vec![]);
        let check = label(&output, "Don't show again");
        let _ = dialog(
            &mut workspace,
            vec![
                Event::PointerMoved(check),
                button(check, true, Modifiers::NONE),
            ],
        );
        let output = dialog(&mut workspace, vec![button(check, false, Modifiers::NONE)]);
        assert_eq!(workspace.draft_media_warning, Some(true));
        assert!(!workspace.preferences.suppress_draft_media_warning);
        assert!(!path.exists());

        let ok = label(&output, "OK");
        let _ = dialog(
            &mut workspace,
            vec![Event::PointerMoved(ok), button(ok, true, Modifiers::NONE)],
        );
        let _ = dialog(&mut workspace, vec![button(ok, false, Modifiers::NONE)]);
        assert!(workspace.draft_media_warning.is_none());
        assert!(
            super::super::Preferences::read(&path)
                .unwrap()
                .suppress_draft_media_warning
        );

        workspace.preferences.suppress_collection_storage_notice = true;
        workspace.preferences.reset_warnings();
        workspace.persist_preferences();
        let preferences = super::super::Preferences::read(&path).unwrap();
        assert!(!preferences.suppress_draft_media_warning);
        assert!(!preferences.suppress_collection_storage_notice);
        std::fs::remove_file(path).unwrap();
    }

    fn assert_cross_project_binder_copy(center_target: Option<Kind>) {
        let directory =
            std::env::temp_dir().join(format!("scribbler-binder-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let source_path = directory.join("Source.scbr");
        let destination_path = directory.join("Destination.scbr");

        let mut source = Project::new("Source");
        source.items[0].expanded = true;
        source.items[0].children = ["A", "B", "C", "D"]
            .map(|title| {
                let mut item = Item::new(title, Kind::Text);
                item.text = format!("{title} body");
                item
            })
            .into();
        let mut child = Item::new("B child", Kind::Text);
        child.text = "Distinctive nested body".into();
        let child_id = child.id;
        let b = source.items[0].children[1].id;
        let d = source.items[0].children[3].id;
        source.items[0].children[1].children.push(child);
        source.write(&source_path).unwrap();

        let mut destination = Project::new("Destination");
        destination.items[1].expanded = true;
        let mut folder = Item::new("Target row", center_target.unwrap_or(Kind::Folder));
        folder.expanded = center_target.is_none();
        folder.children = ["Before", "After"]
            .map(|title| Item::new(title, Kind::Text))
            .into();
        let folder_id = folder.id;
        let before = folder.children[0].id;
        let after = folder.children[1].id;
        destination.items[1].children.push(folder);
        destination.write(&destination_path).unwrap();

        let source_ctx = egui::Context::default();
        let target_ctx = egui::Context::default();
        let mut root = Workspace::blank();
        root.open_project_at(source_path.clone());
        let mut windows = ProjectWindows::new(root);
        windows.root.edited();
        windows
            .root
            .request(Action::OpenRecent(destination_path.clone()), &source_ctx);
        assert!(windows.root.pending.is_none());
        let open = windows.root.window.as_mut().unwrap().open.take().unwrap();
        windows.open(ViewportId::ROOT, open, &source_ctx);
        let target = windows.children[0].0;
        assert_eq!(windows.children.len(), 1);
        assert_eq!(windows.root.saved, source);
        assert_eq!(windows.children[0].1.saved, destination);
        windows.root.project.items[0].expanded = true;
        windows.children[0].1.project.items[1].expanded = true;
        let open_source = windows.root.project.clone();

        let mut output = binder(&source_ctx, &mut windows.root, vec![], Modifiers::NONE);
        for (title, modifiers) in [
            ("D", Modifiers::NONE),
            ("B", Modifiers::COMMAND | Modifiers::MAC_CMD),
        ] {
            let pos = label(&output, title);
            let _ = binder(
                &source_ctx,
                &mut windows.root,
                vec![Event::PointerMoved(pos), button(pos, true, modifiers)],
                modifiers,
            );
            output = binder(
                &source_ctx,
                &mut windows.root,
                vec![button(pos, false, modifiers)],
                modifiers,
            );
        }

        assert_eq!(windows.root.binder_selection, [d, b]);
        let start = label(&output, "B");
        let _ = binder(
            &source_ctx,
            &mut windows.root,
            vec![button(start, true, Modifiers::NONE)],
            Modifiers::NONE,
        );
        let _ = binder(
            &source_ctx,
            &mut windows.root,
            vec![Event::PointerMoved(start + egui::vec2(18.0, 0.0))],
            Modifiers::NONE,
        );
        let mut started = None;
        windows.root.window.as_mut().unwrap().collect_drag(
            ViewportId::ROOT,
            &mut started,
            &mut None,
        );
        let (from, ids) = started.expect("Binder starts a cross-window drag");
        assert_eq!(ids, [d, b]);

        let target_workspace = &mut windows.children[0].1;
        if center_target.is_none() {
            target_workspace.project.get_mut(folder_id).unwrap().expanded = true;
        }
        let target_output = binder(&target_ctx, target_workspace, vec![], Modifiers::NONE);
        let (pointer, expected_target) = if center_target.is_some() {
            (
                label(&target_output, "Target row"),
                CrossProjectBinderTarget::Into(folder_id),
            )
        } else {
            let row_before = label(&target_output, "Before");
            let row_after = label(&target_output, "After");
            (
                egui::pos2(row_before.x, (row_before.y + row_after.y) * 0.5),
                CrossProjectBinderTarget::Before(after),
            )
        };
        target_workspace.window.as_mut().unwrap().binder_drop =
            Some(CrossProjectBinderDrag::new(pointer, false));
        let _ = binder(&target_ctx, target_workspace, vec![], Modifiers::NONE);

        let mut hit = None;
        target_workspace
            .window
            .as_mut()
            .unwrap()
            .collect_drag(target, &mut None, &mut hit);
        assert_eq!(hit, Some((target, expected_target)));
        let (target, placement) = hit.unwrap();
        let _ = source_ctx.run_ui(RawInput::default(), |ui| {
            windows.finish_drop(from, &ids, target, placement, ui.ctx());
        });
        assert_eq!(windows.root.binder_selection, [d, b]);
        assert_eq!(windows.root.project, open_source);

        let target_workspace = &mut windows.children[0].1;
        let output = binder(&target_ctx, target_workspace, vec![], Modifiers::NONE);
        label(&output, "B");
        label(&output, "D");
        assert!(target_ctx.memory(|memory| memory.focused()).is_some());
        let parent = target_workspace.project.get(folder_id).unwrap();
        assert!(parent.expanded);
        let siblings = &parent.children;
        let (copy_index, after_index, expected_order) = if center_target.is_some() {
            (2, 1, ["Before", "After", "B", "D"])
        } else {
            (1, 3, ["Before", "B", "D", "After"])
        };
        assert_eq!(
            siblings
                .iter()
                .map(|item| item.title.as_str())
                .collect::<Vec<_>>(),
            expected_order
        );
        assert_eq!(siblings[0].id, before);
        assert_eq!(siblings[after_index].id, after);
        let copied_b = &siblings[copy_index];
        let copied_d = &siblings[copy_index + 1];
        assert_eq!(target_workspace.selected, Some(copied_b.id));
        assert_eq!(
            target_workspace.binder_selection,
            [copied_b.id, copied_d.id]
        );
        assert_eq!(copied_b.text, "B body");
        assert_eq!(copied_d.text, "D body");
        assert_eq!(copied_b.children.len(), 1);
        assert_eq!(copied_b.children[0].title, "B child");
        assert_eq!(copied_b.children[0].text, "Distinctive nested body");
        for id in [copied_b.id, copied_d.id, copied_b.children[0].id] {
            assert!(![b, d, child_id, before, after].contains(&id));
        }
        assert!(target_workspace.manual_save(false));
        assert_eq!(Project::read(&source_path).unwrap(), source);
        assert_eq!(
            Project::read(&destination_path).unwrap(),
            target_workspace.project
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[cfg(test)]
mod search_preferences_tests {
    use super::*;
    use crate::{Preferences, collection_editor::SEARCH_RESULTS, search_view::SearchControls};
    use scribbler::{
        organization::CollectionKind,
        project_search::{SearchField, SearchMatch, SearchOptions, SearchScope},
    };
    use std::path::Path;

    fn host() -> (ProjectWindows, PathBuf, egui::Context) {
        let directory = std::env::temp_dir().join(format!(
            "scribbler-search-preferences-{}",
            uuid::Uuid::new_v4(),
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("First.scbr");
        Project::new("First").write(&path).unwrap();
        let mut root = Workspace::blank();
        root.preferences_path = Some(directory.join("preferences.json"));
        root.open_project_at(path);
        let context = egui::Context::default();
        (ProjectWindows::new(root), directory, context)
    }

    fn open_new(host: &mut ProjectWindows, directory: &Path, context: &egui::Context, name: &str) {
        let path = directory.join(format!("{name}.scbr"));
        Project::new(name).write(&path).unwrap();
        host.open(
            ViewportId::ROOT,
            OpenProject {
                path,
                template: None,
            },
            context,
        );
    }

    fn reset(workspace: &mut Workspace) {
        workspace.update_project_search(SearchControls {
            reset: true,
            ..Default::default()
        });
    }

    #[test]
    fn psrd_t05_app_preferences_apply_to_ordinary_routes_new_windows_and_relaunch() {
        let (mut host, directory, context) = host();
        let root = &mut host.root;
        let remembered = SearchOptions {
            field: SearchField::Notes,
            mode: SearchMatch::AllWords,
            scope: SearchScope::Research,
            case_sensitive: true,
            ..SearchOptions::factory()
        };
        root.search.options = remembered.clone();
        root.update_project_search(SearchControls {
            field_selected: true,
            ..Default::default()
        });
        let builtin = SearchOptions {
            field: SearchField::Title,
            ..Default::default()
        };
        root.start_project_search("builtin witness".into(), builtin.clone());
        let named_options = SearchOptions {
            field: SearchField::Text,
            mode: SearchMatch::Exact,
            ..Default::default()
        };
        let org = root.project.organization_state.as_mut().unwrap();
        let named = org.create_collection(
            "Named",
            CollectionKind::search_with_options("named witness", named_options.clone()),
        );
        let standard = org.create_collection("Standard", CollectionKind::standard());

        open_new(&mut host, &directory, &context, "Second");
        assert_eq!(host.children[0].1.search.options, remembered);
        host.root.set_sidebar_collection(Some(SEARCH_RESULTS));
        assert_eq!(host.root.search.options, builtin);
        host.root.set_sidebar_collection(Some(named));
        assert_eq!(host.root.search.options, named_options);
        host.root.set_sidebar_collection(Some(standard));
        assert_eq!(host.root.search.options, remembered);

        reset(&mut host.root);
        assert_eq!(host.root.search.options, SearchOptions::factory());
        host.root.show_binder_view();
        assert_eq!(host.root.search.options, SearchOptions::factory());
        host.root.set_sidebar_collection(Some(standard));
        assert_eq!(host.root.search.options, SearchOptions::factory());
        host.root.set_sidebar_collection(Some(named));
        assert_eq!(host.root.search.query, "named witness");
        assert_eq!(host.root.search.options, named_options);

        open_new(&mut host, &directory, &context, "Third");
        assert_eq!(host.children[1].1.search.options, SearchOptions::factory());
        let path = host.root.preferences_path.clone().unwrap();
        let mut relaunched = Workspace::blank();
        relaunched.preferences_path = Some(path.clone());
        relaunched.restore_preferences_and_session(true);
        assert_eq!(relaunched.search.options, SearchOptions::factory());
        assert_eq!(
            Preferences::read(&path).unwrap().project_search_options(),
            SearchOptions::factory()
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn psrd_t06_other_open_window_loads_reset_options_on_ordinary_entry() {
        let (mut host, directory, context) = host();
        open_new(&mut host, &directory, &context, "Second");
        let second = &mut host.children[0].1;
        let options = SearchOptions {
            field: SearchField::Title,
            mode: SearchMatch::Exact,
            case_sensitive: true,
            ..Default::default()
        };
        second.project.items[0].children[0].title = "Live witness".into();
        second.start_project_search("Live witness".into(), options.clone());
        let members = second.search.member_ids(&second.project);
        assert_eq!(members.len(), 1);
        reset(&mut host.root);
        assert_eq!(host.root.search.options, SearchOptions::factory());

        context.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                ..Default::default()
            };
            input.viewports.entry(viewport.ids.this).or_default();
            let _ = ctx.run_ui(input, viewport.viewport_ui_cb);
        });
        let mut frame = eframe::Frame::_new_kittest();
        let _ = context.run_ui(egui::RawInput::default(), |ui| {
            eframe::App::ui(&mut host, ui, &mut frame);
        });
        let second = &mut host.children[0].1;
        assert_eq!(second.search.query, "Live witness");
        assert_eq!(second.search.options, options);
        assert_eq!(second.search.member_ids(&second.project), members);
        second.show_binder_view();
        assert!(second.search.query.is_empty());
        assert_eq!(second.search.options, SearchOptions::factory());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
