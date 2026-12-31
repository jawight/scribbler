mod adjacent_navigation;
mod annotation_conversion;
mod backup_view;
mod board_view;
mod citations;
mod collection_editor;
mod comment_export_view;
mod compile_format_view;
#[cfg(target_os = "macos")]
mod compile_viewer;
mod copyholders;
mod direct_print;
mod document_duplicate;
mod document_merge;
mod document_target_view;
mod editor_append;
mod editor_lock;
mod editor_zoom;
mod enclosing_group;
#[cfg(target_os = "macos")]
mod favorite_projects;
mod find_view;
mod formatting_finder;
mod group_document_targets;
mod general_warnings;
mod handoff;
mod help_view;
mod line_numbering;
mod linguistic_focus;
mod list_edit;
mod media_view;
mod metadata_view;
mod mobile_review;
mod inspector_keyboard;
mod navigation_focus;
mod note_links;
mod organization_view;
mod outline_compile_inclusion;
mod outline_group_jump;
mod page_view;
mod pane_view;
mod planning_binder;
mod maps_binder;
mod planning_view;
mod preferences_management;
mod theme_management;
mod progress_view;
#[cfg(target_os = "macos")]
mod project_automation;
mod project_completion;
mod project_copy;
mod project_creation;
mod project_import;
mod project_item_menu;
#[cfg(target_os = "macos")]
mod project_open;
mod project_ownership;
mod project_windows;
mod proofreading;
mod quick_reference_snapshots;
mod quick_search;
mod recovery_view;
mod reference_panels;
#[cfg(test)]
mod revision_marking_tests;
mod rich_clipboard;
mod rich_view;
mod save_as_view;
mod scratch_pad;
mod script_view;
mod scrivenings;
mod story_binder;
mod selection_content;
mod open_compilable_subdocuments;
mod flat_descendant_corkboard;
mod open_current_editor;
mod open_other_editor;
mod search_view;
mod selection_as_title;
mod search_highlights;
#[cfg(target_os = "macos")]
mod service_clippings;
mod smart_clipboard;
mod smart_typography;
mod snapshot_comparison;
mod scapple_import;
mod snapshots_manager;
mod spell_check;
mod style_selection;
mod sync_view;
mod split_match;
mod text_group_navigation;
mod text_links;
mod text_tidying;
mod toolbar_icons;
mod typewriter;
mod ui_language;
mod updates;
#[cfg(test)]
mod web_archive_tests;
mod web_page_import;
mod writing_utilities;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};

use toolbar_icons::ToolbarIcon;

use eframe::egui::{self, Color32, Id, Key, Modifiers, RichText, TextEdit};
use scribbler::{
    backup::{self, BackupConfig, BackupTrigger, Compression},
    compile::{
        CompileFormat, CompilePreset, CompileSection, CompileSectionRole, CompileSettings,
        EbookCoverSource, EbookSeparator, MarkdownHeadingLevel, MarkdownMetadataRow,
        MarkdownSyntax, Replacement, SectionLayout, ebook_cover_image,
    },
    interchange,
    opml::{self, ExportContent, ImportNotes},
    outline_export::{self, ExportOptions, TableEncoding, TableFormat},
    preferences::{
        InspectorTab, LineNumberSettings, Preferences, ProjectCopyholders, ProjectReferencePanels,
        WorkspaceLayout, WorkspaceSession,
    },
    project::{
        Attachment, CrossProjectBinderCopyError, CrossProjectBinderTarget, Item, Kind, Project,
        ProjectError, ResearchMediaKind, SaveAsReplacement, SiblingReorder, Snapshot,
    },
    templates::NewDocument,
    writing,
};
use ui_language::tr;
use uuid::Uuid;

const PROJECT_EXTENSION: &str = "scbr";
const ACCENT: Color32 = Color32::from_rgb(17, 104, 91);

#[derive(Clone, Copy, PartialEq)]
enum ToolbarSection {
    Project,
    Edit,
    Documents,
    Playback,
    View,
    Window,
    Navigate,
    Writing,
    Help,
}

impl ToolbarSection {
    const ALL: [Self; 9] = [
        Self::Project,
        Self::Edit,
        Self::Documents,
        Self::Playback,
        Self::View,
        Self::Window,
        Self::Navigate,
        Self::Writing,
        Self::Help,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Edit => "Edit",
            Self::Documents => "Documents",
            Self::Playback => "Playback",
            Self::View => "View",
            Self::Window => "Window",
            Self::Navigate => "Navigate",
            Self::Writing => "Writing Tools",
            Self::Help => "Help",
        }
    }

    fn draw(self, workspace: &mut Workspace, ui: &mut egui::Ui) {
        match self {
            Self::Project => workspace.project_toolbar_commands(ui),
            Self::Edit => workspace.edit_toolbar_commands(ui),
            Self::Documents => workspace.document_toolbar_commands(ui),
            #[cfg(target_os = "macos")]
            Self::Playback => workspace.playback_toolbar_commands(ui),
            #[cfg(not(target_os = "macos"))]
            Self::Playback => {}
            Self::View => workspace.view_toolbar_commands(ui),
            Self::Window => workspace.window_toolbar_commands(ui),
            Self::Navigate => workspace.navigation_toolbar_commands(ui),
            Self::Writing => workspace.writing_toolbar_commands(ui),
            Self::Help => workspace.help_toolbar_commands(ui),
        }
    }
}

fn toolbar_uses_native_menus(ctx: &egui::Context) -> bool {
    #[cfg(target_os = "macos")]
    return project_open::toolbar_menus_installed() && eframe::macos_window_number(ctx).is_some();
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ctx;
        false
    }
}

fn toolbar_icon(
    ui: &mut egui::Ui,
    icon: ToolbarIcon,
    label: &str,
    selected: Option<bool>,
) -> egui::Response {
    let label = tr(label);
    let response = ui.add_sized(
        [28.0, 26.0],
        egui::Button::new("").selected(selected.unwrap_or(false)),
    );
    response.widget_info(|| match selected {
        Some(selected) => egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            response.enabled(),
            selected,
            label,
        ),
        None => egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label),
    });
    icon.paint(ui, &response);
    response.on_hover_text(label).on_disabled_hover_text(label)
}

fn compact_dropdown(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    value: &str,
    label: &str,
    contents: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text_width = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(value.to_owned(), font, Color32::TRANSPARENT)
            .size()
            .x
    });
    let spacing = ui.spacing();
    let chrome_width = spacing.icon_width + spacing.icon_spacing + 2.0 * spacing.button_padding.x;
    let width = (text_width + chrome_width)
        .ceil()
        .max(100.0)
        .min(ui.available_width());
    // ComboBox uses a nested layout, so wrap before it can expand the current row.
    if ui.available_size_before_wrap().x < width {
        ui.end_row();
    }
    let response = egui::ComboBox::from_id_salt(id)
        .width(width)
        .wrap_mode(egui::TextWrapMode::Truncate)
        .selected_text(value)
        .show_ui(ui, contents)
        .response;
    let label = tr(label);
    response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, response.enabled(), label);
        info.current_text_value = Some(value.to_owned());
        info
    });
    response.on_hover_text(label)
}

fn editor_icon_menu<R>(
    ui: &mut egui::Ui,
    icon: ToolbarIcon,
    label: &str,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let menu = editor_menu(ui, "", label, contents);
    icon.paint(ui, &menu.response);
    menu
}

fn editor_menu<R>(
    ui: &mut egui::Ui,
    text: &str,
    label: &str,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let label = tr(label);
    let button = egui::Button::new(text).min_size(egui::vec2(26.0, 0.0));
    let (response, inner) =
        egui::containers::menu::MenuButton::from_button(button).ui(ui, contents);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    egui::InnerResponse::new(
        inner.map(|menu| menu.inner),
        response.on_hover_text(label).on_disabled_hover_text(label),
    )
}

#[cfg(target_os = "macos")]
fn find_all_projects_in_finder() -> std::io::Result<()> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;

    let query = NSString::from_str(r#"kMDItemContentType == "local.scribbler.rust.project""#);
    // The Project menu runs on the main thread. NSWorkspace forwards the query to Finder.
    let opened: objc2::runtime::Bool = unsafe {
        let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![&*workspace, showSearchResultsForQueryString: &*query]
    };
    if opened.as_bool() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            "Finder could not open the project search.",
        ))
    }
}

#[cfg(target_os = "macos")]
fn reveal_project_in_finder(path: &std::path::Path) -> std::io::Result<()> {
    let output = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(std::path::absolute(path)?)
        .output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

#[cfg(target_os = "macos")]
fn launch_shift_held() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }

    const COMBINED_SESSION_STATE: i32 = 0;
    const SHIFT_MASK: u64 = 1 << 17;
    // SAFETY: This query takes the event source identifier by value.
    unsafe { CGEventSourceFlagsState(COMBINED_SESSION_STATE) & SHIFT_MASK != 0 }
}

fn main() -> eframe::Result {
    #[cfg(target_os = "macos")]
    let shift_at_launch = launch_shift_held();
    #[cfg(not(target_os = "macos"))]
    let shift_at_launch = false;
    let mut args = std::env::args_os().skip(1);
    let mut screenshot_path = None;
    let mut requested_project = None;
    while let Some(arg) = args.next() {
        if arg == "--screenshot" {
            let path = args.next().filter(|path| !path.is_empty()).ok_or_else(|| {
                eframe::Error::AppCreation("--screenshot requires a PNG destination".into())
            })?;
            screenshot_path = Some(PathBuf::from(path));
        } else {
            let path = PathBuf::from(arg);
            if requested_project.is_none() && is_openable_project(&path) {
                requested_project = Some(path);
            }
        }
    }
    let capture = screenshot_path.is_some();
    #[cfg(target_os = "macos")]
    let _open_documents = project_open::install();

    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../resources/icons/Scribbler.png"))
        .expect("bundled Scribbler icon must be a valid PNG");
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1110.0, 730.0])
            .with_min_inner_size([800.0, 510.0])
            .with_icon(icon),
        ..Default::default()
    };
    if capture {
        options.viewport = options.viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            options.viewport = options
                .viewport
                .with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            options.event_loop_builder = Some(Box::new(|builder| {
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    #[cfg(target_os = "macos")]
    let menu_target = _open_documents.clone();
    eframe::run_native(
        "Scribbler",
        options,
        Box::new(move |context| {
            let path = requested_project;
            #[cfg(target_os = "macos")]
            let path = path.or_else(project_open::take_path);
            #[cfg(target_os = "macos")]
            let shift_at_launch = shift_at_launch || launch_shift_held();
            #[cfg(target_os = "macos")]
            project_open::set_repaint_context(context.egui_ctx.clone());
            let (workspace, sessions) = Workspace::new(path, shift_at_launch);
            ui_language::initialize(&workspace.preferences);
            #[cfg(target_os = "macos")]
            project_open::install_menu_commands(&menu_target);
            #[cfg(target_os = "macos")]
            project_automation::publish(&workspace);
            workspace.apply_appearance(&context.egui_ctx);
            rich_view::install_fonts(&context.egui_ctx);
            let mut windows = project_windows::ProjectWindows::new(workspace);
            if let Some(path) = screenshot_path {
                windows.capture_screenshot(path);
            } else {
                windows.restore_children(sessions);
            }
            Ok(Box::new(windows))
        }),
    )
}

enum Action {
    New,
    Open,
    OpenRecent(PathBuf),
    ImportPackage,
    ImportManifest,
    CloseProject,
    CloseProjectAndResetDisplay,
    Quit { reverse_policy: bool },
}

enum TreeAction {
    Rename(Uuid, String),
    ToggleBinderSeparator(Uuid),
    SetExpansion(Option<Uuid>, bool),
    NavigateDisclosure(Uuid, bool, bool),
    JumpBinderGroup(Uuid, outline_group_jump::Direction),
    CollapseBelow(Uuid),
    Duplicate(Uuid, bool),
    OpenFirst(Uuid),
    OpenSecond(Uuid),
    BinderRouting(collection_editor::SidebarRouting),
    OpenOtherEditor(Uuid),
    OpenInCopyholder(Uuid),
    Reference(Uuid),
    ReferenceSelection(Uuid),
    Icon(Uuid, Option<scribbler::project::DocumentIcon>),
    Move(Uuid, isize),
    MoveByKeyboard(Uuid, isize),
    ChangeIndent(Uuid, bool),
    BinderHistory { redo: bool },
    DropItems(Vec<Uuid>, Uuid, BinderDrop, bool),
    CreateChild(Uuid),
    Trash(Uuid),
    EmptyTrash,
    PurgeTrash(Uuid),
    Group(Uuid),
    Ungroup(Uuid),
    ExportWord(Uuid),
}

#[derive(Clone, Copy)]
enum BinderDrop {
    Before,
    Into,
    After,
}

enum TrashPrompt {
    All,
    Selected(Vec<Uuid>),
}

struct GroupPrompt {
    ids: Vec<Uuid>,
    title: String,
    stay_in_view: bool,
}

impl GroupPrompt {
    fn new(ids: Vec<Uuid>, stay_in_view: bool) -> Self {
        Self {
            ids,
            title: tr("Untitled Group").into(),
            stay_in_view,
        }
    }
}

struct DocxExportPrompt {
    ids: Vec<Uuid>,
    options: interchange::DocxExportOptions,
}

impl DocxExportPrompt {
    fn new(ids: Vec<Uuid>) -> Self {
        Self {
            ids,
            options: interchange::DocxExportOptions::default(),
        }
    }
}

struct FinalDraftExportPrompt {
    ids: Vec<Uuid>,
    options: interchange::FinalDraftExportOptions,
}

enum ReferenceBodyView<'a> {
    QuickReference(scribbler::preferences::PageViewChoice, &'a mut bool),
    Copyholder(usize, LineNumberSettings, &'a mut bool),
}

struct FocusView {
    previous_fullscreen: bool,
    paper_width: f32,
    dim: f32,
}

const CLOSE_AND_RESET_LABEL: &str = "Close Project and Reset Display";
const SAVE_AND_REBUILD_SEARCH_LABEL: &str = "Save and Rebuild Search Indexes";

#[derive(Clone, Copy)]
enum SaveMode {
    Automatic,
    Manual { snapshots: bool },
}

struct ManualSaveBody {
    text: String,
    rich_text: Option<scribbler::rich_text::RichText>,
    script: Option<scribbler::scriptwriting::ScriptDocument>,
}

impl ManualSaveBody {
    fn checkpoint(project: &Project) -> HashMap<Uuid, Self> {
        walk(&project.items)
            .into_iter()
            .filter(|item| item.kind == Kind::Text)
            .map(|item| (item.id, Self::capture(item)))
            .collect()
    }

    fn capture(item: &Item) -> Self {
        Self {
            text: item.text.clone(),
            rich_text: item.rich_text.clone(),
            script: item.script.clone(),
        }
    }

    fn changed(&self, item: &Item) -> bool {
        item.text != self.text || item.rich_text != self.rich_text || item.script != self.script
    }

    fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::new("Before Manual Save", self.text.clone());
        snapshot.rich_text = self.rich_text.clone();
        snapshot.script = self.script.clone();
        snapshot
    }
}

struct Workspace {
    window: Option<project_windows::WindowState>,
    project: Project,
    saved: Project,
    manual_save_bodies: HashMap<Uuid, ManualSaveBody>,
    close_backup_suppressed: bool,
    backup_location_error: Option<backup_view::LocationError>,
    backup_to_zip: Option<bool>,
    path: Option<PathBuf>,
    selected: Option<Uuid>,
    project_copy: Option<project_copy::ProjectCopy>,
    project_creation: Option<project_creation::Template>,
    template_chooser: project_creation::Chooser,
    template_dialog: Option<project_creation::Dialog>,
    save_as: Option<save_as_view::SaveAsDialog>,
    project_import: Option<project_import::ProjectImport>,
    last_project_copy: Option<(PathBuf, Uuid)>,
    secondary: Option<Uuid>,
    histories: [pane_view::History; 2],
    #[cfg(target_os = "macos")]
    closed_split_history: Option<pane_view::History>,
    collections: collection_editor::CollectionEditor,
    board: board_view::BoardView,
    planning_view: planning_view::PlanningView,
    secondary_cards: bool,
    explicit_text_view: [Option<(Uuid, text_group_navigation::View)>; 2],
    selection_content: [Option<selection_content::Content>; 2],
    pending_compilable_selection: Option<open_compilable_subdocuments::Request>,
    pending_flat_descendant_corkboard: Option<flat_descendant_corkboard::Request>,
    pending_current_editor: Option<open_current_editor::Request>,
    pending_other_editor: Option<open_other_editor::Request>,
    pending_copyholder_open: Option<copyholders::SelectionOpen>,
    enclosing_group_caret: [Option<Uuid>; 2],
    prefer_document_for_text_groups: [bool; 2],
    continuous: [bool; 2],
    continuous_script_mode: [Option<(Vec<Uuid>, bool)>; 2],
    scrivenings_sessions: [scrivenings::Session; 2],
    link_selection: bool,
    editor_lock: editor_lock::EditorLock,
    stacked: bool,
    reference_panels: reference_panels::ReferencePanels,
    table_comments: [(
        Option<Id>,
        reference_panels::linked_comments::LinkedComments,
    ); 2],
    copyholders: copyholders::Copyholders,
    navigation_focus: navigation_focus::NavigationFocus,
    focus: Option<FocusView>,
    typewriter_focus: Option<(typewriter::Editor, Id)>,
    layout_name: String,
    search: search_view::SearchView,
    search_highlights: search_highlights::EditorHighlights,
    quick_search: quick_search::QuickSearch,
    tree_reveal: Option<(Vec<Uuid>, bool)>,
    binder_visible: bool,
    binder_search_visible: bool,
    binder_slide_out_until: Option<f64>,
    binder_reveal_selection: Option<Uuid>,
    binder_hoist: Option<(Uuid, HashMap<Uuid, bool>)>,
    binder_selection: Vec<Uuid>,
    detached_binder_selection: Vec<Uuid>,
    detached_binder_anchor: Option<Uuid>,
    binder_anchor: Option<Uuid>,
    last_binder_move: Option<Uuid>,
    binder_undo: Vec<ProjectEdit>,
    binder_redo: Vec<ProjectEdit>,
    binder_drag_hover: BinderDragHover,
    story_binder: story_binder::Controls,
    planning_trash_flash: Option<planning_binder::TrashFlash>,
    find: find_view::FindView,
    formatting_editors: formatting_finder::Editors,
    utilities: writing_utilities::Utilities,
    completion: project_completion::CompletionUi,
    problem: Option<String>,
    diagnostics: general_warnings::Diagnostics,
    draft_media_warning: Option<bool>,
    confirm_web_conversion: Option<Uuid>,
    web_page_import: Option<web_page_import::Import>,
    failed_project_path: Option<PathBuf>,
    retry_startup_open: bool,
    scrivener_source_directory: Option<PathBuf>,
    status: String,
    pending: Option<Action>,
    upgrade: Option<(Project, PathBuf)>,
    approved_close: bool,
    edited_at: Option<Instant>,
    autosave_failed: bool,
    inspector: bool,
    inspector_pinned: Option<Uuid>,
    inspector_pane: Option<bool>,
    active_secondary: bool,
    confirm_trash: Option<TrashPrompt>,
    group_prompt: Option<GroupPrompt>,
    editor_append: editor_append::AppendSelection,
    document_merge: document_merge::DocumentMerge,
    document_duplicate: Option<document_duplicate::Pending>,
    docx_export_prompt: Option<DocxExportPrompt>,
    comment_export: Option<comment_export_view::Prompt>,
    final_draft_export: Option<FinalDraftExportPrompt>,
    final_draft_split: Option<Option<scribbler::scriptwriting::Element>>,
    outline_export_scope: Option<(Vec<Uuid>, bool)>,
    opml_export_selection: Option<Vec<Uuid>>,
    opml_focused_editor: Option<bool>,
    cards: bool,
    compile_selection: Option<Vec<Uuid>>,
    compile_open_after_export: bool,
    pandoc_word_available: bool,
    kindle_availability: Option<std::io::Result<scribbler::compile::KindleConverter>>,
    multimarkdown_html_available: bool,
    compile_warnings: Option<String>,
    compile_pdf_log: Option<String>,
    #[cfg(target_os = "macos")]
    compile_viewers: Option<(CompileFormat, Vec<PathBuf>)>,
    compile_settings: CompileSettings,
    compile_format_editor: compile_format_view::FormatEditor,
    page_setup: Option<direct_print::PageSetup>,
    composition_page_view: scribbler::preferences::PageViewChoice,
    external_sync: sync_view::SyncView,
    show_targets: bool,
    document_targets: document_target_view::State,
    writing_history_review: Option<progress_view::WritingHistoryReview>,
    show_toolbar_progress: bool,
    draft_recounts: progress_view::DraftRecounts,
    organization_view: organization_view::OrganizationView,
    preferences: Preferences,
    preferences_path: Option<PathBuf>,
    preferences_readable: bool,
    show_preferences: bool,
    settings_prompt: Option<preferences_management::SettingsPrompt>,
    theme_prompt: Option<theme_management::ThemePrompt>,
    startup: bool,
    show_help: bool,
    clipping: Option<String>,
    #[cfg(target_os = "macos")]
    service_clipping: Option<service_clippings::Prompt>,
    incoming_handoff: Option<handoff::Review>,
    mobile_pending_review: Option<mobile_review::Review>,
    mobile_open_prompt: Option<(PathBuf, String)>,
    ownership_prompt: Option<project_ownership::OwnershipPrompt>,
    handoff_selections: std::collections::BTreeMap<Uuid, handoff::Selection>,
    project_settings: metadata_view::SettingsView,
    recovery: Option<recovery_view::RecoveryView>,
    inspector_tab: InspectorTab,
    inspector_navigation: inspector_keyboard::Navigation,
    snapshot_inspector: snapshot_comparison::InspectorSnapshots,
    snapshot_cooldowns: quick_reference_snapshots::Cooldowns,
    snapshot_capture: quick_reference_snapshots::Capture,
    snapshots_manager: snapshots_manager::Manager,
    rich_editor: rich_view::RichEditor,
    shared_text_history: rich_view::TextHistory,
    media_viewer: media_view::MediaViewer,
    script_view: script_view::ScriptView,
    show_script_format: bool,
}

impl Workspace {
    fn new(project_path: Option<PathBuf>, shift_at_launch: bool) -> (Self, Vec<WorkspaceSession>) {
        let mut workspace = Self::blank();
        workspace.preferences_path = Preferences::local_path();
        workspace.startup = true;
        let sessions = workspace.restore_session(project_path, shift_at_launch);
        (workspace, sessions)
    }

    fn blank() -> Self {
        let project = Project::new("Untitled Project");
        let mut workspace = Self {
            window: None,
            saved: project.clone(),
            manual_save_bodies: ManualSaveBody::checkpoint(&project),
            close_backup_suppressed: false,
            backup_location_error: None,
            backup_to_zip: None,
            project,
            path: None,
            selected: None,
            project_copy: None,
            project_creation: None,
            template_chooser: Default::default(),
            template_dialog: None,
            save_as: None,
            project_import: None,
            last_project_copy: None,
            secondary: None,
            histories: Default::default(),
            #[cfg(target_os = "macos")]
            closed_split_history: None,
            collections: Default::default(),
            board: Default::default(),
            planning_view: Default::default(),
            secondary_cards: true,
            explicit_text_view: [None; 2],
            selection_content: [None, None],
            pending_compilable_selection: None,
            pending_flat_descendant_corkboard: None,
            pending_current_editor: None,
            pending_other_editor: None,
            pending_copyholder_open: None,
            enclosing_group_caret: [None; 2],
            prefer_document_for_text_groups: [false; 2],
            continuous: [false; 2],
            continuous_script_mode: [None, None],
            scrivenings_sessions: Default::default(),
            link_selection: false,
            editor_lock: Default::default(),
            stacked: false,
            reference_panels: Default::default(),
            table_comments: Default::default(),
            copyholders: Default::default(),
            navigation_focus: Default::default(),
            focus: None,
            typewriter_focus: None,
            layout_name: String::new(),
            search: search_view::SearchView::default(),
            search_highlights: Default::default(),
            quick_search: Default::default(),
            tree_reveal: None,
            binder_visible: true,
            binder_search_visible: false,
            binder_slide_out_until: None,
            binder_reveal_selection: None,
            binder_hoist: None,
            binder_selection: Vec::new(),
            detached_binder_selection: Vec::new(),
            detached_binder_anchor: None,
            binder_anchor: None,
            last_binder_move: None,
            binder_undo: Vec::new(),
            binder_redo: Vec::new(),
            binder_drag_hover: BinderDragHover::default(),
            story_binder: Default::default(),
            planning_trash_flash: None,
            find: find_view::FindView::default(),
            formatting_editors: Default::default(),
            utilities: Default::default(),
            completion: Default::default(),
            problem: None,
            diagnostics: Default::default(),
            draft_media_warning: None,
            confirm_web_conversion: None,
            web_page_import: None,
            failed_project_path: None,
            retry_startup_open: false,
            scrivener_source_directory: None,
            status: String::new(),
            pending: None,
            upgrade: None,
            approved_close: false,
            edited_at: None,
            autosave_failed: false,
            inspector: true,
            inspector_pinned: None,
            inspector_pane: None,
            active_secondary: false,
            confirm_trash: None,
            group_prompt: None,
            editor_append: Default::default(),
            document_merge: Default::default(),
            document_duplicate: None,
            docx_export_prompt: None,
            comment_export: None,
            final_draft_export: None,
            final_draft_split: None,
            outline_export_scope: None,
            opml_export_selection: None,
            opml_focused_editor: None,
            cards: true,
            compile_selection: None,
            compile_open_after_export: false,
            #[cfg(target_os = "macos")]
            compile_viewers: None,
            compile_settings: CompileSettings::default(),
            pandoc_word_available: false,
            kindle_availability: None,
            multimarkdown_html_available: false,
            compile_warnings: None,
            compile_pdf_log: None,
            compile_format_editor: Default::default(),
            page_setup: None,
            composition_page_view: Default::default(),
            external_sync: sync_view::SyncView::default(),
            show_targets: false,
            document_targets: Default::default(),
            writing_history_review: None,
            show_toolbar_progress: true,
            draft_recounts: Default::default(),
            organization_view: organization_view::OrganizationView::default(),
            preferences: Preferences::default(),
            preferences_path: None,
            preferences_readable: true,
            show_preferences: false,
            settings_prompt: None,
            theme_prompt: None,
            startup: false,
            show_help: false,
            clipping: None,
            #[cfg(target_os = "macos")]
            service_clipping: None,
            incoming_handoff: None,
            mobile_pending_review: None,
            mobile_open_prompt: None,
            ownership_prompt: None,
            handoff_selections: Default::default(),
            project_settings: metadata_view::SettingsView::default(),
            recovery: None,
            inspector_tab: InspectorTab::default(),
            inspector_navigation: Default::default(),
            snapshot_inspector: Default::default(),
            snapshot_cooldowns: Default::default(),
            snapshot_capture: Default::default(),
            snapshots_manager: Default::default(),
            rich_editor: rich_view::RichEditor::default(),
            shared_text_history: Default::default(),
            media_viewer: media_view::MediaViewer::default(),
            script_view: script_view::ScriptView::default(),
            show_script_format: false,
        };
        workspace.select_first();
        workspace
    }

    fn restore_session(
        &mut self,
        project_path: Option<PathBuf>,
        shift_at_launch: bool,
    ) -> Vec<WorkspaceSession> {
        let sessions =
            self.restore_preferences_and_session(project_path.is_some() || shift_at_launch);
        if let Some(path) = project_path {
            self.open_project_at(path);
        }
        sessions
    }

    fn restore_preferences_and_session(&mut self, suppress_reopen: bool) -> Vec<WorkspaceSession> {
        let Some(path) = &self.preferences_path else {
            return Vec::new();
        };
        let mut preferences = match Preferences::read_if_present(path) {
            Ok(Some(preferences)) => preferences,
            Ok(None) => {
                let mut preferences = Preferences::default();
                match backup_view::default_backup_config(path) {
                    Ok(config) => preferences.backup = Some(config),
                    Err(err) => {
                        preferences.automatic_backups_disabled = true;
                        self.problem = Some(format!("Could not create the backup folder. {err}"));
                    }
                }
                preferences
            }
            Err(err) => {
                self.preferences_readable = false;
                self.problem = Some(format!("Could not read preferences. {err}"));
                return Vec::new();
            }
        };
        let (sessions, consumed) = preferences.take_reopen();
        self.preferences = preferences;
        self.diagnostics.enabled_at_launch = self.preferences.show_internal_error_alerts;
        self.load_project_search_preference();
        if self.path.is_none() && self.project.editor_page_view.is_none() {
            self.project.editor_page_view = scribbler::preferences::EditorPageView::new_project(
                self.preferences.page_view.new_project,
            );
            self.saved.editor_page_view = self.project.editor_page_view;
        }
        if consumed {
            self.persist_preferences();
        }
        if suppress_reopen {
            return Vec::new();
        }
        let mut sessions = sessions.into_iter();
        if let Some(session) = sessions.next() {
            self.restore_project_session(session);
        }
        sessions.collect()
    }

    fn restore_project_session(&mut self, session: WorkspaceSession) {
        match Project::read_with_format(&session.path) {
            Ok((project, true)) if project.id == session.project => {
                self.upgrade = Some((project, session.path));
            }
            Ok((project, false)) if project.id == session.project => {
                if !self.open_saved(project, session.path) {
                    return;
                }
                self.selected = session
                    .selected
                    .filter(|id| self.project.get(*id).is_some())
                    .or(self.selected);
                self.secondary = session
                    .secondary
                    .filter(|id| self.project.get(*id).is_some());
                self.binder_reveal_selection = session
                    .binder_reveal_selection
                    .filter(|id| self.project.get(*id).is_some());
                self.inspector = session.inspector;
                self.inspector_tab = session.inspector_tab;
                self.inspector_pinned = session
                    .inspector_pinned
                    .filter(|id| self.project.get(*id).is_some());
                self.cards = session.cards;
                self.stacked = session.stacked;
                self.secondary_cards = session.secondary_cards;
                self.continuous = session.continuous;
                self.prefer_document_for_text_groups = session.prefer_document_for_text_groups;
            }
            Ok(_) => {
                self.problem =
                    Some("The previous project location now contains a different project.".into())
            }
            Err(err) => {
                self.failed_project_path = Some(session.path);
                self.problem = Some(format!("{} {err}", tr("Could not reopen the previous project.")));
            }
        }
    }

    fn persist_preferences(&mut self) {
        if self.preferences_readable
            && let Some(path) = &self.preferences_path
            && let Err(err) = self.preferences.write(path)
        {
            self.problem = Some(format!("{} {err}", tr("Could not save preferences.")));
        }
    }

    fn apply_appearance(&self, ctx: &egui::Context) {
        let mut visuals = if self.preferences.dark_appearance {
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = Color32::from_rgb(31, 36, 40);
            visuals.faint_bg_color = Color32::from_rgb(40, 46, 51);
            visuals.selection.bg_fill = Color32::from_rgb(38, 89, 79);
            visuals
        } else {
            let mut visuals = egui::Visuals::light();
            visuals.panel_fill = Color32::from_rgb(252, 252, 250);
            visuals.faint_bg_color = Color32::from_rgb(237, 242, 240);
            visuals.selection.bg_fill = Color32::from_rgb(202, 232, 221);
            visuals
        };
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = 5.into();
        }
        ctx.set_visuals(visuals);
    }

    fn preferences_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_preferences {
            return;
        }
        let mut changed = false;
        let mut appearance = false;
        let mut page_appearance = false;
        let mut open = self.show_preferences;
        egui::Window::new(tr("Preferences"))
            .open(&mut open)
            .resizable(false)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.add_enabled_ui(self.preferences_readable, |ui| {
                    self.settings_management_controls(ui);
                    ui.separator();
                    changed |= ui_language::settings(ui, &mut self.preferences.interface_language);
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.reopen_last_project,
                            tr("Reopen last project on launch"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.show_project_chooser,
                            tr("Show project chooser when no project is open"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.reopen_reference_panels,
                            tr("Reopen Quick Reference panels with projects"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.reference_notes_open_in_pane,
                            tr("Open Quick Reference comments and footnotes in the pane"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.snapshot_on_save,
                            tr("Take snapshots on manual save"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.snapshot_before_mobile_update,
                            tr("Take snapshots before updating documents from mobile"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.snapshot_sound,
                            tr("Play snapshot shutter sound"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.snapshot_notifications,
                            tr("Show snapshot notifications"),
                        )
                        .changed();
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.preferences.autosave_seconds)
                                .range(1..=300)
                                .prefix(tr("Autosave after "))
                                .suffix(tr(" seconds")),
                        )
                        .changed();
                    changed |= project_windows::automatic_quit::settings(ui, &mut self.preferences);
                    changed |= self.warning_settings(ui);
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.preferences.default_text_zoom)
                                .range(10..=800)
                                .prefix(tr("Default text zoom "))
                                .suffix("%"),
                        )
                        .changed();
                    page_appearance = page_view::preferences(ui, &mut self.preferences.page_view);
                    changed |= typewriter::preferences(ui, &mut self.preferences.typewriter);
                    changed |= project_completion::preferences(ui, &mut self.preferences);
                    ui.collapsing(tr("Revision Marking"), |ui| {
                        let settings = &mut self.preferences.revisions;
                        changed |= ui
                            .checkbox(
                                &mut settings.inspector_notes,
                                tr("Apply revision colors in Inspector Notes"),
                            )
                            .changed();
                        for level in scribbler::rich_text::RevisionLevel::ALL {
                            let current = settings.color(level);
                            let mut rgb = [current.red, current.green, current.blue];
                            ui.horizontal(|ui| {
                                if ui.color_edit_button_srgb(&mut rgb).changed() {
                                    settings.colors[level as usize] =
                                        scribbler::rich_text::TextColor::rgb(rgb[0], rgb[1], rgb[2]);
                                    changed = true;
                                }
                                ui.label(level.title());
                            });
                        }
                    });
                    changed |= ui
                        .checkbox(&mut self.preferences.smart_copy_paste, tr("Smart copy/paste"))
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.typing_clears_search_highlights,
                            tr("Typing clears search highlights"),
                        )
                        .changed();
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.external_sync_plain_text_blank_lines,
                            tr("Use blank lines between paragraphs in plain-text sync files"),
                        )
                        .changed();
                    ui.collapsing("Corrections", |ui| {
                        ui.collapsing(tr("Auto-Correction"), |ui| {
                            if cfg!(target_os = "macos") {
                                let mut automatic = self.spelling_settings().automatic;
                                if ui
                                    .checkbox(&mut automatic, tr("Correct spelling errors as you type"))
                                    .changed()
                                {
                                    self.preferences.correct_spelling_as_you_type = Some(automatic);
                                    changed = true;
                                }
                            }
                            changed |= ui
                                .checkbox(
                                    &mut self.preferences.capitalize_sentences,
                                    tr("Fix capitalization of sentences"),
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.preferences.superscript_ordinals,
                                    tr("Superscript ordinals (1st, 2nd, etc.)"),
                                )
                                .changed();
                        });
                        changed |=
                            smart_typography::preferences(ui, &mut self.preferences.punctuation);
                    });
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.treat_text_parents_as_folders,
                            tr("Treat all documents with subdocuments as folders"),
                        )
                        .changed();
                    let previous = self.preferences.scrivenings;
                    ui.collapsing(tr("Combined Editor"), |ui| {
                        scrivenings::options(ui, &mut self.preferences.scrivenings);
                    });
                    changed |= previous != self.preferences.scrivenings;
                    changed |= self.backup_preferences(ui);
                    changed |= self.citation_preferences(ui);
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.spanish_style_dialogue,
                            tr("Recognize Spanish-style dialogue"),
                        )
                        .changed();
                    ui.collapsing(tr("Outline Font"), |ui| {
                        let font = &mut self.preferences.outline_font;
                        let before = font.clone();
                        direct_print::font_options(ui, font);
                        changed |= *font != before;
                    });
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.web_archive_links_open_in_browser,
                            tr("Open archived page links in the default browser"),
                        )
                        .on_hover_text(
                            "Hold Option while clicking to reverse the link destination.",
                        )
                        .changed();
                    ui.collapsing(tr("Behaviors"), |ui| {
                        ui.collapsing(tr("Outliner"), |ui| {
                            changed |= ui
                                .checkbox(
                                    &mut self.preferences.disable_live_outline_row_resizing,
                                    tr("Disable live row resizing"),
                                )
                                .changed();
                        });
                        ui.collapsing("Navigation", |ui| {
                            changed |= ui
                                .checkbox(
                                    &mut self.preferences.automatically_load_bookmark_web_pages,
                                    tr("Automatically load web pages in bookmarks preview"),
                                )
                                .changed();
                            changed |= ui
                                .checkbox(
                                    &mut self.preferences.allow_limited_copyholder_web_navigation,
                                    tr("Allow limited navigation in web pages"),
                                )
                                .on_hover_text(
                                    "Hold Option to reverse the destination for one action.",
                                )
                                .changed();
                        });
                    });
                    ui.collapsing(tr("Binder Images"), |ui| {
                        changed |= ui
                            .checkbox(
                                &mut self.preferences.link_dropped_binder_images,
                                tr("Link Binder images dropped into text"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.preferences.bookmark_linked_binder_image_origins,
                                tr("Bookmark the referring document on a linked image’s source"),
                            )
                            .changed();
                    });
                    ui.collapsing(tr("File Import"), |ui| {
                        use interchange::HtmlImportMode;
                        let options = &mut self.preferences.web_import;
                        ui.horizontal(|ui| {
                            ui.label(tr("Import HTML files as"));
                            changed |= ui
                                .radio_value(
                                    &mut options.html,
                                    HtmlImportMode::WebArchives,
                                    "WebArchives",
                                )
                                .changed();
                            changed |= ui
                                .radio_value(&mut options.html, HtmlImportMode::Text, "Text")
                                .changed();
                        });
                        changed |= ui
                            .checkbox(
                                &mut options.convert_archives_to_text,
                                tr("Convert imported WebArchives and web pages to text"),
                            )
                            .changed();
                        ui.horizontal(|ui| {
                            ui.label(tr("Plain-text file extensions"));
                            changed |= ui
                                .text_edit_singleline(&mut options.plain_text_extensions)
                                .on_hover_text("Separate extensions with commas or spaces.")
                                .changed();
                        });
                    });
                    ui.collapsing(tr("OPML Import"), |ui| {
                        let options = &mut self.preferences.opml_import;
                        let before = *options;
                        egui::ComboBox::from_label("Import notes as")
                            .selected_text(options.notes.name())
                            .show_ui(ui, |ui| {
                                for notes in ImportNotes::ALL {
                                    ui.selectable_value(&mut options.notes, notes, notes.name());
                                }
                            });
                        ui.checkbox(
                            &mut options.headings_as_text,
                            tr("Import headings as text documents"),
                        );
                        ui.checkbox(&mut options.wrap_in_folder, tr("Import into a folder"));
                        changed |= *options != before;
                    });
                    ui.collapsing(tr("Scapple Import"), |ui| {
                        changed |= ui
                            .checkbox(
                                &mut self.preferences.scapple_first_lines_are_titles,
                                tr("Import first lines of notes as titles only"),
                            )
                            .changed();
                    });
                    ui.collapsing(tr("Author Information"), |ui| {
                        let author = &mut self.preferences.author;
                        changed |= option_field_text(ui, "Full name", &mut author.full_name);
                        changed |= option_field_text(ui, "Forename", &mut author.forename);
                        changed |= option_field_text(ui, "Surname", &mut author.surname);
                    });
                    changed |= ui
                        .checkbox(
                            &mut self.preferences.script_picker_on_empty_return,
                            tr("Open script element picker on Return in an empty paragraph"),
                        )
                        .changed();
                    #[cfg(target_os = "macos")]
                    {
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.preferences.playback_rewind_seconds)
                                    .range(1..=u32::MAX)
                                    .prefix(tr("Playback rewind on pause: "))
                                    .suffix(tr(" seconds")),
                            )
                            .changed();
                        ui.horizontal(|ui| {
                            ui.label(tr("Media timestamp format"));
                            changed |= ui
                                .add(
                                    TextEdit::singleline(
                                        &mut self.preferences.media_timestamp_pattern,
                                    )
                                    .hint_text(
                                        scribbler::scriptwriting::DEFAULT_MEDIA_TIMESTAMP_PATTERN,
                                    ),
                                )
                                .changed();
                        });
                        changed |= ui
                            .checkbox(
                                &mut self.preferences.prompt_clipping_title,
                                tr("Ask for a clipping title"),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut self.preferences.raise_clipping_window,
                                tr("Bring Scribbler forward for clippings"),
                            )
                            .changed();
                    }
                    appearance = ui
                        .checkbox(&mut self.preferences.dark_appearance, tr("Dark appearance"))
                        .changed();
                    ui.collapsing(tr("Outliner"), |ui| {
                        let mut compile_only =
                            self.preferences.outliner_compile_only_totals.unwrap_or(
                                self.project.group_views.outline_columns.compile_only_totals,
                            );
                        if ui
                            .checkbox(
                                &mut compile_only,
                                tr("Total columns only count documents included in Compile"),
                            )
                            .changed()
                        {
                            self.preferences.outliner_compile_only_totals = Some(compile_only);
                            changed = true;
                        }
                    });
                });
                if !self.preferences_readable {
                    ui.label(tr("The existing settings file is unreadable."));
                }
            });
        self.show_preferences = open;
        if appearance {
            self.apply_appearance(ctx);
        }
        if page_appearance || appearance {
            self.reference_panels.repaint(ctx);
        }
        if changed || page_appearance || appearance {
            self.persist_preferences();
        }
        if open {
            self.settings_management_dialog(ctx);
            self.theme_management_dialog(ctx);
        } else {
            self.settings_prompt = None;
            self.theme_prompt = None;
        }
    }

    fn citation_preferences(&mut self, ui: &mut egui::Ui) -> bool {
        if !cfg!(target_os = "macos") {
            return false;
        }
        ui.separator();
        ui.horizontal(|ui| {
            let mut changed = false;
            if ui.button(tr("Choose Citation Manager…")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_directory("/Applications")
                    .add_filter("Applications", &["app"])
                    .pick_file()
            {
                match citations::application_name(&path) {
                    Ok(name) => {
                        changed = self.preferences.citation_application.as_ref() != Some(&name);
                        self.preferences.citation_application = Some(name);
                    }
                    Err(error) => self.problem = Some(error.to_string()),
                }
            }
            let label = self
                .preferences
                .citation_application
                .as_deref()
                .unwrap_or("No citation manager configured");
            ui.label(label);
            if self.preferences.citation_application.is_some() && ui.small_button("Clear").clicked()
            {
                self.preferences.citation_application = None;
                changed = true;
            }
            changed
        })
        .inner
    }

    fn prepare_project_close(&mut self) -> bool {
        self.sync_on_close()
            && (self.close_backup_suppressed || self.backup_current(BackupTrigger::Close))
    }

    fn resolve_upgrade(&mut self, confirmed: bool) {
        let Some((project, path)) = self.upgrade.take() else {
            return;
        };
        if !confirmed {
            return;
        }
        if self.path.as_ref() != Some(&path) && !self.prepare_project_close() {
            return;
        }

        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let (current, needs_upgrade) = Project::read_with_format(&path)?;
            if !needs_upgrade || current != project {
                return Err(
                    std::io::Error::other("The project changed on disk. Open it again.").into(),
                );
            }
            let config = self
                .preferences
                .backup
                .clone()
                .unwrap_or_else(|| BackupConfig {
                    destination: path.with_file_name("Scribbler Backups"),
                    on_open: false,
                    on_close: false,
                    compression: Compression::None,
                    retention: None,
                    dated_names: true,
                    retention_disabled: false,
                });
            if self.preferences.backup.is_some() {
                backup::backup_project_to_existing_folder(
                    &config,
                    BackupTrigger::BeforeUpgrade,
                    project.id,
                    &path,
                )?;
            } else {
                backup::backup_project(&config, BackupTrigger::BeforeUpgrade, project.id, &path)?;
            }
            project.write(&path)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.load(project, path);
                self.schedule_sync_on_open();
            }
            Err(err) => self.problem = Some(format!("Could not upgrade the project. {err}")),
        }
    }

    fn open_saved(&mut self, project: Project, path: PathBuf) -> bool {
        if self.path.as_ref() != Some(&path) && !self.prepare_project_close() {
            return false;
        }
        if !self.backup_on_open(&project, &path) {
            return false;
        }
        self.load(project, path);
        self.schedule_sync_on_open();
        true
    }

    fn select_first(&mut self) {
        self.project_copy = None;
        self.save_as = None;
        self.cancel_project_import();
        self.page_setup = None;
        self.composition_page_view = Default::default();
        self.incoming_handoff = None;
        self.mobile_pending_review = None;
        self.mobile_open_prompt = None;
        self.ownership_prompt = None;
        self.board = Default::default();
        self.planning_view = Default::default();
        self.collections = Default::default();
        self.utilities = Default::default();
        self.selected = self
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .and_then(|root| root.children.first())
            .map(|item| item.id);
        self.close_split();
        self.editor_lock = Default::default();
        self.inspector_pinned = None;
        self.snapshot_inspector = Default::default();
        self.snapshot_cooldowns = Default::default();
        self.snapshot_capture = Default::default();
        self.project_settings.close();
        self.histories = Default::default();
        self.continuous = [false; 2];
        self.explicit_text_view = [None; 2];
        self.selection_content = [None, None];
        self.pending_compilable_selection = None;
        self.pending_flat_descendant_corkboard = None;
        self.enclosing_group_caret = [None; 2];
        self.prefer_document_for_text_groups = [false; 2];
        self.continuous_script_mode = [None, None];
        self.scrivenings_sessions = Default::default();
        self.reference_panels = Default::default();
        self.copyholders = Default::default();
        self.navigation_focus = Default::default();
        self.typewriter_focus = None;
        self.completion = Default::default();
        self.media_viewer.clear();
        #[cfg(target_os = "macos")]
        self.media_viewer.load_project(&self.project);
        self.rich_editor.revision = self.project.revision_level;
        self.rich_editor.spelling = Default::default();
        self.rich_editor.clear_image_previews();
        self.shared_text_history = Default::default();
        self.search = search_view::SearchView::default();
        self.search_highlights = Default::default();
        self.load_project_search_preference();
        self.quick_search = Default::default();
        self.snapshots_manager = Default::default();
        self.tree_reveal = None;
        self.binder_visible = true;
        self.binder_search_visible = self.sidebar_search_collection().is_some();
        self.binder_slide_out_until = None;
        self.binder_reveal_selection = None;
        self.last_binder_move = None;
        self.clear_binder_history();
        self.binder_drag_hover = BinderDragHover::default();
        self.planning_trash_flash = None;
        self.group_prompt = None;
        self.editor_append = Default::default();
        self.document_merge = Default::default();
        self.document_duplicate = None;
        self.docx_export_prompt = None;
        self.comment_export = None;
        self.final_draft_export = None;
        self.final_draft_split = None;
        self.outline_export_scope = None;
        self.opml_export_selection = None;
        self.opml_focused_editor = None;
        self.confirm_trash = None;
        self.confirm_web_conversion = None;
        self.web_page_import = None;
        self.binder_selection.clear();
        self.detached_binder_selection.clear();
        self.detached_binder_anchor = None;
        self.binder_anchor = None;
        self.binder_hoist = None;
        self.find.regex_undo = Default::default();
        self.formatting_editors = Default::default();
        self.restore_compile_settings();
        self.compile_selection = None;
        self.pandoc_word_available = false;
        self.multimarkdown_html_available = false;
        self.compile_warnings = None;
        self.compile_pdf_log = None;
        self.external_sync = sync_view::SyncView::default();
        self.show_targets = false;
        self.document_targets = Default::default();
        self.writing_history_review = None;
        self.draft_recounts = Default::default();
        self.organization_view = organization_view::OrganizationView::default();
    }

    fn reset_open_project_view(&mut self) {
        self.story_binder = Default::default();
        let mut disclosure = BinderDisclosure {
            overlay: None,
            changed: false,
        };
        for section in &mut self.project.items {
            disclosure.set(section, false);
            disclosure.set_branch(&mut section.children, false);
        }
        self.select_first();
    }

    fn dirty(&self) -> bool {
        self.edited_at.is_some()
    }

    fn edited(&mut self) {
        self.close_backup_suppressed = false;
        self.edited_at = Some(Instant::now());
        self.autosave_failed = false;
        self.rich_editor.invalidate_binder_image_documents();
    }

    fn request(&mut self, action: Action, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        self.collect_external_research_edits(None);
        if let Action::Quit { reverse_policy } = action
            && let Some(window) = &mut self.window
        {
            window.quit = Some(reverse_policy);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            return;
        }
        if self.dirty()
            && matches!(
                action,
                Action::CloseProject | Action::CloseProjectAndResetDisplay | Action::Quit { .. }
            )
            && self.saves_for_automatic_sync_on_close()
            && !self.save(false)
        {
            return;
        }
        if self.dirty()
            && !(self.window.is_some()
                && matches!(action, Action::New | Action::Open | Action::OpenRecent(_)))
        {
            self.pending = Some(action);
        } else {
            self.proceed(action, ctx);
        }
    }

    fn proceed(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::New => {
                self.open_template_chooser();
            }
            Action::Open => self.choose_project_to_open(ctx, || {
                rfd::FileDialog::new()
                    .add_filter("Projects", &[PROJECT_EXTENSION, "scriv", "scrivx"])
                    .pick_file()
            }),
            Action::OpenRecent(path) => self.request_open_project(path, ctx),
            Action::ImportPackage | Action::ImportManifest => {
                let dialog = rfd::FileDialog::new();
                let path = if matches!(action, Action::ImportPackage) {
                    dialog.pick_folder()
                } else {
                    dialog
                        .add_filter("Scrivener manifest", &["scrivx"])
                        .pick_file()
                };
                let Some(path) = path else { return };
                self.convert_external_project(&path);
            }
            Action::CloseProject => {
                self.close_project(ctx, ctx.viewport_id());
            }
            Action::CloseProjectAndResetDisplay => {
                self.close_project_and_reset_display(ctx);
            }
            Action::Quit { reverse_policy } => {
                if !self.prepare_project_close() {
                    return;
                }
                if let Some((path, panels)) = self.reference_panel_session() {
                    self.preferences.reference_panels.insert(path, panels);
                }
                if let Some((path, copyholders)) = self.copyholder_session() {
                    self.preferences.copyholders.insert(path, copyholders);
                }
                self.store_inspector_bookmark_session();
                self.preferences.record_quit_sessions(
                    self.workspace_session().into_iter().collect(),
                    reverse_policy,
                );
                self.persist_preferences();
                self.approved_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn convert_external_project(&mut self, path: &std::path::Path) {
        match interchange::import_scrivener_with_warnings(path) {
            Ok(import) => {
                if !self.prepare_project_close() {
                    return;
                }
                self.install_scrivener_conversion(import);
                self.scrivener_source_directory = None;
            }
            Err(err) => self.problem = Some(format!("Could not import the project. {err}")),
        }
    }

    fn install_scrivener_conversion(&mut self, import: interchange::ScrivenerImport) {
        self.remember_reference_views();
        self.project = import.project;
        if let Some(progress) = &mut self.project.targets {
            progress.open_session(std::time::SystemTime::now());
        }
        self.problem = (!import.warnings.is_empty()).then(|| {
            if import.binder_recovered {
                import.warnings.join("\n")
            } else {
                format!(
                    "Imported the project with omissions.\n{}",
                    import.warnings.join("\n")
                )
            }
        });
        self.failed_project_path = None;
        self.manual_save_bodies.clear();
        self.retry_startup_open = false;
        self.startup = false;
        self.path = None;
        self.reset_open_project_view();
        self.recalculate_session_goal(std::time::SystemTime::now());
        self.edited();
    }

    fn close_project(&mut self, ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
        if !self.prepare_project_close() {
            return false;
        }
        self.remember_reference_views();
        self.finish_project_close(ctx, viewport);
        true
    }

    fn close_project_and_reset_display(&mut self, ctx: &egui::Context) {
        if !self.prepare_project_close() {
            return;
        }
        if let Some(path) = &self.path {
            // The live view may still contain changes discarded at the close prompt.
            let mut reset = self.saved.clone();
            reset.editor_page_view = scribbler::preferences::EditorPageView::new_project(
                self.preferences.page_view.new_project,
            );
            reset.editor_line_numbers = Default::default();
            reset.editor_magnification = Default::default();
            reset.group_views.outline_columns = Default::default();
            reset.group_views.outline_count_columns = Default::default();
            reset.group_views.outline_custom_columns = Default::default();
            reset.group_views.outline_row_presentation = Default::default();
            reset.group_views.outline_title_widths = Default::default();
            reset.group_views.outline_keywords = Default::default();
            reset.group_views.binder_label_colors = false;

            let mut preferences = self.preferences.clone();
            let preferences_changed = preferences.clear_project_display_sessions(path, reset.id);
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                if Project::read(path)? != self.saved {
                    return Err(std::io::Error::other("The saved project changed on disk.").into());
                }
                let preferences_path = self
                    .preferences_path
                    .as_deref()
                    .filter(|_| preferences_changed);
                if let Some(preferences_path) = preferences_path {
                    if !self.preferences_readable {
                        return Err(
                            std::io::Error::other("The preferences file is unreadable.").into()
                        );
                    }
                    preferences.write(preferences_path)?;
                }
                if reset != self.saved
                    && let Err(error) = reset.write_if_unchanged(path, &self.saved)
                {
                    // Keep the saved sessions if publishing the project reset fails.
                    if let Some(preferences_path) = preferences_path
                        && let Err(restore) = self.preferences.write(preferences_path)
                    {
                        return Err(std::io::Error::other(format!(
                            "{error}. Could not restore the previous display preferences. {restore}"
                        ))
                        .into());
                    }
                    return Err(error.into());
                }
                Ok(())
            })();
            if let Err(error) = result {
                self.problem = Some(format!("{} {error}", tr("Could not reset the project display.")));
                return;
            }
            self.preferences = preferences;
        }
        self.inspector = true;
        self.inspector_tab = Default::default();
        self.inspector_navigation = Default::default();
        self.cards = true;
        self.secondary_cards = true;
        self.link_selection = false;
        self.finish_project_close(ctx, ctx.viewport_id());
    }

    fn finish_project_close(&mut self, ctx: &egui::Context, viewport: egui::ViewportId) {
        if let Some(focus) = self.focus.take() {
            ctx.send_viewport_cmd_to(
                viewport,
                egui::ViewportCommand::Fullscreen(focus.previous_fullscreen),
            );
        }
        self.media_viewer.clear();
        self.snapshots_manager = Default::default();
        self.project = Project::new("Untitled Project");
        self.project.editor_page_view = scribbler::preferences::EditorPageView::new_project(
            self.preferences.page_view.new_project,
        );
        self.startup = true;
        self.retry_startup_open = false;
        self.scrivener_source_directory = None;
        self.saved = self.project.clone();
        self.manual_save_bodies.clear();
        self.path = None;
        self.edited_at = None;
        self.autosave_failed = false;
        self.select_first();
        if self.window.as_ref().is_some_and(|window| window.secondary) {
            self.approved_close = true;
            ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Close);
        }
    }

    fn reference_panel_session(&self) -> Option<(PathBuf, ProjectReferencePanels)> {
        let path = reference_project_path(self.path.as_ref()?);
        let panels = self
            .reference_panels
            .session(&self.project, self.preferences.reopen_reference_panels);
        if panels == Default::default() && !self.preferences.reference_panels.contains_key(&path) {
            return None;
        }
        Some((
            path,
            ProjectReferencePanels {
                project: self.project.id,
                panels,
            },
        ))
    }

    fn toggle_reference_panel_floating(&mut self, ctx: &egui::Context) {
        if self
            .reference_panels
            .toggle_floating(ctx, self.focus.is_some())
            && let Some((path, session)) = self.reference_panel_session()
        {
            self.preferences.reference_panels.insert(path, session);
            self.persist_preferences();
        }
    }

    fn window_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        if !self.startup && self.focus.is_none() {
            self.workspace_page_commands(ui);
            ui.separator();
        }
        scratch_pad::open_menu_item(ui);
        if ui.button("Zoom").clicked() {
            #[cfg(target_os = "macos")]
            eframe::macos_perform_viewport_zoom(ui.ctx(), ui.ctx().viewport_id());
            #[cfg(not(target_os = "macos"))]
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(
                !ui.input(|input| input.viewport().maximized.unwrap_or(false)),
            ));
            ui.close();
        }
        if self
            .reference_panels
            .float_menu_item(ui, self.focus.is_some())
        {
            self.toggle_reference_panel_floating(ui.ctx());
            ui.close();
        }
    }

    fn reference_window_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(tr("Window"), |ui| self.window_toolbar_commands(ui));
    }

    fn copyholder_session(&self) -> Option<(PathBuf, ProjectCopyholders)> {
        let path = reference_project_path(self.path.as_ref()?);
        let session = self
            .copyholders
            .session(&self.project, self.secondary, self.stacked);
        if session == Default::default() && !self.preferences.copyholders.contains_key(&path) {
            return None;
        }
        Some((
            path,
            ProjectCopyholders {
                project: self.project.id,
                session,
            },
        ))
    }

    fn remember_reference_views(&mut self) {
        let mut changed = self.store_inspector_bookmark_session();
        if let Some((path, panels)) = self.reference_panel_session()
            && self.preferences.reference_panels.get(&path) != Some(&panels)
        {
            self.preferences.reference_panels.insert(path, panels);
            changed = true;
        }
        if let Some((path, copyholders)) = self.copyholder_session()
            && self.preferences.copyholders.get(&path) != Some(&copyholders)
        {
            self.preferences.copyholders.insert(path, copyholders);
            changed = true;
        }
        if changed {
            self.persist_preferences();
        }
    }

    fn workspace_session(&self) -> Option<WorkspaceSession> {
        self.path.clone().map(|path| WorkspaceSession {
            path,
            project: self.project.id,
            selected: self.selected,
            binder_reveal_selection: self.binder_reveal_selection,
            secondary: self.secondary,
            inspector: self.inspector,
            inspector_tab: self.inspector_tab,
            inspector_pinned: self.inspector_pinned,
            cards: self.cards,
            stacked: self.stacked,
            secondary_cards: self.secondary_cards,
            continuous: self.continuous,
            prefer_document_for_text_groups: self.prefer_document_for_text_groups,
        })
    }

    fn request_window_close(&mut self, ctx: &egui::Context) {
        self.upgrade = None;
        let action = if self
            .window
            .as_ref()
            .is_some_and(|window| window.secondary || !self.startup)
        {
            Action::CloseProject
        } else {
            Action::Quit {
                reverse_policy: false,
            }
        };
        self.request(action, ctx);
    }

    fn choose_project_to_open(
        &mut self,
        ctx: &egui::Context,
        choose: impl FnOnce() -> Option<PathBuf>,
    ) {
        if let Some(path) = choose() {
            self.request_open_project(path, ctx);
        }
    }

    fn request_open_project(&mut self, path: PathBuf, ctx: &egui::Context) {
        if let Some(window) = &mut self.window {
            window.open = Some(project_windows::OpenProject {
                path,
                template: None,
            });
            ctx.request_repaint();
        } else {
            self.open_project_at(path);
        }
    }

    fn open_project_at(&mut self, path: PathBuf) {
        if is_scrivener_project(&path) {
            self.open_scrivener_project(&path);
        } else {
            self.open_native_project_at(path);
        }
    }

    fn open_native_project_at(&mut self, path: PathBuf) {
        match Project::read_with_format(&path) {
            Ok((project, true)) => self.upgrade = Some((project, path)),
            Ok((project, false)) => {
                self.open_saved(project, path);
            }
            Err(err) => {
                self.failed_project_path = Some(path);
                self.problem = Some(format!("{} {err}", tr("Could not open the project.")));
            }
        }
    }

    fn open_scrivener_project(&mut self, path: &std::path::Path) {
        if !self.check_scrivener_ownership(path) {
            self.open_scrivener_copy(path, false);
        }
    }

    fn open_scrivener_copy(&mut self, path: &std::path::Path, desktop_only: bool) {
        self.mobile_open_prompt = None;
        let imported = (|| {
            let path = std::path::absolute(path)?;
            let source_directory = if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("scrivx"))
            {
                path.parent().unwrap_or(&path)
            } else {
                &path
            }
            .canonicalize()?;
            let imported = if desktop_only {
                interchange::open_scrivener_desktop_with_warnings(&path)?
            } else {
                interchange::open_scrivener_with_mobile_snapshots(
                    &path,
                    self.preferences.snapshot_before_mobile_update,
                )?
            };
            Ok::<_, std::io::Error>((imported, source_directory))
        })();
        match imported {
            Ok((imported, source_directory)) => {
                self.install_scrivener_conversion(imported);
                self.scrivener_source_directory = Some(source_directory);
            }
            Err(err) => {
                self.retry_startup_open = self.startup;
                self.failed_project_path = None;
                if interchange::can_open_desktop_after_mobile_error(&err) {
                    self.mobile_open_prompt = Some((path.to_owned(), err.to_string()));
                } else {
                    self.problem = Some(format!("{} {err}", tr("Could not open the Scrivener project.")));
                }
            }
        }
    }

    fn resolve_mobile_open(&mut self, desktop_only: bool) {
        if let Some((path, _)) = self.mobile_open_prompt.take()
            && desktop_only
        {
            if let Some(window) = &mut self.window {
                window.open_desktop_after_mobile = Some(path);
            } else {
                self.open_scrivener_copy(&path, true);
            }
        }
    }

    fn mobile_open_dialog(&mut self, ctx: &egui::Context) {
        let Some((_, problem)) = &self.mobile_open_prompt else {
            return;
        };
        let mut decision = None;
        egui::Modal::new(egui::Id::new("pending mobile project Open")).show(ctx, |ui| {
            ui.heading("Pending mobile changes");
            ui.label(problem);
            ui.horizontal(|ui| {
                if ui.button("Cancel Open").clicked() {
                    decision = Some(false);
                }
                if ui.button("Open Desktop Version").clicked() {
                    decision = Some(true);
                }
            });
        });
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            decision = Some(false);
        }
        if let Some(desktop_only) = decision {
            self.resolve_mobile_open(desktop_only);
        }
    }

    fn remember_project(&mut self, path: &std::path::Path) {
        if self.preferences.visit_project(path) {
            self.persist_preferences();
        }
    }

    fn load(&mut self, project: Project, path: PathBuf) {
        self.close_backup_suppressed = false;
        self.backup_location_error = None;
        self.backup_to_zip = None;
        if self.path.as_ref() != Some(&path) || self.project.id != project.id {
            self.remember_reference_views();
        }
        let project_key = reference_project_path(&path);
        let panels = self
            .preferences
            .reference_panels
            .get(&project_key)
            .filter(|saved| saved.project == project.id)
            .map(|saved| saved.panels.clone())
            .unwrap_or_default();
        self.status.clear();
        self.startup = false;
        self.retry_startup_open = false;
        self.scrivener_source_directory = None;
        self.remember_project(&path);
        self.saved = project.clone();
        self.manual_save_bodies = ManualSaveBody::checkpoint(&project);
        self.project = project;
        let story_migrated = self.project.migrate_story_documents();
        if let Some(progress) = &mut self.project.targets {
            progress.open_session(std::time::SystemTime::now());
        }
        self.path = Some(path);
        self.edited_at = None;
        self.autosave_failed = false;
        self.reset_open_project_view();
        self.restore_binder_routing(&project_key);
        self.restore_map_session();
        let session_changed = self.project.targets != self.saved.targets;
        if self.recalculate_session_goal(std::time::SystemTime::now()) || session_changed || story_migrated {
            self.edited();
        }
        if let Some(split) = self
            .project
            .editor_page_view
            .and_then(|layout| layout.split)
            && self.project.get(split.secondary).is_some()
        {
            self.selected = split
                .primary
                .filter(|id| self.project.get(*id).is_some())
                .or(self.selected);
            self.secondary = Some(split.secondary);
            self.stacked = split.stacked;
        }
        self.reference_panels.load(
            &self.project,
            panels,
            self.preferences.reopen_reference_panels,
        );
        if let Some(saved) = self
            .preferences
            .copyholders
            .get(&project_key)
            .filter(|saved| saved.project == self.project.id)
        {
            if let Some(secondary) = saved.session.secondary_editor {
                self.secondary = self
                    .project
                    .get(secondary)
                    .map(|_| secondary)
                    .or(self.selected);
                self.stacked = saved.session.stacked;
            }
            self.copyholders
                .restore(&self.project, saved.session.clone());
        }
        self.restore_active_saved_search();
    }

    fn manual_save(&mut self, as_copy: bool) -> bool {
        if !self.save_with_snapshots(as_copy) {
            return false;
        }
        if !as_copy {
            self.backup_current(BackupTrigger::ManualSave);
        }
        true
    }

    fn save_and_rebuild_search_indexes(&mut self) -> bool {
        // Project and snapshot searches derive their results from project content.
        if let Some(path) = &self.path
            && let Ok(saved) = Project::read(path)
        {
            let selection = self.project_search_selection();
            self.search.update(&saved, &selection, true);
            self.snapshots_manager.refresh_open(&saved);
        }
        let saved = self.manual_save(false);
        // Keep open results current with pending edits and snapshots made by Save.
        self.refresh_project_search(true);
        self.snapshots_manager.refresh_open(&self.project);
        saved
    }

    fn save_with_snapshots(&mut self, as_copy: bool) -> bool {
        self.save_project(
            as_copy,
            SaveMode::Manual {
                snapshots: self.preferences.snapshot_on_save,
            },
        )
    }

    fn save(&mut self, as_copy: bool) -> bool {
        self.save_project(as_copy, SaveMode::Automatic)
    }

    fn save_project(&mut self, as_copy: bool, mode: SaveMode) -> bool {
        self.save_project_with_destination(as_copy, mode, |title| {
            rfd::FileDialog::new()
                .add_filter("Scribbler project", &[PROJECT_EXTENSION])
                .set_file_name(format!("{title}.{PROJECT_EXTENSION}"))
                .save_file()
        })
    }

    fn save_project_with_destination(
        &mut self,
        as_copy: bool,
        mode: SaveMode,
        choose: impl FnOnce(&str) -> Option<PathBuf>,
    ) -> bool {
        let path = if as_copy { None } else { self.path.clone() };
        let Some(path) = path.or_else(|| {
            choose(&self.project.title).map(|path| with_extension(path, PROJECT_EXTENSION))
        }) else {
            return false;
        };

        self.publish_project(path, as_copy, mode, None)
    }

    fn save_project_at(&mut self, path: PathBuf, as_copy: bool, snapshots: bool) -> bool {
        self.publish_project(path, as_copy, SaveMode::Manual { snapshots }, None)
    }

    fn publish_project(
        &mut self,
        path: PathBuf,
        as_copy: bool,
        mode: SaveMode,
        replacement: Option<SaveAsReplacement>,
    ) -> bool {
        if let Some(source) = &self.scrivener_source_directory {
            if !is_native_project(&path) {
                self.problem = Some(tr("Choose a .scbr project filename.").into());
                return false;
            }
            if path
                .canonicalize()
                .is_ok_and(|path| path.starts_with(source))
                || path
                    .parent()
                    .and_then(|parent| parent.canonicalize().ok())
                    .is_some_and(|parent| parent.starts_with(source))
            {
                self.problem = Some(tr("Choose a destination outside the Scrivener project.").into());
                return false;
            }
        }
        #[cfg(target_os = "macos")]
        self.collect_external_research_edits(None);
        let mut candidate = self.project.clone();
        if !candidate.editor_line_numbers.is_default() {
            candidate.editor_page_view.get_or_insert_default();
        }
        if let Some(layout) = &mut candidate.editor_page_view {
            layout.split = self
                .secondary
                .map(|secondary| scribbler::preferences::PageViewSplit {
                    primary: self.selected,
                    secondary,
                    stacked: self.stacked,
                });
        }
        #[cfg(target_os = "macos")]
        {
            let mut positions = self.media_viewer.positions(self.active_secondary);
            positions.retain(|id, _| candidate.get(*id).is_some());
            candidate.playback_positions_ms = positions;
            candidate.playback_rewind_on_pause = self.media_viewer.rewind_on_pause();
        }
        candidate.title = title_from_path(&path);
        if as_copy && let Some(sync) = &mut candidate.external_sync_config {
            sync.config.automatic = false;
        }
        if let SaveMode::Manual { snapshots: true } = mode {
            if as_copy {
                for old in walk(&self.saved.items)
                    .into_iter()
                    .filter(|item| item.kind == Kind::Text)
                {
                    if let Some(updated) = candidate.get_mut(old.id)
                        && (updated.text != old.text
                            || updated.rich_text != old.rich_text
                            || updated.script != old.script)
                    {
                        updated
                            .text_snapshots
                            .push(old.snapshot("Before Manual Save"));
                    }
                }
            } else {
                for (id, old) in &self.manual_save_bodies {
                    if let Some(updated) = candidate.get_mut(*id)
                        && updated.kind == Kind::Text
                        && old.changed(updated)
                    {
                        updated.text_snapshots.push(old.snapshot());
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        let pinned_save =
            favorite_projects::PinnedSave::prepare(self.preferences_path.as_deref(), &path);
        let published = if let Some(replacement) = replacement {
            replacement.publish(&candidate, self.path.as_deref())
        } else if as_copy || (self.scrivener_source_directory.is_some() && self.path.is_none()) {
            candidate.write_new(&path).map(|()| None)
        } else if self.path.as_ref() == Some(&path) {
            candidate
                .write_if_unchanged(&path, &self.saved)
                .map(|()| None)
        } else {
            candidate.write(&path).map(|()| None)
        };
        match published {
            Ok(retained) => {
                #[cfg(target_os = "macos")]
                if let Some(pin) = pinned_save
                    && let Err(error) = pin.published(&path)
                {
                    eprintln!("Could not update the favorite for {}. {error}", path.display());
                }
                let changing_path = self.path.as_ref() != Some(&path);
                if changing_path || candidate != self.saved {
                    self.close_backup_suppressed = false;
                    self.backup_location_error = None;
                }
                if changing_path {
                    self.remember_reference_views();
                }
                if as_copy || matches!(mode, SaveMode::Manual { .. }) {
                    self.manual_save_bodies = ManualSaveBody::checkpoint(&candidate);
                }
                self.saved = candidate.clone();
                self.project = candidate;
                self.remember_project(&path);
                self.path = Some(path);
                self.store_binder_routing();
                self.remember_reference_views();
                if changing_path {
                    self.remember_current_map();
                }
                self.edited_at = None;
                if let Some(retained) = retained {
                    self.status = ui_language::previous_destination(&retained);
                }
                true
            }
            Err(ProjectError::DestinationChanged) => {
                self.problem = Some(
                    tr("The saved project changed on disk. Save a separate copy to keep your edits.")
                        .into(),
                );
                false
            }
            Err(ProjectError::DestinationUnreadable(error)) => {
                self.problem = Some(format!("{} {error}", tr("Could not verify the saved project.")));
                false
            }
            Err(ProjectError::Io(error))
                if as_copy && error.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                self.problem = Some(tr("A file already exists at the Save As destination. Choose a different name or location.").into());
                false
            }
            Err(err) => {
                self.report_project_save_failure(err);
                false
            }
        }
    }

    fn binder_creation_anchor(&self) -> Option<Uuid> {
        self.selected.filter(|&id| !self.project.owns_timeline_document(id))
    }

    fn create_text(&mut self, mode: NewDocument) {
        if self
            .filtered_single_outline(self.active_secondary)
            .is_some()
        {
            return;
        }
        if self.opml_focused_editor == Some(self.active_secondary)
            && let Some(owner) = self.text_corkboard_owner(self.active_secondary)
        {
            self.add_text_to_corkboard(owner, mode);
            return;
        }
        if let Some(id) = self
            .project
            .add_text_from_template(self.binder_creation_anchor(), "Untitled Text", mode)
        {
            self.did_create(id);
        }
    }

    fn did_create(&mut self, id: Uuid) {
        self.open_in_pane(Some(id), false);
        self.dismiss_project_search();
        self.edited();
    }

    fn template_commands(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Templates", |ui| {
            if ui.button("Add Blank Text").clicked() {
                self.create_text(NewDocument::Blank);
                ui.close();
            }
            let mut selection = None;
            for template in self.project.document_templates() {
                if ui
                    .push_id(template.id, |ui| ui.button(&template.title))
                    .inner
                    .clicked()
                {
                    selection = Some(template.id);
                }
            }
            if let Some(id) = selection {
                self.create_text(NewDocument::Template(id));
                ui.close();
            }

            if self.project.shared_template_source().is_some() {
                ui.menu_button("Shared Templates", |ui| {
                    match self.project.shared_document_templates() {
                        Ok(paths) => {
                            for path in paths {
                                let label = path.file_stem().unwrap_or_default().to_string_lossy();
                                if ui.push_id(&path, |ui| ui.button(label)).inner.clicked() {
                                    match self
                                        .project
                                        .add_shared_document_template(&path, self.binder_creation_anchor())
                                    {
                                        Ok(id) => self.did_create(id),
                                        Err(err) => {
                                            self.problem =
                                                Some(format!("Could not add template. {err}"))
                                        }
                                    }
                                    ui.close();
                                }
                            }
                        }
                        Err(err) => {
                            ui.label(format!("Could not read templates. {err}"));
                        }
                    }
                });
            }
            ui.menu_button("Template Settings", |ui| self.template_settings(ui));
        });
    }

    fn template_settings(&mut self, ui: &mut egui::Ui) {
        let active = self.selected.and_then(|id| self.project.get(id));
        if let Some(folder) = active.filter(|item| item.kind == Kind::Folder)
            && ui.button("Use Selected Folder as Template Group").clicked()
        {
            let folder = folder.id;
            if self.project.set_template_group(Some(folder)) {
                self.edited();
            }
            ui.close();
        }
        if self.project.template_group().is_some()
            && ui.button("Clear Template Group").clicked()
            && self.project.set_template_group(None)
        {
            self.edited();
        }

        if let Some(container) = self
            .selected
            .and_then(|id| self.project.get(id))
            .filter(|item| matches!(item.kind, Kind::Draft | Kind::Research | Kind::Folder))
        {
            let id = container.id;
            let prior = self.project.default_template(id);
            let mut default = prior;
            let inherited = self
                .project
                .inherited_template(id)
                .and_then(|template| self.project.get(template));
            let label = prior
                .and_then(|template| self.project.get(template))
                .map(|item| item.title.as_str())
                .or_else(|| inherited.map(|item| item.title.as_str()))
                .unwrap_or("Inherit");
            egui::ComboBox::from_label("Child Template")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut default, None, "Inherit");
                    for template in self.project.document_templates() {
                        ui.push_id(template.id, |ui| {
                            ui.selectable_value(&mut default, Some(template.id), &template.title);
                        });
                    }
                });
            if prior != default && self.project.set_default_template(id, default) {
                self.edited();
            }
        }
        if ui.button("Choose Shared Template Folder…").clicked()
            && let Some(folder) = rfd::FileDialog::new().pick_folder()
        {
            match self.project.set_shared_template_source(Some(folder)) {
                Ok(()) => self.edited(),
                Err(err) => self.problem = Some(format!("Could not set template folder. {err}")),
            }
        }
        if let Some(path) = self.project.shared_template_source() {
            ui.label(path.display().to_string());
            if ui.button("Clear Shared Template Folder").clicked()
                && self.project.set_shared_template_source(None).is_ok()
            {
                self.edited();
            }
        }
    }

    fn import_files(&mut self) {
        let Some(paths) = rfd::FileDialog::new().pick_files() else {
            return;
        };
        self.import_paths(&paths);
    }

    fn import_paths(&mut self, paths: &[PathBuf]) {
        self.import_paths_with_mode(paths, interchange::FinalDraftImport::Single);
    }

    fn import_paths_with_mode(&mut self, paths: &[PathBuf], mode: interchange::FinalDraftImport) {
        let mut candidate = self.project.clone();
        let mut last = None;
        let mut opml_only = true;
        let anchor = self.binder_creation_anchor();
        for path in paths {
            let extension_is = |format| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(format))
            };
            let items = if extension_is("fdx")
                || matches!(mode, interchange::FinalDraftImport::Split { .. })
            {
                opml_only = false;
                interchange::import_final_draft(path, mode, self.preferences.revisions)
            } else if extension_is("opml") {
                opml::import(path, self.preferences.opml_import)
            } else {
                opml_only = false;
                interchange::import_file_into_project(
                    path,
                    &self.preferences.web_import,
                    &self.project,
                )
                .map(|item| vec![item])
            };
            let attempt = items.and_then(|items| {
                for item in items {
                    let selected = last.or(anchor);
                    let destination_is_draft = selected.map_or_else(
                        || candidate.items.iter().any(|item| item.kind == Kind::Draft),
                        |id| candidate.binder_parent_is_in_draft(id),
                    );
                    if destination_is_draft
                        && item.replaceable_media_kind()
                            == Some(scribbler::project::ResearchMediaKind::WebArchive)
                    {
                        return Err(std::io::Error::other(
                            "WebArchives cannot be imported into Draft.",
                        ));
                    }
                    let id = match last {
                        Some(sibling) => candidate.add_after(item, sibling),
                        None => candidate.add_relative(item, anchor),
                    }
                    .ok_or_else(|| std::io::Error::other("The item could not be added."))?;
                    last = Some(id);
                }
                Ok(())
            });
            if let Err(err) = attempt {
                self.problem = Some(format!("Could not import {}. {err}", path.display()));
                return;
            }
        }
        if let Some(id) = last {
            let keep_selection = opml_only
                && self
                    .selected
                    .and_then(|selected| self.project.get(selected))
                    .is_some_and(|item| item.kind != Kind::Text);
            self.project = candidate;
            if !keep_selection {
                self.open_in_pane(Some(id), false);
            }
            self.edited();
        }
    }

    fn pick_research_file() -> Option<PathBuf> {
        rfd::FileDialog::new()
            .add_filter(
                "Research Media",
                &[
                    "pdf",
                    "png",
                    "jpg",
                    "jpeg",
                    "aif",
                    "aiff",
                    "caf",
                    "m4a",
                    "m4v",
                    "mov",
                    "mp3",
                    "mp4",
                    "wav",
                    "webarchive",
                ],
            )
            .pick_file()
    }

    fn link_research_file(&mut self) {
        let Some(path) = Self::pick_research_file() else {
            return;
        };
        self.finish_link_research_file(path);
    }

    fn finish_link_research_file(&mut self, path: PathBuf) {
        let mut item = Item::new(title_from_path(&path), Kind::Text);
        item.included = false;
        item.external_media = Some(path);
        let id = item.id;
        if let Some(parent) = self
            .project
            .items
            .iter()
            .find(|root| root.kind == Kind::Research)
            .map(|root| root.id)
            && self.project.insert(item, parent, None)
        {
            self.open_in_pane(Some(id), false);
            self.edited();
        }
    }

    fn relink_research_file(&mut self, id: Uuid) {
        let Some(path) = Self::pick_research_file() else {
            return;
        };
        self.finish_relink_research_file(id, path);
    }

    fn finish_relink_research_file(&mut self, id: Uuid, path: PathBuf) {
        match self.project.relink_research_media(id, path) {
            Ok(true) => {
                self.media_viewer.reset_item(id);
                self.reference_panels.invalidate_media(id);
                self.copyholders.invalidate_media(id);
                self.edited();
            }
            Ok(false) => {}
            Err(error) => {
                self.problem = Some(format!("{} {error}", tr("Could not relink the research file.")))
            }
        }
    }

    fn managed_research_selection(&self) -> Option<(Uuid, ResearchMediaKind)> {
        let id = self.selected?;
        if self.binder_action_selection(&id).len() != 1 {
            return None;
        }
        Some((id, self.project.get(id)?.replaceable_media_kind()?))
    }

    fn replace_research_file(&mut self, id: Uuid, kind: ResearchMediaKind) {
        let path = rfd::FileDialog::new()
            .add_filter(kind.label(), kind.extensions())
            .pick_file();
        self.finish_research_replacement(id, path.as_deref());
    }

    fn finish_research_replacement(&mut self, id: Uuid, path: Option<&std::path::Path>) {
        let Some(path) = path else { return };
        let affected: Vec<_> = self.project.maps.iter()
            .filter(|map| map.background == id)
            .map(|map| map.title.as_str())
            .collect();
        if !affected.is_empty()
            && rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title(tr("Replace Map Image"))
                .set_description(format!(
                    "{}

{}",
                    tr("Existing pins may no longer line up. Their positions and links will be kept for review."),
                    affected.join(", "),
                ))
                .set_buttons(rfd::MessageButtons::YesNo)
                .show() != rfd::MessageDialogResult::Yes
        {
            return;
        }
        match self.project.replace_research_media(id, path) {
            Ok(true) => {
                self.invalidate_map_image(id);
                self.media_viewer.invalidate_item(id);
                self.reference_panels.invalidate_media(id);
                self.copyholders.invalidate_media(id);
                self.edited();
            }
            Ok(false) => {}
            Err(error) => {
                self.problem = Some(format!("{} {error}", tr("Could not replace the research file.")))
            }
        }
    }

    fn export_attachment(&mut self, attachment: &Attachment) {
        // Imported project data may contain names supplied by third parties.
        let suggested = std::path::Path::new(&attachment.name)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Attachment");
        let Some(path) = rfd::FileDialog::new().set_file_name(suggested).save_file() else {
            return;
        };
        if let Err(err) = interchange::export_attachment(attachment, &path) {
            self.problem = Some(format!("{} {err}", tr("Could not export the attachment.")));
        }
    }

    fn open_compile(&mut self) {
        self.compile_open_after_export = false;
        self.pandoc_word_available = CompileSettings::pandoc_word_available();
        self.multimarkdown_html_available = CompileSettings::multimarkdown_html_available();
        #[cfg(target_os = "macos")]
        {
            self.compile_viewers = None;
        }
        self.compile_format_editor = Default::default();
        self.kindle_availability = None;
        self.restore_compile_settings();
        if self.compile_settings.format == CompileFormat::Rtfd {
            self.compile_open_after_export = self.preferences.compile_open_rtfd;
        }
        self.compile_selection = Some(self.default_compile_selection());
    }

    fn restore_compile_settings(&mut self) {
        self.compile_settings = self.project.compile_settings.clone().unwrap_or_default();
        if let Some(path) = self.shared_compile_formats_path()
            && let Err(error) = self.compile_settings.read_shared_formats(&path)
        {
            self.problem = Some(format!("Could not read My Formats. {error}"));
        }
        self.compile_settings.normalize_custom_selection();
        self.compile_settings.normalize_kindle_destination();
        self.compile_settings.normalize_epub2_destination();
    }

    fn shared_compile_formats_path(&self) -> Option<PathBuf> {
        Some(
            self.preferences_path
                .as_ref()?
                .with_file_name("compile-formats.json"),
        )
    }

    fn save_compile_format_catalog(&mut self) {
        let mut saved = self.project.compile_settings.clone().unwrap_or_default();
        saved.commit_format_catalog(&mut self.compile_settings);
        if self.project.compile_settings.as_ref() != Some(&saved) {
            self.project.compile_settings = Some(saved);
            self.edited();
        }
    }

    fn default_compile_selection(&self) -> Vec<Uuid> {
        self.draft_items()
            .into_iter()
            .filter(|item| self.compile_settings.inclusion.accepts(item.included))
            .map(|item| item.id)
            .collect()
    }

    fn draft_items(&self) -> Vec<&Item> {
        self.draft_items_in(self.compile_settings.scope)
    }

    fn draft_items_in(&self, scope: Option<Uuid>) -> Vec<&Item> {
        let Some(root) = self.draft_scope_for(scope) else {
            return Vec::new();
        };
        let settings = &self.compile_settings;
        let include_scope = settings.include_scope_heading && root.kind == Kind::Folder;
        include_scope
            .then_some(root)
            .into_iter()
            .chain(Self::compile_descendants(root))
            .filter(|item| Some(item.id) != settings.front && Some(item.id) != settings.back)
            .collect()
    }

    #[cfg(test)]
    fn draft_scope(&self) -> Option<&Item> {
        self.draft_scope_for(self.compile_settings.scope)
    }

    fn draft_scope_for(&self, scope: Option<Uuid>) -> Option<&Item> {
        let draft = self
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)?;
        Some(
            scope
                .and_then(|id| {
                    walk(&draft.children)
                        .into_iter()
                        .find(|item| item.id == id && item.kind == Kind::Folder)
                })
                .unwrap_or(draft),
        )
    }

    fn text_descendants(root: &Item) -> Vec<&Item> {
        walk(&root.children)
            .into_iter()
            .filter(|item| {
                item.kind == Kind::Text && item.is_compile_document()
            })
            .collect()
    }

    fn compile_descendants(root: &Item) -> impl Iterator<Item = &Item> {
        walk(&root.children)
            .into_iter()
            .filter(|item| item.is_compile_document())
    }

    fn matter_items(&self, folder: Option<Uuid>) -> Vec<&Item> {
        let Some(id) = folder else { return Vec::new() };
        self.project
            .items
            .iter()
            .filter(|root| root.kind != Kind::Trash)
            .flat_map(|root| walk(&root.children))
            .find(|item| item.id == id && item.kind == Kind::Folder)
            .into_iter()
            .flat_map(Self::compile_descendants)
            .filter(|item| item.included)
            .collect()
    }

    fn compile_options(&mut self, ui: &mut egui::Ui) {
        let mut folders = Vec::new();
        for root in self
            .project
            .items
            .iter()
            .filter(|root| root.kind != Kind::Trash)
        {
            collect_compile_folders(root, &root.title, root.kind == Kind::Draft, &mut folders);
        }
        let title_fallback = self.compile_title_fallback();
        let abbreviated_fallback = self.compile_settings.full_title(&title_fallback).to_owned();
        let settings = &mut self.compile_settings;
        if settings.supports_overview_font() {
            compile_format_view::font_family_picker(
                ui,
                &mut settings.overview_font_family,
                "Determined by Section Layout",
            );
        }
        if matches!(settings.format, CompileFormat::Print | CompileFormat::Pdf) {
            compile_format_view::compile_page_options(ui, settings);
        }
        compile_folder(
            ui,
            "Scope",
            "Whole Draft",
            &mut settings.scope,
            folders.iter().filter(|folder| folder.in_draft),
        );
        localized_labeled_combo(
            ui,
            "Compile inclusion",
            tr(settings.inclusion.label()),
            |ui| {
                use scribbler::compile::CompileInclusion::*;
                for mode in [Included, Excluded, All] {
                    ui.selectable_value(&mut settings.inclusion, mode, tr(mode.label()));
                }
            },
        );
        if settings.scope.is_some() {
            ui.checkbox(
                &mut settings.include_scope_heading,
                tr("Include containing folder"),
            );
        }
        compile_collapsing(ui, "Front and Back Matter", |ui| {
            compile_folder(
                ui,
                "Front matter",
                "None",
                &mut settings.front,
                folders.iter(),
            );
            compile_folder(
                ui,
                "Back matter",
                "None",
                &mut settings.back,
                folders.iter(),
            );
        });
        compile_collapsing(ui, "Output Metadata", |ui| {
            compile_text_field(ui, "Title", &title_fallback, &mut settings.book_title);
            compile_text_field(
                ui,
                "Abbreviated title",
                &abbreviated_fallback,
                &mut settings.abbreviated_title,
            );
            compile_text_field(
                ui,
                "Authors",
                "Separate names with semicolons",
                &mut settings.book_author,
            );
            compile_text_field(ui, "Forename", "", &mut settings.book_forename);
            compile_text_field(ui, "Surname", "", &mut settings.book_surname);
            if settings.format == CompileFormat::WebPage {
                let metadata = &mut settings.web_page;
                compile_text_field(
                    ui,
                    "Keywords",
                    "Separate keywords with commas",
                    &mut metadata.keywords,
                );
                compile_text_field(
                    ui,
                    "Subjects",
                    "Separate subjects with commas",
                    &mut metadata.subjects,
                );
                ui.label("Description");
                ui.text_edit_multiline(&mut metadata.description);
            }
            if settings.format == CompileFormat::Rtfd {
                let metadata = &mut settings.rtfd_metadata;
                compile_text_field(
                    ui,
                    "Keywords",
                    "Separate keywords with commas",
                    &mut metadata.keywords,
                );
                compile_text_field(
                    ui,
                    "Subjects",
                    "Separate subjects with commas",
                    &mut metadata.subjects,
                );
            }
            if settings.format == CompileFormat::Odt {
                let metadata = &mut settings.odt_metadata;
                compile_text_field(
                    ui,
                    "Keywords",
                    "Separate keywords with commas",
                    &mut metadata.keywords,
                );
                compile_text_field(
                    ui,
                    "Subjects",
                    "Separate subjects with commas",
                    &mut metadata.subjects,
                );
                ui.label("Description");
                ui.text_edit_multiline(&mut metadata.description);
            }
            if settings.format.is_ebook() {
                compile_text_field(ui, "Language", "en", &mut settings.book_language);
                let metadata = &mut settings.ebook_metadata;
                compile_text_field(
                    ui,
                    "Contributors",
                    "Separate names with semicolons",
                    &mut metadata.contributors,
                );
                compile_text_field(
                    ui,
                    "Subjects",
                    "Separate subjects with commas",
                    &mut metadata.subjects,
                );
                compile_text_field(ui, "Publication date", "YYYY-MM-DD", &mut metadata.date);
                compile_text_field(ui, "Book identifier", "Automatic", &mut metadata.identifier);
                if settings.format == CompileFormat::Epub2 {
                    compile_text_field(ui, "Publisher", "", &mut metadata.publisher);
                    compile_text_field(ui, "Rights", "", &mut metadata.rights);
                }
                ui.label("Description");
                ui.text_edit_multiline(&mut metadata.description);
            }
        });
        if settings.format.is_ebook() {
            let kind = if settings.format.is_kindle() {
                "Kindle"
            } else {
                "EPUB"
            };
            ui.collapsing(format!("{kind} Cover"), |ui| {
                let selected = match settings.ebook_cover {
                    EbookCoverSource::FrontMatter => "First image in front matter",
                    EbookCoverSource::None => "No cover image",
                    EbookCoverSource::Item(id) => self
                        .project
                        .get(id)
                        .map_or("Unavailable image", |item| item.title.as_str()),
                };
                egui::ComboBox::from_label("Cover image")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut settings.ebook_cover,
                            EbookCoverSource::FrontMatter,
                            "First image in front matter",
                        );
                        ui.selectable_value(
                            &mut settings.ebook_cover,
                            EbookCoverSource::None,
                            "No cover image",
                        );
                        for root in self
                            .project
                            .items
                            .iter()
                            .filter(|item| item.kind != Kind::Trash)
                        {
                            for item in walk(&root.children) {
                                if let Some(image) = ebook_cover_image(item) {
                                    ui.selectable_value(
                                        &mut settings.ebook_cover,
                                        EbookCoverSource::Item(item.id),
                                        &item.title,
                                    )
                                    .on_hover_text(&image.name);
                                }
                            }
                        }
                    });
                ui.add_enabled_ui(settings.ebook_cover != EbookCoverSource::None, |ui| {
                    ui.checkbox(&mut settings.ebook_cover_page, "Add cover page");
                    if settings.ebook_cover_page {
                        compile_text_field(
                            ui,
                            "Cover page title",
                            "Cover",
                            &mut settings.ebook_cover_title,
                        );
                    }
                });
            });
            ui.collapsing(format!("{kind} Contents"), |ui| {
                let options = &mut settings.ebook_contents;
                ui.checkbox(&mut options.visible, "Include contents in reading order");
                compile_text_field(ui, "Contents title", "Contents", &mut options.title);
                ui.add_enabled_ui(options.visible, |ui| {
                    ui.checkbox(&mut options.centered, "Center entries");
                    ui.checkbox(&mut options.bold_entries, "Bold top-level entries");
                });
                ui.checkbox(&mut options.flat, "Use flat contents");
                if settings.format != CompileFormat::Epub2 {
                    ui.checkbox(&mut options.omit_landmarks, "Omit landmarks");
                }
            });
            ui.collapsing(format!("{kind} Separators"), |ui| {
                let layouts = section_layout_choices(settings, None);
                let separators = &mut settings.ebook_separators;
                let mut default = Some(separators.default.clone());
                ebook_separator_field(ui, "Default", &mut default, None);
                separators.default = default.unwrap_or_default();
                for layout in layouts.into_iter().flatten() {
                    ui.collapsing(section_layout_name(Some(layout)), |ui| {
                        let rules = separators.layouts.entry(layout).or_default();
                        ebook_separator_field(ui, "Before", &mut rules.before, Some("Default"));
                        ebook_separator_field(ui, "Between", &mut rules.between, Some("Default"));
                        ebook_separator_field(ui, "After", &mut rules.after, Some("No override"));
                    });
                }
                separators
                    .layouts
                    .retain(|_, rules| *rules != Default::default());
            });
            if settings.format == CompileFormat::Epub2 {
                ui.collapsing("EPUB 2 Options", |ui| {
                    let options = &mut settings.epub2;
                    ui.checkbox(
                        &mut options.adobe_page_template,
                        "Include Adobe Digital Editions page template",
                    );
                    if ui
                        .checkbox(
                            &mut options.screenplay_style,
                            "Include screenplay stylesheet",
                        )
                        .changed()
                        && options.screenplay_style
                        && options.screenplay_css.is_empty()
                    {
                        options.screenplay_css =
                            scribbler::ebook::Epub2Options::default_screenplay_css().to_owned();
                    }
                    if options.screenplay_style {
                        ui.add(
                            egui::TextEdit::multiline(&mut options.screenplay_css).code_editor(),
                        );
                    }
                    ui.checkbox(&mut options.retain_source, "Keep EPUB 2 source");
                });
            } else {
                ui.collapsing(format!("{kind} Text Layout"), |ui| {
                    ui.checkbox(&mut settings.ebook_mathml, "Use MathML for equations");
                });
            }
            ui.collapsing(format!("{kind} Links"), |ui| {
                ui.add_enabled_ui(!settings.remove_hyperlinks, |ui| {
                    ui.checkbox(&mut settings.convert_ebook_links, "Convert document links");
                });
                ui.checkbox(
                    &mut settings.remove_hyperlinks,
                    "Remove authored hyperlinks",
                );
            });
        }
        if !self.project.metadata.sections.is_empty() {
            ui.collapsing(tr("Section Layouts"), |ui| {
                for section in &self.project.metadata.sections {
                    let mut layout = settings.section_type_layout(section.id);
                    let before = layout;
                    ui.horizontal(|ui| {
                        ui.label(&section.name);
                        egui::ComboBox::from_id_salt(("classification layout", section.id))
                            .selected_text(compile_section_layout_name(settings, layout))
                            .show_ui(ui, |ui| {
                                for option in section_type_layout_choices(settings, before) {
                                    ui.selectable_value(
                                        &mut layout,
                                        option,
                                        compile_section_layout_name(settings, option),
                                    );
                                }
                            });
                    });
                    if layout != before {
                        settings.set_section_type_layout(section.id, layout);
                    }
                }
            });
        }
        compile_replacement_rows(
            ui,
            "Project Replacements",
            &mut settings.project_replacements,
        );
        compile_replacement_rows(ui, "Format Replacements", &mut settings.replacements);
    }

    fn save_compile_settings(&mut self) {
        let last_paper = if self.compile_settings.format.has_paper_dimensions() {
            Some(self.compile_settings.resolved_page_layout(&self.project))
        } else if let Some(previous) = &self.project.compile_settings
            && previous.format.has_paper_dimensions()
        {
            Some(previous.resolved_page_layout(&self.project))
        } else {
            self.project.last_compile_page_layout.clone()
        };
        let paper_changed = last_paper != self.project.last_compile_page_layout;
        self.project.last_compile_page_layout = last_paper;
        let settings = self.compile_settings.settings_for_project();
        let saved = (settings != CompileSettings::default()).then_some(settings);
        if self.project.compile_settings != saved || paper_changed {
            self.project.compile_settings = saved;
            self.edited();
        }
    }

    fn kindle_setup(&mut self, ui: &mut egui::Ui) -> bool {
        use scribbler::compile::KindleConverter;
        if self.kindle_availability.is_none() {
            self.kindle_availability = Some(KindleConverter::discover(
                self.preferences.kindle_converter.as_deref(),
            ));
        }
        let availability = self
            .kindle_availability
            .as_ref()
            .expect("checked KindleGen");
        match availability {
            Ok(converter) => ui.label(converter.version()),
            Err(error) => ui.label(error.to_string()),
        };
        #[cfg(target_os = "macos")]
        if let Err(error) = availability
            && let Some(path) = KindleConverter::quarantined_path(error)
            && ui.button("Locate KindleGen in Finder").clicked()
            && let Err(error) = reveal_project_in_finder(path)
        {
            self.problem = Some(error.to_string());
        }
        ui.horizontal_wrapped(|ui| {
            ui.hyperlink_to(
                "Find Kindle Previewer",
                "https://www.amazon.com/Kindle-Previewer/b?node=21381691011",
            );
            if ui.button("Check").clicked() {
                self.kindle_availability = Some(KindleConverter::discover(
                    self.preferences.kindle_converter.as_deref(),
                ));
            }
            if ui.button("Choose KindleGen…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Choose KindleGen")
                    .pick_file()
            {
                match KindleConverter::check(&path) {
                    Ok(_) => {
                        self.preferences.kindle_converter = Some(path);
                        self.persist_preferences();
                        self.kindle_availability = Some(KindleConverter::discover(
                            self.preferences.kindle_converter.as_deref(),
                        ));
                    }
                    Err(error) => {
                        if self.kindle_availability.as_ref().is_some_and(Result::is_ok) {
                            self.problem = Some(error.to_string());
                        } else {
                            self.kindle_availability = Some(Err(error));
                        }
                    }
                }
            }
            if self.preferences.kindle_converter.is_some()
                && ui.button("Reset manual location…").clicked()
                && rfd::MessageDialog::new()
                    .set_title("Reset KindleGen location?")
                    .set_description("Clear the manually selected executable?")
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    == rfd::MessageDialogResult::Yes
            {
                self.preferences.kindle_converter = None;
                self.persist_preferences();
                self.kindle_availability = Some(KindleConverter::discover(None));
            }
        });
        let options = &mut self.compile_settings.kindle;
        ui.checkbox(&mut options.keep_log, "Keep KindleGen log");
        ui.checkbox(&mut options.keep_source, "Keep Kindle conversion source");
        self.kindle_availability.as_ref().is_some_and(Result::is_ok)
    }

    fn prepare_compile_export(&mut self, ids: &[Uuid]) -> bool {
        if (matches!(
            self.compile_settings.format,
            CompileFormat::PandocWord | CompileFormat::PandocDocBook
        ) && !self.pandoc_word_available)
            || ((self.compile_settings.format == CompileFormat::MultiMarkdownWebPage
                || self.compile_settings.format.is_multimarkdown_opendocument()
                || self.compile_settings.format.is_multimarkdown_latex())
                && !self.multimarkdown_html_available)
            || (self.compile_settings.format == CompileFormat::MultiMarkdownPdf
                && !self.compile_settings.multimarkdown_pdf_engine_available())
            || self.selected_compile_items(ids).next().is_none()
        {
            return false;
        }
        self.save_compile_settings();
        true
    }

    fn export(&mut self, ids: &[Uuid]) {
        if !self.prepare_compile_export(ids) {
            return;
        }
        let format = self.compile_settings.format;
        if let Err(error) = self.pdf_proof_path() {
            self.problem = Some(error.to_string());
            return;
        }
        if format == CompileFormat::Print {
            let result = self.with_compile_sections(ids, |sections, renderer| {
                let text: Vec<_> = sections.iter().map(|section| section.as_ref()).collect();
                scribbler::print::show_compiled_print_panel_with_body(
                    &text,
                    scribbler::print::PdfBody {
                        footnotes: renderer.page_footnotes(),
                        formats: renderer.page_formats(),
                        paragraphs: renderer.page_paragraphs(),
                        script_numbers: renderer.page_script_numbers(),
                        ..Default::default()
                    },
                    &self.compile_settings.resolved_page_layout(&self.project),
                    &|tag| renderer.running_value(tag),
                )
            });
            match result {
                Ok(true) => self.compile_selection = None,
                Ok(false) => {}
                Err(err) => self.problem = Some(format!("{} {err}", tr("Could not print."))),
            }
            return;
        }
        let ext = format.extension();
        let mut dialog =
            rfd::FileDialog::new().set_file_name(format!("{}.{ext}", self.project.title));
        if format != CompileFormat::Rtfd {
            dialog = dialog.add_filter(tr(format.name()), &[ext]);
        }
        let path = dialog.save_file();
        self.finish_compile_export(ids, path, confirm_file_replacement, open_compiled_file);
    }

    fn finish_compile_export(
        &mut self,
        ids: &[Uuid],
        path: Option<PathBuf>,
        confirm_replacement: impl FnOnce(&std::path::Path) -> bool,
        open_file: impl FnOnce(&std::path::Path, Option<&std::path::Path>) -> std::io::Result<()>,
    ) {
        let Some(path) = path else {
            return;
        };
        if self.selected_compile_items(ids).next().is_none() {
            return;
        }
        let format = self.compile_settings.format;
        let destination = if matches!(
            format,
            CompileFormat::PandocDocBook
                | CompileFormat::PandocEpub
                | CompileFormat::Fountain
                | CompileFormat::Epub2
        ) || format.is_kindle()
        {
            path.with_extension(format.extension())
        } else {
            with_extension(path.clone(), format.extension())
        };
        let retained_folder = match format {
            CompileFormat::PandocDocBook => self
                .compile_settings
                .pandoc_docbook
                .folder_destination(&destination),
            CompileFormat::PandocEpub => self
                .compile_settings
                .pandoc_epub
                .folder_destination(&destination),
            _ => None,
        };
        let replacement = retained_folder.as_deref().or_else(|| {
            (destination != path || format == CompileFormat::Epub2).then_some(destination.as_path())
        });
        let mut replace_retained_folder = false;
        if let Some(replacement) = replacement {
            match std::fs::symlink_metadata(replacement) {
                Ok(_) if !confirm_replacement(replacement) => return,
                Ok(_) if retained_folder.is_some() => replace_retained_folder = true,
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    self.problem = Some(format!("{} {err}", tr("Could not export the document.")));
                    return;
                }
            }
        }
        let publish_with_folder_choice =
            |folder: Option<PathBuf>, publish: &dyn Fn(Option<bool>) -> std::io::Result<_>| {
                let preserve = if let Some(folder) = folder
                    && std::fs::symlink_metadata(&folder).is_ok_and(|metadata| metadata.is_dir())
                {
                    let Some(preserve) = confirm_compile_folder_reuse(&folder) else {
                        return Ok(None);
                    };
                    Some(preserve)
                } else {
                    None
                };
                publish(preserve).map(Some)
            };
        let result = if format.is_multimarkdown_latex() {
            self.prepare_multimarkdown_latex(ids)
                .and_then(|job| job.publish(&destination, confirm_compile_folder_reuse))
                .map(|published| {
                    published.map(|published| {
                        self.compile_pdf_log = published.pdf_log;
                        (published.path, published.warnings)
                    })
                })
        } else if format == CompileFormat::PandocDocBook {
            self.prepare_pandoc_docbook(ids)
                .and_then(|job| job.publish(&destination, replace_retained_folder))
                .map(Some)
        } else if format == CompileFormat::PandocEpub {
            self.prepare_pandoc_epub(ids)
                .and_then(|job| job.publish(&destination, replace_retained_folder))
                .map(Some)
        } else if format == CompileFormat::WebPage {
            self.prepare_web_page(ids).and_then(|page| {
                publish_with_folder_choice(page.folder_destination(&destination), &|preserve| {
                    page.publish(&destination, preserve)
                        .map(|path| (path, None))
                })
            })
        } else if format == CompileFormat::MultiMarkdownWebPage {
            self.prepare_multimarkdown_web_page(ids).and_then(|page| {
                publish_with_folder_choice(page.folder_destination(&destination), &|preserve| {
                    page.publish(&destination, preserve)
                })
            })
        } else if format == CompileFormat::Odt {
            self.export_compile_odt(ids, &destination, confirm_odt_fallback)
                .map(|published| published.then_some((destination, None)))
        } else if format.is_multimarkdown_opendocument() {
            self.prepare_multimarkdown_opendocument(ids)
                .and_then(|document| {
                    publish_with_folder_choice(
                        document.folder_destination(&destination),
                        &|preserve| document.publish(&destination, preserve),
                    )
                })
        } else {
            self.compile_to(ids, &destination)
                .map(|warnings| Some((destination, warnings)))
        };
        let destination = match result {
            Ok(Some((path, warnings))) => {
                self.compile_warnings = warnings;
                path
            }
            Ok(None) => return,
            Err(err) => {
                self.problem = Some(format!("{} {err}", tr("Could not export the document.")));
                return;
            }
        };
        self.compile_selection = None;
        if self.compile_open_after_export
            && let Err(err) = open_file(
                &destination,
                self.preferences
                    .compile_viewers
                    .get(&self.compile_settings.format)
                    .map(PathBuf::as_path),
            )
        {
            self.problem = Some(format!("{} {err}", tr("Export saved, but could not open it.")));
        }
    }

    #[cfg(target_os = "macos")]
    fn compile_viewer_options(&mut self, ui: &mut egui::Ui, format: CompileFormat) {
        if ui
            .checkbox(&mut self.compile_open_after_export, tr("Open after export"))
            .changed()
            && format == CompileFormat::Rtfd
        {
            self.preferences.compile_open_rtfd = self.compile_open_after_export;
            self.persist_preferences();
        }
        if !self.compile_open_after_export {
            return;
        }
        if self
            .compile_viewers
            .as_ref()
            .is_none_or(|(cached, _)| *cached != format)
        {
            self.compile_viewers = Some((
                format,
                compile_viewer::registered_viewers(format.extension()),
            ));
        }
        let (_, viewers) = self
            .compile_viewers
            .as_ref()
            .expect("viewers for selected format");
        let previous = self.preferences.compile_viewers.get(&format);
        let selected_text = match previous {
            Some(path) if viewers.contains(path) => viewer_name(path).into_owned(),
            Some(path) => format!("{} (Unavailable)", viewer_name(path)),
            None => "System default".to_owned(),
        };
        let mut selected = previous;
        egui::ComboBox::from_label("Viewer")
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut selected, None, "System default");
                for viewer in viewers {
                    ui.selectable_value(&mut selected, Some(viewer), viewer_name(viewer))
                        .on_hover_text(viewer.display().to_string());
                }
            });
        if selected != previous {
            match selected {
                Some(path) => self
                    .preferences
                    .compile_viewers
                    .insert(format, path.clone()),
                None => self.preferences.compile_viewers.remove(&format),
            };
            self.persist_preferences();
        }
    }

    fn selected_compile_items(&self, ids: &[Uuid]) -> impl Iterator<Item = CompileSection<'_>> {
        let front = self.matter_items(self.compile_settings.front);
        let back = self.matter_items(self.compile_settings.back);
        let body = self
            .draft_items()
            .into_iter()
            .filter(|item| {
                ids.contains(&item.id)
                    && !front.iter().chain(&back).any(|matter| matter.id == item.id)
            })
            .collect::<Vec<_>>();
        let back = back
            .into_iter()
            .filter(|item| !front.iter().any(|front| front.id == item.id))
            .collect::<Vec<_>>();
        let sections = |items: Vec<_>, role| {
            items
                .into_iter()
                .map(move |item| CompileSection { item, role })
        };
        sections(front, CompileSectionRole::FrontMatter)
            .chain(sections(body, CompileSectionRole::MainText))
            .chain(sections(back, CompileSectionRole::BackMatter))
    }

    fn compile_title_fallback(&self) -> String {
        self.path
            .as_deref()
            .map(title_from_path)
            .unwrap_or_else(|| self.project.title.clone())
    }

    #[cfg(test)]
    fn compile_sections(&self, ids: &[Uuid]) -> Vec<std::borrow::Cow<'_, str>> {
        self.with_compile_sections(ids, |sections, _| sections)
    }

    fn pdf_proof_path(&self) -> std::io::Result<Option<PathBuf>> {
        if self.compile_settings.format != CompileFormat::Pdf
            || !self.compile_settings.pdf_section_links
        {
            return Ok(None);
        }
        self.path
            .as_ref()
            .and_then(|path| path.canonicalize().ok())
            .filter(|path| is_native_project(path) && path.is_file())
            .filter(|path| {
                Project::read_with_format(path)
                    .is_ok_and(|(project, upgrade)| !upgrade && project.id == self.project.id)
            })
            .map(Some)
            .ok_or_else(|| {
                std::io::Error::other("Save this project before compiling PDF section links.")
            })
    }

    fn with_compile_sections<'a, R>(
        &'a self,
        ids: &[Uuid],
        render: impl FnOnce(
            Vec<std::borrow::Cow<'a, str>>,
            &scribbler::compile::CompileRenderer<'_>,
        ) -> R,
    ) -> R {
        self.with_compile_sections_and_proof(ids, None, render)
    }

    fn with_compile_sections_and_proof<'a, R>(
        &'a self,
        ids: &[Uuid],
        pdf_proof_path: Option<PathBuf>,
        render: impl FnOnce(
            Vec<std::borrow::Cow<'a, str>>,
            &scribbler::compile::CompileRenderer<'_>,
        ) -> R,
    ) -> R {
        let title_fallback = self.compile_title_fallback();
        let settings = self
            .compile_settings
            .clone()
            .with_project_path(self.path.as_deref());
        let mut renderer = settings.renderer_with_author_defaults(
            &self.project,
            &title_fallback,
            Some(&self.preferences.author),
        );
        if let Some(path) = pdf_proof_path {
            renderer.enable_pdf_proof_links(path);
        }
        let items = self.selected_compile_items(ids).collect::<Vec<_>>();
        let sections = renderer.render_sections(&items);
        render(sections, &renderer)
    }

    fn prepare_pandoc_docbook(
        &self,
        ids: &[Uuid],
    ) -> std::io::Result<scribbler::compile::PandocDocBook> {
        self.compile_settings
            .clone()
            .with_project_path(self.path.as_deref())
            .prepare_pandoc_docbook(
                &self.project,
                self.selected_compile_items(ids),
                &self.compile_title_fallback(),
                Some(&self.preferences.author),
            )
    }

    fn prepare_pandoc_epub(&self, ids: &[Uuid]) -> std::io::Result<scribbler::compile::PandocEpub> {
        self.compile_settings
            .clone()
            .with_project_path(self.path.as_deref())
            .prepare_pandoc_epub(
                &self.project,
                self.selected_compile_items(ids),
                &self.compile_title_fallback(),
                Some(&self.preferences.author),
            )
    }

    fn prepare_web_page(&self, ids: &[Uuid]) -> std::io::Result<scribbler::compile::WebPage> {
        self.compile_settings
            .clone()
            .with_project_path(self.path.as_deref())
            .prepare_web_page(
                &self.project,
                self.selected_compile_items(ids),
                &self.compile_title_fallback(),
                Some(&self.preferences.author),
            )
    }

    fn prepare_multimarkdown_web_page(
        &self,
        ids: &[Uuid],
    ) -> std::io::Result<scribbler::compile::MultiMarkdownWebPage> {
        self.compile_settings
            .clone()
            .with_project_path(self.path.as_deref())
            .prepare_multimarkdown_web_page(
                &self.project,
                self.selected_compile_items(ids),
                &self.compile_title_fallback(),
                Some(&self.preferences.author),
            )
    }

    fn prepare_multimarkdown_opendocument(
        &self,
        ids: &[Uuid],
    ) -> std::io::Result<scribbler::compile::MultiMarkdownOpenDocument> {
        self.compile_settings
            .clone()
            .with_project_path(self.path.as_deref())
            .prepare_multimarkdown_opendocument(
                &self.project,
                self.selected_compile_items(ids),
                &self.compile_title_fallback(),
                Some(&self.preferences.author),
            )
    }

    fn prepare_multimarkdown_latex(
        &self,
        ids: &[Uuid],
    ) -> std::io::Result<scribbler::compile::MultiMarkdownLatex> {
        self.compile_settings
            .clone()
            .with_project_path(self.path.as_deref())
            .prepare_multimarkdown_latex(
                &self.project,
                self.selected_compile_items(ids),
                &self.compile_title_fallback(),
                Some(&self.preferences.author),
            )
    }

    fn export_compile_odt(
        &self,
        ids: &[Uuid],
        destination: &std::path::Path,
        allow_fallback: impl FnMut(scribbler::compile::OdtFallback) -> bool,
    ) -> std::io::Result<bool> {
        self.compile_settings
            .clone()
            .with_project_path(self.path.as_deref())
            .export_odt_with_author_defaults(
                &self.project,
                self.selected_compile_items(ids),
                &self.compile_title_fallback(),
                Some(&self.preferences.author),
                destination,
                allow_fallback,
            )
    }

    fn compile_to(&self, ids: &[Uuid], path: &std::path::Path) -> std::io::Result<Option<String>> {
        let settings = self
            .compile_settings
            .clone()
            .with_project_path(self.path.as_deref());
        match settings.format {
            CompileFormat::MultiMarkdownLatex | CompileFormat::MultiMarkdownPdf => {
                return self
                    .prepare_multimarkdown_latex(ids)?
                    .publish(path, |_| None)?
                    .map(|result| result.warnings)
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::AlreadyExists,
                            "Confirm reuse of the existing LaTeX export folder.",
                        )
                    });
            }
            CompileFormat::MultiMarkdownOdt | CompileFormat::MultiMarkdownFodt => {
                return self
                    .prepare_multimarkdown_opendocument(ids)?
                    .publish(path, None)
                    .map(|(_, warnings)| warnings);
            }
            CompileFormat::WebPage => {
                return self.prepare_web_page(ids)?.publish(path, None).map(|_| None);
            }
            CompileFormat::MultiMarkdownWebPage => {
                return self
                    .prepare_multimarkdown_web_page(ids)?
                    .publish(path, None)
                    .map(|(_, warnings)| warnings);
            }
            CompileFormat::PandocDocBook => {
                return self
                    .prepare_pandoc_docbook(ids)?
                    .publish(path, false)
                    .map(|(_, warnings)| warnings);
            }
            CompileFormat::PandocEpub => {
                return self
                    .prepare_pandoc_epub(ids)?
                    .publish(&path.with_extension("epub"), false)
                    .map(|(_, warnings)| warnings);
            }
            CompileFormat::PandocWord => {
                return settings.export_pandoc_word_with_author_defaults(
                    &self.project,
                    self.selected_compile_items(ids),
                    &self.compile_title_fallback(),
                    Some(&self.preferences.author),
                    path,
                );
            }
            CompileFormat::Print => {
                Err(std::io::Error::other("Print uses the system print panel."))
            }
            CompileFormat::Pdf => self.with_compile_sections_and_proof(
                ids,
                self.pdf_proof_path()?,
                |sections, renderer| {
                    let sections: Vec<_> =
                        sections.iter().map(|section| section.as_ref()).collect();
                    scribbler::print::write_compiled_pdf_with_body(
                        &sections,
                        scribbler::print::PdfBody {
                            footnotes: renderer.page_footnotes(),
                            formats: renderer.page_formats(),
                            proof_links: renderer.pdf_proof_links(),
                            paragraphs: renderer.page_paragraphs(),
                            script_numbers: renderer.page_script_numbers(),
                            ..Default::default()
                        },
                        &self.compile_settings.resolved_page_layout(&self.project),
                        &|tag| renderer.running_value(tag),
                        path,
                    )
                },
            ),
            CompileFormat::PlainText => settings
                .renderer_with_author_defaults(
                    &self.project,
                    &self.compile_title_fallback(),
                    Some(&self.preferences.author),
                )
                .export_plain_text(&self.selected_compile_items(ids).collect::<Vec<_>>(), path),
            CompileFormat::Odt => {
                return self.export_compile_odt(ids, path, |_| false).and_then(|published| {
                    if published {
                        Ok(None)
                    } else {
                        Err(std::io::Error::other("OpenDocument conversion needs confirmation to use the alternate route."))
                    }
                });
            }
            CompileFormat::Rtf | CompileFormat::Rtfd | CompileFormat::Docx => settings
                .export_word_processing_with_author_defaults(
                    &self.project,
                    self.selected_compile_items(ids),
                    &self.compile_title_fallback(),
                    Some(&self.preferences.author),
                    path,
                ),
            CompileFormat::Markdown => self.with_compile_sections(ids, |sections, _| {
                let sections: Vec<_> = sections.iter().map(|section| section.as_ref()).collect();
                writing::write_markdown(&sections, path)
            }),
            CompileFormat::Fountain => settings
                .renderer_with_author_defaults(
                    &self.project,
                    &self.compile_title_fallback(),
                    Some(&self.preferences.author),
                )
                .export_fountain(&self.selected_compile_items(ids).collect::<Vec<_>>(), path),
            CompileFormat::FinalDraft => settings
                .renderer_with_author_defaults(
                    &self.project,
                    &self.compile_title_fallback(),
                    Some(&self.preferences.author),
                )
                .export_final_draft(
                    &self.selected_compile_items(ids).collect::<Vec<_>>(),
                    self.preferences.revisions,
                    path,
                ),
            CompileFormat::Kindle | CompileFormat::LegacyMobi => {
                let converter = scribbler::compile::KindleConverter::discover(
                    self.preferences.kindle_converter.as_deref(),
                )?;
                settings.export_kindle(
                    &self.project,
                    self.selected_compile_items(ids),
                    &self.compile_title_fallback(),
                    Some(&self.preferences.author),
                    &converter,
                    path,
                )
            }
            CompileFormat::Ebook | CompileFormat::Epub2 => settings.export_ebook_with_author_defaults(
                &self.project,
                self.selected_compile_items(ids),
                &self.compile_title_fallback(),
                Some(&self.preferences.author),
                path,
            ),
        }
        .map(|()| None)
    }

    fn current_layout(&self) -> WorkspaceLayout {
        WorkspaceLayout {
            inspector: self.inspector,
            split: self.secondary.is_some(),
            stacked: self.stacked,
            primary_cards: self.cards,
            secondary_cards: self.secondary_cards,
            continuous: self.continuous,
            editor_locks: self.editor_lock.panes,
            editor_line_numbers: self.project.editor_line_numbers,
        }
    }

    fn restore_layout(&mut self, layout: WorkspaceLayout) {
        self.inspector = layout.inspector;
        self.stacked = layout.stacked;
        self.cards = layout.primary_cards;
        self.secondary_cards = layout.secondary_cards;
        if layout.split && self.secondary.is_none() {
            self.open_in_pane(self.selected, true);
        } else if !layout.split {
            self.close_split();
        }
        self.continuous = layout.continuous;
        self.editor_lock.panes = layout.editor_locks;
        self.editor_lock.panes[1] &= self.secondary.is_some();
        if self.project.editor_line_numbers != layout.editor_line_numbers {
            self.project.editor_line_numbers = layout.editor_line_numbers;
            self.edited();
        }
    }

    fn page_choice(&self, secondary: bool) -> scribbler::preferences::PageViewChoice {
        if self.focus.is_some() {
            self.composition_page_view
        } else {
            self.project.editor_page_view.unwrap_or_default().panes[usize::from(secondary)]
        }
    }

    fn set_page_choice(&mut self, secondary: bool, choice: scribbler::preferences::PageViewChoice) {
        if self.focus.is_some() {
            self.composition_page_view = choice;
        } else if self.page_choice(secondary) != choice {
            self.project
                .editor_page_view
                .get_or_insert_with(Default::default)
                .panes[usize::from(secondary)] = choice;
            self.edited();
        }
    }

    fn page_view_commands(&mut self, ui: &mut egui::Ui) {
        let secondary = self.focus.is_none() && self.active_secondary;
        let mut choice = self.page_choice(secondary);
        ui.checkbox(&mut choice.enabled, "Page View")
            .on_hover_text("Shift–Option–Command–P");
        ui.checkbox(&mut choice.facing, "Two Pages Across");
        self.set_page_choice(secondary, choice);
    }

    fn typewriter_menu(&mut self, ui: &mut egui::Ui) {
        let Some((editor, body)) = self.typewriter_focus else {
            typewriter::commands(ui, Id::NULL, false, &mut false);
            return;
        };
        let available = match editor {
            typewriter::Editor::Pane(secondary) => !self.page_choice(secondary).enabled,
            typewriter::Editor::Copyholder(_) => true,
            typewriter::Editor::Composition => false,
        };
        let setting = self.typewriter_setting(editor);
        let previous = *setting;
        typewriter::commands(ui, body, available, setting);
        if previous != *setting {
            self.edited();
        }
    }

    fn typewriter_setting(&mut self, editor: typewriter::Editor) -> &mut bool {
        let settings = &mut self.project.editor_typewriter;
        match editor {
            typewriter::Editor::Pane(secondary) => &mut settings.panes[usize::from(secondary)],
            typewriter::Editor::Copyholder(index) => &mut settings.copyholders[index],
            typewriter::Editor::Composition => &mut settings.composition,
        }
    }

    fn line_number_commands(&mut self, ui: &mut egui::Ui) {
        let secondary = self.active_secondary && self.secondary.is_some();
        let index = usize::from(secondary);
        let mut settings = self.project.editor_line_numbers.panes[index];
        line_numbering::commands(ui, &mut settings, !self.page_choice(secondary).enabled);
        if self.project.editor_line_numbers.panes[index] != settings {
            self.project.editor_line_numbers.panes[index] = settings;
            self.edited();
        }
    }

    fn view_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        self.editor_view_menu(ui);
        if ui
            .checkbox(&mut self.binder_visible, tr("Show Binder"))
            .changed()
        {
            self.binder_slide_out_until = None;
        }
        if ui
            .checkbox(
                &mut self.project.group_views.binder_label_colors,
                "Show Label Colors in Binder",
            )
            .changed()
        {
            self.edited();
        }
        self.page_view_commands(ui);
        editor_zoom::pane_commands(
            ui,
            editor_zoom::pane(ui, self.active_secondary, false),
            self.board.cards_showing(self.active_secondary),
        );
        self.line_number_commands(ui);
        ui.menu_button(tr("Toolbar"), |ui| {
            let visibility = ui.checkbox(
                &mut self.preferences.show_quick_search,
                tr("Show Quick Search"),
            );
            let centering = ui.checkbox(
                &mut self.preferences.center_quick_search,
                tr("Center Quick Search"),
            );
            if visibility.changed() || centering.changed() {
                self.persist_preferences();
            }
        });
        if ui.button("Project Bookmarks in Quick Reference").clicked() {
            self.reference_panels.open_project_bookmarks(
                &self.project,
                self.preferences.reference_panel_orientation,
            );
            ui.close();
        }
        self.reference_panels.draw_closed_menu(ui, &self.project);
        self.copyholder_menu(ui);
        ui.checkbox(&mut self.rich_editor.hide_markup, "Hide Markup");
        let can_focus = self
            .selected
            .and_then(|id| self.project.get(id))
            .is_some_and(|item| item.kind == Kind::Text);
        if ui
            .add_enabled(can_focus, egui::Button::new("Enter Focus Mode"))
            .clicked()
        {
            let ctx = ui.ctx();
            self.focus = Some(FocusView {
                previous_fullscreen: ctx
                    .input(|input| input.viewport().fullscreen.unwrap_or(false)),
                paper_width: 700.0,
                dim: 0.65,
            });
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            ui.close();
        }
        ui.menu_button("Workspace Layouts", |ui| {
            let mut selected = None;
            for (name, layout) in &self.preferences.layouts {
                if ui.button(name).clicked() {
                    selected = Some(*layout);
                    ui.close();
                }
            }
            if let Some(layout) = selected {
                self.restore_layout(layout);
            }
            ui.add_enabled_ui(self.preferences_readable, |ui| {
                ui.add(TextEdit::singleline(&mut self.layout_name).hint_text("Layout name"));
                if ui
                    .add_enabled(
                        !self.layout_name.trim().is_empty(),
                        egui::Button::new("Save Layout"),
                    )
                    .clicked()
                {
                    self.preferences
                        .layouts
                        .insert(self.layout_name.trim().to_owned(), self.current_layout());
                    self.layout_name.clear();
                    self.persist_preferences();
                }
            });
        });
    }

    #[cfg(target_os = "macos")]
    fn playback_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        let enabled = self.media_viewer.can_command(self.active_secondary);
        for (label, shortcut, action) in [
            ("Play / Pause", "⌘↵", media_view::Transport::Toggle),
            (
                "Jump Back 2 Seconds",
                "⇧⌥⌘[",
                media_view::Transport::Jump(-2.0),
            ),
            (
                "Jump Forward 2 Seconds",
                "⇧⌥⌘]",
                media_view::Transport::Jump(2.0),
            ),
            ("Rewind", "", media_view::Transport::Rate(-1)),
            ("Fast-forward", "", media_view::Transport::Rate(1)),
            ("Previous Frame", "", media_view::Transport::Step(-1)),
            ("Next Frame", "", media_view::Transport::Step(1)),
        ] {
            let button = egui::Button::new(label).shortcut_text(shortcut);
            if ui.add_enabled(enabled, button).clicked() {
                let option = ui.input(|input| input.modifiers.alt);
                self.media_viewer
                    .command(self.active_secondary, action.modified(option));
                ui.close();
            }
        }
    }

    #[cfg(test)]
    fn workspace_menu(&mut self, ui: &mut egui::Ui) {
        #[cfg(target_os = "macos")]
        ui.menu_button(tr("Playback"), |ui| self.playback_toolbar_commands(ui));
        ui.menu_button(tr("View"), |ui| self.view_toolbar_commands(ui));
    }

    fn exit_focus(&mut self, ctx: &egui::Context) {
        self.exit_focus_in(ctx, ctx.viewport_id());
    }

    fn exit_focus_in(&mut self, ctx: &egui::Context, viewport: egui::ViewportId) {
        if let Some(focus) = self.focus.take() {
            ctx.send_viewport_cmd_to(
                viewport,
                egui::ViewportCommand::Fullscreen(focus.previous_fullscreen),
            );
        }
    }

    fn focus_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut exit = ctx.input(|input| input.key_pressed(Key::Escape));
        egui::Panel::top("focus controls").show_inside(ui, |ui| {
            let controls = ui.horizontal_wrapped(|ui| {
                if ui.button("Exit Focus").clicked() {
                    exit = true;
                }
                self.reference_window_menu(ui);
                self.help_menu(ui);
                let edit_menu = ui.menu_button(tr("Edit"), |ui| {
                    ui.menu_button(tr("Find"), |ui| {
                        self.find.menu(ui);
                        ui.separator();
                        self.find.formatting.menu(ui);
                    });
                    self.find.formatting.selection_menu(ui);
                    self.substitutions_menu(ui);
                    self.annotation_transformations(ui);
                    self.text_tidying_menu(ui, None);
                    self.append_selection_menu(ui, None);
                    rich_view::paragraph_movement::menu(ui, &self.project, None);
                });
                for session in &mut self.scrivenings_sessions {
                    session.remember_edit_menu(
                        edit_menu.response.interact_rect,
                        edit_menu.inner.is_some(),
                    );
                }
                self.page_view_commands(ui);
                ui.menu_button("Go To", |ui| {
                    self.enclosing_group_menu(ui);
                    self.project_go_to_menu(ui, false);
                });
                ui.menu_button(tr("View"), |ui| {
                    editor_zoom::commands(ui, editor_zoom::pane(ui, false, true))
                });
                if let Some(id) = self.selected {
                    let body = Id::new(("body", id, false));
                    let mut enabled = self.project.editor_typewriter.composition;
                    typewriter::commands(
                        ui,
                        body,
                        !self.composition_page_view.enabled,
                        &mut enabled,
                    );
                    if enabled != self.project.editor_typewriter.composition {
                        self.project.editor_typewriter.composition = enabled;
                        self.edited();
                    }
                }
                let focus = self.focus.as_mut().unwrap();
                ui.menu_button("Appearance", |ui| {
                    ui.add(
                        egui::Slider::new(&mut focus.paper_width, 350.0..=1100.0)
                            .text("Paper width"),
                    );
                    ui.add(egui::Slider::new(&mut focus.dim, 0.0..=1.0).text("Background fade"));
                });
            });
            #[cfg(target_os = "macos")]
            if toolbar_uses_native_menus(ui.ctx()) {
                self.native_toolbar_menu(ui, &controls.response);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = controls;
        });
        if exit {
            self.exit_focus(&ctx);
            return;
        }
        let focus = self.focus.as_ref().unwrap();
        let width = focus.paper_width;
        let surrounding = if self.composition_page_view.enabled {
            ui.visuals()
                .panel_fill
                .gamma_multiply(1.0 - focus.dim * 0.8)
        } else {
            page_view::fixed_width_surrounding(&self.preferences.page_view, ui.visuals(), focus.dim)
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(surrounding))
            .show_inside(ui, |ui| {
                let width = width.min(ui.available_width());
                let side = (ui.available_width() - width) / 2.0;
                ui.horizontal_top(|ui| {
                    if side > ui.spacing().item_spacing.x {
                        ui.add_space(side - ui.spacing().item_spacing.x);
                    }
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, ui.available_height()),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_max_width(width);
                            egui::Frame::new()
                                .fill(ui.visuals().panel_fill)
                                .inner_margin(14.0)
                                .show(ui, |ui| {
                                    ui.set_min_height(ui.available_height());
                                    self.editor(ui, false);
                                });
                        },
                    );
                });
            });
    }

    fn recent_project_picker(&self, ui: &mut egui::Ui) -> Option<PathBuf> {
        for path in &self.preferences.recent_projects {
            let name = path
                .file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            if ui
                .button(name)
                .on_hover_text(path.display().to_string())
                .clicked()
            {
                return Some(path.clone());
            }
        }
        None
    }

    fn startup_view(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show_inside(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(64.0);
                    ui.label(RichText::new("Scribbler").size(42.0).strong());
                    ui.add_space(8.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(420.0, 0.0),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            ui.label(env!("CARGO_PKG_DESCRIPTION"));
                        },
                    );
                    ui.add_space(24.0);
                    egui::Frame::new()
                        .fill(ui.visuals().faint_bg_color)
                        .corner_radius(12)
                        .inner_margin(24)
                        .show(ui, |ui| {
                            ui.set_width(420.0);
                            ui.spacing_mut().interact_size.y = 32.0;
                            if ui
                                .add_sized(
                                    [ui.available_width(), 38.0],
                                    egui::Button::new(
                                        RichText::new(tr("New Project…"))
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(ACCENT),
                                )
                                .clicked()
                            {
                                self.request(Action::New, ui.ctx());
                            }
                            if ui
                                .add_sized(
                                    [ui.available_width(), 32.0],
                                    egui::Button::new(tr("Open Project…")),
                                )
                                .clicked()
                            {
                                self.request(Action::Open, ui.ctx());
                            }
                            if ui.button(tr("Start Writing Without Saving Yet")).clicked() {
                                self.startup = false;
                            }
                            if !self.preferences.recent_projects.is_empty() {
                                ui.add_space(8.0);
                                ui.separator();
                                ui.heading(tr("Recent Projects"));
                                if let Some(path) = self.recent_project_picker(ui) {
                                    self.request(Action::OpenRecent(path), ui.ctx());
                                }
                            }
                            ui.add_space(8.0);
                            ui.separator();
                            let controls = ui.horizontal(|ui| {
                                if ui.button(tr("Preferences…")).clicked() {
                                    self.show_preferences = true;
                                }
                                self.reference_window_menu(ui);
                                self.help_menu(ui);
                            });
                            #[cfg(target_os = "macos")]
                            if toolbar_uses_native_menus(ui.ctx()) {
                                self.native_toolbar_menu(ui, &controls.response);
                            }
                            #[cfg(not(target_os = "macos"))]
                            let _ = controls;
                        });
                });
            });
        });
    }

    fn add_clipping(&mut self, text: &str) -> Result<(), &'static str> {
        let title = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .ok_or("Paste some text before importing.")?;
        let research = self
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .ok_or("This project has no Research folder.")?
            .id;
        let mut item = Item::new(title.chars().take(80).collect::<String>(), Kind::Text);
        item.included = false;
        item.text = text.to_owned();
        let id = item.id;
        if !self.project.insert(item, research, None) {
            return Err("The clipping could not be added to Research.");
        }
        self.open_in_pane(Some(id), false);
        self.edited();
        Ok(())
    }

    fn help_and_clipping(&mut self, ctx: &egui::Context) {
        self.manual(ctx);
        if let Some(mut text) = self.clipping.take() {
            let mut open = true;
            let mut submit = false;
            egui::Window::new(tr("Import Text Clipping"))
                .open(&mut open)
                .default_width(420.0)
                .show(ctx, |ui| {
                    let input = ui.add(
                        TextEdit::multiline(&mut text)
                            .hint_text(tr("Paste text from the clipboard"))
                            .desired_rows(8)
                            .desired_width(f32::INFINITY),
                    );
                    if input.gained_focus() || ui.memory(|m| m.focused().is_none()) {
                        input.request_focus();
                    }
                    submit = ui.button(tr("Add to Research")).clicked();
                });
            if submit {
                match self.add_clipping(&text) {
                    Ok(()) => return,
                    Err(error) => self.problem = Some(error.into()),
                }
            }
            if open {
                self.clipping = Some(text);
            }
        }
    }

    fn new_project(&self, title: String) -> Project {
        let mut project = Project::new(title);
        project.check_spelling_while_typing = self.preferences.new_project_check_spelling;
        project.editor_page_view = scribbler::preferences::EditorPageView::new_project(
            self.preferences.page_view.new_project,
        );
        project.substitutions = self.preferences.punctuation.new_project;
        project
    }

    fn substitutions_menu(&mut self, ui: &mut egui::Ui) {
        if smart_typography::menu(ui, &mut self.project.substitutions) {
            self.edited();
        }
    }

    fn spelling_settings(&self) -> spell_check::Settings {
        spell_check::Settings::read(
            &self.project,
            self.preferences
                .correct_spelling_as_you_type
                .unwrap_or(self.project.correct_spelling_automatically),
        )
    }

    fn apply_spelling_settings(&mut self, settings: spell_check::Settings) {
        let before = self.spelling_settings();
        if before == settings {
            return;
        }
        self.rich_editor.spelling.settings = settings;
        if before.live != settings.live || before.grammar != settings.grammar {
            settings.write(&mut self.project);
            self.edited();
        }
        if before.live != settings.live || before.automatic != settings.automatic {
            if before.live != settings.live {
                self.preferences.new_project_check_spelling = settings.live;
            }
            if before.automatic != settings.automatic {
                self.preferences.correct_spelling_as_you_type = Some(settings.automatic);
            }
            self.persist_preferences();
        }
    }

    fn focused_scrivenings_pane(&self, ui: &egui::Ui) -> Option<usize> {
        let focused = ui
            .memory(|memory| memory.focused())
            .or_else(|| self.typewriter_focus.map(|(_, body)| body))?;
        [false, true].into_iter().find_map(|secondary| {
            let pane = usize::from(secondary);
            self.formatting_editors.previous_continuous[pane]
                .iter()
                .any(|id| {
                    focused == scrivenings::body_id(*id, secondary)
                        || focused == scrivenings::title_id(*id, secondary)
                })
                .then_some(pane)
        })
    }

    fn scrivenings_history_target(
        &self,
        pane: usize,
        redo: bool,
    ) -> Option<(&Item, Option<&'static str>)> {
        let history = &self.scrivenings_sessions[pane].history;
        let item = self.project.get(history.document(redo)?)?;
        history
            .can_replay_session(&self.project, redo)
            .then(|| (item, history.action(item, redo)))
    }

    fn scrivenings_title_history_target(&self, ui: &egui::Ui) -> Option<(Id, &Item)> {
        let editor = ui.memory(|memory| memory.focused())?;
        [false, true].into_iter().find_map(|secondary| {
            let item = self.formatting_editors.previous_continuous[usize::from(secondary)]
                .iter()
                .find(|id| scrivenings::title_id(**id, secondary) == editor)
                .and_then(|id| self.project.get(*id))
                .filter(|item| self.shared_text_history.contains(item.id))?;
            Some((editor, item))
        })
    }

    fn editor_history_target(&self, ui: &egui::Ui) -> Option<(Id, &Item)> {
        let focused = ui.memory(|memory| memory.focused());
        let matches_focus = |body| {
            focused == Some(body)
                || rich_view::table_structure::has_focus(ui, body)
                || (focused.is_none() && self.typewriter_focus.is_some_and(|(_, id)| id == body))
        };
        let (body, document) = self
            .rich_editor
            .spelling
            .active_editor(ui.ctx())
            .filter(|(body, _)| matches_focus(*body))
            .or_else(|| {
                let (document, body) = self.completion.active_editor()?;
                (matches_focus(body)
                    && (self.shared_text_history.contains(document)
                        || self.project.get(document).is_some_and(Item::script_mode)))
                .then_some((body, document))
            })
            .or_else(|| {
                [(self.selected, false), (self.secondary, true)]
                    .into_iter()
                    .find_map(|(document, secondary)| {
                        let document = document?;
                        let body = scrivenings::body_id(document, secondary);
                        rich_view::table_structure::has_focus(ui, body).then_some((body, document))
                    })
            })?;
        Some((body, self.project.get(document)?))
    }

    fn screenplay_paste_target(&self, ui: &egui::Ui) -> Option<Id> {
        let (document, body) = self.completion.active_editor()?;
        let focused = ui.memory(|memory| memory.focused());
        let active = focused == Some(body)
            || (focused.is_none() && self.typewriter_focus.is_some_and(|(_, id)| id == body));
        (active
            && !style_selection::active(ui.ctx(), body)
            && self.project.get(document).is_some_and(Item::script_mode))
        .then_some(body)
    }

    fn can_replay_text_history(
        &self,
        ctx: &egui::Context,
        body: Id,
        item: &Item,
        redo: bool,
    ) -> bool {
        if self.shared_text_history.grouped(item.id, redo) {
            return self
                .shared_text_history
                .can_replay_group(&self.project, item.id, redo);
        }
        if self.shared_text_history.contains(item.id)
            || (reference_panels::editable(item)
                && (self
                    .reference_panels
                    .open_items()
                    .any(|open| open == item.id)
                    || self.copyholders.displays(item.id)))
        {
            return self.shared_text_history.can_replay(item, redo);
        }
        let Some(state) = TextEdit::load_state(ctx, body) else {
            return false;
        };
        let Some(cursor) = state.cursor.char_range() else {
            return false;
        };
        let current = (cursor, item.text.clone());
        let undoer = state.undoer();
        if redo {
            undoer.has_redo(&current)
        } else {
            undoer.has_undo(&current)
        }
    }

    fn queue_text_history(ui: &egui::Ui, editor: Id, redo: bool) {
        if !rich_view::table_structure::has_focus(ui, editor) {
            ui.memory_mut(|memory| memory.request_focus(editor));
        }
        ui.input_mut(|input| {
            input.events.push(egui::Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: if redo {
                    Modifiers::COMMAND | Modifiers::SHIFT
                } else {
                    Modifiers::COMMAND
                },
            });
        });
        ui.ctx().request_repaint();
    }

    fn project_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        if ui.button(tr("Snapshots Manager…")).clicked() {
            self.snapshots_manager.open();
            ui.close();
        }
        if !cfg!(target_os = "macos") {
            if ui.button(tr("New Project…")).clicked() {
                ui.close();
                self.request(Action::New, ui.ctx());
            }
            if ui.button(tr("Open Project…")).clicked() {
                ui.close();
                self.request(Action::Open, ui.ctx());
            }
        }
        if !self.preferences.recent_projects.is_empty() {
            ui.menu_button(tr("Recent Projects"), |ui| {
                if let Some(path) = self.recent_project_picker(ui) {
                    ui.close();
                    self.request(Action::OpenRecent(path), ui.ctx());
                }
            });
        }
        #[cfg(target_os = "macos")]
        {
            if ui.button(tr("Find All Projects")).clicked() {
                ui.close();
                if let Err(error) = find_all_projects_in_finder() {
                    self.problem = Some(error.to_string());
                }
            }
            if ui
                .add_enabled(
                    self.path.is_some(),
                    egui::Button::new(tr("Show Project in Finder")),
                )
                .clicked()
                && let Some(path) = &self.path
            {
                ui.close();
                if let Err(error) = reveal_project_in_finder(path) {
                    self.problem = Some(error.to_string());
                }
            }
        }
        let rebuild_search = ui.input(|input| input.modifiers.alt);
        let save_label = if rebuild_search {
            SAVE_AND_REBUILD_SEARCH_LABEL
        } else {
            "Save"
        };
        if ui.button(tr(save_label)).clicked() {
            ui.close();
            if rebuild_search {
                self.save_and_rebuild_search_indexes();
            } else {
                self.manual_save(false);
            }
        }
        if ui.button(tr("Save As…")).clicked() {
            ui.close();
            self.begin_save_as();
        }
        if ui.button(tr("Save as Template…")).clicked() {
            ui.close();
            self.begin_save_template();
        }
        if ui.button(tr("Project Replace…")).clicked() {
            self.search.replacement.open = true;
            ui.close();
        }
        self.project_copy_menu(ui);
        self.handoff_menu(ui);
        ui.separator();
        self.project_import_menu(ui);
        ui.menu_button("Export", |ui| {
            if ui.button(comment_export_view::LABEL).clicked() {
                self.start_comment_export(ui.ctx());
                ui.close();
            }
        });
        if ui.button(tr("Import Scrivener Folder…")).clicked() {
            ui.close();
            self.request(Action::ImportPackage, ui.ctx());
        }
        if ui.button(tr("Import Scrivener Manifest…")).clicked() {
            ui.close();
            self.request(Action::ImportManifest, ui.ctx());
        }
        if ui.button(tr("Link Research File…")).clicked() {
            ui.close();
            self.link_research_file();
        }
        let managed = self.managed_research_selection();
        if ui
            .add_enabled(
                managed.is_some(),
                egui::Button::new(tr("Replace Research File…")),
            )
            .clicked()
            && let Some((id, kind)) = managed
        {
            ui.close();
            self.replace_research_file(id, kind);
        }
        if ui.button(tr("Import Text Clipping…")).clicked() {
            self.clipping = Some(String::new());
            ui.close();
        }
        if ui.button(tr("Import Web Page…")).clicked() {
            ui.close();
            self.start_web_page_import();
        }
        if ui.button(tr("Import Files…")).clicked() {
            ui.close();
            self.import_files();
        }
        if ui.button("Import and Split…").clicked() {
            ui.close();
            self.final_draft_split = Some(None);
        }
        if let Some(id) = self.selected {
            let ids = self.binder_action_selection(&id);
            let options = interchange::FinalDraftExportOptions::default();
            let enabled =
                interchange::FinalDraftExportPlan::new(&self.project, &ids, options).is_ok();
            if ui
                .add_enabled(enabled, egui::Button::new("Export Files…"))
                .clicked()
            {
                ui.close();
                self.final_draft_export = Some(FinalDraftExportPrompt { ids, options });
            }
        }
        if ui
            .add_enabled(
                self.can_export_opml(),
                egui::Button::new("Export OPML File…"),
            )
            .clicked()
        {
            self.opml_export_selection = Some(
                self.selected
                    .filter(|id| self.project.get(*id).is_some())
                    .map(|id| self.binder_action_selection(&id))
                    .unwrap_or_default(),
            );
            ui.close();
        }
        if let Some(id) = self.selected {
            let prompt = DocxExportPrompt::new(self.binder_action_selection(&id));
            let can_export =
                interchange::DocxExportPlan::new(&self.project, &prompt.ids, prompt.options)
                    .is_ok();
            if ui
                .add_enabled(can_export, egui::Button::new("Export Word (.docx)…"))
                .clicked()
            {
                self.docx_export_prompt = Some(prompt);
                ui.close();
            }
        }
        if let Some(ids) = self.outline_scope(self.active_secondary)
            && ui
                .add_enabled(!ids.is_empty(), egui::Button::new("Export Outliner…"))
                .clicked()
        {
            self.outline_export_scope = Some((ids, self.active_secondary));
            ui.close();
        }
        ui.separator();
        ui.menu_button(tr("Back Up"), |ui| {
            use backup_view::BackupCommand;
            let immediate = if ui.input(|input| input.modifiers.alt) {
                BackupCommand::All
            } else {
                BackupCommand::Now
            };
            for command in [BackupCommand::ToDestination, immediate, BackupCommand::Recover] {
                if ui
                    .add_enabled(
                        self.backup_command_available(command),
                        egui::Button::new(command.label()),
                    )
                    .clicked()
                {
                    ui.close();
                    self.run_backup_command(command);
                }
            }
        });
        if ui.button("Project Settings…").clicked() {
            self.project_settings.open(&self.project);
            ui.close();
        }
        if !cfg!(target_os = "macos") && ui.button(tr("Preferences…")).clicked() {
            ui.close();
            self.show_preferences = true;
        }
        if cfg!(target_os = "macos") {
            ui.separator();
            if ui.button("Page Setup…").clicked() {
                ui.close();
                self.page_setup = Some(direct_print::PageSetup::from(&self.project));
            }
            let print_label = self.direct_print_target().map(|target| target.label());
            if ui
                .add_enabled(
                    print_label.is_some(),
                    egui::Button::new(print_label.unwrap_or("Print…")),
                )
                .clicked()
            {
                ui.close();
                self.print_current_document();
            }
        }
        let reset_display = ui.input(|input| input.modifiers.alt);
        let close_label = if reset_display {
            CLOSE_AND_RESET_LABEL
        } else {
            "Close Project"
        };
        if ui.button(tr(close_label)).clicked() {
            ui.close();
            let action = if reset_display {
                Action::CloseProjectAndResetDisplay
            } else {
                Action::CloseProject
            };
            self.request(action, ui.ctx());
        }
        let override_label = if self.preferences.reopen_last_project {
            "Quit and Close Project"
        } else {
            "Quit and Reopen Next Time"
        };
        if ui.button(tr(override_label)).clicked() {
            ui.close();
            self.request(
                Action::Quit {
                    reverse_policy: true,
                },
                ui.ctx(),
            );
        }
        if ui.input(|input| input.modifiers.alt)
            && self.window.is_some()
            && ui.button(tr("Close All Projects")).clicked()
        {
            ui.close();
            self.window.as_mut().unwrap().close_all = true;
        }
        self.sync_commands(ui);
    }

    fn open_find(&mut self, ctx: &egui::Context) {
        if let Some(secondary) = self.local_filter_pane() {
            self.board.request_find(secondary);
        } else {
            self.find.open_window(ctx);
        }
    }

    fn open_project_search_controls(&mut self, ctx: &egui::Context) {
        self.binder_visible = true;
        self.binder_slide_out_until = None;
        self.binder_search_visible = true;
        ctx.memory_mut(|memory| memory.request_focus(search_view::search_field_id()));
    }

    fn project_search_command(&mut self, ui: &mut egui::Ui) {
        let visible = self.binder_visible && self.binder_search_visible;
        if ui
            .add(egui::Button::selectable(visible, tr("Project Search")).shortcut_text("⇧⌘F"))
            .clicked()
        {
            if visible {
                self.binder_search_visible = false;
            } else {
                self.open_project_search_controls(ui.ctx());
            }
            ui.close();
        }
    }

    fn edit_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        let secondary = self.active_secondary && self.secondary.is_some();
        ui.menu_button(tr("Go To"), |ui| self.project_go_to_menu(ui, secondary));
        if !toolbar_uses_native_menus(ui.ctx()) {
            self.edit_navigation_menu(ui);
            if ui
                .add(egui::Button::new(tr("Find…")).shortcut_text("⌘F"))
                .clicked()
            {
                self.open_find(ui.ctx());
                ui.close();
            }
        }
        ui.menu_button(tr("Find"), |ui| {
            if let Some(secondary) = self.local_filter_pane()
                && ui
                    .add(egui::Button::new(tr("Filter")).shortcut_text("⌘F"))
                    .clicked()
            {
                self.board.request_find(secondary);
                ui.close();
            }
            self.find.menu(ui);
            ui.separator();
            self.find.formatting.menu(ui);
        });
        self.find.formatting.selection_menu(ui);
        let mut spelling = self.spelling_settings();
        if let Some(command) = spell_check::menu(ui, &mut spelling) {
            self.rich_editor.spelling.request(ui.ctx(), command);
        }
        self.apply_spelling_settings(spelling);
        self.substitutions_menu(ui);
        self.annotation_transformations(ui);
        self.text_tidying_menu(ui, None);
        self.append_selection_menu(ui, None);
        rich_view::paragraph_movement::menu(ui, &self.project, None);
        self.typewriter_menu(ui);
        if let Some(body) = self.screenplay_paste_target(ui)
            && ui
                .add_enabled(
                    rich_clipboard::has_plain_text(),
                    egui::Button::new(script_view::screenplay_paste::COMMAND),
                )
                .clicked()
        {
            script_view::screenplay_paste::queue(ui, body);
            ui.close();
        }
        ui.separator();
        if !toolbar_uses_native_menus(ui.ctx()) {
            self.plan_history_menu(ui);
        }
        let history_target = self
            .scrivenings_title_history_target(ui)
            .or_else(|| self.editor_history_target(ui));
        let editor = history_target.map(|(body, item)| {
            (
                body,
                [false, true].map(|redo| self.can_replay_text_history(ui.ctx(), body, item, redo)),
                [false, true].map(|redo| {
                    self.shared_text_history.action(item, redo).or_else(|| {
                        self.script_view
                            .screenplay_history_action(ui.ctx(), body, item, redo)
                    })
                }),
            )
        });
        for (redo, command) in [(false, "Undo"), (true, "Redo")] {
            if let Some(pane) = self.focused_scrivenings_pane(ui)
                && let Some((item, action)) = self.scrivenings_history_target(pane, redo)
            {
                let label = action.map_or_else(
                    || command.to_owned(),
                    |action| format!("{command} {action}"),
                );
                if ui.button(label).clicked() {
                    Self::queue_text_history(ui, scrivenings::body_id(item.id, pane != 0), redo);
                    ui.close();
                }
                continue;
            }
            if let Some((body, enabled, actions)) = editor
                && (enabled[usize::from(redo)]
                    || !self.binder_history_entry(redo).is_some_and(ProjectEdit::editor_fallback))
            {
                let label = actions[usize::from(redo)].map_or_else(
                    || command.to_owned(),
                    |action| format!("{command} {action}"),
                );
                if ui
                    .add_enabled(enabled[usize::from(redo)], egui::Button::new(label))
                    .clicked()
                {
                    Self::queue_text_history(ui, body, redo);
                    ui.close();
                }
                continue;
            }
            let label = if let Some(entry) = self.binder_history_entry(redo) {
                format!("{command} {}", entry.label())
            } else {
                command.to_owned()
            };
            if ui
                .add_enabled(
                    self.can_replay_binder_history(redo),
                    egui::Button::new(label),
                )
                .clicked()
            {
                self.replay_binder_history(redo);
                ui.close();
            }
        }
    }

    fn document_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        self.document_duplicate_menu(ui);
        self.document_merge_menu(ui);
        ui.separator();
        let targets = self.document_snapshot_targets();
        let mut capture = std::mem::take(&mut self.snapshot_capture);
        capture.menu(ui, self, &targets, true, false);
        self.snapshot_capture = capture;
    }

    #[cfg(target_os = "macos")]
    fn external_research_target(&self) -> Option<Uuid> {
        let selected = if self.active_secondary {
            self.secondary
        } else {
            self.selected
        }?;
        self.project
            .get(selected)
            .filter(|item| media_view::can_open_in_external_editor(item))
            .map(|item| item.id)
    }

    #[cfg(target_os = "macos")]
    fn open_research_externally(&mut self, id: Uuid, ctx: &egui::Context) {
        if let Some(item) = self.project.get(id) {
            self.media_viewer.open_in_external_editor(item, self.active_secondary);
            self.collect_external_research_edits(Some(ctx));
        }
    }

    #[cfg(target_os = "macos")]
    fn collect_external_research_edits(&mut self, ctx: Option<&egui::Context>) {
        let (changed, error) = self.media_viewer.collect_external_edits(&mut self.project, ctx);
        if changed {
            self.invalidate_map_images();
            self.edited();
        }
        if let Some(error) = error {
            self.problem = Some(error);
        }
    }

    fn navigation_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        self.focus_navigation_menu(ui);
        self.inspect_navigation_menu(ui);
        self.adjacent_navigation_menu(ui);
        ui.menu_button("Editor", |ui| {
            self.editor_lock_menu(ui, self.active_secondary);
            ui.separator();
            if let Some(second) = self.copyholders.menu_navigation_focus(ui.ctx()) {
                self.copyholders.history_clear_menu(ui, second);
            } else {
                self.histories[usize::from(self.active_secondary)].clear_menu(ui);
            }
        });
        ui.menu_button(tr("Open"), |ui| {
            self.open_current_editor_menu(ui);
            self.open_other_editor_menu(ui);
            self.open_selection_copyholder_menu(ui);
            self.open_compilable_subdocuments_menu(ui);
            self.flat_descendant_corkboard_menu(ui);
            #[cfg(target_os = "macos")]
            {
                self.research_quick_look_menu(ui);
                let target = self.external_research_target();
                if ui
                    .add_enabled(
                        target.is_some(),
                        egui::Button::new("External Editor").shortcut_text("⌃⌘O"),
                    )
                    .clicked()
                    && let Some(target) = target
                {
                    ui.close();
                    self.open_research_externally(target, ui.ctx());
                }
            }
        });
        ui.menu_button("Open Quick Reference", |ui| {
            self.project_quick_reference_menu(ui);
        });
        self.sidebar_collections_menu(ui);
        let draft = self
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .map(|item| item.id);
        if ui
            .add_enabled(draft.is_some(), egui::Button::new("Reveal Draft Folder"))
            .clicked()
            && let Some(draft) = draft
        {
            self.reveal_draft(draft);
            ui.close();
        }
        if ui
            .checkbox(
                &mut self.preferences.binder_selection_does_nothing,
                "Binder selection does nothing when editor is locked",
            )
            .changed()
        {
            self.persist_preferences();
        }
        self.binder_routing_menu(ui);
        let diversion = self.binder_diversion_target();
        let label = match (self.stacked, diversion) {
            (false, Some(false)) => "Open Non-Group Items in Left Editor",
            (false, Some(true)) => "Open Non-Group Items in Right Editor",
            (true, Some(false)) => "Open Non-Group Items in Top Editor",
            (true, Some(true)) => "Open Non-Group Items in Bottom Editor",
            (_, None) => "Open Non-Group Items in Other Editor",
        };
        if ui
            .add_enabled(
                diversion.is_some(),
                egui::Checkbox::new(&mut self.editor_lock.open_non_group_in_other, label),
            )
            .changed()
        {
            self.store_binder_routing();
        }
        if ui.button("Clear All Navigation Options").clicked() {
            self.clear_navigation_options();
            ui.close();
        }
    }

    fn writing_toolbar_commands(&mut self, ui: &mut egui::Ui) {
        if !self.planning_view.replaces_editor() {
            let active = self.active_secondary && self.secondary.is_some();
            self.editor_document_actions(ui, active);
            ui.separator();
        }
        ui.checkbox(&mut self.show_toolbar_progress, "Show Toolbar Progress");
        if ui.button("Project Completions…").clicked() {
            self.completion.open(&self.project);
            ui.close();
        }
        let editor = self.completion.active_editor();
        if ui
            .add_enabled(editor.is_some(), egui::Button::new("Complete"))
            .on_hover_text("Option–Escape")
            .clicked()
        {
            self.completion.request(ui.ctx());
            ui.close();
        }
        let fragment = self.completion_selection(ui.ctx());
        if ui
            .add_enabled(
                fragment.is_some(),
                egui::Button::new("Add Selection to Project Completions"),
            )
            .clicked()
            && let Some(fragment) = fragment
        {
            if self.completion.add_selection(&mut self.project, &fragment) {
                self.edited();
            }
            ui.close();
        }
        if ui.button("Name Generator…").clicked() {
            self.utilities.names_open = true;
            ui.close();
        }
    }

    fn toolbar_menu_groups(&mut self, ui: &mut egui::Ui) -> bool {
        let mut edit_menu_open = false;
        for section in ToolbarSection::ALL {
            if section == ToolbarSection::Playback && !cfg!(target_os = "macos") {
                continue;
            }
            let menu = ui.menu_button(tr(section.label()), |ui| section.draw(self, ui));
            if section == ToolbarSection::Edit {
                edit_menu_open = menu.inner.is_some();
                self.remember_toolbar_edit_menu(menu.response.interact_rect, edit_menu_open);
            }
        }
        edit_menu_open
    }

    fn remember_toolbar_edit_menu(&mut self, rect: egui::Rect, open: bool) {
        for session in &mut self.scrivenings_sessions {
            session.remember_edit_menu(rect, open);
        }
    }

    #[cfg(target_os = "macos")]
    fn native_toolbar_menu(&mut self, ui: &mut egui::Ui, anchor: &egui::Response) -> bool {
        use project_open::ToolbarCommand;

        let section_id = ui.make_persistent_id("native command section");
        let request = ui
            .is_enabled()
            .then(|| project_open::take_toolbar_command(ui.ctx()))
            .flatten()
            .filter(|command| {
                !self.startup
                    || matches!(
                        command,
                        ToolbarCommand::Section(ToolbarSection::Help | ToolbarSection::Window)
                            | ToolbarCommand::Backup(backup_view::BackupCommand::Recover)
                            | ToolbarCommand::ScratchPad
                            | ToolbarCommand::Manual
                            | ToolbarCommand::Tutorial
                    )
            });
        let open = if let Some(ToolbarCommand::Section(section)) = request {
            ui.data_mut(|data| data.insert_temp(section_id, section));
            Some(egui::SetOpenCommand::Bool(true))
        } else {
            match request {
                Some(
                    ToolbarCommand::Save
                    | ToolbarCommand::SaveAndRebuildSearch
                    | ToolbarCommand::CloseProject
                    | ToolbarCommand::CloseProjectAndResetDisplay,
                ) => {}
                Some(ToolbarCommand::Backup(command)) => self.run_backup_command(command),
                Some(ToolbarCommand::Compile) => self.open_compile(),
                Some(ToolbarCommand::ExportComments) => self.start_comment_export(ui.ctx()),
                Some(ToolbarCommand::Find) => self.open_find(ui.ctx()),
                Some(ToolbarCommand::Navigation(command)) => {
                    self.run_navigation_menu(ui.ctx(), command);
                }
                Some(ToolbarCommand::PlanHistory { redo }) => {
                    self.run_plan_history_menu(ui.ctx(), redo);
                }
                Some(ToolbarCommand::Snapshots) => self.snapshots_manager.open(),
                Some(ToolbarCommand::PlayPause) => self
                    .media_viewer
                    .command(self.active_secondary, media_view::Transport::Toggle),
                Some(ToolbarCommand::Binder) => {
                    self.binder_visible = !self.binder_visible;
                    self.binder_slide_out_until = None;
                }
                Some(ToolbarCommand::Details) => self.inspector = !self.inspector,
                Some(ToolbarCommand::ScratchPad) => scratch_pad::request_open(ui.ctx()),
                Some(ToolbarCommand::Targets) => {
                    self.open_writing_targets(std::time::SystemTime::now())
                }
                Some(ToolbarCommand::Manual) => self.show_help = true,
                Some(ToolbarCommand::Tutorial) => {
                    if let Some(window) = &mut self.window {
                        window.tutorial_action = Some(help_view::TutorialAction::Open);
                    }
                }
                Some(ToolbarCommand::Citations) => self.open_citations(),
                Some(ToolbarCommand::Organize) => self.organization_view.open = true,
                Some(ToolbarCommand::Section(_)) | None => {}
            }
            request.map(|_| egui::SetOpenCommand::Bool(false))
        };
        let Some(section) = ui.data(|data| data.get_temp::<ToolbarSection>(section_id)) else {
            return false;
        };
        let result = egui::Popup::menu(anchor)
            .id(section_id)
            .open_memory(open)
            .show(|ui| {
                let height = (ui.ctx().content_rect().height() - 80.0).max(160.0);
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .show(ui, |ui| {
                        section.draw(self, ui);
                    });
            });
        let edit = result.is_some() && section == ToolbarSection::Edit;
        self.remember_toolbar_edit_menu(anchor.rect, edit);
        edit
    }

    fn open_citations(&mut self) {
        if let Some(problem) = citations::invoke(self.preferences.citation_application.as_deref()) {
            self.problem = Some(problem);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) -> Option<Id> {
        let native = toolbar_uses_native_menus(ui.ctx());
        let fallback = (!native).then(|| {
            ui.horizontal_wrapped(|ui| {
                let edit_open = self.toolbar_menu_groups(ui);
                ui.separator();
                if cfg!(target_os = "macos")
                    && toolbar_icon(ui, ToolbarIcon::Citation, "Citations", None).clicked()
                {
                    self.open_citations();
                }
                if toolbar_icon(ui, ToolbarIcon::Tags, "Organize project", None).clicked() {
                    self.organization_view.open = true;
                }
                if toolbar_icon(ui, ToolbarIcon::Target, "Writing targets", None).clicked() {
                    self.open_writing_targets(std::time::SystemTime::now());
                }
                if toolbar_icon(ui, ToolbarIcon::Export, "Compile manuscript", None).clicked() {
                    self.open_compile();
                }
                edit_open
            })
        });
        let search_width = ui.available_width();
        let workspace = ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if toolbar_icon(
                    ui,
                    ToolbarIcon::Inspector,
                    "Show Details",
                    Some(self.inspector),
                )
                .clicked()
                {
                    self.inspector = !self.inspector;
                }
                let body_focus = self.split_control(ui);
                if self.secondary.is_some() {
                    if ui
                        .button(if self.stacked {
                            tr("Side by Side")
                        } else {
                            tr("Stack Panes")
                        })
                        .clicked()
                    {
                        self.stacked = !self.stacked;
                    }
                    ui.toggle_value(&mut self.link_selection, tr("Link selections"));
                }
                ui.with_layout(
                    egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                    |ui| {
                        if toolbar_icon(
                            ui,
                            ToolbarIcon::Binder,
                            "Show Binder",
                            Some(self.binder_visible),
                        )
                        .clicked()
                        {
                            self.binder_visible = !self.binder_visible;
                            self.binder_slide_out_until = None;
                        }
                        self.workspace_view_buttons(ui);
                        if toolbar_icon(ui, ToolbarIcon::Search, "Quick Search…", None)
                            .on_hover_text("⌃⌥G")
                            .clicked()
                        {
                            self.activate_quick_search(search_width);
                        }
                        if !self.planning_view.replaces_editor() {
                            let active = self.active_secondary && self.secondary.is_some();
                            self.editor_collections_icon(ui, active);
                        }
                        self.draft_toolbar_progress(ui);
                        if self.dirty() {
                            ui.weak(tr("Unsaved changes"));
                        }
                        if !self.status.is_empty() {
                            ui.label(&self.status);
                        }
                    },
                );
                body_focus
            },
        );
        let edit_menu_open = fallback.as_ref().is_some_and(|row| row.inner);
        #[cfg(target_os = "macos")]
        let edit_menu_open = if native {
            self.native_toolbar_menu(ui, &workspace.response)
        } else {
            edit_menu_open
        };
        let pointer_on_toolbar = ui.input(|input| {
            input.pointer.any_down()
                && input.pointer.interact_pos().is_some_and(|pos| {
                    workspace.response.rect.contains(pos)
                        || fallback
                            .as_ref()
                            .is_some_and(|row| row.response.rect.contains(pos))
                })
        });
        // A pointer press opening Edit can clear egui's text focus before the popup opens.
        if !edit_menu_open
            && !pointer_on_toolbar
            && self
                .typewriter_focus
                .is_some_and(|(_, body)| !ui.memory(|memory| memory.has_focus(body)))
        {
            self.typewriter_focus = None;
        }
        self.draw_quick_search_toolbar(ui);
        workspace.inner
    }

    fn binder_move_controls(&mut self, ui: &mut egui::Ui, directions: std::ops::Range<usize>) {
        let selection = self.binder_snapshot_selection();
        let available = if self.timeline_owned_selection(&selection) {
            [false; 4]
        } else {
            self.project.binder_move_directions(&selection)
        };
        let id = selection.first().copied().unwrap_or_default();
        let actions = [
            ("↑", "Move Up", TreeAction::Move(id, -1)),
            ("↓", "Move Down", TreeAction::Move(id, 1)),
            ("←", "Outdent", TreeAction::ChangeIndent(id, false)),
            ("→", "Indent", TreeAction::ChangeIndent(id, true)),
        ];
        ui.horizontal(|ui| {
            for (index, (symbol, label, action)) in actions.into_iter().enumerate() {
                if directions.contains(&index) {
                    let icon = match index {
                        0 => Some(ToolbarIcon::MoveUp),
                        1 => Some(ToolbarIcon::MoveDown),
                        _ => None,
                    };
                    if let Some(icon) = icon {
                        if icon.action(ui, label, available[index]).clicked() {
                            self.apply_tree_action(action);
                        }
                        continue;
                    }
                    let label = tr(label);
                    let button = ui.add_enabled(available[index], egui::Button::new(symbol));
                    button.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), label)
                    });
                    if button
                        .on_hover_text(label)
                        .on_disabled_hover_text(label)
                        .clicked()
                    {
                        self.apply_tree_action(action);
                    }
                }
            }
        });
    }

    fn more_binder_actions(&mut self, ui: &mut egui::Ui, allow_structure_actions: bool) {
        let response = ui.menu_button("⋯", |ui| {
            self.project_search_command(ui);
            if ui.button(tr("Open Search Results")).clicked() {
                self.open_search_results_page(ui.ctx());
                ui.close();
            }
            ui.separator();
            if !allow_structure_actions {
                ui.disable();
            }
            if ui.button(tr("Categories and Fields…")).clicked() {
                self.project_settings.open_categories_and_fields(&self.project);
                ui.close();
            }
            self.template_commands(ui);
            self.binder_filing_menu(ui);
            ui.menu_button(tr("Move Vertically"), |ui| self.binder_move_controls(ui, 0..2));
            ui.menu_button(tr("Move Horizontally"), |ui| self.binder_move_controls(ui, 2..4));
            ui.menu_button(tr("Outline"), |ui| {
                if ui
                    .checkbox(
                        &mut self.preferences.binder_subdocument_counts,
                        tr("Show Subdocument Counts"),
                    )
                    .changed()
                {
                    self.persist_preferences();
                }
                if ui
                    .checkbox(
                        &mut self.preferences.option_drag_duplicates,
                        tr("Option-Drag Creates Duplicates"),
                    )
                    .changed()
                {
                    self.persist_preferences();
                }
                if ui
                    .checkbox(
                        &mut self.preferences.collapse_binder_after_drop,
                        tr("Collapse Groups Opened During Drag"),
                    )
                    .changed()
                {
                    self.persist_preferences();
                }
                for (label, expanded) in [("Expand All", true), ("Collapse All", false)] {
                    if ui.button(tr(label)).clicked() {
                        ui.close();
                        self.apply_tree_action(TreeAction::SetExpansion(None, expanded));
                    }
                }
                if self.binder_hoist.is_some() && ui.button(tr("Unhoist Binder")).clicked() {
                    self.binder_hoist = None;
                    ui.close();
                } else if let Some(id) = self.selected.filter(|id| {
                    self.project
                        .get(*id)
                        .is_some_and(|item| !item.children.is_empty())
                }) && self.binder_hoist.is_none()
                    && ui.button(tr("Hoist Binder")).clicked()
                {
                    self.binder_hoist = Some((id, HashMap::new()));
                    ui.close();
                }
                if ui.button(tr("Select Subgroups")).clicked() {
                    ui.close();
                    self.select_binder_subgroups();
                }
                let selection = self.binder_snapshot_selection();
                let has_subdocuments = selection.iter().any(|id| {
                    self.project
                        .get(*id)
                        .is_some_and(|item| !item.children.is_empty())
                });
                if ui
                    .add_enabled(has_subdocuments, egui::Button::new(tr("Select Subdocuments")))
                    .clicked()
                {
                    self.select_binder_subdocuments(selection);
                    ui.close();
                }
                if let Some(id) = self.selected
                    && ui.button(tr("Collapse All to Current Level")).clicked()
                {
                    ui.close();
                    self.apply_tree_action(TreeAction::CollapseBelow(id));
                }
            });
        })
        .response
        .on_hover_text(tr("More Binder actions"));
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                response.enabled(),
                tr("More Binder actions"),
            )
        });
    }

    fn navigator(&mut self, ui: &mut egui::Ui) {
        use search_view::SearchAction;
        let content_right = ui.max_rect().right();
        self.reconcile_project_search_field();
        let show_results = self.sidebar_search_collection().is_some();
        let scope = if self.binder_selection.len() > 1 {
            self.selection_ids()
        } else {
            self.selected.into_iter().collect()
        };
        let outline_filtered = self.filtered_single_outline(self.active_secondary);
        let primary_view = self.editor_mode(false);
        let cards = primary_view == Some(text_group_navigation::View::Corkboard);
        let other_group_filtered = (cards
            || (scope.len() > 1 && primary_view == Some(text_group_navigation::View::Outline)))
            && self.board.filtered(&scope, false, cards);
        let group_filtered = outline_filtered.is_some() || other_group_filtered;
        let heading = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                |ui| {
                    self.more_binder_actions(ui, !show_results && !group_filtered);
                    ui.add_enabled_ui(!show_results, |ui| self.story_binder.show(ui, &self.project));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(tr("Binder")).heading())
                                .sense(egui::Sense::focusable_noninteractive()),
                        )
                    })
                    .inner
                },
            )
            .inner;
        ui.add_space(4.0);
        if self.binder_search_visible {
            let controls = self.search.controls(ui, show_results, &self.project);
            self.update_project_search(controls);
        } else if show_results && ui.button(tr("Return to Binder")).clicked() {
            self.dismiss_project_search();
        }
        if self
            .binder_hoist
            .as_ref()
            .is_some_and(|(id, _)| self.project.get(*id).is_none())
        {
            self.binder_hoist = None;
        }
        self.collection_sidebar(ui);
        let active = self.sidebar_search_collection().is_some();
        if active {
            ui.horizontal(|ui| {
                let previous_order = self.search.options.order;
                self.search.result_order(ui);
                if self.search.options.order != previous_order {
                    self.update_project_search(Default::default());
                }
                if ui
                    .button("→")
                    .on_hover_text(tr("Open search results in editor"))
                    .clicked()
                {
                    self.open_sidebar_search_group();
                }
            });
        }
        let binder_routes_to_editor = self.sidebar_binder_destination().is_some();
        if binder_routes_to_editor && self.editor_lock.binder_target.is_none() {
            self.detached_binder_selection.clear();
            self.detached_binder_anchor = None;
        }
        if !active && let Some((id, _)) = &self.binder_hoist {
            let id = *id;
            let title = self.project.get(id).expect("validated hoist").title.clone();
            ui.horizontal(|ui| {
                if ui.button("×").on_hover_text(tr("Unhoist Binder")).clicked() {
                    self.binder_hoist = None;
                }
                if ui.link(title).on_hover_text(tr("Open hoisted group")).clicked() {
                    self.open_in_pane(Some(id), false);
                }
            });
        }
        ui.add_space(6.0);
        let mut scapple_drop = (!active && !group_filtered && ui.is_enabled())
            .then(|| scapple_import::BinderBoardDrop::detect(ui))
            .flatten();
        let mut chose = None;
        let mut second = None;
        let mut result = None;
        let reveal = self.tree_reveal.take();
        let proxy_pointer = self
            .window
            .as_ref()
            .and_then(|window| window.local_proxy_drop.as_ref())
            .map(|drop| drop.pointer);
        if !has_local_binder_drag(ui.ctx()) && proxy_pointer.is_none() {
            self.binder_drag_hover = BinderDragHover::default();
        }
        self.binder_drag_hover.seen = false;
        let mut expansion_changed = false;
        let mut visible = Vec::new();
        let mut projection = (!active && self.binder_hoist.is_none())
            .then(|| {
                let selected = if self.active_secondary {
                    self.secondary
                } else {
                    self.selected
                };
                let reveal = reveal.as_ref().and_then(|(path, _)| path.last()).copied();
                planning_binder::Projection::capture(&self.project, selected, reveal)
            })
            .flatten();
        let mut maps_projection = (!active && self.binder_hoist.is_none())
            .then(|| maps_binder::Projection::capture(&self.project))
            .flatten();
        // Extend the scroll area to the divider while keeping the rows padded.
        let mut scroll_bounds = ui.available_rect_before_wrap();
        scroll_bounds.max.x = ui.clip_rect().right();
        let right_padding = (scroll_bounds.right() - content_right).max(0.0);
        let mut scroll_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("binder scroll")
                .max_rect(scroll_bounds),
        );
        scroll_ui.spacing_mut().scroll.bar_outer_margin = 0.0;
        let mut content_margin = scroll_ui.spacing().scroll.content_margin;
        content_margin.right = content_margin.right.saturating_add(right_padding.round() as i8);
        let scroll = egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .content_margin(content_margin);
        scroll.show(&mut scroll_ui, |ui| {
            let mut clip = ui.clip_rect();
            clip.max.x = (clip.max.x - right_padding).max(clip.min.x);
            ui.set_clip_rect(clip);
            if active {
                let selected = if self.active_secondary {
                    self.secondary
                } else {
                    self.selected
                };
                result = self.search.results(
                    ui, &self.project, selected, &mut self.navigation_focus.targets,
                );
            } else if self.story_binder.active() {
                let roots = self.binder_hoist.as_ref()
                    .and_then(|(id, _)| self.project.get(*id))
                    .map_or(self.project.items.as_slice(), |item| item.children.as_slice());
                for item in self.story_binder.items(&self.project, roots) {
                    visible.push(item.id);
                    let selected = self.binder_reveal_selection == Some(item.id)
                        || self.binder_selection.contains(&item.id)
                        || self.selected == Some(item.id);
                    ui.push_id(item.id, |ui| {
                        let response = item_button(
                            ui, item, selected.then_some(item.id), &mut chose, &mut second,
                            self.project.item_is_trashed(item.id),
                            (self.collections.routing, self.stacked),
                            true, !group_filtered, false,
                        );
                        self.navigation_focus.targets.sidebar(&response, selected);
                        if reveal.as_ref().is_some_and(|(path, _)| path.last() == Some(&item.id)) {
                            response.scroll_to_me(Some(egui::Align::Center));
                            if reveal.as_ref().is_some_and(|(_, focus)| *focus) {
                                response.request_focus();
                            }
                        }
                    });
                }
                if visible.is_empty() {
                    ui.weak(tr("No matching documents."));
                }
            } else {
                let trashed = self
                    .project
                    .items
                    .iter()
                    .find(|item| item.kind == Kind::Trash)
                    .map(|trash| {
                        walk(&trash.children)
                            .into_iter()
                            .map(|item| item.id)
                            .collect()
                    })
                    .unwrap_or_default();
                scroll_binder_during_drag(ui, proxy_pointer);
                let labels = self
                    .project
                    .group_views
                    .binder_label_colors
                    .then(|| self.project.metadata.labels.clone());
                let (items, overlay) = if let Some((id, overlay)) = &mut self.binder_hoist {
                    (
                        &mut self.project.get_mut(*id).expect("validated hoist").children,
                        Some(overlay),
                    )
                } else {
                    (&mut self.project.items, None)
                };
                let mut disclosure = BinderDisclosure {
                    overlay,
                    changed: false,
                };
                let mut counts = HashMap::new();
                if self.preferences.binder_subdocument_counts {
                    count_subdocuments(items, &mut counts);
                }
                let (reveal_path, focus_target) = reveal
                    .as_ref()
                    .map_or((&[][..], false), |(path, focus)| (path.as_slice(), *focus));
                let selection = if let Some(id) = self.binder_reveal_selection {
                    (Some(id), &[][..])
                } else if self.detached_binder_selection.is_empty() {
                    (self.selected, self.binder_selection.as_slice())
                } else {
                    (
                        self.editor_lock
                            .binder_target
                            .and(self.detached_binder_anchor),
                        self.detached_binder_selection.as_slice(),
                    )
                };
                tree(
                    ui,
                    items,
                    selection,
                    &mut chose,
                    &mut second,
                    &mut BinderDisplay {
                        focus_targets: &mut self.navigation_focus.targets,
                        scrivenings_current: self.scrivenings_sessions
                            [usize::from(self.active_secondary)]
                        .current,
                        reveal_path,
                        focus_target,
                        counts: &counts,
                        option_drag_duplicates: self.preferences.option_drag_duplicates,
                        drag_hover: &mut self.binder_drag_hover,
                        window: self
                            .window
                            .as_mut()
                            .filter(|_| ui.is_enabled() && !group_filtered),
                        trashed: &trashed,
                        allow_creation: !group_filtered,
                        labels: labels.as_deref(),
                        routing: self.collections.routing,
                        stacked: self.stacked,
                        scapple_drop: scapple_drop.as_mut(),
                        planning: projection.as_mut(),
                        maps: maps_projection.as_mut(),
                        planning_trash_flash: self.planning_trash_flash,
                    },
                    &mut disclosure,
                );
                if chose.is_some() {
                    visible_binder_items(items, disclosure.overlay.as_deref(), &mut visible);
                }
                expansion_changed = disclosure.changed;
                if let Some(drop) = self
                    .window
                    .as_mut()
                    .and_then(|window| window.binder_drop.as_mut())
                {
                    drop.finish_hover(&self.project);
                }
            }
        });
        self.navigation_focus.targets.sidebar(&heading, false);
        if let Some(drop) = scapple_drop {
            drop.finish(self, ui);
        }
        if !self.binder_drag_hover.seen {
            self.binder_drag_hover.target = None;
        }
        if expansion_changed {
            self.edited();
        }
        match result {
            Some(SearchAction::Open(id)) => {
                self.search.result_focus = self.open_project_search_result(ui.ctx(), id);
            }
            Some(SearchAction::Reveal(id)) => {
                self.reveal_in_binder(id);
                ui.ctx().request_repaint();
            }
            None => {}
        }
        if let Some((id, modifiers)) = chose {
            self.select_binder_row(id, modifiers, &visible);
        }
        if let Some(action) = second
            && !(group_filtered
                && matches!(
                    action,
                    TreeAction::Move(..)
                        | TreeAction::MoveByKeyboard(..)
                        | TreeAction::ChangeIndent(..)
                ))
            && !matches!(&action, TreeAction::DropItems(_, target, placement, _)
            if other_group_filtered || (!matches!(placement, BinderDrop::Into)
                && outline_filtered.is_some_and(|group| {
                    scribbler::project_search::ancestor_path(&self.project, *target)
                        .is_some_and(|path| path.contains(&group))
                })))
        {
            self.apply_tree_action(action);
        }
        if let Some(action) = projection.and_then(|projection| projection.action) {
            use planning_binder::Action;
            match action {
                Action::Open(id) => self.open_planned_manuscript(id),
                Action::Link(ids, scope, column, plotline) => {
                    for id in ids {
                        self.link_binder_scene(scope, column, plotline, id);
                    }
                }
                Action::Move(scope, id, column, plotline) => {
                    self.move_binder_scene(scope, id, column, plotline);
                }
                Action::Promote(id) => {
                    self.move_planned_document_to_draft(id);
                }
                Action::Icon(id, icon) => self.apply_tree_action(TreeAction::Icon(id, icon)),
            }
        }
        if let Some(action) = maps_projection.and_then(|projection| projection.action) {
            match action {
                maps_binder::Action::Open(map) => self.maps_open(map),
                maps_binder::Action::ShowPin(map, pin) => self.maps_show_pin(map, pin),
                maps_binder::Action::Activate {
                    map,
                    pin,
                    link,
                    origin,
                } => {
                    self.maps_open_link(map, pin, link, Some(origin));
                }
            }
        }
        if self.opml_focused_editor.is_some() && ui_contains_keyboard_focus(ui) {
            self.opml_focused_editor = None;
            ui.ctx().request_repaint();
        }
    }

    fn select_binder_row(&mut self, id: Uuid, modifiers: Modifiers, visible: &[Uuid]) {
        for second in [false, true] {
            if self.editor_lock.group_selection_routes[usize::from(second)]
                == editor_lock::GroupSelectionRoute::None
            {
                self.board.clear_merge_selection(id, second);
            }
        }
        let revealed = self.binder_reveal_selection.take();
        self.opml_focused_editor = None;
        let diversion = self.editor_lock.open_non_group_in_other
            && self
                .project
                .get(id)
                .is_some_and(|item| item.children.is_empty() && item.kind == Kind::Text);
        let diverted = diversion.then(|| self.binder_diversion_target()).flatten();
        let requested = diverted.or_else(|| self.sidebar_binder_destination());
        let both = diverted.is_none() && self.sidebar_routes_to_both();
        let mut destination = None;
        if let Some(pane) = requested
            && !self.reveal_inside_locked_editor(id, pane)
        {
            destination = self.automatic_editor_target(
                pane,
                None,
                !both && !self.preferences.binder_selection_does_nothing,
            );
        }
        let prior_focus = self.active_secondary;
        let open_other =
            both && !self.reveal_inside_locked_editor(id, true) && !self.editor_lock.panes[1];
        if modifiers.is_none()
            && self.project.get(id).is_some_and(|item| item.kind == Kind::Text)
            && [destination, open_other.then_some(true)]
                .into_iter()
                .flatten()
                .any(|pane| {
                    self.planning_view.replaces_editor() || self.planning_view.shows_outline(pane)
                })
        {
            self.planning_view.open = false;
        }
        if open_other {
            self.open_in_pane(Some(id), true);
            self.active_secondary = prior_focus;
        }
        if destination != Some(false) || destination != requested {
            if let Some(destination) = destination {
                self.open_in_pane(Some(id), destination);
                self.active_secondary = prior_focus;
                if !both {
                    self.route_remembered_group_selection(id, destination);
                }
            }
            self.editor_lock.binder_target = destination.or(requested);
            if let Some(revealed) = revealed {
                self.detached_binder_selection = vec![revealed];
                self.detached_binder_anchor = Some(revealed);
            }
            self.select_detached_binder_row(id, modifiers, visible);
            return;
        }
        self.detached_binder_selection.clear();
        self.detached_binder_anchor = None;
        let anchor = revealed.or(self.binder_anchor).or(self.selected);
        let mut selection = if modifiers.command {
            if let Some(revealed) = revealed {
                vec![revealed]
            } else if self.binder_selection.is_empty() {
                self.selected.into_iter().collect()
            } else {
                self.binder_selection.clone()
            }
        } else {
            Vec::new()
        };
        if modifiers.shift
            && let Some(anchor) = anchor
            && let Some(start) = visible.iter().position(|candidate| *candidate == anchor)
            && let Some(end) = visible.iter().position(|candidate| *candidate == id)
        {
            selection = visible[start.min(end)..=start.max(end)].to_vec();
        } else if modifiers.command {
            if let Some(index) = selection.iter().position(|candidate| *candidate == id) {
                selection.remove(index);
            } else {
                selection.push(id);
            }
        }
        let primary = if modifiers.command && !modifiers.shift && !selection.contains(&id) {
            selection.last().copied().unwrap_or(id)
        } else {
            id
        };
        if selection.len() < 2 {
            selection.clear();
        }
        self.open_location(
            Some(pane_view::Location {
                primary,
                selection,
                ordinary_selection: false,
                content: None,
            }),
            false,
        );
        self.active_secondary = prior_focus;
        self.editor_lock.binder_target = Some(false);
        self.binder_anchor = if modifiers.shift {
            anchor.or(Some(id))
        } else {
            Some(primary)
        };
        if !both && self.binder_selection.is_empty() {
            self.route_remembered_group_selection(primary, false);
        }
    }

    fn select_detached_binder_row(&mut self, id: Uuid, modifiers: Modifiers, visible: &[Uuid]) {
        let anchor = self.detached_binder_anchor.unwrap_or(id);
        if modifiers.shift
            && let Some(start) = visible.iter().position(|candidate| *candidate == anchor)
            && let Some(end) = visible.iter().position(|candidate| *candidate == id)
        {
            self.detached_binder_selection = visible[start.min(end)..=start.max(end)].to_vec();
        } else if modifiers.command {
            let selection = &mut self.detached_binder_selection;
            if let Some(index) = selection.iter().position(|candidate| *candidate == id) {
                selection.remove(index);
            } else {
                selection.push(id);
            }
        } else {
            self.detached_binder_selection = vec![id];
        }
        self.detached_binder_anchor = Some(if modifiers.shift { anchor } else { id });
    }

    fn select_binder_subgroups(&mut self) {
        let Some(mut location) = self.pane_location(false) else {
            return;
        };
        if location.selection.is_empty() {
            location.selection.push(location.primary);
        }
        let (items, override_states) = self
            .binder_hoist
            .as_ref()
            .and_then(|(root, overlay)| {
                self.project
                    .get(*root)
                    .map(|item| (item.children.as_slice(), Some(overlay)))
            })
            .unwrap_or((&self.project.items, None));
        let selected = location.selection.iter().copied().collect();
        let open = |item: &Item| {
            override_states
                .and_then(|states| states.get(&item.id).copied())
                .unwrap_or(item.expanded)
        };
        let original_len = location.selection.len();
        collect_visible_subgroups(items, &selected, false, &open, &mut location.selection);
        if location.selection.len() > original_len {
            self.open_location(Some(location), false);
        }
    }

    fn select_binder_subdocuments(&mut self, selection: Vec<Uuid>) {
        let Some(&first) = selection.first() else {
            return;
        };
        let mut selected: HashSet<_> = selection.iter().copied().collect();
        for id in selection {
            if let Some(item) = self.project.get(id) {
                selected.extend(walk(&item.children).into_iter().map(|child| child.id));
            }
        }
        let selection: Vec<_> = walk(&self.project.items)
            .into_iter()
            .filter_map(|item| selected.contains(&item.id).then_some(item.id))
            .collect();
        self.opml_focused_editor = None;
        if self.detached_binder_selection.is_empty() {
            let primary = self
                .selected
                .filter(|id| selection.contains(id))
                .unwrap_or(first);
            self.open_location(
            Some(pane_view::Location {
                primary,
                selection,
                ordinary_selection: false,
                content: None,
            }),
            false,
        );
        } else {
            self.detached_binder_selection = selection;
        }
        self.binder_reveal_selection = None;
    }

    fn reveal_in_binder(&mut self, id: Uuid) {
        self.binder_hoist = None;
        self.reveal_binder_row(id, false);
    }

    fn reveal_draft(&mut self, draft: Uuid) {
        self.show_item_in_binder(draft, vec![draft]);
    }

    fn show_item_in_binder(&mut self, item: Uuid, reveal_path: Vec<Uuid>) {
        self.story_binder = Default::default();
        self.binder_visible = true;
        self.binder_slide_out_until = None;
        self.binder_hoist = None;
        self.show_binder_view();
        self.tree_reveal = Some((reveal_path, true));
        self.binder_reveal_selection = Some(item);
    }

    fn reveal_binder_row(&mut self, id: Uuid, focus: bool) {
        if self.story_binder.active()
            && !self.story_binder.items(&self.project, &self.project.items).iter().any(|item| item.id == id)
        {
            self.story_binder = Default::default();
        }
        if let Some(mut path) = scribbler::project_search::ancestor_path(&self.project, id) {
            self.binder_reveal_selection = None;
            path.push(id);
            self.tree_reveal = Some((path, focus));
            self.dismiss_project_search();
            self.open_in_pane(Some(id), false);
        }
    }

    fn reveal_reference_in_binder(
        &mut self,
        ctx: &egui::Context,
        owner: egui::ViewportId,
        target: Option<Uuid>,
    ) {
        let Some(id) = target else { return };
        let Some(mut path) = scribbler::project_search::ancestor_path(&self.project, id) else {
            return;
        };
        // Composition uses the project's main viewport, sharing its display and Space.
        let fullscreen = self.focus.as_ref().map_or_else(
            || {
                ctx.input(|input| {
                    input
                        .raw
                        .viewports
                        .get(&owner)
                        .and_then(|view| view.fullscreen)
                        .unwrap_or(false)
                })
            },
            |focus| focus.previous_fullscreen,
        );
        self.exit_focus_in(ctx, owner);
        if !self.binder_visible {
            if fullscreen {
                self.binder_slide_out_until = Some(ctx.input(|input| input.time) + 1.5);
            } else {
                self.binder_visible = true;
            }
        }
        if self
            .binder_hoist
            .as_ref()
            .is_some_and(|(root, _)| !path.contains(root))
        {
            self.binder_hoist = None;
        }
        if self.story_binder.active()
            && !self.story_binder.items(&self.project, &self.project.items).iter().any(|item| item.id == id)
        {
            self.story_binder = Default::default();
        }
        self.show_binder_view();
        path.push(id);
        self.tree_reveal = Some((path, false));
        self.binder_reveal_selection = Some(id);
        ctx.request_repaint_of(owner);
    }

    fn draw_binder(&mut self, ui: &mut egui::Ui) {
        use egui::emath::GuiRounding as _;

        let available = ui.available_rect_before_wrap();
        let max_width = (available.width() * 0.90).floor_ui();
        let min_width = 96.0_f32.min(max_width);
        let panel_id = Id::new(("project", ui.ctx().viewport_id()));
        let divider_id = panel_id.with("divider");
        let width_id = panel_id.with("manual width");
        let ctx = ui.ctx();
        let mut manual_width = ctx.data_mut(|data| data.get_persisted::<f32>(width_id));
        if ui.is_enabled()
            && let Some(divider) = ctx.read_response(divider_id)
            && (divider.dragged() || divider.drag_stopped())
            && let Some(pointer) = divider.interact_pointer_pos()
        {
            let width = (pointer.x - available.left()).clamp(min_width, max_width);
            manual_width = Some(width);
            ctx.data_mut(|data| data.insert_persisted(width_id, width));
        }
        let width = manual_width.map_or_else(
            || 230.0_f32.min((available.width() * 0.25).floor_ui()),
            |width| width.clamp(min_width, max_width),
        );
        let panel = egui::Panel::left(panel_id)
            .exact_size(width)
            .frame(
                egui::Frame::side_top_panel(ui.style())
                    .fill(ui.visuals().faint_bg_color)
                    .inner_margin((width / 2.0).min(10.0) as i8),
            )
            .resizable(false);
        let visible = self.binder_visible;
        let slide_out = self.binder_slide_out_until.is_some();
        let show_contents = |ui: &mut egui::Ui| {
            // Keep overflow from changing the panel width or drawing across the divider.
            let mut bounds = ui.available_rect_before_wrap();
            bounds.max.x = ui.clip_rect().right();
            let mut content = ui.new_child(egui::UiBuilder::new().id_salt("navigator"));
            content.set_clip_rect(ui.clip_rect().intersect(bounds));
            self.navigator(&mut content);
            if visible {
                self.navigation_focus
                    .remember(&content, navigation_focus::Pane::Sidebar);
            }
            self.forget_enclosing_group_focus_in(&content);
        };
        let response = if visible {
            Some(panel.show_inside(ui, show_contents))
        } else {
            // Animate to the current width, including after resizing the window while hidden.
            ui.data_mut(|data| data.remove::<egui::containers::panel::PanelState>(panel_id));
            panel.show_animated_inside(ui, slide_out, show_contents)
        };
        if let Some(panel) = &response {
            let rect = panel.response.rect;
            let edge = egui::Rect::from_min_max(rect.right_top(), rect.right_bottom());
            let grab_radius = ui.style().interaction.resize_grab_radius_side;
            // Keep divider drag handling clear of the Binder scrollbar.
            let divider = ui.interact(
                egui::Rect::from_min_max(edge.min, edge.max + egui::vec2(grab_radius, 0.0)),
                divider_id,
                egui::Sense::drag(),
            );
            if divider.hovered() || divider.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                let stroke = if divider.dragged() {
                    ui.visuals().widgets.active.fg_stroke
                } else {
                    ui.visuals().widgets.hovered.fg_stroke
                };
                ui.painter().vline(rect.right(), rect.y_range(), stroke);
            }
        }
        if self.binder_visible {
            return;
        }
        if let Some(until) = self.binder_slide_out_until {
            let now = ui.input(|input| input.time);
            if now >= until {
                if response.is_none_or(|response| !response.response.contains_pointer()) {
                    self.binder_slide_out_until = None;
                    ui.ctx().request_repaint();
                } else {
                    self.binder_slide_out_until = Some(now + 1.5);
                }
            }
            if let Some(until) = self.binder_slide_out_until {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(until - now));
            }
        }
    }

    fn binder_filing_menu(&mut self, ui: &mut egui::Ui) {
        let Some(primary) = self.binder_reveal_selection.or(self.selected) else {
            return;
        };
        let sources = self.binder_action_selection(&primary);
        if !sources.iter().any(|id| {
            self.project
                .get(*id)
                .is_some_and(|item| matches!(item.kind, Kind::Folder | Kind::Text))
        }) {
            return;
        }
        let locked_to_timeline = self.timeline_owned_selection(&sources);
        ui.menu_button(tr("File Items"), |ui| {
            for (label, copy) in [("Move To", false), ("Copy To", true)] {
                if !copy && locked_to_timeline {
                    let hint = tr("Use Move to Draft on the Timeline document.");
                    let response = ui.add_enabled(false, egui::Button::new(tr(label)));
                    toolbar_icons::describe(&response, hint);
                    response.on_disabled_hover_text(hint);
                    continue;
                }
                if let Some(destination) = ui
                    .menu_button(tr(label), |ui| filing_destinations(ui, &self.project.items))
                    .inner
                    .flatten()
                {
                    ui.close();
                    self.file_binder_selection(destination, copy);
                }
            }
            if !locked_to_timeline
                && let Some(destination) = self.last_binder_move
                && let Some(item) = self.project.get(destination)
                && ui.button(tr("Move to {name} again").replace("{name}", &item.title)).clicked()
            {
                ui.close();
                self.file_binder_selection(destination, false);
            }
        });
    }

    fn file_binder_selection(&mut self, parent: Uuid, copy: bool) {
        let Some(primary) = self.binder_reveal_selection.or(self.selected) else {
            return;
        };
        let ids: Vec<_> = self
            .binder_action_selection(&primary)
            .into_iter()
            .filter(|id| {
                self.project
                    .get(*id)
                    .is_some_and(|item| matches!(item.kind, Kind::Folder | Kind::Text))
            })
            .collect();
        if !copy && self.timeline_owned_selection(&ids) {
            return;
        }
        let filed = if copy {
            self.project.copy_into(&ids, parent, None)
        } else if self.project.file_items(&ids, parent) {
            self.last_binder_move = Some(parent);
            Some(ids)
        } else {
            None
        };
        if let Some(selection) = filed
            && let Some(&primary) = selection.first()
        {
            self.reveal_in_binder(primary);
            self.binder_anchor = Some(primary);
            if selection.len() > 1 {
                self.binder_selection = selection;
            }
            self.edited();
        } else {
            self.problem = Some(tr("The selected items cannot be filed at that destination.").into());
        }
    }

    fn timeline_owned_selection(&self, ids: &[Uuid]) -> bool {
        ids.iter().any(|&id| self.project.owns_timeline_document(id))
    }

    fn binder_action_selection(&self, id: &Uuid) -> Vec<Uuid> {
        if self.binder_reveal_selection == Some(*id) {
            vec![*id]
        } else if self.detached_binder_selection.contains(id) {
            self.detached_binder_selection.clone()
        } else if self.binder_selection.contains(id) {
            self.binder_selection.clone()
        } else {
            vec![*id]
        }
    }

    fn open_binder_reference_selection(&mut self, focused: Uuid) {
        let selection = if self.binder_reveal_selection == Some(focused) {
            std::slice::from_ref(&focused)
        } else if self.detached_binder_selection.contains(&focused) {
            &self.detached_binder_selection
        } else if self.binder_selection.contains(&focused) {
            &self.binder_selection
        } else {
            std::slice::from_ref(&focused)
        };
        let (items, overlay) = match &mut self.binder_hoist {
            Some((root, overlay)) => {
                let Some(item) = self.project.get(*root) else {
                    return;
                };
                (item.children.as_slice(), Some(overlay))
            }
            None => (self.project.items.as_slice(), None),
        };
        let disclosure = BinderDisclosure {
            overlay,
            changed: false,
        };
        let mut visible = Vec::new();
        visible_binder_items(items, disclosure.overlay.as_deref(), &mut visible);
        visible.retain(|id| selection.contains(id));
        if !self.reference_panels.open(&self.project, &visible) {
            beep();
        }
    }

    fn apply_tree_action(&mut self, action: TreeAction) {
        match action {
            TreeAction::Rename(id, title) => {
                if let Some(item) = self.project.get_mut(id)
                    && matches!(item.kind, Kind::Text | Kind::Folder)
                    && item.title != title
                {
                    item.title = title;
                    item.mark_modified();
                    self.edited();
                }
            }
            TreeAction::CreateChild(parent) => {
                if self.filtered_single_outline(self.active_secondary).is_some()
                    || !self.project.get(parent).is_some_and(binder_accepts_new_child)
                    || self.project.duplicate_selection_contains_trash(&[parent])
                {
                    return;
                }
                let id = self.project.add_text_child_from_template(
                    parent,
                    "Untitled Text",
                    NewDocument::Inherit,
                );
                if let Some(id) = id {
                    self.reveal_binder_row(id, true);
                    self.edited();
                }
            }

            TreeAction::JumpBinderGroup(source, direction) => {
                let (items, overlay) = match &self.binder_hoist {
                    Some((id, overlay)) => {
                        let Some(item) = self.project.get(*id) else {
                            return;
                        };
                        (item.children.as_slice(), Some(overlay))
                    }
                    None => (self.project.items.as_slice(), None),
                };
                let mut visible = Vec::new();
                visible_binder_items(items, overlay, &mut visible);
                if let Some(target) = outline_group_jump::destination(
                    &self.project,
                    visible.iter().copied(),
                    source,
                    direction,
                    self.preferences.treat_text_parents_as_folders,
                ) && let Some(mut path) =
                    scribbler::project_search::ancestor_path(&self.project, target)
                {
                    self.select_binder_row(target, Modifiers::NONE, &visible);
                    path.push(target);
                    self.tree_reveal = Some((path, true));
                }
            }
            TreeAction::SetExpansion(target, expanded) => {
                let (root, overlay) = self
                    .binder_hoist
                    .as_mut()
                    .map_or((None, None), |(id, overlay)| (Some(*id), Some(overlay)));
                let mut disclosure = BinderDisclosure {
                    overlay,
                    changed: false,
                };
                if let Some(id) = target {
                    if let Some(item) = self.project.get_mut(id) {
                        disclosure.set_branch(std::slice::from_mut(item), expanded);
                    }
                } else if let Some(id) = root {
                    if let Some(item) = self.project.get_mut(id) {
                        disclosure.set_branch(&mut item.children, expanded);
                    }
                } else {
                    disclosure.set_branch(&mut self.project.items, expanded);
                }
                if disclosure.changed {
                    self.edited();
                }
            }
            TreeAction::NavigateDisclosure(id, expand, recursive) => {
                if recursive {
                    self.apply_tree_action(TreeAction::SetExpansion(Some(id), expand));
                } else if let Some(item) = self.project.get_mut(id) {
                    let mut disclosure = BinderDisclosure {
                        overlay: self.binder_hoist.as_mut().map(|(_, overlay)| overlay),
                        changed: false,
                    };
                    if !item.children.is_empty() && disclosure.open(item) != expand {
                        disclosure.set(item, expand);
                        if disclosure.changed {
                            self.edited();
                        }
                    } else if !expand
                        && let Some(parent) =
                            scribbler::project_search::ancestor_path(&self.project, id)
                                .and_then(|path| path.last().copied())
                    {
                        self.reveal_binder_row(parent, true);
                    }
                }
            }
            TreeAction::CollapseBelow(id) => {
                let selected = if self.binder_selection.contains(&id) {
                    &self.binder_selection
                } else {
                    std::slice::from_ref(&id)
                };
                let hoisted = self.binder_hoist.as_ref().map(|(root, _)| *root);
                let shallowest = selected
                    .iter()
                    .filter_map(|id| scribbler::project_search::ancestor_path(&self.project, *id))
                    .filter(|path| hoisted.is_none_or(|root| path.contains(&root)))
                    .min_by_key(Vec::len);
                if let Some(path) = shallowest {
                    let (root, overlay) = self
                        .binder_hoist
                        .as_mut()
                        .map_or((None, None), |(id, overlay)| (Some(*id), Some(overlay)));
                    let mut disclosure = BinderDisclosure {
                        overlay,
                        changed: false,
                    };
                    if let Some(root) = root {
                        if let Some(depth) = path.iter().position(|id| *id == root)
                            && let Some(group) = self.project.get_mut(root)
                        {
                            disclosure.collapse_below(&mut group.children, path.len() - depth - 1);
                        }
                    } else {
                        disclosure.collapse_below(&mut self.project.items, path.len());
                    }
                    if disclosure.changed {
                        self.edited();
                    }
                }
            }
            TreeAction::ToggleBinderSeparator(id) => {
                if let Some(item) = self.project.get_mut(id)
                    && matches!(item.kind, Kind::Folder | Kind::Text)
                {
                    item.binder_separator = !item.binder_separator;
                    item.mark_modified();
                    self.edited();
                }
            }
            TreeAction::Duplicate(id, with_children) => {
                self.request_document_duplication(
                    self.binder_duplicate_selection(Some(id)),
                    with_children,
                    document_duplicate::Origin::Binder,
                );
            }
            TreeAction::OpenFirst(id) => self.open_in_pane(Some(id), false),
            TreeAction::BinderRouting(route) => self.set_binder_routing(route),
            TreeAction::OpenSecond(id) => self.open_in_pane(Some(id), true),
            TreeAction::OpenOtherEditor(id) => {
                let writing_pane = self.active_secondary;
                self.open_in_pane(Some(id), !writing_pane);
                self.active_secondary = writing_pane;
            }
            TreeAction::OpenInCopyholder(id) => self.queue_binder_copyholder(id),
            TreeAction::Reference(id) => {
                self.reference_panels.open(&self.project, &[id]);
            }
            TreeAction::ReferenceSelection(id) => self.open_binder_reference_selection(id),
            TreeAction::Icon(id, icon) => {
                if let Some(item) = self.project.get_mut(id)
                    && item.icon != icon
                {
                    item.icon = icon;
                    item.mark_modified();
                    self.edited();
                }
            }

            action @ (TreeAction::Move(id, offset) | TreeAction::MoveByKeyboard(id, offset)) => {
                let ids = self.binder_action_selection(&id);
                if self.timeline_owned_selection(&ids) {
                    return;
                }
                let moved = if offset == -1 {
                    if let Some(reorder) = self.project.move_up(&ids) {
                        self.binder_undo.push(ProjectEdit::MoveUp(reorder));
                        self.binder_redo.clear();
                        true
                    } else {
                        false
                    }
                } else {
                    self.project.move_by(&ids, offset)
                };
                if moved {
                    if matches!(action, TreeAction::MoveByKeyboard(..)) {
                        let mut disclosure = BinderDisclosure {
                            overlay: self.binder_hoist.as_mut().map(|(_, overlay)| overlay),
                            changed: false,
                        };
                        for id in ids {
                            if let Some(item) = self.project.get_mut(id)
                                && !item.children.is_empty()
                            {
                                disclosure.set(item, false);
                            }
                        }
                    }
                    self.edited();
                }
            }
            TreeAction::BinderHistory { redo } => {
                self.replay_binder_history(redo);
            }
            TreeAction::ChangeIndent(id, indent) => {
                let ids = self.binder_action_selection(&id);
                if self.timeline_owned_selection(&ids) {
                    return;
                }
                let moved = if indent {
                    self.project.indent_items(&ids)
                } else {
                    self.project.outdent_items(&ids)
                };
                if moved {
                    if let Some(mut path) =
                        scribbler::project_search::ancestor_path(&self.project, id)
                    {
                        if self
                            .binder_hoist
                            .as_ref()
                            .is_some_and(|(root, _)| !path.contains(root))
                        {
                            self.binder_hoist = None;
                        }
                        path.push(id);
                        self.tree_reveal = Some((path, true));
                    }
                    self.edited();
                }
            }
            TreeAction::DropItems(ids, target, placement, copy) => {
                if !copy && self.timeline_owned_selection(&ids) {
                    return;
                }
                let filed = if copy {
                    match placement {
                        BinderDrop::Into => self.project.copy_into(&ids, target, None),
                        BinderDrop::Before => self.project.copy_beside(&ids, target, false),
                        BinderDrop::After => self.project.copy_beside(&ids, target, true),
                    }
                } else {
                    let moved = match placement {
                        BinderDrop::Into => self.project.file_items(&ids, target),
                        BinderDrop::Before => self.project.file_items_beside(&ids, target, false),
                        BinderDrop::After => self.project.file_items_beside(&ids, target, true),
                    };
                    moved.then_some(ids)
                };
                if let Some(ids) = filed
                    && let Some(&primary) = ids.first()
                {
                    self.finish_binder_drop(primary, ids);
                    self.edited();
                }
            }
            TreeAction::Trash(id) => {
                if self.project.trash(&self.binder_action_selection(&id)) {
                    self.edited();
                    let trash = self
                        .project
                        .items
                        .iter()
                        .find(|item| item.kind == Kind::Trash)
                        .map(|item| item.id);
                    self.open_in_pane(trash, false);
                }
            }
            TreeAction::Group(id) => {
                self.group_prompt =
                    Some(GroupPrompt::new(self.binder_action_selection(&id), false));
            }
            TreeAction::Ungroup(id) => {
                if self.binder_action_selection(&id).len() == 1 && self.project.ungroup(id) {
                    self.edited();
                }
            }
            TreeAction::ExportWord(id) => {
                self.docx_export_prompt =
                    Some(DocxExportPrompt::new(self.binder_action_selection(&id)));
            }
            TreeAction::EmptyTrash => self.confirm_trash = Some(TrashPrompt::All),
            TreeAction::PurgeTrash(id) => {
                self.confirm_trash = Some(TrashPrompt::Selected(self.binder_action_selection(&id)));
            }
        }
    }

    fn commit_reference_title(&mut self, id: Uuid, title: String) {
        let Some(item) = self.project.get_mut(id).filter(|item| item.title != title) else {
            return;
        };
        let before = std::mem::replace(&mut item.title, title);
        self.binder_undo.push(ProjectEdit::Title {
            id,
            before,
            after: item.title.clone(),
        });
        self.binder_redo.clear();
        item.mark_modified();
        self.edited();
    }

    fn binder_history_entry(&self, redo: bool) -> Option<&ProjectEdit> {
        if redo {
            self.binder_redo.last()
        } else {
            self.binder_undo.last()
        }
    }

    fn can_replay_binder_history(&self, redo: bool) -> bool {
        self.binder_history_entry(redo)
            .is_some_and(|entry| entry.can_apply(&self.project, redo))
    }

    fn replay_binder_history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.binder_redo, &mut self.binder_undo)
        } else {
            (&mut self.binder_undo, &mut self.binder_redo)
        };
        if let Some(entry) = from.pop_if(|entry| entry.apply(&mut self.project, redo)) {
            let refresh_search = matches!(
                &entry,
                ProjectEdit::CompileInclusion(_) | ProjectEdit::Replace(_) | ProjectEdit::StoryReference(_)
            );
            to.push(entry);
            if refresh_search {
                self.refresh_project_search(true);
            }
            self.edited();
        }
    }

    fn clear_binder_history(&mut self) {
        self.binder_undo.clear();
        self.binder_redo.clear();
    }

    fn copy_cross_project_binder_drop(
        &mut self,
        source: &Project,
        ids: &[Uuid],
        target: CrossProjectBinderTarget,
    ) -> bool {
        let copied = match self
            .project
            .copy_cross_project_binder_drop(source, ids, target)
        {
            Ok(copied) => copied,
            Err(CrossProjectBinderCopyError::ResearchMediaInDraft) => {
                if !self.preferences.suppress_draft_media_warning {
                    self.draft_media_warning = Some(false);
                }
                return false;
            }
            Err(CrossProjectBinderCopyError::InvalidTargetOrSelection) => return false,
        };
        let Some(&primary) = copied.first() else {
            return false;
        };
        self.clear_binder_history();
        self.open_location(
            Some(pane_view::Location {
                ordinary_selection: false,
                content: None,
                primary,
                selection: if copied.len() > 1 { copied } else { Vec::new() },
            }),
            false,
        );
        self.opml_focused_editor = None;
        if let Some(mut path) = scribbler::project_search::ancestor_path(&self.project, primary) {
            path.push(primary);
            self.tree_reveal = Some((path, true));
        }
        self.edited();
        true
    }

    fn finish_binder_drop(&mut self, primary: Uuid, ids: Vec<Uuid>) {
        let opened = std::mem::take(&mut self.binder_drag_hover.open);
        if self.preferences.collapse_binder_after_drop {
            self.open_in_pane(Some(primary), false);
            self.tree_reveal = None;
        } else {
            let mut disclosure = BinderDisclosure {
                overlay: self.binder_hoist.as_mut().map(|(_, states)| states),
                changed: false,
            };
            for id in opened {
                if let Some(item) = self.project.get_mut(id) {
                    disclosure.set(item, true);
                }
            }
            self.reveal_binder_row(primary, false);
        }
        self.binder_anchor = Some(primary);
        if ids.len() > 1 {
            self.binder_selection = ids;
        }
    }

    fn pane_location(&self, second: bool) -> Option<pane_view::Location> {
        if let Some(location) = self.collection_location(second) {
            return Some(location);
        }
        let content = &self.selection_content[usize::from(second)];
        let primary = if second { self.secondary } else { self.selected }?;
        let ordinary_selection = matches!(content, Some(selection_content::Content::Ordinary(_)));
        let selection = match content {
            Some(selection_content::Content::Ordinary(items)) => items.clone(),
            Some(selection_content::Content::Combined(items)) if second => items.clone(),
            _ if !second => self.binder_selection.clone(),
            _ => Vec::new(),
        };
        Some(pane_view::Location {
            primary,
            selection,
            ordinary_selection,
            content: None,
        })
    }

    fn open_in_pane(&mut self, target: Option<Uuid>, second: bool) {
        self.open_location(
            target.map(|primary| pane_view::Location {
                ordinary_selection: false,
                content: None,
                primary,
                selection: Vec::new(),
            }),
            second,
        );
    }

    fn with_preserved_binder_selection(&mut self, operation: impl FnOnce(&mut Self)) {
        let (anchor, selection) = if self.detached_binder_selection.is_empty() {
            let anchor = self
                .binder_reveal_selection
                .or(self.binder_anchor)
                .or(self.selected);
            let selection = if self.binder_selection.is_empty() {
                anchor
                    .into_iter()
                    .filter(|id| self.project.get(*id).is_some())
                    .collect()
            } else {
                self.binder_selection.clone()
            };
            (anchor, selection)
        } else {
            (
                self.detached_binder_anchor,
                self.detached_binder_selection.clone(),
            )
        };
        operation(self);
        self.detached_binder_anchor = anchor;
        self.detached_binder_selection = selection;
        if !self.detached_binder_selection.is_empty() {
            self.editor_lock.binder_target = Some(false);
        }
    }

    fn pane_history_location(&self, second: bool) -> Option<pane_view::Location> {
        let mut location = self.pane_location(second)?;
        if let Some(content) = self.selection_content[usize::from(second)]
            .as_ref()
            .filter(|content| !matches!(content, selection_content::Content::Ordinary(_)))
        {
            location.content = Some(content.clone());
        }
        Some(location)
    }

    fn open_location(&mut self, target: Option<pane_view::Location>, second: bool) {
        self.copyholders.clear_editor_snapshot(second);
        let current = self.pane_location(second);
        if target != current {
            let current = self.pane_history_location(second);
            let history = &mut self.histories[usize::from(second)];
            history.preserve_binder_selection = false;
            history.record(current);
            self.set_pane_location(target, second);
        } else if let Some(location) =
            target.as_ref().filter(|location| self.is_collection(location.primary))
        {
            self.set_pane_location(Some(location.clone()), second);
        } else if !target.is_some_and(|target| target.ordinary_selection)
            && self.selection_content[usize::from(second)].take().is_some()
        {
            self.scrivenings_sessions[usize::from(second)] = Default::default();
        }
    }

    fn set_pane_location(&mut self, mut target: Option<pane_view::Location>, second: bool) {
        let content = target.as_mut().and_then(|location| location.content.take());
        self.copyholders.clear_editor_snapshot(second);
        if target != self.pane_location(second) {
            self.leave_text_view_for(target.as_ref(), second);
            self.search_highlights.revisit(second);
            let pane = usize::from(second);
            self.editor_lock.panes[pane] = false;
            self.editor_lock.scrivenings_jump[pane] = None;
            self.enclosing_group_caret[pane] = None;
            if !second {
                self.editor_lock.binder_target = None;
                self.detached_binder_selection.clear();
                self.detached_binder_anchor = None;
            }
        }
        let forced = self.selection_content[usize::from(second)].take().is_some();
        self.prepare_collection_location(target.as_ref(), second);
        let primary = target.as_ref().map(|location| location.primary);
        let previous = if second {
            self.secondary
        } else {
            self.selected
        };
        if previous != primary || forced {
            self.scrivenings_sessions[usize::from(second)] = Default::default();
            self.media_viewer.leave_pane(second);
        }
        let ordered_selection = target.as_ref()
            .filter(|location| location.ordinary_selection)
            .map(|location| location.selection.clone());
        if second {
            #[cfg(target_os = "macos")]
            {
                self.closed_split_history = None;
            }
            self.secondary = primary;
            if let Some(location) = target.filter(|location| {
                location.selection.len() > 1 && !self.is_collection(location.primary)
            }) {
                self.selection_content[1] =
                    Some(selection_content::Content::Combined(location.selection));
            }
        } else {
            self.selected = primary;
            if primary.is_some_and(|id| self.is_collection(id)) {
                self.binder_selection.clear();
                self.binder_anchor = None;
            } else {
                self.binder_selection = target.map_or_else(Vec::new, |location| location.selection);
                self.binder_anchor = primary;
            }
            self.find.clear_match();
        }
        if let Some(items) = ordered_selection {
            self.selection_content[usize::from(second)] =
                Some(selection_content::Content::Ordinary(items));
        }
        if let Some(content) = content {
            self.selection_content[usize::from(second)] = Some(content);
        }
        self.active_secondary = second;
    }

    fn split_control(&mut self, ui: &mut egui::Ui) -> Option<Id> {
        let split = self.secondary.is_some();
        let button = if toolbar_uses_native_menus(ui.ctx()) {
            toolbar_icon(
                ui,
                ToolbarIcon::Split,
                if split { "Close Split" } else { "Split Editor" },
                Some(split),
            )
        } else {
            ui.selectable_label(split, tr("Split"))
        };
        if !button.clicked() {
            return None;
        }

        #[cfg(target_os = "macos")]
        let preserve_typing = if !self.stacked && !self.link_selection {
            let second = self.secondary.is_some();
            let item = if second {
                self.secondary
            } else {
                self.selected
            };
            item.filter(|item| {
                let body = Id::new(("body", *item, second));
                ui.memory(|memory| memory.has_focus(body))
            })
            .map(|item| (item, second))
        } else {
            None
        };

        let body_focus;
        #[cfg(not(target_os = "macos"))]
        {
            body_focus = None;
        }
        if self.secondary.is_some() {
            #[cfg(target_os = "macos")]
            let mut closed_history = None;
            #[cfg(target_os = "macos")]
            {
                body_focus = if !self.stacked
                    && !self.link_selection
                    && let Some((item, true)) = preserve_typing
                    && self.secondary == Some(item)
                {
                    let left = self.pane_history_location(false);
                    self.histories[0].record(left);
                    closed_history = Some(std::mem::take(&mut self.histories[0]));
                    self.histories[0] = std::mem::take(&mut self.histories[1]);
                    self.set_pane_location(self.pane_history_location(true), false);
                    self.editor_lock.panes[0] = self.editor_lock.panes[1];
                    let source = Id::new(("body", item, true));
                    let destination = Id::new(("body", item, false));
                    if let Some(state) = egui::text_edit::TextEditState::load(ui.ctx(), source) {
                        let mut moved = egui::text_edit::TextEditState::default();
                        moved.set_undoer(state.undoer());
                        moved.cursor = state.cursor;
                        moved.store(ui.ctx(), destination);
                    }
                    Some(destination)
                } else {
                    None
                };
            }
            self.close_split();
            #[cfg(target_os = "macos")]
            {
                self.closed_split_history = closed_history;
            }
        } else {
            #[cfg(target_os = "macos")]
            let closed_history = self.closed_split_history.take();
            self.secondary_cards = self.cards;
            self.prefer_document_for_text_groups[1] = self.prefer_document_for_text_groups[0];
            self.open_in_pane(self.selected, true);
            #[cfg(target_os = "macos")]
            {
                if !self.stacked
                    && let Some(history) = closed_history
                {
                    self.histories[1] = history;
                }
                body_focus = if !self.stacked
                    && let Some((item, false)) = preserve_typing
                    && self.selected == Some(item)
                {
                    self.active_secondary = false;
                    Some(Id::new(("body", item, false)))
                } else {
                    None
                };
            }
        }
        body_focus
    }

    fn close_split(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.closed_split_history = None;
        }
        self.collections.panes[1] = None;
        self.board.close_split();
        self.media_viewer.leave_pane(true);
        self.copyholders.discard_secondary();
        self.secondary = None;
        self.planning_view.close_other_editor();
        self.active_secondary = false;
        self.inspector_pane = None;
        self.editor_lock.panes[1] = false;
        if self.editor_lock.binder_target == Some(true) {
            self.editor_lock.binder_target = None;
            self.detached_binder_selection.clear();
            self.detached_binder_anchor = None;
        }
        self.editor_lock.scrivenings_jump[1] = None;
        self.enclosing_group_caret[1] = None;
        self.histories[1] = Default::default();
        self.continuous[1] = false;
        self.explicit_text_view[1] = None;
        self.selection_content[1] = None;
        self.prefer_document_for_text_groups[1] = false;
        self.link_selection = false;
    }

    fn step_pane_history(&mut self, second: bool, forward: bool) {
        let current = self.pane_history_location(second);
        let project = &self.project;
        if let Some(target) = self.histories[usize::from(second)].step(current, forward, |id| {
            project.get(id).is_some() || collection_editor::is_collection(project, id)
        }) {
            self.show_pane_history_location(target, second);
        }
    }

    fn show_pane_history_location(&mut self, target: pane_view::Location, second: bool) {
        if !second && self.histories[0].preserve_binder_selection {
            self.with_preserved_binder_selection(|workspace| {
                workspace.set_pane_location(Some(target), false);
            });
        } else {
            self.set_pane_location(Some(target), second);
        }
    }

    fn active_pane_history_shortcuts(&mut self, ctx: &egui::Context) {
        let forward = ctx.input_mut(|input| {
            let mut forward = None;
            input.events.retain(|event| {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                    && modifiers.matches_exact(Modifiers::COMMAND)
                {
                    match key {
                        Key::OpenBracket => forward.get_or_insert(false),
                        Key::CloseBracket => forward.get_or_insert(true),
                        _ => return true,
                    };
                    return false;
                }
                true
            });
            forward
        });
        if let Some(forward) = forward {
            self.navigate_history(ctx, self.copyholders.navigation_focus(ctx), forward, false);
        }
    }

    fn navigate_history(
        &mut self,
        ctx: &egui::Context,
        copyholder: Option<bool>,
        forward: bool,
        from_menu: bool,
    ) {
        if let Some(second) = copyholder {
            if let Some(focus) = self.copyholders.step_history(&self.project, second, forward) {
                if from_menu {
                    self.navigation_focus.restore_after_layout(focus);
                } else {
                    ctx.memory_mut(|memory| memory.request_focus(focus));
                    ctx.request_repaint();
                }
            }
            return;
        }
        let second = self.active_secondary;
        let had_body_focus = self.pane_location(second).is_some_and(|location| {
            let body = Id::new(("body", location.primary, second));
            ctx.memory(|memory| memory.has_focus(body))
                || (from_menu && self.navigation_focus.editor_focus_for_menu() == Some(body))
        });
        self.step_pane_history(second, forward);
        if had_body_focus
            && let Some(location) = self.pane_location(second)
            && self
                .project
                .get(location.primary)
                .is_some_and(|item| item.kind == Kind::Text)
        {
            let body = Id::new(("body", location.primary, second));
            if from_menu {
                self.navigation_focus.restore_after_layout(body);
            } else {
                ctx.memory_mut(|memory| memory.request_focus(body));
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn other_pane_history_shortcuts(&mut self, ui: &egui::Ui, secondary: bool) {
        if self.secondary.is_none()
            || self.stacked
            || self.link_selection
            || !ui_contains_keyboard_focus(ui)
        {
            return;
        }

        let mut steps = Vec::new();
        ui.input_mut(|input| {
            input.events.retain(|event| {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                    && modifiers.alt
                    && modifiers.command
                    && !modifiers.shift
                    && !modifiers.ctrl
                {
                    match key {
                        Key::OpenBracket => steps.push(false),
                        Key::CloseBracket => steps.push(true),
                        _ => return true,
                    }
                    return false;
                }
                true
            });
        });
        let focused_pane = self.active_secondary;
        if !steps.is_empty() {
            for forward in steps {
                self.step_pane_history(!secondary, forward);
            }
            self.active_secondary = focused_pane;
            ui.ctx().request_repaint();
        }
    }

    fn pane_navigation(&mut self, ui: &mut egui::Ui, second: bool) -> bool {
        let has_source = self.has_outline_source(second);
        let header_id = ui.make_persistent_id(("editor header", second));
        let header = egui::Frame::new()
            .fill(if self.editor_lock.panes[usize::from(second)] {
                editor_lock::lock_shade(ui.visuals().dark_mode)
            } else {
                Color32::TRANSPARENT
            })
            .show(ui, |ui| {
                if self.secondary.is_none()
                    && !has_source
                    && !self.editor_lock.panes[usize::from(second)]
                    && self.inspector_pane != Some(second)
                {
                    // Keep the pane's drop and focus target in a thin strip.
                    let size = egui::vec2(ui.available_width(), 8.0);
                    let (bounds, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    let hit = ui.interact(
                        bounds,
                        header_id,
                        egui::Sense::click(),
                    );
                    return (hit, false);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), ui.spacing().interact_size.y));
                    let mut bounds = ui.available_rect_before_wrap();
                    bounds.max.y = bounds.min.y + ui.spacing().interact_size.y;
                    let hit = ui.interact(
                        bounds,
                        header_id,
                        egui::Sense::click(),
                    );
                    let timeline = has_source && self.workspace_outline_source(ui, second);
                    self.outline_container_picker(ui, second);
                    if self.secondary.is_some() && self.active_secondary == second {
                        ui.weak(tr("Active")).on_hover_text(tr("Active Editor"));
                    }
                    if self.editor_lock.panes[usize::from(second)] {
                        ui.add(
                            egui::Label::new(
                                RichText::new("🔒").color(ui.visuals().text_color()),
                            )
                            .selectable(false),
                        )
                        .on_hover_text(tr("Editor locked in place"));
                    }
                    if self.inspector_pane == Some(second)
                        && ui
                            .button(RichText::new("i").color(Color32::GRAY))
                            .on_hover_text(tr("Unlock Inspector from Editor"))
                            .clicked()
                    {
                        self.toggle_inspector_binding(second);
                    }
                    (hit, timeline)
                }).inner
            });
        let (hit, timeline) = header.inner;
        self.navigation_focus.targets.editor(hit.id, second);
        if hit.has_focus() {
            ui.painter().rect_stroke(
                header.response.rect, 3.0, ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
        if self.secondary.is_some() && self.binder_target_indicator(second) {
            let rect = header.response.rect;
            ui.painter().hline(
                rect.x_range(),
                rect.bottom(),
                egui::Stroke::new(1.0_f32, ACCENT),
            );
        }
        hit.context_menu(|ui| {
            self.snapshot_document_menu(ui, second);
            self.editor_lock_menu(ui, second);
        });
        if let Some((drag, compare)) =
            snapshot_comparison::SnapshotDrag::released(&hit, &self.project)
        {
            self.open_main_snapshot(drag.owner, drag.version, compare, second);
        }
        if egui::DragAndDrop::has_payload_of_type::<BinderDrag>(ui.ctx())
            && let Some(payload) = hit.dnd_release_payload::<BinderDrag>()
            && payload.source == ui.ctx().viewport_id()
            && let Some(&id) = payload.ids.first()
        {
            self.open_editor_header_drop(id, second);
        }
        self.record_split_header_drop(ui, &header.response, second);
        self.copyholders.editor_header(
            ui,
            header.response.rect,
            second,
            self.secondary.is_some(),
            self.stacked,
        );
        timeline
    }

    fn split_shortcut(ui: &egui::Ui, body: Id) -> Option<bool> {
        if !ui.is_enabled()
            || style_selection::active(ui.ctx(), body)
            || !ui.memory(|memory| memory.has_focus(body))
        {
            return None;
        }
        let modifiers = Modifiers::COMMAND | Modifiers::ALT;
        if script_view::consume_exact(ui, modifiers | Modifiers::SHIFT, Key::K) {
            Some(true)
        } else if script_view::consume_exact(ui, modifiers, Key::K) {
            Some(false)
        } else {
            None
        }
    }

    fn split_menu_has_body_focus(ui: &egui::Ui, body: Id) -> bool {
        ui.memory(|memory| memory.has_focus(body))
            || ui.data(|data| {
                data.get_temp::<bool>(body.with("split menu focus"))
                    .unwrap_or(false)
            })
    }

    fn remember_split_menu_focus(ui: &egui::Ui, body: Id, menu: &egui::InnerResponse<Option<()>>) {
        let opened_from_body = menu.response.is_pointer_button_down_on()
            && ui.memory(|memory| memory.has_focus(body) || memory.had_focus_last_frame(body));
        let keep =
            opened_from_body || (menu.inner.is_some() && Self::split_menu_has_body_focus(ui, body));
        ui.data_mut(|data| {
            if keep {
                data.insert_temp(body.with("split menu focus"), true);
            } else {
                data.remove::<bool>(body.with("split menu focus"));
            }
        });
    }

    fn split_selection(&self, ui: &egui::Ui, id: Uuid, body: Id) -> Option<std::ops::Range<usize>> {
        let item = self.project.get(id)?;
        if style_selection::active(ui.ctx(), body) {
            return None;
        }
        rich_view::cursor_bytes(ui.ctx(), body, &item.text)
    }

    fn split_document(
        &mut self,
        ui: &egui::Ui,
        id: Uuid,
        selection: std::ops::Range<usize>,
        use_title: bool,
    ) -> Option<(Uuid, usize)> {
        let title_selection_end = if use_title {
            selection.end.checked_sub(selection.start)?
        } else {
            0
        };
        let next = self.project.split_text(id, selection, use_title)?;
        self.compile_settings.copy_item_layouts(id, next);
        self.clear_binder_history();
        self.clear_note_history(ui.ctx());
        for session in &mut self.scrivenings_sessions {
            session.history = Default::default();
        }
        self.shared_text_history = Default::default();
        self.script_view.clear_edit_history();
        self.find.regex_undo = Default::default();
        self.find.clear_match();
        for item in walk(&self.project.items) {
            self.rich_editor.clear_document_history(item.id);
            let editors = [false, true]
                .map(|secondary| scrivenings::body_id(item.id, secondary))
                .into_iter()
                .chain(self.reference_panels.editor_body_ids(item.id))
                .chain(self.copyholders.editor_body_ids(item.id));
            for editor in editors {
                if let Some(mut state) = TextEdit::load_state(ui.ctx(), editor) {
                    state.clear_undoer();
                    state.store(ui.ctx(), editor);
                }
            }
        }
        self.edited();
        Some((next, title_selection_end))
    }

    fn open_split_document(
        &mut self,
        ui: &egui::Ui,
        next: Uuid,
        secondary: bool,
        use_title: bool,
        title_selection_end: usize,
    ) {
        self.open_in_pane(Some(next), secondary);
        if use_title && let Some(item) = self.project.get(next) {
            find_view::select_and_scroll(
                ui.ctx(),
                scrivenings::body_id(next, secondary),
                &item.text,
                0..title_selection_end,
                true,
            );
            ui.ctx().request_repaint();
        }
    }

    fn text_structure_shortcuts(&mut self, ui: &mut egui::Ui, id: Uuid, secondary: bool) -> bool {
        let widget = scrivenings::body_id(id, secondary);
        let shortcut = Self::split_shortcut(ui, widget);
        if let Some(use_title) = shortcut
            && let Some(selection) = self.split_selection(ui, id, widget)
            && let Some((next, title_selection_end)) =
                self.split_document(ui, id, selection, use_title)
        {
            self.open_split_document(ui, next, secondary, use_title, title_selection_end);
            return true;
        }
        if self.focus.is_none()
            && ui.memory(|memory| memory.has_focus(widget))
            && script_view::consume_exact(ui, Modifiers::COMMAND, Key::Num8)
        {
            self.toggle_document_script_mode(id);
        }
        false
    }

    fn toggle_document_script_mode(&mut self, id: Uuid) {
        let format = self.project.script_format.clone().unwrap_or_default();
        let item = self.project.get_mut(id).expect("source exists");
        item.set_script_mode(!item.script_mode(), &format);
        item.mark_body_modified();
        self.edited();
    }

    fn document_structure_target(&self, secondary: bool) -> Option<Uuid> {
        if self.copyholders.showing_editor_snapshot(secondary)
            || self.planning_view.shows_outline(secondary)
            || self.collection_location(secondary).is_some()
            || (!secondary && self.binder_selection.len() > 1)
            || matches!(
                self.selection_content[usize::from(secondary)].as_ref(),
                Some(content) if !matches!(content, selection_content::Content::Single(_))
            )
            || self.editor_mode(secondary) != Some(text_group_navigation::View::Document)
        {
            return None;
        }

        let id = if secondary { self.secondary } else { self.selected }?;
        let item = self.project.get(id)?;
        (!item.text.is_empty() || !media_view::has_editor_preview(item)).then_some(id)
    }

    fn document_structure_menu(
        &mut self,
        ui: &mut egui::Ui,
        id: Uuid,
        secondary: bool,
        menu_has_body_focus: bool,
    ) {
        let widget = scrivenings::body_id(id, secondary);
        let Some(item) = self.project.get(id) else {
            return;
        };
        let single_range = !style_selection::active(ui.ctx(), widget);
        let range = egui::text_edit::TextEditState::load(ui.ctx(), widget)
            .and_then(|state| state.cursor.char_range())
            .map(|cursor| cursor.as_sorted_char_range());
        let mut toggle_script = false;
        let mut edit_script_format = false;
        let mut export_script = false;
        let mut export_text = None;
        let mut export_docx = false;
        let mut page_break = None;
        let mut split = None;
        let mut merge = None;
        let next = walk(&self.project.items).into_iter().find_map(|parent| {
            parent
                .children
                .windows(2)
                .find(|pair| pair[0].id == id && pair[1].kind == Kind::Text)
                .map(|pair| (pair[1].id, pair[1].title.as_str()))
        });
        if ui
            .button(if item.script_mode() {
                "Leave Scriptwriting Mode (⌘8)"
            } else {
                "Enter Scriptwriting Mode (⌘8)"
            })
            .clicked()
        {
            toggle_script = true;
            ui.close();
        }
        if ui.button("Script Element Settings…").clicked() {
            edit_script_format = true;
            ui.close();
        }
        ui.menu_button("Export Text", |ui| {
            for encoding in interchange::TextEncoding::ALL {
                if ui.button(format!("{}…", encoding.name())).clicked() {
                    export_text = Some(encoding);
                    ui.close();
                }
            }
        });
        if ui.button("Export Word (.docx)…").clicked() {
            export_docx = true;
            ui.close();
        }
        if item.script.is_some() && ui.button("Export Fountain…").clicked() {
            export_script = true;
            ui.close();
        }
        ui.separator();
        if let Some(range) = range {
            let at = char_byte(&item.text, range.start);
            let end = char_byte(&item.text, range.end);
            if let (Some(at), Some(end)) = (at, end) {
                if !item.script_mode()
                    && ui
                        .add_enabled(single_range, egui::Button::new("Insert Page Break"))
                        .clicked()
                {
                    page_break = Some((at..end, range.start));
                    ui.close();
                }
                let selection = at..end;
                for (use_title, label) in [
                    (false, "Split at Cursor"),
                    (true, "Split Using Selected Title"),
                ] {
                    let valid = single_range
                        && menu_has_body_focus
                        && self.project.can_split_text(id, &selection, use_title);
                    if ui.add_enabled(valid, egui::Button::new(label)).clicked() {
                        split = Some((selection.clone(), use_title));
                        ui.close();
                    }
                }
            }
        } else {
            ui.label("Place the cursor in the text to split the document.");
        }
        if let Some((next, title)) = next
            && ui
                .add_enabled(
                    self.project.can_merge_selected_documents(&[id, next]),
                    egui::Button::new(format!("Merge with {title}")),
                )
                .clicked()
        {
            merge = Some(next);
            ui.close();
        }

        if toggle_script {
            self.toggle_document_script_mode(id);
            return;
        }
        if edit_script_format {
            self.show_script_format = true;
        }
        if export_docx {
            self.docx_export_prompt = Some(DocxExportPrompt::new(vec![id]));
        }
        if let Some(encoding) = export_text {
            let title = std::path::Path::new(&item.title)
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("Document");
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Plain Text", &["txt"])
                .set_file_name(format!("{title}.txt"))
                .save_file()
                && let Err(error) =
                    interchange::export_text(item, encoding, &with_extension(path, "txt"))
            {
                self.problem = Some(format!("{} {error}", tr("Could not export text.")));
            }
        }
        if export_script
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Fountain Script", &["fountain"])
                .set_file_name(format!("{}.fountain", item.title))
                .save_file()
            && let Err(err) = interchange::export_fountain(item, &with_extension(path, "fountain"))
        {
            self.problem = Some(format!("{} {err}", tr("Could not export script.")));
        }

        if let Some((selection, start_char)) = page_break {
            let item = self.project.get_mut(id).expect("source exists");
            let marker = scribbler::print::MANUSCRIPT_PAGE_BREAK;
            if let Some(rich) = &mut item.rich_text {
                rich.reconcile_edit(&item.text, selection.clone(), marker);
            }
            item.text.replace_range(selection, marker);
            item.mark_body_modified();

            let mut state =
                egui::text_edit::TextEditState::load(ui.ctx(), widget).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(start_char + 1),
                )));
            state.store(ui.ctx(), widget);
            ui.memory_mut(|memory| memory.request_focus(widget));
            self.find.clear_match();
            self.edited();
        }
        if let Some((selection, use_title)) = split
            && let Some((next, title_selection_end)) =
                self.split_document(ui, id, selection, use_title)
        {
            self.open_split_document(ui, next, secondary, use_title, title_selection_end);
            return;
        }
        if let Some(next) = merge {
            self.request_document_merge(
                vec![id, next],
                document_merge::MergeOrigin::Editor { secondary },
            );
        }
    }

    fn final_draft_dialogs(&mut self, ctx: &egui::Context) {
        use scribbler::scriptwriting::Element;

        if let Some(mut additional) = self.final_draft_split.take() {
            let mut open = true;
            let mut cancel = false;
            let mut choose = false;
            egui::Window::new("Import and Split")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Split at scene headings");
                    egui::ComboBox::from_label("Additional split element")
                        .selected_text(additional.map_or("None", Element::label))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut additional, None, "None");
                            for kind in Element::ALL.into_iter().chain(Element::GENERAL) {
                                if kind != Element::Scene {
                                    ui.selectable_value(&mut additional, Some(kind), kind.label());
                                }
                            }
                        });
                    ui.horizontal(|ui| {
                        cancel = ui.button(tr("Cancel")).clicked();
                        choose = ui.button("Choose Final Draft File…").clicked();
                    });
                });
            if open && !cancel {
                if choose
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Final Draft", &["fdx"])
                        .pick_file()
                {
                    self.import_paths_with_mode(
                        &[path],
                        interchange::FinalDraftImport::Split { additional },
                    );
                } else {
                    self.final_draft_split = Some(additional);
                }
            }
        }

        if let Some(mut prompt) = self.final_draft_export.take() {
            let mut open = true;
            let mut cancel = false;
            let mut choose = false;
            egui::Window::new("Export Files")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Format: Final Draft (FDX)");
                    ui.checkbox(
                        &mut prompt.options.include_subdocuments,
                        "Include subdocuments",
                    );
                    ui.checkbox(
                        &mut prompt.options.recreate_hierarchy,
                        "Recreate Binder hierarchy",
                    );
                    let can_export = interchange::FinalDraftExportPlan::new(
                        &self.project,
                        &prompt.ids,
                        prompt.options,
                    )
                    .is_ok();
                    if !can_export {
                        ui.label("Select at least one scripting document.");
                    }
                    ui.horizontal(|ui| {
                        cancel = ui.button(tr("Cancel")).clicked();
                        choose = ui
                            .add_enabled(can_export, egui::Button::new("Save in New Folder…"))
                            .clicked();
                    });
                });
            if open && !cancel {
                if choose
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title("Save Final Draft Files in a New Folder")
                        .set_file_name(&self.project.title)
                        .save_file()
                {
                    let result = interchange::FinalDraftExportPlan::new(
                        &self.project,
                        &prompt.ids,
                        prompt.options,
                    )
                    .and_then(|plan| plan.write(&path, self.preferences.revisions));
                    if let Err(error) = result {
                        self.problem = Some(format!("{} {error}", tr("Could not export Final Draft files.")));
                        self.final_draft_export = Some(prompt);
                    }
                } else {
                    self.final_draft_export = Some(prompt);
                }
            }
        }
    }

    fn export_docx(&mut self, prompt: &DocxExportPrompt) -> bool {
        let plan =
            match interchange::DocxExportPlan::new(&self.project, &prompt.ids, prompt.options) {
                Ok(plan) => plan,
                Err(error) => {
                    self.problem = Some(format!("{} {error}", tr("Could not export Word documents.")));
                    return false;
                }
            };
        let single_file = plan.is_single_file();
        let extension = single_file
            .then(|| std::path::Path::new(plan.suggested_name()).extension())
            .flatten()
            .and_then(|extension| extension.to_str());
        let mut dialog = rfd::FileDialog::new().set_file_name(plan.suggested_name());
        if let Some(extension) = extension {
            dialog = dialog.add_filter("Export File", &[extension]);
        } else if !single_file {
            dialog = dialog.set_title("Save Export in a New Folder");
        }
        let Some(path) = dialog.save_file() else {
            return false;
        };
        let mut destination = path.clone();
        if let Some(extension) = extension
            && !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
        {
            destination.set_extension(extension);
        }
        if destination != path {
            match std::fs::symlink_metadata(&destination) {
                Ok(_) if !confirm_file_replacement(&destination) => return false,
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    self.problem = Some(format!("{} {error}", tr("Could not export Word document.")));
                    return false;
                }
            }
        }
        if let Err(error) = plan.write(&destination) {
            self.problem = Some(format!("{} {error}", tr("Could not export Word documents.")));
            return false;
        }
        true
    }

    fn outline_export_dialog(&mut self, ctx: &egui::Context) {
        let Some((ids, secondary)) = self.outline_export_scope.take() else {
            return;
        };
        let mut open = true;
        let mut cancel = false;
        let mut save = false;
        let previous = self.preferences.outline_export;
        let options = &mut self.preferences.outline_export;
        egui::Window::new("Export Outliner")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .enabled(self.problem.is_none())
            .show(ctx, |ui| {
                egui::ComboBox::from_label("Format")
                    .selected_text(options.format.name())
                    .show_ui(ui, |ui| {
                        for format in TableFormat::ALL {
                            ui.selectable_value(&mut options.format, format, format.name());
                        }
                    });
                egui::ComboBox::from_label("Encoding")
                    .selected_text(options.encoding.name())
                    .show_ui(ui, |ui| {
                        for encoding in TableEncoding::ALL {
                            ui.selectable_value(&mut options.encoding, encoding, encoding.name());
                        }
                    });
                ui.checkbox(&mut options.visible_columns_only, "Visible columns only");
                ui.horizontal(|ui| {
                    cancel = ui.button(tr("Cancel")).clicked();
                    save = ui.button("Save…").clicked();
                });
            });
        let options = *options;
        if options != previous {
            self.persist_preferences();
        }
        if open && !cancel {
            let saved = save
                && self.problem.is_none()
                && self.save_outline_export(&ids, options, secondary);
            if !saved {
                self.outline_export_scope = Some((ids, secondary));
            }
        }
    }

    fn save_outline_export(
        &mut self,
        ids: &[Uuid],
        options: ExportOptions,
        secondary: bool,
    ) -> bool {
        let basename = self
            .path
            .as_deref()
            .and_then(std::path::Path::file_stem)
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| self.project.title.as_str().into());
        let extension = options.format.extension();
        let path = rfd::FileDialog::new()
            .set_title("Save Outliner Export")
            .set_file_name(format!("{basename}.{extension}"))
            .add_filter(options.format.name(), &[extension])
            .save_file();
        self.finish_outline_export(ids, options, secondary, path, confirm_file_replacement)
    }

    fn finish_outline_export(
        &mut self,
        ids: &[Uuid],
        options: ExportOptions,
        secondary: bool,
        path: Option<PathBuf>,
        confirm_replacement: impl FnOnce(&std::path::Path) -> bool,
    ) -> bool {
        let Some(path) = path else {
            return false;
        };
        let destination = path.with_extension(options.format.extension());
        if destination != path {
            match std::fs::symlink_metadata(&destination) {
                Ok(_) if !confirm_replacement(&destination) => return false,
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    self.problem = Some(format!("{} {error}", tr("Could not export the Outliner.")));
                    return false;
                }
            }
        }
        match outline_export::export_from_pane(
            &self.project,
            ids,
            options,
            &destination,
            secondary,
            self.preferences.outliner_compile_only_totals,
        ) {
            Ok(()) => {
                self.status = tr("Outliner exported.").into();
                true
            }
            Err(error) => {
                self.problem = Some(format!("{} {error}", tr("Could not export the Outliner.")));
                false
            }
        }
    }

    fn can_export_opml(&self) -> bool {
        self.opml_focused_editor
            .is_none_or(|secondary| self.outline_scope(secondary).is_none())
    }

    fn opml_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(ids) = self.opml_export_selection.take() else {
            return;
        };
        let previous = (
            self.preferences.opml_export_whole_binder,
            self.preferences.opml_export_content,
        );
        let mut whole_binder = ids.is_empty() || previous.0;
        let mut content = previous.1;
        let mut open = true;
        let mut cancel = false;
        let mut save = false;
        egui::Window::new("Export OPML File")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .enabled(self.problem.is_none())
            .show(ctx, |ui| {
                ui.add_enabled(
                    !ids.is_empty(),
                    egui::Checkbox::new(&mut whole_binder, "Export Entire Binder"),
                );
                egui::ComboBox::from_label("Include")
                    .selected_text(opml_content_label(content))
                    .show_ui(ui, |ui| {
                        for choice in ExportContent::ALL {
                            ui.selectable_value(&mut content, choice, opml_content_label(choice));
                        }
                    });
                ui.horizontal(|ui| {
                    cancel = ui.button(tr("Cancel")).clicked();
                    save = ui.button("Save…").clicked();
                });
            });
        if !ids.is_empty() {
            self.preferences.opml_export_whole_binder = whole_binder;
        }
        self.preferences.opml_export_content = content;
        if previous
            != (
                self.preferences.opml_export_whole_binder,
                self.preferences.opml_export_content,
            )
        {
            self.persist_preferences();
        }
        if open && !cancel {
            let saved = save
                && self.problem.is_none()
                && self.save_opml_export(&ids, whole_binder, content);
            if !saved {
                self.opml_export_selection = Some(ids);
            }
        }
    }

    fn save_opml_export(
        &mut self,
        ids: &[Uuid],
        whole_binder: bool,
        content: ExportContent,
    ) -> bool {
        let path = rfd::FileDialog::new()
            .set_title("Save OPML Export")
            .set_file_name("Untitled.opml")
            .add_filter("OPML", &["opml"])
            .save_file();
        self.finish_opml_export(ids, whole_binder, content, path, confirm_file_replacement)
    }

    fn finish_opml_export(
        &mut self,
        ids: &[Uuid],
        whole_binder: bool,
        content: ExportContent,
        path: Option<PathBuf>,
        confirm_replacement: impl FnOnce(&std::path::Path) -> bool,
    ) -> bool {
        let Some(path) = path else {
            return false;
        };
        let destination = path.with_extension("opml");
        if destination != path {
            match std::fs::symlink_metadata(&destination) {
                Ok(_) if !confirm_replacement(&destination) => return false,
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    self.problem = Some(format!("{} {error}", tr("Could not export OPML.")));
                    return false;
                }
            }
        }
        match opml::export(&self.project, ids, whole_binder, content, &destination) {
            Ok(()) => {
                self.status = tr("OPML exported.").into();
                true
            }
            Err(error) => {
                self.problem = Some(format!("{} {error}", tr("Could not export OPML.")));
                false
            }
        }
    }

    fn side_by_side_editors(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_rect_before_wrap();
        let gap = ui.spacing().item_spacing.x.min(available.width());
        let width = (available.width() - gap) / 2.0;
        let size = egui::vec2(width, available.height());
        for second in [false, true] {
            let left = available.left() + if second { width + gap } else { 0.0 };
            let bounds = egui::Rect::from_min_size(egui::pos2(left, available.top()), size);
            let mut pane = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("split editor", second))
                    .max_rect(bounds)
                    .layout(egui::Layout::top_down_justified(egui::Align::LEFT)),
            );
            // A wide board, table or editor control must not paint or take clicks in its peer.
            pane.set_clip_rect(pane.clip_rect().intersect(bounds));
            self.editor(&mut pane, second);
        }
        ui.advance_cursor_after_rect(available);
    }

    fn editor(&mut self, ui: &mut egui::Ui, secondary: bool) {
        let mut editor_pressed = false;
        let timeline_outline = if self.focus.is_none() {
            editor_pressed = ui.is_enabled()
                && ui.input(|input| input.pointer.any_pressed())
                && ui.rect_contains_pointer(ui.max_rect());
            if editor_pressed {
                if self.active_secondary != secondary {
                    ui.ctx().request_repaint();
                }
                self.active_secondary = secondary;
                editor_zoom::remember(ui, editor_zoom::pane(ui, secondary, false));
            }
            #[cfg(target_os = "macos")]
            self.other_pane_history_shortcuts(ui, secondary);
            self.pane_navigation(ui, secondary)
        } else {
            false
        };
        if self.focus.is_none() {
            self.draw_copyholder(ui, secondary);
        }
        if timeline_outline {
            self.draw_story_plan(ui);
        } else if self.focus.is_some() || !self.draw_main_snapshot(ui, secondary) {
            self.editor_content(ui, secondary);
        } else {
            self.board.leave(secondary);
            self.scrivenings_sessions[usize::from(secondary)] = Default::default();
        }
        if self.focus.is_none() {
            if self.copyholders.navigation_focus(ui.ctx()).is_none() {
                self.navigation_focus.remember(ui, navigation_focus::Pane::Editor(secondary));
            }
            self.remember_enclosing_group_focus(ui, Some(secondary));
        }
        if self.focus.is_none()
            && self.opml_focused_editor != Some(secondary)
            && (editor_pressed || ui_contains_keyboard_focus(ui))
        {
            self.opml_focused_editor = Some(secondary);
            ui.ctx().request_repaint();
        }
    }

    fn editor_content(&mut self, ui: &mut egui::Ui, secondary: bool) {
        self.board.disable_live_row_resizing = self.preferences.disable_live_outline_row_resizing;
        self.board.include_containers_in_group_jumps(
            secondary,
            self.preferences.treat_text_parents_as_folders,
        );
        if let Some(flat) = self.flat_selection(secondary) {
            let ids = flat
                .items
                .iter()
                .copied()
                .filter(|id| self.project.get(*id).is_some())
                .collect();
            self.media_viewer.leave_pane(secondary);
            self.selection_editor(ui, secondary, ids);
            return;
        }
        if self.render_selection_content(ui, secondary) {
            return;
        }
        if self.collection_content(ui, secondary) {
            return;
        }
        let ordinary = match &self.selection_content[usize::from(secondary)] {
            Some(selection_content::Content::Ordinary(items)) => Some(items.clone()),
            _ if !secondary && self.binder_selection.len() > 1 => Some(self.selection_ids()),
            _ => None,
        };
        if let Some(ids) = ordinary {
            self.media_viewer.leave_pane(secondary);
            self.selection_editor(ui, secondary, ids);
            return;
        }
        let selected = if secondary {
            self.secondary
        } else {
            self.selected
        };
        let Some(id) = selected else {
            self.scrivenings_sessions[usize::from(secondary)] = Default::default();
            self.board.leave(secondary);
            self.media_viewer.leave_pane(secondary);
            ui.label(tr("Select an item to begin."));
            return;
        };
        let Some(item) = self.project.get(id) else {
            self.scrivenings_sessions[usize::from(secondary)] = Default::default();
            self.board.leave(secondary);
            self.media_viewer.leave_pane(secondary);
            return;
        };
        use text_group_navigation::View;
        let view = if self.focus.is_some() && item.kind == Kind::Text {
            View::Document
        } else {
            self.single_item_view(item, secondary)
        };
        if view != View::Document {
            self.media_viewer.leave_pane(secondary);
            if view == View::Scrivenings {
                self.board.leave(secondary);
                let group = self.project.get(id).expect("group still exists");
                let persist_script_mode = group.kind == Kind::Folder;
                let sections =
                    scrivenings::sections(group, self.preferences.scrivenings.include_group_text);
                self.render_scrivenings(
                    ui,
                    sections,
                    ("continuous", id, secondary),
                    secondary,
                    Some(id),
                    persist_script_mode,
                    Some(ScriveningsHeading::Group(id)),
                );
            } else {
                self.scrivenings_sessions[usize::from(secondary)] = Default::default();
                let cards = view == View::Corkboard;
                let title = self.focus.is_none().then(|| item.title.clone());
                let can_add_text = cards && item.kind == Kind::Text;
                let mut add_text = false;
                self.group_selection_footer(ui, secondary);
                let previous = self.preferences.group_filter_defaults;
                let outcome = self.board.draw_with_header(
                    ui,
                    &mut self.project,
                    id,
                    secondary,
                    cards,
                    &mut self.preferences.group_filter_defaults,
                    |ui, _| {
                        if let Some(title) = &title {
                            ui.heading(title);
                        }
                        if can_add_text {
                            add_text = ui.button("Add Text").clicked();
                        }
                    },
                );
                if add_text {
                    self.add_text_to_corkboard(id, NewDocument::Inherit);
                    ui.ctx().request_repaint();
                }
                if previous != self.preferences.group_filter_defaults {
                    self.persist_preferences();
                }
                self.edit_outline_target(outcome.target_edit);
                if outcome.custom_columns_settings {
                    self.project_settings.open_custom_fields(&self.project);
                }
                if outcome.custom_metadata_changed {
                    self.refresh_project_search(true);
                }
                self.apply_outline_compile_inclusion(outcome.compile_inclusion, ui.ctx());
                self.queue_copyholder_context(secondary, outcome.copyholder_selection);
                if outcome.changed {
                    self.edited();
                }
                if let Some(action) = outcome.action {
                    if let TreeAction::Duplicate(focused, full) = action {
                        self.duplicate_board_selection(id, secondary, focused, full);
                    } else {
                        self.apply_board_action(action, false);
                    }
                }
                let selection = outcome
                    .collection
                    .as_ref()
                    .and_then(|interaction| interaction.clicked)
                    .map(|(id, _)| id);
                let routed = selection
                    .or(outcome.opened)
                    .is_some_and(|id| self.route_group_selection(id, secondary));
                if !routed && let Some(opened) = outcome.opened {
                    let target_is_second = if self.link_selection && self.secondary.is_some() {
                        !secondary
                    } else {
                        secondary
                    };
                    self.open_automatic_editor_item(opened, target_is_second, Some(secondary));
                }
            }
            return;
        }
        let item = self.project.get(id).expect("editor item still exists");
        self.scrivenings_sessions[usize::from(secondary)] = Default::default();
        self.board.leave(secondary);
        if item.has_linked_media() && ui.button("Relink Research File…").clicked() {
            self.relink_research_file(id);
            return;
        }
        if item.replaceable_media_kind() == Some(scribbler::project::ResearchMediaKind::WebArchive)
            && ui.button("Web and PDF Files to Text…").clicked()
        {
            self.confirm_web_conversion = Some(id);
        }
        #[cfg(target_os = "macos")]
        let rewind_on_pause = self.media_viewer.rewind_on_pause();
        if item.text.is_empty()
            && self
                .media_viewer
                .draw_with_find(ui, item, secondary, &mut self.find)
        {
            #[cfg(target_os = "macos")]
            {
                if rewind_on_pause != self.media_viewer.rewind_on_pause() {
                    self.edited();
                }
                if let Some(destination) = self.media_viewer.take_pdf_proof_link(secondary) {
                    self.follow_pdf_proof_link(destination, secondary);
                }
            }
            return;
        }
        self.media_viewer.leave_pane(secondary);
        self.edit_text_item(ui, id, secondary);
    }

    #[cfg(target_os = "macos")]
    fn follow_pdf_proof_link(
        &mut self,
        destination: scribbler::pdf_proof::Destination,
        origin: bool,
    ) {
        let Some(id) = destination.item_in(&self.project) else {
            return;
        };
        if self
            .path
            .as_ref()
            .and_then(|path| path.canonicalize().ok())
            .as_ref()
            != Some(&destination.path)
            || destination.read_project().is_err()
        {
            return;
        }
        if self.secondary.is_none()
            || self.focus.is_some()
            || self
                .open_automatic_editor_item(id, !origin, Some(origin))
                .is_none()
        {
            self.reference_panels.open(&self.project, &[id]);
        }
    }

    fn apply_board_action(&mut self, action: TreeAction, selection_view: bool) {
        match action {
            TreeAction::Group(id) => {
                let ids = if selection_view {
                    self.binder_action_selection(&id)
                } else {
                    vec![id]
                };
                self.group_prompt = Some(GroupPrompt::new(ids, !selection_view));
            }
            TreeAction::Ungroup(id) if !selection_view => {
                if self.project.ungroup(id) {
                    self.edited();
                }
            }
            action => self.apply_tree_action(action),
        }
    }

    fn selection_editor(&mut self, ui: &mut egui::Ui, secondary: bool, ids: Vec<Uuid>) {
        let pane = usize::from(secondary);
        let flat = self.flat_selection(secondary).is_some();
        let all_groups = !flat && board_view::selection_is_all_groups(&self.project, &ids);
        let title = if matches!(
            self.selection_content[pane],
            Some(selection_content::Content::Compilable(_))
        ) {
            "Compilable Documents"
        } else {
            "Multiple Selection"
        };
        let flat_view = self.flat_selection(secondary).map(|selection| selection.view);
        if flat_view.map_or(self.continuous[pane], |view| {
            view == text_group_navigation::View::Scrivenings
        }) {
            self.board.leave(secondary);
            let include_group = self.preferences.scrivenings.include_group_text;
            let mut seen = HashSet::new();
            let mut sections = Vec::new();
            if flat {
                sections.extend(ids.iter().map(|&id| scrivenings::Section { id, depth: 0 }));
            } else if all_groups {
                for group in ids.iter().filter_map(|id| self.project.get(*id)) {
                    sections.extend(
                        scrivenings::sections(group, include_group)
                            .into_iter()
                            .filter(|section| seen.insert(section.id)),
                    );
                }
            } else {
                sections.extend(
                    self.selection_text_sections(&ids, all_groups)
                        .into_iter()
                        .map(|id| scrivenings::Section { id, depth: 0 }),
                );
            }
            let first_selected = if secondary {
                self.secondary
            } else {
                self.binder_selection.iter().copied().find(|id| ids.contains(id))
            };
            let direct_text_group = !all_groups
                && ids.iter().all(|id| {
                    self.project
                        .get(*id)
                        .is_some_and(|item| item.kind == Kind::Text)
                });
            self.render_scrivenings(
                ui,
                sections,
                ("continuous selection", &ids),
                secondary,
                first_selected,
                direct_text_group,
                Some(ScriveningsHeading::Label(title)),
            );
        } else {
            self.scrivenings_sessions[pane] = Default::default();
            let previous = self.preferences.group_filter_defaults;
            let cards = flat_view.map_or(
                if secondary { self.secondary_cards } else { self.cards },
                |view| view == text_group_navigation::View::Corkboard,
            );
            let outcome = self.board.draw_selection_with_header(
                ui,
                &mut self.project,
                &ids,
                secondary,
                cards,
                all_groups,
                &mut self.preferences.group_filter_defaults,
                |ui, _| {
                    ui.heading(title);
                },
            );
            if previous != self.preferences.group_filter_defaults {
                self.persist_preferences();
            }
            self.edit_outline_target(outcome.target_edit);
            if outcome.custom_columns_settings {
                self.project_settings.open_custom_fields(&self.project);
            }
            if outcome.custom_metadata_changed {
                self.refresh_project_search(true);
            }
            self.apply_outline_compile_inclusion(outcome.compile_inclusion, ui.ctx());
            self.queue_copyholder_context(secondary, outcome.copyholder_selection);
            if outcome.changed {
                self.edited();
            }
            if let Some(action) = outcome.action
                && !(flat && matches!(
                    action,
                    TreeAction::Move(..)
                        | TreeAction::MoveByKeyboard(..)
                        | TreeAction::ChangeIndent(..)
                        | TreeAction::DropItems(..)
                ))
            {
                if let TreeAction::Duplicate(focused, full) = action {
                    self.duplicate_board_selection(
                        board_view::MULTIPLE_SELECTION,
                        secondary,
                        focused,
                        full,
                    );
                } else {
                    self.apply_board_action(action, true);
                }
            }
            let selection = outcome
                .collection
                .as_ref()
                .and_then(|interaction| interaction.clicked)
                .map(|(id, _)| id);
            let routed = selection
                .or(outcome.opened)
                .is_some_and(|id| self.route_group_selection(id, secondary));
            if !routed && let Some(id) = outcome.opened {
                self.open_automatic_editor_item(
                    id,
                    if self.link_selection && self.secondary.is_some() { !secondary } else { secondary },
                    Some(secondary),
                );
            }
        }
    }

    fn selection_ids(&self) -> Vec<Uuid> {
        walk(&self.project.items)
            .into_iter()
            .filter(|item| self.binder_selection.contains(&item.id))
            .map(|item| item.id)
            .collect()
    }

    fn local_filter_pane(&self) -> Option<bool> {
        let secondary = self.active_secondary;
        use text_group_navigation::View;
        (self.collection_location(secondary).is_some()
            || matches!(
                self.editor_mode(secondary),
                Some(View::Corkboard | View::Outline)
            ))
        .then_some(secondary)
    }

    fn filtered_single_outline(&self, secondary: bool) -> Option<Uuid> {
        if self.editor_mode(secondary) != Some(text_group_navigation::View::Outline) {
            return None;
        }
        let location = self.pane_location(secondary)?;
        (location.selection.is_empty()
            && self.board.filtered(&[location.primary], secondary, false))
        .then_some(location.primary)
    }

    fn outline_scope(&self, secondary: bool) -> Option<Vec<Uuid>> {
        if self.editor_mode(secondary) != Some(text_group_navigation::View::Outline) {
            return None;
        }
        if let Some(flat) = self.flat_selection(secondary) {
            return Some(
                flat.items
                    .iter()
                    .copied()
                    .filter(|id| self.project.get(*id).is_some())
                    .collect(),
            );
        }
        let location = self.pane_location(secondary)?;
        if location.selection.len() > 1 {
            let ids = if location.ordinary_selection {
                location.selection
            } else {
                self.selection_ids()
            };
            return Some(board_view::export_ids(
                ids.iter().filter_map(|id| self.project.get(*id)),
            ));
        }
        let group = self.project.get(location.primary)?;
        Some(self.board.group_export_ids(&self.project, group, secondary))
    }

    fn selection_text_sections(&self, ids: &[Uuid], all_groups: bool) -> Vec<Uuid> {
        let mut sections = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for item in ids.iter().filter_map(|id| self.project.get(*id)) {
            if item.kind == Kind::Text && seen.insert(item.id) {
                sections.push(item.id);
            }
            if all_groups {
                for child in Self::text_descendants(item) {
                    if seen.insert(child.id) {
                        sections.push(child.id);
                    }
                }
            }
        }
        sections
    }

    fn scrivenings_options_button(
        ui: &mut egui::Ui,
        commands: impl FnOnce(&mut egui::Ui),
    ) -> egui::InnerResponse<Option<()>> {
        let mut menu = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| ui.menu_button("⋯", commands),
            )
            .inner;
        let label = tr("Combined Editor Options");
        menu.response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, menu.response.enabled(), label)
        });
        menu.response = menu.response.on_hover_text(label);
        menu
    }

    #[cfg(test)]
    fn continuous_editor(
        &mut self,
        ui: &mut egui::Ui,
        sections: Vec<Uuid>,
        salt: impl std::hash::Hash + Copy,
        secondary: bool,
    ) {
        self.render_scrivenings(
            ui,
            sections
                .into_iter()
                .map(|id| scrivenings::Section { id, depth: 0 })
                .collect(),
            salt,
            secondary,
            None,
            true,
            None,
        );
    }

    fn scrivenings_header_title(&mut self, ui: &mut egui::Ui, id: Uuid, secondary: bool) {
        if let Some(item) = self.project.get_mut(id)
            && scrivenings::title_editor(
                ui,
                item,
                Id::new(("scrivenings header", id, secondary)),
                17.0,
            )
            .changed()
        {
            item.mark_modified();
            self.edited();
        }
    }

    fn render_scrivenings(
        &mut self,
        ui: &mut egui::Ui,
        mut sections: Vec<scrivenings::Section>,
        salt: impl std::hash::Hash + Copy,
        secondary: bool,
        first_selected: Option<Uuid>,
        persist_script_mode: bool,
        heading: Option<ScriveningsHeading<'_>>,
    ) {
        let pane = usize::from(secondary);
        sections.retain(|section| self.project.get(section.id).is_some());
        if sections.is_empty() {
            let previous = self.preferences.scrivenings;
            Self::scrivenings_options_button(ui, |ui| {
                scrivenings::options(ui, &mut self.preferences.scrivenings);
            });
            if previous != self.preferences.scrivenings {
                self.persist_preferences();
            }
            match heading {
                Some(ScriveningsHeading::Group(id)) => {
                    self.scrivenings_header_title(ui, id, secondary);
                }
                Some(ScriveningsHeading::Label(label)) => {
                    ui.heading(label);
                }
                None => {}
            }
            self.scrivenings_sessions[pane] = Default::default();
            ui.label("This view has no text documents.");
            return;
        }
        let settings = self.preferences.scrivenings;
        let previous_current = self.scrivenings_sessions[pane].current;
        let mut body_ids: Vec<_> = sections.iter().map(|section| section.id).collect();
        self.formatting_editors.continuous[pane].clone_from(&body_ids);
        let scope = ui.make_persistent_id(salt);
        style_selection::validate_continuous(ui.ctx(), pane, scope, &body_ids, ui.is_enabled());
        let script_divider = body_ids
            .iter()
            .any(|id| self.project.get(*id).is_some_and(Item::script_mode));
        let mut script_mode = if persist_script_mode {
            script_divider
        } else {
            self.continuous_script_mode[pane]
                .as_ref()
                .filter(|(ids, _)| *ids == body_ids)
                .map_or_else(
                    || {
                        script_mode_majority(
                            body_ids
                                .iter()
                                .filter_map(|id| self.project.get(*id))
                                .map(Item::script_mode),
                        )
                    },
                    |(_, enabled)| *enabled,
                )
        };
        let focused = body_ids
            .iter()
            .any(|id| ui.memory(|memory| memory.has_focus(scrivenings::body_id(*id, secondary))));
        self.scrivenings_sessions[pane].prepare(ui, scope, &sections, secondary);
        let jump = self.editor_lock.scrivenings_jump[pane]
            .take()
            .filter(|id| body_ids.contains(id));
        let enclosing_caret = self.enclosing_group_caret[pane]
            .take()
            .filter(|id| jump == Some(*id));
        if let Some(id) = jump {
            self.scrivenings_sessions[pane].current = Some(id);
            if enclosing_caret == Some(id) && let Some(item) = self.project.get(id) {
                find_view::select_editor(ui.ctx(), scrivenings::body_id(id, secondary), &item.text, 0..0);
            }
        }
        self.scrivenings_sessions[pane].navigate_title(ui, &self.project, settings, secondary);
        self.scrivenings_sessions[pane].navigate(ui, &sections, &self.project, secondary);
        self.scrivenings_sessions[pane].protect_spanning_selection(ui, &sections, secondary);
        let mut current = self.scrivenings_sessions[pane]
            .current
            .expect("nonempty session");
        if !secondary && previous_current != Some(current) {
            self.find.clear_match();
        }
        let body = scrivenings::body_id(current, secondary);
        let selection = (!self.scrivenings_sessions[pane].has_spanning_selection())
            .then(|| self.split_selection(ui, current, body))
            .flatten();
        let mut split = Self::split_shortcut(ui, body);
        let mut select = false;
        let mut reveal = false;
        let menu_has_body_focus = Self::split_menu_has_body_focus(ui, body);
        let menu = Self::scrivenings_options_button(ui, |ui| {
            scrivenings::options(ui, &mut self.preferences.scrivenings);
            ui.separator();
            if ui.button("Select Current Text").clicked() {
                select = true;
                ui.close();
            }
            if ui.button("Reveal in Binder").clicked() {
                reveal = true;
                ui.close();
            }
            for (use_title, label) in [
                (false, "Split at Cursor"),
                (true, "Split Using Selected Title"),
            ] {
                let valid = menu_has_body_focus
                    && selection.as_ref().is_some_and(|range| {
                        self.project.can_split_text(current, range, use_title)
                    });
                if ui.add_enabled(valid, egui::Button::new(label)).clicked() {
                    split = Some(use_title);
                    ui.close();
                }
            }
        });
        if settings != self.preferences.scrivenings {
            self.persist_preferences();
            ui.ctx().request_repaint();
        }
        Self::remember_split_menu_focus(ui, body, &menu);
        self.scrivenings_sessions[pane]
            .remember_actions_menu(menu.response.interact_rect, menu.inner.is_some());
        let toggle_script = focused && script_view::consume_exact(ui, Modifiers::COMMAND, Key::Num8);
        if toggle_script {
            script_mode = !script_mode;
            if persist_script_mode {
                let format = self.project.script_format.clone().unwrap_or_default();
                for id in &body_ids {
                    let item = self.project.get_mut(*id).expect("section exists");
                    if item.script_mode() != script_mode {
                        item.set_script_mode(script_mode, &format);
                        item.mark_body_modified();
                    }
                }
                self.edited();
            } else {
                self.continuous_script_mode[pane] = Some((body_ids.clone(), script_mode));
            }
        }
        if reveal {
            self.reveal_in_binder(current);
            return;
        }
        if select {
            let length = self
                .project
                .get(current)
                .map_or(0, |item| item.text.chars().count());
            self.scrivenings_sessions[pane].select(
                ui,
                scrivenings::body_id(current, secondary),
                0,
                length,
            );
        }
        if let Some(use_title) = split
            && let Some(selection) = selection
            && let Some(index) = sections.iter().position(|section| section.id == current)
            && let Some((next, title_selection_end)) =
                self.split_document(ui, current, selection, use_title)
        {
            let original = self.project.get(current).expect("split source retained");
            let depth = if original
                .children
                .first()
                .is_some_and(|child| child.id == next)
            {
                sections[index].depth.saturating_add(1)
            } else {
                sections[index].depth
            };
            sections.insert(index + 1, scrivenings::Section { id: next, depth });
            body_ids.insert(index + 1, next);
            self.formatting_editors.continuous[pane].clone_from(&body_ids);
            if !secondary
                && let Some(index) = self.binder_selection.iter().position(|&id| id == current)
            {
                self.binder_selection.insert(index + 1, next);
            }
            current = next;
            self.scrivenings_sessions[pane].current = Some(next);
            let body = scrivenings::body_id(next, secondary);
            if use_title {
                let item = self.project.get(next).expect("split suffix inserted");
                find_view::select_and_scroll(
                    ui.ctx(),
                    body,
                    &item.text,
                    0..title_selection_end,
                    true,
                );
                self.scrivenings_sessions[pane].clear_spanning_selection();
            } else {
                self.scrivenings_sessions[pane].select(ui, body, 0, 0);
            }
        }
        let choice = self.page_choice(secondary);
        let center_enclosing_caret = !choice.enabled && if self.focus.is_some() {
            self.project.editor_typewriter.composition
        } else {
            self.project.editor_typewriter.panes[pane]
        };
        let page_preferences = self.preferences.page_view.clone();
        let paper = page_view::paper(&self.project, page_preferences.compile_dimensions);
        let divider = if script_mode || (!persist_script_mode && script_divider) {
            settings.script_divider
        } else {
            settings.prose_divider
        };
        self.scrivenings_sessions[pane].prepare_history(
            &self.project,
            &sections,
            settings,
            divider,
            choice
                .enabled
                .then(|| (paper.clone(), page_preferences.spacing)),
            script_mode,
        );
        let history_replay = if ui.is_enabled()
            && self.scrivenings_sessions[pane]
                .focused(ui, &sections, secondary)
                .is_some()
        {
            [true, false].into_iter().find_map(|redo| {
                let document = self.scrivenings_history_target(pane, redo)?.0.id;
                let modifiers = if redo {
                    Modifiers::COMMAND | Modifiers::SHIFT
                } else {
                    Modifiers::COMMAND
                };
                let consumed = script_view::consume_exact(ui, modifiers, Key::Z)
                    || (redo
                        && !cfg!(target_os = "macos")
                        && script_view::consume_exact(ui, Modifiers::COMMAND, Key::Y));
                if !consumed {
                    return None;
                }
                let session = &mut self.scrivenings_sessions[pane];
                session.current = Some(document);
                session.clear_spanning_selection();
                ui.memory_mut(|memory| {
                    memory.request_focus(scrivenings::body_id(document, secondary))
                });
                Some((document, redo))
            })
        } else {
            None
        };
        let replayed_group = history_replay.is_some_and(|(document, redo)| {
            if !self.scrivenings_sessions[pane]
                .history
                .replay_session_group(ui, &mut self.project, redo)
            {
                return false;
            }
            let body = scrivenings::body_id(document, secondary);
            if let Some(cursor) =
                TextEdit::load_state(ui.ctx(), body).and_then(|state| state.cursor.char_range())
            {
                ui.data_mut(|data| data.insert_temp(body.with("find scroll"), cursor));
            }
            self.edited();
            ui.ctx().request_repaint();
            true
        });
        self.find_in_scrivenings(ui, &sections, settings, secondary, choice.enabled, divider);
        current = self.scrivenings_sessions[pane].current.unwrap_or(current);
        let mut toolbar =
            rich_view::ToolbarSlot::reserve(ui, scope.with("text toolbar"), current, script_mode);
        let headers = match heading {
            Some(ScriveningsHeading::Group(id)) => {
                let show_current = id != current
                    && self
                        .project
                        .get(id)
                        .is_some_and(|item| item.kind != Kind::Folder);
                [Some(id), show_current.then_some(current)]
            }
            Some(ScriveningsHeading::Label(label)) => {
                ui.heading(label);
                [Some(current), None]
            }
            None => [Some(current), None],
        };
        for header in headers.into_iter().flatten() {
            let has_section_title = sections.iter().any(|section| section.id == header)
                && self
                    .project
                    .get(header)
                    .is_some_and(|item| scrivenings::shows_title(item, settings));
            if !has_section_title {
                self.scrivenings_header_title(ui, header, secondary);
            }
        }
        let total = group_document_targets::session_total(&self.project, &sections, first_selected);
        if self.preferences.page_view.footer && total.goal > 0 {
            egui::Panel::bottom(ui.make_persistent_id(("Scrivenings target", salt))).show_inside(
                ui,
                |ui| {
                    ui.horizontal(|ui| total.draw(ui));
                },
            );
        }
        typewriter::show(ui, salt, |ui, viewport| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(10, 0))
                .show(ui, |ui| {
                    let mut page_start = ui.cursor().top();
                    for (index, &section) in sections.iter().enumerate() {
                        let id = section.id;
                        let Some(item) = self.project.get(id) else {
                            continue;
                        };
                        let title_size =
                            scrivenings::title_size(item, section, settings).map(f32::from);
                        if index > 0 {
                            match scrivenings::section_break(
                                item,
                                settings,
                                choice.enabled,
                                divider,
                            ) {
                                scrivenings::SectionBreak::Page => scrivenings::page_break(
                                    ui,
                                    &paper,
                                    &page_preferences,
                                    &mut page_start,
                                ),
                                scrivenings::SectionBreak::Divider(style) => {
                                    scrivenings::divider(ui, style, title_size.is_some());
                                }
                                scrivenings::SectionBreak::Title => {}
                            }
                        }
                        let section = ui.push_id(id, |ui| {
                            self.edit_text_item_in(
                                ui,
                                id,
                                secondary,
                                Some(ContinuousView {
                                    viewport,
                                    script_mode,
                                    replay_history: history_replay
                                        .filter(|(document, _)| *document == id && !replayed_group)
                                        .map(|(_, redo)| redo),
                                    title_size,
                                    toolbar: (id == current).then_some(&mut toolbar.ui),
                                }),
                                progress_view::request_target_notification,
                            );
                        });
                        if enclosing_caret == Some(id) && center_enclosing_caret {
                            scrivenings::center_component_start(
                                ui,
                                scrivenings::body_id(id, secondary),
                                section.response.rect,
                            );
                        } else if jump == Some(id) {
                            section.response.scroll_to_me(Some(egui::Align::TOP));
                        }
                    }
                });
        });
        self.scrivenings_sessions[pane].remember_text_toolbar(toolbar.finish());
        if let Some(id) = enclosing_caret {
            ui.memory_mut(|memory| memory.request_focus(scrivenings::body_id(id, secondary)));
        }
        if let Some((document, _)) = history_replay {
            let body = scrivenings::body_id(document, secondary);
            // Selecting Undo in the menu is an outside click for the body widget.
            // Restore focus after the widget handles that click.
            ui.memory_mut(|memory| {
                if !memory.has_focus(body) {
                    memory.request_focus(body);
                }
            });
            self.active_secondary = secondary;
        }
        if let Some(selection) =
            self.scrivenings_sessions[pane].conversion_selection(ui.ctx(), &body_ids, secondary)
        {
            for document in [selection.start.0, selection.end.0] {
                self.find
                    .observe_scrivenings_selection(ui, scrivenings::body_id(document, secondary));
            }
        }
        if let Some(change) = self.rich_editor.session_revision_removal.take() {
            self.remove_session_revisions(
                ui,
                sections.iter().map(|section| section.id),
                secondary,
                change,
            );
        }
        if jump.is_none()
            && let Some(focused) = self.scrivenings_sessions[pane].focused(ui, &sections, secondary)
        {
            if !secondary && current != focused {
                self.find.clear_match();
            }
            self.scrivenings_sessions[pane].current = Some(focused);
        }
        if total.notify
            && ui.is_enabled()
            && ui.input(|input| input.focused)
            && self.scrivenings_sessions[pane]
                .focused(ui, &sections, secondary)
                .is_some()
        {
            let after =
                group_document_targets::session_total(&self.project, &sections, first_selected);
            if let Some(message) = total.notification(&after) {
                progress_view::request_target_notification(message);
            }
        }
        if previous_current != self.scrivenings_sessions[pane].current {
            ui.ctx().request_repaint();
        }
    }

    fn remove_session_revisions(
        &mut self,
        ui: &egui::Ui,
        documents: impl IntoIterator<Item = Uuid>,
        secondary: bool,
        change: scribbler::rich_text::FormatChange,
    ) {
        let mut changed = false;
        for id in documents {
            if let Some(item) = self.project.get_mut(id) {
                let editor = scrivenings::body_id(id, secondary);
                let before = rich_view::TextSnapshot::capture(ui.ctx(), editor, item);
                if rich_view::apply_session_revision(item, change) {
                    item.mark_body_modified();
                    self.shared_text_history.record(ui, editor, item, before);
                    changed = true;
                }
            }
        }
        if changed {
            self.edited();
        }
    }

    fn completion_selection(&self, ctx: &egui::Context) -> Option<String> {
        let (item, editor) = self.completion.active_editor()?;
        let item = self.project.get(item)?;
        let range = rich_view::cursor_bytes(ctx, editor, &item.text)?;
        (!range.is_empty()).then(|| item.text[range].to_owned())
    }

    fn document_classification_controls(&mut self, ui: &mut egui::Ui, id: Uuid) {
        let Some(item) = self.project.get(id) else {
            return;
        };
        let mut category = item.metadata.story_category.clone();
        let category_changed = ui
            .horizontal(|ui| {
                ui.label(tr("Category"));
                metadata_view::story_category_picker(
                    ui,
                    &mut self.project.metadata.story_categories,
                    id,
                    &mut category,
                )
            })
            .inner;
        if category_changed {
            let item = self.project.get_mut(id).expect("editor item still exists");
            item.metadata.story_category = category;
            item.mark_modified();
        }
        let tags_changed = self.edit_document_tags(ui, id, tr("Tags"));
        if category_changed || tags_changed {
            self.edited();
            self.refresh_project_search(true);
        }
    }

    fn edit_text_item(&mut self, ui: &mut egui::Ui, id: Uuid, secondary: bool) {
        let scope = Id::new(("editor document", ui.ctx().viewport_id(), id, secondary));
        ui.scope_builder(egui::UiBuilder::new().id(scope), |ui| {
            self.edit_text_item_in(
                ui,
                id,
                secondary,
                None,
                progress_view::request_target_notification,
            );
        });
    }

    fn edit_text_item_in(
        &mut self,
        ui: &mut egui::Ui,
        id: Uuid,
        secondary: bool,
        mut continuous_view: Option<ContinuousView<'_>>,
        request_target_notification: impl FnOnce(String),
    ) {
        let continuous = continuous_view.is_some();
        let viewport = continuous_view.as_ref().map(|view| view.viewport);
        let is_script = continuous_view.as_ref().map_or_else(
            || self.project.get(id).is_some_and(Item::script_mode),
            |view| view.script_mode,
        );
        let mut toolbar_slot = (!continuous && !is_script).then(|| {
            let slot_id = ui.make_persistent_id("text toolbar height");
            rich_view::ToolbarSlot::reserve(ui, slot_id, id, false)
        });
        let mut toolbar = match continuous_view.as_mut() {
            Some(view) => view.toolbar.take().map_or(
                rich_view::EditorToolbar::Hidden,
                rich_view::EditorToolbar::Shared,
            ),
            None => toolbar_slot
                .as_mut()
                .map_or(rich_view::EditorToolbar::Inline, |slot| {
                    rich_view::EditorToolbar::Shared(&mut slot.ui)
                }),
        };
        let body = Id::new(("body", id, secondary));
        let title_id = Id::new(("navigation editor title", id, secondary));
        let main_view = self.focus.is_none();
        let preferred = self.scrivenings_sessions[usize::from(secondary)].current == Some(id);
        let title_return = !continuous && main_view
            && ui.memory(|memory| memory.has_focus(title_id))
            && ui.input(|input| input.key_pressed(Key::Enter));
        let typed_with_highlights = self.prepare_search_highlights(ui, body, secondary);
        let (command_applied, preservation) = ui
            .horizontal_wrapped(|ui| {
                if (!continuous && self.text_structure_shortcuts(ui, id, secondary))
                    || (is_script && self.text_links(ui, id, secondary))
                {
                    return (true, None);
                }
                let preservation = if is_script {
                    toolbar.show(ui, |ui| {
                        self.project
                            .get(id)
                            .and_then(|item| rich_view::preservation_menu(ui, body, item))
                    }).flatten()
                } else {
                    None
                };
                (false, preservation)
            })
            .inner;
        if command_applied {
            return;
        }
        let script_format =
            is_script.then(|| self.project.script_format.clone().unwrap_or_default());
        let opposing_playback = self.media_viewer.playback_seconds(!secondary);
        let manual_timestamp = opposing_playback
            .or_else(|| self.copyholders.playback_seconds(!secondary))
            .or_else(|| self.media_viewer.playback_seconds(secondary))
            .or_else(|| self.copyholders.playback_seconds(secondary))
            .and_then(|seconds| {
                scribbler::scriptwriting::format_media_timestamp(
                    seconds,
                    &self.preferences.media_timestamp_pattern,
                )
            });
        self.rich_editor.revision = self.project.revision_level;
        self.rich_editor.revision_settings = self.preferences.revisions;
        self.rich_editor.superscript_ordinals = self.preferences.superscript_ordinals;
        self.rich_editor.capitalize_sentences = self.preferences.capitalize_sentences;
        self.rich_editor.substitutions = self.project.substitutions;
        self.script_view
            .clipboard_styles
            .clone_from(&self.project.formatting.styles);
        self.script_view.revision = self.project.revision_level;
        self.script_view.hide_markup = self.rich_editor.hide_markup;
        self.script_view.revision_settings = self.preferences.revisions;
        self.script_view.substitutions = self
            .project
            .substitutions
            .without(self.preferences.punctuation.script_overrides);
        self.script_view.opposing_playback_seconds = opposing_playback;
        self.script_view.picker_on_empty_return = self.preferences.script_picker_on_empty_return;
        self.script_view
            .footer_preferences
            .clone_from(&self.preferences.page_view);
        self.script_view
            .timestamp_pattern
            .clone_from(&self.preferences.media_timestamp_pattern);
        let in_writing = self.project.binder_parent_is_in_draft(id);
        let choice = self.page_choice(secondary);
        let line_numbers = if self.focus.is_none() {
            self.project.editor_line_numbers.panes[usize::from(secondary)]
        } else {
            LineNumberSettings::default()
        };
        if style_selection::active(ui.ctx(), body)
            || (continuous
                && self.scrivenings_sessions[usize::from(secondary)].has_spanning_selection())
        {
            rich_view::paragraph_movement::block_spanning_selection(ui, body);
        }
        let editor = if self.focus.is_some() {
            typewriter::Editor::Composition
        } else {
            typewriter::Editor::Pane(secondary)
        };
        let setting = self.typewriter_setting(editor);
        let previous = *setting;
        typewriter::shortcut(ui, body, !choice.enabled, setting);
        let enabled = *setting;
        if previous != enabled {
            self.edited();
        }
        let scroll =
            typewriter::Scroll::new(enabled && !choice.enabled, self.preferences.typewriter);
        let page_preferences = self.preferences.page_view.clone();
        let paper = page_view::paper(&self.project, page_preferences.compile_dimensions);
        let pages = (choice.enabled && !continuous).then_some(page_view::View {
            choice,
            paper: &paper,
            preferences: &page_preferences,
            surface: page_view::Surface::Editor,
        });
        let composition = self.focus.is_some();
        let zoom_id = editor_zoom::pane(ui, secondary, composition);
        let default_zoom = f32::from(self.preferences.default_text_zoom);
        let mut stored = if composition {
            self.project.editor_magnification.composition
        } else {
            self.project.editor_magnification.panes[usize::from(secondary)]
        };
        let previous_zoom = stored;
        let mut zoom = |ui: &mut egui::Ui, controls| {
            let (scale, mode) = editor_zoom::text(
                ui,
                zoom_id,
                body,
                &mut stored,
                default_zoom,
                controls,
                pages.is_some(),
            );
            editor_zoom::configure(ui, body, scale, mode);
        };
        let ordinary = !is_script
            && !continuous
            && !composition
            && self
                .project
                .get(id)
                .is_some_and(|item| item.kind == Kind::Text);
        let target = self.document_target(id);
        if (ordinary && !page_preferences.footer)
            || (is_script
                && !continuous
                && !composition
                && self.project.get(id).is_some_and(|item| item.kind == Kind::Text))
        {
            egui::Panel::bottom(body.with("classification")).show_inside(ui, |ui| {
                ui.horizontal(|ui| self.document_classification_controls(ui, id));
            });
        }
        if ordinary {
            let mut open_target = false;
            page_view::footer_layout(
                ui,
                body,
                &page_preferences,
                pages.is_some(),
                false,
                |ui| zoom(ui, true),
                |ui| {
                    self.document_classification_controls(ui, id);
                    let item = self.project.get(id).expect("editor item still exists");
                    open_target = document_target_view::footer(
                        ui,
                        body,
                        &item.text,
                        &page_preferences,
                        target,
                    );
                },
            );
            if open_target {
                self.open_document_target(id);
            }
        } else if !is_script {
            if !continuous && let Some(item) = self.project.get(id) {
                page_view::footer(
                    ui,
                    body,
                    &item.text,
                    &page_preferences,
                    pages.is_some(),
                    |ui| zoom(ui, true),
                );
            } else {
                zoom(ui, false);
            }
        }
        self.observe_formatting_editor(
            ui,
            formatting_finder::Editor::new(id, body, secondary, continuous, ui.is_enabled()),
        );
        if !is_script {
            self.prepare_link_title_context(ui, id, body, continuous.then_some(secondary));
            self.prepare_title_selection(ui, body, continuous.then_some(secondary));
        }
        let mut progress = self.project.targets.take();
        let mut completions = std::mem::take(&mut self.project.completions);
        let mut formatting = std::mem::take(&mut self.project.formatting);
        let annotation_color = formatting.last_inline_annotation_color;
        let shared_history = self.project.get(id).is_some_and(reference_panels::editable)
            && (!is_script
                || self.reference_panels.open_items().any(|open| open == id)
                || self.copyholders.displays(id))
            || self.shared_text_history.contains(id);
        self.rich_editor
            .prepare_binder_images(ui.ctx(), &self.project, id);
        let title = continuous_view.as_ref()
            .and_then(|view| view.title_size)
            .map(|_| scrivenings::title_id(id, secondary));
        let has_text_history_focus = ui.memory(|memory| {
            memory.has_focus(body) || title.is_some_and(|title| memory.has_focus(title))
        });
        if ui.is_enabled()
            && has_text_history_focus
            && [false, true].into_iter().any(|redo| {
                self.shared_text_history.grouped(id, redo)
                    && self
                        .shared_text_history
                        .can_replay_group(&self.project, id, redo)
            })
            && let Some(redo) = rich_view::history_shortcut(ui)
        {
            if self.shared_text_history.grouped(id, redo) {
                if self
                    .shared_text_history
                    .replay_group(ui, &mut self.project, id, redo)
                {
                    self.find.clear_match();
                    self.edited();
                    ui.ctx().request_repaint();
                }
            } else {
                Self::queue_text_history(ui, body, redo);
            }
        }
        let link_targets = if is_script {
            text_links::Targets::default()
        } else {
            self.text_link_targets(ui.ctx(), id)
        };
        let mut link_command = None;
        let project_id = self.project.id;
        let Some(item) = self.project.get_mut(id) else {
            self.project.completions = completions;
            self.project.formatting = formatting;
            self.project.targets = progress;
            return;
        };
        if !is_script
            && (!continuous
                || !self.scrivenings_sessions[usize::from(secondary)].has_spanning_selection())
        {
            let pane = usize::from(secondary);
            style_selection::release_typing(
                ui,
                project_id,
                body,
                id,
                &item.text,
                continuous.then_some((pane, self.formatting_editors.continuous[pane].as_slice())),
            );
        }
        let previous_text = item.text.clone();
        let clipboard_action = smart_clipboard::history_action(ui, body);
        let screenplay_paste = script_view::screenplay_paste::take_request(ui, body);
        let mut screenplay_pasted = false;
        let ordinary_session_input = continuous
            && ui.is_enabled()
            && ui.memory(|memory| memory.has_focus(body))
            && scrivenings::has_ordinary_edit_input(ui);
        let before = (shared_history
            || ordinary_session_input
            || preservation.is_some()
            || rich_view::caret_preservation(ui.ctx(), body).is_some())
        .then(|| rich_view::TextSnapshot::capture(ui.ctx(), body, item));
        let session_replayed = continuous_view.as_ref()
            .and_then(|view| view.replay_history)
            .is_some_and(|redo| {
                let history = &mut self.scrivenings_sessions[usize::from(secondary)].history;
                if !history.can_replay(item, redo) {
                    return false;
                }
                history.replay(ui, body, item, redo);
                if let Some(cursor) =
                    TextEdit::load_state(ui.ctx(), body).and_then(|state| state.cursor.char_range())
                {
                    ui.data_mut(|data| data.insert_temp(body.with("find scroll"), cursor));
                }
                true
            });
        let replayed = if !session_replayed
            && shared_history
            && (self.shared_text_history.can_replay(item, false)
                || self.shared_text_history.can_replay(item, true))
            && ui.is_enabled()
            && (has_text_history_focus || rich_view::table_structure::has_focus(ui, body))
            && let Some(redo) = rich_view::history_shortcut(ui)
        {
            self.shared_text_history.replay(ui, body, item, redo)
        } else {
            false
        } || session_replayed;
        let formatting_changed = preservation.is_some_and(|command| command.apply(ui, body, item));
        let previous_title = item.title.clone();
        let mut changed_title_through_find = false;
        let heading = if let Some(view) = continuous_view.as_ref() {
            view.title_size.map(|size| {
                let title = scrivenings::title_id(id, secondary);
                changed_title_through_find = self.find.metadata(ui, title, &mut item.title, true);
                scrivenings::title_editor(ui, item, title, size)
            })
        } else {
            let heading = ui.add(
                TextEdit::singleline(&mut item.title)
                    .font(egui::TextStyle::Heading)
                    .frame(egui::Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .id(title_id),
            );
            ui.separator();
            if main_view && heading.enabled() {
                self.navigation_focus.targets.title(heading.id, secondary);
            }
            if title_return && heading.lost_focus() {
                ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
                ui.memory_mut(|memory| memory.request_focus(body));
                ui.ctx().request_repaint();
            }
            Some(heading)
        };
        if main_view && ui.is_enabled() {
            self.navigation_focus.targets.body(body, secondary, preferred);
        }
        let mut changed = formatting_changed
            || replayed
            || changed_title_through_find
            || previous_title != item.title;
        let mut palette_changed = false;
        let mut style_update = None;
        let mut opened_link = None;
        let mut automatic_edits = rich_view::AutomaticEdits::default();
        let editor_document = id;
        let id = body;
        if !continuous
            && let Some(timestamp) = manual_timestamp
            && ui.button("Insert Media Time Stamp").clicked()
        {
            rich_view::queue_timestamp(ui, id, &item.text, timestamp);
        }
        if heading.is_some_and(|heading| heading.has_focus())
            || ui.memory(|memory| memory.has_focus(id))
        {
            self.active_secondary = secondary;
        }
        let completion_settings = project_completion::EditorSettings {
            entries: &completions,
            format: script_format.as_ref(),
            automatic: self.preferences.automatic_completion,
            custom_only: self.preferences.completion_custom_list_only,
        };
        let typed_for_completion = completion_settings.automatic()
            && ui.is_enabled()
            && ui.memory(|memory| memory.has_focus(id))
            && ui.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Text(_) | egui::Event::Ime(egui::ImeEvent::Commit(_))
                    )
                })
            });
        let accepted =
            self.completion
                .complete(ui, item, id, &completion_settings, is_script && !continuous);
        if accepted && let Some(script) = &mut item.script {
            script.reconcile_text(&previous_text, &item.text);
        }
        let mut baseline = if accepted || replayed {
            item.text.clone()
        } else {
            previous_text.clone()
        };
        self.find.revision_settings = self.preferences.revisions;
        let find_replaced = if script_format.is_some() || continuous {
            self.find.body(ui, id, item)
        } else {
            self.find.table_body(ui, id, item)
        };
        changed |= find_replaced;
        let view = if continuous {
            rich_view::BodyView::Continuous(
                line_numbers,
                viewport.map(|viewport| (scroll, viewport)),
            )
        } else if let Some(pages) = pages {
            rich_view::BodyView::Pages(pages)
        } else {
            rich_view::BodyView::Pane {
                secondary,
                scroll,
                line_numbers,
            }
        };
        let mut paragraph_move_action = None;
        if let Some(format) = script_format.as_ref() {
            let script_was_missing = item.script.is_none();
            if baseline != item.text {
                if !find_replaced && let Some(rich) = &mut item.rich_text {
                    rich.reconcile(&baseline, &item.text);
                }
                if let Some(script) = &mut item.script {
                    script.reconcile(&baseline, &item.text, false, format);
                }
            }
            if script_was_missing {
                item.set_script_mode(false, format);
            }
            if screenplay_paste {
                screenplay_pasted = self.script_view.paste_screenplay(ui, body, item, format);
                changed |= screenplay_pasted;
            }
            let script_changed = self
                .script_view
                .draw_with_toolbar(ui, item, format, secondary, view, toolbar, zoom);
            if script_was_missing && !script_changed {
                item.script = None;
            }
            self.rich_editor.revision = self.script_view.revision;
            if let Some(change) = self.script_view.session_revision_removal.take() {
                self.rich_editor.session_revision_removal = Some(change);
            }
            changed |= script_changed;
        } else {
            if find_replaced {
                if let Some(script) = &mut item.script {
                    script.reconcile_text(&baseline, &item.text);
                }
                baseline.clone_from(&item.text);
            }
            let script_baseline = item.script.as_ref().map(|_| baseline.clone());
            let mut list_edited = false;
            let (text_changed, colors_changed, link, move_action, command) = self.rich_editor.draw_with_toolbar(
                ui,
                item,
                id,
                view,
                toolbar,
                &mut baseline,
                (
                    &mut self.preferences.text_palette,
                    &mut formatting,
                    &self.find.regex_undo,
                    (!replayed && before.is_some()).then_some(&mut automatic_edits),
                    !continuous,
                    (!continuous && !composition).then_some(&mut list_edited),
                    Some(text_links::Toolbar {
                        targets: &link_targets,
                        command: &mut link_command,
                    }),
                ),
            );
            if list_edited {
                self.find.clear_match();
            }
            style_update = command;
            paragraph_move_action = move_action;
            if let (Some(script), Some(before)) = (&mut item.script, script_baseline) {
                script.reconcile_text(&before, &item.text);
                automatic_edits.reconcile_script(&before);
            }
            if !continuous {
                self.find.observe_table_cell(ui, body, item);
            }
            changed |= text_changed;
            palette_changed = colors_changed;
            opened_link = link;
        }
        if let Some(slot) = toolbar_slot {
            slot.finish();
        }
        if ui.is_enabled() && ui.memory(|memory| memory.has_focus(body)) {
            self.typewriter_focus = Some((editor, body));
            self.completion.track_editor(item.id, body);
            if typed_for_completion && !accepted && previous_text != item.text {
                self.completion
                    .request_automatic(ui.ctx(), item, body, &completion_settings);
            }
        }
        if let Some(format) = script_format.as_ref()
            && let Some((element, line)) = self.script_view.completion_return.take()
        {
            changed |=
                project_completion::learn_on_return(&mut completions, format, element, &line);
        }
        let ordinary_session_edit = ordinary_session_input
            && previous_text != item.text
            && !find_replaced
            && !screenplay_pasted
            && paragraph_move_action.is_none();
        if !replayed && let Some(before) = before {
            if ordinary_session_edit {
                self.scrivenings_sessions[usize::from(secondary)]
                    .history
                    .record_frame(ui, body, item, before, clipboard_action, automatic_edits);
            } else if screenplay_pasted {
                self.shared_text_history.record_action(
                    ui,
                    body,
                    item,
                    before,
                    Some(script_view::screenplay_paste::ACTION),
                );
            } else {
                self.shared_text_history.record_frame(
                    ui,
                    body,
                    item,
                    before,
                    paragraph_move_action.or(clipboard_action),
                    automatic_edits,
                );
            }
        }
        let text_changed = previous_text != item.text;
        if typed_with_highlights && text_changed {
            self.search_highlights.hide(secondary);
            ui.ctx().request_repaint();
        }
        if text_changed && !find_replaced {
            self.find.clear_match();
        }
        if text_changed {
            if continuous {
                ui.ctx().request_repaint();
            }
            if ordinary {
                let focused = ui.is_enabled()
                    && ui.input(|input| input.focused)
                    && ui.memory(|memory| memory.has_focus(body));
                document_target_view::edited(
                    target,
                    focused,
                    &previous_text,
                    &item.text,
                    request_target_notification,
                );
                ui.ctx().request_repaint();
            }
            let old = scribbler::progress::Document {
                id: item.id,
                text: &previous_text,
                is_in_writing: in_writing && item.kind != Kind::Draft,
                included: item.included,
            };
            let updated = scribbler::progress::Document {
                text: &item.text,
                ..old
            };
            progress
                .get_or_insert_with(Default::default)
                .record_edit(&old, &updated);
        }
        changed |= text_changed;
        if changed {
            item.mark_body_modified();
        }
        if ordinary_session_edit || session_replayed {
            self.clear_standalone_body_history(ui.ctx(), editor_document);
        }
        changed |= annotation_color != formatting.last_inline_annotation_color;
        if self.project.revision_level != self.rich_editor.revision {
            self.project.revision_level = self.rich_editor.revision;
            changed = true;
        }
        self.project.targets = progress;
        self.project.completions = completions;
        self.project.formatting = formatting;
        if let Some((style, format)) = style_update {
            changed |= self.project.update_style(style, format);
        }
        if palette_changed {
            self.persist_preferences();
        }
        if !is_script {
            self.observe_text_tidying_editor(
                ui,
                editor_document,
                body,
                continuous.then_some(secondary),
            );
        }
        if stored != previous_zoom {
            if composition {
                self.project.editor_magnification.composition = stored;
            } else {
                self.project.editor_magnification.panes[usize::from(secondary)] = stored;
            }
            changed = true;
        }
        if changed {
            self.edited();
        }
        self.apply_title_selection(ui.ctx(), body);
        self.finish_binder_image_action(ui, editor_document, body);
        if ui.is_enabled() && !is_script {
            self.linked_comment_actions(ui, editor_document, body, secondary);
        }
        if link_command.is_some() {
            self.apply_text_link_command(ui, editor_document, secondary, link_command);
        }
        if let Some(link) = opened_link {
            self.open_text_link(ui.ctx(), editor_document, link, secondary);
        }
    }

    fn clear_standalone_body_history(&mut self, ctx: &egui::Context, document: Uuid) {
        self.shared_text_history.clear_document(document);
        self.find.regex_undo.clear_document(document);
        self.rich_editor.clear_document_history(document);
        let editors = [false, true]
            .map(|secondary| scrivenings::body_id(document, secondary))
            .into_iter()
            .chain(self.reference_panels.editor_body_ids(document))
            .chain(self.copyholders.editor_body_ids(document));
        for editor in editors {
            self.script_view.clear_editor_history(editor);
            if let Some(mut state) = TextEdit::load_state(ctx, editor) {
                state.clear_undoer();
                state.store(ctx, editor);
            }
        }
    }

    fn finish_binder_image_action(&mut self, ui: &egui::Ui, document: Uuid, body: Id) {
        use rich_view::BinderImageAction;

        let Some(action) = self.rich_editor.binder_image_action.take() else {
            return;
        };
        match action {
            BinderImageAction::Reveal(source) => {
                if self.project.get(source).is_some() {
                    self.reveal_reference_in_binder(
                        ui.ctx(),
                        ui.ctx().parent_viewport_id(),
                        Some(source),
                    );
                } else {
                    beep();
                }
            }
            BinderImageAction::Reload(image) => {
                self.rich_editor.reload_image(ui.ctx(), image);
            }
            BinderImageAction::Insert {
                source,
                range,
                dropped,
            } => {
                if !ui.is_enabled()
                    || !self.insert_binder_image(ui, document, body, source, range, dropped)
                {
                    beep();
                }
            }
        }
    }

    fn insert_binder_image(
        &mut self,
        ui: &egui::Ui,
        document: Uuid,
        body: Id,
        source: Uuid,
        range: std::ops::Range<usize>,
        dropped: bool,
    ) -> bool {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use scribbler::rich_text::ImageSource;

        let Some(source_document) = self.project.binder_image_document(source) else {
            return false;
        };
        let Ok(bytes) = self.project.binder_image_bytes(source) else {
            return false;
        };
        let Ok(pixels) = rich_view::decode_image(&bytes) else {
            return false;
        };
        let linked = !dropped || self.preferences.link_dropped_binder_images;
        let name = source_document.preferred_name();
        let image = if linked {
            let [width, height] = pixels.size.map(|dimension| dimension as u32);
            ImageSource::Binder(source_document.into_source(width, height))
        } else {
            ImageSource::Embedded(STANDARD.encode(bytes).into())
        };
        let in_writing = self.project.binder_parent_is_in_draft(document);
        let Some(item) = self.project.get_mut(document).filter(|item| {
            quick_reference_snapshots::text_item(item)
                && !item.script_mode()
                && (item.attachments.is_empty() || !item.text.is_empty())
        }) else {
            return false;
        };
        if item.text.get(range.clone()).is_none() {
            return false;
        }
        let before = rich_view::TextSnapshot::capture(ui.ctx(), body, item);
        let previous_text = item.text.clone();
        let cursor = item.text[..range.start].chars().count() + 1;
        if item
            .rich_text
            .get_or_insert_with(Default::default)
            .insert_inline_image(&mut item.text, range, name, image)
            .is_none()
        {
            return false;
        }
        rich_view::place_caret(ui.ctx(), body, cursor);
        self.shared_text_history.record(ui, body, item, before);
        item.mark_body_modified();
        let old = scribbler::progress::Document {
            id: document,
            text: &previous_text,
            is_in_writing: in_writing && item.kind != Kind::Draft,
            included: item.included,
        };
        let updated_text = item.text.clone();
        let updated = scribbler::progress::Document {
            text: &updated_text,
            ..old
        };
        let referring_title = item.title.clone();
        self.project
            .targets
            .get_or_insert_with(Default::default)
            .record_edit(&old, &updated);
        if linked && self.preferences.bookmark_linked_binder_image_origins {
            let organization = self
                .project
                .organization_state
                .get_or_insert_with(Default::default);
            let target = scribbler::organization::ReferenceTarget::Item(document);
            if !organization
                .bookmarks_for(Some(source))
                .any(|bookmark| bookmark.target == target)
            {
                let _ = organization.add_bookmark(Some(source), referring_title, target);
            }
        }
        self.find.clear_match();
        self.edited();
        ui.ctx().request_repaint();
        ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
        true
    }

    fn inspector_target(&mut self) -> Option<Uuid> {
        self.inspector_pinned = self
            .inspector_pinned
            .filter(|id| self.project.get(*id).is_some());
        self.inspector_pinned
            .or_else(|| {
                if let Some(second) = self.inspector_pane {
                    let current = self.scrivenings_sessions[usize::from(second)]
                        .current
                        .or_else(|| self.board.selected_card(second));
                    if current.is_some_and(|id| self.project.get(id).is_some()) {
                        return current;
                    }
                }
                if self.inspector_pane.unwrap_or(self.active_secondary) {
                    self.secondary.or(self.selected)
                } else {
                    self.selected
                }
            })
            .filter(|id| self.project.get(*id).is_some())
    }

    fn details(&mut self, ui: &mut egui::Ui) {
        let target = self.inspector_target();
        let header = egui::Frame::new()
            .fill(if self.inspector_pane.is_some() {
                editor_lock::lock_shade(ui.visuals().dark_mode)
            } else {
                Color32::TRANSPARENT
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut bounds = ui.available_rect_before_wrap();
                    bounds.max.y = bounds.min.y + ui.spacing().interact_size.y;
                    let hit = ui.interact(
                        bounds,
                        ui.make_persistent_id("inspector header"),
                        egui::Sense::click(),
                    );
                    let sections = [
                        (InspectorTab::Notes, "Notes"),
                        (InspectorTab::Bookmarks, "Bookmarks"),
                        (InspectorTab::Metadata, "Metadata"),
                        (InspectorTab::Snapshots, "Snapshots"),
                        (InspectorTab::Annotations, "Annotations"),
                    ];
                    let name = sections
                        .iter()
                        .find_map(|(tab, name)| (*tab == self.inspector_tab).then_some(*name))
                        .unwrap_or("Notes");
                    egui::ComboBox::from_id_salt("inspector section")
                        .selected_text(tr(name))
                        .width(95.0)
                        .show_ui(ui, |ui| {
                            for (tab, label) in sections {
                                ui.selectable_value(&mut self.inspector_tab, tab, tr(label));
                            }
                        })
                        .response
                        .on_hover_text(tr("Inspector section"));
                    let pinned = self.inspector_pinned.is_some();
                    let pin_clicked = ui
                        .add_enabled_ui(target.is_some(), |ui| {
                            toolbar_icon(
                                ui,
                                ToolbarIcon::Pin,
                                if pinned { "Unpin Item" } else { "Pin Item" },
                                Some(pinned),
                            )
                            .clicked()
                        })
                        .inner;
                    if pin_clicked {
                        self.inspector_pinned = if pinned { None } else { target };
                        self.inspector_pane = None;
                    }
                    let locked = self.inspector_pane.is_some();
                    if self.secondary.is_some()
                        && toolbar_icon(
                            ui,
                            ToolbarIcon::Lock,
                            if locked {
                                "Unlock Inspector from Editor"
                            } else {
                                "Lock Inspector to Editor"
                            },
                            Some(locked),
                        )
                        .clicked()
                    {
                        self.toggle_inspector_binding(self.active_secondary);
                    }
                    hit
                })
            });
        if self.secondary.is_some() {
            header.inner.inner.context_menu(|ui| {
                let label = if self.inspector_pane.is_some() {
                    "Unlock Inspector from Editor"
                } else {
                    "Lock Inspector to Editor"
                };
                if ui.button(tr(label)).clicked() {
                    self.toggle_inspector_binding(self.active_secondary);
                    ui.close();
                }
            });
        }
        let target = self.inspector_target();
        self.snapshot_inspector.target(target);

        if self.inspector_tab == InspectorTab::Bookmarks {
            ui.push_id("inspector bookmarks", |ui| {
                self.inspector_bookmarks(ui, target);
            });
            return;
        }
        self.organization_view.clear_inspector_preview();
        let Some(id) = target else {
            ui.label(tr("Select an item to inspect."));
            return;
        };
        if self.inspector_tab == InspectorTab::Snapshots {
            ui.push_id(id, |ui| {
                if let Some(item) = self.project.get(id) {
                    ui.strong(&item.title);
                }
                self.inspector_snapshots(ui, id);
            });
            self.snapshot_prompts(ui.ctx());
            return;
        }

        let inherited = self.project.inherited_section(id);
        let mut definitions = self.project.metadata.clone();
        let mut export = None;
        let mut changed = false;
        let scope = Id::new(("inspector document", ui.ctx().viewport_id(), id));
        ui.scope_builder(egui::UiBuilder::new().id(scope), |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if let Some(item) = self.project.get(id) {
                    ui.strong(&item.title);
                }
                let synopsis = if self.inspector_tab == InspectorTab::Notes {
                    let id = ui.make_persistent_id("inspector synopsis");
                    let target = egui::Id::new((ui.ctx().viewport_id(), "inspector synopsis zoom"));
                    let mut stored = self.project.editor_magnification.synopsis;
                    let (scale, _) = editor_zoom::text(
                        ui,
                        target,
                        id,
                        &mut stored,
                        f32::from(self.preferences.default_text_zoom),
                        false,
                        false,
                    );
                    if stored != self.project.editor_magnification.synopsis {
                        self.project.editor_magnification.synopsis = stored;
                        changed = true;
                    }
                    Some((id, scale))
                } else {
                    None
                };
                let Some(item) = self.project.get_mut(id) else {
                    return;
                };
                let mut item_changed = false;
                match self.inspector_tab {
                    InspectorTab::Notes => {
                        let (updated, response) = option_field(ui, tr("Synopsis"), &mut item.synopsis, synopsis.unwrap());
                        inspector_keyboard::request_widget(ui, inspector_keyboard::Section::Synopsis, id, &response);
                        if updated {
                            item.mark_synopsis_modified();
                            changed = true;
                        }
                        item_changed |= metadata_view::item_labels(ui, &definitions, item);
                    }
                    InspectorTab::Metadata => {
                        item_changed |= ui
                            .checkbox(&mut item.included, tr("Include in output"))
                            .changed();
                        item_changed |=
                            metadata_view::item_fields(ui, &mut definitions, item, inherited);
                        if !item.attachments.is_empty() {
                            ui.collapsing(tr("Attachments"), |ui| {
                                for attachment in &item.attachments {
                                    if ui.button(tr("Export {name}…").replace("{name}", &attachment.name)).clicked()
                                    {
                                        export = Some(attachment.clone());
                                    }
                                }
                            });
                        }
                    }
                    InspectorTab::Snapshots => {
                        unreachable!("snapshots handled before borrowing item")
                    }
                    InspectorTab::Annotations => {
                        if let Some(rich) = item.rich_text.as_mut().filter(|rich| {
                            rich.annotations().iter().any(|note| note.kind.is_inline())
                        }) {
                            item_changed |= rich_view::inline_annotations(ui, rich, &item.text);
                        }
                    }
                    InspectorTab::Bookmarks => {
                        unreachable!("bookmarks handled before borrowing item")
                    }
                }
                if item_changed {
                    item.mark_modified();
                    changed = true;
                }
                if self.inspector_tab == InspectorTab::Notes {
                    self.inspector_note_links(ui, id);
                } else if self.inspector_tab == InspectorTab::Metadata {
                    ui.separator();
                    ui.strong(tr("Tags (Keywords)"));
                    self.inspector_keywords(ui, id);
                    changed |= self.edit_document_tags(ui, id, tr("Edit Tags"));
                    changed |= self.inspector_story_books(ui, id);
                    self.inspector_document_backlinks(ui, id);
                    self.inspector_story_scenes(ui, id);
                    self.inspector_document_map_pins(ui, id);
                } else if self.inspector_tab == InspectorTab::Annotations {
                    self.inspector_linked_comments(ui, id);
                }
            });
        });
        if self.project.metadata.story_categories != definitions.story_categories {
            self.project.metadata.story_categories = definitions.story_categories;
            self.refresh_project_search(true);
        }
        if changed {
            self.edited();
        }
        if let Some(attachment) = export {
            self.export_attachment(&attachment);
        }
    }

    fn purge_confirmed_trash(&mut self, prompt: TrashPrompt) {
        let changed = match prompt {
            TrashPrompt::All => self.project.empty_trash(),
            TrashPrompt::Selected(ids) => self.project.purge_trash_items(&ids),
        };
        if changed {
            self.edited();
            self.refresh_project_search(true);
            if self
                .selected
                .is_some_and(|id| self.project.get(id).is_none())
            {
                let trash = self
                    .project
                    .items
                    .iter()
                    .find(|item| item.kind == Kind::Trash)
                    .map(|item| item.id);
                self.open_in_pane(trash, false);
            }
            if self
                .secondary
                .is_some_and(|id| self.project.get(id).is_none())
            {
                self.close_split();
            }
            self.binder_selection
                .retain(|id| self.project.get(*id).is_some());
            if self.binder_selection.len() < 2 {
                self.binder_selection.clear();
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.append_selection_dialog(ctx);
        if self.pending.is_some() {
            egui::Window::new(tr("Save project changes?"))
                .id(egui::Id::new("Save project changes?"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(&self.project.title);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Save")).clicked() && self.save_with_snapshots(false) {
                            let action = self.pending.take().expect("pending action");
                            self.proceed(action, ctx);
                        }
                        if ui.button(tr("Discard Changes")).clicked() {
                            let action = self.pending.take().expect("pending action");
                            self.proceed(action, ctx);
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            self.pending = None;
                        }
                    });
                });
        }

        if let Some((project, _)) = &self.upgrade {
            let mut decision = None;
            egui::Window::new(tr("Upgrade Project?"))
                .id(egui::Id::new("Upgrade Project?"))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(&project.title);
                    ui.label(tr("Scribbler will save a complete backup before upgrading this project."));
                    ui.horizontal(|ui| {
                        if ui.button(tr("Cancel")).clicked() {
                            decision = Some(false);
                        }
                        if ui.button(tr("Back Up and Upgrade")).clicked() {
                            decision = Some(true);
                        }
                    });
                });
            if let Some(confirmed) = decision {
                self.resolve_upgrade(confirmed);
            }
        }

        if let Some(mut selected) = self.compile_selection.take() {
            let mut open = true;
            let mut export = false;
            let mut save_only = false;
            let mut cancel = false;
            egui::Window::new(tr("Compile"))
                .id(egui::Id::new("Compile"))
                .open(&mut open)
                .vscroll(true)
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    self.compile_settings.normalize_kindle_destination();
                    self.compile_settings.normalize_epub2_destination();
                    let legacy_mobi = self.compile_settings.legacy_mobi_eligible();
                    let epub2 = self.compile_settings.epub2_eligible();
                    let mut output = self.compile_settings.format;
                    let format = &mut output;
                    localized_labeled_combo(ui, "Output format", tr(format.name()), |ui| {
                        for option in compile_destinations(self.pandoc_word_available) {
                            if (option != CompileFormat::LegacyMobi || legacy_mobi)
                                && (option != CompileFormat::Epub2 || epub2)
                            {
                                ui.selectable_value(format, option, tr(option.name()));
                            }
                        }
                    });
                    let format = output;
                    let entering_rtfd = format == CompileFormat::Rtfd
                        && self.compile_settings.format != format;
                    self.compile_settings.switch_output(format);
                    if entering_rtfd {
                        self.compile_open_after_export = self.preferences.compile_open_rtfd;
                    }
                    let shared_path = self.shared_compile_formats_path();
                    if self.compile_format_editor.draw(
                        ui,
                        &mut self.compile_settings,
                        shared_path.as_deref(),
                        self.project.legacy_compile_archive.as_ref(),
                    ) {
                        self.compile_settings.normalize_kindle_destination();
                        self.compile_settings.normalize_epub2_destination();
                        self.save_compile_format_catalog();
                    }
                    let format = self.compile_settings.format;
                    let kindle_available = if format.is_kindle() {
                        self.kindle_setup(ui)
                    } else {
                        self.kindle_availability = None;
                        true
                    };
                    let pandoc_word = format == CompileFormat::PandocWord;
                    let pandoc_docbook = format == CompileFormat::PandocDocBook;
                    let pandoc_epub = format == CompileFormat::PandocEpub;
                    let requires_pandoc = pandoc_word || pandoc_docbook || pandoc_epub;
                    let multimarkdown_web_page = format == CompileFormat::MultiMarkdownWebPage;
                    let latex = format.is_multimarkdown_latex();
                    let latex_pdf = format == CompileFormat::MultiMarkdownPdf;
                    let requires_multimarkdown = multimarkdown_web_page || format.is_multimarkdown_opendocument() || latex;
                    let engine_available = !latex_pdf || self.compile_settings.multimarkdown_pdf_engine_available();
                    if !engine_available {
                        ui.label(if self.compile_settings.preset() == CompilePreset::LatexManuscriptCourier {
                            "Install XeLaTeX or pdfLaTeX to typeset the PDF."
                        } else {
                            "Install pdfLaTeX to typeset the PDF."
                        });
                    }
                    if requires_multimarkdown && !self.multimarkdown_html_available {
                        ui.label(tr("Install MultiMarkdown and make sure it is on PATH, then reopen Compile."));
                    }
                    if format == CompileFormat::WebPage {
                        rich_web_page_options(ui, &mut self.compile_settings);
                    }
                    if multimarkdown_web_page {
                        ui.checkbox(
                            &mut self.compile_settings.multimarkdown_compatibility,
                            "Markdown compatibility mode",
                        );
                    }
                    let markdown_output = format.is_markdown();
                    if requires_pandoc && !self.pandoc_word_available {
                        ui.label(tr("Install Pandoc and make sure it is on PATH, then reopen Compile."));
                    }
                    let scope = (
                        self.compile_settings.scope,
                        self.compile_settings.include_scope_heading,
                        self.compile_settings.inclusion,
                    );
                    self.compile_options(ui);
                    ui.collapsing("Supplementary Text", |ui| {
                        ui.checkbox(
                            &mut self.compile_settings.notes_after_text,
                            "Place notes after main text",
                        );
                        ui.checkbox(
                            &mut self.compile_settings.suppress_section_subtitles,
                            "Omit section subtitles",
                        );
                    });
                    if pandoc_word {
                        let toc_depth = &mut self.compile_settings.pandoc_word_toc_depth;
                        let mut include_toc = toc_depth.is_some();
                        if ui.checkbox(&mut include_toc, "Include table of contents").changed() {
                            *toc_depth = include_toc.then_some(3);
                        }
                        if let Some(depth) = toc_depth {
                            ui.add(egui::Slider::new(depth, 1..=6).text("Table of contents depth"));
                        }
                    }
                    if pandoc_docbook {
                        let docbook = &mut self.compile_settings.pandoc_docbook;
                        ui.add(egui::DragValue::new(&mut docbook.heading_shift).prefix("Heading-level shift: "));
                        ui.checkbox(&mut docbook.retain_source, "Keep Markdown source and resources");
                    }
                    if pandoc_epub {
                        compile_format_view::pandoc_epub_design(ui, &mut self.compile_settings.pandoc_epub_design);
                        let epub = &mut self.compile_settings.pandoc_epub;
                        ui.add(egui::DragValue::new(&mut epub.heading_shift).prefix("Heading-level shift: "));
                        ui.add(egui::Slider::new(&mut epub.split_level, 1..=6).text("Chapter split level"));
                        ui.checkbox(&mut epub.contents, "Include table of contents");
                        ui.add_enabled(
                            epub.contents,
                            egui::Slider::new(&mut epub.contents_depth, 1..=6).text("Table of contents depth"),
                        );
                        let selected = match epub.cover {
                            EbookCoverSource::Item(id) => self.project.get(id)
                                .map_or("Unavailable image", |item| item.title.as_str()),
                            _ => "No cover image",
                        };
                        egui::ComboBox::from_label("Cover image").selected_text(selected).show_ui(ui, |ui| {
                            ui.selectable_value(&mut epub.cover, EbookCoverSource::None, "No cover image");
                            for root in self.project.items.iter().filter(|item| item.kind != Kind::Trash) {
                                for item in std::iter::once(root).chain(walk(&root.children)) {
                                    if let Some(image) = ebook_cover_image(item) {
                                        ui.selectable_value(&mut epub.cover, EbookCoverSource::Item(item.id), &item.title)
                                            .on_hover_text(&image.name);
                                    }
                                }
                            }
                        });
                        ui.checkbox(&mut epub.custom_identifier, "Use custom identifier");
                        ui.add_enabled_ui(epub.custom_identifier, |ui| {
                            compile_text_field(ui, "Identifier", "Automatic", &mut epub.identifier);
                        });
                        compile_text_field(ui, "Language", "en", &mut epub.language);
                        ui.checkbox(&mut epub.retain_source, "Keep Markdown source and resources");
                    }
                    if markdown_output {
                        let fixed_syntax = self.compile_settings.fixed_markdown_syntax();
                        let available_layouts = self.compile_settings.rich_section_layouts();
                        let markdown = &mut self.compile_settings.markdown;
                        ui.checkbox(&mut markdown.convert_links, "Convert hyperlinks");
                        ui.checkbox(&mut markdown.convert_rich_text, "Convert rich text");
                        let mut convert_tables =
                            markdown.convert_tables_and_lists || markdown.convert_rich_text;
                        if ui
                            .add_enabled(
                                !markdown.convert_rich_text,
                                egui::Checkbox::new(
                                    &mut convert_tables,
                                    "Convert tables and lists",
                                ),
                            )
                            .changed()
                        {
                            markdown.convert_tables_and_lists = convert_tables;
                        }
                        ui.add_enabled_ui(convert_tables, |ui| {
                            let paragraph_styles =
                                self.project.formatting.styles.iter().filter(|style| {
                                    style.kind.is_paragraph()
                                });
                            let selected = paragraph_styles
                                .clone()
                                .find(|style| Some(style.id) == markdown.table_caption_style)
                                .map_or("None", |style| style.name.as_str());
                            egui::ComboBox::from_label("Table caption style")
                                .selected_text(selected)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut markdown.table_caption_style,
                                        None,
                                        "None",
                                    );
                                    for style in paragraph_styles {
                                        ui.selectable_value(
                                            &mut markdown.table_caption_style,
                                            Some(style.id),
                                            &style.name,
                                        );
                                    }
                                });
                        });
                        ui.add_enabled_ui(markdown.convert_rich_text, |ui| {
                            ui.checkbox(
                                &mut markdown.escape_special_characters,
                                "Escape special characters",
                            );
                        });
                        if !self.project.formatting.styles.is_empty() {
                            ui.collapsing("Style Transformations", |ui| {
                                for style in &self.project.formatting.styles {
                                    egui::CollapsingHeader::new(&style.name)
                                        .id_salt(style.id)
                                        .show(ui, |ui| {
                                            let previous = markdown
                                                .style_rules
                                                .get(&style.id)
                                                .cloned()
                                                .unwrap_or_default();
                                            let mut rule = previous.clone();
                                            ui.checkbox(&mut rule.remove, "Remove styled text");
                                            ui.add_enabled_ui(!rule.remove, |ui| {
                                                let mut raw =
                                                    markdown.raw_markup_styles.contains(&style.id);
                                                if ui
                                                    .add_enabled(
                                                        markdown.convert_rich_text,
                                                        egui::Checkbox::new(
                                                            &mut raw,
                                                            "Treat as raw markup",
                                                        ),
                                                    )
                                                    .changed()
                                                {
                                                    if raw {
                                                        markdown.raw_markup_styles.insert(style.id);
                                                    } else {
                                                        markdown
                                                            .raw_markup_styles
                                                            .remove(&style.id);
                                                    }
                                                }
                                                style_affix_field(ui, "Prefix", &mut rule.prefix);
                                                style_affix_field(ui, "Suffix", &mut rule.suffix);
                                                if style.kind.is_paragraph() {
                                                    style_affix_field(
                                                        ui,
                                                        "Paragraph prefix",
                                                        &mut rule.paragraph_prefix,
                                                    );
                                                    style_affix_field(
                                                        ui,
                                                        "Paragraph suffix",
                                                        &mut rule.paragraph_suffix,
                                                    );
                                                }
                                            });
                                            if rule != previous {
                                                if rule == Default::default() {
                                                    markdown.style_rules.remove(&style.id);
                                                } else {
                                                    markdown.style_rules.insert(style.id, rule);
                                                }
                                            }
                                        });
                                }
                            });
                        }
                        let mut fixed = markdown.heading_level.is_some();
                        if ui
                            .checkbox(&mut fixed, "Use a fixed default heading level")
                            .changed()
                        {
                            markdown.heading_level = fixed.then_some(1);
                        }
                        if let Some(level) = &mut markdown.heading_level {
                            ui.add(egui::Slider::new(level, 0..=6).text("Heading level"));
                        }
                        ui.checkbox(&mut markdown.closing_hashes, "Add closing heading hashes");
                        ui.collapsing("Section Layout Headings", |ui| {
                            let layouts = available_layouts.map_or_else(
                                || SECTION_LAYOUT_OPTIONS.into_iter().flatten().collect::<Vec<_>>(),
                                |layouts| layouts.to_vec(),
                            );
                            for layout in layouts.into_iter().filter(|layout| layout.has_title())
                            {
                                let previous = markdown.layout_headings.get(&layout).copied();
                                let mut heading = previous;
                                let label = match heading {
                                    None => "Format default".to_owned(),
                                    Some(MarkdownHeadingLevel::Automatic) => "Automatic".to_owned(),
                                    Some(MarkdownHeadingLevel::Fixed(0)) => "No hashes".to_owned(),
                                    Some(MarkdownHeadingLevel::Fixed(level)) => {
                                        format!("Level {level}")
                                    }
                                };
                                egui::ComboBox::from_label(section_layout_name(Some(layout)))
                                    .selected_text(label)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut heading, None, "Format default");
                                        ui.selectable_value(
                                            &mut heading,
                                            Some(MarkdownHeadingLevel::Automatic),
                                            "Automatic",
                                        );
                                        ui.selectable_value(
                                            &mut heading,
                                            Some(MarkdownHeadingLevel::Fixed(0)),
                                            "No hashes",
                                        );
                                        for level in 1..=6 {
                                            ui.selectable_value(
                                                &mut heading,
                                                Some(MarkdownHeadingLevel::Fixed(level)),
                                                format!("Level {level}"),
                                            );
                                        }
                                    });
                                if heading != previous {
                                    if let Some(heading) = heading {
                                        markdown.layout_headings.insert(layout, heading);
                                    } else {
                                        markdown.layout_headings.remove(&layout);
                                    }
                                }
                            }
                        });
                        if let Some(syntax) = fixed_syntax {
                            if !requires_pandoc {
                                ui.label(match syntax {
                                    MarkdownSyntax::MultiMarkdown => "Markdown syntax: MultiMarkdown",
                                    MarkdownSyntax::Pandoc => "Markdown syntax: Pandoc",
                                });
                            }
                        } else {
                            ui.horizontal(|ui| {
                                ui.label("Markdown syntax");
                                ui.selectable_value(
                                    &mut markdown.syntax,
                                    MarkdownSyntax::MultiMarkdown,
                                    "MultiMarkdown",
                                );
                                ui.selectable_value(
                                    &mut markdown.syntax,
                                    MarkdownSyntax::Pandoc,
                                    "Pandoc",
                                );
                            });
                        }
                        ui.collapsing(tr("Project Metadata"), |ui| {
                            let _ = markdown_metadata_rows(
                                ui,
                                &mut self.compile_settings.markdown_project_metadata.0,
                            );
                        });
                        ui.collapsing(tr("Format Metadata"), |ui| {
                            if let Some(removed) =
                                markdown_metadata_rows(ui, &mut markdown.metadata)
                                && let Some(position) = &mut markdown.metadata_insertion
                                && removed < *position
                            {
                                *position -= 1;
                            }
                            markdown_metadata_insertion(
                                ui,
                                &markdown.metadata,
                                &mut markdown.metadata_insertion,
                            );
                        });
                    }
                    if latex {
                        use scribbler::compile::LatexFraming;
                        let settings = &mut self.compile_settings.latex;
                        ui.collapsing("LaTeX Framing and Resources", |ui| {
                            egui::ComboBox::from_label("Framing")
                                .selected_text(latex_framing_name(settings.framing))
                                .show_ui(ui, |ui| {
                                    for framing in [LatexFraming::Preset, LatexFraming::Fragment, LatexFraming::Metadata, LatexFraming::Class, LatexFraming::Custom] {
                                        ui.selectable_value(&mut settings.framing, framing, latex_framing_name(framing));
                                    }
                                });
                            if settings.framing == LatexFraming::Class {
                                compile_text_field(ui, "Document class", "Preset class (e.g. memoir)", &mut settings.document_class);
                            }
                            if settings.framing == LatexFraming::Custom {
                                for (label, value) in [
                                    ("LaTeX Leader", &mut settings.leader),
                                    ("LaTeX Begin", &mut settings.begin),
                                    ("LaTeX Footer", &mut settings.footer),
                                ] {
                                    ui.label(label);
                                    ui.text_edit_multiline(value);
                                }
                            }
                            compile_text_field(ui, "Support directory", "Project directory", &mut settings.support_directory);
                            if latex_pdf {
                                ui.checkbox(&mut settings.show_pdf_log, "Show PDF Log");
                            }
                        });
                        ui.collapsing("Resolved LaTeX Metadata", |ui| {
                            let preview = self.compile_settings.multimarkdown_latex_metadata(
                                &self.project,
                                self.selected_compile_items(&selected),
                                &self.compile_title_fallback(),
                                Some(&self.preferences.author),
                            );
                            ui.add(egui::Label::new(egui::RichText::new(preview).monospace()).selectable(true));
                        });
                    }
                    if format == CompileFormat::PlainText {
                        plain_text_reference_options(ui, &mut self.compile_settings);
                        ui.collapsing("Footnotes", |ui| {
                            let settings = &mut self.compile_settings;
                            ui.checkbox(&mut settings.omit_footnotes, "Omit footnotes");
                            let options = &mut settings.plain_text_notes;
                            ui.add_enabled_ui(!settings.omit_footnotes, |ui| {
                                ui.checkbox(&mut options.inline, "Embed footnotes inline");
                                if options.inline {
                                    for (label, marker) in [
                                        ("Note prefix", &mut options.prefix),
                                        ("Note suffix", &mut options.suffix),
                                        ("Paragraph prefix", &mut options.paragraph_prefix),
                                        ("Paragraph suffix", &mut options.paragraph_suffix),
                                    ] {
                                        ui.label(label);
                                        ui.text_edit_multiline(marker);
                                    }
                                } else {
                                    ui.checkbox(
                                        &mut options.period_numbering,
                                        "Use periods in endnote numbering",
                                    );
                                    ui.checkbox(&mut options.separator, "Add endnote separator");
                                }
                            });
                        });
                    }
                    if format == CompileFormat::Pdf {
                        ui.checkbox(
                            &mut self.compile_settings.pdf_section_links,
                            "Add links to source items",
                        );
                    }
                    if matches!(format, CompileFormat::Print | CompileFormat::Pdf) {
                        ui.collapsing("Endnotes", |ui| {
                            let settings = &mut self.compile_settings;
                            ui.checkbox(
                                &mut settings.paged_endnotes,
                                "Gather footnotes as endnotes",
                            );
                            ui.checkbox(&mut settings.omit_footnotes, "Omit footnotes");
                            if !settings.paged_endnotes && !settings.omit_footnotes {
                                use scribbler::print::FootnoteDivider;
                                let divider = &mut settings.page_layout.footnote_divider;
                                egui::ComboBox::from_label("Footnote divider")
                                    .selected_text(divider.name())
                                    .show_ui(ui, |ui| {
                                        for style in FootnoteDivider::ALL {
                                            ui.selectable_value(divider, style, style.name());
                                        }
                                    });
                            }
                        });
                    }
                    if format == CompileFormat::Fountain {
                        fountain_compile_options(ui, &mut self.compile_settings.fountain);
                    }
                    if format == CompileFormat::FinalDraft {
                        let settings = &mut self.compile_settings;
                        ui.add_enabled_ui(settings.fdx_allows_title_page(&self.project), |ui| {
                            ui.checkbox(&mut settings.fdx_first_document_title_page, "Use first document as title page");
                        });
                        ui.checkbox(&mut settings.fdx_scene_titles, "Use Binder titles as scene titles");
                        ui.checkbox(&mut settings.fdx_scene_summaries, "Use synopses as scene summaries");
                        let mut comments = !settings.omit_comments;
                        let comments_label = if settings.is_fdx_screenplay() {
                            "Export comments and inline annotations as script notes"
                        } else {
                            "Export comments as script notes"
                        };
                        if ui.checkbox(&mut comments, comments_label).changed() {
                            settings.omit_comments = !comments;
                        }
                        let mut footnotes = !settings.omit_footnotes;
                        if ui.checkbox(&mut footnotes, "Export footnotes as script notes").changed() {
                            settings.omit_footnotes = !footnotes;
                        }
                        let mut revisions = settings.fdx_include_revisions();
                        if ui.checkbox(&mut revisions, "Include Revision Colors from Settings").changed() {
                            if settings.is_fdx_screenplay() {
                                settings.fdx_screenplay_revisions = Some(revisions);
                            } else {
                                settings.include_revision_colors = revisions;
                            }
                        }
                        let mut keep_together = settings.fdx_keep_sentences_together();
                        if ui.checkbox(&mut keep_together, "Keep action and dialogue sentences together at page breaks").changed() {
                            settings.fdx_keep_sentences_together = Some(keep_together);
                        }
                    }
                    if format.is_ebook() {
                        ui.collapsing("Endnotes", |ui| {
                            ui.checkbox(
                                &mut self.compile_settings.omit_footnotes,
                                "Omit footnotes",
                            );
                        });
                    }
                    if markdown_output {
                        ui.checkbox(&mut self.compile_settings.omit_footnotes, "Omit footnotes");
                    }
                    if format.is_word_processing() {
                        let settings = &mut self.compile_settings;
                        ui.checkbox(&mut settings.omit_footnotes, "Omit footnotes");
                        ui.checkbox(&mut settings.remove_hyperlinks, "Remove hyperlinks");
                        ui.checkbox(&mut settings.omit_comments, "Omit comments");
                        if format == CompileFormat::Rtfd {
                            ui.checkbox(&mut settings.rtfd_embed_linked_images, "Embed linked images");
                            ui.add_enabled_ui(!settings.omit_footnotes, |ui| {
                                ui.collapsing("Endnotes", |ui| {
                                    compile_format_view::rtfd_endnotes(ui, &mut settings.rtfd_endnotes);
                                });
                            });
                        }
                        if format == CompileFormat::Odt {
                            ui.checkbox(
                                &mut settings.odt_flatten_annotations,
                                "Flatten footnotes and comments to text",
                            );
                        }
                        ui.collapsing("Section bookmarks", |ui| {
                            for layout in SECTION_LAYOUT_OPTIONS.into_iter().flatten() {
                                let mut enabled = !settings.word_bookmark_exclusions.contains(&layout);
                                if ui.checkbox(&mut enabled, section_layout_name(Some(layout))).changed() {
                                    if enabled {
                                        settings.word_bookmark_exclusions.remove(&layout);
                                    } else {
                                        settings.word_bookmark_exclusions.insert(layout);
                                    }
                                }
                            }
                        });
                    }
                    if format == CompileFormat::PlainText || markdown_output {
                        ui.collapsing("Inspector Comments", |ui| {
                            let settings = &mut self.compile_settings;
                            ui.checkbox(&mut settings.omit_comments, "Omit comments");
                            let mut use_template = settings.comment_template.is_some();
                            if ui.checkbox(&mut use_template, "Use format for comments").changed() {
                                settings.comment_template = use_template.then(|| settings.default_comment_template().to_owned());
                            }
                            if let Some(template) = &mut settings.comment_template {
                                ui.text_edit_multiline(template);
                                ui.label("<$lnk> Selected text · <$cmt> Comment · <$n> Number · <$date> Date · <$author> Author");
                            }
                        });
                    }
                    ui.collapsing("Inline Annotations", |ui| {
                        let settings = &mut self.compile_settings;
                        ui.checkbox(
                            &mut settings.include_inline_annotations,
                            "Include inline annotations",
                        );
                        if markdown_output {
                            ui.checkbox(
                                &mut settings.markdown.html_inline_annotations,
                                "Use HTML with editor colors",
                            );
                        }
                        if !markdown_output || !settings.markdown.html_inline_annotations {
                            let mut custom = settings.inline_annotation_markers.is_some();
                            if ui
                                .checkbox(&mut custom, "Use custom annotation markers")
                                .changed()
                            {
                                settings.inline_annotation_markers = custom.then(|| {
                                    settings.default_annotation_markers().map(str::to_owned)
                                });
                            }
                            if let Some([prefix, suffix]) = &mut settings.inline_annotation_markers
                            {
                                ui.horizontal(|ui| {
                                    ui.label("Prefix");
                                    ui.text_edit_singleline(prefix);
                                    ui.label("Suffix");
                                    ui.text_edit_singleline(suffix);
                                });
                            }
                        }
                    });
                    ui.collapsing("Statistics", |ui| {
                        let options = &mut self.compile_settings.statistics_options;
                        ui.checkbox(&mut options.main_text, "Count main text");
                        ui.checkbox(&mut options.notes, "Count exported notes");
                        ui.checkbox(&mut options.synopsis, "Count exported synopses");
                        ui.checkbox(&mut options.footnotes, "Count exported footnotes");
                        ui.checkbox(
                            &mut options.comments,
                            "Count exported comments and annotations",
                        );
                        ui.checkbox(&mut options.include_front_matter, "Count front matter");
                        ui.checkbox(&mut options.include_back_matter, "Count back matter");
                        ui.checkbox(
                            &mut options.omit_spaces,
                            "Exclude spaces from character count",
                        );
                    });
                    if scope.0 != self.compile_settings.scope || scope.2 != self.compile_settings.inclusion {
                        selected = self.default_compile_selection();
                    } else if scope.1 != self.compile_settings.include_scope_heading
                        && let Some(id) = self.compile_settings.scope
                    {
                        if self.compile_settings.include_scope_heading {
                            if self.default_compile_selection().contains(&id) {
                                selected.push(id);
                            }
                        } else {
                            selected.retain(|selected| *selected != id);
                        }
                    }
                    let matter_ids: Vec<_> = self
                        .matter_items(self.compile_settings.front)
                        .into_iter()
                        .chain(self.matter_items(self.compile_settings.back))
                        .map(|item| item.id)
                        .collect();
                    let draft = self
                        .draft_items()
                        .into_iter()
                        .filter(|item| !matter_ids.contains(&item.id))
                        .map(|item| (item.id, item.title.clone()))
                        .collect::<Vec<_>>();
                    egui::ScrollArea::vertical()
                        .max_height(250.0)
                        .show(ui, |ui| {
                            for (id, title) in draft {
                                ui.horizontal(|ui| {
                                    let mut included = selected.contains(&id);
                                    if ui.checkbox(&mut included, title).changed() {
                                        if included {
                                            selected.push(id);
                                        } else {
                                            selected.retain(|selected| *selected != id);
                                        }
                                    }
                                    if included {
                                        let mut layout =
                                            self.compile_settings.item_layout(id);
                                        let previous = layout;
                                        egui::ComboBox::from_id_salt(("section layout", id))
                                            .selected_text(compile_section_layout_name(&self.compile_settings, layout))
                                            .show_ui(ui, |ui| {
                                                for option in section_layout_choices(&self.compile_settings, previous) {
                                                    ui.selectable_value(
                                                        &mut layout,
                                                        option,
                                                        compile_section_layout_name(&self.compile_settings, option),
                                                    );
                                                }
                                            });
                                        if layout != previous {
                                            self.compile_settings.set_item_layout(id, layout);
                                        }
                                    }
                                });
                            }
                        });
                    #[cfg(target_os = "macos")]
                    if format != CompileFormat::Print {
                        self.compile_viewer_options(ui, format);
                    }
                    let action = if format == CompileFormat::Print {
                        "Print…"
                    } else {
                        "Export…"
                    };
                    if ui.button(tr("Save Compile Settings")).clicked() {
                        self.save_compile_settings();
                    }
                    let compile = ui
                        .add_enabled(
                            (!requires_pandoc || self.pandoc_word_available)
                                && (!requires_multimarkdown || self.multimarkdown_html_available)
                                && engine_available
                                && kindle_available
                                && self.selected_compile_items(&selected).next().is_some(),
                            egui::Button::new(tr(action)),
                        )
                        .clicked();
                    cancel = ui.button(tr("Cancel")).clicked();
                    if compile && ui.input(|input| input.modifiers.alt) {
                        save_only = true;
                    } else {
                        export = compile;
                    }
                });
            if save_only {
                self.save_compile_settings();
            } else if open && !cancel {
                self.compile_selection = Some(selected.clone());
                if export {
                    self.export(&selected);
                }
            }
        }

        self.final_draft_dialogs(ctx);

        if let Some(mut prompt) = self.docx_export_prompt.take() {
            let mut open = true;
            let mut cancel = false;
            let mut export = false;
            egui::Window::new("Export Word (.docx)")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.checkbox(
                        &mut prompt.options.include_subdocuments,
                        "Include subdocuments",
                    );
                    ui.checkbox(&mut prompt.options.number_files, "Number exported files");
                    ui.checkbox(&mut prompt.options.include_notes, "Include notes");
                    ui.checkbox(&mut prompt.options.include_metadata, "Include metadata");
                    ui.checkbox(&mut prompt.options.include_snapshots, "Include snapshots");
                    ui.checkbox(
                        &mut prompt.options.remove_comments_and_annotations,
                        "Remove comments and annotations",
                    );
                    let plan = interchange::DocxExportPlan::new(
                        &self.project,
                        &prompt.ids,
                        prompt.options,
                    );
                    match &plan {
                        Ok(plan) if !plan.is_single_file() => {
                            ui.label("Choose a name and location for a new export folder.");
                        }
                        Err(error) => {
                            ui.label(error.to_string());
                        }
                        Ok(_) => {}
                    }
                    ui.horizontal(|ui| {
                        cancel = ui.button(tr("Cancel")).clicked();
                        export = ui
                            .add_enabled(plan.is_ok(), egui::Button::new("Save…"))
                            .clicked();
                    });
                });
            if open && !cancel && (!export || !self.export_docx(&prompt)) {
                self.docx_export_prompt = Some(prompt);
            }
        }

        if let Some(mut prompt) = self.group_prompt.take() {
            let mut open = true;
            let mut cancel = false;
            let mut create = false;
            egui::Window::new(tr("Group Selection"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.text_edit_singleline(&mut prompt.title);
                    ui.horizontal(|ui| {
                        cancel = ui.button(tr("Cancel")).clicked();
                        create = ui
                            .add_enabled(
                                !prompt.title.trim().is_empty(),
                                egui::Button::new(tr("Create Group")),
                            )
                            .clicked();
                    });
                });
            if create {
                if let Some(id) = self.project.group(&prompt.ids, prompt.title.trim()) {
                    if prompt.stay_in_view {
                        self.edited();
                    } else {
                        self.did_create(id);
                    }
                } else {
                    self.problem = Some(tr("Select items in the same container to group them.").into());
                }
            } else if open && !cancel {
                self.group_prompt = Some(prompt);
            }
        }

        if let Some(prompt) = self.confirm_trash.take() {
            let (title, message) = match &prompt {
                TrashPrompt::All => (
                    "Empty Trash?",
                    "All documents in Trash will be permanently deleted.",
                ),
                TrashPrompt::Selected(_) => (
                    "Delete selected items?",
                    "Selected documents in Trash will be permanently deleted.",
                ),
            };
            let mut cancel = false;
            let mut confirm = false;
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(message);
                    cancel = ui.button(tr("Cancel")).clicked();
                    confirm = ui.button("Delete Permanently").clicked();
                });
            if confirm {
                self.purge_confirmed_trash(prompt);
            } else if !cancel {
                self.confirm_trash = Some(prompt);
            }
        }

        if let Some(warnings) = &self.compile_warnings {
            let mut open = true;
            egui::Window::new(tr("Compile Warnings"))
                .id(egui::Id::new("Compile Warnings"))
                .open(&mut open)
                .collapsible(false)
                .vscroll(true)
                .default_width(500.0)
                .default_height(220.0)
                .show(ctx, |ui| {
                    ui.label(
                        "The document was saved. The converter reported the following warnings.",
                    );
                    ui.add(egui::Label::new(warnings).selectable(true));
                });
            if !open {
                self.compile_warnings = None;
            }
        }

        if let Some(log) = &self.compile_pdf_log {
            let mut open = true;
            egui::Window::new(tr("PDF Log"))
                .id(egui::Id::new("PDF Log"))
                .open(&mut open)
                .collapsible(false)
                .vscroll(true)
                .default_width(600.0)
                .default_height(320.0)
                .show(ctx, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(log).monospace()).selectable(true));
                });
            if !open {
                self.compile_pdf_log = None;
            }
        }

        self.copyholder_bookmark_alert(ctx);
        self.document_duplicate_dialog(ctx);
        self.document_merge_dialog(ctx);
        self.draft_media_warning_dialog(ctx);
        self.web_conversion_dialog(ctx);
        self.web_page_import_dialog(ctx);

        self.backup_to_dialog(ctx);
        self.backup_location_dialog(ctx);
        if let Some(message) = self.problem.clone() {
            let diagnostic = self.diagnostics.applies_to(&message);
            let title = if diagnostic { "Internal Error" } else { "Project Error" };
            egui::Window::new(tr(title))
                .id(egui::Id::new(title))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(&message);
                    if diagnostic {
                        self.diagnostics.draw(ui);
                    }
                    if let Some(path) = &self.failed_project_path
                        && ui.button(tr("Find Backups…")).clicked()
                    {
                        let folder = path.with_file_name("Scribbler Backups");
                        self.failed_project_path = None;
                        self.problem = None;
                        self.open_recovery(Some(folder));
                    }
                    if ui.button(tr(if diagnostic { "Continue" } else { "OK" })).clicked() {
                        self.failed_project_path = None;
                        self.problem = None;
                    }
                });
        }
        if self.problem.is_none() {
            self.diagnostics.clear();
        }
    }

    fn web_conversion_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_web_conversion else {
            return;
        };
        let response = egui::Modal::new(Id::new("web archive conversion")).show(ctx, |ui| {
            ui.heading("Convert WebArchive to Text?");
            ui.label("Conversion replaces the archive with editable text and cannot be undone.");
            ui.horizontal(|ui| {
                let cancel = ui.button(tr("Cancel")).clicked();
                let convert = ui.button("Convert").clicked();
                (cancel, convert)
            })
            .inner
        });
        let (cancel, convert) = response.inner;
        if convert {
            self.confirm_web_conversion = None;
            self.finish_web_conversion(id);
        } else if cancel || response.should_close() {
            self.confirm_web_conversion = None;
        }
    }

    fn finish_web_conversion(&mut self, id: Uuid) {
        match interchange::convert_managed_web_archive(&mut self.project, id) {
            Ok(true) => self.edited(),
            Ok(false) => {
                self.problem = Some("The item no longer contains a managed WebArchive.".into());
            }
            Err(error) => {
                self.problem = Some(format!("{} {error}", tr("Could not convert the WebArchive.")));
            }
        }
    }

    fn draft_media_warning_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut suppress) = self.draft_media_warning else {
            return;
        };
        let response = egui::Modal::new(Id::new("draft media warning")).show(ctx, |ui| {
            ui.heading("Cannot Copy Research Media into Draft");
            ui.label("The selection contains research media. No items were copied.");
            ui.checkbox(&mut suppress, "Don't show again");
            ui.button("OK").clicked()
        });
        if response.inner {
            self.draft_media_warning = None;
            if suppress {
                self.preferences.suppress_draft_media_warning = true;
                self.persist_preferences();
            }
        } else {
            self.draft_media_warning = (!response.should_close()).then_some(suppress);
        }
    }
}

enum ProjectEdit {
    MoveUp(SiblingReorder),
    CompileInclusion(outline_compile_inclusion::Change),
    Replace(search_view::ReplaceHistory),
    StoryReference(Box<text_links::StoryReferenceCreation>),
    DocumentTarget {
        id: Uuid,
        before: scribbler::progress::DocumentTarget,
        after: scribbler::progress::DocumentTarget,
    },
    Title {
        id: Uuid,
        before: String,
        after: String,
    },
}

impl ProjectEdit {
    fn editor_fallback(&self) -> bool {
        matches!(
            self,
            Self::DocumentTarget { .. }
                | Self::CompileInclusion(_)
                | Self::Replace(_)
                | Self::StoryReference(_)
        )
    }

    fn label(&self) -> &'static str {
        match self {
            Self::MoveUp(_) => "Move Up",
            Self::CompileInclusion(_) => outline_compile_inclusion::LABEL,
            Self::Replace(_) => "Project Replace",
            Self::StoryReference(_) => "Create Story Reference",
            Self::DocumentTarget { .. } => "Document Target",
            Self::Title { .. } => "Edit Title",
        }
    }

    fn can_apply(&self, project: &Project, redo: bool) -> bool {
        match self {
            Self::MoveUp(reorder) => reorder.can_apply(project, redo),
            Self::CompileInclusion(change) => change.can_apply(project, redo),
            Self::Replace(change) => change.can_apply(project, redo),
            Self::StoryReference(change) => change.can_apply(project, redo),
            Self::DocumentTarget { id, before, after } => {
                project.get(*id).is_some()
                    && project.targets.as_ref().is_some_and(|progress| {
                        progress.document_target(*id) == *(if redo { before } else { after })
                    })
            }
            Self::Title { id, before, after } => project
                .get(*id)
                .is_some_and(|item| item.title == *(if redo { before } else { after })),
        }
    }

    fn apply(&self, project: &mut Project, redo: bool) -> bool {
        match self {
            Self::MoveUp(reorder) => reorder.apply(project, redo),
            Self::CompileInclusion(change) => change.apply(project, redo),
            Self::Replace(change) => change.apply(project, redo),
            Self::StoryReference(change) => change.apply(project, redo),
            Self::DocumentTarget { id, before, after } => {
                if !self.can_apply(project, redo) {
                    return false;
                }
                project.set_document_target(*id, *(if redo { after } else { before }))
            }
            Self::Title { id, before, after } => {
                if !self.can_apply(project, redo) {
                    return false;
                }
                if let Some(item) = project.get_mut(*id) {
                    item.title.clone_from(if redo { after } else { before });
                    item.mark_modified();
                }
                true
            }
        }
    }
}

fn reference_project_path(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

impl Workspace {
    fn draw_reference_synopsis(&mut self, ui: &mut egui::Ui, document: Uuid) {
        let id = ui.make_persistent_id("reference synopsis");
        let scale =
            editor_zoom::temporary(ui, id, id, f32::from(self.preferences.default_text_zoom));
        if let Some(item) = self.project.get_mut(document) {
            let mut text = item.synopsis.clone().unwrap_or_default();
            let changed = self.find.metadata(ui, id, &mut text, true);
            ui.label(tr("Synopsis"));
            let output = TextEdit::multiline(&mut text)
                .id(id)
                .font(editor_zoom::body_font(ui, scale))
                .desired_rows(3)
                .show(ui);
            find_view::scroll_to_match(ui, &output);
            if changed || output.response.changed() {
                item.synopsis = (!text.is_empty()).then_some(text);
                item.mark_synopsis_modified();
                self.edited();
                ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
            }
        }
    }

    fn draw_reference_body(
        &mut self,
        ui: &mut egui::Ui,
        document: Uuid,
        body: Id,
        focus: bool,
        permit_history_shortcut: bool,
        view: ReferenceBodyView<'_>,
    ) {
        let (page_choice, line_numbers, enabled, copyholder) = match view {
            ReferenceBodyView::QuickReference(choice, enabled) => {
                (Some(choice), LineNumberSettings::default(), enabled, None)
            }
            ReferenceBodyView::Copyholder(index, settings, enabled) => {
                (None, settings, enabled, Some(index))
            }
        };
        let typewriter_available = page_choice.is_none_or(|choice| !choice.enabled);
        let page_preferences = self.preferences.page_view.clone();
        let paper = page_view::paper(&self.project, page_preferences.compile_dimensions);
        let in_writing = self.project.binder_parent_is_in_draft(document);
        let mut formatting = std::mem::take(&mut self.project.formatting);
        let annotation_color = formatting.last_inline_annotation_color;
        let title_history = [false, true].map(|redo| {
            matches!(self.binder_history_entry(redo), Some(entry @ ProjectEdit::Title { id, .. })
                if *id == document && entry.can_apply(&self.project, redo))
        });
        let mut spelling = self.spelling_settings();
        let mut substitutions = self.project.substitutions;
        let zoom_id = copyholder.map_or(body, |index| editor_zoom::copyholder(ui, index));
        let key = zoom_id.with("reference magnification");
        let mut stored = copyholder.map_or_else(
            || ui.data(|data| data.get_temp::<u32>(key)),
            |index| self.project.editor_magnification.copyholders[index],
        );
        let previous_zoom = stored;
        let default_zoom = f32::from(self.preferences.default_text_zoom);
        let pages = page_choice.is_some_and(|choice| choice.enabled);
        let zoom = if let Some(item) = self.project.get(document).filter(|_| page_choice.is_some())
        {
            let mut zoom = (1.0, editor_zoom::Mode::Scale);
            page_view::footer(ui, body, &item.text, &page_preferences, pages, |ui| {
                zoom = editor_zoom::text(ui, zoom_id, body, &mut stored, default_zoom, true, pages);
            });
            zoom
        } else {
            editor_zoom::text(ui, zoom_id, body, &mut stored, default_zoom, false, false)
        };
        if stored != previous_zoom {
            if let Some(index) = copyholder {
                self.project.editor_magnification.copyholders[index] = stored;
                self.edited();
            } else if let Some(percent) = stored {
                ui.data_mut(|data| data.insert_temp(key, percent));
            }
        }
        editor_zoom::configure(ui, body, zoom.0, zoom.1);
        self.rich_editor.revision = self.project.revision_level;
        self.rich_editor.revision_settings = self.preferences.revisions;
        if focus {
            ui.memory_mut(|memory| memory.request_focus(body));
        }
        if page_choice.is_some() {
            self.observe_formatting_editor(
                ui,
                formatting_finder::Editor::reference(document, body, ui.is_enabled()),
            );
        }
        self.rich_editor
            .prepare_binder_images(ui.ctx(), &self.project, document);
        self.prepare_link_title_context(ui, document, body, None);
        self.observe_text_tidying_editor(ui, document, body, None);
        let item = self
            .project
            .get(document)
            .expect("reference document exists");
        let can_replay =
            [false, true].map(|redo| self.can_replay_text_history(ui.ctx(), body, item, redo));
        let history_labels = [false, true].map(|redo| self.shared_text_history.action(item, redo));
        let mut conversion = None;
        let mut history_action = None;
        let mut title_action = None;
        typewriter::shortcut(ui, body, typewriter_available, enabled);
        ui.menu_button(tr("Edit"), |ui| {
            if page_choice.is_some() {
                self.find.formatting.selection_menu(ui);
            }
            if let Some(command) = spell_check::menu(ui, &mut spelling) {
                self.rich_editor.spelling.request(ui.ctx(), command);
            }
            smart_typography::menu(ui, &mut substitutions);
            conversion = annotation_conversion::menu(ui, ui.is_enabled());
            self.text_tidying_menu(ui, Some(body));
            self.append_selection_menu(ui, Some(body));
            rich_view::paragraph_movement::menu(ui, &self.project, Some(body));
            typewriter::commands(ui, body, typewriter_available, enabled);
            ui.separator();
            for (redo, command) in [(false, "Undo"), (true, "Redo")] {
                let text = can_replay[usize::from(redo)];
                let label = if text {
                    format!(
                        "{command} {}",
                        history_labels[usize::from(redo)].unwrap_or("Text Edit")
                    )
                } else {
                    command.to_owned()
                };
                if ui.add_enabled(text, egui::Button::new(label)).clicked() {
                    history_action = Some(redo);
                    ui.close();
                }
                if title_history[usize::from(redo)]
                    && ui.button(format!("{command} Edit Title")).clicked()
                {
                    title_action = Some(redo);
                    ui.close();
                }
            }
        });
        if let Some(direction) = conversion {
            self.convert_reference_annotations(ui, document, body, direction);
        }
        let redo = history_action.or_else(|| {
            if !permit_history_shortcut || !ui.is_enabled() {
                None
            } else {
                rich_view::history_shortcut(ui)
            }
        });
        let replayed_group = redo.is_some_and(|redo| {
            self.shared_text_history
                .replay_group(ui, &mut self.project, document, redo)
        });
        let mut targets = self.project.targets.take();
        let item = self
            .project
            .get_mut(document)
            .expect("reference document exists");
        let previous_text = item.text.clone();
        let before = rich_view::TextSnapshot::capture(ui.ctx(), body, item);
        let replayed = replayed_group
            || redo.is_some_and(|redo| self.shared_text_history.replay(ui, body, item, redo));
        let find_replaced = page_choice.is_some() && self.find.table_body(ui, body, item);
        let mut baseline = item.text.clone();
        let view = match page_choice.filter(|choice| choice.enabled) {
            Some(choice) => rich_view::BodyView::Pages(page_view::View {
                choice,
                paper: &paper,
                preferences: &page_preferences,
                surface: page_view::Surface::QuickReference,
            }),
            None => rich_view::BodyView::Pane {
                secondary: false,
                scroll: typewriter::Scroll::new(*enabled, self.preferences.typewriter),
                line_numbers,
            },
        };
        self.rich_editor.spelling.settings = spelling;
        self.rich_editor.superscript_ordinals = self.preferences.superscript_ordinals;
        self.rich_editor.capitalize_sentences = self.preferences.capitalize_sentences;
        self.rich_editor.substitutions = if item.script_mode() {
            substitutions.without(self.preferences.punctuation.script_overrides)
        } else {
            substitutions
        };
        let mut automatic_edits = rich_view::AutomaticEdits::default();
        let (rich_changed, palette_changed, link, paragraph_move_action, style_update) =
            self.rich_editor.draw_with_toolbar(
                ui,
                item,
                body,
                view,
                rich_view::EditorToolbar::Inline,
                &mut baseline,
                (
                    &mut self.preferences.text_palette,
                    &mut formatting,
                    &self.find.regex_undo,
                    (!replayed).then_some(&mut automatic_edits),
                    false,
                    None,
                    None,
                ),
            );
        if page_choice.is_some() {
            self.find.observe_table_cell(ui, body, item);
        }
        if let Some(index) = copyholder
            && ui.is_enabled()
            && ui.memory(|memory| memory.has_focus(body))
        {
            self.typewriter_focus = Some((typewriter::Editor::Copyholder(index), body));
        }
        let text_changed = previous_text != item.text;
        if text_changed
            && !replayed
            && page_choice.is_some()
            && let Some(script) = item.script.as_mut()
        {
            script.reconcile_text(&previous_text, &item.text);
            automatic_edits.reconcile_script(&previous_text);
        }
        if !replayed {
            self.shared_text_history.record_frame(
                ui,
                body,
                item,
                before,
                paragraph_move_action,
                automatic_edits,
            );
        }
        if text_changed {
            let old = scribbler::progress::Document {
                id: document,
                text: &previous_text,
                is_in_writing: in_writing && item.kind != Kind::Draft,
                included: item.included,
            };
            targets.get_or_insert_with(Default::default).record_edit(
                &old,
                &scribbler::progress::Document {
                    text: &item.text,
                    ..old
                },
            );
        }
        let mut changed =
            rich_changed || text_changed || replayed || find_replaced;
        if changed {
            item.mark_body_modified();
        }
        if self.project.revision_level != self.rich_editor.revision {
            self.project.revision_level = self.rich_editor.revision;
            changed = true;
        }
        changed |= annotation_color != formatting.last_inline_annotation_color;
        self.project.formatting = formatting;
        self.project.targets = targets;
        if let Some((style, format)) = style_update {
            changed |= self.project.update_style(style, format);
        }
        self.apply_title_selection(ui.ctx(), body);
        if let Some(redo) =
            title_action.or(redo.filter(|&redo| !replayed && title_history[usize::from(redo)]))
        {
            self.replay_binder_history(redo);
            ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
        }
        if palette_changed {
            self.persist_preferences();
        }
        if changed {
            if text_changed && !find_replaced {
                self.find.clear_match();
            }
            self.edited();
            ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
        }
        self.finish_binder_image_action(ui, document, body);
        if let Some(link) = link
            && !link.proof_reference
        {
            self.open_text_link(ui.ctx(), document, link, self.active_secondary);
            ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
        }
        self.apply_spelling_settings(spelling);
        if self.project.substitutions != substitutions {
            self.project.substitutions = substitutions;
            self.edited();
            ui.ctx().request_repaint_of(ui.ctx().parent_viewport_id());
        }
    }

    fn draw_reference_panels(&mut self, ctx: &egui::Context, quitting: bool) {
        if self.approved_close {
            return;
        }
        let mut panels = std::mem::take(&mut self.reference_panels);
        let (quit_requested, toggle_floating) = panels.draw(ctx, self, !quitting);
        self.reference_panels = panels;
        self.finish_append_undo_cleanup(ctx);
        if toggle_floating {
            self.toggle_reference_panel_floating(ctx);
        }
        if quit_requested && !quitting {
            self.request(
                Action::Quit {
                    reverse_policy: false,
                },
                ctx,
            );
        }
    }
}

impl eframe::App for Workspace {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        smart_clipboard::configure(ui.ctx(), self.preferences.smart_copy_paste);
        self.board.compile_only_counts = self.preferences.outliner_compile_only_totals;
        let ctx = ui.ctx().clone();
        #[cfg(target_os = "macos")]
        if ctx.input(|input| input.focused) {
            favorite_projects::publish(self, &ctx);
        }
        #[cfg(target_os = "macos")]
        self.collect_external_research_edits(Some(&ctx));
        self.find.begin_window(&ctx);
        self.begin_formatting_finder(&ctx, false);
        #[cfg(target_os = "macos")]
        let _web_frame = copyholders::external::web::Frame::begin(&ctx);
        self.tick_session_reset(&ctx, std::time::SystemTime::now());
        if !self.startup && !self.approved_close {
            self.prepare_draft_text_count(&ctx);
        }
        let saving_as = self.save_as.is_some();
        let importing_project = self.project_import.is_some();
        let quitting = self.window.as_ref().is_some_and(|window| window.quitting);
        copyholders::external::register_project(
            &ctx,
            self.project.id,
            self.path.as_deref(),
            ctx.viewport_id(),
        );
        self.copyholders.prepare_frame(
            &ctx,
            &self.project,
            &self.reference_panels,
            !quitting && !self.approved_close && !saving_as && !importing_project,
        );
        if quitting && !self.approved_close && ctx.input(|input| input.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if !quitting && self.advance_project_replacement(&ctx) {
            if let Some(window) = &mut self.window {
                window.close_all_blocked = true;
            }
            self.draw_reference_panels(&ctx, quitting || importing_project);
            return;
        }
        #[cfg(target_os = "macos")]
        let clipping_prompt = self.service_clipping.is_some();
        #[cfg(not(target_os = "macos"))]
        let clipping_prompt = false;
        if !quitting
            && ctx.input(|input| input.viewport().close_requested())
            && !self.approved_close
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.project_creation.take().is_some() {
                // Close the template chooser before closing its window.
            } else if saving_as {
                self.save_as = None;
            } else if self.web_page_import.take().is_some() {
                // Close the import dialog before closing the window.
            } else if importing_project {
                self.cancel_project_import();
            } else if self.backup_to_zip.take().is_none() && self.backup_location_error.is_none() {
                self.request_window_close(&ctx);
            }
        }
        let blocked = saving_as
            || importing_project
            || quitting
            || self.project_creation.is_some()
            || self.draft_media_warning.is_some()
            || self.backup_to_zip.is_some()
            || self.backup_location_error.is_some();
        let blocked = blocked
            || self.document_targets.settings.is_some()
            || self.mobile_pending_review.is_some()
            || self.mobile_open_prompt.is_some()
            || self.ownership_prompt.is_some();
        if !blocked && !self.startup {
            linguistic_focus::shortcut(&ctx);
            let (toggle, command) = spell_check::shortcut(&ctx);
            if toggle {
                let mut settings = self.spelling_settings();
                settings.live = !settings.live;
                self.apply_spelling_settings(settings);
            }
            if let Some(command) = command {
                self.rich_editor.spelling.request(&ctx, command);
            }
            self.rich_editor.spelling.settings = self.spelling_settings();
        }
        if !blocked && !self.startup && reference_panels::take_float_panels_shortcut(&ctx) {
            self.toggle_reference_panel_floating(&ctx);
        }
        if !blocked && !self.startup && !clipping_prompt {
            let targets = self.document_snapshot_targets();
            let mut capture = std::mem::take(&mut self.snapshot_capture);
            capture.shortcut(&ctx, self, &targets, false);
            self.snapshot_capture = capture;
        }
        #[cfg(target_os = "macos")]
        let native_save = project_open::take_toolbar_save(&ctx);
        #[cfg(not(target_os = "macos"))]
        let native_save = None;
        let keyboard_save = if !blocked
            && !self.startup
            && !clipping_prompt
            && self.incoming_handoff.is_none()
            && self.clipping.is_none()
            && self.upgrade.is_none()
        {
            native_save
                .or_else(|| {
                    ctx.input_mut(|input| {
                        if input.consume_key(Modifiers::COMMAND | Modifiers::ALT, Key::S) {
                            Some(true)
                        } else {
                            input.consume_key(Modifiers::COMMAND, Key::S).then_some(false)
                        }
                    })
                })
                .map(|rebuild_search| (self.project.id, self.path.clone(), rebuild_search))
        } else {
            None
        };
        if !blocked
            && !self.startup
            && !clipping_prompt
            && self.upgrade.is_none()
            && self.incoming_handoff.is_none()
            && self.focus.is_none()
        {
            self.open_current_editor_shortcut(&ctx);
            self.open_other_editor_shortcut(&ctx);
        }
        #[cfg(target_os = "macos")]
        if !blocked
            && !self.startup
            && !clipping_prompt
            && open_current_editor::take_editor_open_shortcut(&ctx, Modifiers::CTRL | Modifiers::COMMAND)
            && let Some(target) = self.external_research_target()
        {
            self.open_research_externally(target, &ctx);
        }
        if !blocked
            && self.upgrade.is_none()
            && self.focus.is_none()
            && !clipping_prompt
            && self.incoming_handoff.is_none()
            && ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::O))
        {
            self.request(Action::Open, &ctx);
        }
        if !blocked
            && !self.startup
            && !clipping_prompt
            && self.incoming_handoff.is_none()
            && self.clipping.is_none()
            && self.upgrade.is_none()
            && self.project_copy.is_none()
            && self.last_project_copy.is_some()
            && ctx.input_mut(|input| {
                input.consume_key(
                    Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT,
                    Key::C,
                )
            })
        {
            self.repeat_project_copy();
        }
        if !blocked
            && !self.startup
            && !clipping_prompt
            && self.problem.is_none()
            && self.pending.is_none()
            && self.project_copy.is_none()
            && let Some(destination) = self.last_binder_move
            && ctx.input_mut(|input| input.consume_key(Modifiers::ALT | Modifiers::COMMAND, Key::T))
        {
            self.file_binder_selection(destination, false);
        }
        if !blocked
            && ctx.input_mut(|input| {
                input.consume_key(
                    Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
                    Key::P,
                )
            })
        {
            let secondary = self.focus.is_none() && self.active_secondary;
            let mut choice = self.page_choice(secondary);
            choice.enabled = !choice.enabled;
            self.set_page_choice(secondary, choice);
        }
        if !blocked && !self.startup {
            self.enclosing_group_shortcut(&ctx);
        }
        if !blocked && !self.startup && self.focus.is_none() {
            self.toggle_content_lock_shortcut(&ctx);
            self.focus_navigation_shortcuts(&ctx);
            self.inspect_navigation_shortcut(&ctx);
            self.active_pane_history_shortcuts(&ctx);
            self.adjacent_navigation_shortcuts(&ctx);
            self.selection_content_shortcut(&ctx);
        }
        if !blocked && ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::F)) {
            self.open_find(&ctx);
        }
        if !blocked
            && !self.startup
            && self.focus.is_none()
            && ctx
                .input_mut(|input| input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::F))
        {
            self.open_project_search_controls(&ctx);
        }

        if !blocked && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::F1)) {
            self.show_help = true;
        }

        #[cfg(target_os = "macos")]
        let native_close = project_open::take_toolbar_close(&ctx);
        #[cfg(not(target_os = "macos"))]
        let native_close = None;
        let keyboard_close = if !blocked
            && !self.startup
            && !clipping_prompt
            && self.clipping.is_none()
            && self.incoming_handoff.is_none()
            && self.upgrade.is_none()
            && self.pending.is_none()
            && self.problem.is_none()
        {
            native_close
                .or_else(|| {
                    ctx.input_mut(|input| {
                        input
                            .consume_key(
                                Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
                                Key::W,
                            )
                            .then_some(Action::CloseProjectAndResetDisplay)
                    })
                })
                .map(|action| (self.project.id, self.path.clone(), action))
        } else {
            None
        };

        let workspace_ready = !blocked
            && !clipping_prompt
            && self.pending.is_none()
            && self.upgrade.is_none()
            && self.compile_selection.is_none()
            && self.page_setup.is_none()
            && self.problem.is_none()
            && !self.external_sync.modal()
            && self.group_prompt.is_none()
            && !self.has_append_selection_prompt(ctx.viewport_id())
            && self.docx_export_prompt.is_none()
            && self.comment_export.is_none()
            && self.final_draft_export.is_none()
            && self.final_draft_split.is_none()
            && self.outline_export_scope.is_none()
            && self.opml_export_selection.is_none()
            && !self.search.replacement.open
            && self.confirm_trash.is_none()
            && self.document_targets.settings.is_none()
            && !self.organization_view.open
            && self.recovery.is_none()
            && !self.show_script_format
            && !self.project_settings.is_open()
            && !self.show_preferences
            && self.clipping.is_none()
            && self.incoming_handoff.is_none();
        if let Some(window) = &mut self.window {
            window.close_all_blocked = !workspace_ready;
            if workspace_ready && !self.startup {
                window.close_all |= reference_panels::take_shortcut(
                    &ctx,
                    Modifiers::COMMAND | Modifiers::ALT,
                    Key::W,
                );
            }
        }
        if workspace_ready
            && !self.startup
            && self.focus.is_none()
            && !self.show_help
            && self.project_copy.is_none()
            && self.compile_warnings.is_none()
            && self.compile_pdf_log.is_none()
            && !ctx.input(|input| input.viewport().close_requested())
        {
            self.check_handoff_on_refocus(&ctx);
        }
        if !workspace_ready
            && let Some(focused) = ctx.memory(|memory| memory.focused())
            && ctx
                .read_response(focused)
                .is_some_and(|response| response.layer_id == ui.layer_id())
        {
            // Disabled widgets can still receive keyboard input while they retain focus.
            ctx.memory_mut(|memory| memory.surrender_focus(focused));
        }
        ui.add_enabled_ui(
            workspace_ready && self.problem.is_none() && self.incoming_handoff.is_none(),
            |ui| {
                if self.startup {
                    if (self.preferences.show_project_chooser || self.retry_startup_open)
                        && self
                            .window
                            .as_ref()
                            .is_none_or(|window| !window.other_projects)
                    {
                        self.startup_view(ui);
                    }
                    return;
                }
                media_view::web_archive_link_preference(
                    &ctx,
                    self.preferences.web_archive_links_open_in_browser,
                );
                editor_zoom::workspace(ui, self.project.id, self.preferences.default_text_zoom);
                editor_zoom::pane_shortcuts(
                    ui,
                    editor_zoom::pane(ui, self.active_secondary, self.focus.is_some()),
                    self.focus.is_none() && self.board.cards_showing(self.active_secondary),
                );
                if ui.is_enabled() {
                    self.editor_view_shortcuts(ui);
                    self.project_metadata_history_shortcut(ui);
                    let width = ui.available_width() - ui.spacing().item_spacing.x;
                    self.quick_search_shortcuts(&ctx, width);
                    self.draw_quick_search_popup(&ctx);
                }
                if self.focus.is_some() {
                    self.focus_view(ui);
                    return;
                }
                #[cfg(target_os = "macos")]
                {
                    self.media_viewer
                        .set_rewind_seconds(self.preferences.playback_rewind_seconds);
                    if ui.is_enabled() {
                        self.media_viewer
                            .handle_shortcuts(&ctx, self.active_secondary);
                    }
                }
                let body_focus = egui::Panel::top("toolbar")
                    .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(10))
                    .show_inside(ui, |ui| self.toolbar(ui))
                    .inner;
                self.navigation_focus.targets = Default::default();
                self.draw_binder(ui);
                let search_focus = self.search.result_focus.take();
                if self.inspector {
                    egui::Panel::right("details")
                        .default_size(216.0)
                        .frame(
                            egui::Frame::side_top_panel(ui.style())
                                .fill(ui.visuals().faint_bg_color)
                                .inner_margin(10),
                        )
                        .resizable(true)
                        .show_inside(ui, |ui| {
                            self.details(ui);
                            self.remember_inspector_focus(ui);
                            self.remember_enclosing_group_focus(ui, None);
                        });
                }
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    if self.planning_view.replaces_editor() {
                        self.draw_story_plan(ui);
                    } else if self.secondary.is_some() && self.stacked {
                        let height = (ui.available_height() - ui.spacing().item_spacing.y)
                            .max(0.0)
                            / 2.0;
                        for second in [false, true] {
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), height),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_max_height(height);
                                    self.editor(ui, second);
                                },
                            );
                        }
                    } else if self.secondary.is_some() {
                        self.side_by_side_editors(ui);
                    } else {
                        self.editor(ui, false);
                    }
                });
                self.finish_split_header_drop(&ctx);
                if let Some(body_focus) = search_focus.or(body_focus) {
                    // Outside clicks can clear text focus while the editors render.
                    ctx.memory_mut(|memory| memory.request_focus(body_focus));
                    ctx.request_repaint();
                }
                if ui.is_enabled() {
                    self.finish_focus_navigation(&ctx);
                    self.finish_inspector_navigation(&ctx);
                }
            },
        );
        if quitting {
            self.draw_reference_panels(&ctx, quitting);
            return;
        }
        self.draw_snapshots_manager(&ctx);
        let mut capture = std::mem::take(&mut self.snapshot_capture);
        capture.draw_feedback(&ctx, self);
        self.snapshot_capture = capture;
        #[cfg(target_os = "macos")]
        project_open::publish_plan_history(
            &ctx,
            if workspace_ready && self.problem.is_none() {
                self.plan_history_menu_state()
            } else {
                None
            },
        );
        #[cfg(target_os = "macos")]
        project_open::publish_navigation(
            &ctx,
            (workspace_ready && self.focus.is_none() && self.problem.is_none())
                .then(|| self.navigation_menu_state(&ctx)),
        );
        self.finish_open_current_editor(&ctx);
        self.finish_open_compilable_subdocuments(&ctx);
        self.finish_flat_descendant_corkboard(&ctx);
        self.finish_open_other_editor(&ctx);
        self.finish_selection_copyholder(&ctx);
        // Text widgets commit this frame's edits before the keyboard save uses the project.
        let requested_save = keyboard_save.is_some();
        if let Some((project, path, rebuild_search)) = keyboard_save
            && self.project.id == project
            && self.path == path
        {
            if rebuild_search {
                self.save_and_rebuild_search_indexes();
            } else {
                self.manual_save(false);
            }
        }
        if let Some((project, path, action)) = keyboard_close
            && self.project.id == project
            && self.path == path
        {
            self.request(action, &ctx);
        }
        self.page_setup_dialog(&ctx);
        self.help_and_clipping(&ctx);
        #[cfg(target_os = "macos")]
        self.service_clippings(&ctx);
        self.handoff_dialog(&ctx);
        self.mobile_pending_dialog(&ctx);
        self.mobile_open_dialog(&ctx);
        self.ownership_dialog(&ctx);
        self.project_copy_dialog(&ctx);
        self.project_creation_dialog(&ctx);
        self.draw_template_dialog(&ctx);
        self.save_as_dialog(&ctx);
        self.project_import_dialog(&ctx);
        self.dialogs(&ctx);
        self.comment_export_dialog(&ctx);
        self.outline_export_dialog(&ctx);
        self.opml_export_dialog(&ctx);
        self.sync_dialogs(&ctx);
        self.recount_text_targets(&ctx);
        self.targets_dialog(&ctx, workspace_ready);
        self.draw_document_target_settings(&ctx);
        self.organization_dialog(&ctx);
        self.collection_dialogs(&ctx);
        self.preferences_dialog(&ctx);
        self.utilities.draw(&ctx);
        let selection = self.completion_selection(&ctx);
        if self.completion.draw_vocabulary(
            &ctx,
            &mut self.project,
            self.preferences.completion_create_on_return,
            selection.as_deref(),
        ) {
            self.edited();
        }

        let backup_destination = self
            .preferences
            .backup
            .as_ref()
            .filter(|_| self.automatic_backups_enabled())
            .map(|config| config.destination.clone());
        let settings =
            self.project_settings
                .draw(&ctx, &mut self.project, backup_destination.as_deref());
        if settings.changed {
            self.edited();
        }
        if settings.search_metadata_changed {
            self.reconcile_project_search_field();
            self.refresh_project_search(true);
        }
        if settings.backup_preferences {
            self.show_backup_preferences(&ctx);
        }
        if let Some(folder) = settings.open_backup_folder
            && let Err(error) = backup_view::open_folder(&folder)
        {
            self.problem = Some(format!("{} {error}", tr("Could not open the backup folder.")));
        }
        self.recovery_dialog(&ctx);
        if self.show_script_format {
            let mut open = true;
            let mut format = self.project.script_format.clone().unwrap_or_else(|| {
                scribbler::scriptwriting::ScriptFormat::fallback_screenplay().clone()
            });
            let mut changed = false;
            egui::Window::new("Script Element Settings")
                .open(&mut open)
                .vscroll(true)
                .show(&ctx, |ui| {
                    if ui.button("Import Format…").clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                    {
                        match scribbler::interchange::import_script_format_template(&path) {
                            Ok(imported) => {
                                format = imported;
                                changed = true;
                            }
                            Err(error) => {
                                rfd::MessageDialog::new()
                                    .set_level(rfd::MessageLevel::Error)
                                    .set_title("Invalid Script Format Template")
                                    .set_description(error.to_string())
                                    .show();
                            }
                        }
                    }
                    changed |= script_view::draw_format(ui, &mut format);
                });
            self.show_script_format = open;
            if changed {
                self.project.script_format = Some(format);
                self.edited();
            }
        }
        self.project_replace_dialog(&ctx);
        self.saved_search_name_dialog(&ctx);
        self.find.end_window(&ctx);
        self.draw_reference_panels(&ctx, quitting || importing_project);
        self.finish_formatting_finder(ui, false);
        if self.window.is_none() && self.find.formatting.draw(&ctx, &mut self.preferences) {
            self.persist_preferences();
        }
        if self.window.is_none()
            && self
                .find
                .draw_window(&ctx, &mut self.preferences.find_auto_close)
        {
            self.persist_preferences();
        }
        // Process the current frame's input before checking the inactivity deadline.
        if !requested_save {
            let autosave_delay =
                Duration::from_secs(self.preferences.autosave_seconds.clamp(1, 300));
            if let Some(edited) = self.edited_at.filter(|_| !blocked && self.path.is_some()) {
                let age = edited.elapsed();
                if age >= autosave_delay
                    && !self.autosave_failed
                    && self.problem.is_none()
                    && self.pending.is_none()
                    && self.incoming_handoff.is_none()
                {
                    self.autosave_failed = !self.save(false);
                    ctx.request_repaint();
                } else if age < autosave_delay {
                    ctx.request_repaint_after(autosave_delay - age);
                }
            }
        }
        #[cfg(target_os = "macos")]
        if ctx.input(|input| input.focused) {
            project_automation::publish(self);
        }
    }
}

struct CompileFolder {
    id: Uuid,
    path: String,
    in_draft: bool,
}

fn collect_compile_folders(
    root: &Item,
    path: &str,
    in_draft: bool,
    output: &mut Vec<CompileFolder>,
) {
    for item in &root.children {
        let path = format!("{path} / {}", item.title);
        if item.kind == Kind::Folder {
            output.push(CompileFolder {
                id: item.id,
                path: path.clone(),
                in_draft,
            });
        }
        collect_compile_folders(item, &path, in_draft, output);
    }
}

fn compile_collapsing(ui: &mut egui::Ui, label: &str, contents: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(tr(label))
        .id_salt(label)
        .show(ui, contents);
}

fn localized_labeled_combo(
    ui: &mut egui::Ui,
    label: &str,
    selected: &str,
    options: impl FnOnce(&mut egui::Ui),
) {
    if tr(label) == label {
        egui::ComboBox::from_label(label)
            .selected_text(selected)
            .show_ui(ui, options);
    } else {
        ui.horizontal(|ui| {
            let response = egui::ComboBox::from_id_salt(label)
                .selected_text(selected)
                .show_ui(ui, options)
                .response;
            response.labelled_by(ui.label(tr(label)).id);
        });
    }
}

fn compile_folder<'a>(
    ui: &mut egui::Ui,
    label: &str,
    default: &str,
    selection: &mut Option<Uuid>,
    folders: impl Iterator<Item = &'a CompileFolder>,
) {
    let folders: Vec<_> = folders.collect();
    let current = folders.iter().find(|folder| Some(folder.id) == *selection);
    localized_labeled_combo(
        ui,
        label,
        current.map_or(tr(default), |folder| folder.path.as_str()),
        |ui| {
            ui.selectable_value(selection, None, tr(default));
            for folder in folders {
                ui.selectable_value(selection, Some(folder.id), &folder.path);
            }
        },
    );
}

fn compile_replacement_rows(ui: &mut egui::Ui, heading: &str, rows: &mut Vec<Replacement>) {
    compile_collapsing(ui, heading, |ui| {
        let mut remove = None;
        let mut swap = None;
        let len = rows.len();
        egui::ScrollArea::vertical()
            .id_salt(heading)
            .max_height(210.0)
            .show(ui, |ui| {
                for (index, rule) in rows.iter_mut().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut rule.enabled, tr("Enabled"));
                            if ToolbarIcon::MoveUp.action(ui, "Move Up", index > 0).clicked() {
                                swap = Some((index, index.saturating_sub(1)));
                            }
                            if ToolbarIcon::MoveDown.action(ui, "Move Down", index + 1 < len)
                                .clicked()
                            {
                                swap = Some((index, index + 1));
                            }
                            if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                                remove = Some(index);
                            }
                        });
                        for (label, value) in
                            [("Find", &mut rule.find), ("Replace", &mut rule.replace)]
                        {
                            let label = ui.label(tr(label));
                            ui.add(TextEdit::multiline(value).desired_rows(1))
                                .labelled_by(label.id);
                        }
                        ui.horizontal(|ui| {
                            ToolbarIcon::CaseSensitive.checkbox(ui, &mut rule.case_sensitive, tr("Match case"));
                            ui.add_enabled(
                                !rule.regular_expression && !rule.find.contains("$@"),
                                egui::Checkbox::new(&mut rule.whole_word, tr("Whole words")),
                            );
                            ui.add_enabled(
                                cfg!(target_os = "macos"),
                                egui::Checkbox::new(&mut rule.regular_expression, "RegEx"),
                            );
                        });
                        ui.separator();
                    });
                }
            });
        if let Some(index) = remove {
            rows.remove(index);
        } else if let Some((first, second)) = swap {
            rows.swap(first, second);
        }
        if ui.button(tr("Add Replacement")).clicked() {
            rows.push(Replacement::default());
        }
    });
}

fn latex_framing_name(framing: scribbler::compile::LatexFraming) -> &'static str {
    use scribbler::compile::LatexFraming::*;
    match framing {
        Preset => "Preset Default",
        Fragment => "Source Fragment",
        Metadata => "Metadata Controlled",
        Class => "Document Class",
        Custom => "Custom LaTeX",
    }
}

fn compile_destinations(pandoc_available: bool) -> impl Iterator<Item = CompileFormat> {
    CompileFormat::ALL.into_iter().filter(move |format| {
        pandoc_available
            || !matches!(
                format,
                CompileFormat::PandocWord | CompileFormat::PandocEpub
            )
    })
}

fn fountain_compile_options(ui: &mut egui::Ui, settings: &mut scribbler::compile::FountainSettings) {
    ui.checkbox(
        &mut settings.include_titles,
        "Use Binder titles as section headers",
    );
    ui.add_enabled_ui(settings.include_titles, |ui| {
        ui.checkbox(&mut settings.use_binder_depth, "Use Binder depth");
    });
    ui.checkbox(
        &mut settings.include_synopses,
        "Include synopses as summaries",
    );
    ui.checkbox(
        &mut settings.include_footnotes,
        "Include footnotes as notes",
    );
    ui.checkbox(
        &mut settings.include_comments,
        "Include comments and annotations as notes",
    );
    ui.checkbox(&mut settings.remove_struck_text, "Remove struck text");

    ui.collapsing("Title Page Metadata", |ui| {
        let count = settings.metadata.len();
        let mut row_action = None;
        for (index, row) in settings.metadata.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut row.key)
                            .hint_text("Key")
                            .desired_width(110.0),
                    );
                    ui.add(
                        egui::TextEdit::multiline(&mut row.value)
                            .hint_text("Value")
                            .desired_rows(1)
                            .desired_width(230.0),
                    );
                    if ToolbarIcon::MoveUp.action(ui, "Move row up", index > 0)
                        .clicked()
                    {
                        row_action = Some((index, Some(index - 1)));
                    }
                    if ToolbarIcon::MoveDown.action(ui, "Move row down", index + 1 < count)
                        .clicked()
                    {
                        row_action = Some((index, Some(index + 1)));
                    }
                    if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                        row_action = Some((index, None));
                    }
                });
            });
        }
        if let Some((index, target)) = row_action {
            if let Some(target) = target {
                settings.metadata.swap(index, target);
            } else {
                settings.metadata.remove(index);
            }
        }
        ui.horizontal(|ui| {
            if ui.button("Add Metadata Row").clicked() {
                settings.metadata.push(Default::default());
            }
            if ui.button("Copy Metadata").clicked() {
                ui.ctx().copy_text(settings.metadata_block());
            }
        });

        ui.collapsing("Paste Metadata", |ui| {
            let id = ui.make_persistent_id("Fountain metadata paste");
            let (mut block, mut error) = ui.data_mut(|data| {
                data.get_temp::<(String, Option<String>)>(id)
                    .unwrap_or_default()
            });
            ui.add(
                egui::TextEdit::multiline(&mut block)
                    .code_editor()
                    .hint_text("Paste formatted metadata here"),
            );
            if ui.button("Replace Metadata Rows").clicked() {
                error = settings.set_metadata_block(&block).err();
                if error.is_none() {
                    block.clear();
                }
            }
            if let Some(error) = &error {
                ui.label(error);
            }
            ui.data_mut(|data| data.insert_temp(id, (block, error)));
        });
    });
}

fn rich_web_page_options(ui: &mut egui::Ui, settings: &mut CompileSettings) {
    use scribbler::compile::{WebPageCss, WebPageDocumentType};

    let (mut column, mut threshold) = settings.web_page_widths();
    let options = &mut settings.web_page;
    egui::ComboBox::from_label("Document type")
        .selected_text(options.document_type.name())
        .show_ui(ui, |ui| {
            for option in WebPageDocumentType::ALL {
                ui.selectable_value(&mut options.document_type, option, option.name());
            }
        });
    egui::ComboBox::from_label("CSS")
        .selected_text(options.css.name())
        .show_ui(ui, |ui| {
            for option in WebPageCss::ALL {
                ui.selectable_value(&mut options.css, option, option.name());
            }
        });
    ui.checkbox(&mut options.preserve_whitespace, "Preserve White Space");
    ui.checkbox(
        &mut options.convert_document_links,
        "Convert document links",
    );
    ui.horizontal(|ui| {
        let label = ui.label("Centered column width");
        if ui
            .add(
                egui::DragValue::new(&mut column)
                    .suffix(" px")
                    .range(0..=100_000),
            )
            .labelled_by(label.id)
            .on_hover_text("Set to 0 to use the available width.")
            .changed()
        {
            options.column_width = Some(column);
        }
    });
    ui.horizontal(|ui| {
        let label = ui.label("Full-width image threshold");
        if ui
            .add(
                egui::DragValue::new(&mut threshold)
                    .suffix(" px")
                    .range(0..=100_000),
            )
            .labelled_by(label.id)
            .on_hover_text("Set to 0 to keep all images at their ordinary dimensions.")
            .changed()
        {
            options.image_threshold = Some(threshold);
        }
    });
}

fn compile_text_field(ui: &mut egui::Ui, label: &str, hint: &str, text: &mut String) {
    ui.horizontal(|ui| {
        let label = ui.label(tr(label));
        ui.add(TextEdit::singleline(text).hint_text(hint))
            .labelled_by(label.id);
    });
}

fn ebook_separator_field(
    ui: &mut egui::Ui,
    label: &str,
    separator: &mut Option<EbookSeparator>,
    inherited: Option<&str>,
) {
    let selected = match separator {
        None => inherited.unwrap_or("Section break"),
        Some(EbookSeparator::SectionBreak) => "Section break",
        Some(EbookSeparator::SingleReturn) => "Single return",
        Some(EbookSeparator::EmptyLine) => "Empty line",
        Some(EbookSeparator::Custom(_)) => "Custom",
    };
    egui::ComboBox::from_label(label)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            if let Some(text) = inherited
                && ui.selectable_label(separator.is_none(), text).clicked()
            {
                *separator = None;
            }
            for (value, text) in [
                (EbookSeparator::SectionBreak, "Section break"),
                (EbookSeparator::SingleReturn, "Single return"),
                (EbookSeparator::EmptyLine, "Empty line"),
                (EbookSeparator::Custom(String::new()), "Custom"),
            ] {
                let matches = selected == text && separator.is_some();
                if ui.selectable_label(matches, text).clicked() && !matches {
                    *separator = Some(value);
                }
            }
        });
    if let Some(EbookSeparator::Custom(text)) = separator {
        ui.add(egui::TextEdit::multiline(text).hint_text("Separator text"));
    }
}

const SECTION_LAYOUT_OPTIONS: [Option<SectionLayout>; 12] = [
    None,
    Some(SectionLayout::Text),
    Some(SectionLayout::Title),
    Some(SectionLayout::TitleAndText),
    Some(SectionLayout::TextAndNotes),
    Some(SectionLayout::TitleTextAndNotes),
    Some(SectionLayout::Synopsis),
    Some(SectionLayout::TitleAndSynopsis),
    Some(SectionLayout::SynopsisAndText),
    Some(SectionLayout::TitleSynopsisAndText),
    Some(SectionLayout::SynopsisTextAndNotes),
    Some(SectionLayout::TitleSynopsisTextAndNotes),
];

fn section_layout_choices(
    settings: &CompileSettings,
    previous: Option<SectionLayout>,
) -> Vec<Option<SectionLayout>> {
    let Some(layouts) = settings
        .ebook_layouts()
        .or_else(|| settings.rich_section_layouts())
    else {
        return SECTION_LAYOUT_OPTIONS.to_vec();
    };
    let mut options = vec![None];
    options.extend(layouts.iter().copied().map(Some));
    if !options.contains(&previous) {
        options.push(previous);
    }
    options
}

fn section_type_layout_choices(
    settings: &CompileSettings,
    previous: Option<SectionLayout>,
) -> Vec<Option<SectionLayout>> {
    let mut choices = section_layout_choices(settings, previous);
    let custom = settings.custom_section_layouts();
    if !custom.is_empty() {
        choices.retain(|layout| {
            !matches!(layout, Some(SectionLayout::Custom(_) | SectionLayout::AsIs))
        });
        choices.insert(1, Some(SectionLayout::AsIs));
        choices.splice(
            2..2,
            custom
                .iter()
                .map(|layout| Some(SectionLayout::Custom(layout.id))),
        );
    }
    choices
}

fn compile_section_layout_name(settings: &CompileSettings, layout: Option<SectionLayout>) -> &str {
    if let Some(SectionLayout::Custom(id)) = layout
        && let Some(layout) = settings.custom_section_layout(id)
    {
        return &layout.name;
    }
    if settings.is_fdx_screenplay() || settings.format == CompileFormat::Fountain {
        match layout {
            Some(SectionLayout::Text) => return "Text Section",
            Some(SectionLayout::TextOnNewPage) => return "New Page",
            Some(SectionLayout::ScriptTitlePage) => return "Title Page",
            _ => {}
        }
    }
    section_layout_name(layout)
}

fn section_layout_name(layout: Option<SectionLayout>) -> &'static str {
    match layout {
        None => "Preset Layout",
        Some(SectionLayout::Custom(_)) => "Custom Layout",
        Some(SectionLayout::AsIs) => "As-Is",
        Some(SectionLayout::Text) => "Text Only",
        Some(SectionLayout::Title) => "Title Only",
        Some(SectionLayout::TitleAndText) => "Title and Text",
        Some(SectionLayout::TextAndNotes) => "Text and Notes",
        Some(SectionLayout::TitleTextAndNotes) => "Title, Text, and Notes",
        Some(SectionLayout::Synopsis) => "Synopsis Only",
        Some(SectionLayout::TitleAndSynopsis) => "Title and Synopsis",
        Some(SectionLayout::DecimalTitle) => "Decimal Title Only",
        Some(SectionLayout::DecimalTitleAndSynopsis) => "Decimal Title and Synopsis",
        Some(SectionLayout::SynopsisAndText) => "Synopsis and Text",
        Some(SectionLayout::TitleSynopsisAndText) => "Title, Synopsis, and Text",
        Some(SectionLayout::SynopsisTextAndNotes) => "Synopsis, Text, and Notes",
        Some(SectionLayout::TitleSynopsisTextAndNotes) => "Title, Synopsis, Text, and Notes",
        Some(SectionLayout::EbookSectionText) => "Section Text",
        Some(SectionLayout::EbookNumberedSection) => "Numbered Section",
        Some(SectionLayout::EbookSubHeading) => "Sub-Heading",
        Some(SectionLayout::EbookScriptText) => "Section Text",
        Some(SectionLayout::EbookScriptTitlePage) => "Title Page",
        Some(SectionLayout::EbookNumberedSynopsis) => "Numbered Synopsis",
        Some(SectionLayout::EbookNumberedSynopsisRestart) => "Numbered Synopsis with Restart",
        Some(SectionLayout::NumberedSynopsis) => "Numbered Synopsis (Continue)",
        Some(SectionLayout::RestartNumberedSynopsis) => "Numbered Synopsis (Restart at 1)",
        Some(SectionLayout::TextOnNewPage) => "Text Only (New Page)",
        Some(SectionLayout::ScriptTitlePage) => "Title Page (Text Only)",
        Some(SectionLayout::PartTitleAndText) => "Part Title and Text",
        Some(SectionLayout::PartTitleSubtitleAndText) => "Part Title, Subtitle, and Text",
        Some(SectionLayout::ChapterTitleAndText) => "Chapter Title and Text",
        Some(SectionLayout::ChapterTitleSubtitleAndText) => "Chapter Title, Subtitle, and Text",
    }
}

fn option_field_text(ui: &mut egui::Ui, label: &str, value: &mut String) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.text_edit_singleline(value).changed()
    })
    .inner
}

fn option_field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<String>,
    (id, scale): (Id, f32),
) -> (bool, egui::Response) {
    let mut text = value.clone().unwrap_or_default();
    ui.label(label);
    let editor = TextEdit::multiline(&mut text)
        .id(id)
        .font(editor_zoom::body_font(ui, scale))
        .desired_rows(3);
    let response = ui.add(editor);
    if response.changed() {
        let updated = (!text.is_empty()).then_some(text);
        if *value != updated {
            *value = updated;
            return (true, response);
        }
    }
    (false, response)
}

fn walk(items: &[Item]) -> Vec<&Item> {
    items
        .iter()
        .flat_map(|item| std::iter::once(item).chain(walk(&item.children)))
        .collect()
}

struct BinderDisclosure<'a> {
    overlay: Option<&'a mut HashMap<Uuid, bool>>,
    changed: bool,
}

impl BinderDisclosure<'_> {
    fn open(&self, item: &Item) -> bool {
        self.overlay
            .as_ref()
            .and_then(|states| states.get(&item.id).copied())
            .unwrap_or(item.expanded)
    }

    fn set(&mut self, item: &mut Item, expanded: bool) {
        if self.open(item) == expanded {
            return;
        }
        if let Some(states) = &mut self.overlay {
            states.insert(item.id, expanded);
        } else {
            item.expanded = expanded;
            self.changed = true;
        }
    }

    fn set_branch(&mut self, items: &mut [Item], expanded: bool) {
        for item in items.iter_mut().filter(|item| !item.children.is_empty()) {
            self.set(item, expanded);
            self.set_branch(&mut item.children, expanded);
        }
    }

    fn collapse_below(&mut self, items: &mut [Item], depth: usize) {
        for item in items {
            if depth == 0 {
                self.set_branch(&mut item.children, false);
            } else {
                self.collapse_below(&mut item.children, depth - 1);
            }
        }
    }
}

fn filing_destinations(ui: &mut egui::Ui, items: &[Item]) -> Option<Uuid> {
    for item in items
        .iter()
        .filter(|item| !matches!(item.kind, Kind::Trash | Kind::Timeline))
    {
        let destination = ui
            .push_id(item.id, |ui| {
                if item.children.is_empty() {
                    ui.button(&item.title).clicked().then_some(item.id)
                } else {
                    ui.menu_button(&item.title, |ui| {
                        if ui.button("File Here").clicked() {
                            Some(item.id)
                        } else {
                            filing_destinations(ui, &item.children)
                        }
                    })
                    .inner
                    .flatten()
                }
            })
            .inner;
        if destination.is_some() {
            return destination;
        }
    }
    None
}

fn script_mode_majority(modes: impl Iterator<Item = bool>) -> bool {
    modes
        .map(|enabled| if enabled { 1_i64 } else { -1 })
        .sum::<i64>()
        > 0
}

enum ScriveningsHeading<'a> {
    Group(Uuid),
    Label(&'a str),
}

struct ContinuousView<'a> {
    viewport: typewriter::Viewport,
    script_mode: bool,
    replay_history: Option<bool>,
    title_size: Option<f32>,
    toolbar: Option<&'a mut egui::Ui>,
}

struct BinderDisplay<'a> {
    focus_targets: &'a mut navigation_focus::FocusTargets,
    scrivenings_current: Option<Uuid>,
    reveal_path: &'a [Uuid],
    focus_target: bool,
    counts: &'a HashMap<Uuid, usize>,
    option_drag_duplicates: bool,
    drag_hover: &'a mut BinderDragHover,
    window: Option<&'a mut project_windows::WindowState>,
    trashed: &'a HashSet<Uuid>,
    allow_creation: bool,
    labels: Option<&'a [scribbler::metadata::Choice]>,
    routing: collection_editor::SidebarRouting,
    stacked: bool,
    scapple_drop: Option<&'a mut scapple_import::BinderBoardDrop>,
    planning: Option<&'a mut planning_binder::Projection>,
    maps: Option<&'a mut maps_binder::Projection>,
    planning_trash_flash: Option<planning_binder::TrashFlash>,
}

fn count_subdocuments(items: &[Item], counts: &mut HashMap<Uuid, usize>) -> usize {
    let mut total = items.len();
    for item in items.iter().filter(|item| !item.children.is_empty()) {
        let descendants = count_subdocuments(&item.children, counts);
        counts.insert(item.id, descendants);
        total += descendants;
    }
    total
}

fn collect_visible_subgroups(
    items: &[Item],
    selected: &std::collections::HashSet<Uuid>,
    selected_ancestor: bool,
    open: &impl Fn(&Item) -> bool,
    result: &mut Vec<Uuid>,
) {
    for item in items.iter().filter(|item| !item.children.is_empty()) {
        let selected_item = selected.contains(&item.id);
        if selected_ancestor && !selected_item {
            result.push(item.id);
        }
        if open(item) {
            collect_visible_subgroups(
                &item.children,
                selected,
                selected_ancestor || selected_item,
                open,
                result,
            );
        }
    }
}

fn visible_binder_items(
    items: &[Item],
    overlay: Option<&HashMap<Uuid, bool>>,
    visible: &mut Vec<Uuid>,
) {
    for item in items {
        if item.kind == Kind::Timeline {
            continue;
        }
        visible.push(item.id);
        if overlay
            .and_then(|states| states.get(&item.id))
            .copied()
            .unwrap_or(item.expanded)
        {
            visible_binder_items(&item.children, overlay, visible);
        }
    }
}

fn tree(
    ui: &mut egui::Ui,
    items: &mut [Item],
    selection: (Option<Uuid>, &[Uuid]),
    chose: &mut Option<(Uuid, Modifiers)>,
    second: &mut Option<TreeAction>,
    display: &mut BinderDisplay<'_>,
    disclosure: &mut BinderDisclosure<'_>,
) {
    for (index, item) in items.iter_mut().enumerate() {
        if item.kind == Kind::Timeline {
            continue;
        }
        if item.kind == Kind::Trash {
            if let Some(planning) = display.planning.take() {
                planning.show(ui);
            }
            if let Some(maps) = display.maps.take() {
                maps.show(ui);
            }
        }
        // Keep the focused row attached to its item when siblings reorder.
        let row_id = ui.make_persistent_id(item.id);
        ui.scope_builder(egui::UiBuilder::new().id(row_id), |ui| {
            let is_target = display.reveal_path.last() == Some(&item.id);
            let drag_open = display.drag_hover.open.contains(&item.id);
            let mut row = |ui: &mut egui::Ui, open| {
                let selected = if selection.1.contains(&item.id) {
                    Some(item.id)
                } else {
                    selection.0
                };
                let response = item_button(
                    ui,
                    item,
                    selected,
                    chose,
                    second,
                    display.trashed.contains(&item.id),
                    (display.routing, display.stacked),
                    !item.kind.is_root()
                        && !display.trashed.contains(&item.id)
                        && (!selection.1.contains(&item.id)
                            || selection.1.iter().all(|id| !display.trashed.contains(id))),
                    display.allow_creation,
                    open,
                );
                if response.id == ui.make_persistent_id(("rename binder title", item.id)) {
                    if is_target {
                        response.scroll_to_me(Some(egui::Align::Center));
                    }
                    return false;
                }
                if item.kind == Kind::Trash
                    && let Some(flash) = display.planning_trash_flash
                {
                    flash.paint(ui, response.rect);
                }
                display.focus_targets.sidebar(&response, selected == Some(item.id));
                if let Some(drop) = &mut display.scapple_drop {
                    drop.row(ui, &response, item.id);
                }
                if display.scrivenings_current == Some(item.id) && selected != Some(item.id) {
                    scrivenings::binder_indicator(ui, response.rect);
                }
                if let Some(window) = display.window.as_deref_mut() {
                    if cfg!(target_os = "macos")
                        && response.drag_started()
                        && matches!(item.kind, Kind::Text | Kind::Folder)
                    {
                        window.drag_started = Some(binder_drag_ids(item.id, selection.1));
                    }
                    if let Some(drop) = &mut window.binder_drop {
                        drop.row(ui, response.rect, index > 0, item);
                    }
                }
                let hovering = binder_drag(
                    ui,
                    &response,
                    item,
                    selection.1,
                    (display.option_drag_duplicates, true),
                    display
                        .window
                        .as_ref()
                        .and_then(|window| window.local_proxy_drop.as_ref()),
                    second,
                );
                if let Some(labels) = display.labels
                    && let Some(color) = scribbler::metadata::item_label_color(labels, item)
                {
                    ui.colored_label(egui::Color32::from_rgb(color[0], color[1], color[2]), "●");
                }
                if let Some(count) = display.counts.get(&item.id) {
                    ui.weak(count.to_string());
                }
                if is_target {
                    response.scroll_to_me(Some(egui::Align::Center));
                    if display.focus_target {
                        response.request_focus();
                    }
                }
                hovering
            };
            if item.children.is_empty() {
                row(ui, false);
            } else {
                let open = disclosure.open(item);
                let header_id = ui.make_persistent_id("children");
                let mut expansion =
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        ui.ctx(),
                        header_id,
                        open,
                    );
                let revealing = !is_target && display.reveal_path.contains(&item.id);
                expansion.set_open(open || revealing || drag_open);
                if revealing || drag_open {
                    ui.ctx().animate_bool_with_time(header_id, true, 0.0);
                }
                // Keep room for folder controls when the Binder is narrow.
                let indent = ui.spacing().indent;
                let room = ui.clip_rect().right() - ui.cursor().left();
                ui.spacing_mut().indent = indent.min((room - 68.0).max(8.0));
                let header = expansion.show_header(ui, |ui| row(ui, open || revealing || drag_open));
                let opened = header.is_open();
                if !drag_open || revealing || !opened {
                    disclosure.set(item, opened);
                }
                let (toggle, header, _) = header.body(|ui| {
                    tree(
                        ui,
                        &mut item.children,
                        selection,
                        chose,
                        second,
                        display,
                        disclosure,
                    );
                });
                ui.spacing_mut().indent = indent;
                if header.inner && !opened {
                    let now = ui.input(|input| input.time);
                    if display.drag_hover.hover(item.id, now) {
                        ui.ctx().request_repaint();
                    } else {
                        ui.ctx().request_repaint_after(Duration::from_millis(450));
                    }
                }
                if toggle.clicked() && ui.input(|input| input.modifiers.alt) {
                    disclosure.set_branch(&mut item.children, opened);
                    ui.ctx().request_repaint();
                }
            }
        });
    }
}

fn scroll_binder_during_drag(ui: &egui::Ui, proxy_pointer: Option<egui::Pos2>) {
    let pointer = proxy_pointer.or_else(|| {
        if has_local_binder_drag(ui.ctx()) {
            ui.input(|input| input.pointer.hover_pos())
        } else {
            None
        }
    });
    let clip = ui.clip_rect();
    let Some(pointer) = pointer.filter(|pointer| clip.contains(*pointer)) else {
        return;
    };
    let margin = 24.0;
    let strength = ((clip.top() + margin - pointer.y) / margin).clamp(0.0, 1.0)
        - ((pointer.y - clip.bottom() + margin) / margin).clamp(0.0, 1.0);
    if strength != 0.0 {
        let step = ui.input(|input| input.stable_dt.min(0.05));
        ui.scroll_with_delta(egui::vec2(0.0, strength * 360.0 * step));
        ui.ctx().request_repaint();
    }
}

struct BinderDrag {
    source: egui::ViewportId,
    ids: Vec<Uuid>,
}

fn has_local_binder_drag(ctx: &egui::Context) -> bool {
    egui::DragAndDrop::payload::<BinderDrag>(ctx)
        .is_some_and(|payload| payload.source == ctx.viewport_id())
}

#[derive(Default)]
struct BinderDragHover {
    target: Option<(Uuid, f64)>,
    open: HashSet<Uuid>,
    seen: bool,
}

impl BinderDragHover {
    fn hover(&mut self, item: Uuid, now: f64) -> bool {
        self.seen = true;
        let started = self
            .target
            .filter(|(id, _)| *id == item)
            .map_or(now, |(_, time)| time);
        self.target = Some((item, started));
        now - started >= 0.45 && self.open.insert(item)
    }
}

fn binder_drag_ids(id: Uuid, selection: &[Uuid]) -> Vec<Uuid> {
    if selection.contains(&id) {
        selection.to_vec()
    } else {
        vec![id]
    }
}

fn binder_drag(
    ui: &egui::Ui,
    response: &egui::Response,
    item: &Item,
    selection: &[Uuid],
    options: (bool, bool),
    proxy: Option<&project_windows::LocalProxyDrop>,
    action: &mut Option<TreeAction>,
) -> bool {
    let (option_drag_duplicates, allow_between) = options;
    if response.drag_started() && matches!(item.kind, Kind::Text | Kind::Folder) {
        response.dnd_set_drag_payload(BinderDrag {
            source: ui.ctx().viewport_id(),
            ids: binder_drag_ids(item.id, selection),
        });
    }
    let payload;
    let (ids, pointer, option) = if let Some(proxy) = proxy {
        if !response.interact_rect.contains(proxy.pointer)
            || ui.ctx().layer_id_at(proxy.pointer) != Some(response.layer_id)
        {
            return false;
        }
        (&proxy.ids, proxy.pointer, proxy.option)
    } else {
        let Some(local) = response
            .dnd_hover_payload::<BinderDrag>()
            .filter(|payload| payload.source == ui.ctx().viewport_id())
        else {
            return false;
        };
        payload = local;
        let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) else {
            return false;
        };
        (&payload.ids, pointer, ui.input(|input| input.modifiers.alt))
    };
    let copy = option_drag_duplicates && option;
    if !copy && ids.contains(&item.id) {
        return false;
    }
    let band = response.rect.height() / 4.0;
    let placement = if pointer.y < response.rect.top() + band {
        BinderDrop::Before
    } else if pointer.y > response.rect.bottom() - band {
        BinderDrop::After
    } else {
        BinderDrop::Into
    };
    if !allow_between && !matches!(placement, BinderDrop::Into) {
        return false;
    }
    let rect = response.rect;
    let stroke = ui.visuals().selection.stroke;
    match placement {
        BinderDrop::Into => {
            ui.painter()
                .rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
        }
        BinderDrop::Before | BinderDrop::After => {
            let y = if matches!(placement, BinderDrop::Before) {
                rect.top()
            } else {
                rect.bottom()
            };
            ui.painter().hline(rect.x_range(), y, stroke);
        }
    }
    let released = if let Some(proxy) = proxy {
        if proxy.released {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        proxy.released
    } else {
        response.dnd_release_payload::<BinderDrag>().is_some()
    };
    if released {
        *action = Some(TreeAction::DropItems(ids.clone(), item.id, placement, copy));
        return false;
    }
    matches!(placement, BinderDrop::Into)
}

fn click_modifiers(response: &egui::Response, button: egui::PointerButton) -> Modifiers {
    response.ctx.input(|input| {
        input.events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton {
                pos,
                button: released,
                pressed: false,
                modifiers,
            } if *released == button && response.interact_rect.contains(*pos) => Some(*modifiers),
            _ => None,
        }).unwrap_or(input.modifiers)
    })
}

fn duplicate_shortcut(ui: &egui::Ui, response: &egui::Response, item: &Item) -> bool {
    !item.kind.is_root()
        && response.has_focus()
        && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::D))
}

fn duplicate_menu(ui: &mut egui::Ui, enabled: bool) -> Option<bool> {
    for (label, with_children) in [
        ("Duplicate with Subdocuments", true),
        ("Duplicate without Subdocuments", false),
    ] {
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            ui.close();
            return Some(with_children);
        }
    }
    None
}

fn item_structure_shortcut(
    ui: &egui::Ui,
    response: &egui::Response,
    item: &Item,
) -> Option<TreeAction> {
    if duplicate_shortcut(ui, response, item) {
        return Some(TreeAction::Duplicate(item.id, true));
    }
    if response.has_focus() && matches!(item.kind, Kind::Folder | Kind::Text) {
        if ui.input_mut(|input| {
            input.consume_key(Modifiers::COMMAND, Key::Backspace)
                || input.consume_key(Modifiers::COMMAND, Key::Delete)
        }) {
            return Some(TreeAction::Trash(item.id));
        }
        for (key, action) in [
            (Key::G, TreeAction::Group(item.id)),
            (Key::U, TreeAction::Ungroup(item.id)),
        ] {
            if ui.input_mut(|input| input.consume_key(Modifiers::ALT | Modifiers::COMMAND, key)) {
                return Some(action);
            }
        }
    }
    None
}

fn item_structure_menu(ui: &mut egui::Ui, item: &Item) -> Option<TreeAction> {
    if !matches!(item.kind, Kind::Folder | Kind::Text) {
        return None;
    }
    if ui.button(tr("Group Selection…")).clicked() {
        ui.close();
        return Some(TreeAction::Group(item.id));
    }
    if !item.children.is_empty() && ui.button("Ungroup").clicked() {
        ui.close();
        return Some(TreeAction::Ungroup(item.id));
    }
    None
}

fn binder_accepts_new_child(item: &Item) -> bool {
    matches!(item.kind, Kind::Text | Kind::Folder | Kind::Draft | Kind::Research)
}

fn item_button(
    ui: &mut egui::Ui,
    item: &Item,
    selection: Option<Uuid>,
    chose: &mut Option<(Uuid, Modifiers)>,
    second: &mut Option<TreeAction>,
    trashed: bool,
    routing: (collection_editor::SidebarRouting, bool),
    duplicate_enabled: bool,
    allow_creation: bool,
    folder_open: bool,
) -> egui::Response {
    let rename = ui.make_persistent_id(("rename binder title", item.id));
    if let Some(mut draft) = ui.data_mut(|data| data.remove_temp::<String>(rename)) {
        let cancel = ui.memory(|memory| {
            memory.has_focus(rename) || memory.had_focus_last_frame(rename)
        }) && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
        let response = ui.add(
            TextEdit::singleline(&mut draft)
                .id(rename)
                .desired_width(ui.available_width()),
        );
        if cancel || response.lost_focus() || !response.has_focus() {
            response.surrender_focus();
            if !cancel && !draft.trim().is_empty() {
                *second = Some(TreeAction::Rename(item.id, draft.trim().to_owned()));
            }
        } else {
            ui.data_mut(|data| data.insert_temp(rename, draft));
        }
        return response;
    }
    let can_create = allow_creation && !trashed && binder_accepts_new_child(item);
    let mut row = |ui: &mut egui::Ui| {
        ui.horizontal(|ui| {
            const ACTION_WIDTH: f32 = 18.0;
            const ACTION_SPACING: f32 = 3.0;
            let row_rect = egui::Rect::from_min_size(
                ui.available_rect_before_wrap().min,
                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
            )
            .intersect(ui.clip_rect());
            let focus_key = ui.make_persistent_id(("binder creation focus", item.id));
            let focused = ui.memory(|memory| memory.focused());
            let show_actions = can_create
                && (ui.rect_contains_pointer(row_rect)
                    || ui.data(|data| {
                        data.get_temp::<[Id; 2]>(focus_key)
                            .is_some_and(|ids| focused.is_some_and(|id| ids.contains(&id)))
                    }));

            let actions_width = if show_actions {
                ACTION_WIDTH + ACTION_SPACING
            } else {
                0.0
            };
            if (row_rect.width() - actions_width >= 36.0 || !show_actions)
                && let Some(icon) = writing_utilities::binder_icon_picker(ui, item, folder_open, trashed)
            {
                *second = Some(TreeAction::Icon(item.id, icon));
            }
            let title = if item.title.trim().is_empty() {
                scrivenings::adaptive_title(item)
                    .chars()
                    .take(80)
                    .collect::<String>()
                    .into()
            } else {
                std::borrow::Cow::Borrowed(item.title.as_str())
            };
            let mut title_rect = ui.available_rect_before_wrap();
            if show_actions {
                title_rect.max.x = (row_rect.right() - actions_width).max(title_rect.left());
            }
            let title_id = ui.make_persistent_id(("title", item.id));
            let response = ui
                .scope_builder(
                    egui::UiBuilder::new().id(title_id).max_rect(title_rect),
                    |ui| {
                        if show_actions {
                            ui.shrink_clip_rect(title_rect);
                        }
                        ui.add(
                            egui::Button::selectable(selection == Some(item.id), title.as_ref())
                                .truncate()
                                .sense(egui::Sense::click_and_drag()),
                        )
                    },
                )
                .inner;
            if can_create {
                let mut ids = [response.id; 2];
                if show_actions {
                    let x = response.rect.right().min(row_rect.right() - actions_width)
                        + ACTION_SPACING;
                    let top = response.rect.center().y - ACTION_WIDTH / 2.0;
                    let label = tr("Add");
                    let rect = egui::Rect::from_min_size(
                        egui::pos2(x, top),
                        egui::vec2(ACTION_WIDTH, ACTION_WIDTH),
                    );
                    let button = ui.put(rect, egui::Button::new(""));
                    button.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, button.enabled(), label)
                    });
                    ToolbarIcon::NewText.paint(ui, &button);
                    ids[1] = button.id;
                    if button.on_hover_text(tr("Add Child")).clicked() {
                        *second = Some(TreeAction::CreateChild(item.id));
                    }
                }
                ui.data_mut(|data| data.insert_temp(focus_key, ids));
            }
            response
        })
        .inner
    };
    let response = if item.binder_separator {
        egui::Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .corner_radius(4.0)
            .inner_margin(egui::Margin::symmetric(4, 1))
            .show(ui, row)
            .inner
    } else {
        row(ui)
    };
    if response.double_clicked()
        && matches!(item.kind, Kind::Text | Kind::Folder)
        && click_modifiers(&response, egui::PointerButton::Primary).is_none()
    {
        use egui::text::{CCursor, CCursorRange};

        let mut state = egui::text_edit::TextEditState::default();
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(item.title.chars().count()),
        )));
        state.store(ui.ctx(), rename);
        ui.data_mut(|data| data.insert_temp(rename, item.title.clone()));
        ui.memory_mut(|memory| memory.request_focus(rename));
        ui.ctx().request_repaint();
    } else if response.enabled()
        && response.has_focus()
        && ui.input_mut(|input| {
            input.modifiers.is_none() && input.consume_key(Modifiers::NONE, Key::Space)
        })
    {
        // egui also treats Space as a button click. Keep Binder navigation out of this path.
        *second = Some(TreeAction::ReferenceSelection(item.id));
    } else if response.clicked() {
        response.request_focus();
        *chose = Some((item.id, click_modifiers(&response, egui::PointerButton::Primary)));
    }
    if let Some(action) = item_structure_shortcut(ui, &response, item) {
        *second = Some(action);
    }
    if response.has_focus() {
        if let Some(direction) = outline_group_jump::shortcut(ui) {
            *second = Some(TreeAction::JumpBinderGroup(item.id, direction));
        }
        if ui.input_mut(|input| {
            input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                || (!cfg!(target_os = "macos") && input.consume_key(Modifiers::COMMAND, Key::Y))
        }) {
            *second = Some(TreeAction::BinderHistory { redo: true });
        } else if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Z)) {
            *second = Some(TreeAction::BinderHistory { redo: false });
        }
        if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND | Modifiers::CTRL, Key::Num0))
        {
            *second = Some(TreeAction::CollapseBelow(item.id));
        }
        for (key, action) in [
            (Key::ArrowUp, TreeAction::MoveByKeyboard(item.id, -1)),
            (Key::ArrowDown, TreeAction::MoveByKeyboard(item.id, 1)),
            (Key::ArrowLeft, TreeAction::ChangeIndent(item.id, false)),
            (Key::ArrowRight, TreeAction::ChangeIndent(item.id, true)),
        ] {
            if ui.input_mut(|input| input.consume_key(Modifiers::CTRL | Modifiers::COMMAND, key)) {
                *second = Some(action);
            }
        }
        for (key, expand) in [(Key::ArrowLeft, false), (Key::ArrowRight, true)] {
            if ui.input_mut(|input| input.consume_key(Modifiers::ALT, key)) {
                *second = Some(TreeAction::NavigateDisclosure(item.id, expand, true));
            } else if ui.input_mut(|input| input.consume_key(Modifiers::NONE, key)) {
                *second = Some(TreeAction::NavigateDisclosure(item.id, expand, false));
            }
        }
        for (key, expanded) in [(Key::Num9, true), (Key::Num0, false)] {
            if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, key)) {
                *second = Some(TreeAction::SetExpansion(None, expanded));
            }
        }
    }
    response.context_menu(|ui| {
        if can_create {
            if ui.button(tr("Add Child")).clicked() {
                *second = Some(TreeAction::CreateChild(item.id));
                ui.close();
            }
            ui.separator();
        }

        if !item.children.is_empty() {
            for (label, expanded) in [("Expand Branch", true), ("Collapse Branch", false)] {
                if ui.button(label).clicked() {
                    *second = Some(TreeAction::SetExpansion(Some(item.id), expanded));
                    ui.close();
                }
            }
        }
        if let Some(icon) = writing_utilities::icon_menu(ui, item.icon) {
            *second = Some(TreeAction::Icon(item.id, icon));
            ui.close();
        }
        if let Some(route) = collection_editor::binder_routing_menu(ui, routing.0, routing.1) {
            *second = Some(TreeAction::BinderRouting(route));
        }
        if ui.button("Open in First Editor").clicked() {
            *second = Some(TreeAction::OpenFirst(item.id));
            ui.close();
        }
        if ui.button("Open in Second Editor").clicked() {
            *second = Some(TreeAction::OpenSecond(item.id));
            ui.close();
        }
        if ui.button("Open in Other Editor").clicked() {
            *second = Some(TreeAction::OpenOtherEditor(item.id));
            ui.close();
        }
        if copyholders::selection_context_menu(ui, !item.kind.is_root()) {
            *second = Some(TreeAction::OpenInCopyholder(item.id));
        }
        if item.kind == Kind::Text && ui.button("Open Reference Panel").clicked() {
            *second = Some(TreeAction::Reference(item.id));
            ui.close();
        }
        if ui.button("Export Word (.docx)…").clicked() {
            *second = Some(TreeAction::ExportWord(item.id));
            ui.close();
        }
        if let Some(full) = duplicate_menu(ui, duplicate_enabled) {
            *second = Some(TreeAction::Duplicate(item.id, full));
        }
        if matches!(item.kind, Kind::Folder | Kind::Text) {
            let mut separator = item.binder_separator;
            if ui
                .checkbox(&mut separator, "Show as Binder Separator")
                .changed()
            {
                *second = Some(TreeAction::ToggleBinderSeparator(item.id));
                ui.close();
            }
            if let Some(action) = item_structure_menu(ui, item) {
                *second = Some(action);
            }
            for (label, action) in [
                ("Move Up", TreeAction::Move(item.id, -1)),
                ("Move Down", TreeAction::Move(item.id, 1)),
                ("Outdent", TreeAction::ChangeIndent(item.id, false)),
                ("Indent", TreeAction::ChangeIndent(item.id, true)),
                if trashed {
                    ("Delete Permanently…", TreeAction::PurgeTrash(item.id))
                } else {
                    ("Move to Trash", TreeAction::Trash(item.id))
                },
            ] {
                if ui.button(label).clicked() {
                    *second = Some(action);
                    ui.close();
                }
            }
        }
        if item.kind == Kind::Trash
            && ui
                .add_enabled(!item.children.is_empty(), egui::Button::new("Empty Trash…"))
                .clicked()
        {
            *second = Some(TreeAction::EmptyTrash);
            ui.close();
        }
    });
    response
}

fn char_byte(text: &str, index: usize) -> Option<usize> {
    text.char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(text.len()))
        .nth(index)
}

fn is_openable_project(path: &std::path::Path) -> bool {
    is_native_project(path) || is_scrivener_project(path)
}

fn is_scrivener_project(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("scriv") || extension.eq_ignore_ascii_case("scrivx")
    })
}

fn is_native_project(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(PROJECT_EXTENSION))
}

fn with_extension(mut path: PathBuf, extension: &str) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension(extension);
    }
    path
}

fn beep() {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "AppKit", kind = "framework")]
        unsafe extern "C" {
            fn NSBeep();
        }
        unsafe { NSBeep() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        use std::io::Write;
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(b"\x07").and_then(|_| stdout.flush());
    }
}

fn ui_contains_keyboard_focus(ui: &egui::Ui) -> bool {
    ui.is_enabled()
        && ui
            .memory(|memory| memory.focused())
            .and_then(|focused| ui.ctx().read_response(focused))
            .is_some_and(|response| {
                response.layer_id == ui.layer_id()
                    && ui
                        .max_rect()
                        .intersect(ui.clip_rect())
                        .contains(response.interact_rect.center())
            })
}

fn opml_content_label(content: ExportContent) -> &'static str {
    match content {
        ExportContent::Titles => "Titles Only",
        ExportContent::Synopses => "Titles and Synopses",
        ExportContent::Text => "Titles and Text",
        ExportContent::Notes => "Titles and Notes",
    }
}

fn confirm_compile_folder_reuse(path: &std::path::Path) -> Option<bool> {
    match rfd::MessageDialog::new()
        .set_title(tr("Reuse Existing Folder?"))
        .set_description(tr("{path} already exists. Keep unrelated files in this folder? Choosing No replaces the entire folder.").replace("{path}", &path.to_string_lossy()))
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNoCancel)
        .show()
    {
        rfd::MessageDialogResult::Yes => Some(true),
        rfd::MessageDialogResult::No => Some(false),
        _ => None,
    }
}

fn confirm_odt_fallback(reason: scribbler::compile::OdtFallback) -> bool {
    let reason = match reason {
        scribbler::compile::OdtFallback::Unavailable => {
            tr("The preferred OpenDocument export route is unavailable.").to_owned()
        }
        scribbler::compile::OdtFallback::ConversionFailed(error) => {
            format!("{} {error}", tr("The preferred OpenDocument conversion failed."))
        }
    };
    rfd::MessageDialog::new()
        .set_title(tr("OpenDocument Export"))
        .set_description(format!("{reason} {}", tr("Export Anyway uses a compatibility route that may lose custom fonts and page formatting.")))
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(tr("Export Anyway").into(), tr("Cancel").into()))
        .show()
        == rfd::MessageDialogResult::Custom(tr("Export Anyway").into())
}

fn confirm_file_replacement(path: &std::path::Path) -> bool {
    rfd::MessageDialog::new()
        .set_title(tr("Replace Existing Output?"))
        .set_description(tr("{path} already exists. Replace it?").replace("{path}", &path.to_string_lossy()))
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

#[cfg(target_os = "macos")]
fn viewer_name(path: &std::path::Path) -> std::borrow::Cow<'_, str> {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}

#[cfg(target_os = "macos")]
use compile_viewer::open as open_compiled_file;

#[cfg(not(target_os = "macos"))]
fn open_compiled_file(_: &std::path::Path, _: Option<&std::path::Path>) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Opening compiled output is available on macOS.",
    ))
}

fn title_from_path(path: &std::path::Path) -> String {
    path.file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled Project".into())
}

fn style_affix_field(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(
            TextEdit::multiline(value)
                .desired_rows(1)
                .desired_width(200.0),
        );
    });
}

fn markdown_metadata_rows(ui: &mut egui::Ui, rows: &mut Vec<MarkdownMetadataRow>) -> Option<usize> {
    let mut remove = None;
    for (index, row) in rows.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut row.key)
                        .hint_text("Field")
                        .desired_width(100.0),
                );
                ui.add(
                    TextEdit::singleline(&mut row.value)
                        .hint_text("Value")
                        .desired_width(220.0),
                );
                if ToolbarIcon::Trash.action(ui, "Remove", true).clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        rows.remove(index);
    }
    if ui.button("Add field").clicked() {
        rows.push(MarkdownMetadataRow::default());
    }
    remove
}

fn markdown_metadata_insertion(
    ui: &mut egui::Ui,
    rows: &[MarkdownMetadataRow],
    insertion: &mut Option<usize>,
) {
    let label = |position: Option<usize>| match position {
        None => "Project fields first, document last".to_owned(),
        Some(0) => "Before format fields".to_owned(),
        Some(position) => {
            let key = rows[position - 1].key.trim();
            if key.is_empty() {
                format!("After field {position}")
            } else {
                format!("After field {position} ({key})")
            }
        }
    };
    let selected = insertion.map(|position| position.min(rows.len()));
    egui::ComboBox::from_label("Project and document metadata position")
        .selected_text(label(selected))
        .show_ui(ui, |ui| {
            ui.selectable_value(insertion, None, label(None));
            for position in (0..=rows.len()).map(Some) {
                ui.selectable_value(insertion, position, label(position));
            }
        });
}

#[cfg(test)]
mod web_editable_import_tests;

fn plain_text_reference_options(
    ui: &mut egui::Ui,
    settings: &mut CompileSettings,
) -> egui::Response {
    ui.checkbox(
        &mut settings.plain_text_section_references,
        "Include section references",
    );
    ui.add_enabled(
        settings.plain_text_section_references,
        egui::Checkbox::new(
            &mut settings.plain_text_identifiers_only,
            "Identifiers only",
        ),
    )
}

#[cfg(test)]
mod proof_review_tests;

#[cfg(all(test, target_os = "macos"))]
mod pdf_proof_tests;

#[cfg(test)]
mod binder_image_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::compile::CompilePreset;
    use std::fs;

    #[test]
    fn transcription_opens_research_in_other_editor_without_moving_manuscript() {
        let mut workspace = Workspace::blank();
        let manuscript = workspace.project.items[0].children[0].id;
        let research = workspace.project.items[1].id;
        let mut clip = Item::new("Clip", Kind::Text);
        clip.external_media = Some(PathBuf::from("clip.wav"));
        let clip = workspace
            .project
            .add_relative(clip, Some(research))
            .unwrap();
        workspace.open_in_pane(Some(manuscript), false);
        workspace.apply_tree_action(TreeAction::OpenOtherEditor(clip));
        assert_eq!(
            (workspace.selected, workspace.secondary),
            (Some(manuscript), Some(clip))
        );
        assert!(!workspace.active_secondary);
        workspace.open_in_pane(Some(manuscript), true);
        workspace.apply_tree_action(TreeAction::OpenOtherEditor(clip));
        assert_eq!(
            (workspace.selected, workspace.secondary),
            (Some(clip), Some(manuscript))
        );
        assert!(workspace.active_secondary);
    }

    #[test]
    fn transcription_timestamp_replaces_selection_with_style_and_one_undo() {
        let mut workspace = Workspace::blank();
        let item_id = workspace.project.items[0].children[0].id;
        let item = workspace.project.get_mut(item_id).unwrap();
        item.text = "Start Éva finish".to_owned();
        item.rich_text.get_or_insert_with(Default::default).apply(
            &item.text,
            6..10,
            scribbler::rich_text::FormatChange::Bold(true),
        );
        let body = Id::new(("body", item_id, false));
        let ctx = egui::Context::default();
        let select_and_insert = |ui: &mut egui::Ui, text: &str, range, pattern| {
            let mut state =
                egui::text_edit::TextEditState::load(ui.ctx(), body).unwrap_or_default();
            state.cursor.set_char_range(Some(range));
            state.store(ui.ctx(), body);
            let stamp = scribbler::scriptwriting::format_media_timestamp(65.4, pattern).unwrap();
            rich_view::queue_timestamp(ui, body, text, stamp);
        };
        let _ = ctx.run_ui(Default::default(), |ui| {
            let text = &workspace.project.get(item_id).unwrap().text;
            let end = egui::text::CCursor::new(text.chars().count());
            select_and_insert(ui, text, egui::text::CCursorRange::one(end), "");
            workspace.edit_text_item(ui, item_id, false);
        });
        assert_eq!(
            workspace.project.get(item_id).unwrap().text,
            "Start Éva finish00:01:05"
        );
        let _ = ctx.run_ui(Default::default(), |ui| {
            let text = &workspace.project.get(item_id).unwrap().text;
            let cursor = egui::text::CCursor::new;
            select_and_insert(
                ui,
                text,
                egui::text::CCursorRange::two(cursor(6), cursor(9)),
                "HH:mm:ss.SSS",
            );
            workspace.edit_text_item(ui, item_id, false);
        });
        let item = workspace.project.get(item_id).unwrap();
        assert_eq!(item.text, "Start 00:01:05.400 finish00:01:05");
        assert!(item.rich_text.as_ref().unwrap().format_at(17).bold);
        assert!(!item.rich_text.as_ref().unwrap().format_at(18).bold);
        let undo = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(undo, |ui| workspace.edit_text_item(ui, item_id, false));
        assert_eq!(
            workspace.project.get(item_id).unwrap().text,
            "Start Éva finish00:01:05"
        );
    }

    #[test]
    fn managed_media_replacement_gates_selection_and_refreshes_both_views() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-replace-media-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let png = directory.join("original.png");
        let jpeg = directory.join("replacement.jpg");
        image::RgbImage::from_pixel(9, 5, image::Rgb([255, 0, 0]))
            .save(&png)
            .unwrap();
        image::RgbImage::from_pixel(13, 7, image::Rgb([0, 255, 0]))
            .save(&jpeg)
            .unwrap();
        let mut workspace = Workspace::blank();
        let text = workspace.selected.unwrap();
        let research = workspace.project.items[1].id;
        let original = interchange::import_file(&png).unwrap();
        let id = original.id;
        assert!(workspace.project.insert(original.clone(), research, None));
        assert_eq!(workspace.managed_research_selection(), None);
        workspace.selected = Some(id);
        workspace.binder_selection = vec![id, text];
        assert_eq!(workspace.managed_research_selection(), None);
        workspace.binder_selection = vec![id];
        assert_eq!(
            workspace.managed_research_selection(),
            Some((id, ResearchMediaKind::Image))
        );

        let ctx = egui::Context::default();
        let draw = |workspace: &mut Workspace| {
            ctx.run_ui(Default::default(), |ui| {
                let item = workspace.project.get(id).unwrap();
                ui.columns(2, |panes| {
                    assert!(workspace.media_viewer.draw(&mut panes[0], item, false));
                    assert!(workspace.media_viewer.draw(&mut panes[1], item, true));
                });
            })
            .textures_delta
            .set
            .into_iter()
            .map(|(_, delta)| delta.image.size())
            .collect::<Vec<_>>()
        };
        assert_eq!(
            draw(&mut workspace)
                .into_iter()
                .filter(|size| *size == [9, 5])
                .count(),
            2
        );
        workspace.finish_research_replacement(id, None);
        assert!(!workspace.dirty());
        assert_eq!(workspace.project.get(id), Some(&original));
        workspace.finish_research_replacement(id, Some(&directory.join("missing.jpg")));
        assert!(
            workspace
                .problem
                .take()
                .unwrap()
                .starts_with("Could not replace")
        );
        assert!(!workspace.dirty());
        assert_eq!(workspace.project.get(id), Some(&original));
        assert!(draw(&mut workspace).into_iter().all(|size| size != [9, 5]));

        workspace.finish_research_replacement(id, Some(&jpeg));
        assert!(workspace.dirty());
        assert_eq!(workspace.selected, Some(id));
        assert_eq!(
            draw(&mut workspace)
                .into_iter()
                .filter(|size| *size == [13, 7])
                .count(),
            2
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn outline_export_scope_is_limited_to_rows_and_deduplicates_nested_selection() {
        let mut workspace = Workspace::blank();
        let draft = &mut workspace.project.items[0];
        let leaf = draft.children.remove(0);
        let leaf_id = leaf.id;
        let mut folder = Item::new("Folder", Kind::Folder);
        let folder_id = folder.id;
        folder.children.push(leaf);
        draft.children.push(folder);
        workspace.selected = Some(draft.id);
        workspace.secondary = Some(leaf_id);

        assert_eq!(workspace.outline_scope(false), None);
        workspace.cards = false;
        workspace.secondary_cards = false;
        assert_eq!(
            workspace.outline_scope(false),
            Some(vec![folder_id, leaf_id])
        );
        assert_eq!(workspace.outline_scope(true), None);
        workspace.binder_selection = vec![leaf_id, folder_id];
        assert_eq!(
            workspace.outline_scope(false),
            Some(vec![folder_id, leaf_id])
        );
        workspace.continuous[0] = true;
        assert_eq!(workspace.outline_scope(false), None);
    }

    #[test]
    fn normalized_outline_export_checks_replacement_and_retains_preferences() {
        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        let options = ExportOptions {
            encoding: TableEncoding::Windows1252,
            format: TableFormat::Tsv,
            visible_columns_only: false,
        };
        workspace.preferences.outline_export = options;
        let directory = std::env::temp_dir().join(format!("scribbler-outline-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let picked = directory.join("rows.csv");
        let destination = directory.join("rows.tsv");
        let previous = b"previous export";
        fs::write(&destination, previous).unwrap();

        assert!(!workspace.finish_outline_export(&[id], options, false, None, |_| panic!()));
        assert!(!workspace.finish_outline_export(
            &[id],
            options,
            false,
            Some(picked.clone()),
            |path| {
                assert_eq!(path, destination);
                false
            })
        );
        assert_eq!(fs::read(&destination).unwrap(), previous);
        assert!(!picked.exists());
        assert!(!workspace.finish_outline_export(
            &[Uuid::new_v4()],
            options,
            false,
            Some(picked),
            |_| true
        ));
        assert_eq!(fs::read(&destination).unwrap(), previous);
        let saved = directory.join("preferences.json");
        workspace.preferences.write(&saved).unwrap();
        assert_eq!(Preferences::read(&saved).unwrap().outline_export, options);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn opml_import_inserts_ordered_siblings_at_selection_and_rolls_back_on_error() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        let first = workspace.project.items[0].children[0].id;
        let next = workspace
            .project
            .add_relative(Item::new("Next", Kind::Text), Some(first))
            .unwrap();
        workspace.selected = Some(first);
        workspace.preferences.opml_import = opml::ImportOptions {
            notes: ImportNotes::Synopsis,
            headings_as_text: false,
            wrap_in_folder: false,
        };
        let directory = std::env::temp_dir().join(format!("scribbler-opml-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let outline = directory.join("outline.OPML");
        fs::write(
            &outline,
            r#"<opml version="2.0"><head/><body>
            <outline text="Chapter"><outline text="Scene" _note="Summary"/></outline>
            <outline text="Another"/>
            </body></opml>"#,
        )
        .unwrap();
        let text = directory.join("After.txt");
        fs::write(&text, "Imported text").unwrap();
        let invalid = directory.join("Invalid.opml");
        fs::write(&invalid, "<opml>").unwrap();

        workspace.import_paths(&[outline.clone(), invalid]);
        assert!(workspace.problem.is_some());
        assert_eq!(workspace.project.get(draft).unwrap().children.len(), 2);
        assert_eq!(workspace.selected, Some(first));

        workspace.problem = None;
        workspace.import_paths(&[outline.clone(), text]);
        assert!(workspace.problem.is_none());
        let children = &workspace.project.get(draft).unwrap().children;
        assert_eq!(children.len(), 5);
        assert_eq!(children[0].id, first);
        assert_eq!(children[1].title, "Chapter");
        assert_eq!(children[1].kind, Kind::Folder);
        assert_eq!(children[1].children[0].synopsis.as_deref(), Some("Summary"));
        assert_eq!(children[2].title, "Another");
        assert_eq!(children[3].title, "After");
        assert_eq!(children[4].id, next);
        assert_eq!(workspace.selected, Some(children[3].id));

        let research = workspace.project.items[1].id;
        workspace.selected = Some(research);
        workspace.import_paths(&[outline]);
        assert_eq!(workspace.selected, Some(research));
        let children = &workspace.project.get(research).unwrap().children;
        assert_eq!(children.len(), 2);
        assert_eq!(children[0].title, "Chapter");
        assert_eq!(children[1].title, "Another");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn opml_export_is_disabled_in_outliner_until_binder_row_is_selected() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        workspace.selected = Some(draft);
        workspace.cards = false;
        workspace.opml_focused_editor = Some(false);
        assert!(!workspace.can_export_opml());

        workspace.select_binder_row(draft, Modifiers::NONE, &[draft]);
        assert_eq!(workspace.selected, Some(draft));
        assert!(workspace.can_export_opml());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn opml_export_tracks_accessibility_focus_in_outliner() {
        use egui::accesskit::{Action, ActionRequest, Role, TreeId};

        let mut workspace = Workspace::blank();
        workspace.selected = Some(workspace.project.items[0].id);
        workspace.cards = false;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();

        let initial = ctx.run_ui(Default::default(), |ui| {
            workspace.editor(ui, false);
        });
        let title = initial
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .unwrap()
            .0;
        assert!(workspace.can_export_opml());

        let input = egui::RawInput {
            events: vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Focus,
                target_tree: TreeId::ROOT,
                target_node: title,
                data: None,
            })],
            ..Default::default()
        };
        let focused = ctx.run_ui(input, |ui| {
            workspace.editor(ui, false);
        });
        assert_eq!(
            focused.platform_output.accesskit_update.unwrap().focus,
            title
        );
        assert!(!workspace.can_export_opml());
    }

    #[test]
    fn opml_export_checks_replacement_after_normalizing_extension() {
        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        let directory = std::env::temp_dir().join(format!("scribbler-opml-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let picked = directory.join("outline.txt");
        let destination = directory.join("outline.opml");
        fs::write(&destination, b"previous export").unwrap();
        assert!(!workspace.finish_opml_export(
            &[id],
            false,
            ExportContent::Titles,
            Some(picked.clone()),
            |path| {
                assert_eq!(path, destination);
                false
            },
        ));
        assert_eq!(fs::read(&destination).unwrap(), b"previous export");
        assert!(workspace.finish_opml_export(
            &[id],
            false,
            ExportContent::Titles,
            Some(picked.clone()),
            |_| true,
        ));
        assert!(fs::read_to_string(destination).unwrap().contains("<opml"));
        assert!(!picked.exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn binder_trash_moves_selection_and_purges_only_items_still_in_trash() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        let research = workspace.project.items[1].id;
        let trash = workspace.project.items[2].id;
        let first = workspace.project.items[0].children[0].id;
        let second = workspace
            .project
            .add_relative(Item::new("Second", Kind::Text), Some(research))
            .unwrap();
        workspace.binder_selection = vec![first, second];
        workspace.apply_tree_action(TreeAction::Trash(first));
        assert_eq!(
            workspace
                .project
                .get(trash)
                .unwrap()
                .children
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            [first, second]
        );

        workspace.binder_selection = vec![first, second];
        workspace.apply_tree_action(TreeAction::PurgeTrash(first));
        let prompt = workspace.confirm_trash.take().unwrap();
        assert!(workspace.project.get(first).is_some());
        assert!(workspace.project.file_items(&[second], draft));
        workspace.purge_confirmed_trash(prompt);
        assert!(workspace.project.get(first).is_none());
        assert!(workspace.project.get(second).is_some());
    }

    #[test]
    fn binder_drag_hover_requires_a_continuous_pause_on_each_group() {
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let mut hover = BinderDragHover::default();
        assert!(!hover.hover(first, 0.0));
        assert!(!hover.hover(second, 0.4));
        assert!(!hover.hover(first, 0.6));
        assert!(hover.hover(first, 1.1));
        assert!(hover.open.contains(&first));
        assert!(!hover.hover(second, 1.2));
        assert!(hover.hover(second, 1.7));
        assert_eq!(hover.open, HashSet::from([first, second]));
    }

    #[test]
    fn drop_disclosure_respects_the_collapse_preference() {
        let mut workspace = Workspace::blank();
        let group = workspace.project.items[0].id;
        let child = workspace.project.items[0].children[0].id;
        workspace.project.items[0].expanded = false;

        workspace.preferences.collapse_binder_after_drop = true;
        workspace.binder_drag_hover.open.insert(group);
        workspace.finish_binder_drop(child, vec![child]);
        assert!(!workspace.project.items[0].expanded);
        assert!(workspace.tree_reveal.is_none());
        assert_eq!(workspace.selected, Some(child));

        workspace.preferences.collapse_binder_after_drop = false;
        workspace.binder_drag_hover.open.insert(group);
        workspace.finish_binder_drop(child, vec![child]);
        assert!(workspace.project.items[0].expanded);
        assert!(workspace.tree_reveal.is_some());
    }

    #[test]
    fn binder_child_creation_uses_hovered_destination_at_wide_and_narrow_widths() {
        for width in [360.0, 96.0] {
            let mut workspace = Workspace::blank();
            let selected = workspace.project.items[0].children[0].id;
            let mut parent = Item::new("Parent", Kind::Folder);
            let nested = Item::new("Nested document with a long title", Kind::Text);
            let destination = nested.id;
            parent.children.push(nested);
            parent.expanded = true;
            workspace.project.items[0].children.push(parent);
            workspace.project.items[0].expanded = true;
            workspace.open_in_pane(Some(selected), false);

            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let panel_id = Id::new(("project", ctx.viewport_id()));
            ctx.data_mut(|data| data.insert_persisted(panel_id.with("manual width"), width));
            let frame = |workspace: &mut Workspace, events| {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600.0, 600.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| workspace.draw_binder(ui),
                )
            };
            let location = |output: &egui::FullOutput, label: &str| {
                output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .find_map(|(_, node)| {
                        (node.label() == Some(label)).then(|| node.bounds()).flatten()
                    })
            };
            let output = frame(&mut workspace, vec![]);
            let title = location(&output, "Nested document with a long title").unwrap();
            let row_y = ((title.y0 + title.y1) * 0.5) as f32;
            let label = "Add";
            let _ = frame(&mut workspace, vec![egui::Event::PointerGone]);
            let output = frame(&mut workspace, vec![]);
            assert!(location(&output, label).is_none(), "{label} visible before hover at {width}px");
            let output = frame(
                &mut workspace,
                vec![egui::Event::PointerMoved(egui::pos2(width - 15.0, row_y))],
            );
            let bounds = location(&output, label).unwrap_or_else(|| panic!("Missing {label} at {width}px"));
            assert!(bounds.x1 <= f64::from(width - 10.0), "{label} spills past panel content at {width}px: {bounds:?}");
            let pos = egui::pos2(
                ((bounds.x0 + bounds.x1) * 0.5) as f32,
                ((bounds.y0 + bounds.y1) * 0.5) as f32,
            );
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let _ = frame(
                &mut workspace,
                vec![egui::Event::PointerMoved(pos), pointer(true)],
            );
            let _ = frame(&mut workspace, vec![pointer(false)]);
            let children = &workspace.project.get(destination).unwrap().children;
            assert_eq!(children.last().map(|item| item.kind), Some(Kind::Text));
            assert_eq!(workspace.selected, children.last().map(|item| item.id));
            assert_eq!(workspace.project.get(destination).unwrap().children.len(), 1);
            let parent = workspace.project.get(destination).unwrap();
            assert_ne!(
                workspace.single_item_view(parent, false),
                text_group_navigation::View::Document,
            );
        }
    }

    #[test]
    fn opening_binder_document_draws_without_widget_id_warnings() {
        fn warnings(shape: &egui::Shape, found: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) if text.galley.text().contains(" use of ") => {
                    found.push(text.galley.text().to_owned());
                }
                egui::Shape::Rect(rect)
                    if rect.stroke.color == Color32::RED && rect.stroke.width == 2.0 =>
                {
                    found.push(format!("Widget ID changed at {:?}", rect.rect));
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        warnings(shape, found);
                    }
                }
                _ => {}
            }
        }

        let mut workspace = Workspace::blank();
        workspace.inspector = true;
        workspace.preferences.page_view.footer = false;
        let draft = &mut workspace.project.items[0];
        draft.expanded = true;
        let mut item = Item::new("New reference document", Kind::Text);
        item.text = "Body text".into();
        item.notes = Some("Document notes".into());
        let id = item.id;
        draft.children.push(item);
        let first = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(first).unwrap().text = "Previous document text".into();
        workspace.open_in_pane(Some(first), false);
        let ctx = egui::Context::default();
        workspace.apply_appearance(&ctx);
        ctx.enable_accesskit();
        ctx.options_mut(|options| options.warn_on_id_clash = true);
        ctx.global_style_mut(|style| style.debug.warn_if_rect_changes_id = true);
        let mut frame = eframe::Frame::_new_kittest();
        let mut draw = |events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(862.0, 882.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| eframe::App::ui(&mut workspace, ui, &mut frame),
            )
        };
        draw(vec![]);
        let output = draw(vec![]);
        let pos = toolbar_icons::control_position(&output, "New reference document").unwrap();
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut found = Vec::new();
        for shape in &output.shapes {
            warnings(&shape.shape, &mut found);
        }
        for events in [
            vec![egui::Event::PointerMoved(pos), pointer(true)],
            vec![pointer(false)],
            vec![],
        ] {
            let output = draw(events);
            for shape in &output.shapes {
                warnings(&shape.shape, &mut found);
            }
        }
        assert_eq!(workspace.selected, Some(id));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn binder_document_and_image_selection_returns_to_editor() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        let document = workspace.project.items[0].children[0].id;
        let mut image = Item::new("Reference image", Kind::Text);
        image.external_media = Some("reference.png".into());
        let image_id = image.id;
        assert!(media_view::has_editor_preview(&image));
        workspace.project.items[1].children.push(image);
        let visible = [draft, document, image_id];

        workspace.planning_view.open = true;
        workspace.select_binder_row(draft, Modifiers::NONE, &visible);
        assert!(workspace.planning_view.replaces_editor());

        for id in [document, image_id] {
            workspace.planning_view.open = true;
            workspace.select_binder_row(id, Modifiers::NONE, &visible);
            assert!(!workspace.planning_view.open);
            assert_eq!(workspace.selected, Some(id));
            assert_eq!(
                workspace.editor_mode(false),
                Some(text_group_navigation::View::Document)
            );
        }
    }

    #[test]
    fn binder_double_click_renames_documents_and_folders_inline() {
        for kind in [Kind::Text, Kind::Folder] {
            let mut workspace = Workspace::blank();
            let item = Item::new("Original title", kind);
            let id = item.id;
            workspace.project.items[0].children.push(item);
            let ctx = egui::Context::default();
            let mut time = 0.0;
            let mut frame = |workspace: &mut Workspace, events| {
                time += 0.025;
                let mut center = egui::Pos2::ZERO;
                let mut action = None;
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        time: Some(time),
                        ..Default::default()
                    },
                    |ui| {
                        center = item_button(
                            ui,
                            workspace.project.get(id).unwrap(),
                            None,
                            &mut None,
                            &mut action,
                            false,
                            Default::default(),
                            true,
                            true,
                            false,
                        )
                        .rect
                        .center();
                    },
                );
                if let Some(action) = action {
                    workspace.apply_tree_action(action);
                }
                center
            };
            let key = |key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            for (replacement, finish) in [("Discarded", Key::Escape), ("New title", Key::Enter)] {
                let pos = frame(&mut workspace, vec![]);
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                for _ in 0..2 {
                    frame(
                        &mut workspace,
                        vec![egui::Event::PointerMoved(pos), button(true)],
                    );
                    frame(&mut workspace, vec![button(false)]);
                }
                frame(&mut workspace, vec![egui::Event::Text(replacement.into())]);
                assert_eq!(workspace.project.get(id).unwrap().title, "Original title");
                frame(&mut workspace, vec![key(finish)]);
                if finish == Key::Escape {
                    assert_eq!(workspace.project.get(id).unwrap().title, "Original title");
                    // Separate this double click from the next.
                    for _ in 0..20 {
                        frame(&mut workspace, vec![]);
                    }
                }
            }
            assert_eq!(workspace.project.get(id).unwrap().title, "New title");
        }
    }

    #[test]
    fn binder_icon_double_click_persists_the_selected_icon() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        use scribbler::project::DocumentIcon;

        let mut workspace = Workspace::blank();
        let folder = Item::new("Reference", Kind::Folder);
        let id = folder.id;
        workspace.project.items[0].children.push(folder);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let mut action = None;
                    item_button(
                        ui, workspace.project.get(id).unwrap(), None, &mut None, &mut action,
                        false, Default::default(), true, false, false,
                    );
                    if let Some(action) = action {
                        workspace.apply_tree_action(action);
                    }
                },
            )
            .platform_output
            .accesskit_update
            .unwrap()
        };

        let tree = frame(&mut workspace, vec![]);
        let icon = tree.nodes.iter().find(|(_, node)| node.label() == Some("Item Icon"))
            .unwrap().1.bounds().unwrap();
        let pos = egui::pos2(((icon.x0 + icon.x1) / 2.0) as f32, ((icon.y0 + icon.y1) / 2.0) as f32);
        let pointer = |pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
        };
        for click in 0..2 {
            frame(&mut workspace, vec![egui::Event::PointerMoved(pos), pointer(true)]);
            let tree = frame(&mut workspace, vec![pointer(false)]);
            let users = tree.nodes.iter().find(|(_, node)| node.label() == Some("People"));
            if click == 0 {
                assert!(users.is_none());
            } else {
                let (target_node, _) = users.expect("double-click opens the icon picker");
                frame(&mut workspace, vec![egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Click, target_tree: TreeId::ROOT, target_node: *target_node, data: None,
                })]);
            }
        }
        assert!(workspace.dirty());
        let encoded = serde_json::to_vec(&workspace.project).unwrap();
        let decoded: Project = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.get(id).unwrap().icon, Some(DocumentIcon::Users));
    }

    #[test]
    fn document_category_and_tags_are_in_the_bottom_bar() {
        for show_statistics in [true, false] {
            let mut workspace = Workspace::blank();
            let item = Item::new("Cool thing", Kind::Text);
            let id = item.id;
            workspace.project.items[0].children.push(item);
            workspace.open_in_pane(Some(id), false);
            workspace.preferences.page_view.footer = show_statistics;

            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| workspace.editor_content(ui, false),
            );
            let tree = output.platform_output.accesskit_update.unwrap();
            for label in ["Category", "Tags"] {
                let controls = tree.nodes.iter().filter(|(_, node)| {
                    node.label() == Some(label) || node.value() == Some(label)
                });
                assert!(
                    controls.clone().any(|(_, node)| node.bounds().is_some_and(|rect| rect.y0 > 550.0)),
                    "{label} should be near the bottom with statistics visible={show_statistics}. Matching nodes: {:?}",
                    controls.collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn custom_category_can_be_saved_and_selected_on_another_document() {
        use egui::accesskit::{Action, ActionRequest, Role, TreeId};

        let mut workspace = Workspace::blank();
        let first = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(first).unwrap().metadata.story_category = " Coast ".into();
        let second = Item::new("Another document", Kind::Text);
        let second_id = second.id;
        workspace.project.items[0].children.push(second);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let frame = |workspace: &mut Workspace, document, events| {
            ctx.run_ui(
                egui::RawInput { events, ..Default::default() },
                |ui| workspace.document_classification_controls(ui, document),
            )
            .platform_output
            .accesskit_update
            .unwrap()
        };
        let click = |target_node| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node,
                data: None,
            })]
        };
        for (document, choice) in [(first, "Save"), (second_id, "Coast")] {
            let tree = frame(&mut workspace, document, vec![]);
            let picker = tree.nodes.iter().find(|(_, node)| node.role() == Role::ComboBox).unwrap().0;
            let tree = frame(&mut workspace, document, click(picker));
            let option = tree.nodes.iter().find(|(_, node)| node.label() == Some(choice)).unwrap().0;
            frame(&mut workspace, document, click(option));
            assert_eq!(workspace.project.get(document).unwrap().metadata.story_category, "Coast");
        }
        let encoded = serde_json::to_vec(&workspace.project).unwrap();
        let project: Project = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(project.metadata.story_categories.len(), 1);
        assert_eq!(project.metadata.story_categories[0].name, "Coast");
        assert!(workspace.dirty());
    }

    #[test]
    fn combined_editor_shows_one_toolbar_above_the_folder_title() {
        use text_group_navigation::View;
        for (include_group_text, show_titles, width) in [
            (true, true, 640.0),
            (false, true, 360.0),
            (true, false, 640.0),
        ] {
            let mut workspace = Workspace::blank();
            let mut folder = Item::new("Unique folder title", Kind::Folder);
            folder.children.push(Item::new("Scene", Kind::Text));
            folder.children.push(Item::new("Another scene", Kind::Text));
            let id = folder.id;
            workspace.project.items[0].children.push(folder);
            workspace.open_in_pane(Some(id), false);
            workspace.choose_editor_view(false, View::Scrivenings);
            workspace.preferences.scrivenings.include_group_text = include_group_text;
            workspace.preferences.scrivenings.show_titles = show_titles;

            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let right_edge = std::cell::Cell::new(0.0);
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 700.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    right_edge.set(ui.available_rect_before_wrap().right());
                    workspace.editor_content(ui, false)
                },
            );
            let bold = toolbar_icons::control_position(&output, "Bold").unwrap();
            let italic = toolbar_icons::control_position(&output, "Italic").unwrap();
            let color = toolbar_icons::control_position(&output, "Text Color").unwrap();
            let (contents, review) = if width < 400.0 {
                assert!(toolbar_icons::control_position(&output, "Text Links").is_none());
                assert!(toolbar_icons::control_position(&output, "Revisions").is_none());
                ("Contents", "Review")
            } else {
                ("Text Links", "Revisions")
            };
            let revisions = toolbar_icons::control_position(&output, review).unwrap();
            assert!(bold.x < italic.x);
            assert!(bold.y < color.y);
            assert!(revisions.x < right_edge.get());
            let options = toolbar_icons::control_position(&output, "Combined Editor Options").unwrap();
            assert!((right_edge.get() - options.x).abs() < 24.0);
            let tree = output.platform_output.accesskit_update.unwrap();
            let positions = |label| {
                tree.nodes
                    .iter()
                    .filter_map(|(_, node)| {
                        (node.role() != egui::accesskit::Role::TextRun
                            && (node.label() == Some(label) || node.value() == Some(label)))
                        .then(|| node.bounds().map(|bounds| bounds.y0))
                        .flatten()
                    })
                    .collect::<Vec<_>>()
            };
            let title = positions("Unique folder title");
            let toolbar = positions(contents);
            assert_eq!(toolbar.len(), 1);
            assert!(toolbar[0] < title[0]);
            assert!(f64::from(revisions.y) < title[0]);
            assert_eq!(
                title.len(),
                1,
                "include_group_text={include_group_text}, show_titles={show_titles}, matching nodes: {:?}",
                tree.nodes
                    .iter()
                    .filter(|(_, node)| node.label() == Some("Unique folder title")
                        || node.value() == Some("Unique folder title"))
                    .collect::<Vec<_>>()
            );
            assert!(positions("Combined Editor Options")[0] < toolbar[0]);
            for control in ["Container Text", "Section Actions", "Enter Scriptwriting Mode (⌘8)"] {
                assert!(positions(control).is_empty());
            }
        }
    }

    #[test]
    fn combined_editor_group_title_is_single_editable_and_shared_with_binder() {
        use egui::accesskit::Role;
        use text_group_navigation::View;

        for (kind, include_group_text, show_titles, folders_only, has_child) in [
            (Kind::Research, true, true, false, true),
            (Kind::Research, false, true, false, true),
            (Kind::Research, false, false, false, true),
            (Kind::Research, true, false, false, true),
            (Kind::Research, false, true, false, false),
            (Kind::Text, true, true, false, true),
            (Kind::Text, true, true, true, true),
        ] {
            let mut workspace = Workspace::blank();
            let group = if kind == Kind::Research {
                workspace
                    .project
                    .items
                    .iter_mut()
                    .find(|item| item.kind == kind)
                    .unwrap()
            } else {
                let draft = &mut workspace.project.items[0];
                draft.children.push(Item::new("Chapter", kind));
                draft.children.last_mut().unwrap()
            };
            group.text = "Container text".into();
            if has_child {
                group.children.push(Item::new("Scene", Kind::Text));
            }
            let id = group.id;
            let title = group.title.clone();
            workspace.open_in_pane(Some(id), false);
            workspace.choose_editor_view(false, View::Scrivenings);
            workspace.preferences.scrivenings.include_group_text = include_group_text;
            workspace.preferences.scrivenings.show_titles = show_titles;
            workspace.preferences.scrivenings.folders_only = folders_only;
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let frame = |workspace: &mut Workspace, events, secondary| {
                ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| workspace.editor_content(ui, secondary),
                )
                .platform_output
                .accesskit_update
                .unwrap()
            };
            let assert_single_title = |tree: &egui::accesskit::TreeUpdate, title: &str| {
                let roles = tree
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| {
                        (node.role() != Role::TextRun
                            && (node.label() == Some(title) || node.value() == Some(title)))
                        .then_some(node.role())
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    roles,
                    [Role::TextInput],
                    "{kind:?}, {include_group_text}, {show_titles}, {folders_only}, {has_child}"
                );
            };
            let tree = frame(&mut workspace, vec![], false);
            assert_single_title(&tree, &title);
            if !include_group_text && has_child {
                assert_single_title(&tree, "Scene");
            }
            let title_editor = if include_group_text
                && show_titles
                && !(folders_only && kind == Kind::Text)
            {
                scrivenings::title_id(id, false)
            } else {
                Id::new(("scrivenings header", id, false))
            };
            find_view::select_editor(&ctx, title_editor, &title, 0..title.len());
            let revised = "Revised container title";
            let tree = frame(&mut workspace, vec![egui::Event::Text(revised.into())], false);
            assert_single_title(&tree, revised);
            let group = workspace.project.get(id).unwrap();
            assert_eq!(group.title, revised);
            assert_eq!(group.text, "Container text");
            assert!(workspace.dirty());

            let binder = ctx.run_ui(egui::RawInput::default(), |ui| workspace.draw_binder(ui));
            assert!(toolbar_icons::control_position(&binder, revised).is_some());
            workspace.open_in_pane(Some(id), true);
            workspace.choose_editor_view(true, View::Scrivenings);
            let tree = frame(&mut workspace, vec![], true);
            assert_single_title(&tree, revised);
            if !include_group_text && !show_titles && has_child {
                workspace.project.get_mut(id).unwrap().children[0].title = revised.into();
                let tree = frame(&mut workspace, vec![], true);
                let matching = tree.nodes.iter().filter(|(_, node)| {
                    node.role() == Role::TextInput && node.value() == Some(revised)
                });
                assert_eq!(matching.count(), 2);
            }
        }
    }

    #[test]
    fn combined_editor_toolbar_formats_the_focused_section() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        use text_group_navigation::View;

        let mut workspace = Workspace::blank();
        let mut group = Item::new("Chapter", Kind::Text);
        for title in ["First section", "Second section"] {
            let mut section = Item::new(title, Kind::Text);
            section.text = "Section body".into();
            group.children.push(section);
        }
        let group_id = group.id;
        let first = group.children[0].id;
        let second = group.children[1].id;
        workspace.project.items[0].children.push(group);
        workspace.open_in_pane(Some(group_id), false);
        workspace.choose_editor_view(false, View::Scrivenings);

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 700.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| workspace.editor_content(ui, false),
            )
            .platform_output.accesskit_update.unwrap()
        };
        frame(&mut workspace, vec![]);
        find_view::select_editor(
            &ctx,
            scrivenings::body_id(second, false),
            "Section body",
            0..7,
        );
        let tree = frame(&mut workspace, vec![]);
        let (bold, _) = tree.nodes.iter().find(|(_, node)| node.label() == Some("Bold")).unwrap();
        frame(&mut workspace, vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: *bold,
            data: None,
        })]);
        assert!(workspace.project.get(first).unwrap().rich_text.is_none());
        assert!(workspace.project.get(second).unwrap().rich_text.as_ref().unwrap().format_at(0).bold);
    }

    #[test]
    fn binder_options_open_project_search_and_live_results_in_the_active_editor() {
        use collection_editor::SEARCH_RESULTS;
        use scribbler::project_search::SearchOptions;

        let mut workspace = Workspace::blank();
        let document = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(document).unwrap().title = "Needle".into();
        workspace.start_project_search("Needle".into(), SearchOptions::factory());
        workspace.open_in_pane(Some(document), true);
        workspace.planning_view.open = true;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput { events, ..Default::default() },
                |ui| workspace.more_binder_actions(ui, false),
            )
            .platform_output
            .accesskit_update
            .unwrap()
        };
        let click = |workspace: &mut Workspace, tree: egui::accesskit::TreeUpdate, label| {
            let bounds = tree.nodes.iter().find_map(|(_, node)| {
                node.label().is_some_and(|text| text.starts_with(label))
                    .then(|| node.bounds())
                    .flatten()
            }).unwrap_or_else(|| panic!("Missing Binder command {label}"));
            let pos = egui::pos2(
                ((bounds.x0 + bounds.x1) / 2.0) as f32,
                ((bounds.y0 + bounds.y1) / 2.0) as f32,
            );
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(workspace, vec![egui::Event::PointerMoved(pos), pointer(true)]);
            frame(workspace, vec![pointer(false)])
        };
        workspace.binder_search_visible = false;
        for label in ["Project Search", "Open Search Results"] {
            let tree = frame(&mut workspace, vec![]);
            click(&mut workspace, tree, "More Binder actions");
            let tree = frame(&mut workspace, vec![]);
            click(&mut workspace, tree, label);
            assert!(workspace.binder_search_visible, "{label}");
        }

        assert!(!workspace.planning_view.open);
        assert_eq!(workspace.secondary, Some(SEARCH_RESULTS));
        assert_eq!(workspace.collection_members(SEARCH_RESULTS), [document]);
        assert!(workspace.binder_search_visible);

        workspace.search.query = "No matches".into();
        workspace.update_project_search(Default::default());
        let pane = workspace.collections.panes[1].as_ref().unwrap();
        assert!(pane.member_ids(&workspace).is_empty());
    }

    #[test]
    fn binder_folder_creation_can_be_invoked_from_keyboard_focus() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let folder = Item::new("Chapter", Kind::Folder);
        let frame = |events| {
            let mut response = None;
            let mut action = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    response = Some(item_button(
                        ui,
                        &folder,
                        None,
                        &mut None,
                        &mut action,
                        false,
                        Default::default(),
                        true,
                        true,
                        false,
                    ));
                },
            );
            (response.unwrap(), action, output)
        };
        let (row, _, _) = frame(vec![]);
        ctx.memory_mut(|memory| memory.request_focus(row.id));
        let (_, _, output) = frame(vec![]);
        assert!(toolbar_icons::control_position(&output, "Add").is_some());
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let _ = frame(vec![key(Key::Tab)]);
        let (_, action, _) = frame(vec![key(Key::Enter)]);
        assert!(matches!(action, Some(TreeAction::CreateChild(id)) if id == folder.id));
    }

    #[test]
    fn project_toolbar_insert_dismisses_or_inserts_table_on_drag_release() {
        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(id).unwrap().text = "Manuscript".into();
        workspace.open_in_pane(Some(id), false);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut time = 0.0;
        let mut run = |ctx: &egui::Context, workspace: &mut Workspace, events| {
            time += 0.02;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1300.0, 700.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| workspace.edit_text_item(ui, id, false),
            )
        };
        let position = |output: &egui::FullOutput, label| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        let mut frame = |workspace: &mut Workspace, events| run(&ctx, workspace, events);
        let output = frame(&mut workspace, Vec::new());
        let position_of_control = |label| {
            toolbar_icons::control_position(&output, label)
                .unwrap_or_else(|| panic!("Missing toolbar control {label}"))
        };
        let button = position_of_control("Insert");
        let links = position_of_control("Text Links");
        let formatting = position_of_control("Formatting");
        let completion = position_of_control("Complete Text");
        let title = output.platform_output.accesskit_update.as_ref().unwrap().nodes.iter()
            .find_map(|(_, node)| {
                (node.role() == egui::accesskit::Role::TextInput
                    && node.value() == Some(workspace.project.get(id).unwrap().title.as_str()))
                    .then(|| node.bounds())
                    .flatten()
            })
            .unwrap();
        assert!(completion.y > button.y && completion.x >= button.x - 5.0 && completion.x < links.x);
        assert!(f64::from(completion.y) < title.y0);
        assert!(position(&output, "Paragraph").is_some());
        assert!(position(&output, "Para").is_none());
        let bold = position_of_control("Bold");
        assert!(button.x < links.x && (button.y - links.y).abs() < 5.0);
        assert!(bold.x < formatting.x && (formatting.y - bold.y).abs() < 5.0);
        let bullets = position_of_control("Bullets");
        let numbering = position_of_control("Numbering");
        assert!(bullets.x < numbering.x);
        let indent = position_of_control("Indent");
        let outdent = position_of_control("Outdent");
        let soft_break = position_of_control("Insert Soft Break");
        let remove = position_of_control("Remove Markers");
        assert!(indent.x < outdent.x && outdent.x < soft_break.x && soft_break.x < remove.x);
        assert!(indent.y > bullets.y && (indent.y - remove.y).abs() < 5.0);
        assert!((bold.y - button.y).abs() < 5.0);
        let revisions = position_of_control("Revisions");
        for (left, right) in [(bold, formatting), (formatting, button), (links, revisions)] {
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::LineSegment { points, stroke }
                    if points[0].x == points[1].x
                        && (left.x..right.x).contains(&points[0].x)
                        && points[0].y <= button.y
                        && points[1].y > completion.y
                        && stroke.width > 0.0)
            }));
        }
        assert!(position(&output, "Paste").is_none());
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let _ = frame(&mut workspace, vec![egui::Event::PointerMoved(button), pointer(button, true)]);
        let first_open = frame(&mut workspace, vec![pointer(button, false)]);
        assert!(position(&first_open, "Insert Table").is_some());
        let _ = frame(
            &mut workspace,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let dismissed = frame(&mut workspace, Vec::new());
        assert!(position(&dismissed, "Insert Table").is_none());
        assert!(
            workspace.project.get(id).unwrap().rich_text.as_ref()
                .is_none_or(|rich| rich.tables().is_empty())
        );

        let _ = frame(
            &mut workspace,
            vec![
                pointer(button, true),
                egui::Event::PointerMoved(button + egui::vec2(0.0, 30.0)),
            ],
        );
        let open = frame(&mut workspace, Vec::new());
        let target = position(&open, "Insert Table").expect("Insert Table option");
        let _ = frame(
            &mut workspace,
            vec![egui::Event::PointerMoved(target), pointer(target, false)],
        );
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.text, "Manuscript");
        assert_eq!(item.rich_text.as_ref().unwrap().tables().len(), 1);

        let _ = frame(
            &mut workspace,
            vec![
                egui::Event::PointerMoved(button),
                pointer(button, true),
                egui::Event::PointerMoved(target),
                pointer(target, false),
                egui::Event::PointerMoved(button),
            ],
        );
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.text, "Manuscript");
        assert_eq!(item.rich_text.as_ref().unwrap().tables().len(), 2);

        let fresh_context = egui::Context::default();
        fresh_context.global_style_mut(|style| style.animation_time = 0.0);
        let _ = run(&fresh_context, &mut workspace, Vec::new());
        let _ = run(
            &fresh_context,
            &mut workspace,
            vec![
                egui::Event::PointerMoved(button),
                pointer(button, true),
                egui::Event::PointerMoved(target),
                pointer(target, false),
            ],
        );
        let _ = run(&fresh_context, &mut workspace, Vec::new());
        let item = workspace.project.get(id).unwrap();
        assert_eq!(item.text, "Manuscript");
        assert_eq!(item.rich_text.as_ref().unwrap().tables().len(), 3);
    }

    #[test]
    fn narrow_editor_collapses_groups_in_order_and_keeps_numbering_available() {
        let mut workspace = Workspace::blank();
        let id = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(id).unwrap().text = "Manuscript".into();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let frame = |workspace: &mut Workspace, width, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    workspace.edit_text_item(ui, id, false)
                },
            )
        };
        let collapsed = |output: &egui::FullOutput, label| {
            output.platform_output.accesskit_update.as_ref().unwrap().nodes.iter().any(
                |(_, node)| node.role() == egui::accesskit::Role::Button
                    && node.label() == Some(label),
            )
        };
        let groups = ["Text", "Paragraph", "Contents", "Review"];
        let mut previous_count = 0;
        for width in (240..=640).rev().step_by(4) {
            let output = frame(&mut workspace, width as f32, vec![]);
            let count = groups.iter().filter(|&&group| collapsed(&output, group)).count();
            assert!((previous_count..=previous_count + 1).contains(&count));
            previous_count = count;
            for (index, group) in groups.into_iter().enumerate() {
                assert_eq!(
                    collapsed(&output, group),
                    index >= groups.len() - count,
                    "{group} at width {width}"
                );
                if count == groups.len() {
                    let button = toolbar_icons::control_position(&output, group).unwrap();
                    assert!(output.shapes.iter().any(|shape| {
                        matches!(&shape.shape, egui::Shape::Text(text)
                            if text.galley.text() == group
                                && (text.visual_bounding_rect().center().x - button.x).abs() < 2.0
                                && text.visual_bounding_rect().top() > button.y)
                    }), "Missing caption below the {group} icon");
                }
            }
            if count == groups.len() {
                break;
            }
        }
        assert_eq!(previous_count, groups.len());

        let width = 320.0;
        let click = |workspace: &mut Workspace, label| {
            let output = frame(workspace, width, vec![]);
            let pos = toolbar_icons::control_position(&output, label)
                .unwrap_or_else(|| panic!("Missing {label}"));
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let _ = frame(workspace, width, vec![egui::Event::PointerMoved(pos), pointer(true)]);
            frame(workspace, width, vec![pointer(false)])
        };
        click(&mut workspace, "Paragraph");
        click(&mut workspace, "Numbering");
        click(&mut workspace, "Numbered");
        assert_eq!(workspace.project.get(id).unwrap().text, "1. Manuscript");
    }

    #[test]
    fn binder_movement_is_available_from_the_menu_only() {
        let mut workspace = Workspace::blank();
        let siblings = ["A", "B", "C"].map(|title| Item::new(title, Kind::Text));
        let [a, b, c] = siblings.each_ref().map(|item| item.id);
        workspace.project.items[0].children = siblings.into();
        workspace.open_in_pane(Some(a), false);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let frame = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 700.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| workspace.navigator(ui),
            )
        };
        let click = |workspace: &mut Workspace, pos| {
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let _ = frame(workspace, vec![egui::Event::PointerMoved(pos), pointer(true)]);
            frame(workspace, vec![pointer(false)])
        };
        let position = |output: &egui::FullOutput, label| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            }).unwrap_or_else(|| panic!("Missing rendered label {label}"))
        };
        let states = |output: &egui::FullOutput, label| {
            output.platform_output.accesskit_update.as_ref().unwrap().nodes.iter()
                .filter(|(_, node)| node.label() == Some(label))
                .map(|(_, node)| !node.is_disabled())
                .collect::<Vec<_>>()
        };

        let toolbar = frame(&mut workspace, Vec::new());
        for label in ["Move Up", "Move Down", "Outdent", "Indent"] {
            assert!(states(&toolbar, label).is_empty());
        }
        let more = position(&toolbar, "⋯");
        let heading = position(&toolbar, "Binder");
        assert!(more.x > heading.x);
        assert!((more.y - heading.y).abs() < 4.0);
        let _ = click(&mut workspace, more);
        let menu = frame(&mut workspace, Vec::new());
        let vertical = position(&menu, "Move Vertically");
        let _ = click(&mut workspace, vertical);
        let vertical_menu = frame(&mut workspace, Vec::new());
        assert_eq!(states(&vertical_menu, "Move Up"), [false]);
        assert_eq!(states(&vertical_menu, "Move Down"), [true]);
        let bounds = vertical_menu
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Move Down"))
            .and_then(|(_, node)| node.bounds())
            .unwrap();
        let down = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        let _ = click(&mut workspace, down);
        assert_eq!(
            workspace.project.items[0].children.iter().map(|item| item.id).collect::<Vec<_>>(),
            [b, a, c]
        );
        assert_eq!(workspace.binder_snapshot_selection(), [a]);

        let _ = click(&mut workspace, more);
        let menu = frame(&mut workspace, Vec::new());
        let _ = click(&mut workspace, position(&menu, "Move Horizontally"));
        let horizontal_menu = frame(&mut workspace, Vec::new());
        assert_eq!(states(&horizontal_menu, "Outdent"), [true]);
        assert_eq!(states(&horizontal_menu, "Indent"), [true]);
    }

    #[test]
    fn binder_keyboard_move_collapses_moved_parent_and_retains_selection_and_focus() {
        let mut workspace = Workspace::blank();
        let mut siblings = ["A", "B", "C", "D", "E"].map(|title| Item::new(title, Kind::Text));
        let [a, b, c, d, e] = siblings.each_ref().map(|item| item.id);
        let mut child = Item::new("B child", Kind::Folder);
        child.children.push(Item::new("B grandchild", Kind::Text));
        child.expanded = true;
        let child_id = child.id;
        siblings[1].children.push(child);
        siblings[1].expanded = true;
        workspace.project.items[0].children = siblings.into();
        workspace.project.items[0].expanded = true;
        workspace.open_in_pane(Some(a), false);

        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let run = |workspace: &mut Workspace, events, modifiers| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| {
                    workspace.navigator(ui);
                },
            )
        };
        let position = |output: &egui::FullOutput, title: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == title => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        let mut output = run(&mut workspace, Vec::new(), Modifiers::NONE);
        assert!(position(&output, "B child").is_some());
        for (title, modifiers) in [
            ("D", Modifiers::NONE),
            ("B", Modifiers::COMMAND | Modifiers::MAC_CMD),
        ] {
            let pos = position(&output, title).unwrap();
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            let _ = run(
                &mut workspace,
                vec![egui::Event::PointerMoved(pos), pointer(true)],
                modifiers,
            );
            output = run(&mut workspace, vec![pointer(false)], modifiers);
        }
        let focus = ctx.memory(|memory| memory.focused()).unwrap();
        let modifiers = Modifiers::CTRL | Modifiers::COMMAND | Modifiers::MAC_CMD;
        let move_up = |pressed| egui::Event::Key {
            key: Key::ArrowUp,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let _ = run(&mut workspace, vec![move_up(true)], modifiers);
        let output = run(&mut workspace, vec![move_up(false)], modifiers);
        assert!(position(&output, "B child").is_none());
        assert!(ctx.memory(|memory| memory.has_focus(focus)));
        let check = |workspace: &Workspace| {
            let siblings = &workspace.project.items[0].children;
            assert_eq!(
                siblings.iter().map(|item| item.id).collect::<Vec<_>>(),
                [b, a, d, c, e]
            );
            assert_eq!(workspace.selected, Some(b));
            assert_eq!(workspace.binder_selection, [d, b]);
            assert_eq!(workspace.binder_anchor, Some(b));
            assert!(!siblings[0].expanded);
            assert_eq!(siblings[0].children[0].id, child_id);
            assert!(siblings[0].children[0].expanded);
        };
        check(&workspace);
        let _ = run(&mut workspace, vec![move_up(true)], modifiers);
        check(&workspace);
        assert!(ctx.memory(|memory| memory.has_focus(focus)));

        workspace.project.get_mut(e).unwrap().text = "Edited after the move".into();
        for (redo, order) in [(false, [a, b, c, d, e]), (true, [b, a, d, c, e])] {
            let mut modifiers = Modifiers::COMMAND | Modifiers::MAC_CMD;
            modifiers.shift = redo;
            let key = |pressed| egui::Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            assert!(workspace.can_replay_binder_history(redo));
            let _ = run(&mut workspace, vec![key(true)], modifiers);
            let _ = run(&mut workspace, vec![key(false)], modifiers);
            assert_eq!(
                workspace.project.items[0]
                    .children
                    .iter()
                    .map(|item| item.id)
                    .collect::<Vec<_>>(),
                order
            );
            assert_eq!(workspace.project.get(b).unwrap().children[0].id, child_id);
            assert_eq!(
                workspace.project.get(e).unwrap().text,
                "Edited after the move"
            );
            assert_eq!(workspace.binder_selection, [d, b]);
            assert!(ctx.memory(|memory| memory.has_focus(focus)));
        }
    }

    #[test]
    fn cross_project_binder_gap_clears_both_destination_history_stacks_only_on_success() {
        let mut destination = Workspace::blank();
        let mut make_pair = |title: &str| {
            let mut group = Item::new(title, Kind::Folder);
            group.children = vec![
                Item::new("First", Kind::Text),
                Item::new("Second", Kind::Text),
            ];
            let ids = group
                .children
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>();
            destination.project.items[1].children.push(group);
            ids
        };
        let first_group = make_pair("First group");
        let second_group = make_pair("Second group");
        let gap = make_pair("Drop target");
        destination.apply_tree_action(TreeAction::Move(first_group[1], -1));
        destination.apply_tree_action(TreeAction::Move(second_group[1], -1));
        destination.project.get_mut(gap[0]).unwrap().text = "Edited text".into();
        destination.replay_binder_history(false);
        for redo in [false, true] {
            assert!(destination.can_replay_binder_history(redo));
        }

        let mut source = Workspace::blank();
        let incoming = Item::new("Incoming", Kind::Text);
        let incoming_id = incoming.id;
        source.project.items[0].children.push(incoming);
        source.apply_tree_action(TreeAction::Move(incoming_id, -1));
        assert!(source.can_replay_binder_history(false));

        let first_parent = destination.project.items[1].children[0].id;
        let intervening = Item::new("Intervening sibling", Kind::Text);
        let intervening_id = intervening.id;
        assert!(destination.project.insert(intervening, first_parent, None));
        assert!(!destination.can_replay_binder_history(false));
        destination.replay_binder_history(false);
        let siblings = &mut destination.project.get_mut(first_parent).unwrap().children;
        assert_eq!(siblings.remove(2).id, intervening_id);
        assert!(destination.can_replay_binder_history(false));

        assert!(!destination.copy_cross_project_binder_drop(
            &source.project,
            &[incoming_id],
            CrossProjectBinderTarget::Before(Uuid::new_v4())
        ));
        for redo in [false, true] {
            assert!(destination.can_replay_binder_history(redo));
        }
        assert!(destination.copy_cross_project_binder_drop(
            &source.project,
            &[incoming_id],
            CrossProjectBinderTarget::Before(gap[1])
        ));
        let copied = destination.selected.unwrap();
        assert_ne!(copied, incoming_id);
        for redo in [false, true] {
            assert!(destination.binder_history_entry(redo).is_none());
            destination.replay_binder_history(redo);
        }
        assert!(source.can_replay_binder_history(false));
        let order = |group: usize| {
            destination.project.items[1].children[group]
                .children
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(0), [first_group[1], first_group[0]]);
        assert_eq!(order(1), second_group);
        assert_eq!(order(2), [gap[0], copied, gap[1]]);
        assert_eq!(destination.project.get(gap[0]).unwrap().text, "Edited text");
    }

    #[test]
    fn binder_a07_rejects_the_whole_media_forest_in_draft() {
        for linked in [false, true] {
            let mut source = Project::new("Source");
            let mut folder = Item::new("Folder", Kind::Folder);
            let folder_id = folder.id;
            let mut pdf = Item::new("Nested PDF", Kind::Text);
            if linked {
                pdf.external_media_requires_relink = true;
            } else {
                pdf.attachments.push(Attachment {
                    name: "nested.pdf".into(),
                    data_base64: String::new(),
                });
            }
            let pdf_id = pdf.id;
            folder.children.push(pdf);
            let text = Item::new("Eligible text", Kind::Text);
            let text_id = text.id;
            source.items[1].children.extend([folder, text]);
            let original_source = source.clone();

            let mut destination = Workspace::blank();
            let mut target = Item::new("Draft target", Kind::Text);
            target.children = vec![
                Item::new("First", Kind::Text),
                Item::new("Second", Kind::Text),
            ];
            let target_id = target.id;
            let gap = target.children[1].id;
            let draft = destination.project.items[0].id;
            assert!(destination.project.insert(target, draft, None));
            destination.apply_tree_action(TreeAction::Move(gap, -1));
            assert!(destination.can_replay_binder_history(false));

            let original_destination = destination.project.clone();
            let previous_selection = destination.selected;
            let ids = [text_id, pdf_id, folder_id];
            for placement in [
                CrossProjectBinderTarget::Into(target_id),
                CrossProjectBinderTarget::Before(gap),
            ] {
                assert!(!destination.copy_cross_project_binder_drop(&source, &ids, placement));
                assert_eq!(destination.draft_media_warning.take(), Some(false));
                assert_eq!(destination.project, original_destination);
                assert_eq!(destination.selected, previous_selection);
                assert!(destination.can_replay_binder_history(false));
            }

            destination.preferences.suppress_draft_media_warning = true;
            assert!(!destination.copy_cross_project_binder_drop(
                &source,
                &ids,
                CrossProjectBinderTarget::Into(target_id),
            ));
            assert!(destination.draft_media_warning.is_none());
            assert_eq!(destination.project, original_destination);
            destination.preferences.reset_warnings();
            assert!(!destination.copy_cross_project_binder_drop(
                &source,
                &ids,
                CrossProjectBinderTarget::Into(target_id),
            ));
            assert_eq!(destination.draft_media_warning.take(), Some(false));

            assert!(destination.copy_cross_project_binder_drop(
                &source,
                &[text_id],
                CrossProjectBinderTarget::Into(target_id),
            ));
            let children = &destination.project.get(target_id).unwrap().children;
            assert_eq!(children.len(), 3);
            assert_eq!(children[2].title, "Eligible text");
            assert_ne!(children[2].id, text_id);

            let research = destination.project.items[1].id;
            let target = Item::new("Research target", Kind::Folder);
            let research_target = target.id;
            assert!(destination.project.insert(target, research, None));
            assert!(destination.copy_cross_project_binder_drop(
                &source,
                &ids,
                CrossProjectBinderTarget::Into(research_target),
            ));
            let children = &destination.project.get(research_target).unwrap().children;
            assert_eq!(children.len(), 2);
            assert_eq!(children[0].children.len(), 1);
            assert_eq!(children[0].children[0].title, "Nested PDF");
            assert_ne!(children[0].children[0].id, pdf_id);
            assert_eq!(children[1].title, "Eligible text");
            assert_eq!(source, original_source);
        }
    }

    #[test]
    fn binder_scrollbar_reaches_divider_with_short_rows() {
        for width in [96.0, 360.0] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let panel_id = Id::new(("project", ctx.viewport_id()));
            ctx.data_mut(|data| data.insert_persisted(panel_id.with("manual width"), width));
            let mut workspace = Workspace::blank();
            let draft = &mut workspace.project.items[0];
            draft.expanded = true;
            draft.children = (0..80).map(|_| Item::new("Note", Kind::Text)).collect();
            let mut scrollbar_right = None;
            let mut divider_x = 0.0;
            for frame in 0..4 {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 600.0),
                        )),
                        time: Some(f64::from(frame) * 0.1),
                        ..Default::default()
                    },
                    |ui| {
                        workspace.draw_binder(ui);
                        divider_x = ui.available_rect_before_wrap().left();
                    },
                );
                if let Some(bounds) = output.platform_output.accesskit_update.and_then(|update| {
                    update.nodes.iter().find_map(|(_, node)| {
                        (node.role() == egui::accesskit::Role::ScrollBar)
                            .then(|| node.bounds())
                            .flatten()
                    })
                }) {
                    scrollbar_right = Some(bounds.x1);
                }
            }
            assert_eq!(scrollbar_right, Some(f64::from(divider_x)));
        }
    }

    #[test]
    fn binder_width_follows_window_limits_and_preserves_manual_resize() {
        let ctx = egui::Context::default();
        let mut workspace = Workspace::blank();
        workspace.project.items[0].title = "Wide Binder title ".repeat(100);
        let mut frame = |width, events| {
            let mut binder_width = 0.0;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let left = ui.available_rect_before_wrap().left();
                    workspace.draw_binder(ui);
                    binder_width = ui.available_rect_before_wrap().left() - left;
                },
            );
            binder_width
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let drag = |frame: &mut dyn FnMut(f32, Vec<egui::Event>) -> f32, from, to| {
            let from = egui::pos2(from, 250.0);
            let to = egui::pos2(to, 250.0);
            frame(
                1000.0,
                vec![egui::Event::PointerMoved(from), button(from, true)],
            );
            frame(1000.0, vec![egui::Event::PointerMoved(to)]);
            frame(1000.0, vec![button(to, false)]);
            frame(1000.0, vec![])
        };

        assert_eq!(frame(1000.0, vec![]), 230.0);
        assert_eq!(frame(800.0, vec![]), 200.0);
        assert_eq!(frame(1000.0, vec![]), 230.0);
        assert_eq!(drag(&mut frame, 230.0, 155.0), 155.0);
        assert_eq!(drag(&mut frame, 155.0, 970.0), 900.0);
        assert_eq!(frame(800.0, vec![]), 720.0);
        assert_eq!(frame(1000.0, vec![]), 900.0);
    }

    #[test]
    fn binder_pointer_drag_dispatches_move_and_option_copy() {
        for (option_enabled, hold_option, expected_copy) in
            [(false, true, false), (true, true, true)]
        {
            let ctx = egui::Context::default();
            let source = Item::new("Source document", Kind::Text);
            let target = Item::new("Target container", Kind::Folder);
            let mut points = [egui::Pos2::ZERO; 2];
            let mut frame = |events, modifiers| {
                let mut action = None;
                let mut chosen = None;
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        modifiers,
                        ..Default::default()
                    },
                    |ui| {
                        for (index, item) in [&source, &target].into_iter().enumerate() {
                            let response = item_button(
                                ui,
                                item,
                                None,
                                &mut chosen,
                                &mut action,
                                false,
                                Default::default(),
                                true,
                                false,
                                false,
                            );
                            points[index] = response.rect.center();
                            binder_drag(
                                ui,
                                &response,
                                item,
                                &[],
                                (option_enabled, true),
                                None,
                                &mut action,
                            );
                        }
                    },
                );
                (points, action)
            };
            let ([from, to], _) = frame(Vec::new(), Modifiers::NONE);
            let modifiers = if hold_option {
                Modifiers::ALT
            } else {
                Modifiers::NONE
            };
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            let (_, pressed) = frame(
                vec![egui::Event::PointerMoved(from), button(from, true)],
                modifiers,
            );
            assert!(pressed.is_none());
            let (_, dragging) = frame(vec![egui::Event::PointerMoved(to)], modifiers);
            assert!(dragging.is_none());
            let (_, dropped) = frame(vec![button(to, false)], modifiers);
            assert!(matches!(
                dropped,
                Some(TreeAction::DropItems(ids, destination, BinderDrop::Into, copy))
                    if ids == [source.id] && destination == target.id && copy == expected_copy
            ));
        }
    }

    #[test]
    fn binder_drop_copy_keeps_original_and_move_preserves_identity() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        let research = workspace.project.items[1].id;
        let original = workspace.project.items[0].children[0].id;
        workspace.apply_tree_action(TreeAction::DropItems(
            vec![original],
            research,
            BinderDrop::After,
            true,
        ));
        let copy = workspace.project.items[2].id;
        assert_ne!(copy, original);
        assert_eq!(workspace.project.items[0].children[0].id, original);

        workspace.apply_tree_action(TreeAction::DropItems(
            vec![copy],
            draft,
            BinderDrop::Into,
            false,
        ));
        assert_eq!(workspace.project.items[0].children[1].id, copy);
        assert!(workspace.project.items.iter().all(|item| item.id != copy));
        assert!(workspace.project.validate().is_ok());
    }

    #[test]
    fn side_by_side_corkboard_and_manuscript_stay_in_their_panes() {
        for width in [600.0, 1120.0] {
            let mut workspace = Workspace::blank();
            let draft = workspace.project.items[0].id;
            let mut card = Item::new("Wide card witness", Kind::Text);
            card.text = "Card body witness.".into();
            workspace.project.items[0].children.push(card);
            let mut manuscript = Item::new("Other manuscript", Kind::Text);
            manuscript.text = "Manuscript witness.".into();
            let manuscript_id = manuscript.id;
            workspace.project.items[0].children.push(manuscript);
            workspace.open_in_pane(Some(draft), false);
            workspace.open_in_pane(Some(manuscript_id), true);
            let mut sizing = workspace.project.group_views.card_sizing(false);
            sizing.width = 550;
            workspace.project.group_views.set_card_sizing(false, sizing);

            let ctx = egui::Context::default();
            let mut seam = 0.0;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 850.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show_inside(ui, |ui| {
                        seam = ui.available_rect_before_wrap().center().x;
                        workspace.side_by_side_editors(ui);
                    });
                },
            );

            let text = |label| {
                output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some((text.visual_bounding_rect(), shape.clip_rect))
                    }
                    _ => None,
                })
            };
            let (card, card_clip) = text("Wide card witness").expect("left card title");
            let (body, body_clip) = text("Manuscript witness.").expect("right editor body");
            let (title, title_clip) = text("Draft").expect("left group heading");
            assert!(card.left() < seam && card_clip.right() <= seam);
            assert!(body.left() > seam && body_clip.left() >= seam);
            assert!(title.right() <= seam && title_clip.right() <= seam);
        }
    }

    #[test]
    fn group_view_structure_actions_keep_parent_open() {
        let mut workspace = Workspace::blank();
        let parent = workspace.project.items[0].id;
        let id = workspace.project.items[0].children[0].id;
        workspace.open_in_pane(Some(parent), false);
        workspace.apply_board_action(TreeAction::Group(id), false);
        let prompt = workspace.group_prompt.take().unwrap();
        assert_eq!(prompt.ids, [id]);
        assert!(prompt.stay_in_view);

        let group = workspace.project.group(&prompt.ids, prompt.title).unwrap();
        workspace.apply_board_action(TreeAction::Ungroup(group), false);
        assert_eq!(workspace.selected, Some(parent));
        assert!(workspace.project.get(group).unwrap().children.is_empty());
        assert_eq!(workspace.project.items[0].children[1].id, id);
    }

    #[test]
    fn binder_range_and_command_selection_drive_batch_duplicate() {
        let mut workspace = Workspace::blank();
        let mut group = Item::new("Group", Kind::Folder);
        let child = Item::new("Child", Kind::Text);
        let child_id = child.id;
        group.children.push(child);
        let group_id = group.id;
        let tail = Item::new("Tail", Kind::Text);
        let tail_id = tail.id;
        workspace.project.items[0].children.extend([group, tail]);

        assert_eq!(
            workspace.selection_text_sections(&[group_id, tail_id], false),
            [tail_id]
        );
        assert_eq!(
            workspace.selection_text_sections(&[group_id], true),
            [child_id]
        );
        assert_eq!(
            workspace.selection_text_sections(&[group_id, child_id], true),
            [child_id]
        );

        let visible = [group_id, child_id, tail_id];
        workspace.select_binder_row(group_id, Modifiers::NONE, &visible);
        workspace.select_binder_row(tail_id, Modifiers::SHIFT, &visible);
        assert_eq!(workspace.binder_selection, visible);
        workspace.select_binder_row(tail_id, Modifiers::COMMAND, &visible);
        assert_eq!(workspace.binder_selection, [group_id, child_id]);
        workspace.select_binder_row(tail_id, Modifiers::COMMAND, &visible);
        workspace.apply_tree_action(TreeAction::Duplicate(tail_id, true));

        assert_eq!(workspace.binder_selection.len(), 2);
        let copies = &workspace.binder_selection;
        let group = workspace.project.get(copies[0]).unwrap();
        assert_eq!(group.title, "Group-1");
        assert_eq!(group.children.len(), 1);
        assert_ne!(group.children[0].id, child_id);
        assert_eq!(workspace.project.get(copies[1]).unwrap().title, "Tail-1");

        let copies = workspace.binder_selection.clone();
        workspace.open_in_pane(Some(copies[0]), false);
        assert!(workspace.binder_selection.is_empty());
        workspace.step_pane_history(false, false);
        assert_eq!(workspace.binder_selection, copies);
        assert_eq!(workspace.selected, Some(copies[0]));
        workspace.step_pane_history(false, true);
        assert!(workspace.binder_selection.is_empty());
        assert_eq!(workspace.selected, Some(copies[0]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_opposite_pane_history_shortcuts_keep_the_typing_editor_focused() {
        let mut workspace = Workspace::blank();
        let draft = workspace.project.items[0].id;
        let a = workspace.selected.unwrap();
        let [b, c, d] = ["B", "C", "D"].map(|title| {
            let item = Item::new(title, Kind::Text);
            let id = item.id;
            assert!(workspace.project.insert(item, draft, None));
            id
        });
        workspace.open_in_pane(Some(a), false);
        workspace.open_in_pane(Some(b), false);
        workspace.open_in_pane(Some(c), true);
        workspace.open_in_pane(Some(d), true);
        assert!(!workspace.stacked);
        assert!(!workspace.link_selection);
        let left_location = workspace.pane_location(false);
        let left_history = |workspace: &Workspace| {
            let history = &workspace.histories[0];
            let locations = |items: &[pane_view::Location]| {
                items
                    .iter()
                    .map(|item| (item.primary, item.selection.clone()))
                    .collect::<Vec<_>>()
            };
            (locations(&history.back), locations(&history.forward))
        };
        let saved_left_history = left_history(&workspace);

        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let body = Id::new(("body", b, false));
        let run = |workspace: &mut Workspace, frame: &mut eframe::Frame, events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    eframe::App::ui(workspace, ui, frame);
                },
            );
        };
        run(&mut workspace, &mut frame, Vec::new());
        ctx.memory_mut(|memory| memory.request_focus(body));
        run(&mut workspace, &mut frame, Vec::new());
        assert!(ctx.memory(|memory| memory.has_focus(body)));
        assert!(!workspace.active_secondary);

        let bracket = |key, modifiers| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        };
        let modifiers = Modifiers::ALT | Modifiers::COMMAND;
        for (key, expected) in [(Key::OpenBracket, c), (Key::CloseBracket, d)] {
            run(&mut workspace, &mut frame, vec![bracket(key, modifiers)]);
            assert_eq!(workspace.secondary, Some(expected));
            assert_eq!(workspace.selected, Some(b));
            assert_eq!(workspace.pane_location(false), left_location);
            assert_eq!(left_history(&workspace), saved_left_history);
            assert!(ctx.memory(|memory| memory.has_focus(body)));
            assert!(!workspace.active_secondary);
        }

        run(
            &mut workspace,
            &mut frame,
            vec![egui::Event::Text("Left edit".into())],
        );
        assert_eq!(workspace.project.get(b).unwrap().text, "Left edit");
        assert!(workspace.project.get(d).unwrap().text.is_empty());
        let right_body = Id::new(("body", d, true));
        let right_history = |workspace: &Workspace| {
            let history = &workspace.histories[1];
            let ids = |locations: &[pane_view::Location]| {
                locations
                    .iter()
                    .map(|location| location.primary)
                    .collect::<Vec<_>>()
            };
            (ids(&history.back), ids(&history.forward))
        };
        let saved_right_history = right_history(&workspace);
        ctx.memory_mut(|memory| memory.request_focus(right_body));
        run(&mut workspace, &mut frame, Vec::new());
        for (key, expected) in [(Key::OpenBracket, a), (Key::CloseBracket, b)] {
            run(&mut workspace, &mut frame, vec![bracket(key, modifiers)]);
            assert_eq!(workspace.selected, Some(expected));
            assert_eq!(workspace.secondary, Some(d));
            assert_eq!(right_history(&workspace), saved_right_history);
            assert!(ctx.memory(|memory| memory.has_focus(right_body)));
            assert!(workspace.active_secondary);
        }
        run(
            &mut workspace,
            &mut frame,
            vec![egui::Event::Text("Right edit".into())],
        );
        assert_eq!(workspace.project.get(d).unwrap().text, "Right edit");
        assert_eq!(workspace.project.get(b).unwrap().text, "Left edit");

        ctx.memory_mut(|memory| memory.request_focus(body));
        run(&mut workspace, &mut frame, Vec::new());
        for (linked, stacked, key_modifiers) in [
            (true, false, modifiers),
            (false, true, modifiers),
            (false, false, modifiers | Modifiers::SHIFT),
        ] {
            workspace.link_selection = linked;
            workspace.stacked = stacked;
            run(
                &mut workspace,
                &mut frame,
                vec![bracket(Key::OpenBracket, key_modifiers)],
            );
            assert_eq!(workspace.secondary, Some(d));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn split_toggle_preserves_right_body_then_reopens_with_left_typing_focus() {
        let mut workspace = Workspace::blank();
        workspace.preferences.capitalize_sentences = false;
        let draft = workspace.project.items[0].id;
        let b = workspace.selected.unwrap();
        workspace.project.get_mut(b).unwrap().text = "Left body".into();
        let [a, c, d] = ["A", "C", "D"].map(|title| {
            let mut item = Item::new(title, Kind::Text);
            if title == "D" {
                item.text = "right body".into();
            }
            let id = item.id;
            assert!(workspace.project.insert(item, draft, None));
            id
        });
        workspace.set_pane_location(
            Some(pane_view::Location {
                ordinary_selection: false,
                content: None,
                primary: a,
                selection: Vec::new(),
            }),
            false,
        );
        workspace.open_in_pane(Some(b), false);
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let run = |workspace: &mut Workspace, frame: &mut eframe::Frame, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    eframe::App::ui(workspace, ui, frame);
                },
            )
        };
        let button_position = |output: &egui::FullOutput, label: &str, right: bool| {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .nth(usize::from(right))
                .unwrap_or_else(|| panic!("Missing {label} button in pane {right}"))
        };
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let click = |workspace: &mut Workspace, frame: &mut eframe::Frame, label, right| {
            let output = run(workspace, frame, Vec::new());
            let pos = button_position(&output, label, right);
            let _ = run(workspace, frame, vec![egui::Event::PointerMoved(pos)]);
            let _ = run(workspace, frame, vec![pointer(pos, true)]);
            let _ = run(workspace, frame, vec![pointer(pos, false)]);
        };
        let history = |workspace: &mut Workspace, frame: &mut eframe::Frame, forward, other| {
            let modifiers = if other {
                Modifiers::COMMAND | Modifiers::ALT
            } else {
                Modifiers::COMMAND
            };
            let _ = run(workspace, frame, vec![egui::Event::Key {
                key: if forward { Key::CloseBracket } else { Key::OpenBracket },
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]);
        };
        history(&mut workspace, &mut frame, false, false);
        assert_eq!(workspace.selected, Some(a));
        click(&mut workspace, &mut frame, "Split", false);
        assert_eq!(workspace.secondary, Some(a));
        workspace.active_secondary = false;
        history(&mut workspace, &mut frame, true, false);
        assert_eq!(workspace.selected, Some(b));
        workspace.open_in_pane(Some(c), true);
        workspace.open_in_pane(Some(d), true);
        let right_body = Id::new(("body", d, true));
        let left_body = Id::new(("body", d, false));
        let _ = run(&mut workspace, &mut frame, Vec::new());
        ctx.memory_mut(|memory| memory.request_focus(right_body));
        let _ = run(&mut workspace, &mut frame, Vec::new());
        let mut state = egui::text_edit::TextEditState::load(&ctx, right_body).unwrap();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(5),
            )));
        state.store(&ctx, right_body);
        let _ = run(
            &mut workspace,
            &mut frame,
            vec![egui::Event::Text("!".into())],
        );
        assert_eq!(workspace.project.get(d).unwrap().text, "right! body");
        assert!(ctx.memory(|memory| memory.has_focus(right_body)));

        click(&mut workspace, &mut frame, "Split", false);
        assert_eq!(workspace.selected, Some(d));
        assert!(workspace.secondary.is_none());
        assert!(ctx.memory(|memory| memory.has_focus(left_body)));
        assert!(!workspace.active_secondary);

        let _ = run(
            &mut workspace,
            &mut frame,
            vec![egui::Event::Text("#".into())],
        );
        assert_eq!(workspace.project.get(d).unwrap().text, "right!# body");
        click(&mut workspace, &mut frame, "Split", false);
        assert_eq!(workspace.selected, Some(d));
        assert_eq!(workspace.secondary, Some(d));
        assert!(ctx.memory(|memory| memory.has_focus(left_body)));
        assert!(!workspace.active_secondary);
        let _ = run(
            &mut workspace,
            &mut frame,
            vec![egui::Event::Text("?".into())],
        );
        assert_eq!(workspace.project.get(d).unwrap().text, "right!#? body");
        assert_eq!(workspace.project.get(b).unwrap().text, "Left body");
        assert!(workspace.dirty());
        #[cfg(target_os = "macos")]
        for (forward, other, left_item, right_item) in [
            (false, true, d, b),
            (false, false, c, b),
            (false, true, c, a),
            (false, false, a, a),
            (true, true, a, b),
            (true, false, c, b),
            (true, true, c, d),
            (true, false, d, d),
        ] {
            history(&mut workspace, &mut frame, forward, other);
            assert_eq!(workspace.selected, Some(left_item));
            assert_eq!(workspace.secondary, Some(right_item));
            assert!(ctx.memory(|memory| memory.has_focus(Id::new(("body", left_item, false)))));
            assert!(!workspace.active_secondary);
        }
    }

    #[test]
    fn binder_word_export_keeps_the_scope_captured_when_opened() {
        let mut workspace = Workspace::blank();
        let first = workspace.project.items[0].children[0].id;
        let mut group = Item::new("Group", Kind::Folder);
        group.children.push(Item::new("Child", Kind::Text));
        let group_id = group.id;
        workspace.project.items[0].children.push(group);
        let visible = [first, group_id];
        workspace.select_binder_row(first, Modifiers::NONE, &visible);
        workspace.select_binder_row(group_id, Modifiers::SHIFT, &visible);

        workspace.apply_tree_action(TreeAction::ExportWord(group_id));
        workspace.select_binder_row(first, Modifiers::NONE, &visible);

        let prompt = workspace.docx_export_prompt.take().unwrap();
        assert_eq!(prompt.ids, visible);
        assert!(prompt.options.include_subdocuments);
        assert!(!prompt.options.number_files);
        assert!(!prompt.options.include_notes);
        assert!(!prompt.options.include_metadata);
        assert!(!prompt.options.include_snapshots);
        assert!(!prompt.options.remove_comments_and_annotations);
    }

    fn reopen_script_project(project: &Project) -> Project {
        let path = std::env::temp_dir().join(format!("scribbler-script-{}.project", Uuid::new_v4()));
        project.write_new(&path).unwrap();
        let reopened = Project::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        reopened
    }

    #[test]
    fn script_element_transitions_a01_split_toggle_preserves_mode_text_and_formatting() {
        use scribbler::rich_text::{FormatChange, RichText};
        let mut workspace = Workspace::blank();
        let left = workspace.selected.unwrap();
        let mut right = Item::new("Right", Kind::Text);
        right.text = "Plain right".to_owned();
        let right_id = right.id;
        workspace.project.items[0].children.push(right);
        workspace.open_in_pane(Some(right_id), true);
        let item = workspace.project.get_mut(left).unwrap();
        item.text = "Originally mixed case".to_owned();
        let mut rich = RichText::default();
        rich.apply(&item.text, 0..10, FormatChange::Bold(true));
        item.rich_text = Some(rich.clone());

        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |workspace: &mut Workspace, events| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    eframe::App::ui(workspace, ui, &mut frame);
                },
            );
        };
        let toggle = || {
            vec![egui::Event::Key {
                key: Key::Num8,
                physical_key: Some(Key::Num8),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }]
        };
        run(&mut workspace, Vec::new());
        ctx.memory_mut(|memory| memory.request_focus(Id::new(("body", left, false))));
        run(&mut workspace, toggle());
        assert!(workspace.project.get(left).unwrap().script_mode());
        assert!(!workspace.project.get(right_id).unwrap().script_mode());
        run(&mut workspace, toggle());

        let reloaded = reopen_script_project(&workspace.project);
        let item = reloaded.get(left).unwrap();
        assert!(!item.script_mode());
        assert_eq!(item.text, "Originally mixed case");
        assert_eq!(item.rich_text.as_ref(), Some(&rich));
        assert!(!reloaded.get(right_id).unwrap().script_mode());
        assert_eq!(reloaded.get(right_id).unwrap().text, "Plain right");
    }

    #[test]
    fn script_element_transitions_a04_mixed_group_mode_and_reopen() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let format = scribbler::scriptwriting::ScriptFormat::default();
        workspace
            .project
            .get_mut(first)
            .unwrap()
            .set_script_mode(true, &format);
        let mut create = |title, script| {
            let mut item = Item::new(title, Kind::Text);
            if script {
                item.set_script_mode(true, &format);
            }
            let id = item.id;
            workspace.project.items[0].children.push(item);
            id
        };
        let second = create("Second", false);
        let third = create("Third", false);
        let outside_script = create("Outside script", true);
        let outside_prose = create("Outside prose", false);

        let group = [first, second, third];
        let ctx = egui::Context::default();
        let run = |workspace: &mut Workspace, ids: &[Uuid], toggle: bool| {
            if ids == group {
                workspace.binder_selection = ids.to_vec();
                workspace.continuous[0] = true;
            }
            if toggle {
                ctx.memory_mut(|memory| memory.request_focus(scrivenings::body_id(ids[0], false)));
            }
            let events = if toggle {
                vec![egui::Event::Key {
                    key: Key::Num8,
                    physical_key: Some(Key::Num8),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                }]
            } else {
                Vec::new()
            };
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    if ids == group {
                        workspace.selection_editor(ui, false, workspace.selection_ids());
                    } else {
                        workspace.continuous_editor(ui, ids.to_vec(), "test group", false);
                    }
                },
            )
        };
        let assert_mode = |output: egui::FullOutput, script: bool| {
            let mut picker = false;
            let mut toggle = false;
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    picker |= text.galley.text().contains("Picker");
                    toggle |= text.galley.text().starts_with(if script {
                        "Leave Scriptwriting Mode"
                    } else {
                        "Enter Scriptwriting Mode"
                    });
                }
            }
            assert_eq!(picker, script);
            assert!(!toggle);
        };
        for (ids, script) in [
            (&[second, third][..], false),
            (&group[..], true),
            (&[first, second][..], true),
            (&[second, first][..], true),
        ] {
            assert_mode(run(&mut workspace, ids, false), script);
        }

        for expected in [false, true] {
            let _ = run(&mut workspace, &group, false);
            let _ = run(&mut workspace, &group, true);
            assert!(workspace.dirty());
            let mut reopened = Workspace::blank();
            reopened.project = reopen_script_project(&workspace.project);
            for id in group {
                assert_eq!(reopened.project.get(id).unwrap().script_mode(), expected);
            }
            assert!(reopened.project.get(outside_script).unwrap().script_mode());
            assert!(!reopened.project.get(outside_prose).unwrap().script_mode());
            assert_mode(run(&mut reopened, &group, false), expected);
            workspace = reopened;
        }
    }

    #[test]
    fn script_element_transitions_a04_folder_group_membership_and_reopen() {
        let format = scribbler::scriptwriting::ScriptFormat::default();
        for include_group in [true, false] {
            let mut workspace = Workspace::blank();
            let section = |title, kind, body: &str| {
                let mut item = Item::new(title, kind);
                item.text = body.into();
                item
            };
            let mut group = section("Enclosing", Kind::Folder, "Enclosing body");
            let enclosing = group.id;
            let text = section("Direct", Kind::Text, "Direct body");
            let direct = text.id;
            let mut folder = section("Nested folder", Kind::Folder, "Nested folder body");
            let nested_folder = folder.id;
            let mut nested = section("Nested text", Kind::Text, "Nested text body");
            let nested_text = nested.id;
            nested.included = false;
            if include_group {
                nested.set_script_mode(true, &format);
            } else {
                group.set_script_mode(true, &format);
            }
            folder.children.push(nested);
            let mut pdf = Item::new("PDF", Kind::Text);
            let pdf_id = pdf.id;
            pdf.attachments.push(scribbler::project::Attachment {
                name: "fixture.pdf".into(),
                data_base64: "JVBERi0xLjQ=".into(),
            });
            group.children.extend([text, folder, pdf]);
            let mut outside = section("Outside", Kind::Text, "Outside body");
            let outside_id = outside.id;
            outside.set_script_mode(true, &format);
            workspace.project.items[0].children.extend([group, outside]);

            let ctx = egui::Context::default();
            let run = |workspace: &mut Workspace, include, toggle| {
                workspace.selected = Some(enclosing);
                workspace.continuous[0] = true;
                workspace.preferences.scrivenings.include_group_text = include;
                let events = if toggle {
                    ctx.memory_mut(|memory| {
                        memory.request_focus(scrivenings::body_id(direct, false))
                    });
                    vec![egui::Event::Key {
                        key: Key::Num8,
                        physical_key: Some(Key::Num8),
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::COMMAND,
                    }]
                } else {
                    Vec::new()
                };
                ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        workspace.editor(ui, false);
                    },
                )
            };
            let assert_view = |output: egui::FullOutput, include, script| {
                let mut sections = Vec::new();
                let mut picker = false;
                let mut mode_toggle = false;
                for shape in output.shapes {
                    if let egui::Shape::Text(text) = shape.shape {
                        let label = text.galley.text();
                        picker |= label.contains("Picker");
                        mode_toggle |= label.starts_with(if script {
                            "Leave Scriptwriting Mode"
                        } else {
                            "Enter Scriptwriting Mode"
                        });
                        if matches!(
                            label,
                            "Enclosing body"
                                | "Direct body"
                                | "Nested folder body"
                                | "Nested text body"
                                | "PDF"
                        ) {
                            sections.push(label.to_owned());
                        }
                    }
                }
                let mut expected = vec!["Direct body", "Nested folder body", "Nested text body"];
                if include {
                    expected.insert(0, "Enclosing body");
                }
                assert_eq!(sections, expected);
                assert_eq!(picker, script);
                assert!(!mode_toggle);
            };
            assert_view(run(&mut workspace, true, false), true, true);
            if !include_group {
                assert_view(run(&mut workspace, false, false), false, false);
            }
            for expected in [!include_group, include_group] {
                let _ = run(&mut workspace, include_group, true);
                assert!(workspace.dirty());
                let mut reopened = Workspace::blank();
                reopened.project = reopen_script_project(&workspace.project);
                for id in [direct, nested_folder, nested_text] {
                    assert_eq!(reopened.project.get(id).unwrap().script_mode(), expected);
                }
                assert_eq!(
                    reopened.project.get(enclosing).unwrap().script_mode(),
                    expected || !include_group
                );
                assert!(!reopened.project.get(nested_text).unwrap().included);
                assert!(!reopened.project.get(pdf_id).unwrap().script_mode());
                assert!(reopened.project.get(outside_id).unwrap().script_mode());
                assert_view(
                    run(&mut reopened, include_group, false),
                    include_group,
                    expected,
                );
                workspace = reopened;
            }
        }
    }

    #[test]
    fn editing_document_body_updates_only_the_edited_items_modification_date() {
        use scribbler::project::ItemTimestamp;

        for script in [false, true] {
            let mut workspace = Workspace::blank();
            let id = workspace.selected.unwrap();
            let initial_date = Some(ItemTimestamp::UnixSeconds(1));
            let item = workspace.project.get_mut(id).unwrap();
            item.created_at = initial_date.clone();
            item.modified_at = initial_date.clone();
            item.script =
                script.then(|| scribbler::scriptwriting::ScriptDocument::from_body(&item.text));
            let mut neighbor = Item::new("Neighbor", Kind::Text);
            neighbor.modified_at = initial_date.clone();
            let neighbor_id = neighbor.id;
            workspace.project.items[0].children.push(neighbor);
            let ctx = egui::Context::default();

            let _ = ctx.run_ui(Default::default(), |ui| {
                workspace.edit_text_item(ui, id, false)
            });
            assert_eq!(workspace.project.get(id).unwrap().modified_at, initial_date);
            assert!(!workspace.dirty());

            ctx.memory_mut(|memory| memory.request_focus(Id::new(("body", id, false))));
            let input = egui::RawInput {
                events: vec![egui::Event::Text("New words".to_owned())],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| workspace.edit_text_item(ui, id, false));

            let item = workspace.project.get(id).unwrap();
            assert!(item.text.contains("New words"));
            assert_eq!(item.created_at, initial_date);
            assert_ne!(item.modified_at, initial_date);
            assert_eq!(
                workspace.project.get(neighbor_id).unwrap().modified_at,
                initial_date
            );
            assert!(workspace.dirty());
        }
    }

    #[test]
    fn duplicate_shortcut_requires_binder_row_focus() {
        let ctx = egui::Context::default();
        let item = Item::new("Chapter", Kind::Folder);
        let editor = Id::new("shortcut test editor");
        let mut editor_text = String::new();
        let mut action = None;
        let mut chosen = None;
        let mut row = None;
        let mut draw = |ui: &mut egui::Ui| {
            row = Some(
                item_button(
                    ui,
                    &item,
                    Some(item.id),
                    &mut chosen,
                    &mut action,
                    false,
                    Default::default(),
                    true,
                    false,
                    false,
                )
                .id,
            );
            ui.add(egui::TextEdit::singleline(&mut editor_text).id(editor));
        };
        let _ = ctx.run_ui(Default::default(), &mut draw);
        let key = || egui::RawInput {
            modifiers: Modifiers::COMMAND,
            events: vec![egui::Event::Key {
                key: Key::D,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
            ..Default::default()
        };
        ctx.memory_mut(|memory| memory.request_focus(editor));
        let _ = ctx.run_ui(key(), draw);
        assert!(action.is_none());

        ctx.memory_mut(|memory| memory.request_focus(row.unwrap()));
        let _ = ctx.run_ui(key(), |ui| {
            item_button(
                ui,
                &item,
                Some(item.id),
                &mut chosen,
                &mut action,
                false,
                Default::default(),
                true,
                false,
                false,
            );
            ui.add(egui::TextEdit::singleline(&mut editor_text).id(editor));
        });
        assert!(matches!(action, Some(TreeAction::Duplicate(id, true)) if id == item.id));
    }

    #[test]
    fn rtf_compile_exports_selected_rich_text_and_independent_note_controls() {
        use scribbler::{
            compile::SectionLayout,
            rich_text::{AnnotationKind, FormatChange, RichText},
        };

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let item = workspace.project.get_mut(first).unwrap();
        item.title = "Harbor".into();
        item.text = "Café 😀 plain draft.".into();
        let span = |needle: &str| {
            let start = item.text.find(needle).unwrap();
            start..start + needle.len()
        };
        let mut rich = RichText::default();
        assert!(rich.apply(&item.text, span("Café"), FormatChange::Bold(true)));
        assert!(rich.set_link(
            &item.text,
            span("plain"),
            scribbler::organization::ReferenceTarget::External("https://example.test".into())
        ));
        for (needle, kind, detail) in [
            ("Café", AnnotationKind::Footnote, "Footnote body"),
            ("plain", AnnotationKind::Comment, "Margin comment"),
            (" draft", AnnotationKind::InlineAnnotation, ""),
        ] {
            rich.add_annotation(&item.text, span(needle), kind, detail)
                .unwrap();
        }
        item.rich_text = Some(rich);
        let mut second = Item::new("Second", Kind::Text);
        second.text = "Final paragraph.".into();
        let second = workspace.project.add_relative(second, Some(first)).unwrap();
        let mut excluded = Item::new("Excluded", Kind::Text);
        excluded.text = "Excluded content.".into();
        workspace
            .project
            .add_relative(excluded, Some(second))
            .unwrap();

        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::Rtf;
        settings
            .section_layouts
            .insert(first, SectionLayout::TitleAndText);
        settings.include_inline_annotations = true;
        let path = std::env::temp_dir().join(format!("scribbler-rtf-{}.rtf", Uuid::new_v4()));
        let export = |workspace: &Workspace| {
            workspace.compile_to(&[first, second], &path).unwrap();
            std::fs::read_to_string(&path).unwrap()
        };
        let rtf = export(&workspace);
        assert!(rtf.starts_with("{\\rtf1"));
        assert!(rtf.contains("Harbor"));
        assert!(rtf.contains(r"{\*\bkmkstart Second}Final{\*\bkmkend Second} paragraph."));
        assert!(!rtf.contains("Excluded content."));
        assert!(rtf.contains("{\\b Caf"));
        assert!(rtf.contains("HYPERLINK \"https://example.test\""));
        assert!(rtf.contains("\\footnote"));
        assert!(rtf.contains("Footnote body"));
        assert!(rtf.contains("Margin comment"));
        assert!(rtf.contains("\\annotation"));
        assert!(rtf.contains(" draft"));
        workspace.compile_settings.omit_footnotes = true;
        workspace.compile_settings.omit_comments = true;
        workspace.compile_settings.include_inline_annotations = false;
        workspace.compile_settings.remove_hyperlinks = true;
        let rtf = export(&workspace);
        assert!(!rtf.contains("Footnote body"));
        assert!(!rtf.contains("Margin comment"));
        assert!(!rtf.contains(" draft"));
        assert!(!rtf.contains("HYPERLINK"));
        assert!(rtf.contains("plain."));
        #[cfg(target_os = "macos")]
        {
            let output = std::process::Command::new("/usr/bin/textutil")
                .args(["-convert", "txt", "-stdout"])
                .arg(&path)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let decoded = String::from_utf8(output.stdout).unwrap();
            assert!(decoded.contains("Café 😀 plain."));
            assert!(decoded.find("Harbor").unwrap() < decoded.find("Final paragraph.").unwrap());
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rtf_compile_embeds_repositioned_images_and_only_links_to_active_bookmarks() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use scribbler::{
            compile::SectionLayout,
            organization::ReferenceTarget,
            rich_text::{ImageSource, RichText},
        };
        use std::io::Cursor;

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let mut included = Item::new("Target heading", Kind::Text);
        included.text = "Target body.".into();
        let target = workspace
            .project
            .add_relative(included, Some(first))
            .unwrap();
        let excluded = workspace
            .project
            .add_relative(Item::new("Excluded", Kind::Text), Some(target))
            .unwrap();
        let item = workspace.project.get_mut(first).unwrap();
        item.text = "Before given and missing.\nAfter picture.".into();
        let anchor = |word: &str| {
            let start = item.text.find(word).unwrap();
            start..start + word.len()
        };
        let mut rich = RichText::default();
        assert!(rich.set_link(&item.text, anchor("given"), ReferenceTarget::Item(target)));
        assert!(rich.set_link(
            &item.text,
            anchor("missing"),
            ReferenceTarget::Item(excluded)
        ));
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let offset = item.text.find("After").unwrap();
        rich.insert_image(
            &mut item.text,
            offset,
            "Chart".into(),
            ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
        )
        .unwrap();
        item.rich_text = Some(rich);
        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::Rtf;
        settings
            .section_layouts
            .insert(target, SectionLayout::TitleAndText);
        settings.replacements.push(Replacement {
            find: "Before".into(),
            replace: "Élan starts here".into(),
            ..Default::default()
        });
        let path = std::env::temp_dir().join(format!("scribbler-rtf-media-{}.rtf", Uuid::new_v4()));
        let export = |workspace: &Workspace| {
            workspace.compile_to(&[first, target], &path).unwrap();
            fs::read_to_string(&path).unwrap()
        };
        let output = export(&workspace);
        let bookmark = format!("item_{}", target.simple());
        assert!(output.contains(&format!("HYPERLINK \\\\l \"{bookmark}\"")));
        assert!(output.contains(&format!("{{\\*\\bkmkstart {bookmark}}}")));
        assert_eq!(output.matches("HYPERLINK").count(), 1);
        assert!(output.contains("missing."));
        let picture = output.find("\\pngblip\\picw2\\pich3").unwrap();
        assert!(output.find("starts here").unwrap() < picture);
        assert!(picture < output.find("After picture.").unwrap());

        workspace
            .compile_settings
            .word_bookmark_exclusions
            .insert(SectionLayout::TitleAndText);
        let output = export(&workspace);
        assert!(!output.contains("HYPERLINK"));
        assert!(!output.contains(&bookmark));
        assert!(output.contains("given and missing."));
        let item = workspace.project.get_mut(first).unwrap();
        let offset = item.text.len();
        item.rich_text
            .as_mut()
            .unwrap()
            .insert_image(
                &mut item.text,
                offset,
                "Missing figure".into(),
                ImageSource::Linked(path.with_extension("missing.png")),
            )
            .unwrap();
        let failure = workspace.compile_to(&[first, target], &path).unwrap_err();
        assert!(failure.to_string().contains("Missing figure"));
        assert_eq!(fs::read_to_string(&path).unwrap(), output);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn docx_compile_packages_selected_rich_text_images_links_and_editable_notes() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use scribbler::{
            compile::SectionLayout,
            organization::ReferenceTarget,
            rich_text::{AnnotationKind, FormatChange, ImageSource, RichText},
        };

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let mut second = Item::new("Target heading", Kind::Text);
        second.text = "Selected destination.".into();
        let second = workspace.project.add_relative(second, Some(first)).unwrap();
        let mut excluded = Item::new("Not compiled", Kind::Text);
        excluded.text = "Excluded body.".into();
        workspace
            .project
            .add_relative(excluded, Some(second))
            .unwrap();
        let item = workspace.project.get_mut(first).unwrap();
        item.title = "Chapter title".into();
        item.text = "Café 😀 link web.\nContinued\u{2028}Still here.\n\nAfter image.".into();
        let span = |needle: &str| {
            let start = item.text.find(needle).unwrap();
            start..start + needle.len()
        };
        let mut rich = RichText::default();
        assert!(rich.mark_soft_break(&item.text, item.text.find('\n').unwrap()));
        assert!(rich.apply(&item.text, span("Café"), FormatChange::Bold(true)));
        assert!(rich.set_link(&item.text, span("link"), ReferenceTarget::Item(second)));
        assert!(rich.set_link(
            &item.text,
            span("web"),
            ReferenceTarget::External("https://example.test/?a=1&b=2".into())
        ));
        for (word, kind, body) in [
            ("Café", AnnotationKind::Footnote, "Editable footnote"),
            ("link", AnnotationKind::Comment, "Editable comment"),
        ] {
            rich.add_annotation(&item.text, span(word), kind, body)
                .unwrap();
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let offset = item.text.find("After").unwrap();
        rich.insert_image(
            &mut item.text,
            offset,
            "Figure".into(),
            ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
        )
        .unwrap();
        item.rich_text = Some(rich);
        workspace.compile_settings.format = CompileFormat::Docx;
        workspace.compile_settings.replacements.push(Replacement {
            find: "😀".into(),
            replace: "😀🚀".into(),
            ..Default::default()
        });
        for id in [first, second] {
            workspace
                .compile_settings
                .section_layouts
                .insert(id, SectionLayout::TitleAndText);
        }
        let path = std::env::temp_dir().join(format!("scribbler-docx-{}.docx", Uuid::new_v4()));
        let entry = |name: &str| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(name)
                .output()
                .unwrap();
            output.status.success().then_some(output.stdout)
        };
        let xml = |name: &str| String::from_utf8(entry(name).unwrap()).unwrap();
        workspace.compile_to(&[first, second], &path).unwrap();
        assert!(xml("_rels/.rels").contains("word/document.xml"));
        assert!(xml("*Content_Types].xml").contains("wordprocessingml.document.main+xml"));
        let body = xml("word/document.xml");
        let document = roxmltree::Document::parse(&body).unwrap();
        let paragraphs: Vec<_> = document
            .descendants()
            .filter(|node| node.has_tag_name("p"))
            .collect();
        assert_eq!(paragraphs.len(), 7);
        assert_eq!(
            paragraphs[1]
                .descendants()
                .filter(|node| node.has_tag_name("br"))
                .count(),
            2
        );
        assert!(
            !paragraphs[2]
                .descendants()
                .any(|node| node.has_tag_name("r"))
        );
        assert!(
            paragraphs[3]
                .descendants()
                .any(|node| node.has_tag_name("drawing"))
        );
        for name in [
            "b",
            "bookmarkStart",
            "hyperlink",
            "drawing",
            "footnoteReference",
            "commentRangeStart",
            "commentReference",
        ] {
            assert!(
                document.descendants().any(|node| node.has_tag_name(name)),
                "{name}"
            );
        }
        let visible = document
            .descendants()
            .filter(|node| node.has_tag_name("t"))
            .filter_map(|node| node.text())
            .collect::<String>();
        assert!(visible.contains(
            "Chapter titleCafé 😀🚀 link web.ContinuedStill here.After image.Target headingSelected destination."
        ));
        assert!(!visible.contains("Excluded body."));
        let bookmark = format!("item_{}", second.simple());
        assert!(body.contains(&format!("w:anchor=\"{bookmark}\"")));
        let relationships = xml("word/_rels/document.xml.rels");
        assert!(relationships.contains("https://example.test/?a=1&amp;b=2"));
        assert!(xml("word/footnotes.xml").contains("Editable footnote"));
        assert!(xml("word/comments.xml").contains("Editable comment"));
        assert_eq!(entry("word/media/*.png").unwrap(), *png.get_ref());
        assert!(entry("word/footer1.xml").is_none());

        workspace.compile_settings.section_layouts.clear();
        workspace.compile_to(&[first, second], &path).unwrap();
        let body = xml("word/document.xml");
        let relationships = xml("word/_rels/document.xml.rels");
        let parsed = roxmltree::Document::parse(&relationships).unwrap();
        let links = parsed
            .descendants()
            .filter_map(|node| Some((node.attribute("Id")?, node.attribute("Target")?)))
            .collect::<Vec<_>>();
        assert_eq!(links.len(), 5);
        assert_eq!(
            links
                .iter()
                .map(|(id, _)| id)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            5
        );
        let relation_for = |name| {
            links
                .iter()
                .find_map(|(id, target)| (*target == name).then_some(*id))
                .unwrap()
        };
        assert!(body.contains(&format!(
            r#"<w:footerReference w:type="default" r:id="{}"/>"#,
            relation_for("footer1.xml")
        )));
        assert!(body.contains(&format!(
            r#"r:id="{}""#,
            relation_for("https://example.test/?a=1&b=2")
        )));
        assert!(body.contains(&format!(
            r#"r:embed="{}""#,
            relation_for("media/image1.png")
        )));
        assert!(body.contains(r#"w:anchor="Target_heading""#));
        assert!(body.find("Continued").unwrap() < body.find("w:drawing").unwrap());
        assert!(body.find("w:drawing").unwrap() < body.find("After image.").unwrap());
        assert_eq!(entry("word/media/*.png").unwrap(), *png.get_ref());
        assert!(xml("word/footnotes.xml").contains("Editable footnote"));
        assert!(xml("word/comments.xml").contains("Editable comment"));
        let manifest = xml("*Content_Types].xml");
        assert!(manifest.contains(r#"PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml""#));
        let footer = xml("word/footer1.xml");
        assert!(relationships.contains(r#"/relationships/footer" Target="footer1.xml""#));
        assert!(footer.contains("<w:ftr "));
        assert!(footer.contains(r#"<w:jc w:val="center"/>"#));
        assert!(footer.contains(r#"<w:fldSimple w:instr="PAGE">"#));
        assert!(footer.contains(r#"<w:rFonts w:ascii="Helvetica""#));
        assert!(footer.contains(r#"<w:sz w:val="24"/>"#));
        assert!(footer.contains(r#"<w:t xml:space="preserve">1</w:t>"#));
        workspace
            .compile_settings
            .set_preset(CompilePreset::TitledText);
        workspace.compile_to(&[first, second], &path).unwrap();
        assert!(entry("word/footer1.xml").is_none());

        workspace.compile_settings.omit_footnotes = true;
        workspace.compile_settings.remove_hyperlinks = true;
        workspace.compile_to(&[first, second], &path).unwrap();
        let body = xml("word/document.xml");
        assert!(!body.contains("footnoteReference"));
        assert!(entry("word/footnotes.xml").is_none());
        assert!(!body.contains("w:hyperlink"));
        assert!(body.contains("w:commentReference"));
        assert!(entry("word/media/*.png").is_some());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn markdown_compile_exports_literal_source_and_generated_headings() {
        use scribbler::compile::SectionLayout;

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let item = workspace.project.get_mut(first).unwrap();
        item.title = "Harbor".into();
        item.text = "# Hand-written\n\nLiteral **bold** and [link](https://example.com).".into();
        let second = workspace
            .project
            .add_relative(Item::new("Second", Kind::Text), Some(first))
            .unwrap();
        workspace.project.get_mut(second).unwrap().text = "More café text.".into();
        let excluded = workspace
            .project
            .add_relative(Item::new("Excluded", Kind::Text), Some(second))
            .unwrap();
        workspace.project.get_mut(excluded).unwrap().text = "Excluded content.".into();

        workspace.compile_settings.format = CompileFormat::Markdown;
        workspace
            .compile_settings
            .markdown_project_metadata
            .0
            .clear();
        workspace
            .compile_settings
            .section_layouts
            .insert(first, SectionLayout::TitleAndText);
        workspace.compile_settings.markdown.heading_level = Some(3);
        workspace.compile_settings.markdown.closing_hashes = true;
        let dir = std::env::temp_dir().join(format!("scribbler-markdown-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("book.md");
        workspace.compile_to(&[first, second], &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "### Harbor ###\n\n# Hand-written\n\nLiteral **bold** and [link](https://example.com).\n\nMore café text."
        );
        assert_eq!(CompileFormat::Markdown.extension(), "md");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn markdown_compile_applies_layout_heading_levels_and_restores_saved_format() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let item = workspace.project.get_mut(first).unwrap();
        item.title = "Harbor".into();
        item.text = "Opening".into();
        let folder = workspace
            .project
            .add_relative(Item::new("Part", Kind::Folder), Some(first))
            .unwrap();
        let nested = workspace
            .project
            .add_relative(Item::new("Arrival", Kind::Text), Some(folder))
            .unwrap();
        let plain = workspace
            .project
            .add_relative(Item::new("Landfall", Kind::Text), Some(nested))
            .unwrap();
        workspace.project.get_mut(plain).unwrap().synopsis = Some("A synopsis".into());
        let fallback = workspace
            .project
            .add_relative(Item::new("Afterword", Kind::Text), Some(plain))
            .unwrap();
        workspace.project.get_mut(fallback).unwrap().text = "Closing".into();

        // Projects saved before layout headings only carry the format-wide settings.
        let mut settings: CompileSettings = serde_json::from_str(
            r#"{"format":"markdown","markdown":{"heading_level":4,"closing_hashes":true}}"#,
        )
        .unwrap();
        assert!(settings.markdown.layout_headings.is_empty());
        settings.markdown_project_metadata.0.clear();
        settings.section_layouts.extend([
            (first, SectionLayout::TitleAndText),
            (nested, SectionLayout::Title),
            (plain, SectionLayout::TitleAndSynopsis),
            (fallback, SectionLayout::TitleTextAndNotes),
        ]);
        workspace.compile_settings = settings;

        let dir = std::env::temp_dir().join(format!("scribbler-markdown-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("book.md");
        let selected = [first, folder, nested, plain, fallback];
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "#### Harbor ####\n\nOpening\n\n#### Part ####\n\n#### Arrival ####\n\n#### Landfall ####\n\nSynopsis\nA synopsis\n\n#### Afterword ####\n\nClosing"
        );

        let settings = &mut workspace.compile_settings;
        settings.markdown.layout_headings.extend([
            (SectionLayout::Title, MarkdownHeadingLevel::Automatic),
            (SectionLayout::TitleAndText, MarkdownHeadingLevel::Fixed(3)),
            (
                SectionLayout::TitleAndSynopsis,
                MarkdownHeadingLevel::Fixed(0),
            ),
        ]);
        settings.save_new_format("Markdown Headings").unwrap();
        let encoded = serde_json::to_string(settings).unwrap();
        let mut restored: CompileSettings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored.markdown, settings.markdown);
        restored.markdown = Default::default();
        assert!(restored.apply_saved_format("Markdown Headings"));
        assert_eq!(restored.markdown, settings.markdown);
        workspace.compile_settings = restored;
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "### Harbor ###\n\nOpening\n\n# Part #\n\n## Arrival ##\n\nLandfall\n\nSynopsis\nA synopsis\n\n#### Afterword ####\n\nClosing"
        );
        workspace.compile_settings.markdown.closing_hashes = false;
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "### Harbor\n\nOpening\n\n# Part\n\n## Arrival\n\nLandfall\n\nSynopsis\nA synopsis\n\n#### Afterword\n\nClosing"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn markdown_compile_exports_structured_tables_and_restores_saved_conversion() {
        use scribbler::rich_text::{RichText, TableAlignment};

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let item = workspace.project.get_mut(first).unwrap();
        item.text = "* Authored bullet\n    1. Authored child\n".into();
        item.notes = Some("After tables.".into());
        let mut rich = RichText::default();
        let table = rich.insert_table(2, 3).unwrap();
        let table = rich.table_mut(table).unwrap();
        assert!(table.set_column_alignment(1, TableAlignment::Center));
        assert!(table.set_column_alignment(2, TableAlignment::Right));
        for (row, cells) in [
            ["Name", "Status", "Path"],
            ["Café | π", "first\r\nsecond\nthird", "C:\\tmp"],
        ]
        .into_iter()
        .enumerate()
        {
            for (column, cell) in cells.into_iter().enumerate() {
                assert!(table.set_cell(row, column, cell));
            }
        }
        let next = rich.insert_table(2, 1).unwrap();
        let next = rich.table_mut(next).unwrap();
        assert!(next.set_cell(0, 0, "Next"));
        assert!(next.set_cell(1, 0, "<$projecttitle>"));
        let mut stored_rich = serde_json::to_value(rich).unwrap();
        stored_rich["tables"].as_array_mut().unwrap().insert(
            1,
            serde_json::json!({"id": Uuid::new_v4(), "columns": 2, "rows": [["Ragged"]]}),
        );
        item.rich_text = Some(serde_json::from_value(stored_rich).unwrap());

        let second = workspace
            .project
            .add_relative(Item::new("Heading only", Kind::Text), Some(first))
            .unwrap();
        let mut rich = RichText::default();
        let table = rich.insert_table(1, 1).unwrap();
        assert!(rich.table_mut(table).unwrap().set_cell(0, 0, "Omitted"));
        workspace.project.get_mut(second).unwrap().rich_text = Some(rich);

        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::Markdown;
        settings.book_title = "Harbor".into();
        settings.markdown_project_metadata.0.clear();
        settings.notes_after_text = true;
        settings
            .section_layouts
            .insert(first, SectionLayout::TextAndNotes);
        settings
            .section_layouts
            .insert(second, SectionLayout::Title);
        assert!(!settings.markdown.convert_tables_and_lists);

        let dir = std::env::temp_dir().join(format!("scribbler-markdown-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("book.md");
        let selected = [first, second];
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "* Authored bullet\n    1. Authored child\n\n\nNotes\nAfter tables.\n\n# Heading only"
        );

        let settings = &mut workspace.compile_settings;
        settings.markdown.convert_tables_and_lists = true;
        settings.save_new_format("Markdown Tables").unwrap();
        let mut restored: CompileSettings =
            serde_json::from_str(&serde_json::to_string(settings).unwrap()).unwrap();
        assert!(restored.markdown.convert_tables_and_lists);
        restored.markdown = Default::default();
        assert!(restored.apply_saved_format("Markdown Tables"));
        assert!(restored.markdown.convert_tables_and_lists);
        workspace.compile_settings = restored;

        let expected = concat!(
            "* Authored bullet\n    1. Authored child\n\n",
            "| Name | Status | Path |\n| :--- | :---: | ---: |\n",
            "| Café \\| π | first<br>second<br>third | C:\\\\tmp |\n\n",
            "| Next |\n| :--- |\n| Harbor |\n\n",
            "Notes\nAfter tables.\n\n# Heading only"
        );
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            workspace.compile_settings.markdown.syntax = syntax;
            workspace.compile_to(&selected, &path).unwrap();
            assert_eq!(fs::read(&path).unwrap(), expected.as_bytes());
        }

        workspace.compile_settings.markdown.convert_tables_and_lists = false;
        workspace.compile_settings.markdown.convert_rich_text = true;
        workspace
            .compile_settings
            .markdown
            .escape_special_characters = false;
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected.as_bytes());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn markdown_compile_converts_emphasis_and_preserves_configured_raw_markup() {
        use scribbler::{
            organization::ReferenceTarget,
            rich_text::{CharacterFormat, FormatChange, RichText, StyleKind},
        };

        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let raw_style = workspace.project.formatting.save_style(
            "Raw Markdown",
            StyleKind::Character,
            CharacterFormat {
                bold: true,
                ..Default::default()
            },
        );
        let text = concat!(
            "Strong café; slant; both; linked WORD; TOKEN; <$projecttitle>.\n",
            "AB\n one\n\n two \n\n",
            "# [raw](https://raw.test) *markup*\n",
            "[ordinary](https://example.test)"
        );
        let raw_fragment = "# [raw](https://raw.test) *markup*";
        let range = |needle: &str| {
            let start = text.find(needle).unwrap();
            start..start + needle.len()
        };
        let mut rich = RichText::default();
        for (span, formatting) in [
            ("Strong café", FormatChange::Bold(true)),
            ("slant", FormatChange::Italic(true)),
            ("both", FormatChange::Bold(true)),
            ("both", FormatChange::Italic(true)),
            ("linked WORD", FormatChange::Bold(true)),
            ("TOKEN", FormatChange::Bold(true)),
            ("<$projecttitle>", FormatChange::Italic(true)),
            ("A", FormatChange::Bold(true)),
            ("B", FormatChange::Italic(true)),
            (" one\n\n two ", FormatChange::Bold(true)),
        ] {
            assert!(rich.apply(text, range(span), formatting));
        }
        assert!(workspace.project.formatting.apply_style(
            raw_style,
            &mut rich,
            text,
            range(raw_fragment)
        ));
        for (span, url) in [
            ("linked WORD", "https://linked.test"),
            ("raw", "https://unused.test"),
        ] {
            assert!(rich.set_link(text, range(span), ReferenceTarget::External(url.into())));
        }
        let item = workspace.project.get_mut(id).unwrap();
        item.text = text.into();
        item.rich_text = Some(rich);

        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::Markdown;
        settings.book_title = "Harbor".into();
        settings.markdown_project_metadata.0.clear();
        for (find, replace) in [("WORD", "déjà"), ("TOKEN", "changed")] {
            settings.replacements.push(Replacement {
                enabled: true,
                find: find.into(),
                replace: replace.into(),
                ..Default::default()
            });
        }
        assert!(!settings.markdown.convert_rich_text);

        let dir = std::env::temp_dir().join(format!("scribbler-markdown-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("book.md");
        workspace.compile_to(&[id], &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            concat!(
                "Strong café; slant; both; linked déjà; changed; Harbor.\n",
                "AB\n one\n\n two \n\n",
                "# [raw](https://raw.test) *markup*\n",
                "[ordinary](https://example.test)"
            )
        );

        let settings = &mut workspace.compile_settings;
        settings.markdown.convert_rich_text = true;
        settings.markdown.convert_links = true;
        settings.markdown.raw_markup_styles.insert(raw_style);
        settings.save_new_format("Rich Markdown").unwrap();
        let mut restored: CompileSettings =
            serde_json::from_str(&serde_json::to_string(settings).unwrap()).unwrap();
        assert_eq!(restored.markdown, settings.markdown);
        restored.markdown = Default::default();
        assert!(restored.apply_saved_format("Rich Markdown"));
        assert_eq!(restored.markdown, settings.markdown);
        workspace.compile_settings = restored;
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            workspace.compile_settings.markdown.syntax = syntax;
            workspace.compile_to(&[id], &path).unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                concat!(
                    "**Strong café**; *slant*; ***both***; [**linked déjà**](https://linked.test); **changed**; *Harbor*.\n",
                    "<strong>A</strong><em>B</em>\n **one**\n\n **two** \n\n",
                    "# [raw](https://raw.test) *markup*\n",
                    "\\[ordinary\\](https://example.test)"
                )
            );
        }

        workspace
            .compile_settings
            .markdown
            .escape_special_characters = false;
        workspace.compile_settings.markdown.convert_links = false;
        workspace.compile_to(&[id], &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            concat!(
                "**Strong café**; *slant*; ***both***; **linked déjà**; **changed**; *Harbor*.\n",
                "<strong>A</strong><em>B</em>\n **one**\n\n **two** \n\n",
                "# [raw](https://raw.test) *markup*\n",
                "[ordinary](https://example.test)"
            )
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn markdown_compile_converts_text_links_in_both_syntaxes_and_restores_saved_choice() {
        use scribbler::{organization::ReferenceTarget, rich_text::RichText};

        let mut workspace = Workspace::blank();
        let source = workspace.selected.unwrap();
        let draft = workspace.project.items[0].id;
        let mut add_target = |id, title, body| {
            let mut item = Item::new(title, Kind::Text);
            item.id = Uuid::from_u128(id);
            item.text = String::from(body);
            assert!(workspace.project.insert(item, draft, None));
            Uuid::from_u128(id)
        };
        let first = add_target(1, "Same Title", "");
        let second = add_target(2, "Same Title", "");
        let unique = add_target(3, "<$projecttitle>", "");
        let zero = add_target(4, "Plain title", "");
        let excluded = add_target(5, "Excluded title", "");
        let no_title = add_target(6, "Body-only title", "Unheaded");
        let missing = Uuid::from_u128(7);
        let colliding_title = add_target(8, "section-00000000000000000000000000000001", "");
        let research = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        let mut non_draft = Item::new("Research Folder", Kind::Folder);
        let non_draft_id = non_draft.id;
        let outside = Item::new("Outside Draft", Kind::Text);
        let outside_id = outside.id;
        non_draft.children.push(outside);
        assert!(workspace.project.insert(non_draft, research, None));

        let item = workspace.project.get_mut(source).unwrap();
        item.text = "WEB [one], https://example.test, [authored](https://authored.test).\n\nFirst, Second, Harbor, visit <$projecttitle>, Plain, Excluded, Unheaded link, Missing, Outside.".into();
        let mut rich = RichText::default();
        for (label, target) in [
            (
                "WEB [one]",
                ReferenceTarget::External("https://example.test/a(b)".into()),
            ),
            (
                "https://example.test",
                ReferenceTarget::External("https://example.test".into()),
            ),
            ("First", ReferenceTarget::Item(first)),
            ("Second", ReferenceTarget::Item(second)),
            ("Harbor", ReferenceTarget::Item(unique)),
            ("visit <$projecttitle>", ReferenceTarget::Item(unique)),
            ("Plain", ReferenceTarget::Item(zero)),
            ("Excluded", ReferenceTarget::Item(excluded)),
            ("Unheaded link", ReferenceTarget::Item(no_title)),
            ("Missing", ReferenceTarget::Item(missing)),
            ("Outside", ReferenceTarget::Item(outside_id)),
        ] {
            let start = item.text.find(label).unwrap();
            assert!(rich.set_link(&item.text, start..start + label.len(), target));
        }
        item.rich_text = Some(rich);

        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::Markdown;
        settings.book_title = "Harbor".into();
        settings.front = Some(non_draft_id);
        settings.markdown_project_metadata.0.clear();
        settings.markdown.closing_hashes = true;
        for id in [first, second, unique, excluded, colliding_title, outside_id] {
            settings.section_layouts.insert(id, SectionLayout::Title);
        }
        settings
            .section_layouts
            .insert(zero, SectionLayout::TitleAndSynopsis);
        settings.markdown.layout_headings.insert(
            SectionLayout::TitleAndSynopsis,
            MarkdownHeadingLevel::Fixed(0),
        );
        settings.replacements.push(Replacement {
            enabled: true,
            find: "WEB".into(),
            replace: "Café".into(),
            ..Default::default()
        });
        assert!(!settings.markdown.convert_links);

        let dir = std::env::temp_dir().join(format!("scribbler-markdown-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("book.md");
        let selected = [
            source,
            first,
            second,
            unique,
            zero,
            no_title,
            colliding_title,
        ];
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "## Outside Draft ##\n\nCafé [one], https://example.test, [authored](https://authored.test).\n\nFirst, Second, Harbor, visit Harbor, Plain, Excluded, Unheaded link, Missing, Outside.\n\n# Same Title #\n\n# Same Title #\n\n# Harbor #\n\nPlain title\n\nUnheaded\n\n# section-00000000000000000000000000000001 #"
        );

        let settings = &mut workspace.compile_settings;
        settings.markdown.convert_links = true;
        settings.save_new_format("Linked Markdown").unwrap();
        let mut restored: CompileSettings =
            serde_json::from_str(&serde_json::to_string(settings).unwrap()).unwrap();
        restored.markdown.convert_links = false;
        assert!(restored.apply_saved_format("Linked Markdown"));
        assert!(restored.markdown.convert_links);
        workspace.compile_settings = restored;
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            concat!(
                "## Outside Draft ##\n\n",
                "[Café \\[one\\]](https://example.test/a%28b%29), <https://example.test>, [authored](https://authored.test).\n\n",
                "[First][section-00000000000000000000000000000001-ref], [Second][section-00000000000000000000000000000002], ",
                "[Harbor][], [visit Harbor][Harbor], [Plain](#section-00000000000000000000000000000004), Excluded, Unheaded link, Missing, Outside.\n\n",
                "# Same Title [section-00000000000000000000000000000001-ref] #\n\n",
                "# Same Title [section-00000000000000000000000000000002] #\n\n# Harbor #\n\n",
                "<a id=\"section-00000000000000000000000000000004\"></a>Plain title\n\nUnheaded\n\n",
                "# section-00000000000000000000000000000001 #",
            )
        );

        workspace.compile_settings.markdown.syntax = MarkdownSyntax::Pandoc;
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            concat!(
                "## Outside Draft ##\n\n",
                "[Café \\[one\\]](https://example.test/a%28b%29), [https://example.test](https://example.test), [authored](https://authored.test).\n\n",
                "[First](#section-00000000000000000000000000000001-ref), [Second](#section-00000000000000000000000000000002), ",
                "[Harbor](#section-00000000000000000000000000000003), [visit Harbor](#section-00000000000000000000000000000003), ",
                "[Plain](#section-00000000000000000000000000000004), Excluded, Unheaded link, Missing, Outside.\n\n",
                "# Same Title # {#section-00000000000000000000000000000001-ref}\n\n",
                "# Same Title # {#section-00000000000000000000000000000002}\n\n",
                "# Harbor # {#section-00000000000000000000000000000003}\n\n",
                "[Plain title]{#section-00000000000000000000000000000004}\n\nUnheaded\n\n",
                "# section-00000000000000000000000000000001 #",
            )
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn markdown_compile_metadata_formats_and_consumes_only_the_first_selected_document() {
        let mut workspace = Workspace::blank();
        workspace.compile_settings =
            serde_json::from_str(r#"{"format":"markdown","markdown":{}}"#).unwrap();
        assert_eq!(workspace.compile_settings.markdown.metadata_insertion, None);
        let first = workspace.selected.unwrap();
        let item = workspace.project.get_mut(first).unwrap();
        item.title = "Meta–data".into();
        item.text = "Source: \"TOKEN <$projecttitle>\"\n".into();
        let second = workspace
            .project
            .add_relative(Item::new("Manuscript", Kind::Text), Some(first))
            .unwrap();
        workspace.project.get_mut(second).unwrap().text = "Body".into();

        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::Markdown;
        settings.book_title = "Harbor: West".into();
        settings.book_author = "Ada".into();
        settings
            .markdown_project_metadata
            .0
            .push(MarkdownMetadataRow {
                key: "Topic".into(),
                value: "Project".into(),
            });
        settings.markdown.metadata.push(MarkdownMetadataRow {
            key: "Topic".into(),
            value: "Format".into(),
        });
        settings.replacements.push(Replacement {
            enabled: true,
            find: "TOKEN".into(),
            replace: "From".into(),
            ..Default::default()
        });

        let dir = std::env::temp_dir().join(format!("scribbler-markdown-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("book.md");
        workspace.compile_to(&[first, second], &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "Title: Harbor: West\nAuthor: Ada\nTopic: Project\nTopic: Format\nSource: \"From Harbor: West\"\n\nBody"
        );

        let settings = &mut workspace.compile_settings;
        settings.markdown.syntax = MarkdownSyntax::Pandoc;
        settings.save_new_format("Pandoc Export").unwrap();
        let encoded = serde_json::to_string(settings).unwrap();
        let mut restored: CompileSettings = serde_json::from_str(&encoded).unwrap();
        restored.markdown = Default::default();
        assert!(restored.apply_saved_format("Pandoc Export"));
        assert_eq!(restored.markdown, settings.markdown);
        assert_eq!(
            restored.markdown_project_metadata,
            settings.markdown_project_metadata
        );
        workspace.compile_settings = restored;
        workspace.compile_to(&[first, second], &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "---\n\"title\": \"Harbor: West\"\n\"author\": \"Ada\"\n\"topic\": \"Format\"\nSource: \"From Harbor: West\"\n---\n\nBody"
        );

        workspace.compile_to(&[second], &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "---\n\"title\": \"Harbor: West\"\n\"author\": \"Ada\"\n\"topic\": \"Format\"\n---\n\nBody"
        );

        workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap()
            .children
            .swap(0, 1);
        workspace.compile_to(&[first, second], &path).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "---\n\"title\": \"Harbor: West\"\n\"author\": \"Ada\"\n\"topic\": \"Format\"\n---\n\nBody\n\nSource: \"From Harbor: West\"\n"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn markdown_compile_inserts_project_and_document_metadata_at_saved_format_position() {
        let mut workspace = Workspace::blank();
        let document = workspace.selected.unwrap();
        let item = workspace.project.get_mut(document).unwrap();
        item.title = "Metadata".into();
        item.text = "MixedCase: |\n  TOKEN\n\n".into();
        let body = workspace
            .project
            .add_relative(Item::new("Manuscript", Kind::Text), Some(document))
            .unwrap();
        workspace.project.get_mut(body).unwrap().text = "Body".into();

        let metadata_row = |(key, value): (&str, &str)| MarkdownMetadataRow {
            key: key.into(),
            value: value.into(),
        };
        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::Markdown;
        settings.markdown.syntax = MarkdownSyntax::Pandoc;
        settings.markdown_project_metadata.0 = [
            ("Project Name", "Harbor"),
            (" topic ", "Middle"),
            ("Équipe", "Crew"),
        ]
        .into_iter()
        .map(metadata_row)
        .collect();
        settings.markdown.metadata = [
            ("Before", "First"),
            ("TOPIC", "Before insertion"),
            ("Topic", "After insertion"),
            ("After", "Last"),
        ]
        .into_iter()
        .map(metadata_row)
        .collect();
        settings.replacements.push(Replacement {
            enabled: true,
            find: "TOKEN".into(),
            replace: "Authored".into(),
            ..Default::default()
        });

        let dir = std::env::temp_dir().join(format!("scribbler-markdown-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("book.md");
        let selected = [document, body];
        assert_eq!(
            workspace.compile_settings.markdown.metadata_insertion,
            Some(0)
        );
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            "---\n\"project name\": \"Harbor\"\n\"équipe\": \"Crew\"\nMixedCase: |\n  Authored\n\n\"before\": \"First\"\n\"topic\": \"After insertion\"\n\"after\": \"Last\"\n---\n\nBody".as_bytes()
        );

        let settings = &mut workspace.compile_settings;
        settings.markdown.metadata_insertion = Some(2);
        settings.save_new_format("Positioned Metadata").unwrap();
        let encoded = serde_json::to_string(settings).unwrap();
        let mut restored: CompileSettings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored.markdown.metadata_insertion, Some(2));
        restored.markdown = Default::default();
        assert!(restored.apply_saved_format("Positioned Metadata"));
        assert_eq!(restored.markdown.metadata_insertion, Some(2));
        workspace.compile_settings = restored;
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            "---\n\"before\": \"First\"\n\"project name\": \"Harbor\"\n\"équipe\": \"Crew\"\nMixedCase: |\n  Authored\n\n\"topic\": \"After insertion\"\n\"after\": \"Last\"\n---\n\nBody".as_bytes()
        );

        workspace.compile_settings.markdown.metadata_insertion = Some(4);
        workspace.compile_to(&selected, &path).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            "---\n\"before\": \"First\"\n\"after\": \"Last\"\n\"project name\": \"Harbor\"\n\"topic\": \"Middle\"\n\"équipe\": \"Crew\"\nMixedCase: |\n  Authored\n\n---\n\nBody".as_bytes()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kindle_t05_cancelled_destination_picker_preserves_ebook() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        workspace.compile_settings.format = CompileFormat::Kindle;
        workspace.compile_selection = Some(vec![id]);
        let directory =
            std::env::temp_dir().join(format!("scribbler-kindle-cancel-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let ebook = directory.join("existing.mobi");
        fs::write(&ebook, b"earlier ebook").unwrap();
        workspace.finish_compile_export(
            &[id],
            None,
            |_| panic!("cancelled picker requested replacement"),
            |_, _| panic!("cancelled picker opened an ebook"),
        );
        assert_eq!(workspace.compile_selection, Some(vec![id]));
        assert_eq!(fs::read(&ebook).unwrap(), b"earlier ebook");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn markdown_compile_keeps_existing_file_on_cancel_and_empty_selection() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        workspace.project.get_mut(id).unwrap().text = "# New content\n\nCafé".into();
        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::Markdown;
        workspace
            .compile_settings
            .markdown_project_metadata
            .0
            .clear();
        workspace.compile_open_after_export = true;

        let directory = std::env::temp_dir().join(format!("scribbler-export-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let picked = directory.join("manuscript");
        let destination = picked.with_extension("md");
        let previous = b"Earlier export\r\n\xff";
        fs::write(&destination, previous).unwrap();
        let no_confirmation = |_: &std::path::Path| panic!("unexpected overwrite confirmation");

        workspace.finish_compile_export(&[id], None, no_confirmation, |_, _| {
            panic!("opened after save dialog cancellation")
        });
        assert_eq!(workspace.compile_selection.as_deref(), Some(&[id][..]));
        assert_eq!(fs::read(&destination).unwrap(), previous);

        workspace.finish_compile_export(
            &[id],
            Some(picked.clone()),
            |path| {
                assert_eq!(path, destination);
                false
            },
            |_, _| panic!("opened after overwrite confirmation cancellation"),
        );
        assert_eq!(workspace.compile_selection.as_deref(), Some(&[id][..]));
        assert_eq!(fs::read(&destination).unwrap(), previous);
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        assert!(workspace.problem.is_none());

        workspace.compile_selection = Some(Vec::new());
        workspace.export(&[]);
        let unavailable = Uuid::new_v4();
        for selection in [&[][..], &[unavailable][..]] {
            assert!(workspace.selected_compile_items(selection).next().is_none());
            workspace.finish_compile_export(
                selection,
                Some(picked.clone()),
                no_confirmation,
                |_, _| panic!("opened after empty selection"),
            );
        }
        assert_eq!(workspace.compile_selection.as_deref(), Some(&[][..]));
        assert_eq!(fs::read(&destination).unwrap(), previous);
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        assert!(workspace.problem.is_none());

        workspace.compile_selection = Some(vec![id]);
        let mut opened = false;
        workspace.finish_compile_export(
            &[id],
            Some(picked),
            |path| {
                assert_eq!(path, destination);
                true
            },
            |path, _| {
                assert_eq!(path, destination);
                assert_eq!(fs::read(path).unwrap(), "# New content\n\nCafé".as_bytes());
                opened = true;
                Ok(())
            },
        );
        assert!(opened);
        assert!(workspace.compile_selection.is_none());
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);

        workspace.compile_selection = Some(vec![id]);
        workspace.compile_open_after_export = false;
        workspace.project.get_mut(id).unwrap().text = "Approved exact name".into();
        workspace.finish_compile_export(
            &[id],
            Some(destination.clone()),
            no_confirmation,
            |_, _| panic!("opened without opt-in"),
        );
        assert!(workspace.compile_selection.is_none());
        assert_eq!(fs::read(&destination).unwrap(), b"Approved exact name");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn compile_opens_only_completed_exports_when_opted_in() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        workspace.project.get_mut(id).unwrap().text = "Alpha beta.".into();
        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::PlainText;
        let directory = std::env::temp_dir().join(format!("scribbler-export-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("result");
        let output = path.with_extension("txt");

        let no_confirmation = |_: &std::path::Path| panic!("unexpected overwrite confirmation");
        workspace.finish_compile_export(&[id], Some(path.clone()), no_confirmation, |_, _| {
            panic!("opened by default")
        });
        assert_eq!(fs::read(&output).unwrap(), b"Alpha beta.");
        assert!(workspace.compile_selection.is_none());
        fs::remove_file(&output).unwrap();

        workspace.compile_selection = Some(vec![id]);
        workspace.compile_open_after_export = true;
        workspace.finish_compile_export(&[id], None, no_confirmation, |_, _| {
            panic!("opened after cancel")
        });
        assert!(workspace.compile_selection.is_some());
        assert!(workspace.problem.is_none());
        assert!(!output.exists());

        let invalid = directory.join("missing").join("result");
        workspace.finish_compile_export(&[id], Some(invalid), no_confirmation, |_, _| {
            panic!("opened after failure")
        });
        assert!(workspace.compile_selection.is_some());
        assert!(
            workspace
                .problem
                .take()
                .unwrap()
                .contains("Could not export")
        );

        let mut opened = false;
        workspace.finish_compile_export(
            &[id],
            Some(path),
            no_confirmation,
            |saved_path, viewer| {
                assert!(viewer.is_none());
                assert_eq!(saved_path, output);
                assert_eq!(fs::read(saved_path).unwrap(), b"Alpha beta.");
                opened = true;
                Err(std::io::Error::other("No default application"))
            },
        );
        assert!(opened);
        assert!(workspace.compile_selection.is_none());
        assert!(workspace.problem.take().unwrap().contains("Export saved"));
        assert!(output.exists());
        fs::remove_dir_all(directory).unwrap();
        workspace.open_compile();
        assert!(!workspace.compile_open_after_export);
    }

    #[test]
    fn compile_a06_recalls_viewers_by_format_after_preferences_reload() {
        let directory = std::env::temp_dir().join(format!("scribbler-viewers-{}", Uuid::new_v4()));
        let preferences = directory.join("preferences.json");
        let text = PathBuf::from("/Applications/Text Viewer.app");
        let pdf = PathBuf::from("/Applications/PDF Viewer.app");
        let mut first = Workspace::blank();
        first.preferences_path = Some(preferences.clone());
        first
            .preferences
            .compile_viewers
            .insert(CompileFormat::PlainText, text.clone());
        first
            .preferences
            .compile_viewers
            .insert(CompileFormat::Pdf, pdf.clone());
        first.persist_preferences();
        assert!(first.problem.is_none());

        let mut reopened = Workspace::blank();
        assert_ne!(first.project.id, reopened.project.id);
        reopened.preferences_path = Some(preferences);
        reopened.restore_preferences_and_session(false);
        reopened.open_compile();
        assert!(!reopened.compile_open_after_export);
        assert_eq!(
            reopened
                .preferences
                .compile_viewers
                .get(&CompileFormat::Pdf),
            Some(&pdf),
        );

        reopened.compile_open_after_export = true;
        reopened.compile_settings.format = CompileFormat::PlainText;
        let id = reopened.selected.unwrap();
        let destination = directory.join("output");
        reopened.finish_compile_export(
            &[id],
            Some(destination.clone()),
            |_| panic!("unexpected overwrite confirmation"),
            |path, viewer| {
                assert_eq!(path, destination.with_extension("txt"));
                assert!(path.exists());
                assert_eq!(viewer, Some(text.as_path()));
                Ok(())
            },
        );
        assert!(reopened.problem.is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn pinned_inspector_stays_on_item_and_pane_lock_follows_its_pane() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let second = workspace
            .project
            .add_relative(Item::new("Second", Kind::Text), Some(first))
            .unwrap();
        workspace.inspector_pinned = Some(first);
        workspace.open_in_pane(Some(second), false);
        assert_eq!(workspace.inspector_target(), Some(first));
        workspace.inspector_pinned = None;
        assert_eq!(workspace.inspector_target(), Some(second));

        workspace.open_in_pane(Some(first), true);
        workspace.inspector_pane = Some(true);
        workspace.open_in_pane(Some(first), false);
        workspace.open_in_pane(Some(second), true);
        assert_eq!(workspace.inspector_target(), Some(second));
        workspace.close_split();
        assert!(workspace.inspector_pane.is_none());
        assert_eq!(workspace.inspector_target(), Some(first));
    }

    #[test]
    fn opened_project_collapses_all_binder_branches_without_dirtying_the_project() {
        let mut workspace = Workspace::blank();
        let mut project = Project::new("Binder disclosure");
        let first = project.items[0].children[0].id;
        let mut folder = Item::new("Chapter", Kind::Folder);
        let mut scene = Item::new("Scene", Kind::Text);
        scene.children.push(Item::new("Notes", Kind::Text));
        let scene_id = scene.id;
        folder.children.push(scene);
        project.items[0].children.push(folder);
        let folder = project.items[0].children[1].id;

        workspace.load(
            project.clone(),
            PathBuf::from("binder-disclosure.scbr"),
        );

        assert!(workspace.project.items.iter().all(|item| !item.expanded));
        assert!(!workspace.project.get(folder).unwrap().expanded);
        assert!(!workspace.project.get(scene_id).unwrap().expanded);
        assert_eq!(workspace.selected, Some(first));
        assert!(!workspace.dirty());
        assert_eq!(workspace.saved, project);
    }

    #[test]
    fn binder_expansion_changes_hidden_descendants_and_respects_branch_scope() {
        let mut workspace = Workspace::blank();
        let mut group = Item::new("Group", Kind::Folder);
        let mut nested = Item::new("Nested", Kind::Folder);
        nested.children.push(Item::new("Leaf", Kind::Text));
        let nested_id = nested.id;
        group.children.push(nested);
        let group_id = group.id;
        workspace.project.items[0].children.push(group);

        workspace.apply_tree_action(TreeAction::SetExpansion(None, false));
        assert!(!workspace.project.items[0].expanded);
        assert!(!workspace.project.get(nested_id).unwrap().expanded);

        let mut counts = HashMap::new();
        count_subdocuments(&workspace.project.items, &mut counts);
        assert_eq!(counts.get(&workspace.project.items[0].id), Some(&4));
        assert_eq!(counts.get(&group_id), Some(&2));
        assert_eq!(counts.get(&nested_id), Some(&1));

        workspace.apply_tree_action(TreeAction::SetExpansion(Some(group_id), true));
        assert!(!workspace.project.items[0].expanded);
        assert!(workspace.project.get(group_id).unwrap().expanded);
        assert!(workspace.project.get(nested_id).unwrap().expanded);
        workspace.apply_tree_action(TreeAction::CollapseBelow(group_id));
        assert!(workspace.project.get(group_id).unwrap().expanded);
        assert!(!workspace.project.get(nested_id).unwrap().expanded);

        workspace.apply_tree_action(TreeAction::NavigateDisclosure(group_id, false, false));
        assert!(!workspace.project.get(group_id).unwrap().expanded);
        workspace.apply_tree_action(TreeAction::NavigateDisclosure(group_id, false, false));
        assert_eq!(workspace.selected, Some(workspace.project.items[0].id));
        assert!(
            workspace
                .tree_reveal
                .as_ref()
                .is_some_and(|(_, focus)| *focus)
        );

        assert!(workspace.dirty());
    }

    #[test]
    fn select_subgroups_extends_selection_only_through_visible_branches() {
        let mut workspace = Workspace::blank();
        let mut group = Item::new("Group", Kind::Folder);
        let mut nested = Item::new("Nested", Kind::Folder);
        let mut hidden = Item::new("Hidden", Kind::Folder);
        hidden.children.push(Item::new("Leaf", Kind::Text));
        let hidden_id = hidden.id;
        nested.children.push(hidden);
        nested.expanded = false;
        let nested_id = nested.id;
        group
            .children
            .extend([nested, Item::new("Empty", Kind::Folder)]);
        let group_id = group.id;
        workspace.project.items[0].children.push(group);
        workspace.open_in_pane(Some(group_id), false);

        workspace.select_binder_subgroups();
        assert_eq!(workspace.binder_selection, [group_id, nested_id]);
        workspace.apply_tree_action(TreeAction::NavigateDisclosure(nested_id, true, false));
        workspace.select_binder_subgroups();
        assert_eq!(workspace.binder_selection, [group_id, nested_id, hidden_id]);
        workspace.apply_tree_action(TreeAction::CollapseBelow(hidden_id));
        assert!(workspace.project.get(group_id).unwrap().expanded);
        assert!(!workspace.project.get(nested_id).unwrap().expanded);
    }

    #[test]
    fn hoisted_binder_disclosure_is_temporary_and_reveal_returns_to_full_tree() {
        let mut workspace = Workspace::blank();
        let mut branch = Item::new("Branch", Kind::Folder);
        branch.expanded = false;
        let mut nested = Item::new("Nested", Kind::Folder);
        nested.expanded = false;
        nested.children.push(Item::new("Leaf", Kind::Text));
        let nested_id = nested.id;
        branch.children.push(nested);
        let root = branch.id;
        workspace.project.items[0].children.push(branch);
        workspace.saved = workspace.project.clone();
        workspace.binder_hoist = Some((root, HashMap::new()));

        workspace.apply_tree_action(TreeAction::SetExpansion(None, true));
        let (_, overlay) = workspace.binder_hoist.as_ref().unwrap();
        assert_eq!(overlay.get(&nested_id), Some(&true));
        assert!(overlay.get(&root).is_none());
        assert!(!workspace.project.get(nested_id).unwrap().expanded);
        assert!(!workspace.dirty());

        workspace.reveal_in_binder(nested_id);
        assert!(workspace.binder_hoist.is_none());
        assert_eq!(workspace.selected, Some(nested_id));
        assert!(!workspace.project.get(nested_id).unwrap().expanded);
    }

    #[test]
    fn revealing_search_result_draws_it_inside_previously_collapsed_ancestors() {
        fn has_text(shape: &egui::Shape, text: &str) -> bool {
            match shape {
                egui::Shape::Text(shape) => shape.galley.job.text == text,
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has_text(shape, text)),
                _ => false,
            }
        }

        let mut workspace = Workspace::blank();
        let target = Item::new("Alpha result", Kind::Text);
        let id = target.id;
        let mut nested = Item::new("Nested group", Kind::Folder);
        nested.expanded = false;
        nested.children.push(target);
        workspace.project.items[0].expanded = false;
        workspace.project.items[0].children.push(nested);
        let ctx = egui::Context::default();
        let draw = |ctx: &egui::Context, workspace: &mut Workspace| {
            ctx.run_ui(egui::RawInput::default(), |ui| workspace.navigator(ui))
        };
        let collapsed = draw(&ctx, &mut workspace);
        assert!(
            !collapsed
                .shapes
                .iter()
                .any(|shape| has_text(&shape.shape, "Alpha result"))
        );
        workspace.open_project_search_controls(&ctx);
        workspace.search.query = "Alpha".into();
        let search = draw(&ctx, &mut workspace);
        assert!(
            search
                .shapes
                .iter()
                .any(|shape| has_text(&shape.shape, "Alpha result"))
        );
        workspace.search.query = "Nothing here".into();
        let empty = draw(&ctx, &mut workspace);
        assert!(
            empty
                .shapes
                .iter()
                .any(|shape| has_text(&shape.shape, "0 results"))
        );
        workspace.reveal_in_binder(id);
        let revealed = draw(&ctx, &mut workspace);
        assert!(!workspace.search.active());
        assert_eq!(workspace.selected, Some(id));
        assert!(
            revealed
                .shapes
                .iter()
                .any(|shape| has_text(&shape.shape, "Alpha result"))
        );
        let retained = draw(&ctx, &mut workspace);
        assert!(
            retained
                .shapes
                .iter()
                .any(|shape| has_text(&shape.shape, "Alpha result"))
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn printing_a01_uses_active_document_and_separate_saved_orientation() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        workspace.project.get_mut(first).unwrap().text = "Primary pane only".into();
        let mut second = Item::new("Secondary", Kind::Text);
        second.text = "Secondary pane only".into();
        let second = workspace.project.add_relative(second, Some(first)).unwrap();
        workspace.open_in_pane(Some(second), true);
        workspace.active_secondary = true;
        workspace.project.direct_page_layout.landscape = true;
        assert!(!workspace.compile_settings.page_layout.landscape);

        let source = std::env::temp_dir().join(format!(
            "scribbler-print-test-{}.scbr",
            Uuid::new_v4()
        ));
        workspace.project.write(&source).unwrap();
        workspace.project = Project::read(&source).unwrap();
        fs::remove_file(&source).unwrap();

        let Some(direct_print::Target::Text(selected)) = workspace.direct_print_target() else {
            panic!("Expected text print target");
        };
        assert_eq!(selected.id, second);
        assert_eq!(selected.text, "Secondary pane only");
        assert!(workspace.project.direct_page_layout.landscape);
        let pdf = source.with_extension("pdf");
        scribbler::print::write_pdf_with_layout(
            &[&selected.text],
            &workspace.project.direct_page_layout,
            &pdf,
        )
        .unwrap();
        let output = fs::read(&pdf).unwrap();
        fs::remove_file(pdf).unwrap();
        assert!(String::from_utf8_lossy(&output).contains("/MediaBox [0 0 792 612]"));
    }

    #[test]
    fn binder_open_recovery_workspace_refuses_damaged_input_and_saves_separately() {
        let directory = std::env::temp_dir().join(format!(
            "scribbler-binder-workspace-{}",
            uuid::Uuid::new_v4()
        ));
        let package = directory.join("Workspace Witness.scriv");
        let files = package.join("Files");
        fs::create_dir_all(&files).unwrap();
        let manifest = package.join("Workspace Witness.scrivx");
        let project_id = uuid::Uuid::new_v4();
        let broken = format!("<ScrivenerProject Identifier='{project_id}' Version='2.0'><Binder>");
        fs::write(&manifest, &broken).unwrap();
        let mut workspace = Workspace::blank();
        let original = workspace.project.clone();
        let original_path = workspace.path.clone();
        workspace.open_project_at(package.clone());
        assert_eq!(workspace.project, original);
        assert_eq!(workspace.path, original_path);
        assert!(
            workspace
                .problem
                .as_ref()
                .unwrap()
                .contains("Invalid project XML")
        );

        let member = directory.join("Workspace Witness.scrivx");
        let roots = ["DraftFolder", "ResearchFolder", "TrashFolder"]
            .map(|kind| {
                format!(
                    "<BinderItem Type='{kind}' UUID='{}'/>",
                    uuid::Uuid::new_v4()
                )
            })
            .join("");
        fs::write(&member, format!(
            "<ScrivenerProject Identifier='{project_id}' Version='2.0'><Binder>{roots}</Binder></ScrivenerProject>"
        )).unwrap();
        let archive = files.join("binder.backup");
        let status = std::process::Command::new("/usr/bin/zip")
            .args(["-q", "-j"])
            .arg(&archive)
            .arg(&member)
            .status()
            .unwrap();
        assert!(status.success());
        let archive_bytes = fs::read(&archive).unwrap();

        workspace.open_project_at(manifest.clone());
        assert_eq!(workspace.project.id, project_id);
        assert!(workspace.path.is_none());
        assert!(
            workspace
                .problem
                .as_ref()
                .unwrap()
                .starts_with("Recovered the Binder")
        );
        assert!(!workspace.save_project_at(package.join("Forbidden.scbr"), false, false));
        let destination = directory.join("Recovered.scbr");
        assert!(workspace.save_project_at(destination.clone(), false, false));
        assert_eq!(Project::read(&destination).unwrap().id, project_id);
        assert_eq!(fs::read_to_string(manifest).unwrap(), broken);
        assert_eq!(fs::read(archive).unwrap(), archive_bytes);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn mobile_open_workspace_preserves_active_project_on_failure_and_saves_separately() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-mobile-workspace-{}", Uuid::new_v4()));
        let package = directory.join("Device Workspace.scriv");
        let mobile = package.join("Mobile");
        fs::create_dir_all(mobile.join("Data")).unwrap();
        let stub = package.join("Device Workspace.scrivx");
        let stub_data = "<ScrivenerProject MobileStub='Yes'/>";
        fs::write(&stub, stub_data).unwrap();

        let mut workspace = Workspace::blank();
        let active = workspace.project.clone();
        workspace.open_project_at(package.clone());
        assert_eq!(workspace.project, active);
        assert!(
            workspace
                .problem
                .as_ref()
                .unwrap()
                .contains("mobile project Binder is missing")
        );

        let identity = Uuid::new_v4();
        let roots = ["DraftFolder", "ResearchFolder", "TrashFolder"]
            .map(|kind| format!("<BinderItem Type='{kind}' UUID='{}'/>", Uuid::new_v4()))
            .join("");
        let binder_data = format!(
            "<ScrivenerProject Identifier='{identity}' Version='2.0'><Binder>{roots}</Binder></ScrivenerProject>"
        );
        let binder = mobile.join("binder.mob");
        fs::write(&binder, &binder_data).unwrap();
        workspace.open_project_at(package.clone());
        assert_eq!(workspace.project.id, identity);
        assert!(workspace.path.is_none());
        assert!(!workspace.save_project_at(package.join("Forbidden.scbr"), false, false));

        let destination = directory.join("Converted.scbr");
        assert!(workspace.save_project_at(destination.clone(), false, false));
        assert_eq!(Project::read(destination).unwrap().id, identity);
        assert_eq!(fs::read_to_string(stub).unwrap(), stub_data);
        assert_eq!(fs::read_to_string(binder).unwrap(), binder_data);
        assert!(!package.join("Files").exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn restoring_a_saved_layout_recovers_the_pane_arrangement() {
        let mut workspace = Workspace::blank();
        workspace.open_in_pane(workspace.selected, true);
        workspace.stacked = true;
        workspace.inspector = false;
        workspace.secondary_cards = false;
        let arrangement = workspace.current_layout();
        workspace
            .preferences
            .layouts
            .insert("Drafting".into(), arrangement);
        let data = serde_json::to_vec(&workspace.preferences).unwrap();
        let prefs: Preferences = serde_json::from_slice(&data).unwrap();

        workspace.close_split();
        workspace.stacked = false;
        workspace.inspector = true;
        workspace.secondary_cards = true;
        workspace.restore_layout(prefs.layouts["Drafting"]);
        assert_eq!(workspace.current_layout(), arrangement);
        assert_eq!(workspace.selected, workspace.secondary);
        assert!(!workspace.link_selection);
    }

    #[test]
    fn quick_reference_floating_saves_each_project_and_mode_without_open_panels() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-reference-floating-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("Draft.scbr");
        let other = directory.join("Other.scbr");
        let prefs = directory.join("preferences.json");
        let project = Project::new("Draft");
        project.write(&path).unwrap();
        Project::new("Other").write(&other).unwrap();
        let ctx = egui::Context::default();

        let mut workspace = Workspace::blank();
        workspace.preferences_path = Some(prefs.clone());
        workspace.open_project_at(path.clone());
        assert_eq!(workspace.reference_panels.open_items().count(), 0);
        assert!(!workspace.reference_panels.floating(false));
        assert!(workspace.reference_panels.floating(true));
        workspace.toggle_reference_panel_floating(&ctx);

        workspace.focus = Some(FocusView {
            previous_fullscreen: false,
            paper_width: 700.0,
            dim: 0.65,
        });
        workspace.toggle_reference_panel_floating(&ctx);
        workspace.exit_focus(&ctx);
        assert!(workspace.reference_panels.floating(false));
        assert!(!workspace.reference_panels.floating(true));

        let mut reopened = Workspace::blank();
        reopened.preferences_path = Some(prefs);
        reopened.restore_session(Some(other), false);
        assert!(!reopened.reference_panels.floating(false));
        assert!(reopened.reference_panels.floating(true));
        reopened.request(Action::CloseProject, &ctx);
        reopened.open_project_at(path);
        assert_eq!(reopened.project.id, project.id);
        assert_eq!(reopened.reference_panels.open_items().count(), 0);
        assert!(reopened.reference_panels.floating(false));
        assert!(!reopened.reference_panels.floating(true));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn quick_reference_restore_respects_project_identity_and_independent_preferences() {
        let directory =
            std::env::temp_dir().join(format!("scribbler-reference-session-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("Draft.scbr");
        let prefs = directory.join("preferences.json");
        let project = Project::new("Draft");
        project.write(&path).unwrap();
        let ctx = egui::Context::default();

        let fresh_workspace = || {
            let mut workspace = Workspace::blank();
            workspace.startup = true;
            workspace.preferences_path = Some(prefs.clone());
            workspace
        };
        let quit = |workspace: &mut Workspace, reverse_policy| {
            workspace.request(Action::Quit { reverse_policy }, &ctx);
        };

        let mut workspace = fresh_workspace();
        workspace.load(project.clone(), path.clone());
        workspace.preferences.reopen_reference_panels = true;
        let id = workspace.selected.unwrap();
        assert!(workspace.reference_panels.open(&workspace.project, &[id]));
        quit(&mut workspace, false);

        let mut reopened = fresh_workspace();
        reopened.restore_session(None, false);
        assert_eq!(reopened.project.id, project.id);
        assert_eq!(
            reopened.reference_panels.open_items().collect::<Vec<_>>(),
            [id]
        );
        reopened.request(Action::CloseProject, &ctx);
        reopened.open_project_at(path.clone());
        assert_eq!(
            reopened.reference_panels.open_items().collect::<Vec<_>>(),
            [id]
        );

        quit(&mut reopened, true);
        let mut suppressed = fresh_workspace();
        suppressed.restore_session(None, false);
        assert!(suppressed.startup);
        assert_eq!(suppressed.reference_panels.open_items().count(), 0);

        let mut disabled = fresh_workspace();
        disabled.restore_session(None, false);
        assert_eq!(disabled.project.id, project.id);
        assert_eq!(disabled.reference_panels.open_items().count(), 1);
        disabled.preferences.reopen_reference_panels = false;
        quit(&mut disabled, false);
        let mut reopened = fresh_workspace();
        reopened.restore_session(None, false);
        assert_eq!(reopened.project.id, project.id);
        assert_eq!(reopened.reference_panels.open_items().count(), 0);
        assert!(
            reopened.preferences.reference_panels[&reference_project_path(&path)]
                .panels
                .open
                .is_empty()
        );

        // A different project at the same path may have a matching document UUID.
        let mut replaced = project;
        replaced.id = Uuid::new_v4();
        replaced.write(&path).unwrap();
        workspace.preferences.write(&prefs).unwrap();
        let mut different = fresh_workspace();
        different.restore_session(Some(path), false);
        assert_eq!(different.project.id, replaced.id);
        assert_eq!(different.reference_panels.open_items().count(), 0);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn quick_reference_save_checkpoints_layout_before_close() {
        use scribbler::{organization::ReferenceTarget, preferences::ReferencePanelOrientation};

        let directory =
            std::env::temp_dir().join(format!("scribbler-reference-save-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        let source = directory.join("Draft.scbr");
        let destination = directory.join("Copy.scbr");
        let preferences_path = directory.join("preferences.json");
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default)
            .add_bookmark(None, "Draft", ReferenceTarget::Item(id))
            .unwrap();
        workspace.project.write(&source).unwrap();
        workspace.load(workspace.project.clone(), source.clone());
        workspace.preferences_path = Some(preferences_path.clone());
        workspace.preferences.reopen_reference_panels = true;
        let orientation = ReferencePanelOrientation::Stacked;
        workspace
            .reference_panels
            .open_project_bookmarks(&workspace.project, orientation);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            workspace.draw_reference_panels(ui.ctx(), false);
        });

        assert!(workspace.save_project_at(source.clone(), false, false));
        let source_key = reference_project_path(&source);
        let saved = Preferences::read(&preferences_path).unwrap();
        let saved_panel = &saved.reference_panels[&source_key].panels;
        assert_eq!(saved_panel.open, [id]);
        assert!(saved_panel.layouts[&id].bookmarks);
        assert_eq!(saved_panel.layouts[&id].orientation, orientation);

        workspace.preferences.reopen_reference_panels = false;
        fs::write(&destination, "Existing destination").unwrap();
        assert!(!workspace.save_project_at(destination.clone(), true, false));
        assert_eq!(workspace.path.as_ref(), Some(&source));
        assert_eq!(
            workspace.preferences.reference_panels,
            saved.reference_panels
        );
        assert_eq!(
            Preferences::read(&preferences_path)
                .unwrap()
                .reference_panels,
            saved.reference_panels,
        );

        fs::remove_file(&destination).unwrap();
        assert!(workspace.save_project_at(destination.clone(), true, false));
        assert_eq!(workspace.path.as_ref(), Some(&destination));
        let saved_copy = Preferences::read(&preferences_path).unwrap();
        let destination_key = reference_project_path(&destination);
        let source_panels = &saved_copy.reference_panels[&source_key].panels;
        let destination_panels = &saved_copy.reference_panels[&destination_key].panels;
        assert!(destination_panels.open.is_empty());
        assert_eq!(destination_panels.layouts[&id], saved_panel.layouts[&id]);
        assert_eq!(source_panels, destination_panels);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn startup_shift_suppresses_only_automatic_reopening() {
        let root = std::env::temp_dir().join(format!("scribbler-shift-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let previous_path = root.join("Previous.scbr");
        let explicit_path = root.join("Explicit.scbr");
        let prefs_path = root.join("preferences.json");
        let previous = Project::new("Previous");
        let explicit = Project::new("Explicit");
        previous.write(&previous_path).unwrap();
        explicit.write(&explicit_path).unwrap();

        let ctx = egui::Context::default();
        let mut previous_workspace = Workspace::blank();
        previous_workspace.preferences_path = Some(prefs_path.clone());
        previous_workspace.load(previous.clone(), previous_path.clone());
        previous_workspace.request(
            Action::Quit {
                reverse_policy: false,
            },
            &ctx,
        );

        let launch = |path, shift| {
            let mut workspace = Workspace::blank();
            workspace.preferences_path = Some(prefs_path.clone());
            workspace.startup = true;
            assert!(workspace.restore_session(path, shift).is_empty());
            workspace
        };
        let suppressed = launch(None, true);
        assert!(suppressed.startup);
        assert!(suppressed.path.is_none());
        assert!(suppressed.preferences.reopen_last_project);
        assert_eq!(suppressed.preferences.recent_projects, [previous_path]);
        assert_eq!(launch(Some(explicit_path), true).project.id, explicit.id);
        assert_eq!(launch(None, false).project.id, previous.id);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn startup_help_clippings_a03_explicit_project_supersedes_saved_session() {
        let root = std::env::temp_dir().join(format!("scribbler-launch-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let previous_path = root.join("Previous.scbr");
        let explicit_path = root.join("Explicit.scbr");
        let prefs_path = root.join("preferences.json");
        let previous = Project::new("Previous");
        let explicit = Project::new("Explicit");
        previous.write(&previous_path).unwrap();
        explicit.write(&explicit_path).unwrap();

        let ctx = egui::Context::default();
        let mut previous_workspace = Workspace::blank();
        previous_workspace.preferences_path = Some(prefs_path.clone());
        previous_workspace.load(previous.clone(), previous_path.clone());
        previous_workspace.request(
            Action::Quit {
                reverse_policy: false,
            },
            &ctx,
        );

        let mut next = Workspace::blank();
        next.preferences_path = Some(prefs_path.clone());
        next.startup = true;
        next.restore_session(Some(explicit_path.clone()), false);
        assert_eq!(next.project.id, explicit.id);
        assert_eq!(next.path, Some(explicit_path));
        assert_eq!(next.preferences.session.unwrap().project, previous.id);

        let mut missing = Workspace::blank();
        missing.preferences_path = Some(prefs_path);
        missing.startup = true;
        missing.restore_session(Some(root.join("Missing.scbr")), false);
        assert!(missing.startup);
        assert!(missing.path.is_none());
        assert!(
            missing
                .problem
                .as_deref()
                .unwrap()
                .starts_with("Could not open")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn startup_help_clippings_a01_disabled_reopen_preserves_recent_project() {
        let root = std::env::temp_dir().join(format!("scribbler-startup-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("Draft.scbr");
        let preferences = root.join("preferences.json");
        let project = Project::new("Draft");
        project.write(&path).unwrap();
        let mut before_quit = Workspace::blank();
        before_quit.preferences_path = Some(preferences.clone());
        before_quit.preferences.reopen_last_project = false;
        before_quit.load(project.clone(), path.clone());
        let ctx = egui::Context::default();
        before_quit.request(
            Action::Quit {
                reverse_policy: false,
            },
            &ctx,
        );

        let mut restarted = Workspace::blank();
        restarted.startup = true;
        restarted.preferences_path = Some(preferences);
        restarted.restore_session(None, false);
        assert!(restarted.startup);
        assert!(restarted.path.is_none());
        assert_ne!(restarted.project.id, project.id);
        assert_eq!(restarted.preferences.recent_projects, vec![path.clone()]);
        restarted.request(Action::OpenRecent(path.clone()), &ctx);
        assert!(!restarted.startup);
        assert_eq!(restarted.path, Some(path));
        assert_eq!(restarted.project.id, project.id);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clipping_preserves_text_and_rejects_blank_without_mutating_project() {
        let mut workspace = Workspace::blank();
        let original = workspace.project.clone();
        assert!(workspace.add_clipping("  \n").is_err());
        assert_eq!(workspace.project, original);
        assert!(!workspace.dirty());

        let text = "\n  Notes from elsewhere \nSecond line\n";
        workspace.add_clipping(text).unwrap();
        let research = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap();
        let clipping = research.children.last().unwrap();
        assert_eq!(clipping.title, "Notes from elsewhere");
        assert_eq!(clipping.text, text);
        assert!(!clipping.included);
        assert_eq!(workspace.selected, Some(clipping.id));
        assert!(workspace.dirty());
    }

    #[test]
    fn cancelling_upgrade_leaves_project_and_directory_unchanged() {
        let root = std::env::temp_dir().join(format!("scribbler-upgrade-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("Legacy.scbr");
        let original = serde_json::to_vec(&Project::new("Legacy")).unwrap();
        fs::write(&path, &original).unwrap();
        let (project, legacy) = Project::read_with_format(&path).unwrap();
        assert!(legacy);
        let mut workspace = Workspace::blank();
        workspace.upgrade = Some((project.clone(), path.clone()));
        workspace.resolve_upgrade(false);
        assert!(workspace.upgrade.is_none());
        assert!(workspace.path.is_none());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);

        workspace.upgrade = Some((project.clone(), path.clone()));
        workspace.resolve_upgrade(true);
        assert_eq!(workspace.path.as_ref(), Some(&path));
        assert_eq!(
            Project::read_with_format(&path).unwrap(),
            (project.clone(), false)
        );
        let config = BackupConfig {
            destination: root.join("Scribbler Backups"),
            on_open: false,
            on_close: false,
            compression: Compression::None,
            retention: None,
            dated_names: true,
            retention_disabled: false,
        };
        let retained = backup::list_backups(&config, project.id).unwrap();
        assert_eq!(retained.len(), 1);
        assert_eq!(fs::read(&retained[0].path).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn upgrade_preserves_source_until_a_configured_backup_can_be_written() {
        let root = std::env::temp_dir().join(format!("scribbler-upgrade-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let path = root.join("Legacy.scbr");
        let original = serde_json::to_vec(&Project::new("Legacy")).unwrap();
        fs::write(&path, &original).unwrap();
        let (project, legacy) = Project::read_with_format(&path).unwrap();
        assert!(legacy);

        let backup_path = root.join("Configured Backups");
        let mut workspace = Workspace::blank();
        workspace.preferences.backup = Some(BackupConfig {
            destination: backup_path.clone(),
            on_open: false,
            on_close: true,
            compression: Compression::None,
            retention: None,
            dated_names: true,
            retention_disabled: false,
        });
        workspace.upgrade = Some((project.clone(), path.clone()));
        workspace.resolve_upgrade(true);
        assert!(workspace.path.is_none());
        assert!(
            workspace
                .problem
                .take()
                .unwrap()
                .contains("Backup folder unavailable")
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!backup_path.exists());

        fs::create_dir(&backup_path).unwrap();
        workspace.upgrade = Some((project.clone(), path.clone()));
        workspace.resolve_upgrade(true);
        assert_eq!(workspace.path.as_ref(), Some(&path));
        let config = workspace.preferences.backup.as_ref().unwrap();
        let retained = backup::list_backups(config, project.id).unwrap();
        assert_eq!(retained.len(), 1);
        assert_eq!(fs::read(&retained[0].path).unwrap(), original);
        assert_eq!(Project::read_with_format(&path).unwrap(), (project, false));
        fs::remove_dir_all(root).unwrap();
    }

    struct SaveAsFixture {
        folder: PathBuf,
        source: PathBuf,
        document: Uuid,
        workspace: Workspace,
    }

    impl SaveAsFixture {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(format!("scribbler-save-as-{}", Uuid::new_v4()));
            fs::create_dir(&folder).unwrap();
            let source = folder.join("Original.scbr");
            let mut project = Project::new("Original");
            let document = project.items[0].children[0].id;
            project.get_mut(document).unwrap().text = "First version".into();
            project.write_new(&source).unwrap();
            let mut workspace = Workspace::blank();
            workspace.load(project, source.clone());
            Self {
                folder,
                source,
                document,
                workspace,
            }
        }

        fn edit(&mut self, text: &str) {
            self.workspace.project.get_mut(self.document).unwrap().text = text.to_owned();
            self.workspace.edited();
        }

        fn read_text(&self, path: &std::path::Path) -> String {
            Project::read(path)
                .unwrap()
                .get(self.document)
                .unwrap()
                .text
                .clone()
        }
    }

    impl Drop for SaveAsFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn pcr_01_reset_clears_only_the_closed_project_display() {
        use scribbler::preferences::{CopyholderSession, EditorPageView, ProjectCopyholders};

        let mut a = SaveAsFixture::new();
        let mut b = SaveAsFixture::new();
        let path = a.folder.join("preferences.json");
        a.workspace.preferences_path = Some(path.clone());
        for fixture in [&mut a, &mut b] {
            let workspace = &mut fixture.workspace;
            workspace.project.editor_page_view = Some(EditorPageView::default());
            workspace.project.editor_line_numbers.panes[0].enabled = true;
            workspace.project.group_views.outline_columns.modified_date = true;
            let draft = workspace.project.items[0].id;
            assert!(workspace.project.group_views.move_card(
                draft,
                fixture.document,
                scribbler::group_views::CardPosition::new(310, 170),
            ));
            workspace.secondary = Some(fixture.document);
            workspace.stacked = true;
            assert!(workspace.save(false));
        }
        a.workspace.binder_visible = false;
        a.workspace.inspector = false;
        let mut label = scribbler::metadata::Choice::new("Proofread");
        label.color = Some([17, 91, 124]);
        a.workspace.project.group_views.binder_label_colors = true;
        a.workspace.project.metadata.labels.push(label.clone());
        a.workspace.project.get_mut(a.document).unwrap().metadata.label = Some(label.id);
        assert!(a.workspace.save(false));
        assert!(
            Project::read(&a.source)
                .unwrap()
                .group_views
                .binder_label_colors
        );
        b.workspace.stacked = false;
        b.workspace.project.group_views.outline_columns.created_date = true;
        assert!(b.workspace.save(false));
        let session_a = a.workspace.workspace_session().unwrap();
        let session_b = b.workspace.workspace_session().unwrap();
        a.workspace.preferences.sessions = vec![session_a.clone(), session_b.clone()];
        for session in [session_a, session_b.clone()] {
            a.workspace.preferences.copyholders.insert(
                reference_project_path(&session.path),
                ProjectCopyholders {
                    project: session.project,
                    session: CopyholderSession {
                        secondary_editor: session.secondary,
                        stacked: true,
                        ..Default::default()
                    },
                },
            );
        }
        let b_bytes = fs::read(&b.source).unwrap();
        let context = egui::Context::default();
        let _ = context.run_ui(Default::default(), |ui| {
            a.workspace
                .request(Action::CloseProjectAndResetDisplay, ui.ctx());
        });

        assert!(a.workspace.startup);
        let preferences = Preferences::read(&path).unwrap();
        assert_eq!(preferences.sessions, [session_b]);
        assert!(
            !preferences
                .copyholders
                .contains_key(&reference_project_path(&a.source))
        );
        assert!(
            preferences
                .copyholders
                .contains_key(&reference_project_path(&b.source))
        );
        assert_eq!(fs::read(&b.source).unwrap(), b_bytes);
        assert_eq!(b.workspace.secondary, Some(b.document));
        let reset = Project::read(&a.source).unwrap();
        assert!(reset.editor_page_view.is_none());
        assert!(reset.editor_line_numbers.is_default());
        assert_eq!(reset.group_views.outline_columns, Default::default());
        assert!(!reset.group_views.binder_label_colors);
        assert!(reset.metadata.labels.contains(&label));
        assert_eq!(reset.get(a.document).unwrap().metadata.label, Some(label.id));
        assert_eq!(
            reset.group_views.position(reset.items[0].id, a.document, 0),
            scribbler::group_views::CardPosition::new(310, 170),
        );
        a.workspace.load(reset, a.source.clone());
        assert!(a.workspace.secondary.is_none());
        assert!(a.workspace.binder_visible);
        assert!(a.workspace.inspector);
        assert_eq!(a.read_text(&a.source), "First version");
    }

    #[test]
    fn pcr_03_failed_backup_or_preferences_write_leaves_display_for_retry() {
        use scribbler::preferences::EditorPageView;

        let mut fixture = SaveAsFixture::new();
        let workspace = &mut fixture.workspace;
        workspace.project.editor_page_view = Some(EditorPageView::default());
        workspace.secondary = Some(fixture.document);
        assert!(workspace.save(false));
        workspace.preferences.session = workspace.workspace_session();
        let prefs = fixture.folder.join("Preferences");
        fs::create_dir(&prefs).unwrap();
        workspace.preferences_path = Some(prefs.clone());
        let backup_destination = fixture.folder.join("Backups");
        fs::write(&backup_destination, "Occupied").unwrap();
        workspace.preferences.backup = Some(BackupConfig {
            destination: backup_destination.clone(),
            on_open: false,
            on_close: true,
            compression: Compression::None,
            retention: None,
            dated_names: true,
            retention_disabled: false,
        });
        let before = fs::read(&fixture.source).unwrap();
        let context = egui::Context::default();

        workspace.request(Action::CloseProjectAndResetDisplay, &context);
        assert!(workspace.backup_location_error.is_some());
        assert_eq!(workspace.secondary, Some(fixture.document));
        assert_eq!(fs::read(&fixture.source).unwrap(), before);

        fs::remove_file(&backup_destination).unwrap();
        fs::create_dir(backup_destination).unwrap();
        workspace.backup_location_error = None;
        workspace.request(Action::CloseProjectAndResetDisplay, &context);
        assert!(
            workspace
                .problem
                .as_ref()
                .unwrap()
                .contains("Could not reset")
        );
        assert!(workspace.preferences.session.is_some());
        assert_eq!(workspace.secondary, Some(fixture.document));
        assert_eq!(fs::read(&fixture.source).unwrap(), before);

        fs::remove_dir(prefs).unwrap();
        workspace.problem = None;
        workspace.request(Action::CloseProjectAndResetDisplay, &context);
        assert!(workspace.startup);
        assert!(workspace.preferences.session.is_none());
        assert!(
            Project::read(&fixture.source)
                .unwrap()
                .editor_page_view
                .is_none()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pcr_02_03_shortcut_cancel_failed_save_retry_and_reopen() {
        use egui::accesskit::{Action as AccessibilityAction, ActionRequest, TreeId};
        use scribbler::preferences::EditorPageView;

        let mut fixture = SaveAsFixture::new();
        fixture.workspace.project.editor_page_view = Some(EditorPageView::default());
        fixture.workspace.secondary = Some(fixture.document);
        assert!(fixture.workspace.save(false));
        let context = egui::Context::default();
        context.enable_accesskit();
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |workspace: &mut Workspace, events| {
            context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    eframe::App::ui(workspace, ui, &mut frame);
                },
            )
        };
        let button = |output: egui::FullOutput, label: &str| {
            let node = output
                .platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .into_iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap()
                .0;
            egui::Event::AccessKitActionRequest(ActionRequest {
                action: AccessibilityAction::Click,
                target_tree: TreeId::ROOT,
                target_node: node,
                data: None,
            })
        };
        let shortcut = egui::Event::Key {
            key: Key::W,
            physical_key: Some(Key::W),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT,
        };

        assert!(
            fixture
                .workspace
                .close_project(&context, egui::ViewportId::ROOT)
        );
        fixture.workspace.load(
            Project::read(&fixture.source).unwrap(),
            fixture.source.clone(),
        );
        assert_eq!(fixture.workspace.secondary, Some(fixture.document));

        fixture.edit("Pending manuscript");
        let cancel = button(
            run(&mut fixture.workspace, vec![shortcut.clone()]),
            "Cancel",
        );
        run(&mut fixture.workspace, vec![cancel]);
        assert!(fixture.workspace.pending.is_none());
        assert!(fixture.workspace.dirty());
        assert_eq!(fixture.workspace.secondary, Some(fixture.document));
        assert_eq!(fixture.read_text(&fixture.source), "First version");

        let retained = fixture.folder.join("Retained");
        fs::rename(&fixture.source, &retained).unwrap();
        let save = button(run(&mut fixture.workspace, vec![shortcut]), "Save");
        run(&mut fixture.workspace, vec![save.clone()]);
        assert!(matches!(
            fixture.workspace.pending,
            Some(Action::CloseProjectAndResetDisplay)
        ));
        assert!(fixture.workspace.problem.is_some());
        assert!(fixture.workspace.dirty());
        assert_eq!(fixture.workspace.secondary, Some(fixture.document));
        assert_eq!(fixture.read_text(&retained), "First version");

        fs::rename(retained, &fixture.source).unwrap();
        fixture.workspace.problem = None;
        run(&mut fixture.workspace, vec![save]);
        assert!(fixture.workspace.startup);
        let reopened = Project::read(&fixture.source).unwrap();
        fixture.workspace.load(reopened, fixture.source.clone());
        assert!(fixture.workspace.secondary.is_none());
        assert_eq!(fixture.read_text(&fixture.source), "Pending manuscript");
    }

    #[test]
    fn rich_text_a03_nested_list_and_soft_break_survive_save_split_and_merge() {
        use scribbler::rich_text::ListKind;

        fn assert_body(
            item: &Item,
            expected_text: &str,
            expected_markers: &[(usize, &str, usize)],
            expected_breaks: &[usize],
        ) {
            assert_eq!(item.text, expected_text);
            let rich = item.rich_text.as_ref().unwrap();
            let markers: Vec<_> = rich
                .list_prefixes()
                .iter()
                .map(|prefix| {
                    assert_eq!(prefix.kind, ListKind::Bullet);
                    (
                        prefix.range.start,
                        &item.text[prefix.range.clone()],
                        prefix.depth,
                    )
                })
                .collect();
            assert_eq!(markers, expected_markers);
            assert_eq!(rich.soft_breaks(), expected_breaks);
        }

        let mut fixture = SaveAsFixture::new();
        let document = fixture.document;
        let authored_head = "Préface\n• authored bullet\n";
        let authored_tail = "\n7. authored number";
        let authored = format!("{authored_head}Parent\nÉtage 🪶 suite{authored_tail}");
        fixture.edit(&authored);
        let workspace = &mut fixture.workspace;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut frame = eframe::Frame::_new_kittest();
        let run = |workspace: &mut Workspace, frame: &mut eframe::Frame, modifiers, events| {
            ctx.run_ui(
                egui::RawInput {
                    modifiers,
                    events,
                    ..Default::default()
                },
                |ui| eframe::App::ui(workspace, ui, frame),
            )
        };
        let click = |workspace: &mut Workspace, frame: &mut eframe::Frame, label: &str| {
            let output = run(workspace, frame, Modifiers::NONE, Vec::new());
            let pos = toolbar_icons::control_position(&output, label)
                .or_else(|| {
                    output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some(text.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                })
                .unwrap_or_else(|| panic!("Missing {label} button"));
            let _ = run(
                workspace,
                frame,
                Modifiers::NONE,
                vec![egui::Event::PointerMoved(pos)],
            );
            for pressed in [true, false] {
                let _ = run(
                    workspace,
                    frame,
                    Modifiers::NONE,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
        };
        let body = Id::new(("body", document, false));
        let select = |text: &str, start, end| {
            let cursor = |byte| egui::text::CCursor::new(text[..byte].chars().count());
            let mut state = egui::text_edit::TextEditState::load(&ctx, body).unwrap();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    cursor(start),
                    cursor(end),
                )));
            state.store(&ctx, body);
            ctx.memory_mut(|memory| memory.request_focus(body));
        };
        let shortcut = |key, modifiers| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        };

        let output = run(workspace, &mut frame, Modifiers::NONE, Vec::new());
        let writing_tools = toolbar_icons::control_position(&output, "Writing Tools").unwrap();
        let bullets = toolbar_icons::control_position(&output, "Bullets").unwrap();
        assert!(bullets.y > writing_tools.y);
        select(
            &authored,
            authored_head.len(),
            authored.len() - authored_tail.len(),
        );
        click(workspace, &mut frame, "Bullets");
        let parent = "• Parent";
        let nested_marker = "    • ";
        let nested = "Étage 🪶\nsuite";
        let with_bullets = format!("{authored_head}{parent}\n• Étage 🪶 suite{authored_tail}");
        let nested_start = authored_head.len() + parent.len() + 1;
        assert_body(
            workspace.project.get(document).unwrap(),
            &with_bullets,
            &[(authored_head.len(), "• ", 0), (nested_start, "• ", 0)],
            &[],
        );

        select(&with_bullets, nested_start, nested_start);
        click(workspace, &mut frame, "Indent");
        let before_break =
            format!("{authored_head}{parent}\n{nested_marker}Étage 🪶 suite{authored_tail}");
        let soft_break = nested_start + nested_marker.len() + "Étage 🪶".len();
        assert_body(
            workspace.project.get(document).unwrap(),
            &before_break,
            &[
                (authored_head.len(), "• ", 0),
                (nested_start, nested_marker, 1),
            ],
            &[],
        );
        select(&before_break, soft_break, soft_break + 1);
        let _ = run(
            workspace,
            &mut frame,
            Modifiers::SHIFT,
            vec![shortcut(Key::Enter, Modifiers::SHIFT)],
        );
        let text = format!("{authored_head}{parent}\n{nested_marker}{nested}{authored_tail}");
        let markers = [
            (authored_head.len(), "• ", 0),
            (nested_start, nested_marker, 1),
        ];
        assert_body(
            workspace.project.get(document).unwrap(),
            &text,
            &markers,
            &[soft_break],
        );

        assert!(workspace.manual_save(false));
        workspace.load(
            Project::read(&fixture.source).unwrap(),
            fixture.source.clone(),
        );
        assert_body(
            workspace.project.get(document).unwrap(),
            &text,
            &markers,
            &[soft_break],
        );
        let _ = run(workspace, &mut frame, Modifiers::NONE, Vec::new());
        select(&text, "Pr".len(), "Pré".len());
        let _ = run(
            workspace,
            &mut frame,
            Modifiers::NONE,
            vec![egui::Event::Text("界🪶".into())],
        );
        let edited_head = "Pr界🪶face\n• authored bullet\n";
        let shift = edited_head.len() - authored_head.len();
        let edited = format!("{edited_head}{parent}\n{nested_marker}{nested}{authored_tail}");
        let markers = [
            (edited_head.len(), "• ", 0),
            (nested_start + shift, nested_marker, 1),
        ];
        assert_body(
            workspace.project.get(document).unwrap(),
            &edited,
            &markers,
            &[soft_break + shift],
        );

        let split = nested_start + shift;
        select(&edited, split, split);
        let split_shortcut = Modifiers::COMMAND | Modifiers::ALT;
        let _ = run(
            workspace,
            &mut frame,
            split_shortcut,
            vec![shortcut(Key::K, split_shortcut)],
        );
        let suffix = workspace.selected.unwrap();
        assert_ne!(suffix, document);
        let leading_text = format!("{edited_head}{parent}");
        let trailing_text = format!("{nested_marker}{nested}{authored_tail}");
        assert_body(
            workspace.project.get(document).unwrap(),
            &leading_text,
            &markers[..1],
            &[],
        );
        let trailing = workspace.project.get(suffix).unwrap();
        assert_body(
            trailing,
            &trailing_text,
            &[(0, nested_marker, 1)],
            &[soft_break - nested_start],
        );

        let merge_label = format!("Merge with {}", trailing.title);
        workspace.open_in_pane(Some(document), false);
        click(workspace, &mut frame, "Writing Tools");
        click(workspace, &mut frame, &merge_label);
        let _ = run(workspace, &mut frame, Modifiers::NONE, Vec::new());
        let merged = format!("{leading_text}\n\n{trailing_text}");
        let markers = [(edited_head.len(), "• ", 0), (split + 1, nested_marker, 1)];
        let expected_breaks = [soft_break + shift + 1];
        assert_body(
            workspace.project.get(document).unwrap(),
            &merged,
            &markers,
            &expected_breaks,
        );
        let persisted = Project::read(&fixture.source).unwrap();
        assert_body(
            persisted.get(document).unwrap(),
            &merged,
            &markers,
            &expected_breaks,
        );
    }

    #[test]
    fn modal_blocks_focused_workspace_editor_and_keeps_dialog_keyboard_input() {
        let mut fixture = SaveAsFixture::new();
        let workspace = &mut fixture.workspace;
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut render = |workspace: &mut Workspace, events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| eframe::App::ui(workspace, ui, &mut frame));
        };
        workspace.show_targets = true;
        render(workspace, vec![]);
        let body = Id::new(("body", fixture.document, false));
        ctx.memory_mut(|memory| memory.request_focus(body));
        render(workspace, vec![egui::Event::Text("Modeless edit".into())]);
        let edited = workspace
            .project
            .get(fixture.document)
            .unwrap()
            .text
            .clone();
        assert!(edited.contains("Modeless edit"));
        assert!(ctx.memory(|memory| memory.has_focus(body)));

        workspace.pending = Some(Action::CloseProject);
        render(workspace, vec![egui::Event::Text("Blocked edit".into())]);
        assert_eq!(
            workspace.project.get(fixture.document).unwrap().text,
            edited
        );
        assert!(!ctx.memory(|memory| memory.has_focus(body)));
        assert!(matches!(workspace.pending, Some(Action::CloseProject)));
        assert!(workspace.show_targets);

        workspace.pending = None;
        workspace.clipping = Some(String::new());
        render(workspace, vec![]);
        let dialog_input = ctx.memory(|memory| memory.focused()).unwrap();
        assert_ne!(dialog_input, body);
        render(workspace, vec![egui::Event::Text("Dialog edit".into())]);
        assert_eq!(workspace.clipping.as_deref(), Some("Dialog edit"));
        assert!(ctx.memory(|memory| memory.has_focus(dialog_input)));
        assert_eq!(
            workspace.project.get(fixture.document).unwrap().text,
            edited
        );
    }

    #[test]
    fn keyboard_save_commits_focused_editor_input_from_the_same_frame() {
        let mut fixture = SaveAsFixture::new();
        fixture.workspace.preferences.autosave_seconds = 300;
        fixture.workspace.preferences.snapshot_on_save = true;
        fixture.workspace.preferences.backup_on_manual_save = true;
        let backups = BackupConfig {
            destination: fixture.folder.join("Backups"),
            on_open: false,
            on_close: false,
            compression: Compression::Zip,
            retention: Some(1),
            dated_names: true,
            retention_disabled: false,
        };
        fs::create_dir(&backups.destination).unwrap();
        fixture.workspace.preferences.backup = Some(backups.clone());
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let _ = ctx.run_ui(Default::default(), |ui| {
            eframe::App::ui(&mut fixture.workspace, ui, &mut frame);
        });
        let body = Id::new(("body", fixture.document, false));
        ctx.memory_mut(|memory| memory.request_focus(body));
        let shortcut = |key| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        };
        let text = "Typed immediately before Save";
        let input = egui::RawInput {
            events: vec![
                shortcut(Key::A),
                egui::Event::Text(text.to_owned()),
                shortcut(Key::S),
            ],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            eframe::App::ui(&mut fixture.workspace, ui, &mut frame);
        });

        assert!(ctx.memory(|memory| memory.has_focus(body)));
        assert_eq!(
            fixture
                .workspace
                .project
                .get(fixture.document)
                .unwrap()
                .text,
            text
        );
        assert!(!fixture.workspace.dirty());
        let saved = Project::read(&fixture.source).unwrap();
        let item = saved.get(fixture.document).unwrap();
        assert_eq!(item.text, text);
        assert_eq!(item.text_snapshots.len(), 1);
        assert_eq!(item.text_snapshots[0].text, "First version");
        let entries = backup::list_backups(&backups, saved.id).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].compression, Compression::Zip);
        let recovered = fixture.folder.join("Recovered.scbr");
        backup::recover_project(&entries[0], &recovered).unwrap();
        assert_eq!(fixture.read_text(&recovered), text);
    }

    #[test]
    fn save_reindex_shortcut_refreshes_search_and_saves_pending_or_autosaved_edits() {
        use scribbler::project_search::{SearchField, SearchOptions, search};

        for autosaved in [false, true] {
            let mut fixture = SaveAsFixture::new();
            let document = fixture.document;
            let options = SearchOptions {
                field: SearchField::Text,
                ..Default::default()
            };
            fixture.workspace.preferences.autosave_seconds = 300;
            fixture.workspace.preferences.snapshot_on_save = false;
            fixture.workspace.preferences.backup_on_manual_save = false;
            fixture
                .workspace
                .start_project_search("First version".into(), options.clone());
            assert_eq!(
                fixture.workspace.search.member_ids(&fixture.workspace.project),
                [document]
            );
            fixture.edit("newbodytoken");
            if autosaved {
                assert!(fixture.workspace.save(false));
            }
            assert_eq!(
                fixture.workspace.search.member_ids(&fixture.workspace.project),
                [document]
            );

            let ctx = egui::Context::default();
            let mut frame = eframe::Frame::_new_kittest();
            let modifiers = Modifiers::COMMAND | Modifiers::ALT;
            let _ = ctx.run_ui(
                egui::RawInput {
                    modifiers,
                    events: vec![egui::Event::Key {
                        key: Key::S,
                        physical_key: Some(Key::S),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ui| eframe::App::ui(&mut fixture.workspace, ui, &mut frame),
            );

            assert!(!fixture.workspace.dirty());
            assert!(
                fixture
                    .workspace
                    .search
                    .member_ids(&fixture.workspace.project)
                    .is_empty()
            );
            let reopened = Project::read(&fixture.source).unwrap();
            assert!(search(&reopened, "First version", options.clone()).is_empty());
            let matching = search(&reopened, "newbodytoken", options);
            assert_eq!(matching.len(), 1);
            assert_eq!(matching[0].id, document);
        }
    }

    #[test]
    fn save_reindex_reports_unavailable_destination_and_preserves_pending_edits() {
        let mut fixture = SaveAsFixture::new();
        fixture.edit("recoverable content");
        let retained = fixture.folder.join("Retained.scbr");
        fs::rename(&fixture.source, &retained).unwrap();

        assert!(!fixture.workspace.save_and_rebuild_search_indexes());
        assert!(fixture.workspace.dirty());
        assert!(
            fixture
                .workspace
                .problem
                .as_deref()
                .is_some_and(|message| message.starts_with("Could not verify the saved project."))
        );
        assert_eq!(
            fixture.workspace.project.get(fixture.document).unwrap().text,
            "recoverable content"
        );
        assert_eq!(fixture.read_text(&retained), "First version");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn research_media_a04_relink_clears_the_cached_position_before_saving() {
        let mut fixture = SaveAsFixture::new();
        let replacement = fixture.folder.join("replacement.wav");
        fs::write(&replacement, b"RIFF\x24\0\0\0WAVE").unwrap();
        let workspace = &mut fixture.workspace;
        let linked = workspace.project.get_mut(fixture.document).unwrap();
        linked.external_media = Some(fixture.folder.join("missing.wav"));
        linked.text.clear();
        workspace
            .project
            .playback_positions_ms
            .insert(fixture.document, 834);
        let other = workspace.project.items[1].id;
        workspace.project.playback_positions_ms.insert(other, 1012);
        workspace.media_viewer.load_project(&workspace.project);
        workspace.finish_relink_research_file(fixture.document, replacement.clone());
        assert!(workspace.dirty());
        assert!(
            !workspace
                .project
                .playback_positions_ms
                .contains_key(&fixture.document)
        );
        assert!(
            !workspace
                .media_viewer
                .positions(false)
                .contains_key(&fixture.document)
        );
        assert!(workspace.save(false));
        let saved = Project::read(&fixture.source).unwrap();
        assert_eq!(
            saved.get(fixture.document).unwrap().linked_media(),
            Some(replacement.as_path())
        );
        assert!(!saved.playback_positions_ms.contains_key(&fixture.document));
        assert_eq!(saved.playback_positions_ms[&other], 1012);
    }

    #[test]
    fn autosave_waits_for_five_seconds_of_idle_after_the_latest_editor_input() {
        let mut fixture = SaveAsFixture::new();
        fixture.workspace.preferences.autosave_seconds = 5;
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |workspace: &mut Workspace, events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| eframe::App::ui(workspace, ui, &mut frame),
            )
        };
        let _ = run(&mut fixture.workspace, Vec::new());
        let body = Id::new(("body", fixture.document, false));
        ctx.memory_mut(|memory| memory.request_focus(body));
        let _ = run(
            &mut fixture.workspace,
            vec![
                egui::Event::Key {
                    key: Key::A,
                    physical_key: Some(Key::A),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                },
                egui::Event::Text("Idle save".into()),
            ],
        );
        assert!(fixture.workspace.dirty());
        assert_eq!(fixture.read_text(&fixture.source), "First version");

        // Age the last edit without sleeping. The app uses a monotonic clock.
        let first_edit = Instant::now() - Duration::from_secs(5);
        fixture.workspace.edited_at = Some(first_edit);
        let _ = run(
            &mut fixture.workspace,
            vec![egui::Event::Text(" marker".into())],
        );
        assert!(
            fixture
                .workspace
                .edited_at
                .is_some_and(|time| time > first_edit)
        );
        assert_eq!(fixture.read_text(&fixture.source), "First version");

        let has_dirty_indicator = |output: egui::FullOutput| {
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Unsaved changes")
            })
        };
        fixture.workspace.edited_at = Some(Instant::now() - Duration::from_secs(4));
        assert!(has_dirty_indicator(run(&mut fixture.workspace, Vec::new())));
        assert!(fixture.workspace.dirty());
        assert_eq!(fixture.read_text(&fixture.source), "First version");

        fixture.workspace.edited_at = Some(Instant::now() - Duration::from_secs(5));
        let _ = run(&mut fixture.workspace, Vec::new());
        assert!(!fixture.workspace.dirty());
        assert!(!has_dirty_indicator(run(
            &mut fixture.workspace,
            Vec::new()
        )));
        assert_eq!(fixture.read_text(&fixture.source), "Idle save marker");
    }

    #[test]
    fn mss_t01_idle_save_keeps_the_preceding_manual_save_body() {
        let mut fixture = SaveAsFixture::new();
        fixture.workspace.preferences.autosave_seconds = 1;
        fixture.workspace.preferences.snapshot_on_save = true;
        fixture.edit("Initial body");
        assert!(fixture.workspace.save(false));
        let reopened = Project::read(&fixture.source).unwrap();
        fixture.workspace.load(reopened, fixture.source.clone());
        assert!(fixture.workspace.manual_save(false));

        fixture.edit("Idle save witness");
        fixture.workspace.edited_at = Some(Instant::now() - Duration::from_secs(1));
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let _ = ctx.run_ui(Default::default(), |ui| {
            eframe::App::ui(&mut fixture.workspace, ui, &mut frame);
        });

        let idle = Project::read(&fixture.source).unwrap();
        let item = idle.get(fixture.document).unwrap();
        assert_eq!(item.text, "Idle save witness");
        assert!(item.text_snapshots.is_empty());
        assert_eq!(fixture.workspace.selected, Some(fixture.document));
        assert!(fixture.workspace.manual_save(false));

        let saved = Project::read(&fixture.source).unwrap();
        fixture.workspace.load(saved, fixture.source.clone());
        let item = fixture.workspace.project.get(fixture.document).unwrap();
        assert_eq!(item.text, "Idle save witness");
        assert_eq!(item.text_snapshots.len(), 1);
        assert_eq!(item.text_snapshots[0].title, "Before Manual Save");
        assert_eq!(item.text_snapshots[0].text, "Initial body");
    }

    #[test]
    fn mss_t02_save_shortcut_snapshots_changed_documents_only_once() {
        let mut fixture = SaveAsFixture::new();
        let a = fixture.document;
        let workspace = &mut fixture.workspace;
        let mut second = Item::new("B", Kind::Text);
        second.text = "Original B".into();
        let b = second.id;
        let mut third = Item::new("C", Kind::Text);
        third.text = "Original C".into();
        third
            .text_snapshots
            .push(third.snapshot("Existing history"));
        let c = third.id;
        let history_c = third.text_snapshots.clone();
        workspace.project.items[0].children.extend([second, third]);
        workspace.preferences.snapshot_on_save = true;
        assert!(workspace.manual_save(false));

        workspace.project.get_mut(a).unwrap().text = "Edited A".into();
        workspace.project.get_mut(b).unwrap().text = "Edited B".into();
        workspace.open_in_pane(Some(b), false);
        workspace.edited();
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let mut shortcut = |workspace: &mut Workspace| {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: Key::S,
                    physical_key: Some(Key::S),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                }],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                eframe::App::ui(workspace, ui, &mut frame);
            });
        };
        shortcut(workspace);
        let first = Project::read(&fixture.source).unwrap();
        for (id, text, previous) in [
            (a, "Edited A", "First version"),
            (b, "Edited B", "Original B"),
        ] {
            let item = first.get(id).unwrap();
            assert_eq!(item.text, text);
            assert_eq!(item.text_snapshots.len(), 1);
            assert_eq!(item.text_snapshots[0].text, previous);
        }
        let unchanged = first.get(c).unwrap();
        assert_eq!(unchanged.text, "Original C");
        assert_eq!(unchanged.text_snapshots, history_c);

        shortcut(workspace);
        assert_eq!(Project::read(&fixture.source).unwrap(), first);
        workspace.project.get_mut(a).unwrap().text = "Edited A again".into();
        workspace.edited();
        shortcut(workspace);
        let later = Project::read(&fixture.source).unwrap();
        let edited = later.get(a).unwrap();
        assert_eq!(edited.text, "Edited A again");
        assert_eq!(edited.text_snapshots.len(), 2);
        assert_eq!(edited.text_snapshots[1].text, "Edited A");
        assert_eq!(later.get(b), first.get(b));
        assert_eq!(later.get(c), first.get(c));
    }

    #[test]
    fn mss_t03_disabled_preference_and_ordinary_close_skip_save_snapshots() {
        let mut disabled = SaveAsFixture::new();
        disabled.workspace.preferences.snapshot_on_save = false;
        disabled.edit("Saved with snapshots disabled");
        assert!(disabled.workspace.manual_save(false));
        disabled.workspace.preferences.snapshot_on_save = true;
        assert!(disabled.workspace.manual_save(false));
        let saved = Project::read(&disabled.source).unwrap();
        let item = saved.get(disabled.document).unwrap();
        assert_eq!(item.text, "Saved with snapshots disabled");
        assert!(item.text_snapshots.is_empty());

        let mut closing = SaveAsFixture::new();
        closing.workspace.preferences.snapshot_on_save = true;
        closing.workspace.preferences.autosave_seconds = 1;
        assert!(closing.workspace.manual_save(false));
        closing.edit("Saved before ordinary close");

        // A dirty File → Close presents a confirmation. Exercise ordinary close
        // after the automatic write, without using that confirmation's Save choice.
        let ctx = egui::Context::default();
        closing.workspace.request(Action::CloseProject, &ctx);
        assert!(matches!(
            closing.workspace.pending.take(),
            Some(Action::CloseProject)
        ));
        closing.workspace.edited_at = Some(Instant::now() - Duration::from_secs(1));
        let mut frame = eframe::Frame::_new_kittest();
        let _ = ctx.run_ui(Default::default(), |ui| {
            eframe::App::ui(&mut closing.workspace, ui, &mut frame);
        });
        assert!(!closing.workspace.dirty());
        closing.workspace.request(Action::CloseProject, &ctx);
        assert!(closing.workspace.pending.is_none());
        assert!(closing.workspace.path.is_none());

        let saved = Project::read(&closing.source).unwrap();
        let item = saved.get(closing.document).unwrap();
        assert_eq!(item.text, "Saved before ordinary close");
        assert!(item.text_snapshots.is_empty());
    }

    #[test]
    fn failed_manual_save_keeps_the_preceding_manual_save_body_after_idle_save() {
        let mut fixture = SaveAsFixture::new();
        fixture.workspace.preferences.snapshot_on_save = true;
        assert!(fixture.workspace.manual_save(false));
        fixture.edit("Idle save witness");
        assert!(fixture.workspace.save(false));

        let bytes = fs::read(&fixture.source).unwrap();
        fs::write(&fixture.source, b"Unreadable project").unwrap();
        assert!(!fixture.workspace.manual_save(false));
        assert!(
            fixture
                .workspace
                .project
                .get(fixture.document)
                .unwrap()
                .text_snapshots
                .is_empty()
        );
        fs::write(&fixture.source, bytes).unwrap();
        assert!(fixture.workspace.manual_save(false));

        let saved = Project::read(&fixture.source).unwrap();
        let item = saved.get(fixture.document).unwrap();
        assert_eq!(item.text, "Idle save witness");
        assert_eq!(item.text_snapshots.len(), 1);
        assert_eq!(item.text_snapshots[0].text, "First version");
    }

    #[test]
    fn save_as_activates_fresh_copy_and_subsequent_save_preserves_original() {
        let mut fixture = SaveAsFixture::new();
        let copy = fixture.folder.join("Copy.scbr");
        assert!(fixture.workspace.save_project_at(copy.clone(), true, false));
        assert_eq!(fixture.workspace.path.as_ref(), Some(&copy));
        assert_eq!(fixture.read_text(&copy), "First version");
        fixture.edit("Second version");
        assert!(fixture.workspace.manual_save(false));
        assert!(!fixture.workspace.dirty());
        assert_eq!(fixture.read_text(&fixture.source), "First version");
        assert_eq!(fixture.read_text(&copy), "Second version");
    }

    #[test]
    fn save_as_preserves_map_and_pin_ids_with_place_associations() {
        use scribbler::{
            maps::{Map, MapPin, MapPosition, MapTarget},
            planning::{BibleRecord, RecordKind},
        };

        let mut fixture = SaveAsFixture::new();
        let mut place = BibleRecord::new(RecordKind::Place);
        place.name = "City".into();
        let mut map = Map::new("Region", Uuid::new_v4());
        map.needs_placement_review = true;
        let mut pin = MapPin::new("City", MapPosition { x: 2500, y: 3000 });
        pin.place = Some(place.id);
        pin.add_link(MapTarget::Document(fixture.document));
        map.pins.push(pin);
        fixture.workspace.project.story_bible.records.push(place.clone());
        fixture.workspace.project.maps.push(map.clone());
        fixture.workspace.maps_open(map.id);
        fixture.workspace.edited();

        let copy = fixture.folder.join("Maps Copy.scbr");
        assert!(fixture.workspace.save_project_at(copy.clone(), true, false));
        let copied = Project::read(&copy).unwrap();
        assert_eq!(
            fixture.workspace.preferences.project_maps_sessions[&reference_project_path(&copy)].map,
            map.id
        );
        assert_eq!(copied.maps, [map]);
        assert_eq!(copied.story_bible.records, [place]);
        assert!(copied.get(fixture.document).is_some());
        assert!(Project::read(&fixture.source).unwrap().maps.is_empty());
    }

    #[test]
    fn save_as_collision_preserves_original_destination_and_pending_edits() {
        let mut fixture = SaveAsFixture::new();
        fixture.edit("Pending local edit");
        let original_bytes = fs::read(&fixture.source).unwrap();
        let saved = fixture.workspace.saved.clone();
        let edited_at = fixture.workspace.edited_at;

        fs::create_dir(fixture.folder.join("Alias")).unwrap();
        let alias = fixture.folder.join("Alias/../Original.scbr");
        assert_ne!(alias, fixture.source);
        assert_eq!(
            fs::canonicalize(&alias).unwrap(),
            fs::canonicalize(&fixture.source).unwrap()
        );
        let occupied = fixture.folder.join("First selected as fresh.scbr");
        assert!(!occupied.exists());
        fs::write(&occupied, b"Unrelated file created after selection").unwrap();

        for destination in [alias, fixture.source.clone(), occupied.clone()] {
            assert!(!fixture.workspace.save_project_at(destination, true, true));
            assert!(
                fixture
                    .workspace
                    .problem
                    .take()
                    .unwrap()
                    .contains("already exists")
            );
            assert_eq!(fixture.workspace.path.as_ref(), Some(&fixture.source));
            assert_eq!(fixture.workspace.saved, saved);
            assert_eq!(fixture.workspace.edited_at, edited_at);
            assert!(fixture.workspace.dirty());
            let pending = fixture.workspace.project.get(fixture.document).unwrap();
            assert_eq!(pending.text, "Pending local edit");
            assert!(pending.text_snapshots.is_empty());
            assert_eq!(fs::read(&fixture.source).unwrap(), original_bytes);
            assert_eq!(
                fs::read(&occupied).unwrap(),
                b"Unrelated file created after selection"
            );
        }
    }

    #[test]
    fn save_as_recovers_pending_work_after_stale_ordinary_save_refusal() {
        let mut fixture = SaveAsFixture::new();
        fixture.edit("Pending local edit");
        let mut external = Project::read(&fixture.source).unwrap();
        external.get_mut(fixture.document).unwrap().text = "External change".into();
        external.write(&fixture.source).unwrap();
        let external_bytes = fs::read(&fixture.source).unwrap();

        assert!(!fixture.workspace.manual_save(false));
        assert!(
            fixture
                .workspace
                .problem
                .take()
                .unwrap()
                .contains("changed on disk")
        );
        assert_eq!(fixture.workspace.path.as_ref(), Some(&fixture.source));
        assert!(fixture.workspace.dirty());
        assert_eq!(
            fixture
                .workspace
                .project
                .get(fixture.document)
                .unwrap()
                .text,
            "Pending local edit"
        );
        assert_eq!(fs::read(&fixture.source).unwrap(), external_bytes);

        let copy = fixture.folder.join("Recovered local edit.scbr");
        assert!(fixture.workspace.save_project_at(copy.clone(), true, true));
        assert_eq!(fixture.workspace.path.as_ref(), Some(&copy));
        assert!(!fixture.workspace.dirty());
        assert_eq!(fixture.read_text(&copy), "Pending local edit");
        assert_eq!(
            Project::read(&copy)
                .unwrap()
                .get(fixture.document)
                .unwrap()
                .text_snapshots[0]
                .text,
            "First version"
        );
        assert_eq!(fixture.read_text(&fixture.source), "External change");
        assert_eq!(fs::read(&fixture.source).unwrap(), external_bytes);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn project_close_cancel_and_save_failure_preserve_pending_text_for_retry() {
        use egui::accesskit::{Action as AccessibilityAction, ActionRequest, TreeId};

        let mut fixture = SaveAsFixture::new();
        fixture.edit("Pending close edit");
        fixture.workspace.preferences.autosave_seconds = 300;
        let backups = fixture.folder.join("Backups");
        fs::create_dir(&backups).unwrap();
        let backup_config = BackupConfig {
            destination: backups,
            on_open: false,
            on_close: true,
            compression: Compression::Zip,
            retention: Some(2),
            dated_names: true,
            retention_disabled: false,
        };
        fixture.workspace.preferences.backup = Some(backup_config.clone());
        let baseline = fs::read(&fixture.source).unwrap();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let action_for = |workspace: &mut Workspace, label| {
            let output = ctx.run_ui(Default::default(), |ui| workspace.dialogs(ui.ctx()));
            let target_node = output
                .platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .into_iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap()
                .0;
            egui::Event::AccessKitActionRequest(ActionRequest {
                action: AccessibilityAction::Click,
                target_tree: TreeId::ROOT,
                target_node,
                data: None,
            })
        };
        let click = |workspace: &mut Workspace, event| {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events: vec![event],
                    ..Default::default()
                },
                |ui| {
                    workspace.dialogs(ui.ctx());
                },
            );
        };

        fixture.workspace.request(Action::CloseProject, &ctx);
        let cancel = action_for(&mut fixture.workspace, "Cancel");
        click(&mut fixture.workspace, cancel);
        assert!(fixture.workspace.pending.is_none());
        assert!(fixture.workspace.dirty());
        assert_eq!(fs::read(&fixture.source).unwrap(), baseline);

        let mut external = Project::read(&fixture.source).unwrap();
        external.get_mut(fixture.document).unwrap().text = "Concurrent edit".into();
        external.write(&fixture.source).unwrap();
        let external_bytes = fs::read(&fixture.source).unwrap();
        fixture.workspace.request(Action::CloseProject, &ctx);
        let save = action_for(&mut fixture.workspace, "Save");
        click(&mut fixture.workspace, save.clone());
        assert!(matches!(
            fixture.workspace.pending,
            Some(Action::CloseProject)
        ));
        assert!(
            fixture
                .workspace
                .problem
                .as_ref()
                .unwrap()
                .contains("changed on disk")
        );
        assert_eq!(fixture.workspace.path.as_ref(), Some(&fixture.source));
        assert!(fixture.workspace.dirty());
        assert_eq!(
            fixture
                .workspace
                .project
                .get(fixture.document)
                .unwrap()
                .text,
            "Pending close edit"
        );
        assert_eq!(fs::read(&fixture.source).unwrap(), external_bytes);
        assert!(
            backup::list_backups(&backup_config, external.id)
                .unwrap()
                .is_empty()
        );

        fs::write(&fixture.source, baseline).unwrap();
        fixture.workspace.problem = None;
        click(&mut fixture.workspace, save);
        assert!(fixture.workspace.startup);
        assert_eq!(fixture.read_text(&fixture.source), "Pending close edit");
        let entries = backup::list_backups(&backup_config, external.id).unwrap();
        assert_eq!(entries.len(), 1);
        let recovered = fixture.folder.join("Recovered.scbr");
        backup::recover_project(&entries[0], &recovered).unwrap();
        assert_eq!(fixture.read_text(&recovered), "Pending close edit");
        fixture.workspace.open_project_at(fixture.source.clone());
        assert_eq!(
            fixture
                .workspace
                .project
                .get(fixture.document)
                .unwrap()
                .text,
            "Pending close edit"
        );
    }

    #[test]
    fn close_backup_recovers_a_native_project_with_saved_edits() {
        let root = std::env::temp_dir().join(format!("scribbler-close-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("Book.scbr");
        let recovered = root.join("Recovered.scbr");
        let mut project = Project::new("Book");
        let parent = project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .unwrap()
            .id;
        let item = Item::new("Chapter", Kind::Text);
        let id = item.id;
        assert!(project.insert(item, parent, None));
        project.write(&source).unwrap();

        let mut workspace = Workspace::blank();
        let config = BackupConfig {
            destination: root.join("backups"),
            on_open: false,
            on_close: true,
            compression: Compression::Zip,
            retention: Some(2),
            dated_names: true,
            retention_disabled: false,
        };
        fs::create_dir(&config.destination).unwrap();
        workspace.preferences.backup = Some(config.clone());
        workspace.load(project.clone(), source);
        workspace.project.get_mut(id).unwrap().text = "Saved on close".into();
        workspace.edited();
        let ctx = egui::Context::default();
        workspace.request(Action::CloseProject, &ctx);
        let action = workspace.pending.take().unwrap();
        assert!(workspace.manual_save(false));
        workspace.proceed(action, &ctx);
        assert!(workspace.path.is_none());

        let backup = backup::list_backups(&config, project.id).unwrap().remove(0);
        backup::restore_validated(&backup, &recovered, |path| {
            Project::read(path)
                .map(|_| ())
                .map_err(std::io::Error::other)
        })
        .unwrap();
        assert_eq!(
            Project::read(&recovered).unwrap().get(id).unwrap().text,
            "Saved on close"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn compile_folder_heading_obeys_layout_and_independent_selection() {
        let mut workspace = Workspace::blank();
        let draft = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .unwrap()
            .id;
        let mut folder = Item::new("Act One", Kind::Folder);
        folder.text = "Excluded folder text".into();
        folder.synopsis = Some("Excluded synopsis".into());
        let folder_id = folder.id;
        let mut child = Item::new("The Opening", Kind::Text);
        child.text = "Opening manuscript".into();
        let child_id = child.id;
        folder.children.push(child);
        assert!(workspace.project.insert(folder, draft, None));
        let settings = &mut workspace.compile_settings;
        settings.scope = Some(folder_id);
        settings.format = CompileFormat::PlainText;
        settings
            .section_layouts
            .insert(folder_id, SectionLayout::Title);

        let selected = workspace.default_compile_selection();
        assert_eq!(selected, [child_id]);
        assert_eq!(
            workspace.compile_sections(&selected),
            ["Opening manuscript"]
        );
        workspace.compile_settings.include_scope_heading = true;
        let selected = workspace.default_compile_selection();
        assert_eq!(selected, [folder_id, child_id]);
        assert_eq!(
            workspace.compile_sections(&selected),
            ["Act One", "Opening manuscript"]
        );

        workspace.compile_settings.format = CompileFormat::Ebook;
        let path =
            std::env::temp_dir().join(format!("scribbler-folder-heading-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&selected, &path).unwrap();
        let entry = |name: &str| {
            let result = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(format!("EPUB/{name}"))
                .output()
                .unwrap();
            assert!(result.status.success());
            String::from_utf8(result.stdout).unwrap()
        };
        let first = entry("chapter-1.xhtml");
        assert!(first.contains("<h1>Act One</h1>"));
        assert!(!first.contains("Excluded"));
        let contents = entry("contents.xhtml");
        let document = roxmltree::Document::parse(&contents).unwrap();
        let child_link = document
            .descendants()
            .find(|node| node.attribute("href") == Some("chapter-2.xhtml"))
            .unwrap();
        assert_eq!(
            child_link
                .ancestors()
                .filter(|node| node.has_tag_name("li"))
                .count(),
            2
        );
        fs::remove_file(path).unwrap();

        workspace.project.get_mut(folder_id).unwrap().included = false;
        assert_eq!(workspace.default_compile_selection(), [child_id]);
    }

    #[test]
    fn compile_uses_saved_scope_matter_layout_and_ordered_replacements() {
        let mut workspace = Workspace::blank();
        let draft = workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Draft)
            .unwrap();
        let mut scope = Item::new("Manuscript", Kind::Folder);
        let mut chapter = Item::new("Chapter One", Kind::Text);
        chapter.text = "OLD older".into();
        let chapter_id = chapter.id;
        let mut front = Item::new("Front", Kind::Folder);
        let mut foreword = Item::new("Foreword", Kind::Text);
        foreword.text = "Front old".into();
        front.children.push(foreword);
        let mut back = Item::new("Back", Kind::Folder);
        let mut appendix = Item::new("Appendix", Kind::Text);
        appendix.text = "Back".into();
        back.children.push(appendix);
        let scope_id = scope.id;
        let front_id = front.id;
        let back_id = back.id;
        scope.children = vec![chapter, front];
        draft.children.push(scope);
        workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .children
            .push(back);

        let mut settings = CompileSettings::default();
        settings.format = CompileFormat::PlainText;
        settings.scope = Some(scope_id);
        settings.front = Some(front_id);
        settings.back = Some(back_id);
        settings.replacements = vec![
            Replacement {
                find: "old".into(),
                replace: "middle".into(),
                whole_word: true,
                ..Replacement::default()
            },
            Replacement {
                find: "middle".into(),
                replace: "new".into(),
                ..Replacement::default()
            },
        ];
        settings.set_preset(CompilePreset::Default);
        settings
            .section_layouts
            .insert(chapter_id, SectionLayout::TitleAndText);
        workspace.project.compile_settings = Some(settings);
        let persisted = serde_json::to_vec(&workspace.project).unwrap();
        workspace.project = serde_json::from_slice(&persisted).unwrap();
        workspace.open_compile();

        let file = std::env::temp_dir().join(format!("scribbler-matter-{}.txt", Uuid::new_v4()));
        workspace
            .compile_to(workspace.compile_selection.as_ref().unwrap(), &file)
            .unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "Front new\nChapter One\n\nnew older\nBack"
        );
        assert_eq!(workspace.project.get(chapter_id).unwrap().text, "OLD older");
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn compile_placeholders_a01_uses_output_title_in_plain_text_and_epub() {
        let mut workspace = Workspace::blank();
        workspace.project.title = "Draft title".into();
        workspace.path = Some("Saved Project.scbr".into());
        let id = workspace.selected.unwrap();
        workspace.project.get_mut(id).unwrap().text =
            r"<$projecttitle> / <$projectname> / <$ABBR_TITLE> / <$abbr_projecttitle> / \<$projecttitle> / <$unknown>".into();
        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::PlainText;
        assert_eq!(
            workspace.compile_sections(&[id]),
            [
                "Saved Project / Saved Project / SAVED PROJECT / Saved Project / <$projecttitle> / <$unknown>"
            ]
        );

        workspace.compile_settings.book_title = "Publish & Print".into();
        workspace.compile_settings.abbreviated_title = "résumé".into();
        let path =
            std::env::temp_dir().join(format!("scribbler-placeholders-{}.txt", Uuid::new_v4()));
        workspace.compile_to(&[id], &path).unwrap();
        let plain = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(
            plain,
            "Publish & Print / Publish & Print / RÉSUMÉ / résumé / <$projecttitle> / <$unknown>"
        );

        workspace.compile_settings.format = CompileFormat::Ebook;
        let path = path.with_extension("epub");
        workspace.compile_to(&[id], &path).unwrap();
        let body = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        fs::remove_file(&path).unwrap();
        assert!(body.status.success());
        assert!(String::from_utf8(body.stdout).unwrap().contains(
            "Publish &amp; Print / Publish &amp; Print / RÉSUMÉ / résumé / &lt;$projecttitle&gt; / &lt;$unknown&gt;"
        ));
    }

    #[test]
    fn compile_counters_follow_emitted_order_and_restart_on_every_export() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let first_item = workspace.project.get_mut(first).unwrap();
        first_item.title = "Part <$n>".into();
        first_item.text =
            r"<$sn>, <$sn>; <$n:figure>, <$n:table>, <$n:figure>; <$r>, <$R>, <$L>; \<$n>".into();
        let mut second = Item::new("Part <$n>", Kind::Text);
        let second_id = second.id;
        second.text = "<$sn>; <$n#figure>, <$rst_figure><$n:figure>, <$n:table>; <$r>, <$rst_R><$R>, <$L>; <$rst><$n>".into();
        workspace.project.add_relative(second, Some(first)).unwrap();
        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::PlainText;
        workspace
            .compile_settings
            .section_layouts
            .insert(first, SectionLayout::TitleAndText);
        workspace
            .compile_settings
            .section_layouts
            .insert(second_id, SectionLayout::TitleAndText);
        let ids = [first, second_id];
        let expected = [
            "Part 1\n\n1, 2; 1, 1, 2; i, I, A; <$n>",
            "Part 2\n\n1; 2, 1, 2; ii, I, B; 1",
        ];
        assert_eq!(workspace.compile_sections(&ids), expected);
        assert_eq!(workspace.compile_sections(&ids), expected);
        assert!(workspace.project.get(first).unwrap().text.contains("<$sn>"));

        workspace.compile_settings.format = CompileFormat::Ebook;
        let path = std::env::temp_dir().join(format!("scribbler-counters-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&ids, &path).unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg("EPUB/chapter-2.xhtml")
            .output()
            .unwrap();
        fs::remove_file(&path).unwrap();
        assert!(chapter.status.success());
        let chapter = String::from_utf8(chapter.stdout).unwrap();
        assert!(chapter.contains("Part 2"));
        assert!(chapter.contains("1; 2, 1, 2; ii, I, B; 1"));
    }

    #[test]
    fn compile_keyed_counters_read_forward_without_advancing() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let draft = workspace.project.items[0].id;
        let opening = workspace.project.get_mut(first).unwrap();
        opening.text = r"<$n:figure:opening> / <$n#figure:closing> / \<$n:figure:escaped> / <$n#figure:missing>".into();
        let mut closing = Item::new("Closing", Kind::Text);
        closing.text = r"<$n:figure:<$PARENTPOSITION>> / <$n:figure:closing> / <$n:figure:opening> / <$n#figure> / <$n#figure:escaped>".into();
        let last = closing.id;
        assert!(workspace.project.insert(closing, draft, None));
        workspace.open_compile();
        let ids = [first, last];
        workspace.compile_settings.format = CompileFormat::PlainText;
        assert_eq!(
            workspace.compile_sections(&ids),
            [
                "1 / 3 / <$n:figure:escaped> / <$n#figure:missing>",
                "2 / 3 / 1 / 3 / <$n#figure:escaped>",
            ],
        );

        workspace.compile_settings.format = CompileFormat::Ebook;
        let path = std::env::temp_dir().join(format!("scribbler-keyed-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&ids, &path).unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        fs::remove_file(path).unwrap();
        assert!(chapter.status.success());
        let chapter = String::from_utf8(chapter.stdout).unwrap();
        assert!(chapter.contains("1 / 3 / &lt;$n:figure:escaped&gt; / &lt;$n#figure:missing&gt;"));
    }

    #[test]
    fn compile_document_variables_use_each_sections_own_metadata() {
        use scribbler::metadata::{Choice, FieldDefinition, FieldKind, FieldValue};

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let draft = workspace.project.items[0].id;
        workspace.project.items[0].title = "Opening Draft".into();
        let label = Choice::new("First pass");
        let field = FieldDefinition::new("Location", FieldKind::Text);
        let first_item = workspace.project.get_mut(first).unwrap();
        first_item.title = "First beach".into();
        first_item.text = r"<$title> / <$parenttitle_no_spaces> / <$position> / <$label> / <$status> / <$synopsis> / <$keywords> / <$custom:Location> / <$subDocCount>:<$descendantCount> / <$revision> / <$linecount> / <$docTarget> / \<$title> / <$n:figure:<$parentposition>>".into();
        first_item.metadata.label = Some(label.id);
        first_item
            .metadata
            .set(&field, Some(FieldValue::Text("The coast".into())));
        first_item.status = Some("Review".into());
        first_item.synopsis = Some("A wave".into());
        first_item
            .text_snapshots
            .push(first_item.snapshot("Earlier"));
        let mut child = Item::new("Child", Kind::Text);
        child.children.push(Item::new("Grandchild", Kind::Text));
        first_item.children.push(child);
        workspace.project.metadata.labels.push(label);
        workspace.project.metadata.fields.push(field);
        workspace
            .project
            .targets
            .get_or_insert_with(Default::default)
            .item_goals
            .insert(
                first,
                scribbler::progress::Goal {
                    amount: 800,
                    unit: scribbler::progress::Unit::Words,
                },
            );
        let organization = workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default);
        let keyword = organization.create_keyword("Sea");
        organization.assign_keyword(first, keyword).unwrap();
        let mut second = Item::new("Second", Kind::Text);
        second.text = "<$title> / <$position> / <$label> / <$revision>".into();
        let second_id = second.id;
        assert!(workspace.project.insert(second, draft, None));

        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::PlainText;
        assert_eq!(
            workspace.compile_sections(&[first, second_id]),
            [
                "First beach / OpeningDraft / 1 / First pass / Review / A wave / Sea / The coast / 1:2 / 2 / 1 / 800 / <$title> / 1",
                "Second / 2 /  / 1",
            ]
        );
        workspace.compile_settings.format = CompileFormat::Ebook;
        let path = std::env::temp_dir().join(format!("scribbler-variables-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&[first, second_id], &path).unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        fs::remove_file(&path).unwrap();
        assert!(chapter.status.success());
        let chapter = String::from_utf8(chapter.stdout).unwrap();
        assert!(chapter.contains("First beach / OpeningDraft / 1 / First pass / Review / A wave / Sea / The coast / 1:2 / 2"));
    }

    #[test]
    fn compile_statistics_measure_output_and_exclude_front_matter() {
        use scribbler::progress::{Goal, Unit};

        let mut workspace = Workspace::blank();
        workspace.project.title = "Harbor Lights".into();
        let first = workspace.selected.unwrap();
        workspace.project.get_mut(first).unwrap().text = "Alpha beta.".into();
        let mut second = Item::new("Second", Kind::Text);
        second.text = "Third <$projecttitle>".into();
        let second_id = second.id;
        workspace.project.add_relative(second, Some(first)).unwrap();
        let research = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        let mut folder = Item::new("Front", Kind::Folder);
        let folder_id = folder.id;
        let mut preface = Item::new("Preface", Kind::Text);
        preface.text = "Excluded preface: <$wc>|<$cc>|<$wc50>|<$cc50>|<$doccount>|<$draftTarget>|<$sessionTarget>".into();
        let preface_id = preface.id;
        folder.children.push(preface);
        assert!(workspace.project.insert(folder, research, None));
        let goals = workspace
            .project
            .targets
            .get_or_insert_with(Default::default);
        goals.writing_goal = Some(Goal {
            amount: 50000,
            unit: Unit::Words,
        });
        goals.session_goal = Some(Goal {
            amount: 750,
            unit: Unit::Words,
        });

        workspace.open_compile();
        workspace.compile_settings.front = Some(folder_id);
        for id in [first, second_id, preface_id] {
            workspace
                .compile_settings
                .section_layouts
                .insert(id, SectionLayout::Text);
        }
        let ids = [first, second_id];
        let expected = "Excluded preface: 5|31|0|50|3|50000|750";
        workspace.compile_settings.format = CompileFormat::PlainText;
        assert_eq!(
            workspace.compile_sections(&ids),
            [expected, "Alpha beta.", "Third Harbor Lights"]
        );

        workspace.compile_settings.format = CompileFormat::Ebook;
        let path =
            std::env::temp_dir().join(format!("scribbler-statistics-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&ids, &path).unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        fs::remove_file(&path).unwrap();
        assert!(chapter.status.success());
        let chapter = String::from_utf8(chapter.stdout).unwrap();
        assert!(chapter.contains(expected));

        #[cfg(target_os = "macos")]
        {
            use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
            use objc2_foundation::NSString;
            workspace.project.get_mut(preface_id).unwrap().text = "Excluded preface.".into();
            workspace.compile_settings.format = CompileFormat::Pdf;
            workspace.compile_settings.page_layout.header =
                "Statistics <$wc> | <$wc50> | <$draftTarget> | <$sessionTarget>".into();
            let pdf = path.with_extension("pdf");
            workspace.compile_to(&ids, &pdf).unwrap();
            let bytes = fs::read(&pdf).unwrap();
            fs::remove_file(pdf).unwrap();
            // SAFETY: NSData copies the source bytes. Retained document and page
            // objects remain alive while extracting text from the generated PDF.
            let text = unsafe {
                let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
                let document: Retained<AnyObject> =
                    msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
                let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: 0_usize];
                let text: Retained<NSString> = msg_send![&*page, string];
                text.to_string()
            };
            assert!(text.contains("Statistics 5 | 0 | 50000 | 750"), "{text}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_pdf_keeps_include_emphasis_after_footnotes_and_page_breaks() {
        use scribbler::print::MANUSCRIPT_PAGE_BREAK;
        use scribbler::rich_text::{AnnotationKind, FormatChange, RichText};

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let second = workspace
            .project
            .add_relative(Item::new("Préface", Kind::Text), Some(first))
            .unwrap();
        let mut source = Item::new("Emphasis Source", Kind::Text);
        source.text = "BOLD ACCENT".into();
        let mut rich = RichText::default();
        assert!(rich.apply(&source.text, 0..source.text.len(), FormatChange::Bold(true)));
        source.rich_text = Some(rich);
        workspace
            .project
            .add_relative(source, Some(second))
            .unwrap();
        let path = std::env::temp_dir().join(format!("scribbler-rich-print-{}.rtf", Uuid::new_v4()));
        fs::write(&path, r"{\rtf1\ansi{\i ITALIC ACCENT}}").unwrap();
        let pdf = path.with_extension("pdf");
        let first_item = workspace.project.get_mut(first).unwrap();
        first_item.text = "Lead-in 😀".into();
        let second_item = workspace.project.get_mut(second).unwrap();
        second_item.text = format!(
            "Café note <$include:Emphasis Source>{MANUSCRIPT_PAGE_BREAK}<$np> <$include:{}>",
            path.display()
        );
        let mut rich = RichText::default();
        rich.add_annotation(
            &second_item.text,
            0.."Café note".len(),
            AnnotationKind::Footnote,
            "Footnote body",
        )
        .unwrap();
        second_item.rich_text = Some(rich);
        workspace.compile_settings.format = CompileFormat::Pdf;
        workspace
            .compile_settings
            .section_layouts
            .insert(second, SectionLayout::TitleAndText);
        workspace.with_compile_sections(&[first, second], |sections, renderer| {
            let body = sections.join("\n");
            assert!(body.contains("Lead-in 😀\nPréface\n\nCafé note1 BOLD ACCENT"));
            let styles: Vec<_> = renderer
                .page_formats()
                .iter()
                .map(|span| {
                    (
                        &body[span.range.clone()],
                        span.format.bold,
                        span.format.italic,
                    )
                })
                .collect();
            assert_eq!(
                styles,
                [("BOLD ACCENT", true, false), ("ITALIC ACCENT", false, true)]
            );
        });
        workspace.compile_to(&[first, second], &pdf).unwrap();
        let bytes = fs::read(&pdf).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_file(pdf).unwrap();
        let bytes = String::from_utf8_lossy(&bytes);
        assert!(bytes.contains("TimesNewRomanPS-BoldMT"));
        assert!(bytes.contains("TimesNewRomanPS-ItalicMT"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_paged_endnotes_preserve_references_and_pdf_order() {
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::NSString;
        use scribbler::rich_text::AnnotationKind;

        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let item = workspace.project.get_mut(id).unwrap();
        item.text = "First anchor and second anchor. Final sentence.".into();
        let mut rich = scribbler::rich_text::RichText::default();
        for (anchor, body) in [
            ("First anchor", "One endnote"),
            ("second anchor", "Two endnote"),
        ] {
            let start = item.text.find(anchor).unwrap();
            rich.add_annotation(
                &item.text,
                start..start + anchor.len(),
                AnnotationKind::Footnote,
                body,
            )
            .unwrap();
        }
        item.rich_text = Some(rich);
        workspace.compile_settings.format = CompileFormat::Print;
        assert_eq!(
            workspace.compile_sections(&[id]),
            ["First anchor1 and second anchor2. Final sentence."]
        );
        workspace.compile_settings.paged_endnotes = true;
        workspace.compile_settings.plain_text_notes.inline = true;
        workspace.compile_settings.plain_text_notes.separator = true;
        assert_eq!(
            workspace.compile_sections(&[id]),
            [
                "First anchor[1] and second anchor[2]. Final sentence.",
                "[1] One endnote\n[2] Two endnote"
            ]
        );
        let serialized = serde_json::to_string(&workspace.compile_settings).unwrap();
        let restored: CompileSettings = serde_json::from_str(&serialized).unwrap();
        assert!(restored.gathers_paged_endnotes());

        workspace.compile_settings.format = CompileFormat::Pdf;
        let path =
            std::env::temp_dir().join(format!("scribbler-paged-endnotes-{}.pdf", Uuid::new_v4()));
        workspace.compile_to(&[id], &path).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        // SAFETY: NSData copies the source bytes, and the document and page
        // remain retained for the duration of the extraction.
        let extracted = unsafe {
            let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
            let document: Retained<AnyObject> =
                msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
            let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: 0_usize];
            let text: Retained<NSString> = msg_send![&*page, string];
            text.to_string()
        };
        let positions = [
            "First anchor[1]",
            "second anchor[2]",
            "Final sentence.",
            "[1] One endnote",
            "[2] Two endnote",
        ]
        .map(|needle| {
            extracted
                .find(needle)
                .unwrap_or_else(|| panic!("{needle} missing from {extracted}"))
        });
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{extracted}"
        );

        workspace.compile_settings.omit_footnotes = true;
        assert_eq!(
            workspace.compile_sections(&[id]),
            ["First anchor and second anchor. Final sentence."]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_pdf_page_counters_reset_at_explicit_and_natural_breaks() {
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::NSString;
        use scribbler::print::MANUSCRIPT_PAGE_BREAK;

        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let second = workspace
            .project
            .add_relative(Item::new("Second", Kind::Text), Some(first))
            .unwrap();
        workspace.compile_settings.format = CompileFormat::Pdf;
        workspace.compile_settings.page_layout.margin_points = 120;
        let path =
            std::env::temp_dir().join(format!("scribbler-page-counters-{}.pdf", Uuid::new_v4()));
        let read_pages = |workspace: &Workspace, ids: &[Uuid]| {
            workspace.compile_to(ids, &path).unwrap();
            let bytes = fs::read(&path).unwrap();
            fs::remove_file(&path).unwrap();
            // SAFETY: NSData copies these bytes and each retained page stays
            // alive while its text is extracted.
            unsafe {
                let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
                let document: Retained<AnyObject> =
                    msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
                let count: usize = msg_send![&*document, pageCount];
                (0..count)
                    .map(|index| {
                        let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: index];
                        let text: Retained<NSString> = msg_send![&*page, string];
                        text.to_string()
                    })
                    .collect::<Vec<_>>()
            }
        };
        workspace.project.get_mut(first).unwrap().text = format!(
            "ALPHA <$np>    BRAVO <$np>{MANUSCRIPT_PAGE_BREAK}CHARLIE <$np>    DELTA <$np>"
        );
        let pages = read_pages(&workspace, &[first]);
        assert_eq!(pages.len(), 2, "{pages:?}");
        assert!(pages[0].contains("ALPHA 1"));
        assert!(pages[0].contains("BRAVO 2"));
        assert!(pages[1].contains("CHARLIE 1"));
        assert!(pages[1].contains("DELTA 2"));

        workspace.project.get_mut(first).unwrap().text = (1..=100)
            .map(|label| format!("BODY{label:03} <$np>"))
            .collect::<Vec<_>>()
            .join("\n");
        let pages = read_pages(&workspace, &[first]);
        assert!(pages.len() > 1);
        let mut next_label = 1;
        for page in pages {
            for (index, line) in page.lines().enumerate() {
                assert_eq!(line, format!("BODY{next_label:03} {}", index + 1));
                next_label += 1;
            }
        }
        assert_eq!(next_label, 101);

        workspace.project.get_mut(first).unwrap().text = "FIRST <$np> (ordinary <$n>)".into();
        workspace.project.get_mut(second).unwrap().text = "SECOND <$np> (ordinary <$n>)".into();
        let pages = read_pages(&workspace, &[first, second]);
        assert_eq!(pages.len(), 1, "{pages:?}");
        assert!(pages[0].contains("FIRST 1 (ordinary 1)"), "{pages:?}");
        assert!(pages[0].contains("SECOND 2 (ordinary 2)"), "{pages:?}");

        let item = workspace.project.get_mut(first).unwrap();
        item.text = format!(
            "Café 🦉 <$np> First anchor.{MANUSCRIPT_PAGE_BREAK}Escaped \\<$np> live <$np><$np> Last anchor."
        );
        let mut rich = scribbler::rich_text::RichText::default();
        for (anchor, note) in [("First anchor", "First note"), ("Last anchor", "Last note")] {
            let start = item.text.find(anchor).unwrap();
            rich.add_annotation(
                &item.text,
                start..start + anchor.len(),
                scribbler::rich_text::AnnotationKind::Footnote,
                note,
            )
            .unwrap();
        }
        item.rich_text = Some(rich);
        let pages = read_pages(&workspace, &[first]);
        assert_eq!(pages.len(), 2, "{pages:?}");
        assert!(pages[0].contains("First anchor1"), "{pages:?}");
        assert!(pages[0].contains("[1] First note"), "{pages:?}");
        assert!(
            pages[1].contains("Escaped <$np> live 12 Last anchor2"),
            "{pages:?}"
        );
        assert!(pages[1].contains("[2] Last note"), "{pages:?}");

        workspace.compile_settings.format = CompileFormat::PlainText;
        workspace.compile_to(&[first], &path).unwrap();
        let plain = fs::read_to_string(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert!(plain.contains("live <$np><$np>"), "{plain}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_pdf_footnotes_stay_on_reference_pages_and_overflow_without_loss() {
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::NSString;
        use scribbler::rich_text::AnnotationKind;

        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let item = workspace.project.get_mut(id).unwrap();
        item.text = format!(
            "Café 🦉 First anchor.\n{}Last anchor. End prose.",
            "Spaced body line.\n".repeat(95)
        );
        let mut rich = scribbler::rich_text::RichText::default();
        for (anchor, body) in [
            ("First anchor", "First note text"),
            ("Last anchor", "Last note text"),
        ] {
            let start = item.text.find(anchor).unwrap();
            rich.add_annotation(
                &item.text,
                start..start + anchor.len(),
                AnnotationKind::Footnote,
                body,
            )
            .unwrap();
        }
        item.rich_text = Some(rich);
        workspace.compile_settings.format = CompileFormat::Pdf;
        workspace.compile_settings.page_layout.header = "Page <$p> of <$pagecount>".into();
        let path = std::env::temp_dir().join(format!("scribbler-page-notes-{}.pdf", Uuid::new_v4()));
        let read_pages = |workspace: &Workspace| {
            workspace.compile_to(&[id], &path).unwrap();
            let bytes = fs::read(&path).unwrap();
            fs::remove_file(&path).unwrap();
            // SAFETY: NSData copies these bytes and each retained page stays
            // alive while its text is extracted.
            unsafe {
                let data: Retained<AnyObject> = msg_send![class!(NSData),
                    dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
                let document: Retained<AnyObject> =
                    msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
                let count: usize = msg_send![&*document, pageCount];
                (0..count)
                    .map(|index| {
                        let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: index];
                        let text: Retained<NSString> = msg_send![&*page, string];
                        text.to_string()
                    })
                    .collect::<Vec<_>>()
            }
        };
        let pages = read_pages(&workspace);
        let first = pages
            .iter()
            .position(|page| page.contains("First anchor1"))
            .unwrap();
        let last = pages
            .iter()
            .position(|page| page.contains("Last anchor2"))
            .unwrap();
        assert!(first < last);
        assert!(
            pages[first].contains("[1] First note text"),
            "{:?}",
            pages[first]
        );
        assert!(
            pages[last].contains("[2] Last note text"),
            "{:?}",
            pages[last]
        );
        assert!(!pages[first].contains("Last note text"));
        assert!(!pages[last].contains("First note text"));
        for (index, page) in pages.iter().enumerate() {
            assert!(page.contains(&format!("Page {} of {}", index + 1, pages.len())));
        }

        let item = workspace.project.get_mut(id).unwrap();
        let mut rich = scribbler::rich_text::RichText::default();
        let anchor = "First anchor";
        let start = item.text.find(anchor).unwrap();
        let body = format!(
            "Oversized note starts.\n{}Oversized note ends.",
            "Continuation words.\n".repeat(120)
        );
        rich.add_annotation(
            &item.text,
            start..start + anchor.len(),
            AnnotationKind::Footnote,
            &body,
        )
        .unwrap();
        item.rich_text = Some(rich);
        let pages = read_pages(&workspace);
        let first = pages
            .iter()
            .position(|page| page.contains("First anchor1"))
            .unwrap();
        assert!(pages[first].contains("[1] Oversized note starts."));
        assert!(
            pages[first + 1..]
                .iter()
                .any(|page| page.contains("Oversized note ends."))
        );
        let joined = pages.join("\n");
        assert_eq!(joined.matches("Continuation words.").count(), 120);
        assert_eq!(joined.matches("Spaced body line.").count(), 95);
        assert!(joined.contains("End prose."));
    }

    #[test]
    fn compile_a07_plain_text_footnotes_follow_transformed_body_anchors() {
        use scribbler::rich_text::AnnotationKind;

        let mut workspace = Workspace::blank();
        workspace.compile_settings.format = CompileFormat::PlainText;
        workspace.compile_settings.replacements.push(Replacement {
            find: "α".into(),
            replace: "longer emoji 🦉".into(),
            ..Replacement::default()
        });
        let first_id = workspace.selected.unwrap();
        let first = workspace.project.get_mut(first_id).unwrap();
        first.text = "α anchor tail".into();
        let mark = first.text.find("anchor").unwrap();
        first
            .rich_text
            .get_or_insert_with(Default::default)
            .add_annotation(
                &first.text,
                mark..mark + "anchor".len(),
                AnnotationKind::Footnote,
                "First note",
            )
            .unwrap();
        let mut second = Item::new("Second", Kind::Text);
        second.text = "<$title> after".into();
        second
            .rich_text
            .get_or_insert_with(Default::default)
            .add_annotation(
                &second.text,
                0.."<$title>".len(),
                AnnotationKind::Footnote,
                "Second note",
            )
            .unwrap();
        let second_id = second.id;
        workspace
            .project
            .add_relative(second, Some(first_id))
            .unwrap();
        let output = std::env::temp_dir().join(format!("scribbler-endnotes-{}.txt", Uuid::new_v4()));
        let ids = [first_id, second_id];
        workspace.compile_to(&ids, &output).unwrap();
        assert_eq!(
            fs::read_to_string(&output).unwrap(),
            "longer emoji 🦉 anchor[1] tail\nSecond[2] after\n[1] First note\n[2] Second note"
        );
        workspace.compile_settings.omit_footnotes = true;
        workspace.compile_to(&ids, &output).unwrap();
        assert_eq!(
            fs::read_to_string(&output).unwrap(),
            "longer emoji 🦉 anchor tail\nSecond after"
        );
        fs::remove_file(output).unwrap();
    }

    #[test]
    fn compile_a08_plain_text_endnotes_support_placement_and_inline_wrappers() {
        use scribbler::rich_text::AnnotationKind;

        let mut workspace = Workspace::blank();
        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::PlainText;
        settings.plain_text_notes.period_numbering = true;
        settings.plain_text_notes.separator = true;
        let first_id = workspace.selected.unwrap();
        let first = workspace.project.get_mut(first_id).unwrap();
        first.text = r"<$n> Alpha \<$--ENDNOTES-->".into();
        let start = first.text.find("Alpha").unwrap();
        first
            .rich_text
            .get_or_insert_with(Default::default)
            .add_annotation(
                &first.text,
                start..start + "Alpha".len(),
                AnnotationKind::Footnote,
                "First\r\nContinued",
            )
            .unwrap();
        let mut marker = Item::new("Note placement", Kind::Text);
        marker.text = "<$--ENDNOTES-->".into();
        let marker_id = marker.id;
        workspace
            .project
            .add_relative(marker, Some(first_id))
            .unwrap();
        let mut last = Item::new("Last", Kind::Text);
        last.text = "<$n> Omega".into();
        let start = last.text.find("Omega").unwrap();
        last.rich_text
            .get_or_insert_with(Default::default)
            .add_annotation(
                &last.text,
                start..start + "Omega".len(),
                AnnotationKind::Footnote,
                "Last",
            )
            .unwrap();
        let last_id = last.id;
        workspace
            .project
            .add_relative(last, Some(marker_id))
            .unwrap();
        let ids = [first_id, marker_id, last_id];
        let output =
            std::env::temp_dir().join(format!("scribbler-note-placement-{}.txt", Uuid::new_v4()));
        workspace.compile_to(&ids, &output).unwrap();
        assert_eq!(
            fs::read_to_string(&output).unwrap(),
            "1 Alpha[1] <$--ENDNOTES-->
--------

1. First\r\nContinued
2. Last
2 Omega[2]"
        );

        let options = &mut workspace.compile_settings.plain_text_notes;
        options.inline = true;
        options.prefix = "{{".into();
        options.suffix = "}}".into();
        options.paragraph_prefix = "<p>".into();
        options.paragraph_suffix = "</p>".into();
        workspace
            .compile_settings
            .save_new_format("Inline notes")
            .unwrap();
        workspace.compile_settings.plain_text_notes = Default::default();
        assert!(
            workspace
                .compile_settings
                .apply_saved_format("Inline notes")
        );
        workspace.compile_to(&ids, &output).unwrap();
        assert_eq!(
            fs::read_to_string(&output).unwrap(),
            "1 Alpha{{<p>First</p>
<p>Continued</p>}} <$--ENDNOTES-->

2 Omega{{<p>Last</p>}}"
        );
        fs::remove_file(output).unwrap();
    }

    #[test]
    fn compile_statistics_a14_counts_annotations_independently_of_presentation() {
        use scribbler::rich_text::AnnotationKind;

        let mut workspace = Workspace::blank();
        workspace.compile_settings.format = CompileFormat::PlainText;
        let body = workspace.selected.unwrap();
        let item = workspace.project.get_mut(body).unwrap();
        item.text = "Alpha bravo".into();
        let rich_text = item.rich_text.get_or_insert_with(Default::default);
        rich_text
            .add_annotation(&item.text, 0..5, AnnotationKind::Footnote, "One two three")
            .unwrap();
        rich_text
            .add_annotation(
                &item.text,
                6..11,
                AnnotationKind::Comment,
                "Four five six seven",
            )
            .unwrap();
        let research = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        let mut folder = Item::new("Front", Kind::Folder);
        let mut preface = Item::new("Preface", Kind::Text);
        preface.text = "<$wc>|<$cc>".into();
        folder.children.push(preface);
        workspace.compile_settings.front = Some(folder.id);
        assert!(workspace.project.insert(folder, research, None));

        let output =
            std::env::temp_dir().join(format!("scribbler-note-statistics-{}.txt", Uuid::new_v4()));
        for (footnotes, comments, words, chars) in [
            (true, false, 5, 24),
            (false, false, 2, 11),
            (true, true, 9, 43),
        ] {
            workspace.compile_settings.statistics_options.footnotes = footnotes;
            workspace.compile_settings.statistics_options.comments = comments;
            workspace.compile_to(&[body], &output).unwrap();
            assert_eq!(
                fs::read_to_string(&output).unwrap(),
                format!("{words}|{chars}\nAlpha[1] bravo [Four five six seven]\n[1] One two three")
            );
        }
        workspace
            .compile_settings
            .save_new_format("Annotations")
            .unwrap();
        workspace.compile_settings.omit_comments = true;
        let encoded = serde_json::to_string(&workspace.compile_settings).unwrap();
        let mut decoded: CompileSettings = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.omit_comments);
        decoded.statistics_options.comments = false;
        assert!(decoded.apply_saved_format("Annotations"));
        assert!(decoded.statistics_options.comments);
        workspace.compile_to(&[body], &output).unwrap();
        assert_eq!(
            fs::read_to_string(&output).unwrap(),
            "5|24\nAlpha[1] bravo\n[1] One two three"
        );
        fs::remove_file(output).unwrap();
    }

    #[test]
    fn compile_statistics_count_front_and_back_matter_independently() {
        let mut workspace = Workspace::blank();
        let body = workspace.selected.unwrap();
        workspace.project.get_mut(body).unwrap().text = "<$wc> One".into();
        let research = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        for (front, text) in [(true, "Two three"), (false, "Four five six")] {
            let mut folder = Item::new("Matter", Kind::Folder);
            let mut item = Item::new("Matter text", Kind::Text);
            item.text = text.into();
            folder.children.push(item);
            let id = folder.id;
            assert!(workspace.project.insert(folder, research, None));
            if front {
                workspace.compile_settings.front = Some(id);
            } else {
                workspace.compile_settings.back = Some(id);
            }
        }

        workspace.compile_settings.format = CompileFormat::PlainText;
        for (front, back, total) in [
            (false, false, 1),
            (true, false, 3),
            (false, true, 4),
            (true, true, 6),
        ] {
            workspace
                .compile_settings
                .statistics_options
                .include_front_matter = front;
            workspace
                .compile_settings
                .statistics_options
                .include_back_matter = back;
            let sections = workspace.compile_sections(&[body]);
            assert_eq!(
                sections,
                ["Two three", &format!("{total} One"), "Four five six"]
            );
        }
    }

    #[test]
    fn compile_statistics_a09_excludes_notes_without_removing_them_from_output() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let document = workspace.project.get_mut(id).unwrap();
        document.text = "Two words".into();
        document.notes = Some("Three more words (<$wc>|<$cc>)".into());
        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::PlainText;
        settings
            .section_layouts
            .insert(id, SectionLayout::TextAndNotes);
        assert!(workspace.compile_sections(&[id])[0].starts_with("Notes\nThree more words"));
        let settings = &mut workspace.compile_settings;
        settings.suppress_section_subtitles = true;
        settings.notes_after_text = true;
        assert_eq!(
            workspace.compile_sections(&[id]),
            ["Two words\n\nThree more words (5|31)"]
        );

        let settings = &mut workspace.compile_settings;
        settings.statistics_options.notes = false;
        settings.statistics_options.omit_spaces = true;
        settings.save_new_format("Main text count").unwrap();
        settings.statistics_options = Default::default();
        settings.notes_after_text = false;
        settings.suppress_section_subtitles = false;
        assert!(settings.apply_saved_format("Main text count"));
        let expected = "Two words\n\nThree more words (2|8)";
        assert_eq!(workspace.compile_sections(&[id]), [expected]);

        workspace.compile_settings.format = CompileFormat::Ebook;
        let path = std::env::temp_dir().join(format!("scribbler-notes-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&[id], &path).unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        fs::remove_file(path).unwrap();
        assert!(chapter.status.success());
        let chapter = String::from_utf8(chapter.stdout).unwrap();
        assert!(chapter.contains("Two words"));
        assert!(chapter.contains("Three more words (2|8)"));
    }

    #[test]
    fn compile_statistics_a12_counts_synopsis_independently_of_notes_and_body() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let document = workspace.project.get_mut(id).unwrap();
        document.text = "Body".into();
        document.notes = Some("Document notes".into());
        document.synopsis = Some("A short synopsis <$wc>".into());

        let plain_path =
            std::env::temp_dir().join(format!("scribbler-synopsis-{}.txt", Uuid::new_v4()));
        let ebook_path = plain_path.with_extension("epub");
        for (main_text, notes, synopsis, total) in [
            (true, true, true, 6),
            (true, false, false, 1),
            (false, true, false, 2),
            (false, false, true, 3),
        ] {
            let settings = &mut workspace.compile_settings;
            settings.format = CompileFormat::PlainText;
            settings.suppress_section_subtitles = true;
            settings
                .section_layouts
                .insert(id, SectionLayout::SynopsisTextAndNotes);
            settings.statistics_options.main_text = main_text;
            settings.statistics_options.notes = notes;
            settings.statistics_options.synopsis = synopsis;

            workspace.compile_to(&[id], &plain_path).unwrap();
            assert_eq!(
                fs::read_to_string(&plain_path).unwrap(),
                format!("A short synopsis {total}\n\nDocument notes\n\nBody")
            );

            workspace.compile_settings.format = CompileFormat::Ebook;
            workspace.compile_to(&[id], &ebook_path).unwrap();
            let chapter = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&ebook_path)
                .arg("EPUB/chapter-1.xhtml")
                .output()
                .unwrap();
            assert!(chapter.status.success());
            let chapter = String::from_utf8(chapter.stdout).unwrap();
            let synopsis = chapter.find(&format!("A short synopsis {total}")).unwrap();
            let notes = chapter.find("Document notes").unwrap();
            let body = chapter.find(">Body</p>").unwrap();
            assert!(synopsis < notes && notes < body);
        }
        fs::remove_file(plain_path).unwrap();
        fs::remove_file(ebook_path).unwrap();

        let settings = &mut workspace.compile_settings;
        settings.format = CompileFormat::PlainText;
        settings.suppress_section_subtitles = false;
        settings.notes_after_text = true;
        settings.save_new_format("Synopsis count").unwrap();

        let mut settings: CompileSettings =
            serde_json::from_slice(&serde_json::to_vec(settings).unwrap()).unwrap();
        settings.statistics_options = Default::default();
        assert!(settings.apply_saved_format("Synopsis count"));
        assert!(!settings.statistics_options.main_text);
        assert!(!settings.statistics_options.notes);
        assert!(settings.statistics_options.synopsis);
        assert_eq!(
            settings.section_layouts.get(&id),
            Some(&SectionLayout::SynopsisTextAndNotes)
        );

        workspace.compile_settings = settings;
        assert_eq!(
            workspace.compile_sections(&[id]),
            ["Synopsis\nA short synopsis 4\n\nBody\n\nNotes\nDocument notes"]
        );

        let previous_settings: CompileSettings =
            serde_json::from_str(r#"{"statistics_options":{"main_text":true,"notes":false}}"#)
                .unwrap();
        assert!(previous_settings.statistics_options.synopsis);
        assert!(!previous_settings.statistics_options.notes);
    }

    #[test]
    fn compile_binder_includes_resolve_document_variables_and_preserve_the_source() {
        use scribbler::metadata::{FieldDefinition, FieldKind, FieldValue};
        let mut workspace = Workspace::blank();
        let selected = workspace.selected.unwrap();
        let field = FieldDefinition::new("Epigraph", FieldKind::Text);
        let item = workspace.project.get_mut(selected).unwrap();
        let original = r"<$INCLUDE:<$custom:Epigraph>> | <$include:Sea Note> | <$include:sea note> | \<$include:Sea Note> | <$include:/tmp/unavailable.txt>";
        item.text = original.into();
        item.metadata
            .set(&field, Some(FieldValue::Text("Sea Note".into())));
        workspace.project.metadata.fields.push(field);
        let research = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        for text in ["The & tide returns.\nNext line.", "Duplicate text."] {
            let mut note = Item::new("Sea Note", Kind::Text);
            note.included = false;
            note.text = text.into();
            assert!(workspace.project.insert(note, research, None));
        }

        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::PlainText;
        assert_eq!(
            workspace.compile_sections(&[selected]),
            [
                "The & tide returns.\nNext line. | <$include:Sea Note> | <$include:sea note> | <$include:Sea Note> | <$include:/tmp/unavailable.txt>"
            ]
        );
        assert_eq!(workspace.project.get(selected).unwrap().text, original);

        workspace.compile_settings.format = CompileFormat::Ebook;
        let path = std::env::temp_dir().join(format!("scribbler-include-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&[selected], &path).unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        fs::remove_file(path).unwrap();
        assert!(chapter.status.success());
        let chapter = String::from_utf8(chapter.stdout).unwrap();
        assert_eq!(chapter.matches("The &amp; tide returns.").count(), 1);
        assert!(!chapter.contains("Duplicate text."));
    }

    #[test]
    fn compile_include_matches_title_case_and_quotes_in_depth_first_order() {
        let mut workspace = Workspace::blank();
        let selected = workspace.selected.unwrap();
        let research = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .id;
        for (branch, title, text) in [
            ("First", "Éditor’s “Note”", "first"),
            ("Second", r#"éditor's "note""#, "second"),
        ] {
            let mut folder = Item::new(branch, Kind::Folder);
            let mut source = Item::new(title, Kind::Text);
            source.text = text.into();
            folder.children.push(source);
            assert!(workspace.project.insert(folder, research, None));
        }
        workspace.compile_settings.format = CompileFormat::PlainText;

        for marker in [
            "<$include:Éditor’s “Note”>",
            "<$include:éditor’s “note”>",
            "<$include:Éditor's “Note”>",
            r#"<$include:Éditor’s "Note">"#,
            r#"<$include:éditor's "note">"#,
            "<$InClUdE:Éditor’s “Note”>",
        ] {
            workspace.project.get_mut(selected).unwrap().text = marker.into();
            assert_eq!(
                workspace.compile_sections(&[selected]),
                ["first"],
                "{marker}"
            );
        }

        let escaped = r#"\<$INCLUDE:éditor's "note">"#;
        workspace.project.get_mut(selected).unwrap().text = escaped.into();
        assert_eq!(workspace.compile_sections(&[selected]), [&escaped[1..]]);
        assert_eq!(workspace.project.get(selected).unwrap().text, escaped);

        workspace
            .project
            .get_mut(research)
            .unwrap()
            .children
            .swap(0, 1);
        workspace.project.get_mut(selected).unwrap().text = "<$include:Éditor’s “Note”>".into();
        assert_eq!(workspace.compile_sections(&[selected]), ["second"]);
    }

    #[test]
    fn compile_include_resolves_nested_binder_and_local_file_sources_once_per_pass() {
        use scribbler::{organization::ReferenceTarget, rich_text::RichText};

        let directory = std::env::temp_dir().join(format!("scribbler-includes-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        fs::write(
            directory.join("Choice.txt"),
            "external café <$include:Nested>",
        )
        .unwrap();
        fs::write(directory.join("Linked space.txt"), "linked café").unwrap();
        fs::write(directory.join("Empty.txt"), "").unwrap();
        fs::write(directory.join("File’s “Quote”.txt"), "quoted file").unwrap();
        fs::write(directory.join("Invalid.txt"), [0xff]).unwrap();
        fs::write(directory.join("Unsupported.bin"), "wrong type").unwrap();

        let mut workspace = Workspace::blank();
        workspace.path = Some(directory.join("Novel.scribbler"));
        let first = workspace.selected.unwrap();
        let mut source = Item::new("Choice.txt", Kind::Text);
        source.text = "binder <$include:Nested>".into();
        let source = workspace.project.add_relative(source, Some(first)).unwrap();
        let mut nested = Item::new("Nested", Kind::Text);
        nested.text = "nested <$include:Choice.txt>".into();
        let nested = workspace
            .project
            .add_relative(nested, Some(source))
            .unwrap();
        let mut linked = Item::new("Original title", Kind::Text);
        linked.text = "linked Binder".into();
        let linked = workspace
            .project
            .add_relative(linked, Some(nested))
            .unwrap();
        workspace.project.get_mut(linked).unwrap().title = "Renamed title".into();

        let item = workspace.project.get_mut(first).unwrap();
        item.title = "Receiving".into();
        item.text = concat!(
            "<$include:Choice.txt> | <$include:Choice.txt> | <$include:Receiving> | ",
            "<$include> | raw <$include><$include:Linked space.txt> end | ",
            "encoded <$include><$include:Linked space.txt> end | <$include> | <$include:Empty.txt> | ",
            "<$include:File’s “Quote”.txt> | <$include:Invalid.txt> | <$include:Unsupported.bin> | <$include:Missing.txt>"
        )
        .into();
        let mut rich = RichText::default();
        let raw_file_url = format!("file://{}/Linked space.txt", directory.display());
        let encoded_file_url = format!("file://{}/Linked%20space.txt", directory.display());
        for ((start, marker), target) in item.text.match_indices("<$include>").zip([
            ReferenceTarget::Item(linked),
            ReferenceTarget::External(raw_file_url),
            ReferenceTarget::External(encoded_file_url),
            ReferenceTarget::External("https://example.test/source.txt".into()),
        ]) {
            assert!(rich.set_link(&item.text, start..start + marker.len(), target));
        }
        rich.validate_ranges(&item.text);
        item.rich_text = Some(rich);
        workspace.compile_settings.format = CompileFormat::PlainText;

        let output = directory.join("output.txt");
        workspace.compile_to(&[first], &output).unwrap();
        let compiled = fs::read_to_string(&output).unwrap();
        let file = fs::read_to_string(directory.join("Choice.txt")).unwrap();
        fs::remove_dir_all(directory).unwrap();
        assert_eq!(
            compiled,
            concat!(
                "binder nested external café <$include:Nested> | external café <$include:Nested> | ",
                "<$include:Receiving> | linked Binder | raw <$include>linked café end | ",
                "encoded <$include>linked café end | <$include> |  | ",
                "quoted file | <$include:Invalid.txt> | <$include:Unsupported.bin> | <$include:Missing.txt>"
            )
        );
        assert_eq!(file, "external café <$include:Nested>");
        assert!(
            workspace
                .project
                .get(first)
                .unwrap()
                .text
                .starts_with("<$include:Choice.txt>")
        );
    }

    #[test]
    fn compile_include_stops_at_invalid_utf8_only_in_current_plain_text_pass() {
        let directory = std::env::temp_dir().join(format!("scribbler-includes-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("Control.txt"), "café").unwrap();
        fs::write(directory.join("Invalid.txt"), [0xff]).unwrap();
        fs::write(directory.join("Unsupported.bin"), "ignored").unwrap();

        let mut workspace = Workspace::blank();
        workspace.path = Some(directory.join("Novel.scribbler"));
        workspace.compile_settings.format = CompileFormat::PlainText;
        let draft = workspace.draft_scope().unwrap().id;
        let mut ids = Vec::new();
        for (title, body) in [
            (
                "Invalid",
                "<$include:Control.txt>|<$include:Invalid.txt>|<$include:Control.txt>",
            ),
            ("Fresh", "<$include:Control.txt>"),
            (
                "Missing",
                "<$include:Control.txt>|<$include:Missing.txt>|<$include:Control.txt>",
            ),
            (
                "Unsupported",
                "<$include:Control.txt>|<$include:Unsupported.bin>|<$include:Control.txt>",
            ),
        ] {
            let mut item = Item::new(title, Kind::Text);
            item.text = body.into();
            ids.push(item.id);
            assert!(workspace.project.insert(item, draft, None));
        }

        let output = directory.join("output.txt");
        workspace.compile_to(&ids, &output).unwrap();
        let plain = fs::read_to_string(output).unwrap();
        workspace.compile_settings.format = CompileFormat::Markdown;
        workspace
            .compile_settings
            .markdown_project_metadata
            .0
            .clear();
        let output = directory.join("output.md");
        workspace.compile_to(&ids, &output).unwrap();
        let markdown = fs::read_to_string(output).unwrap();
        fs::remove_dir_all(directory).unwrap();
        assert_eq!(
            plain,
            "café|<$include:Invalid.txt>|<$include:Control.txt>\n\ncafé\n\ncafé|<$include:Missing.txt>|café\n\ncafé|<$include:Unsupported.bin>|café"
        );
        assert_eq!(
            markdown,
            "café|<$include:Invalid.txt>|café\n\ncafé\n\ncafé|<$include:Missing.txt>|café\n\ncafé|<$include:Unsupported.bin>|café"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_include_rtf_preserves_source_paragraph_styles_after_the_inline_join() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use scribbler::{
            interchange::decode_rtf_text,
            rich_text::{IMAGE_MARKER, ImageSource, ParagraphAlignment, ParagraphFormat},
        };
        use std::{fmt::Write as _, io::Cursor};

        let directory = std::env::temp_dir().join(format!("scribbler-includes-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let source = br"{\rtf1\ansi{\fonttbl{\f0 Times New Roman;}}\f0\pard\qc\li240\sa240\fs28 {\b SourceOne}\par\pard\qr\li480\sa60\fs26 {\i SourceTwo} {\ul Emphasis}}";
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut external = std::str::from_utf8(&source[..source.len() - 1])
            .unwrap()
            .to_owned();
        external.push_str(r"{\pict\pngblip\picw1\pich1 ");
        for byte in png.get_ref() {
            write!(external, "{byte:02x}").unwrap();
        }
        external.push_str("}}");
        fs::write(directory.join("Source.rtf"), external).unwrap();
        let receive = |body: &str| {
            decode_rtf_text(
                format!(
                    r"{{\rtf1\ansi{{\fonttbl{{\f0 Helvetica;}}}}\f0\fs22\pard\ql\li720 {body}}}"
                )
                .as_bytes(),
            )
            .unwrap()
        };

        let mut workspace = Workspace::blank();
        workspace.path = Some(directory.join("Novel.scribbler"));
        workspace.compile_settings.format = CompileFormat::Rtf;
        let draft = workspace.draft_scope().unwrap().id;
        let mut binder = Item::new("Binder Source", Kind::Text);
        (binder.text, binder.rich_text) = decode_rtf_text(source).unwrap();
        binder.rich_text =
            serde_json::from_str(&serde_json::to_string(&binder.rich_text).unwrap()).unwrap();
        let mut control = Item::new("Direct Control", Kind::Text);
        control.text.clone_from(&binder.text);
        control.rich_text.clone_from(&binder.rich_text);
        let end = control.text.len();
        control
            .rich_text
            .as_mut()
            .unwrap()
            .insert_image(
                &mut control.text,
                end,
                "Test PNG".into(),
                ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
            )
            .unwrap();
        let control_id = control.id;
        assert!(workspace.project.insert(binder, draft, None));
        let mut ids = Vec::new();
        for name in ["Binder Source", "Source.rtf"] {
            for body in [
                format!("Prefix <$include:{name}> Suffix"),
                format!(r"Before\par <$include:{name}>\par After"),
            ] {
                let mut receiver = Item::new("Receiver", Kind::Text);
                (receiver.text, receiver.rich_text) = receive(body.as_str());
                ids.push(receiver.id);
                assert!(workspace.project.insert(receiver, draft, None));
            }
        }
        assert!(workspace.project.insert(control, draft, None));
        ids.push(control_id);
        let output = directory.join("output.rtf");
        workspace.compile_to(&ids, &output).unwrap();
        let rtf = fs::read_to_string(output).unwrap();
        let (compiled, rich) = decode_rtf_text(rtf.as_bytes()).unwrap();
        fs::remove_dir_all(directory).unwrap();
        assert_eq!(rtf.matches(r"{\f1\fnil Helvetica;}").count(), 1);
        assert!(rtf.contains(
            r"\pgnstart1{\footer\pard\plain\qc\f1\fs24 {\field{\*\fldinst PAGE}{\fldrslt 1}}}"
        ));
        assert!(!rtf.contains(r"{\header"));
        assert_eq!(rtf.matches(r"\pngblip").count(), 1);
        assert_eq!(rtf.matches(r"\pard\qc\li240\fi0\sb0\sa240 ").count(), 3);
        assert_eq!(rtf.matches(r"\pard\qr\li480\fi0\sb0\sa60 ").count(), 5);
        let rich = rich.unwrap();
        let style = |alignment, inset, spacing| ParagraphFormat {
            alignment,
            left_inset_twips: inset,
            space_after_twips: spacing,
            ..ParagraphFormat::default()
        };
        let left = style(ParagraphAlignment::Left, 720, 0);
        let center = style(ParagraphAlignment::Center, 240, 240);
        let right = style(ParagraphAlignment::Right, 480, 60);
        let right_separator = style(ParagraphAlignment::Right, 480, 0);
        let paired = [
            ("Prefix SourceOne", left.clone()),
            ("SourceTwo Emphasis Suffix", right.clone()),
            ("", right_separator),
            ("Before", left.clone()),
            ("SourceOne", center.clone()),
            ("SourceTwo Emphasis", right.clone()),
            ("After", left.clone()),
            ("", left.clone()),
        ];
        let expected = paired
            .iter()
            .cloned()
            .chain(paired.iter().cloned())
            .chain([
                ("SourceOne", center.clone()),
                ("SourceTwo Emphasis", right.clone()),
            ])
            .collect::<Vec<_>>();
        assert!(compiled.starts_with("Prefix SourceOne"));
        assert!(
            compiled
                .trim_end_matches('\n')
                .trim_end_matches(IMAGE_MARKER)
                .ends_with("SourceTwo Emphasis"),
            "{compiled:?}"
        );
        assert_eq!(compiled.lines().filter(|line| line.is_empty()).count(), 4);
        for style in [
            r"\pard\qr\li480\fi0\sb0\sa0 ",
            r"\pard\ql\li720\fi0\sb0\sa0 ",
        ] {
            let separator = format!("{style}\\par\n\\pard\\plain");
            assert_eq!(rtf.matches(&separator).count(), 2);
        }
        let actual = rich
            .paragraph_styles()
            .iter()
            .map(|style| {
                (
                    compiled[style.start..]
                        .lines()
                        .next()
                        .unwrap()
                        .trim_end_matches(IMAGE_MARKER),
                    style.format.clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        for (word, check) in [("SourceOne", 0), ("SourceTwo", 1), ("Emphasis", 2)] {
            let matches = compiled.match_indices(word).collect::<Vec<_>>();
            assert_eq!(matches.len(), 5);
            for (offset, _) in matches {
                let format = rich.format_at(offset);
                assert!([format.bold, format.italic, format.underline][check]);
            }
        }

        for (word, family, half_points, count) in [
            ("SourceOne", "Times New Roman", 28, 5),
            ("SourceTwo", "Times New Roman", 26, 5),
            ("Emphasis", "Times New Roman", 26, 5),
            ("Prefix", "Helvetica", 22, 2),
            ("Suffix", "Helvetica", 22, 2),
            ("Before", "Helvetica", 22, 2),
            ("After", "Helvetica", 22, 2),
        ] {
            let matches = compiled.match_indices(word).collect::<Vec<_>>();
            assert_eq!(matches.len(), count);
            for (offset, _) in matches {
                let span = rich
                    .fonts()
                    .iter()
                    .find(|span| span.range.contains(&offset))
                    .unwrap();
                assert_eq!(
                    (span.format.family.as_str(), span.format.half_points),
                    (family, half_points),
                    "{word}"
                );
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compile_include_preserves_binder_rtf_and_destination_plain_text_emphasis() {
        use scribbler::rich_text::{FormatChange, RichText};

        let directory = std::env::temp_dir().join(format!("scribbler-includes-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        fs::write(
            directory.join("Styled.rtf"),
            br"{\rtf1\ansi{\fonttbl{\f0 Helvetica;}}\f0 {\b RtfBold} {\i RtfItalic} plain\par <$include:Binder>}",
        )
        .unwrap();
        fs::write(directory.join("Plain.txt"), "DestinationItalic").unwrap();

        let mut workspace = Workspace::blank();
        workspace.path = Some(directory.join("Novel.scribbler"));
        let first = workspace.selected.unwrap();
        let mut source = Item::new("Binder", Kind::Text);
        source.text = "BinderBold plain".into();
        let mut rich = RichText::default();
        assert!(rich.apply(
            &source.text,
            0.."BinderBold".len(),
            FormatChange::Bold(true)
        ));
        source.rich_text = Some(rich);
        workspace.project.add_relative(source, Some(first)).unwrap();

        let item = workspace.project.get_mut(first).unwrap();
        item.text =
            "before <$include:Binder> after\n<$include:Styled.rtf>\n<$include:Plain.txt>".into();
        let mut rich = RichText::default();
        let start = item.text.find("<$include:Plain.txt>").unwrap();
        assert!(rich.apply(
            &item.text,
            start..item.text.len(),
            FormatChange::Italic(true)
        ));
        item.rich_text = Some(rich);
        workspace.compile_settings.format = CompileFormat::Rtf;
        let output = directory.join("output.rtf");
        workspace.compile_to(&[first], &output).unwrap();
        let bytes = fs::read(output).unwrap();
        let (compiled, formatting) = scribbler::interchange::decode_rtf_text(&bytes).unwrap();
        let formatting = formatting.unwrap();
        assert!(compiled.contains("before BinderBold plain after"));
        assert!(compiled.contains("RtfBold RtfItalic plain\n<$include:Binder>"));
        for word in ["BinderBold", "RtfBold"] {
            assert!(
                formatting.format_at(compiled.find(word).unwrap()).bold,
                "{word}"
            );
        }
        for word in ["RtfItalic", "DestinationItalic"] {
            assert!(
                formatting.format_at(compiled.find(word).unwrap()).italic,
                "{word}"
            );
        }
        assert!(!formatting.format_at(compiled.find("after").unwrap()).bold);

        workspace.compile_settings.format = CompileFormat::Ebook;
        let epub = directory.join("output.epub");
        workspace.compile_to(&[first], &epub).unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(epub)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        fs::remove_dir_all(directory).unwrap();
        assert!(chapter.status.success());
        let html = String::from_utf8(chapter.stdout).unwrap();
        assert!(html.contains("<strong>RtfBold</strong> <em>RtfItalic</em> plain"));
    }

    #[test]
    fn compile_epub_keeps_include_emphasis_across_paragraphs_and_anchors() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use scribbler::{
            organization::ReferenceTarget,
            rich_text::{AnnotationKind, FormatChange, ImageSource, RichText},
        };
        use std::io::Cursor;

        let directory = std::env::temp_dir().join(format!("scribbler-epub-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("Plain.txt"), "héllo & goodbye").unwrap();
        let mut workspace = Workspace::blank();
        workspace.path = Some(directory.join("Novel.scribbler"));
        let id = workspace.selected.unwrap();

        let mut source = Item::new("Rich", Kind::Text);
        source.text = "Bold café\r\nBoth & more".into();
        let mut rich = RichText::default();
        assert!(rich.apply(&source.text, 0..source.text.len(), FormatChange::Bold(true)));
        let both = source.text.find("Both").unwrap();
        assert!(rich.apply(
            &source.text,
            both..source.text.len(),
            FormatChange::Italic(true)
        ));
        source.rich_text = Some(rich);
        workspace.project.add_relative(source, Some(id)).unwrap();

        let item = workspace.project.get_mut(id).unwrap();
        item.synopsis = Some("Preface".into());
        item.text = "intro\nleading <$include:Rich> tail.\n<$include:Plain.txt>".into();
        let mut rich = RichText::default();
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        rich.insert_image(
            &mut item.text,
            "intro\n".len(),
            "An image".into(),
            ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
        )
        .unwrap();
        let start = item.text.find("leading").unwrap();
        let end = item.text.find(" tail.").unwrap();
        assert!(rich.set_link(
            &item.text,
            start..end,
            ReferenceTarget::External("https://example.test".into()),
        ));
        let start = item.text.find("tail.").unwrap();
        assert!(
            rich.add_annotation(
                &item.text,
                start..start + "tail.".len(),
                AnnotationKind::Footnote,
                "A note",
            )
            .is_some()
        );
        let start = item.text.find("<$include:Plain.txt>").unwrap();
        assert!(rich.apply(
            &item.text,
            start..item.text.len(),
            FormatChange::Italic(true)
        ));
        assert!(rich.apply(&item.text, 0.."intro".len(), FormatChange::Bold(true)));
        item.rich_text = Some(rich);

        workspace.compile_settings.format = CompileFormat::Ebook;
        workspace
            .compile_settings
            .section_layouts
            .insert(id, SectionLayout::SynopsisAndText);
        let output = directory.join("output.epub");
        workspace.compile_to(&[id], &output).unwrap();
        let chapter = std::process::Command::new("/usr/bin/unzip")
            .args(["-p"])
            .arg(output)
            .arg("EPUB/chapter-1.xhtml")
            .output()
            .unwrap();
        fs::remove_dir_all(directory).unwrap();
        assert!(chapter.status.success());
        let xml = String::from_utf8(chapter.stdout).unwrap();
        roxmltree::Document::parse(&xml).unwrap();
        assert!(xml.contains("<p>Preface</p>"));
        assert!(xml.contains("<p><strong>intro</strong></p>"));
        assert!(xml.contains(r#"alt="An image"/></p>"#));
        assert!(xml.contains(
            r#"<p><a href="https://example.test">leading <strong>Bold café</strong></a></p>"#
        ));
        assert!(xml.contains(r#"<p><a href="https://example.test"><strong><em>Both &amp; more</em></strong></a> tail.<sup>"#));
        assert!(xml.contains("<p><em>héllo &amp; goodbye</em></p>"));
    }

    #[test]
    fn compile_epub_applies_section_layout_without_removing_navigation() {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        let first_item = workspace.project.get_mut(first).unwrap();
        first_item.title = "Hidden heading".into();
        first_item.text = "Chapter paragraph.".into();
        let section = scribbler::metadata::Choice::new("Body only");
        first_item.metadata.section = Some(section.id);
        let section_id = section.id;
        workspace.project.metadata.sections.push(section);
        let mut second = Item::new("Visible heading", Kind::Text);
        second.text = "Second paragraph.".into();
        let second_id = second.id;
        workspace.project.add_relative(second, Some(first)).unwrap();

        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::Ebook;
        workspace
            .compile_settings
            .section_type_layouts
            .insert(section_id, SectionLayout::Text);
        let path = std::env::temp_dir().join(format!("scribbler-layout-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&[first, second_id], &path).unwrap();
        let read = |member: &str| {
            let out = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(member)
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        let first_chapter = read("EPUB/chapter-1.xhtml");
        let second_chapter = read("EPUB/chapter-2.xhtml");
        let navigation = read("EPUB/contents.xhtml");
        fs::remove_file(path).unwrap();
        assert!(first_chapter.contains("<p>Chapter paragraph.</p>"));
        assert!(!first_chapter.contains("<h1>"));
        assert!(second_chapter.contains("<h1>Visible heading</h1>"));
        assert!(navigation.contains("Hidden heading"));
    }

    #[test]
    fn compile_epub_keeps_an_image_after_longer_unicode_replacement() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use scribbler::rich_text::{ImageSource, RichText};
        use std::io::Cursor;

        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let item = workspace.project.get_mut(id).unwrap();
        item.text = "α\nlast paragraph".into();
        let mut rich = RichText::default();
        rich.insert_image(
            &mut item.text,
            "α\n".len(),
            "Sun & Moon".into(),
            ImageSource::Embedded(STANDARD.encode(png.get_ref()).into()),
        )
        .unwrap();
        item.rich_text = Some(rich);

        workspace.open_compile();
        workspace.compile_settings.format = CompileFormat::Ebook;
        workspace.compile_settings.replacements.push(Replacement {
            find: "α".into(),
            replace: "A longer 😀 paragraph".into(),
            ..Replacement::default()
        });
        let path =
            std::env::temp_dir().join(format!("scribbler-illustrated-{}.epub", Uuid::new_v4()));
        workspace.compile_to(&[id], &path).unwrap();
        let member = |name: &str| {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg(name)
                .output()
                .unwrap();
            assert!(output.status.success());
            output.stdout
        };
        let body = String::from_utf8(member("EPUB/chapter-1.xhtml")).unwrap();
        let paragraph = body.find("A longer 😀 paragraph").unwrap();
        let image = body.find(r#"alt="Sun &amp; Moon""#).unwrap();
        let last = body.find("last paragraph").unwrap();
        assert!(paragraph < image && image < last);
        assert_eq!(member("EPUB/image-1-1.png"), png.into_inner());
        assert!(!body.contains(scribbler::rich_text::IMAGE_MARKER));
        fs::remove_file(path).unwrap();
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn compile_docx_external_include_preserves_native_paragraph_geometry() {
        use scribbler::interchange::decode_rtf_text;

        let directory =
            std::env::temp_dir().join(format!("scribbler-docx-include-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let document =
            |body: &str| format!(r"{{\rtf1\ansi{{\fonttbl{{\f0 Helvetica;}}}}\f0\fs22 {body}}}");
        fs::write(
            directory.join("Source.rtf"),
            document(r"\pard\qc\li240\sa240 SOURCE FIRST\par\pard\qr\li480\sa60 SOURCE SECOND"),
        )
        .unwrap();
        let mut workspace = Workspace::blank();
        workspace.path = Some(directory.join("Fixture.scribbler"));
        workspace.compile_settings.format = CompileFormat::Docx;
        let draft = workspace.draft_scope().unwrap().id;
        let mut ids = Vec::new();
        for source in [
            r"\pard\ql\li720 INLINE BEFORE [<$include:Source.rtf>] AFTER",
            r"\pard\ql\li720 STANDALONE BEFORE\par <$include:Source.rtf>\par STANDALONE AFTER",
            r"\pard\qc\li240\sa240 DIRECT FIRST\par\pard\qr\li480\sa60 DIRECT SECOND",
        ] {
            let mut item = Item::new("Unprinted title", Kind::Text);
            (item.text, item.rich_text) = decode_rtf_text(document(source).as_bytes()).unwrap();
            ids.push(item.id);
            assert!(workspace.project.insert(item, draft, None));
        }
        let output = directory.join("Output.docx");
        workspace.compile_to(&ids, &output).unwrap();
        let xml = std::process::Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&output)
            .arg("word/document.xml")
            .output()
            .unwrap();
        fs::remove_dir_all(directory).unwrap();
        assert!(xml.status.success());
        let xml = std::str::from_utf8(&xml.stdout).unwrap();
        let doc = roxmltree::Document::parse(xml).unwrap();
        let word = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let section = doc
            .descendants()
            .find(|node| node.has_tag_name("sectPr"))
            .unwrap();
        assert_eq!(
            section.parent().unwrap().last_element_child(),
            Some(section)
        );
        for (property, attributes) in [
            (
                "pgSz",
                &[("w", "12239"), ("h", "15840"), ("orient", "portrait")][..],
            ),
            (
                "pgMar",
                &[
                    ("top", "1439"),
                    ("right", "1439"),
                    ("bottom", "1439"),
                    ("left", "1439"),
                    ("header", "599"),
                    ("footer", "579"),
                    ("gutter", "0"),
                ][..],
            ),
            ("pgNumType", &[("start", "1")][..]),
        ] {
            let element = section
                .children()
                .find(|node| node.has_tag_name(property))
                .unwrap();
            for &(name, value) in attributes {
                assert_eq!(element.attribute((word, name)), Some(value));
            }
        }
        let paragraphs = doc
            .descendants()
            .filter(|node| node.has_tag_name("p"))
            .map(|p| {
                let text = p
                    .descendants()
                    .filter(|node| node.has_tag_name("t"))
                    .filter_map(|node| {
                        let run = node.parent().unwrap();
                        assert_eq!(
                            run.descendants()
                                .find(|node| node.has_tag_name("rFonts"))
                                .unwrap()
                                .attribute((word, "ascii")),
                            Some("Helvetica")
                        );
                        assert_eq!(
                            run.descendants()
                                .find(|node| node.has_tag_name("sz"))
                                .unwrap()
                                .attribute((word, "val")),
                            Some("22")
                        );
                        node.text()
                    })
                    .collect::<String>();
                let property = |tag, attr| {
                    p.descendants()
                        .find(|node| node.has_tag_name(tag))
                        .and_then(|node| node.attribute((word, attr)))
                };
                (
                    text,
                    property("jc", "val"),
                    property("ind", "left"),
                    property("spacing", "after"),
                )
            })
            .collect::<Vec<_>>();
        let expected = [
            ("INLINE BEFORE [SOURCE FIRST", "left", "720", None),
            ("SOURCE SECOND] AFTER", "right", "480", Some("60")),
            ("", "right", "480", None),
            ("STANDALONE BEFORE", "left", "720", None),
            ("SOURCE FIRST", "center", "240", Some("240")),
            ("SOURCE SECOND", "right", "480", Some("60")),
            ("STANDALONE AFTER", "left", "720", None),
            ("", "left", "720", None),
            ("DIRECT FIRST", "center", "240", Some("240")),
            ("DIRECT SECOND", "right", "480", Some("60")),
        ];
        assert_eq!(
            paragraphs,
            expected.map(|(text, alignment, inset, spacing)| (
                text.to_owned(),
                Some(alignment),
                Some(inset),
                spacing
            ))
        );
    }

    #[test]
    fn compile_rtf_and_docx_bookmarks_enclose_first_words_and_link_by_item_id() {
        use scribbler::{
            compile::SectionLayout,
            organization::ReferenceTarget,
            rich_text::{FormatChange, RichText},
        };

        let mut workspace = Workspace::blank();
        workspace.compile_settings.format = CompileFormat::Rtf;
        let draft = workspace.draft_scope().unwrap().id;
        let mut ids = Vec::new();
        for (title, body) in [
            (
                "Link Index",
                "JUMPS\nFIRST LINK / SECOND LINK / PUNCT LINK / EXCLUDED LINK",
            ),
            ("Same Title", "ALPHA, continuation"),
            ("Same Title", "   Beta-word!"),
            ("Same Title-1", "DELTA"),
            ("Été & Co. / Draft #42?", "((Gamma))"),
            ("2026 \"Quoted\" [Part-2]", "2026;"),
            ("Omitted", "Omitted body"),
        ] {
            let mut item = Item::new(title, Kind::Text);
            item.text = body.into();
            ids.push(item.id);
            assert!(workspace.project.insert(item, draft, None));
        }
        let target = workspace.project.get_mut(ids[1]).unwrap();
        assert!(
            target
                .rich_text
                .get_or_insert_with(RichText::default)
                .apply(&target.text, 0..5, FormatChange::Bold(true))
        );
        let index = workspace.project.get_mut(ids[0]).unwrap();
        let rich = index.rich_text.get_or_insert_with(RichText::default);
        for (label, target) in [
            ("FIRST LINK", ids[1]),
            ("SECOND LINK", ids[2]),
            ("PUNCT LINK", ids[4]),
            ("EXCLUDED LINK", ids[6]),
        ] {
            let start = index.text.find(label).unwrap();
            assert!(rich.set_link(
                &index.text,
                start..start + label.len(),
                ReferenceTarget::Item(target)
            ));
        }

        let path = std::env::temp_dir().join(format!("scribbler-rtf-bookmarks-{}", Uuid::new_v4()));
        workspace.compile_to(&ids[..6], &path).unwrap();
        let output = fs::read_to_string(&path).unwrap();
        let mut after = output.as_str();
        for (name, raw_word) in [
            ("Link_Index", "JUMPS"),
            ("Same_Title", r"{\b ALPHA}"),
            ("Same_Title-1", "Beta"),
            ("Same_Title1", "DELTA"),
            ("Ete_Co_Draft_42", "Gamma"),
            ("2026_Quoted_Part2", "2026"),
        ] {
            let bookmark = format!(r"{{\*\bkmkstart {name}}}{raw_word}{{\*\bkmkend {name}}}");
            after = after
                .split_once(&bookmark)
                .unwrap_or_else(|| panic!("Missing bookmark {bookmark}"))
                .1;
        }
        assert_eq!(output.matches(r"{\*\bkmkstart ").count(), 6);
        for (label, bookmark) in [
            ("FIRST LINK", "Same_Title"),
            ("SECOND LINK", "Same_Title-1"),
            ("PUNCT LINK", "Ete_Co_Draft_42"),
        ] {
            assert!(output.contains(&format!(
                r#"HYPERLINK \\l "{bookmark}"}}{{\fldrslt {label}}}"#
            )));
        }
        assert_eq!(output.matches("HYPERLINK").count(), 3);
        assert!(output.contains(" / EXCLUDED LINK"));
        assert!(!output.contains("Omitted body"));

        workspace
            .compile_settings
            .word_bookmark_exclusions
            .insert(SectionLayout::Text);
        workspace.compile_to(&ids[..6], &path).unwrap();
        let output = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(!output.contains(r"\bkmkstart"));
        assert!(!output.contains("HYPERLINK"));
        assert!(output.contains("FIRST LINK / SECOND LINK / PUNCT LINK / EXCLUDED LINK"));

        workspace.compile_settings.format = CompileFormat::Docx;
        workspace.compile_settings.word_bookmark_exclusions.clear();
        let linked_word = workspace.project.get_mut(ids[2]).unwrap();
        assert!(
            linked_word
                .rich_text
                .get_or_insert_with(RichText::default)
                .set_link(
                    &linked_word.text,
                    3..linked_word.text.len(),
                    ReferenceTarget::External("https://example.test/beta".into()),
                )
        );
        let path = path.with_extension("docx");
        let export = |workspace: &Workspace| {
            workspace.compile_to(&ids[..6], &path).unwrap();
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(&path)
                .arg("word/document.xml")
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap()
        };
        let xml = export(&workspace);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let starts = doc
            .descendants()
            .filter(|node| node.has_tag_name("bookmarkStart"))
            .collect::<Vec<_>>();
        let expected = [
            ("Link_Index", "JUMPS"),
            ("Same_Title", "ALPHA"),
            ("Same_Title-1", "Beta"),
            ("Same_Title1", "DELTA"),
            ("Ete_Co_Draft_42", "Gamma"),
            ("2026_Quoted_Part2", "2026"),
        ];
        assert_eq!(starts.len(), expected.len());
        assert_eq!(
            doc.descendants()
                .filter(|node| node.has_tag_name("bookmarkEnd"))
                .count(),
            expected.len()
        );
        for (index, (start, (name, word))) in starts.into_iter().zip(expected).enumerate() {
            let id = (index + 1).to_string();
            assert_eq!(start.attribute((w, "id")), Some(id.as_str()));
            assert_eq!(start.attribute((w, "name")), Some(name));
            let mut content = doc.descendants().skip_while(|node| *node != start).skip(1);
            let mut text = String::new();
            loop {
                let node = content.next().expect("bookmark must end");
                if node.has_tag_name("bookmarkEnd") {
                    assert_eq!(node.attribute((w, "id")), Some(id.as_str()));
                    break;
                }
                if node.has_tag_name("t") {
                    text.push_str(node.text().unwrap());
                    if name == "Same_Title" {
                        assert!(
                            node.parent()
                                .unwrap()
                                .descendants()
                                .any(|child| child.has_tag_name("b"))
                        );
                    }
                }
            }
            assert_eq!(text, word);
        }
        let hyperlinks = doc
            .descendants()
            .filter(|node| node.has_tag_name("hyperlink"))
            .map(|node| {
                let text = node
                    .descendants()
                    .filter(|descendant| descendant.has_tag_name("t"))
                    .filter_map(|descendant| descendant.text())
                    .collect::<String>();
                (text, node.attribute((w, "anchor")))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            hyperlinks,
            [
                ("FIRST LINK".to_owned(), Some("Same_Title")),
                ("SECOND LINK".to_owned(), Some("Same_Title-1")),
                ("PUNCT LINK".to_owned(), Some("Ete_Co_Draft_42")),
                ("Beta-word!".to_owned(), None),
            ]
        );
        assert!(xml.contains(" / EXCLUDED LINK"));
        assert!(xml.contains("w:footerReference"));
        assert!(!xml.contains("Omitted body"));

        workspace
            .compile_settings
            .word_bookmark_exclusions
            .insert(SectionLayout::Text);
        let xml = export(&workspace);
        assert!(!xml.contains("bookmarkStart"));
        assert!(!xml.contains("w:anchor"));
        assert!(xml.contains("FIRST LINK / SECOND LINK / PUNCT LINK / EXCLUDED LINK"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn compile_default_rtf_footer_is_scoped_to_the_default_rtf_preset() {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        workspace.project.get_mut(id).unwrap().text = "Body only".into();
        workspace.compile_settings.format = CompileFormat::Rtf;
        let path = std::env::temp_dir().join(format!("scribbler-rtf-footer-{}", Uuid::new_v4()));

        workspace.compile_to(&[id], &path).unwrap();
        let default_rtf = fs::read_to_string(&path).unwrap();
        assert_eq!(default_rtf.matches(r"{\f1\fnil Helvetica;}").count(), 1);
        assert!(default_rtf.contains(
            r"\pgnstart1{\footer\pard\plain\qc\f1\fs24 {\field{\*\fldinst PAGE}{\fldrslt 1}}}"
        ));
        assert!(!default_rtf.contains(r"{\header"));

        workspace
            .compile_settings
            .set_preset(CompilePreset::TitledText);
        workspace.compile_to(&[id], &path).unwrap();
        let titled_rtf = fs::read_to_string(&path).unwrap();
        assert!(!titled_rtf.contains(r"{\footer"));
        assert!(!titled_rtf.contains(r"\pgnstart1"));

        workspace.compile_settings.format = CompileFormat::PlainText;
        workspace.compile_to(&[id], &path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"Body only");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn compile_txt_a01_separates_default_draft_bodies_with_one_blank_line() {
        let mut workspace = Workspace::blank();
        workspace.compile_settings.format = CompileFormat::PlainText;
        let draft = workspace.draft_scope().unwrap().id;
        let mut ids = Vec::new();
        for (title, body) in [
            ("First", "Alpha"),
            ("Second", "Café\nBeta"),
            ("Third", "Gamma"),
        ] {
            let mut item = Item::new(title, Kind::Text);
            item.text = body.into();
            ids.push(item.id);
            assert!(workspace.project.insert(item, draft, None));
        }
        let output = std::env::temp_dir().join(format!("scribbler-compile-{}.txt", Uuid::new_v4()));
        ids.reverse();
        workspace.compile_to(&ids, &output).unwrap();
        assert_eq!(
            fs::read(&output).unwrap(),
            "Alpha\n\nCafé\nBeta\n\nGamma".as_bytes()
        );

        workspace.project.get_mut(ids[2]).unwrap().text.push('\n');
        workspace.compile_to(&ids, &output).unwrap();
        assert_eq!(
            fs::read(&output).unwrap(),
            "Alpha\n\nCafé\nBeta\n\nGamma".as_bytes()
        );

        workspace
            .compile_settings
            .set_preset(CompilePreset::TitledText);
        workspace.compile_to(&ids, &output).unwrap();
        assert_eq!(
            fs::read(&output).unwrap(),
            "First\n\nAlpha\n\nSecond\n\nCafé\nBeta\nThird\n\nGamma".as_bytes()
        );
        fs::remove_file(output).unwrap();
    }

    #[test]
    fn compile_switches_presets_and_exports_exact_plain_text() {
        let mut workspace = Workspace::blank();
        let parent = workspace
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft)
            .unwrap()
            .id;
        // Start with exactly one eligible document.
        workspace.project.get_mut(parent).unwrap().children.clear();
        let mut item = Item::new("Chapter One", Kind::Text);
        item.text = "Alpha beta.".into();
        let id = item.id;
        assert!(workspace.project.insert(item, parent, None));
        workspace.open_compile();
        assert!(workspace.compile_settings.format == CompileFormat::Print);
        assert_eq!(workspace.compile_settings.preset(), CompilePreset::Default);
        let print_presets = workspace.compile_settings.format.presets();

        workspace
            .compile_settings
            .set_preset(CompilePreset::Manuscript);
        workspace.compile_settings.format = CompileFormat::PlainText;
        assert_ne!(print_presets, workspace.compile_settings.format.presets());
        assert_eq!(workspace.compile_settings.preset(), CompilePreset::Default);
        assert_eq!(workspace.compile_selection.as_deref(), Some(&[id][..]));
        let path = std::env::temp_dir().join(format!("scribbler-compile-{}.txt", Uuid::new_v4()));
        workspace.compile_to(&[id], &path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"Alpha beta.");
        fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod final_draft_interchange_tests;

#[cfg(test)]
mod fountain_compile_tests;

#[cfg(test)]
mod native_epub2_tests;

#[cfg(test)]
mod script_preserve_formatting_tests;
