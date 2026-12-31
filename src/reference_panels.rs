pub(super) mod document_bookmarks;
pub(super) mod linked_comments;
mod project_bookmarks;

use crate::ui_language::tr;
use eframe::egui::{
    self, Key, Modifiers, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId,
};
use scribbler::{
    organization::{Bookmark, ReferenceTarget, local_bookmark_file},
    project::{Item, Kind, Project},
};
use uuid::Uuid;

use scribbler::preferences::{
    OpenExternalReferencePanel, ReferencePanelGeometry, ReferencePanelLayout, ReferencePanelMode,
    ReferencePanelOrientation, ReferencePanelSession,
};

#[cfg(any(target_os = "macos", test))]
use scribbler::preferences::ReferencePanelTabs;

use super::{
    Workspace, copyholders::external::ExternalPreview, media_view::MediaViewer,
    quick_reference_snapshots,
};

const FLOAT_PANELS_LABEL: &str = "Float Quick Reference Panels";
const FLOAT_PANELS_MODIFIERS: Modifiers = if cfg!(target_os = "macos") {
    Modifiers {
        alt: true,
        ctrl: true,
        mac_cmd: true,
        command: true,
        shift: false,
    }
} else {
    Modifiers {
        alt: true,
        ctrl: true,
        mac_cmd: false,
        command: true,
        shift: false,
    }
};

pub(super) fn take_float_panels_shortcut(ctx: &egui::Context) -> bool {
    take_shortcut(ctx, FLOAT_PANELS_MODIFIERS, Key::Q)
}

pub(super) fn take_quit_shortcut(ctx: &egui::Context) -> bool {
    let modifiers = if cfg!(target_os = "macos") {
        Modifiers::MAC_CMD
    } else {
        Modifiers::COMMAND
    };
    take_shortcut(ctx, modifiers, Key::Q)
}

pub(super) fn take_shortcut(ctx: &egui::Context, expected: Modifiers, shortcut: Key) -> bool {
    ctx.input_mut(|input| {
        let mut pressed = false;
        input.events.retain(|event| {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
                && *key == shortcut
                && modifiers.matches_exact(expected)
            {
                pressed |= !repeat;
                return false;
            }
            true
        });
        pressed
    })
}

const MIN_SIZE: egui::Vec2 = egui::vec2(440.0, 300.0);
const BOOKMARKS_MIN_WIDTH: f32 = 150.0;
const DIVIDER_THICKNESS: f32 = 8.0;

fn min_size(ctx: &egui::Context, bookmarks: bool) -> egui::Vec2 {
    let sidebar = if bookmarks {
        BOOKMARKS_MIN_WIDTH + DIVIDER_THICKNESS
    } else {
        0.0
    };
    (MIN_SIZE + egui::vec2(sidebar, 0.0)) / ctx.zoom_factor()
}

#[derive(Default)]
pub(super) struct ReferencePanels {
    panels: Vec<ReferencePanel>,
    session: ReferencePanelSession,
    closed: Vec<Uuid>,
    #[cfg(target_os = "macos")]
    bookmark_drag: Option<document_bookmarks::BookmarkDrop>,
    #[cfg(target_os = "macos")]
    pending_tabs: Option<ReferencePanelTabs>,
}

struct ReferencePanel {
    target: Option<ReferenceTarget>,
    viewport: ViewportId,
    bookmark: Option<Uuid>,
    external_title: String,
    external_preview: ExternalPreview,
    external_instance: Uuid,
    web_requested: bool,
    #[cfg(target_os = "macos")]
    native_window: Option<isize>,
    initial_builder: Option<ViewportBuilder>,
    observed_geometry: Option<ReferencePanelGeometry>,
    layout: Option<ReferencePanelLayout>,
    media: MediaViewer,
    focus_requested: bool,
    find_match: Option<std::ops::Range<usize>>,
    title_draft: Option<String>,
    focus_title: bool,
    page_view: Option<scribbler::preferences::PageViewChoice>,
    typewriter: bool,
    linked_comments: linked_comments::LinkedComments,
    document_bookmarks: document_bookmarks::DocumentBookmarks,
    project_bookmarks: project_bookmarks::Sidebar,
    snapshot_capture: quick_reference_snapshots::Capture,
}

impl ReferencePanels {
    pub(super) fn load(
        &mut self,
        project: &Project,
        mut session: ReferencePanelSession,
        reopen: bool,
    ) {
        let open = std::mem::take(&mut session.open);
        let external = std::mem::take(&mut session.external);
        session
            .geometry
            .retain(|id, _| panel_eligible(project, *id));
        session.layouts.retain(|id, _| panel_eligible(project, *id));
        *self = Self {
            session,
            ..Self::default()
        };
        if reopen {
            self.open(project, &open);
            for saved in external {
                let panel = self.show_target(Some(ReferenceTarget::External(saved.address)));
                panel.external_title = saved.title;
                panel.bookmark = saved.bookmark;
                panel.observed_geometry = saved.geometry;
                panel.layout = saved.layout;
                panel.focus_requested = false;
            }
            #[cfg(target_os = "macos")]
            {
                self.pending_tabs = self.session.tabs.take();
            }
        }
    }

    pub(super) fn session(&self, project: &Project, reopen: bool) -> ReferencePanelSession {
        let mut session = self.session.clone();
        #[cfg(target_os = "macos")]
        {
            session.tabs = self.snapshot_tabs();
        }
        if reopen {
            session.open = self
                .open_items()
                .filter(|&id| panel_eligible(project, id))
                .collect();
            session.external = self
                .panels
                .iter()
                .filter_map(|panel| {
                    let Some(ReferenceTarget::External(address)) = &panel.target else {
                        return None;
                    };
                    Some(OpenExternalReferencePanel {
                        address: address.clone(),
                        title: panel.external_title.clone(),
                        bookmark: panel.bookmark,
                        geometry: panel.observed_geometry,
                        layout: panel.layout,
                    })
                })
                .collect();
        }
        session
            .geometry
            .retain(|id, _| panel_eligible(project, *id));
        session.layouts.retain(|id, _| panel_eligible(project, *id));
        session
    }

    #[cfg(target_os = "macos")]
    fn snapshot_tabs(&self) -> Option<ReferencePanelTabs> {
        let first_window = self.panels.first()?.native_window?;
        let group = eframe::macos_window_tab_group(first_window)?;
        snapshot_tabs(&group.windows, group.selected, |window| {
            self.panels
                .iter()
                .find(|panel| panel.native_window == Some(window))
                .and_then(ReferencePanel::item)
        })
    }

    #[cfg(target_os = "macos")]
    fn restore_tabs(&mut self, ctx: &egui::Context) {
        let Some(tabs) = self.pending_tabs.take() else {
            return;
        };
        let plan = tab_restore_plan(&tabs, |id| {
            self.panels.iter().find(|panel| panel.item() == Some(id))
        });
        let Some((before, anchor, after)) = plan else {
            return;
        };
        if before.is_empty() && after.is_empty() {
            return;
        }
        if before
            .iter()
            .copied()
            .chain([anchor])
            .chain(after.iter().copied())
            .any(|panel| panel.native_window.is_none())
        {
            self.pending_tabs = Some(tabs);
            return;
        }
        let viewports = |panels: Vec<&ReferencePanel>| {
            panels
                .iter()
                .map(|panel| panel.viewport)
                .collect::<Vec<_>>()
        };
        eframe::macos_restore_viewport_tabs(
            ctx,
            anchor.viewport,
            &viewports(before),
            &viewports(after),
        );
    }

    pub(super) fn floating(&self, composition: bool) -> bool {
        if composition {
            self.session.floating.composition
        } else {
            self.session.floating.ordinary
        }
    }

    fn can_toggle_floating(&self, _ctx: &egui::Context) -> bool {
        #[cfg(target_os = "macos")]
        if self
            .panels
            .iter()
            .any(|panel| eframe::macos_viewport_is_tabbed(_ctx, panel.viewport))
        {
            return false;
        }
        true
    }

    pub(super) fn toggle_floating(&mut self, ctx: &egui::Context, composition: bool) -> bool {
        if !self.can_toggle_floating(ctx) {
            return false;
        }
        let floating = !self.floating(composition);
        if composition {
            self.session.floating.composition = floating;
        } else {
            self.session.floating.ordinary = floating;
        }
        #[cfg(target_os = "macos")]
        for panel in &self.panels {
            eframe::macos_set_viewport_floating(ctx, panel.viewport, floating);
        }
        ctx.request_repaint();
        true
    }

    pub(super) fn float_menu_item(&self, ui: &mut egui::Ui, composition: bool) -> bool {
        let shortcut = ui
            .ctx()
            .format_shortcut(&egui::KeyboardShortcut::new(FLOAT_PANELS_MODIFIERS, Key::Q));
        let mut floating = self.floating(composition);
        ui.add_enabled_ui(self.can_toggle_floating(ui.ctx()), |ui| {
            ui.horizontal(|ui| {
                let changed = ui.checkbox(&mut floating, FLOAT_PANELS_LABEL).changed();
                ui.label(shortcut);
                changed
            })
            .inner
        })
        .inner
    }

    pub(super) fn draw_closed_menu(&mut self, ui: &mut egui::Ui, project: &Project) {
        ui.menu_button("Closed Panels", |ui| {
            let mut reopen = None;
            let mut items: Vec<_> = self
                .closed
                .iter()
                .filter_map(|&id| project.get(id).filter(|_| panel_eligible(project, id)))
                .collect();
            items.sort_by_cached_key(|item| item.title.to_lowercase());
            if items.is_empty() {
                ui.add_enabled(false, egui::Button::new("No closed panels"));
            }
            for item in items {
                if ui.button(&item.title).clicked() {
                    reopen = Some(item.id);
                    ui.close();
                }
            }
            if let Some(id) = reopen {
                self.open(project, &[id]);
            }
        });
    }

    pub(super) fn editor_body_ids(&self, id: Uuid) -> impl Iterator<Item = egui::Id> + '_ {
        self.panels
            .iter()
            .filter(move |panel| panel.item() == Some(id))
            .map(move |panel| panel.body_id(id))
    }

    pub(super) fn repaint(&self, ctx: &egui::Context) {
        for panel in &self.panels {
            ctx.request_repaint_of(panel.viewport);
        }
    }

    pub(super) fn open_items(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.panels.iter().filter_map(ReferencePanel::item)
    }

    pub(super) fn contains(&self, viewport: ViewportId, id: Uuid) -> bool {
        self.panels
            .iter()
            .any(|panel| panel.viewport == viewport && panel.item() == Some(id))
    }

    pub(super) fn open(&mut self, project: &Project, selection: &[Uuid]) -> bool {
        let mut opened = false;
        for &id in selection.iter().filter(|&&id| panel_eligible(project, id)) {
            self.show_target(Some(ReferenceTarget::Item(id)));
            opened = true;
        }
        opened
    }

    pub(super) fn open_find(
        &mut self,
        project: &Project,
        id: Uuid,
        range: Option<std::ops::Range<usize>>,
    ) -> bool {
        if !self.open(project, &[id]) {
            return false;
        }
        let panel = self.panels.last_mut().expect("opened reference panel");
        panel.focus_requested = true;
        panel.find_match = range;
        true
    }

    pub(super) fn open_project_bookmarks(
        &mut self,
        project: &Project,
        orientation: ReferencePanelOrientation,
    ) {
        let bookmark = self
            .panels
            .iter()
            .rev()
            .filter(|panel| panel.layout.is_some_and(|layout| layout.bookmarks))
            .find_map(|panel| {
                project_bookmarks(project).find(|bookmark| panel.matches_bookmark(bookmark))
            })
            .or_else(|| project_bookmarks(project).next());
        let panel = self.show_target(bookmark.map(|bookmark| bookmark.target.clone()));
        if let Some(bookmark) = bookmark {
            panel.select_bookmark(bookmark);
            panel.project_bookmarks.select(bookmark.id);
        }
        panel
            .layout
            .get_or_insert_with(|| ReferencePanelLayout {
                orientation,
                ..Default::default()
            })
            .bookmarks = true;
        panel.focus_requested = true;
    }

    fn show_target(&mut self, target: Option<ReferenceTarget>) -> &mut ReferencePanel {
        if let Some(index) = self.panels.iter().position(|panel| panel.target == target) {
            let mut panel = self.panels.remove(index);
            panel.focus_requested = true;
            self.panels.push(panel);
        } else {
            let layout = match &target {
                Some(ReferenceTarget::Item(id)) => self.session.layouts.get(id).copied(),
                _ => None,
            };
            self.panels.push(ReferencePanel {
                target,
                viewport: ViewportId::from_hash_of(Uuid::new_v4()),
                bookmark: None,
                external_title: String::new(),
                external_preview: ExternalPreview::default(),
                external_instance: Uuid::new_v4(),
                web_requested: false,
                #[cfg(target_os = "macos")]
                native_window: None,
                initial_builder: None,
                observed_geometry: None,
                layout,
                media: MediaViewer::default(),
                focus_requested: false,
                find_match: None,
                title_draft: None,
                focus_title: false,
                page_view: None,
                typewriter: false,
                linked_comments: Default::default(),
                document_bookmarks: Default::default(),
                project_bookmarks: Default::default(),
                snapshot_capture: Default::default(),
            });
        }
        let panel = self.panels.last_mut().unwrap();
        if let Some(id) = panel.item() {
            self.closed.retain(|closed| *closed != id);
        }
        panel
    }

    pub(super) fn invalidate_media(&mut self, id: Uuid) {
        if let Some(panel) = self
            .panels
            .iter_mut()
            .find(|panel| panel.item() == Some(id))
        {
            panel.media.invalidate_item(id);
        }
    }

    pub(super) fn draw(
        &mut self,
        ctx: &egui::Context,
        workspace: &mut Workspace,
        editing: bool,
    ) -> (bool, bool) {
        let owner = ctx.viewport_id();
        #[cfg(target_os = "macos")]
        let tab_identity = tab_identity(workspace.project.id, owner);
        let mut quit = false;
        let mut toggle_floating = false;
        let composition = workspace.focus.is_some();
        let floating = self.floating(composition);
        #[cfg(target_os = "macos")]
        let mut bookmark_drop = None;
        #[cfg(target_os = "macos")]
        let native_bookmark_drag = {
            let payload = document_bookmarks::BookmarkDrop::current(ctx);
            if (payload.is_some() || self.bookmark_drag.is_some())
                && let Some(pointer) = super::project_windows::NativePointer::read()
            {
                if pointer.down {
                    self.bookmark_drag = payload;
                    self.bookmark_drag.is_some()
                } else if let Some(payload) =
                    self.bookmark_drag.take().filter(|_| payload.is_some())
                {
                    bookmark_drop = Some((pointer, payload));
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        let session = &mut self.session;
        let closed = &mut self.closed;
        let mut switches = Vec::new();
        let mut open_bookmarks = Vec::new();
        self.panels.retain_mut(|panel| {
            let item_id = panel.item();
            let item = item_id.and_then(|id| workspace.project.get(id));
            if item_id.is_some() && item.is_none() {
                return false;
            }
            if matches!(panel.target, Some(ReferenceTarget::External(_)))
                && let Some(bookmark) = panel.bookmark.and_then(|id| {
                    project_bookmarks::rows(&workspace.project)
                        .find(|row| row.id == id && Some(&row.target) == panel.target.as_ref())
                })
            {
                panel.external_title.clone_from(&bookmark.title);
            }
            let title = match &panel.target {
                Some(ReferenceTarget::Item(_)) => item.unwrap().title.clone(),
                Some(ReferenceTarget::External(url)) => external_title(&panel.external_title, url),
                None => "Project Bookmarks".into(),
            };
            let ordinary = item.is_some_and(editable);
            let metadata_allowed =
                item.is_some_and(|item| matches!(item.kind, Kind::Text | Kind::Folder));
            let layout = *panel.layout.get_or_insert_with(|| ReferencePanelLayout {
                orientation: workspace.preferences.reference_panel_orientation,
                ..Default::default()
            });
            let last_size = if layout.bookmarks {
                workspace.preferences.last_reference_bookmark_panel_size
            } else {
                workspace.preferences.last_reference_panel_size
            };
            let builder = panel.initial_builder.get_or_insert_with(|| {
                let own = panel
                    .observed_geometry
                    .or_else(|| item_id.and_then(|id| session.geometry.get(&id).copied()));
                let position = own
                    .or(session.last_geometry)
                    .map(|geometry| geometry.position);
                let size = own.map(|geometry| geometry.size).or(last_size).or_else(|| {
                    (!layout.bookmarks)
                        .then(|| session.last_geometry.map(|geometry| geometry.size))
                        .flatten()
                });
                place_panel(
                    ViewportBuilder::default(),
                    ctx,
                    position,
                    size,
                    layout.bookmarks,
                )
            });
            let builder = builder
                .clone()
                .with_min_inner_size(min_size(ctx, layout.bookmarks))
                .with_title(format!("Quick Reference — {title}"));
            #[cfg(not(target_os = "macos"))]
            let builder = builder.with_window_level(if floating {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            });
            let owner = ctx.viewport_id();
            let close = ctx.show_viewport_immediate(panel.viewport, builder, |ui, class| {
                #[cfg(target_os = "macos")]
                let _web_frame = (class == ViewportClass::Immediate)
                    .then(|| crate::copyholders::external::web::Frame::begin(ui.ctx()));
                #[cfg(target_os = "macos")]
                if class == ViewportClass::Immediate {
                    crate::copyholders::external::macos::begin(ui.ctx());
                }
                crate::copyholders::external::register_project(
                    ui.ctx(),
                    workspace.project.id,
                    workspace.path.as_deref(),
                    owner,
                );
                if class == ViewportClass::Immediate
                    && let Some(geometry) = read_geometry(ui.ctx())
                    && panel.observed_geometry != Some(geometry)
                {
                    if let Some(id) = item_id {
                        if panel.observed_geometry.is_some() || session.last_geometry.is_none() {
                            session.last_geometry = Some(geometry);
                        }
                        session.geometry.insert(id, geometry);
                    }
                    if panel.observed_geometry.is_some() || last_size.is_none() {
                        remember_panel_size(workspace, layout.bookmarks, geometry.size);
                    }
                    panel.observed_geometry = Some(geometry);
                }
                if class == ViewportClass::Immediate {
                    #[cfg(target_os = "macos")]
                    {
                        let window = eframe::macos_window_number(ui.ctx());
                        if window.is_some()
                            && panel.native_window != window
                            && eframe::macos_set_viewport_tab_identity(
                                ui.ctx(),
                                panel.viewport,
                                &tab_identity,
                            )
                        {
                            panel.native_window = window;
                        }
                        if !eframe::macos_viewport_is_tabbed(ui.ctx(), panel.viewport) {
                            eframe::macos_set_viewport_floating(ui.ctx(), panel.viewport, floating);
                        }
                    }
                    let pressed = take_float_panels_shortcut(ui.ctx());
                    toggle_floating |= editing && pressed;
                }
                let reveal_shortcut = if cfg!(target_os = "macos") {
                    Modifiers::ALT | Modifiers::MAC_CMD
                } else {
                    Modifiers::ALT | Modifiers::COMMAND
                };
                if class == ViewportClass::Immediate
                    && editing
                    && take_shortcut(ui.ctx(), reveal_shortcut, Key::R)
                {
                    workspace.reveal_reference_in_binder(ui.ctx(), owner, item_id);
                }
                quit |= take_quit_shortcut(ui.ctx());
                if editing {
                    super::linguistic_focus::shortcut(ui.ctx());
                    if class == ViewportClass::Immediate {
                        workspace.find.begin_window(ui.ctx());
                        workspace.begin_formatting_finder(ui.ctx(), true);
                        workspace.find.window_open_shortcut(ui.ctx());
                    }
                }
                if class == ViewportClass::Immediate
                    && (ui.input(|input| input.viewport().close_requested())
                        || ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::W)))
                {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    return true;
                }
                let focus = std::mem::take(&mut panel.focus_requested);
                if focus && class == ViewportClass::Immediate {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Focus);
                }
                #[cfg(target_os = "macos")]
                let mut zoom_window = false;
                #[cfg(target_os = "macos")]
                let mut tab_action = None;
                #[cfg(target_os = "macos")]
                {
                    panel.media.reference_zoom = None;
                }
                let zoom_target = item_id.map_or_else(
                    || panel.body_id(panel.external_instance),
                    |item| panel.body_id(item),
                );
                if class == ViewportClass::Immediate && editing {
                    super::editor_zoom::workspace(
                        ui,
                        workspace.project.id,
                        workspace.preferences.default_text_zoom,
                    );
                    super::editor_zoom::shortcuts(ui, zoom_target);
                }
                #[cfg(target_os = "macos")]
                if class == ViewportClass::Immediate {
                    panel.document_bookmarks.native_drag = native_bookmark_drag;
                    panel.document_bookmarks.native_drop =
                        bookmark_drop.as_ref().and_then(|(pointer, payload)| {
                            Some((pointer.position_in_owner(ui.ctx())?, payload.clone()))
                        });
                }
                let close = egui::CentralPanel::default()
                    .show_inside(ui, |ui| {
                        #[cfg(target_os = "macos")]
                        if class == ViewportClass::Immediate {
                            ui.menu_button(tr("Window"), |ui| {
                                if ui.add_enabled(editing, egui::Button::new("Zoom")).clicked() {
                                    zoom_window = true;
                                    ui.close();
                                }
                                tab_action = tab_menu(ui, panel.viewport, editing);
                            });
                        }
                        if editing {
                            ui.menu_button(tr("Find"), |ui| {
                                workspace.find.menu(ui);
                                ui.separator();
                                workspace.find.formatting.menu(ui);
                            });
                            ui.menu_button("Documents", |ui| {
                                panel.snapshot_capture.menu(
                                    ui,
                                    workspace,
                                    item_id.as_slice(),
                                    true,
                                    true,
                                );
                            });
                            ui.menu_button(tr("View"), |ui| {
                                super::editor_zoom::commands(ui, zoom_target);
                                #[cfg(target_os = "macos")]
                                panel.external_preview.web_commands(ui);
                            });
                        }
                        if class == ViewportClass::EmbeddedWindow && ui.button(tr("Close")).clicked() {
                            return true;
                        }
                        ui.add_enabled_ui(editing, |ui| {
                            ui.horizontal(|ui| {
                                if matches!(panel.target, Some(ReferenceTarget::External(_))) {
                                    ui.add(crate::ToolbarIcon::LinkHorizontal.image(ui, ui.visuals().text_color()))
                                        .on_hover_text("External Bookmark");
                                    ui.add(egui::Label::new(&title).truncate().selectable(false));
                                    return;
                                }
                                let icon = ui
                                    .add(
                                        egui::Button::new("▤").sense(egui::Sense::click_and_drag()),
                                    )
                                    .on_hover_text("Option-drag to an editor header");
                                icon.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        editing,
                                        "Document menu",
                                    )
                                });
                                egui::Popup::menu(&icon).show(|ui| {
                                    if ui
                                        .add_enabled(
                                            item_id.is_some(),
                                            egui::Button::new("Reveal in Binder")
                                                .shortcut_text("⌥⌘R"),
                                        )
                                        .clicked()
                                    {
                                        workspace.reveal_reference_in_binder(
                                            ui.ctx(),
                                            owner,
                                            item_id,
                                        );
                                        ui.close();
                                    }
                                    panel.snapshot_capture.menu(
                                        ui,
                                        workspace,
                                        item_id.as_slice(),
                                        false,
                                        true,
                                    );
                                });
                                if let Some(id) = item_id {
                                    if class == ViewportClass::Immediate
                                        && icon.drag_started_by(egui::PointerButton::Primary)
                                        && super::project_windows::NativePointer::read()
                                            .is_some_and(|pointer| pointer.down && pointer.option)
                                    {
                                        workspace.copyholders.start_drag(owner, ui.ctx(), id);
                                    }
                                    if ordinary {
                                        panel.draw_title(ui, workspace, id, &title);
                                    } else {
                                        ui.add(egui::Label::new(&title).truncate());
                                    }
                                }
                            });
                        });
                        let mut layout = layout;
                        if metadata_allowed {
                            panel.linked_comments.update_layout(
                                &mut layout,
                                item_id
                                    .and_then(|id| workspace.project.get(id))
                                    .is_some_and(comments_eligible),
                            );
                            ui.add_enabled_ui(editing, |ui| {
                                panel.draw_layout_controls(ui, workspace, &mut layout);
                                if layout.mode != ReferencePanelMode::Bookmarks {
                                    panel.document_bookmarks.commit(ui.ctx(), workspace);
                                }
                            });
                            ui.separator();
                        }
                        if matches!(panel.target, Some(ReferenceTarget::External(_))) {
                            ui.add_enabled_ui(editing, |ui| {
                                ui.toggle_value(&mut layout.bookmarks, "Project Bookmarks");
                            });
                        } else if !metadata_allowed {
                            layout.mode = ReferencePanelMode::EditorOnly;
                        }
                        if layout.bookmarks {
                            let (sidebar, content) = draw_split(
                                ui,
                                true,
                                &mut layout.sidebar_percent,
                                "bookmark divider",
                                editing,
                            );
                            let mut sidebar = child_region(ui, "project bookmarks", sidebar);
                            let chosen = sidebar
                                .add_enabled_ui(editing, |ui| {
                                    let initial = project_bookmarks(&workspace.project)
                                        .find(|row| panel.matches_bookmark(row))
                                        .map(|row| row.id);
                                    panel.project_bookmarks.draw(
                                        ui,
                                        workspace,
                                        initial,
                                        panel.document_bookmarks.native_drop.as_ref(),
                                        panel.document_bookmarks.native_drag,
                                    )
                                })
                                .inner;
                            if let Some(chosen) = chosen.filter(|chosen| match chosen {
                                project_bookmarks::Change::Show(row, false) => {
                                    panel.bookmark != Some(row.id)
                                        || panel.target.as_ref() != Some(&row.target)
                                }
                                _ => true,
                            }) {
                                let (bookmark, focus_title) = match chosen {
                                    project_bookmarks::Change::Show(bookmark, focus) => {
                                        (Some(bookmark), focus)
                                    }
                                    project_bookmarks::Change::Clear => (None, false),
                                };
                                let target = bookmark.as_ref().map(|row| row.target.clone());
                                if let Some(id) = panel.item() {
                                    session.layouts.insert(id, layout);
                                }
                                panel.document_bookmarks.commit(ui.ctx(), workspace);
                                panel.document_bookmarks = Default::default();
                                if let Some(ReferenceTarget::Item(id)) = &target
                                    && let Some(saved) = session.layouts.get(id)
                                    && (layout.mode == ReferencePanelMode::Bookmarks
                                        || saved.mode == ReferencePanelMode::Bookmarks)
                                {
                                    layout = ReferencePanelLayout {
                                        bookmarks: true,
                                        ..*saved
                                    };
                                }
                                panel.media.leave_pane(false);
                                panel.linked_comments.retarget();
                                if let Some(bookmark) = bookmark {
                                    panel.select_bookmark(&bookmark);
                                } else {
                                    panel.target = None;
                                    panel.bookmark = None;
                                    panel.external_title.clear();
                                    panel.external_preview = Default::default();
                                    panel.external_instance = Uuid::new_v4();
                                    panel.web_requested = false;
                                }
                                panel.title_draft =
                                    focus_title.then(|| project_bookmarks::NEW_TITLE.to_owned());
                                panel.focus_title = focus_title;
                                if let Some(target) = target {
                                    switches.push((panel.viewport, target));
                                }
                                ui.ctx().request_repaint();
                            }
                            let mut content = child_region(ui, "reference content", content);
                            panel.draw_content(
                                &mut content,
                                workspace,
                                &mut layout,
                                focus,
                                editing,
                            );
                        } else {
                            panel.draw_content(ui, workspace, &mut layout, focus, editing);
                        }
                        if let Some(target) = panel.document_bookmarks.open_item.take() {
                            open_bookmarks.push(target);
                        }
                        if layout.bookmarks != panel.layout.unwrap_or_default().bookmarks
                            && let Some(geometry) = panel.observed_geometry
                        {
                            remember_panel_size(workspace, layout.bookmarks, geometry.size);
                        }
                        panel.layout = Some(layout);
                        if let Some(id) = panel.item() {
                            session.layouts.insert(id, layout);
                        }
                        false
                    })
                    .inner;
                #[cfg(target_os = "macos")]
                if class == ViewportClass::Immediate {
                    let zoom = match panel.media.reference_zoom {
                        Some(eframe::ViewportZoom::Image { .. })
                            if panel.layout.is_some_and(|layout| {
                                layout.mode != ReferencePanelMode::EditorOnly
                            }) =>
                        {
                            None
                        }
                        request => request,
                    }
                    .or_else(|| panel.page_view_zoom(ui.ctx(), &workspace.project));
                    eframe::macos_set_viewport_zoom(ui.ctx(), panel.viewport, zoom);
                    if zoom_window {
                        eframe::macos_perform_viewport_zoom(ui.ctx(), panel.viewport);
                    }
                    if let Some(action) = tab_action {
                        action.perform(ui.ctx(), panel.viewport);
                    }
                }
                if editing && class == ViewportClass::Immediate {
                    let target = panel.item();
                    panel
                        .snapshot_capture
                        .shortcut(ui.ctx(), workspace, target.as_slice(), true);
                }
                panel.snapshot_capture.draw_feedback(ui.ctx(), workspace);
                if editing && class == ViewportClass::Immediate {
                    workspace.append_selection_dialog(ui.ctx());
                }
                if editing && class == ViewportClass::Immediate {
                    workspace.find.end_window(ui.ctx());
                    workspace.finish_formatting_finder(ui, true);
                }
                super::linguistic_focus::observe_window(ui.ctx());
                close
            });
            if close {
                workspace.cancel_append_prompt(panel.viewport);
                panel.document_bookmarks.commit(ctx, workspace);
                if let Some(id) = panel.item() {
                    closed.push(id);
                }
                ctx.request_repaint_of(owner);
            }
            !close
        });
        for (viewport, target) in switches {
            if let ReferenceTarget::Item(id) = &target {
                closed.retain(|closed_item| closed_item != id);
            }
            self.panels.retain(|panel| {
                if panel.viewport != viewport && panel.target.as_ref() == Some(&target) {
                    ctx.send_viewport_cmd_to(panel.viewport, ViewportCommand::Close);
                    false
                } else {
                    true
                }
            });
            // A replaced target may also have drawn this frame.
            if let ReferenceTarget::Item(id) = target
                && let Some(panel) = self.panels.iter().find(|panel| panel.viewport == viewport)
            {
                if let Some(layout) = panel.layout {
                    session.layouts.insert(id, layout);
                }
                if let Some(geometry) = panel.observed_geometry {
                    session.geometry.insert(id, geometry);
                }
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(payload) = document_bookmarks::BookmarkDrop::current(ctx)
            && super::project_windows::NativePointer::read().is_some_and(|pointer| pointer.down)
        {
            self.bookmark_drag = Some(payload);
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        if !open_bookmarks.is_empty() {
            self.open(&workspace.project, &open_bookmarks);
            ctx.request_repaint_of(owner);
        }
        #[cfg(target_os = "macos")]
        self.restore_tabs(ctx);
        (quit, toggle_floating)
    }
}

#[cfg(any(target_os = "macos", test))]
fn tab_identity(project: Uuid, owner: ViewportId) -> String {
    format!("Scribbler Quick Reference/{project}/{owner:?}")
}

#[cfg(target_os = "macos")]
fn tab_menu(
    ui: &mut egui::Ui,
    viewport: ViewportId,
    editing: bool,
) -> Option<eframe::ViewportTabAction> {
    use eframe::ViewportTabAction;

    let tabbed = eframe::macos_viewport_is_tabbed(ui.ctx(), viewport);
    for (label, enabled, action) in [
        (
            "Merge All Windows",
            true,
            ViewportTabAction::MergeAllWindows,
        ),
        (
            "Move Tab to New Window",
            tabbed,
            ViewportTabAction::MoveTabToNewWindow,
        ),
        ("Show Tab Bar", true, ViewportTabAction::ShowTabBar),
    ] {
        if ui
            .add_enabled(editing && enabled, egui::Button::new(label))
            .clicked()
        {
            ui.close();
            return Some(action);
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
fn snapshot_tabs(
    windows: &[isize],
    selected: Option<isize>,
    mut item: impl FnMut(isize) -> Option<Uuid>,
) -> Option<ReferencePanelTabs> {
    (windows.len() >= 2).then(|| ReferencePanelTabs {
        items: windows.iter().copied().filter_map(&mut item).collect(),
        selected: selected.and_then(item),
    })
}

#[cfg(any(target_os = "macos", test))]
fn tab_restore_plan<T>(
    tabs: &ReferencePanelTabs,
    mut resolve: impl FnMut(Uuid) -> Option<T>,
) -> Option<(Vec<T>, T, Vec<T>)> {
    let mut seen = std::collections::HashSet::new();
    let mut members: Vec<_> = tabs
        .items
        .iter()
        .copied()
        .filter(|id| seen.insert(*id))
        .filter_map(|id| Some((id, resolve(id)?)))
        .collect();
    if members.is_empty() {
        return None;
    }
    let anchor_index = members
        .iter()
        .position(|(id, _)| Some(*id) == tabs.selected)
        .unwrap_or(0);
    let after = members.split_off(anchor_index + 1);
    let (_, anchor) = members.pop()?;
    Some((
        members.into_iter().map(|(_, panel)| panel).collect(),
        anchor,
        after.into_iter().map(|(_, panel)| panel).collect(),
    ))
}

impl ReferencePanel {
    fn body_id(&self, id: Uuid) -> egui::Id {
        egui::Id::new((self.viewport, id, "reference body"))
    }

    #[cfg(target_os = "macos")]
    fn page_view_zoom(
        &self,
        ctx: &egui::Context,
        project: &Project,
    ) -> Option<eframe::ViewportZoom> {
        self.page_view
            .filter(|choice| choice.enabled && !choice.facing)?;
        let id = self
            .item()
            .filter(|&id| project.get(id).is_some_and(editable))?;
        super::page_view::window_zoom_width(ctx, self.body_id(id))
            .map(eframe::ViewportZoom::DocumentWidth)
    }

    fn item(&self) -> Option<Uuid> {
        match &self.target {
            Some(ReferenceTarget::Item(id)) => Some(*id),
            _ => None,
        }
    }

    fn draw_layout_controls(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        layout: &mut ReferencePanelLayout,
    ) {
        use ReferencePanelMode::{Bookmarks, CommentsFootnotes, EditorOnly, Notes, Synopsis};
        use ReferencePanelOrientation::{SideBySide, Stacked};

        let previous = layout.mode;
        let comments = self
            .item()
            .and_then(|id| workspace.project.get(id))
            .is_some_and(comments_eligible);
        ui.horizontal_wrapped(|ui| {
            let mode = match layout.mode {
                EditorOnly => "Editor Only",
                Notes => "Notes",
                Synopsis => "Synopsis",
                Bookmarks => "Bookmarks",
                CommentsFootnotes => "Comments/Footnotes",
            };
            egui::ComboBox::from_id_salt("reference metadata")
                .selected_text(mode)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut layout.mode, EditorOnly, "Editor Only");
                    ui.selectable_value(&mut layout.mode, Notes, "Notes");
                    ui.selectable_value(&mut layout.mode, Synopsis, "Synopsis");
                    ui.selectable_value(&mut layout.mode, Bookmarks, "Bookmarks");
                    if comments {
                        ui.selectable_value(
                            &mut layout.mode,
                            CommentsFootnotes,
                            "Comments/Footnotes",
                        );
                    }
                });
            ui.menu_button(tr("Split"), |ui| {
                for (orientation, label) in [(SideBySide, "Side by Side"), (Stacked, "Stacked")] {
                    if ui
                        .selectable_label(layout.orientation == orientation, label)
                        .clicked()
                    {
                        if layout.mode == EditorOnly {
                            super::beep();
                        } else {
                            layout.orientation = orientation;
                            workspace.preferences.reference_panel_orientation = orientation;
                        }
                        ui.close();
                    }
                }
            });
            ui.toggle_value(&mut layout.bookmarks, "Project Bookmarks");
        });
        if previous == CommentsFootnotes && layout.mode != previous {
            self.linked_comments.leave_pane();
        }
    }

    fn matches_bookmark(&self, bookmark: &Bookmark) -> bool {
        self.target.as_ref() == Some(&bookmark.target)
            && self.bookmark.is_none_or(|id| bookmark.id == id)
    }

    fn select_bookmark(&mut self, bookmark: &Bookmark) {
        if self.target.as_ref() != Some(&bookmark.target) {
            self.external_preview = ExternalPreview::default();
            self.external_instance = Uuid::new_v4();
            self.web_requested = false;
        }
        self.target = Some(bookmark.target.clone());
        self.bookmark = Some(bookmark.id);
        self.external_title.clone_from(&bookmark.title);
    }

    fn draw_content(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        layout: &mut ReferencePanelLayout,
        focus: bool,
        editing: bool,
    ) {
        let Some(item) = self.item() else {
            if let Some(target @ ReferenceTarget::External(address)) = &self.target {
                let zoom = self.body_id(self.external_instance);
                ui.add_enabled_ui(editing, |ui| {
                    let web = url::Url::parse(address)
                        .is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
                    if web && target.validate().is_err() {
                        ui.label("Unresolved Link");
                        return;
                    }
                    if web && !self.web_requested {
                        self.web_requested =
                            workspace.preferences.automatically_load_bookmark_web_pages
                                || ui.button("Load Web Page").clicked();
                        if !self.web_requested {
                            return;
                        }
                    }
                    self.external_preview.draw_with_find(
                        ui,
                        address,
                        &mut self.media,
                        (self.external_instance, zoom),
                        workspace
                            .preferences
                            .allow_limited_copyholder_web_navigation,
                        Some(&mut workspace.find),
                    );
                });
            } else {
                self.linked_comments.update_layout(layout, false);
            }
            return;
        };
        let comments = workspace.project.get(item).is_some_and(comments_eligible);
        self.linked_comments.update_layout(layout, comments);
        let mode = layout.mode;
        let body_id = self.body_id(item);
        if comments {
            linked_comments::enable(ui.ctx(), body_id);
            ui.add_enabled_ui(editing, |ui| {
                self.linked_comments.history(ui, workspace, item, body_id);
                self.linked_comments
                    .add_menu(ui, workspace, item, body_id, layout);
            });
        }
        if mode == ReferencePanelMode::EditorOnly {
            self.draw_body(ui, workspace, item, focus, editing, true);
            if comments && editing {
                self.linked_comments
                    .receive_creation(ui, workspace, item, body_id, layout);
                self.linked_comments
                    .receive_anchor(ui, workspace, item, body_id, layout);
                self.linked_comments
                    .draw_popover(ui, workspace, item, body_id);
            }
            return;
        }
        let horizontal = layout.orientation == ReferencePanelOrientation::SideBySide;
        let (body, metadata) = draw_split(
            ui,
            horizontal,
            &mut layout.divider_percent,
            "metadata divider",
            editing,
        );
        let mut body = child_region(ui, "body region", body);
        if mode == ReferencePanelMode::CommentsFootnotes {
            workspace.find.include_linked(body_id);
        }
        self.draw_body(&mut body, workspace, item, focus, editing, false);
        if let Some((note, selection)) = workspace.find.take_linked_match(body_id) {
            self.linked_comments.select_find_match(note, selection);
        }
        if comments && editing {
            self.linked_comments
                .receive_creation(&body, workspace, item, body_id, layout);
            self.linked_comments
                .receive_anchor(&body, workspace, item, body_id, layout);
        }
        let mut metadata = child_region(ui, "metadata region", metadata);
        metadata.add_enabled_ui(editing, |ui| {
            ui.push_id(item, |ui| match layout.mode {
                ReferencePanelMode::EditorOnly => {}
                ReferencePanelMode::Bookmarks => {
                    self.document_bookmarks.draw(ui, workspace, item);
                }
                ReferencePanelMode::CommentsFootnotes => {
                    self.linked_comments
                        .draw_cards(ui, workspace, item, body_id, layout);
                }
                ReferencePanelMode::Notes => {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        workspace.draw_document_notes(ui, item, false, false);
                    });
                }
                ReferencePanelMode::Synopsis => {
                    egui::ScrollArea::vertical()
                        .show(ui, |ui| workspace.draw_reference_synopsis(ui, item));
                }
            });
        });
        if comments && editing {
            self.linked_comments
                .draw_popover(&mut body, workspace, item, body_id);
        }
    }

    fn draw_body(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        id: Uuid,
        focus: bool,
        editing: bool,
        editor_only: bool,
    ) {
        if workspace.project.get(id).is_some_and(comments_eligible) {
            ui.add_enabled_ui(editing, |ui| {
                let body = self.body_id(id);
                if let Some(item) = workspace.project.get(id)
                    && let Some(range) = self
                        .find_match
                        .take()
                        .filter(|range| item.text.get(range.clone()).is_some())
                {
                    workspace
                        .find
                        .select_literal(ui.ctx(), body, &item.text, range, true);
                }
                let permit_history = self.title_draft.is_none()
                    && !self.linked_comments.editor_focused(ui.ctx(), body)
                    && (editor_only
                        || ui.memory(|memory| memory.has_focus(body))
                        || crate::rich_view::table_structure::has_focus(ui, body));
                let choice = self
                    .page_view
                    .get_or_insert(workspace.preferences.page_view.new_project);
                if editing
                    && ui.input_mut(|input| {
                        input.consume_key(
                            Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
                            Key::P,
                        )
                    })
                {
                    choice.enabled = !choice.enabled;
                }
                ui.horizontal(|ui| {
                    ui.checkbox(&mut choice.enabled, "Page View");
                    ui.checkbox(&mut choice.facing, "Two Pages Across");
                });
                workspace.draw_reference_body(
                    ui,
                    id,
                    body,
                    focus,
                    permit_history,
                    super::ReferenceBodyView::QuickReference(*choice, &mut self.typewriter),
                );
            });
        } else if let Some(item) = workspace.project.get(id)
            && (!item.text.is_empty()
                || !self.media.draw_reference_with_find(
                    ui,
                    item,
                    self.body_id(id),
                    &mut workspace.find,
                ))
        {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let body = super::editor_zoom::selectable_text(ui, self.body_id(id), &item.text);
                if focus {
                    body.request_focus();
                }
            });
        }
    }

    fn draw_title(
        &mut self,
        ui: &mut egui::Ui,
        workspace: &mut Workspace,
        item: Uuid,
        title: &str,
    ) {
        let id = egui::Id::new((self.viewport, "reference title"));
        if !ui.is_enabled() {
            ui.memory_mut(|memory| memory.surrender_focus(id));
            ui.heading(title);
            return;
        }
        if let Some(draft) = self.title_draft.as_mut() {
            let enter = ui.memory(|memory| memory.has_focus(id))
                && ui.input(|input| input.key_pressed(Key::Enter));
            let escape = ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
            let response = ui.add(
                egui::TextEdit::singleline(draft)
                    .id(id)
                    .font(egui::TextStyle::Heading)
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut self.focus_title) {
                response.request_focus();
            }
            if escape {
                response.surrender_focus();
                self.title_draft = None;
            } else if enter && let Some(title) = self.title_draft.take() {
                response.surrender_focus();
                workspace.commit_reference_title(item, title);
                ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
            } else if response.lost_focus() || response.clicked_elsewhere() {
                response.surrender_focus();
                self.title_draft = None;
            }
        } else {
            let response = ui
                .button(egui::RichText::new(title).heading())
                .on_hover_text("Edit title");
            if response.clicked() {
                self.title_draft = Some(title.to_owned());
                let mut state = egui::text_edit::TextEditState::default();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(title.chars().count()),
                    )));
                state.store(ui.ctx(), id);
                // AccessKit requires the focused widget to exist in this frame's tree.
                response.surrender_focus();
                self.focus_title = true;
                ui.ctx().request_repaint();
            }
        }
    }
}

fn remember_panel_size(workspace: &mut Workspace, bookmarks: bool, size: [i32; 2]) {
    if bookmarks {
        workspace.preferences.last_reference_bookmark_panel_size = Some(size);
    } else {
        workspace.preferences.last_reference_panel_size = Some(size);
    }
}

fn external_title(title: &str, address: &str) -> String {
    if title.is_empty() {
        local_bookmark_file(address)
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| address.to_owned())
    } else {
        title.to_owned()
    }
}

fn project_bookmarks(project: &Project) -> impl Iterator<Item = &Bookmark> {
    project_bookmarks::rows(project).filter(|row| project_bookmarks::resolved(project, row))
}

fn draw_split(
    ui: &mut egui::Ui,
    horizontal: bool,
    percent: &mut u8,
    salt: &'static str,
    editing: bool,
) -> (egui::Rect, egui::Rect) {
    let rect = ui.available_rect_before_wrap();
    let (first, second) = split_rect(rect, horizontal, *percent);
    let divider = if horizontal {
        egui::Rect::from_min_max(
            egui::pos2(first.right(), rect.top()),
            egui::pos2(second.left(), rect.bottom()),
        )
    } else {
        egui::Rect::from_min_max(
            egui::pos2(rect.left(), first.bottom()),
            egui::pos2(rect.right(), second.top()),
        )
    };
    let handle = ui.interact(divider, ui.id().with(salt), egui::Sense::drag());
    let cursor = if horizontal {
        egui::CursorIcon::ResizeHorizontal
    } else {
        egui::CursorIcon::ResizeVertical
    };
    let handle = handle.on_hover_and_drag_cursor(cursor);
    if editing
        && handle.dragged()
        && let Some(position) = handle.interact_pointer_pos()
    {
        let (offset, extent) = if horizontal {
            (position.x - rect.left(), rect.width())
        } else {
            (position.y - rect.top(), rect.height())
        };
        if extent > 0.0 {
            *percent = (offset / extent * 100.0).round().clamp(20.0, 80.0) as u8;
            ui.ctx().request_repaint();
        }
    }
    let (from, to) = if horizontal {
        (divider.center_top(), divider.center_bottom())
    } else {
        (divider.left_center(), divider.right_center())
    };
    let stroke = if handle.hovered() || handle.dragged() {
        ui.visuals().widgets.hovered.fg_stroke
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke
    };
    ui.painter().line_segment([from, to], stroke);

    (first, second)
}

fn split_rect(rect: egui::Rect, horizontal: bool, divider_percent: u8) -> (egui::Rect, egui::Rect) {
    let ratio = f32::from(divider_percent.clamp(20, 80)) / 100.0;
    let mut first = rect;
    let mut second = rect;
    let extent = if horizontal {
        rect.width()
    } else {
        rect.height()
    }
    .max(0.0);
    let gap = DIVIDER_THICKNESS.min(extent);
    let divider = (extent - gap) * ratio;
    if horizontal {
        first.max.x = rect.min.x + divider;
        second.min.x = first.max.x + gap;
    } else {
        first.max.y = rect.min.y + divider;
        second.min.y = first.max.y + gap;
    }
    (first, second)
}

fn child_region(ui: &mut egui::Ui, salt: &str, rect: egui::Rect) -> egui::Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}

fn comments_eligible(item: &Item) -> bool {
    quick_reference_snapshots::text_item(item) && item.attachments.is_empty()
}

pub(super) fn editable(item: &Item) -> bool {
    comments_eligible(item) && !item.script_mode()
}

pub(super) fn eligible(project: &Project, id: Uuid) -> bool {
    project.get(id).is_some_and(|item| item.kind == Kind::Text)
}

fn panel_eligible(project: &Project, id: Uuid) -> bool {
    project.get(id).is_some_and(panel_item_eligible)
}

pub(super) fn panel_item_eligible(item: &Item) -> bool {
    matches!(item.kind, Kind::Text | Kind::Folder)
}

fn read_geometry(ctx: &egui::Context) -> Option<ReferencePanelGeometry> {
    let (position, size) = ctx.input(|input| {
        let viewport = input.viewport();
        if viewport.minimized == Some(true)
            || viewport.maximized == Some(true)
            || viewport.fullscreen == Some(true)
        {
            return None;
        }
        Some((viewport.outer_rect?.min, viewport.inner_rect?.size()))
    })?;
    if !position.is_finite() || !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
        return None;
    }
    let scale = ctx.zoom_factor();
    Some(ReferencePanelGeometry {
        position: [
            (position.x * scale).round() as i32,
            (position.y * scale).round() as i32,
        ],
        size: [
            (size.x * scale).round() as i32,
            (size.y * scale).round() as i32,
        ],
    })
}

fn place_panel(
    builder: ViewportBuilder,
    ctx: &egui::Context,
    position: Option<[i32; 2]>,
    size: Option<[i32; 2]>,
    bookmarks: bool,
) -> ViewportBuilder {
    let min = min_size(ctx, bookmarks);
    let zoom = ctx.zoom_factor();
    let size = size.map_or(egui::vec2(500.0, 460.0), |size| {
        egui::vec2(size[0] as f32, size[1] as f32) / zoom
    });
    let display = position.and_then(|position| {
        let position = egui::pos2(position[0] as f32, position[1] as f32) / zoom;
        display_bounds(ctx)
            .into_iter()
            .find(|display| display.contains(position))
            .map(|display| (display, position))
    });
    let Some((display, position)) = display else {
        // Let the window manager place windows whose display is no longer available.
        let monitor = ctx.input(|input| input.viewport().monitor_size);
        let max_size = monitor.unwrap_or(egui::vec2(1920.0, 1080.0)).max(min);
        return builder.with_inner_size(size.clamp(min, max_size));
    };
    let decoration = egui::vec2(0.0, 36.0);
    let available = (display.size() - decoration).max(min);
    let size = size.clamp(min, available);
    let position = position.clamp(
        display.min,
        (display.max - size - decoration).max(display.min),
    );
    builder.with_position(position).with_inner_size(size)
}

#[cfg(target_os = "macos")]
fn display_bounds(ctx: &egui::Context) -> Vec<egui::Rect> {
    use objc2_foundation::NSRect;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
        fn CGDisplayBounds(display: u32) -> NSRect;
    }

    let mut count = 0;
    // Core Graphics supports a count-only query when the display buffer is null.
    if unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) } != 0 {
        return Vec::new();
    }
    let mut ids = vec![0; count as usize];
    // The buffer has capacity for the requested number of IDs. The list may shrink.
    if unsafe { CGGetActiveDisplayList(count, ids.as_mut_ptr(), &mut count) } != 0 {
        return Vec::new();
    }
    ids.truncate(count as usize);
    let zoom = ctx.zoom_factor();
    ids.into_iter()
        .map(|id| {
            // Each ID came from the active display list above.
            let bounds = unsafe { CGDisplayBounds(id) };
            egui::Rect::from_min_size(
                egui::pos2(bounds.origin.x as f32, bounds.origin.y as f32) / zoom,
                egui::vec2(bounds.size.width as f32, bounds.size.height as f32) / zoom,
            )
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn display_bounds(ctx: &egui::Context) -> Vec<egui::Rect> {
    ctx.input(|input| {
        input
            .viewport()
            .monitor_size
            .map(|size| egui::Rect::from_min_size(egui::Pos2::ZERO, size))
            .into_iter()
            .collect()
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use egui::{RawInput, ViewportEvent, ViewportInfo, epaint::Shape};
    use std::{cell::RefCell, rc::Rc};

    fn reveal_action(node: egui::accesskit::NodeId) -> egui::Event {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: node,
            data: None,
        })
    }

    fn reveal_menu(ctx: &egui::Context, workspace: &mut Workspace, panels: &mut ReferencePanels) {
        ctx.enable_accesskit();
        let mut draw = |events| {
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    panels.draw(ui.ctx(), workspace, true);
                },
            )
        };
        let node = |output: egui::FullOutput, labels: &[&str]| {
            let nodes = output.platform_output.accesskit_update.unwrap().nodes;
            nodes
                .iter()
                .find(|(_, node)| node.label().is_some_and(|label| labels.contains(&label)))
                .unwrap_or_else(|| {
                    let present: Vec<_> =
                        nodes.iter().filter_map(|(_, node)| node.label()).collect();
                    panic!("Missing {labels:?}. Visible labels {present:?}");
                })
                .0
        };
        draw(Vec::new());
        let menu = node(draw(Vec::new()), &["Document menu", "▤"]);
        let reveal = node(draw(vec![reveal_action(menu)]), &["Reveal in Binder ⌥⌘R"]);
        draw(vec![reveal_action(reveal)]);
    }

    #[test]
    fn quick_reference_reveal_qrv_t01_owning_binder_and_preserved_layout() {
        let other = Workspace::blank();
        let mut workspace = Workspace::blank();
        let primary = workspace.selected.unwrap();
        let secondary = Item::new("Second editor", Kind::Text);
        workspace.secondary = Some(secondary.id);
        let mut path = Item::new("Collapsed path", Kind::Folder);
        path.expanded = false;
        let mut nested = Item::new("Nested", Kind::Folder);
        nested.expanded = false;
        let target = Item::new("Reveal target", Kind::Text);
        let id = target.id;
        let path_id = path.id;
        let nested_id = nested.id;
        nested.children.push(target);
        path.children.push(nested);
        let mut unrelated = Item::new("Unrelated", Kind::Folder);
        unrelated.expanded = false;
        unrelated
            .children
            .push(Item::new("Hidden child", Kind::Text));
        let unrelated_id = unrelated.id;
        workspace.project.items[0]
            .children
            .extend([secondary, path, unrelated]);
        workspace.binder_visible = false;
        workspace.path = Some("owner.scbr".into());
        let mut panels = ReferencePanels::default();
        assert!(panels.open(&workspace.project, &[id]));
        let layout = ReferencePanelLayout {
            mode: ReferencePanelMode::Notes,
            divider_percent: 44,
            ..Default::default()
        };
        panels.panels[0].layout = Some(layout);
        let ctx = egui::Context::default();
        let secondary = workspace.secondary;
        let inspector = workspace.inspector_target();
        reveal_menu(&ctx, &mut workspace, &mut panels);
        assert!(workspace.binder_visible);
        assert_eq!(workspace.binder_reveal_selection, Some(id));
        assert_eq!(
            workspace
                .workspace_session()
                .unwrap()
                .binder_reveal_selection,
            Some(id)
        );
        assert_eq!(workspace.selected, Some(primary));
        assert_eq!(workspace.secondary, secondary);
        assert_eq!(workspace.inspector_target(), inspector);
        assert_eq!(panels.panels[0].item(), Some(id));
        assert_eq!(panels.panels[0].layout, Some(layout));
        assert!(other.binder_reveal_selection.is_none());
        let output = ctx.run_ui(RawInput::default(), |ui| workspace.draw_binder(ui));
        assert!(
            rendered_text(output)
                .iter()
                .any(|text| text == "Reveal target")
        );
        assert!(workspace.project.get(path_id).unwrap().expanded);
        assert!(workspace.project.get(nested_id).unwrap().expanded);
        assert!(!workspace.project.get(unrelated_id).unwrap().expanded);
    }

    fn send_reveal_shortcut(
        ctx: &egui::Context,
        workspace: &mut Workspace,
        panels: &mut ReferencePanels,
    ) {
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
            let modifiers = Modifiers {
                alt: true,
                mac_cmd: cfg!(target_os = "macos"),
                command: true,
                ctrl: !cfg!(target_os = "macos"),
                shift: false,
            };
            let mut input = RawInput {
                viewport_id: viewport.ids.this,
                modifiers,
                events: vec![egui::Event::Key {
                    key: Key::R,
                    physical_key: Some(Key::R),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            input.viewports.insert(
                viewport.ids.this,
                ViewportInfo {
                    parent: Some(viewport.ids.parent),
                    ..Default::default()
                },
            );
            let _ = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        });
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            panels.draw(ui.ctx(), workspace, true);
        });
    }

    #[test]
    fn quick_reference_reveal_qrv_t02_current_target_search_collection_and_shortcut() {
        let mut workspace = Workspace::blank();
        let previous = workspace.selected.unwrap();
        let item = Item::new("Current bookmark", Kind::Text);
        let id = item.id;
        workspace.project.items[0].children.push(item);
        let mut panels = ReferencePanels::default();
        assert!(panels.open(&workspace.project, &[previous]));
        panels.panels[0].target = Some(ReferenceTarget::Item(id));
        let ctx = egui::Context::default();
        workspace.search.query = "previous".into();
        reveal_menu(&ctx, &mut workspace, &mut panels);
        assert!(!workspace.search.active());
        assert_eq!(workspace.binder_reveal_selection, Some(id));
        workspace.binder_reveal_selection = None;
        send_reveal_shortcut(&ctx, &mut workspace, &mut panels);
        assert_eq!(workspace.binder_reveal_selection, Some(id));
        assert_eq!(workspace.selected, Some(previous));
    }

    #[test]
    fn quick_reference_reveal_qrv_t03_hoist_scope() {
        let mut workspace = Workspace::blank();
        let outside = workspace.selected.unwrap();
        let mut hoist = Item::new("Hoisted", Kind::Folder);
        let root = hoist.id;
        let mut nested = Item::new("Closed", Kind::Folder);
        let nested_id = nested.id;
        nested.expanded = false;
        let target = Item::new("Descendant", Kind::Text);
        let id = target.id;
        nested.children.push(target);
        hoist.children.push(nested);
        workspace.project.items[0].children.push(hoist);
        let ctx = egui::Context::default();
        for (target, retains_hoist) in [(id, true), (outside, false), (root, false)] {
            workspace.binder_hoist = Some((root, Default::default()));
            let _ = ctx.run_ui(RawInput::default(), |ui| {
                workspace.reveal_reference_in_binder(ui.ctx(), ViewportId::ROOT, Some(target));
                workspace.draw_binder(ui);
            });
            assert_eq!(workspace.binder_hoist.is_some(), retains_hoist);
            assert_eq!(workspace.binder_reveal_selection, Some(target));
            assert_eq!(workspace.selected, Some(outside));
            if let Some((_, overlay)) = &workspace.binder_hoist {
                assert_eq!(overlay.get(&nested_id), Some(&true));
            }
        }
    }

    #[test]
    fn quick_reference_reveal_qrv_t04_ineligible_previews_and_linked_binder_media() {
        let mut workspace = Workspace::blank();
        let mut panels = ReferencePanels::default();
        let ctx = egui::Context::default();
        for target in [
            None,
            Some(ReferenceTarget::External("file:///preview.pdf".into())),
        ] {
            panels.show_target(target);
            workspace.focus = Some(crate::FocusView {
                previous_fullscreen: false,
                paper_width: 700.0,
                dim: 0.65,
            });
            workspace.binder_visible = false;
            send_reveal_shortcut(&ctx, &mut workspace, &mut panels);
            assert!(workspace.focus.is_some());
            assert!(workspace.binder_reveal_selection.is_none());
            assert!(!workspace.binder_visible);
            panels.panels.clear();
        }
        let id = workspace.selected.unwrap();
        workspace.project.get_mut(id).unwrap().external_media = Some("reference.pdf".into());
        assert!(panels.open(&workspace.project, &[id]));
        ctx.set_embed_viewports(true);
        reveal_menu(&ctx, &mut workspace, &mut panels);
        assert_eq!(workspace.binder_reveal_selection, Some(id));
    }

    #[test]
    fn quick_reference_reveal_qrv_t05_binder_presentation_and_composition_exit() {
        let ctx = egui::Context::default();
        for (fullscreen, composition) in [(false, false), (true, false), (true, true)] {
            let mut workspace = Workspace::blank();
            workspace.binder_visible = false;
            if composition {
                workspace.focus = Some(crate::FocusView {
                    previous_fullscreen: false,
                    paper_width: 700.0,
                    dim: 0.65,
                });
            }
            let mut input = RawInput {
                time: Some(4.0),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&ViewportId::ROOT)
                .unwrap()
                .fullscreen = Some(fullscreen);
            let output = ctx.run_ui(input, |ui| {
                workspace.reveal_reference_in_binder(
                    ui.ctx(),
                    ViewportId::ROOT,
                    workspace.selected,
                );
            });
            let slide_out = fullscreen && !composition;
            assert_eq!(workspace.binder_visible, !slide_out);
            assert_eq!(workspace.binder_slide_out_until, slide_out.then_some(5.5));
            assert!(workspace.focus.is_none());
            let commands = &output.viewport_output[&ViewportId::ROOT].commands;
            assert!(!commands.contains(&ViewportCommand::Focus));
            assert_eq!(
                commands.contains(&ViewportCommand::Fullscreen(false)),
                composition
            );
        }
    }

    #[test]
    fn typewriter_scrolling_a04_quick_reference_is_local_and_resets_on_reopen() {
        use crate::typewriter::tests::{toggle, workspace_frame};

        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let context = egui::Context::default();
        let mut panels = ReferencePanels::default();
        assert!(panels.open(&workspace.project, &[id]));
        let panel = &mut panels.panels[0];
        assert!(!panel.typewriter);
        workspace_frame(&context, vec![], |ui| {
            panel.draw_body(ui, &mut workspace, id, true, true, true);
        });
        workspace_frame(&context, vec![toggle()], |ui| {
            panel.draw_body(ui, &mut workspace, id, false, true, true);
        });
        assert!(panel.typewriter);
        assert_eq!(workspace.project.editor_typewriter.panes, [false, false]);

        let session = panels.session(&workspace.project, true);
        panels.panels.clear();
        assert!(panels.open(&workspace.project, &[id]));
        assert!(!panels.panels[0].typewriter);
        panels.load(&workspace.project, session, true);
        assert!(!panels.panels[0].typewriter);
    }

    #[test]
    fn quick_reference_window_zoom_uses_single_page_width_only() {
        use scribbler::preferences::PageViewChoice;

        let workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        let mut panels = ReferencePanels::default();
        assert!(panels.open(&workspace.project, &[id]));
        let panel = &mut panels.panels[0];
        let choice = PageViewChoice {
            enabled: true,
            facing: false,
        };
        panel.page_view = Some(choice);
        let ctx = egui::Context::default();
        let paper = &workspace.project.direct_page_layout;
        let (width, height) = paper.paper.dimensions();
        let expected = if paper.landscape { height } else { width } + 80.0;
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| {
                super::super::page_view::draw(
                    ui,
                    panel.body_id(id),
                    super::super::page_view::View {
                        choice,
                        paper,
                        preferences: &workspace.preferences.page_view,
                        surface: super::super::page_view::Surface::QuickReference,
                    },
                    |_, _| {},
                );
            });
        });
        let Some(eframe::ViewportZoom::DocumentWidth(width)) =
            panel.page_view_zoom(&ctx, &workspace.project)
        else {
            panic!("Expected a one-page Zoom width");
        };
        assert_eq!(width, expected);
        panel.page_view.as_mut().unwrap().facing = true;
        assert!(panel.page_view_zoom(&ctx, &workspace.project).is_none());
        panel.page_view = Some(PageViewChoice::default());
        assert!(panel.page_view_zoom(&ctx, &workspace.project).is_none());
    }

    #[test]
    fn quick_reference_floating_shortcut_is_distinct_from_quit() {
        let ctx = egui::Context::default();
        let input = RawInput {
            events: vec![shortcut(Key::Q, FLOAT_PANELS_MODIFIERS)],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            assert!(!take_quit_shortcut(ui.ctx()));
            assert!(take_float_panels_shortcut(ui.ctx()));
            assert!(!take_float_panels_shortcut(ui.ctx()));
        });

        let ctx = egui::Context::default();
        let input = RawInput {
            events: vec![shortcut(
                Key::Q,
                Modifiers::COMMAND
                    | if cfg!(target_os = "macos") {
                        Modifiers::MAC_CMD
                    } else {
                        Modifiers::CTRL
                    },
            )],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            assert!(!take_float_panels_shortcut(ui.ctx()));
            assert!(take_quit_shortcut(ui.ctx()));
        });
    }

    fn shortcut(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn quick_reference_title_focus_is_present_in_each_accessibility_frame() {
        use egui::accesskit::{Action, ActionRequest, Role, TreeId};

        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        let title = workspace.project.get(id).unwrap().title.clone();
        let mut panels = ReferencePanels::default();
        assert!(panels.open(&workspace.project, &[id]));
        let panel = &mut panels.panels[0];
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut draw = |events| {
            let input = RawInput {
                events,
                ..Default::default()
            };
            let tree = ctx
                .run_ui(input, |ui| {
                    egui::CentralPanel::default().show_inside(ui, |ui| {
                        panel.draw_title(ui, &mut workspace, id, &title);
                    });
                })
                .platform_output
                .accesskit_update
                .unwrap();
            assert!(tree.nodes.iter().any(|(id, _)| *id == tree.focus));
            tree
        };

        let initial = draw(Vec::new());
        let button = initial
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Button && node.label() == Some(title.as_str()))
            .unwrap()
            .0;
        draw(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: button,
            data: None,
        })]);
        let editing = draw(Vec::new());
        assert!(
            editing
                .nodes
                .iter()
                .any(|(id, node)| { *id == editing.focus && node.role() == Role::TextInput })
        );
        draw(vec![shortcut(Key::Escape, Modifiers::NONE)]);
        let cancelled = draw(Vec::new());
        assert!(
            !cancelled
                .nodes
                .iter()
                .any(|(_, node)| node.role() == Role::TextInput)
        );
        assert_eq!(workspace.project.get(id).unwrap().title, title);
    }

    #[test]
    fn quick_reference_edits_share_item_and_text_undo_across_viewports() {
        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        let item = workspace.project.get_mut(id).unwrap();
        item.title = "Original".into();
        item.text = "Bold".into();
        item.rich_text.get_or_insert_with(Default::default).apply(
            &item.text,
            0..4,
            scribbler::rich_text::FormatChange::Bold(true),
        );
        let original_rich = item.rich_text.clone();
        let mut panels = ReferencePanels::default();
        assert!(panels.open(&workspace.project, &[id]));
        let viewport = panels.panels[0].viewport;
        let title_id = egui::Id::new((viewport, "reference title"));
        let reference = egui::Id::new((viewport, id, "reference body"));
        let main = egui::Id::new(("body", id, false));
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let reference_input = Rc::new(RefCell::new((None, Vec::new())));
        let reference_render = Rc::new(RefCell::new(Vec::new()));
        egui::Context::set_immediate_viewport_renderer({
            let reference_input = reference_input.clone();
            let reference_render = reference_render.clone();
            move |ctx, mut viewport| {
                let (focus, events) = reference_input.take();
                let mut input = RawInput {
                    viewport_id: viewport.ids.this,
                    events,
                    ..Default::default()
                };
                input.viewports.insert(
                    viewport.ids.this,
                    ViewportInfo {
                        parent: Some(viewport.ids.parent),
                        ..Default::default()
                    },
                );
                let output = ctx.run_ui(input, |ui| {
                    if let Some(focus) = focus {
                        ui.memory_mut(|memory| memory.request_focus(focus));
                    }
                    (viewport.viewport_ui_cb)(ui);
                });
                *reference_render.borrow_mut() = rendered_text(output);
            }
        });
        let draw = |workspace: &mut Workspace,
                    panels: &mut ReferencePanels,
                    main_focus: bool,
                    main_events: Vec<egui::Event>| {
            let input = RawInput {
                events: main_events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    if main_focus {
                        ui.memory_mut(|memory| memory.request_focus(main));
                    }
                    std::mem::swap(&mut workspace.reference_panels, panels);
                    workspace.edit_text_item(ui, id, false);
                    std::mem::swap(&mut workspace.reference_panels, panels);
                });
                assert_eq!(panels.draw(ui.ctx(), workspace, true), (false, false));
            });
            rendered_text(output)
        };

        panels.panels[0].title_draft = Some("Renamed".into());
        reference_input.replace((Some(title_id), vec![shortcut(Key::Enter, Modifiers::NONE)]));
        draw(&mut workspace, &mut panels, false, Vec::new());
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.id, id);
        assert_eq!(item.title, "Renamed");
        assert_eq!(workspace.binder_undo.len(), 1);
        assert_eq!(
            workspace.binder_history_entry(false).unwrap().label(),
            "Edit Title"
        );
        let renamed = draw(&mut workspace, &mut panels, false, Vec::new());
        assert!(renamed.iter().any(|label| label == "Renamed"));
        assert!(
            reference_render
                .borrow()
                .iter()
                .any(|label| label == "Renamed")
        );
        panels.panels[0].title_draft = Some("Renamed".into());
        reference_input.replace((Some(title_id), vec![shortcut(Key::Enter, Modifiers::NONE)]));
        draw(&mut workspace, &mut panels, false, Vec::new());
        assert_eq!(workspace.binder_undo.len(), 1);

        reference_input.replace((Some(reference), vec![egui::Event::Text(" panel".into())]));
        draw(&mut workspace, &mut panels, false, Vec::new());
        assert_eq!(workspace.project.get(id).unwrap().text, "Bold panel");
        let synced = draw(&mut workspace, &mut panels, false, Vec::new());
        assert!(synced.iter().any(|label| label == "Bold panel"));

        draw(
            &mut workspace,
            &mut panels,
            true,
            vec![egui::Event::Text(" main".into())],
        );
        assert_eq!(workspace.project.get(id).unwrap().text, "Bold panel main");
        assert!(
            reference_render
                .borrow()
                .iter()
                .any(|label| label == "Bold panel main")
        );

        let item = workspace.project.get_mut(id).unwrap();
        let rich_before_formatting = item.rich_text.clone();
        item.rich_text.as_mut().unwrap().apply(
            &item.text,
            0..4,
            scribbler::rich_text::FormatChange::Italic(true),
        );
        assert!(!workspace.shared_text_history.can_replay(item, false));
        item.rich_text = rich_before_formatting;

        reference_input.replace((Some(reference), vec![shortcut(Key::Z, Modifiers::COMMAND)]));
        draw(&mut workspace, &mut panels, false, Vec::new());
        assert_eq!(workspace.project.get(id).unwrap().text, "Bold panel");
        let restored = draw(
            &mut workspace,
            &mut panels,
            true,
            vec![shortcut(Key::Z, Modifiers::COMMAND)],
        );
        assert!(restored.iter().any(|label| label == "Bold"));
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.text, "Bold");
        assert_eq!(item.rich_text, original_rich);

        workspace.replay_binder_history(false);
        assert_eq!(workspace.project.get(id).unwrap().title, "Original");
        workspace.replay_binder_history(true);
        assert_eq!(workspace.project.get(id).unwrap().title, "Renamed");

        let path = std::env::temp_dir().join(format!("scribbler-reference-edit-{id}.scribbler"));
        workspace.project.write(&path).unwrap();
        let reopened = Project::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let item = reopened.get(id).unwrap();
        assert_eq!(item.title, "Renamed");
        assert_eq!(item.text, "Bold");
        assert_eq!(item.rich_text, original_rich);
    }

    #[test]
    fn quick_reference_notes_retarget_in_place_and_restore_saved_metadata_layout() {
        use egui::accesskit::{Action, ActionRequest, TreeId};

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let mut second = Item::new("Second", Kind::Text);
        let second_id = second.id;
        second.set_notes("Second note".into(), None);
        let draft = workspace.project.items[0].id;
        assert!(workspace.project.insert(second, draft, None));
        let first_item = workspace.project.get_mut(first).unwrap();
        first_item.set_notes("First note".into(), None);
        first_item.synopsis = Some("First synopsis".into());
        workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .add_bookmark(None, "Second bookmark", ReferenceTarget::Item(second_id))
            .unwrap();
        let mut panels = ReferencePanels::default();
        assert!(panels.open(&workspace.project, &[first]));
        // Reopen this target to test both a closed duplicate and a visible duplicate.
        panels.closed.push(second_id);
        let viewport = panels.panels[0].viewport;
        let layout = ReferencePanelLayout {
            mode: ReferencePanelMode::Notes,
            orientation: ReferencePanelOrientation::Stacked,
            divider_percent: 44,
            sidebar_percent: 35,
            bookmarks: true,
        };
        panels.panels[0].layout = Some(layout);

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let draw = |workspace: &mut Workspace, panels: &mut ReferencePanels, events| {
            ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    panels.draw(ui.ctx(), workspace, true);
                },
            )
        };
        let _ = draw(&mut workspace, &mut panels, Vec::new());
        let initial = draw(&mut workspace, &mut panels, Vec::new());
        let target_node = initial
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Second bookmark"))
            .unwrap()
            .0;
        assert!(
            rendered_text(initial)
                .iter()
                .any(|text| text == "First note")
        );
        let path = std::env::temp_dir().join(format!("scribbler-reference-{first}.pdf"));
        scribbler::print::write_pdf(&["Reference page"], &path).unwrap();
        workspace.project.get_mut(first).unwrap().external_media = Some(path.clone());
        let _ = draw(&mut workspace, &mut panels, Vec::new());
        assert!(
            panels.panels[0]
                .media
                .print_job(workspace.project.get(first).unwrap(), false)
                .is_some()
        );

        let click = |target_node| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node,
                data: None,
            })]
        };
        let geometry = ReferencePanelGeometry {
            position: [100, 140],
            size: [800, 540],
        };
        panels.panels[0].observed_geometry = Some(geometry);
        let switched = draw(&mut workspace, &mut panels, click(target_node));
        assert_eq!(panels.open_items().collect::<Vec<_>>(), [second_id]);
        assert_eq!(panels.panels[0].viewport, viewport);
        assert_eq!(panels.panels[0].layout, Some(layout));
        assert_eq!(workspace.inspector_target(), Some(first));
        assert!(panels.closed.is_empty());
        assert_eq!(panels.session.geometry[&second_id], geometry);
        assert!(
            panels.panels[0]
                .media
                .print_job(workspace.project.get(first).unwrap(), false)
                .is_none()
        );
        std::fs::remove_file(path).unwrap();
        let labels = rendered_text(switched);
        assert!(labels.iter().any(|text| text == "Second note"));
        assert!(!labels.iter().any(|text| text == "First note"));

        assert!(panels.open(&workspace.project, &[first]));
        let new_first = panels.panels[1].viewport;
        assert_ne!(new_first, viewport);
        assert_eq!(panels.panels[1].layout, Some(layout));
        panels.panels[0].layout.as_mut().unwrap().bookmarks = false;
        panels.panels[1].observed_geometry = Some(geometry);
        let _ = draw(&mut workspace, &mut panels, Vec::new());
        let before_switch = draw(&mut workspace, &mut panels, Vec::new());
        let bookmark_node = |output: &egui::FullOutput| {
            output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some("Second bookmark"))
                .unwrap()
                .0
        };
        let _ = draw(
            &mut workspace,
            &mut panels,
            click(bookmark_node(&before_switch)),
        );
        assert_eq!(panels.open_items().collect::<Vec<_>>(), [second_id]);
        assert_eq!(panels.panels[0].viewport, new_first);
        assert_eq!(panels.panels[0].layout, Some(layout));
        assert_eq!(panels.session.geometry[&second_id], geometry);
        assert!(panels.closed.is_empty());

        let session = panels.session(&workspace.project, true);
        let session = serde_json::from_str(&serde_json::to_string(&session).unwrap()).unwrap();
        panels.load(&workspace.project, session, true);
        assert_eq!(panels.open_items().collect::<Vec<_>>(), [second_id]);
        assert_eq!(panels.panels[0].layout, Some(layout));
        assert_eq!(panels.session.geometry[&second_id], geometry);

        let _ = draw(&mut workspace, &mut panels, Vec::new());
        let restored = draw(&mut workspace, &mut panels, Vec::new());
        let nodes = &restored
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes;
        assert!(nodes.iter().any(|(_, node)| {
            node.label() == Some("Second bookmark")
                && node.toggled() == Some(egui::accesskit::Toggled::True)
        }));
        let close = nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Close"))
            .unwrap()
            .0;
        let _ = draw(&mut workspace, &mut panels, click(close));
        assert!(panels.panels.is_empty());
        assert_eq!(panels.closed, [second_id]);
        assert!(panels.open(&workspace.project, &[second_id]));
        assert!(panels.closed.is_empty());
        assert_eq!(panels.panels[0].layout, Some(layout));
    }

    #[test]
    fn project_bookmarks_command_uses_visible_match_then_stored_order() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let second = Item::new("Second item", Kind::Text);
        let second_id = second.id;
        let unbookmarked = Item::new("Unbookmarked item", Kind::Text);
        let unbookmarked_id = unbookmarked.id;
        let draft = workspace.project.items[0].id;
        assert!(workspace.project.insert(second, draft, None));
        assert!(workspace.project.insert(unbookmarked, draft, None));
        let organization = workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default);
        organization
            .add_bookmark(None, "Ineligible", ReferenceTarget::Item(draft))
            .unwrap();
        organization
            .add_bookmark(None, "Z first", ReferenceTarget::Item(first))
            .unwrap();
        organization
            .add_bookmark(None, "A second", ReferenceTarget::Item(second_id))
            .unwrap();

        let mut panels = ReferencePanels::default();
        let orientation = ReferencePanelOrientation::Stacked;
        panels.open_project_bookmarks(&workspace.project, orientation);
        assert_eq!(panels.open_items().collect::<Vec<_>>(), [first]);
        assert_eq!(panels.panels[0].layout.unwrap().orientation, orientation);
        assert!(panels.panels[0].layout.unwrap().bookmarks);
        panels.panels[0].layout.as_mut().unwrap().bookmarks = false;

        panels.open(&workspace.project, &[second_id, unbookmarked_id]);
        let sidebar = Some(ReferencePanelLayout {
            bookmarks: true,
            ..Default::default()
        });
        panels.panels[1].layout = sidebar;
        panels.panels[2].layout = sidebar;
        let second_viewport = panels.panels[1].viewport;
        panels.open_project_bookmarks(&workspace.project, orientation);
        let preferred = panels.panels.last().unwrap();
        assert_eq!(preferred.viewport, second_viewport);
        assert!(preferred.focus_requested);
        assert_eq!(panels.panels.len(), 3);

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let output = ctx.run_ui(RawInput::default(), |ui| {
            panels.draw(ui.ctx(), &mut workspace, true);
        });
        let nodes = &output.platform_output.accesskit_update.unwrap().nodes;
        assert_eq!(
            nodes
                .iter()
                .filter(
                    |(_, node)| node.toggled() == Some(egui::accesskit::Toggled::True)
                        && matches!(node.label(), Some("Z first" | "A second"))
                )
                .count(),
            1
        );
        assert!(
            nodes
                .iter()
                .any(|(_, node)| node.label() == Some("A second")
                    && node.toggled() == Some(egui::accesskit::Toggled::True))
        );
    }

    #[test]
    fn only_targeted_bookmark_panels_are_saved_for_reopening() {
        let mut workspace = Workspace::blank();
        let orientation = ReferencePanelOrientation::SideBySide;
        let mut panels = ReferencePanels::default();
        panels.open_project_bookmarks(&workspace.project, orientation);
        let empty = panels.panels[0].viewport;
        panels.open_project_bookmarks(&workspace.project, orientation);
        assert_eq!(panels.panels.len(), 1);
        assert_eq!(panels.panels[0].viewport, empty);
        assert!(panels.panels[0].target.is_none());

        let url = "https://example.test/reference";
        workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .add_bookmark(None, "Web reference", ReferenceTarget::External(url.into()))
            .unwrap();
        panels.open_project_bookmarks(&workspace.project, orientation);
        assert_eq!(panels.panels.len(), 2);
        assert_eq!(
            panels.panels[1].target,
            Some(ReferenceTarget::External(url.into()))
        );

        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let closing = Rc::new(std::cell::Cell::new(false));
        egui::Context::set_immediate_viewport_renderer({
            let closing = closing.clone();
            move |ctx, mut viewport| {
                let rect =
                    egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(500.0, 460.0));
                let mut input = RawInput {
                    viewport_id: viewport.ids.this,
                    ..Default::default()
                };
                input.viewports.insert(
                    viewport.ids.this,
                    ViewportInfo {
                        parent: Some(viewport.ids.parent),
                        inner_rect: Some(rect),
                        outer_rect: Some(rect),
                        events: closing
                            .get()
                            .then_some(ViewportEvent::Close)
                            .into_iter()
                            .collect(),
                        ..Default::default()
                    },
                );
                let _ = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            }
        });
        let draw = |panels: &mut ReferencePanels, workspace: &mut Workspace| {
            let _ = ctx.run_ui(RawInput::default(), |ui| {
                panels.draw(ui.ctx(), workspace, true);
            });
        };
        draw(&mut panels, &mut workspace);
        let saved = panels.session(&workspace.project, true);
        assert!(saved.open.is_empty());
        assert_eq!(saved.external.len(), 1);
        assert_eq!(saved.external[0].address, url);
        assert_eq!(saved.external[0].title, "Web reference");
        assert_eq!(
            saved.external[0].geometry,
            Some(ReferencePanelGeometry {
                position: [100, 100],
                size: [500, 460],
            })
        );
        closing.set(true);
        draw(&mut panels, &mut workspace);
        assert!(panels.panels.is_empty());
        assert!(panels.closed.is_empty());
        assert_eq!(
            panels.session(&workspace.project, true),
            ReferencePanelSession::default()
        );
    }

    fn rendered_text(output: egui::FullOutput) -> Vec<String> {
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                Shape::Text(text) => Some(text.galley.job.text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn quick_reference_renders_distinct_viewports_and_closes_independently() {
        let mut project = Project::new("Reference test");
        let research = project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        let mut text = Item::new("Text source", Kind::Text);
        text.text = "Text shown in its own panel.".into();
        let text_id = text.id;
        assert!(project.insert(text, research, None));
        let mut pdf = Item::new("PDF source", Kind::Text);
        let pdf_id = pdf.id;
        let path = std::env::temp_dir().join(format!("scribbler-reference-{pdf_id}.pdf"));
        scribbler::print::write_pdf(&["Reference page"], &path).unwrap();
        pdf.external_media = Some(path.clone());
        assert!(project.insert(pdf, research, None));

        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let rendered = Rc::new(RefCell::new(Vec::new()));
        let close_pdf = Rc::new(std::cell::Cell::new(false));
        let pdf_size = Rc::new(std::cell::Cell::new(egui::vec2(500.0, 460.0)));
        egui::Context::set_immediate_viewport_renderer({
            let rendered = rendered.clone();
            let close_pdf = close_pdf.clone();
            let pdf_size = pdf_size.clone();
            move |ctx, mut viewport| {
                let title = viewport.builder.title.unwrap();
                let mut input = RawInput {
                    viewport_id: viewport.ids.this,
                    ..Default::default()
                };
                let mut info = ViewportInfo {
                    parent: Some(viewport.ids.parent),
                    ..Default::default()
                };
                let rect = egui::Rect::from_min_size(
                    egui::pos2(100.0, 100.0),
                    if title.ends_with("PDF source") {
                        pdf_size.get()
                    } else {
                        egui::vec2(500.0, 460.0)
                    },
                );
                info.inner_rect = Some(rect);
                info.outer_rect = Some(rect);
                if title.ends_with("PDF source") && close_pdf.get() {
                    info.events.push(ViewportEvent::Close);
                }
                input.viewports.insert(viewport.ids.this, info);
                let output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
                rendered
                    .borrow_mut()
                    .push((viewport.ids.this, rendered_text(output)));
            }
        });

        let mut panels = ReferencePanels::default();
        let mut workspace = Workspace::blank();
        workspace.project = project;
        assert!(!panels.open(&workspace.project, &[research]));
        assert!(panels.open(&workspace.project, &[text_id, pdf_id]));
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            assert_eq!(panels.draw(ui.ctx(), &mut workspace, true), (false, false));
        });
        let views = rendered.take();
        assert_eq!(views.len(), 2);
        assert_ne!(views[0].0, views[1].0);
        assert!(
            views[0]
                .1
                .iter()
                .any(|label| label == "Text shown in its own panel.")
        );
        assert!(views[1].1.iter().any(|label| label == "Page 1 of 1"));

        assert!(panels.open(&workspace.project, &[text_id]));
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            assert_eq!(panels.draw(ui.ctx(), &mut workspace, true), (false, false));
        });
        let reused = rendered.take();
        assert_eq!(reused.len(), 2);
        assert_eq!(reused[1].0, views[0].0);

        pdf_size.set(egui::vec2(700.0, 550.0));
        close_pdf.set(true);
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            assert_eq!(panels.draw(ui.ctx(), &mut workspace, true), (false, false));
        });
        assert_eq!(panels.open_items().collect::<Vec<_>>(), [text_id]);
        assert_eq!(panels.closed, [pdf_id]);
        assert_eq!(
            workspace.preferences.last_reference_panel_size,
            Some([700, 550])
        );
        let session = panels.session(&workspace.project, true);
        assert_eq!(session.geometry[&pdf_id].size, [700, 550]);
        assert_eq!(session.geometry[&text_id].size, [500, 460]);
        assert!(panels.open(&workspace.project, &[pdf_id]));
        assert!(panels.closed.is_empty());
        panels.load(&workspace.project, session, true);
        assert_eq!(panels.open_items().collect::<Vec<_>>(), [text_id]);
        assert!(panels.closed.is_empty());
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod tab_tests {
    use super::*;

    #[test]
    fn quick_reference_tabbing_a01_project_identity() {
        let project = Uuid::new_v4();
        let other_project = Uuid::new_v4();
        let other_owner = ViewportId::from_hash_of(other_project);
        assert_eq!(
            tab_identity(project, ViewportId::ROOT),
            tab_identity(project, ViewportId::ROOT)
        );
        assert_ne!(
            tab_identity(project, ViewportId::ROOT),
            tab_identity(other_project, ViewportId::ROOT)
        );
        assert_ne!(
            tab_identity(project, ViewportId::ROOT),
            tab_identity(project, other_owner)
        );
    }

    #[test]
    fn quick_reference_tabbing_a02_order_selection_and_reopen_preference() {
        let project = Project::new("Draft");
        let item = project.items[0].children[0].id;
        let [first, last] = std::array::from_fn(|_| Uuid::new_v4());
        let item_for_window = |window| match window {
            3 => Some(first),
            2 => Some(item),
            1 => Some(last),
            _ => None,
        };
        let group = snapshot_tabs(&[3, 2, 1], Some(2), item_for_window).unwrap();
        assert_eq!(group.items, [first, item, last]);
        assert_eq!(group.selected, Some(item));
        assert_eq!(
            tab_restore_plan(&group, Some),
            Some((vec![first], item, vec![last]))
        );
        assert_eq!(snapshot_tabs(&[2], Some(2), item_for_window), None);
        assert_eq!(snapshot_tabs(&[], None, item_for_window), None);
        let saved = ReferencePanelSession {
            open: vec![item],
            tabs: Some(group),
            ..Default::default()
        };
        let mut panels = ReferencePanels::default();
        panels.load(&project, saved.clone(), true);
        assert_eq!(panels.open_items().collect::<Vec<_>>(), [item]);
        #[cfg(target_os = "macos")]
        assert_eq!(panels.pending_tabs, saved.tabs);
        panels.load(&project, saved, false);
        assert_eq!(panels.open_items().count(), 0);
        #[cfg(target_os = "macos")]
        assert_eq!(panels.pending_tabs, None);
    }

    #[test]
    fn quick_reference_tabbing_a03_missing_and_repeated_members() {
        let [first, missing, last] = std::array::from_fn(|_| Uuid::new_v4());
        let mut group = ReferencePanelTabs {
            items: vec![missing, first, last, first, missing],
            selected: Some(missing),
        };
        let available = |id| (id != missing).then_some(id);
        assert_eq!(
            tab_restore_plan(&group, available),
            Some((vec![], first, vec![last]))
        );
        group.selected = Some(last);
        assert_eq!(
            tab_restore_plan(&group, available),
            Some((vec![first], last, vec![]))
        );
        assert_eq!(
            tab_restore_plan(&group, |id| (id == last).then_some(id)),
            Some((vec![], last, vec![]))
        );
        assert_eq!(tab_restore_plan::<Uuid>(&group, |_| None), None);
    }

    #[test]
    fn quick_reference_tabbing_a04_staging_preserves_float_settings() {
        let project = Project::new("Draft");
        let item = project.items[0].children[0].id;
        let mut first = ReferencePanels::default();
        let mut second = ReferencePanels::default();
        let session = ReferencePanelSession {
            open: vec![item],
            tabs: Some(ReferencePanelTabs {
                items: vec![item, Uuid::new_v4()],
                selected: Some(item),
            }),
            floating: scribbler::preferences::ReferencePanelFloating {
                ordinary: true,
                composition: false,
            },
            ..Default::default()
        };
        first.load(&project, session, true);
        second.load(&project, ReferencePanelSession::default(), true);
        let ctx = egui::Context::default();
        assert!(first.can_toggle_floating(&ctx));
        assert!(second.can_toggle_floating(&ctx));
        #[cfg(target_os = "macos")]
        first.restore_tabs(&ctx);
        assert!(first.floating(false));
        assert!(!first.floating(true));
        assert!(!second.floating(false));
        assert!(second.floating(true));
    }
}
