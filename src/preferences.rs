#[path = "settings_transfer.rs"]
mod settings_transfer;
pub use settings_transfer::SettingsSnapshot;
#[path = "appearance_theme.rs"]
mod appearance_theme;
pub use appearance_theme::{AppearanceTheme, ThemeCategories};

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[cfg(target_os = "macos")]
#[path = "palette_interchange.rs"]
mod palette_interchange;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectorTab {
    #[default]
    Notes,
    Bookmarks,
    Metadata,
    Snapshots,
    Annotations,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct LineNumberSettings {
    pub enabled: bool,
    pub interval: u32,
}

impl Default for LineNumberSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct EditorLineNumbers {
    pub panes: [LineNumberSettings; 2],
    pub copyholders: [LineNumberSettings; 2],
}

impl EditorLineNumbers {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct WorkspaceLayout {
    pub inspector: bool,
    pub split: bool,
    pub stacked: bool,
    pub primary_cards: bool,
    pub secondary_cards: bool,
    pub continuous: [bool; 2],
    pub editor_locks: [bool; 2],
    pub editor_line_numbers: EditorLineNumbers,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            inspector: true,
            split: false,
            stacked: false,
            primary_cards: true,
            secondary_cards: true,
            continuous: [false; 2],
            editor_locks: [false; 2],
            editor_line_numbers: Default::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarRouting {
    Primary,
    Other,
    #[default]
    Active,
    Opposite,
    Both,
    Neither,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ProjectBinderRouting {
    pub project: Uuid,
    pub destination: SidebarRouting,
    pub divert_non_groups: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ProjectMapsSession {
    pub project: Uuid,
    pub map: Uuid,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct WorkspaceSession {
    pub path: PathBuf,
    pub project: Uuid,
    pub selected: Option<Uuid>,
    #[serde(default)]
    pub binder_reveal_selection: Option<Uuid>,
    pub secondary: Option<Uuid>,
    pub inspector: bool,
    pub inspector_tab: InspectorTab,
    #[serde(default)]
    pub inspector_pinned: Option<Uuid>,
    pub cards: bool,
    #[serde(default)]
    pub stacked: bool,
    #[serde(default = "default_cards")]
    pub secondary_cards: bool,
    #[serde(default)]
    pub continuous: [bool; 2],
    #[serde(default)]
    pub prefer_document_for_text_groups: [bool; 2],
}

fn default_cards() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct TextPalette {
    #[serde(deserialize_with = "read_swatches")]
    pub swatches: Vec<(String, crate::rich_text::TextColor)>,
    pub foreground: Option<crate::rich_text::TextColor>,
    pub highlight: Option<crate::rich_text::TextColor>,
}

fn read_swatches<'de, D>(
    deserializer: D,
) -> Result<Vec<(String, crate::rich_text::TextColor)>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum SavedSwatches {
        Ordered(Vec<(String, crate::rich_text::TextColor)>),
        Legacy(BTreeMap<String, crate::rich_text::TextColor>),
    }

    Ok(match SavedSwatches::deserialize(deserializer)? {
        SavedSwatches::Ordered(swatches) => swatches,
        SavedSwatches::Legacy(swatches) if swatches.is_empty() => TextPalette::default().swatches,
        SavedSwatches::Legacy(swatches) => swatches.into_iter().collect(),
    })
}

impl Default for TextPalette {
    fn default() -> Self {
        use crate::rich_text::TextColor;
        Self {
            swatches: [
                ("Brick", TextColor::rgb(157, 49, 54)),
                ("Ocean", TextColor::rgb(28, 102, 163)),
                ("Moss", TextColor::rgb(63, 111, 69)),
                ("Amber", TextColor::rgb(255, 228, 125)),
                ("Mint", TextColor::rgb(163, 235, 200)),
                ("Lilac", TextColor::rgb(220, 200, 255)),
            ]
            .into_iter()
            .map(|(name, color)| (name.to_owned(), color))
            .collect(),
            foreground: None,
            highlight: None,
        }
    }
}

impl TextPalette {
    pub fn set_swatch(&mut self, name: &str, color: crate::rich_text::TextColor) {
        if let Some((_, old)) = self.swatches.iter_mut().find(|(key, _)| key == name) {
            *old = color;
        } else {
            self.swatches.push((name.to_owned(), color));
        }
    }

    #[cfg(target_os = "macos")]
    pub fn import_file(&mut self, path: &Path) -> io::Result<()> {
        self.swatches = palette_interchange::read(path)?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn export_file(&self, path: &Path) -> io::Result<()> {
        palette_interchange::write(path, &self.swatches)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct PageViewChoice {
    pub enabled: bool,
    pub facing: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct EditorPageView {
    pub panes: [PageViewChoice; 2],
    pub split: Option<PageViewSplit>,
}

impl EditorPageView {
    pub fn new_project(choice: PageViewChoice) -> Option<Self> {
        (choice != PageViewChoice::default()).then_some(Self {
            panes: [choice; 2],
            split: None,
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct PageViewSplit {
    pub primary: Option<Uuid>,
    pub secondary: Uuid,
    pub stacked: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct PageViewPreferences {
    pub new_project: PageViewChoice,
    pub compile_dimensions: bool,
    pub centered: bool,
    pub margin_guides: bool,
    pub shadow: bool,
    pub spacing: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paper_color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_background: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_paper_color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_width_background: Option<[u8; 3]>,
    pub footer: bool,
    pub page_status: bool,
    pub words: bool,
    pub characters: bool,
}

impl Default for PageViewPreferences {
    fn default() -> Self {
        Self {
            new_project: PageViewChoice::default(),
            compile_dimensions: false,
            centered: true,
            margin_guides: false,
            shadow: true,
            spacing: 20,
            background: None,
            paper_color: None,
            reference_background: None,
            reference_paper_color: None,
            fixed_width_background: None,
            footer: true,
            page_status: true,
            words: true,
            characters: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum ScrollLine {
    TopQuarter,
    TopThird,
    #[default]
    Middle,
    BottomThird,
    BottomQuarter,
}

impl ScrollLine {
    pub const CHOICES: [(Self, &'static str); 5] = [
        (Self::TopQuarter, "Top Quarter"),
        (Self::TopThird, "Top Third"),
        (Self::Middle, "Middle"),
        (Self::BottomThird, "Bottom Third"),
        (Self::BottomQuarter, "Bottom Quarter"),
    ];

    pub fn fraction(self) -> f32 {
        match self {
            Self::TopQuarter => 0.25,
            Self::TopThird => 1.0 / 3.0,
            Self::Middle => 0.5,
            Self::BottomThird => 2.0 / 3.0,
            Self::BottomQuarter => 0.75,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct TypewriterPreferences {
    pub scroll_line: ScrollLine,
    pub fixed: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriveningsDivider {
    #[default]
    Divider,
    DashedLine,
    Corner,
    Bookish,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct ScriveningsPreferences {
    pub include_group_text: bool,
    pub show_titles: bool,
    pub folders_only: bool,
    pub title_size: u8,
    pub title_depth_step: u8,
    pub prose_divider: ScriveningsDivider,
    pub script_divider: ScriveningsDivider,
    pub page_break_folders: bool,
    pub page_break_text: bool,
}

impl Default for ScriveningsPreferences {
    fn default() -> Self {
        Self {
            include_group_text: true,
            show_titles: false,
            folders_only: false,
            title_size: 22,
            title_depth_step: 2,
            prose_divider: Default::default(),
            script_divider: Default::default(),
            page_break_folders: false,
            page_break_text: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct EditorTypewriterSettings {
    pub panes: [bool; 2],
    pub composition: bool,
    pub copyholders: [bool; 2],
}

impl Default for EditorTypewriterSettings {
    fn default() -> Self {
        Self {
            panes: [false; 2],
            composition: true,
            copyholders: [false; 2],
        }
    }
}

impl EditorTypewriterSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct EditorMagnification {
    // Percentages stored in hundredths of a percent.
    pub panes: [Option<u32>; 2],
    pub composition: Option<u32>,
    pub copyholders: [Option<u32>; 2],
    pub notes: Option<u32>,
    pub synopsis: Option<u32>,
}

impl EditorMagnification {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Substitutions {
    pub quotes: bool,
    pub dashes_ellipses: bool,
}

impl Substitutions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn without(self, overrides: Self) -> Self {
        Self {
            quotes: self.quotes && !overrides.quotes,
            dashes_ellipses: self.dashes_ellipses && !overrides.dashes_ellipses,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PunctuationPreferences {
    pub comment_anchor_punctuation: bool,
    pub new_project: Substitutions,
    pub script_overrides: Substitutions,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TutorialCopy {
    pub path: PathBuf,
    pub project: Uuid,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomaticCompletion {
    Off,
    #[default]
    Scripts,
    Everywhere,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct InspectorBookmarkSelections {
    pub project_id: Uuid,
    pub project_scope: bool,
    pub project: Option<Uuid>,
    pub documents: BTreeMap<Uuid, Uuid>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppendSeparator {
    SingleLine,
    #[default]
    BlankLine,
    Custom(String),
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceLanguage {
    English,
    French,
    #[default]
    #[serde(other)]
    System,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub interface_language: InterfaceLanguage,
    pub append_separator: AppendSeparator,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub settings_presets: BTreeMap<String, SettingsSnapshot>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub appearance_themes: BTreeMap<String, AppearanceTheme>,
    pub web_import: crate::interchange::WebImportOptions,
    pub binder_selection_does_nothing: bool,
    pub link_dropped_binder_images: bool,
    pub bookmark_linked_binder_image_origins: bool,
    pub web_archive_links_open_in_browser: bool,
    pub allow_limited_copyholder_web_navigation: bool,
    pub automatically_load_bookmark_web_pages: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub project_binder_routing: BTreeMap<PathBuf, ProjectBinderRouting>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub project_maps_sessions: BTreeMap<PathBuf, ProjectMapsSession>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub inspector_bookmark_selections: BTreeMap<PathBuf, InspectorBookmarkSelections>,
    pub autosave_seconds: u64,
    pub automatic_quit: bool,
    pub automatic_quit_minutes: u32,
    pub comment_export_selected_only: bool,
    pub comment_export_include_titles: bool,
    pub find_auto_close: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub project_search_find_duplicates: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_search_fields: Option<crate::project_search::SearchFieldSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_search_options: Option<crate::project_search::SearchOptions>,
    pub formatting_find: crate::formatting_search::Settings,
    pub formatting_find_position: Option<[i32; 2]>,
    #[serde(deserialize_with = "read_playback_rewind_seconds")]
    pub playback_rewind_seconds: u32,
    pub media_timestamp_pattern: String,
    pub script_picker_on_empty_return: bool,
    pub automatic_completion: AutomaticCompletion,
    pub completion_custom_list_only: bool,
    pub completion_create_on_return: bool,
    pub reopen_last_project: bool,
    pub show_project_chooser: bool,
    pub show_getting_started: bool,
    pub default_project_template: Option<crate::project_templates::DefaultChoice>,
    pub reopen_reference_panels: bool,
    pub last_reference_panel_size: Option<[i32; 2]>,
    pub last_reference_bookmark_panel_size: Option<[i32; 2]>,
    pub reference_panel_orientation: ReferencePanelOrientation,
    pub reference_notes_open_in_pane: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub reference_panels: BTreeMap<PathBuf, ProjectReferencePanels>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub copyholders: BTreeMap<PathBuf, ProjectCopyholders>,
    pub snapshot_on_save: bool,
    pub snapshot_before_mobile_update: bool,
    pub snapshot_sound: bool,
    pub snapshot_notifications: bool,
    pub page_view: PageViewPreferences,
    pub typewriter: TypewriterPreferences,
    pub scrivenings: ScriveningsPreferences,
    pub treat_text_parents_as_folders: bool,
    pub default_text_zoom: u16,
    pub dark_appearance: bool,
    pub linguistic_focus_fade: u8,
    pub new_project_check_spelling: bool,
    pub smart_copy_paste: bool,
    pub typing_clears_search_highlights: bool,
    // Profiles written before this setting was introduced used single line breaks.
    #[serde(default)]
    pub external_sync_plain_text_blank_lines: bool,
    #[serde(default)]
    pub punctuation: PunctuationPreferences,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correct_spelling_as_you_type: Option<bool>,
    pub superscript_ordinals: bool,
    pub capitalize_sentences: bool,
    pub spanish_style_dialogue: bool,
    pub binder_subdocument_counts: bool,
    pub option_drag_duplicates: bool,
    pub show_quick_search: bool,
    pub center_quick_search: bool,
    pub collapse_binder_after_drop: bool,
    pub backup: Option<crate::backup::BackupConfig>,
    pub automatic_backups_disabled: bool,
    pub backup_on_manual_save: bool,
    pub backup_before_related_import: bool,
    pub session: Option<WorkspaceSession>,
    pub sessions: Vec<WorkspaceSession>,
    pub recent_projects: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tutorial_copy: Option<TutorialCopy>,
    pub layouts: BTreeMap<String, WorkspaceLayout>,
    pub scratch: String,
    pub text_palette: TextPalette,
    pub revisions: crate::rich_text::RevisionSettings,
    #[serde(deserialize_with = "read_citation_application")]
    pub citation_application: Option<String>,
    pub author: crate::compile::AuthorInfo,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[serde(deserialize_with = "crate::compile::deserialize_destination_map")]
    pub compile_viewers: BTreeMap<crate::compile::CompileFormat, PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kindle_converter: Option<PathBuf>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub compile_open_rtfd: bool,
    pub group_filter_defaults: crate::group_views::FilterTextOptions,
    pub outliner_compile_only_totals: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disable_live_outline_row_resizing: bool,
    pub show_internal_error_alerts: bool,
    pub suppress_collection_storage_notice: bool,
    pub suppress_draft_media_warning: bool,
    pub suppress_document_merge_warning: bool,
    pub outline_export: crate::outline_export::ExportOptions,
    pub outline_font: crate::print::PrintFont,
    pub opml_export_content: crate::opml::ExportContent,
    pub opml_export_whole_binder: bool,
    pub opml_import: crate::opml::ImportOptions,
    pub scapple_first_lines_are_titles: bool,
    pub project_replace: crate::project_search::ReplaceOptions,
    pub prompt_clipping_title: bool,
    pub raise_clipping_window: bool,
    restore_override: Option<bool>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ReferencePanelGeometry {
    pub position: [i32; 2],
    pub size: [i32; 2],
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct ReferencePanelSession {
    pub floating: ReferencePanelFloating,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub layouts: BTreeMap<Uuid, ReferencePanelLayout>,
    pub open: Vec<Uuid>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<OpenExternalReferencePanel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tabs: Option<ReferencePanelTabs>,
    pub geometry: BTreeMap<Uuid, ReferencePanelGeometry>,
    pub last_geometry: Option<ReferencePanelGeometry>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct OpenExternalReferencePanel {
    pub address: String,
    pub title: String,
    pub bookmark: Option<Uuid>,
    pub geometry: Option<ReferencePanelGeometry>,
    pub layout: Option<ReferencePanelLayout>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ReferencePanelTabs {
    pub items: Vec<Uuid>,
    pub selected: Option<Uuid>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct ReferencePanelFloating {
    pub ordinary: bool,
    pub composition: bool,
}

impl Default for ReferencePanelFloating {
    fn default() -> Self {
        Self {
            ordinary: false,
            composition: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferencePanelMode {
    #[default]
    EditorOnly,
    Notes,
    Synopsis,
    CommentsFootnotes,
    Bookmarks,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferencePanelOrientation {
    #[default]
    SideBySide,
    Stacked,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct ReferencePanelLayout {
    pub mode: ReferencePanelMode,
    pub orientation: ReferencePanelOrientation,
    pub divider_percent: u8,
    pub bookmarks: bool,
    pub sidebar_percent: u8,
}

impl Default for ReferencePanelLayout {
    fn default() -> Self {
        Self {
            mode: ReferencePanelMode::EditorOnly,
            orientation: ReferencePanelOrientation::default(),
            divider_percent: 60,
            bookmarks: false,
            sidebar_percent: 28,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ProjectReferencePanels {
    pub project: Uuid,
    pub panels: ReferencePanelSession,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyholderPlacement {
    Left,
    Right,
    Above,
    Below,
}

impl CopyholderPlacement {
    pub fn choices(split: bool, stacked: bool) -> &'static [Self] {
        match (split, stacked) {
            (false, _) => &[Self::Left, Self::Right, Self::Above, Self::Below],
            (true, true) => &[Self::Left, Self::Right],
            (true, false) => &[Self::Above, Self::Below],
        }
    }

    pub fn default_for(split: bool, stacked: bool) -> Self {
        if split && !stacked {
            Self::Below
        } else {
            Self::Right
        }
    }

    pub fn for_layout(self, split: bool, stacked: bool) -> Self {
        if Self::choices(split, stacked).contains(&self) {
            self
        } else {
            Self::default_for(split, stacked)
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Above => "Top",
            Self::Below => "Bottom",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct OpenCopyholder {
    pub item: Uuid,
    pub placement: CopyholderPlacement,
    pub divider_points: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct OpenExternalCopyholder {
    pub url: String,
    pub placement: CopyholderPlacement,
    pub divider_points: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct OpenSnapshotCopyholder {
    pub owner: Uuid,
    pub version: Uuid,
    pub title: String,
    pub compare: bool,
    pub placement: CopyholderPlacement,
    pub divider_points: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached: Option<crate::project::Snapshot>,
}

fn read_snapshot_copyholders<'de, D>(
    deserializer: D,
) -> Result<[Option<OpenSnapshotCopyholder>; 2], D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(std::array::from_fn(|index| {
        let mut record = value.get(index)?.clone();
        let cached = record.as_object_mut()?.remove("cached");
        let mut target: OpenSnapshotCopyholder = serde_json::from_value(record).ok()?;
        target.cached = cached
            .and_then(|cached| serde_json::from_value::<crate::project::Snapshot>(cached).ok())
            .filter(|snapshot| snapshot.id == target.version);
        Some(target)
    }))
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct CopyholderSession {
    pub open: [Option<OpenCopyholder>; 2],
    pub external: [Option<OpenExternalCopyholder>; 2],
    #[serde(default, deserialize_with = "read_snapshot_copyholders")]
    pub snapshots: [Option<OpenSnapshotCopyholder>; 2],
    pub preferred: [Option<CopyholderPlacement>; 2],
    pub secondary_editor: Option<Uuid>,
    pub stacked: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ProjectCopyholders {
    pub project: Uuid,
    pub session: CopyholderSession,
}

pub const DEFAULT_PLAYBACK_REWIND_SECONDS: u32 = 3;

fn read_playback_rewind_seconds<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let seconds = u32::deserialize(deserializer)?;
    Ok(if seconds == 0 {
        DEFAULT_PLAYBACK_REWIND_SECONDS
    } else {
        seconds
    })
}

fn read_citation_application<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(
        Option::<String>::deserialize(deserializer)?.and_then(|selection| {
            let path = Path::new(&selection);
            if path.is_absolute() {
                // Older preferences stored the bundle's path, which may no longer exist.
                path.file_stem()?.to_str().map(str::to_owned)
            } else {
                Some(selection)
            }
        }),
    )
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            interface_language: InterfaceLanguage::default(),
            append_separator: AppendSeparator::default(),
            settings_presets: BTreeMap::new(),
            appearance_themes: BTreeMap::new(),
            web_import: Default::default(),
            binder_selection_does_nothing: false,
            link_dropped_binder_images: true,
            bookmark_linked_binder_image_origins: false,
            web_archive_links_open_in_browser: true,
            allow_limited_copyholder_web_navigation: false,
            automatically_load_bookmark_web_pages: false,
            project_binder_routing: BTreeMap::new(),
            project_maps_sessions: BTreeMap::new(),
            inspector_bookmark_selections: BTreeMap::new(),
            autosave_seconds: 2,
            automatic_quit: false,
            automatic_quit_minutes: 30,
            comment_export_selected_only: false,
            comment_export_include_titles: false,
            find_auto_close: false,
            project_search_find_duplicates: false,
            project_search_fields: None,
            project_search_options: None,
            formatting_find: Default::default(),
            formatting_find_position: None,
            playback_rewind_seconds: DEFAULT_PLAYBACK_REWIND_SECONDS,
            media_timestamp_pattern: crate::scriptwriting::DEFAULT_MEDIA_TIMESTAMP_PATTERN.into(),
            script_picker_on_empty_return: true,
            automatic_completion: AutomaticCompletion::Scripts,
            completion_custom_list_only: false,
            completion_create_on_return: false,
            reopen_last_project: true,
            show_project_chooser: true,
            show_getting_started: true,
            default_project_template: None,
            reopen_reference_panels: false,
            last_reference_panel_size: None,
            last_reference_bookmark_panel_size: None,
            reference_panel_orientation: ReferencePanelOrientation::default(),
            reference_notes_open_in_pane: true,
            reference_panels: BTreeMap::new(),
            copyholders: BTreeMap::new(),
            snapshot_on_save: false,
            snapshot_before_mobile_update: false,
            snapshot_sound: true,
            snapshot_notifications: true,
            page_view: Default::default(),
            typewriter: Default::default(),
            scrivenings: Default::default(),
            treat_text_parents_as_folders: true,
            default_text_zoom: 100,
            dark_appearance: false,
            linguistic_focus_fade: 65,
            new_project_check_spelling: false,
            smart_copy_paste: true,
            typing_clears_search_highlights: false,
            external_sync_plain_text_blank_lines: true,
            punctuation: PunctuationPreferences::default(),
            correct_spelling_as_you_type: None,
            superscript_ordinals: true,
            capitalize_sentences: true,
            spanish_style_dialogue: false,
            binder_subdocument_counts: false,
            option_drag_duplicates: false,
            show_quick_search: true,
            center_quick_search: true,
            collapse_binder_after_drop: false,
            backup: None,
            automatic_backups_disabled: false,
            backup_on_manual_save: false,
            backup_before_related_import: false,
            session: None,
            sessions: Vec::new(),
            recent_projects: Vec::new(),
            tutorial_copy: None,
            layouts: BTreeMap::new(),
            scratch: String::new(),
            text_palette: TextPalette::default(),
            revisions: Default::default(),
            citation_application: None,
            author: Default::default(),
            compile_viewers: BTreeMap::new(),
            kindle_converter: None,
            compile_open_rtfd: false,
            group_filter_defaults: Default::default(),
            disable_live_outline_row_resizing: false,
            outliner_compile_only_totals: None,
            show_internal_error_alerts: false,
            suppress_collection_storage_notice: false,
            suppress_draft_media_warning: false,
            suppress_document_merge_warning: false,
            outline_export: Default::default(),
            outline_font: Default::default(),
            opml_export_content: Default::default(),
            opml_export_whole_binder: false,
            opml_import: Default::default(),
            scapple_first_lines_are_titles: false,
            project_replace: Default::default(),
            prompt_clipping_title: true,
            raise_clipping_window: true,
            restore_override: None,
        }
    }
}

impl Preferences {
    pub fn project_search_options(&self) -> crate::project_search::SearchOptions {
        self.remembered_project_search_options()
            .unwrap_or_else(crate::project_search::SearchOptions::factory)
    }

    pub fn remembered_project_search_options(
        &self,
    ) -> Option<crate::project_search::SearchOptions> {
        use crate::project_search::SearchOptions;

        if let Some(options) = &self.project_search_options {
            return Some(options.clone());
        }
        if self.project_search_fields.is_none() && !self.project_search_find_duplicates {
            return None;
        }
        let mut options = SearchOptions {
            find_duplicates: self.project_search_find_duplicates,
            ..Default::default()
        };
        if let Some(fields) = &self.project_search_fields {
            options.restore_field_selection(fields);
        }
        Some(options)
    }

    pub fn remember_project_search_options(
        &mut self,
        options: crate::project_search::SearchOptions,
    ) {
        self.project_search_fields = Some(options.field_selection());
        self.project_search_find_duplicates = options.find_duplicates;
        self.project_search_options = Some(options);
    }

    pub fn reset_warnings(&mut self) {
        self.suppress_collection_storage_notice = false;
        self.suppress_draft_media_warning = false;
        self.suppress_document_merge_warning = false;
        self.project_replace.skip_warning = false;
    }

    pub fn local_path() -> Option<PathBuf> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        Some(home.join("Library/Application Support/Scribbler Rust/preferences.json"))
    }

    pub fn clear_project_display_sessions(&mut self, path: &Path, id: Uuid) -> bool {
        let key = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let matches = |session: &WorkspaceSession| {
            session.project == id
                && (session.path == path
                    || session
                        .path
                        .canonicalize()
                        .is_ok_and(|candidate| candidate == key))
        };
        let mut changed = false;
        if self.session.as_ref().is_some_and(matches) {
            self.session = None;
            changed = true;
        }
        let count = self.sessions.len();
        self.sessions.retain(|session| !matches(session));
        changed |= self.sessions.len() != count;
        if self
            .reference_panels
            .get(&key)
            .is_some_and(|session| session.project == id)
        {
            self.reference_panels.remove(&key);
            changed = true;
        }
        if self
            .copyholders
            .get(&key)
            .is_some_and(|session| session.project == id)
        {
            self.copyholders.remove(&key);
            changed = true;
        }
        if self
            .project_binder_routing
            .get(&key)
            .is_some_and(|saved| saved.project == id)
        {
            self.project_binder_routing.remove(&key);
            changed = true;
        }
        if self.project_maps_sessions.get(&key).is_some_and(|saved| saved.project == id) {
            self.project_maps_sessions.remove(&key);
            changed = true;
        }
        if self
            .inspector_bookmark_selections
            .get(&key)
            .is_some_and(|session| session.project_id == id)
        {
            self.inspector_bookmark_selections.remove(&key);
            changed = true;
        }
        changed
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        Ok(Self::read_if_present(path)?.unwrap_or_default())
    }

    pub fn read_if_present(path: &Path) -> io::Result<Option<Self>> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(directory) = path.parent().filter(|path| !path.as_os_str().is_empty()) {
            fs::create_dir_all(directory)?;
        }
        let data = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        crate::writing::write_output(&data, path)
    }

    pub fn visit_project(&mut self, path: &Path) -> bool {
        if self
            .recent_projects
            .first()
            .is_some_and(|recent| recent == path)
        {
            return false;
        }
        self.recent_projects.retain(|recent| recent != path);
        self.recent_projects.insert(0, path.to_owned());
        self.recent_projects.truncate(10);
        true
    }

    pub fn record_quit_sessions(&mut self, sessions: Vec<WorkspaceSession>, reverse_policy: bool) {
        self.session = sessions.first().cloned();
        self.sessions = sessions;
        self.restore_override = reverse_policy.then_some(!self.reopen_last_project);
    }

    pub fn take_reopen(&mut self) -> (Vec<WorkspaceSession>, bool) {
        let override_policy = self.restore_override.take();
        let should_reopen = override_policy.unwrap_or(self.reopen_last_project);
        let sessions = if !should_reopen {
            Vec::new()
        } else if self.sessions.is_empty() {
            self.session.iter().cloned().collect()
        } else {
            self.sessions.clone()
        };
        (sessions, override_policy.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_language_round_trips_through_settings_and_defaults_for_older_profiles() {
        let older_profile: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(older_profile.interface_language, InterfaceLanguage::System);
        let french_profile = Preferences {
            interface_language: InterfaceLanguage::French,
            ..older_profile.clone()
        };
        let saved = SettingsSnapshot::current(&french_profile).unwrap();
        let path = std::env::temp_dir().join(format!("scribbler-language-{}.prefs", uuid::Uuid::new_v4()));
        saved.write(&path).unwrap();
        let loaded = SettingsSnapshot::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            loaded.applied_to(&older_profile).unwrap().interface_language,
            InterfaceLanguage::French,
        );
        assert_eq!(
            SettingsSnapshot::current(&older_profile)
                .unwrap()
                .applied_to(&french_profile)
                .unwrap()
                .interface_language,
            InterfaceLanguage::System,
        );
    }

    #[test]
    fn psrd_preserves_legacy_app_and_project_search_options() {
        use crate::project_search::{SearchField, SearchMatch, SearchOptions};

        let mut legacy: Preferences = serde_json::from_str(
            r#"{"project_search_fields":{"field":"notes"},"project_search_find_duplicates":true}"#,
        )
        .unwrap();
        let options = legacy.project_search_options();
        assert_eq!(options.field, SearchField::Notes);
        assert_eq!(options.mode, SearchMatch::Contains);
        assert!(options.find_duplicates);

        let legacy_project: SearchOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy_project.field, SearchField::TitleAndText);
        assert_eq!(legacy_project.mode, SearchMatch::Contains);
        assert!(!legacy_project.exclude_templates);

        legacy.remember_project_search_options(SearchOptions::factory());
        let round_trip: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(
            round_trip.project_search_options(),
            SearchOptions::factory()
        );
    }

    #[test]
    fn citation_application_migrates_and_round_trips() {
        let mut prefs: Preferences =
            serde_json::from_str(r#"{"citation_application":"/missing/References 2.0.app"}"#)
                .unwrap();
        assert_eq!(
            prefs.citation_application.as_deref(),
            Some("References 2.0")
        );

        let saved = serde_json::to_value(&prefs).unwrap();
        assert_eq!(saved["citation_application"], "References 2.0");
        let restored: Preferences = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.citation_application, prefs.citation_application);

        prefs.citation_application = None;
        let restored: Preferences =
            serde_json::from_value(serde_json::to_value(prefs).unwrap()).unwrap();
        assert_eq!(restored.citation_application, None);
        assert_eq!(Preferences::default().citation_application, None);
    }

    #[test]
    fn swatch_palette_loads_legacy_settings_and_does_not_pad_custom_lists() {
        let defaults = TextPalette::default();
        assert!(!defaults.swatches.is_empty());

        let legacy_empty: TextPalette = serde_json::from_str(r#"{"swatches":{}}"#).unwrap();
        assert_eq!(legacy_empty, defaults);
        let legacy: TextPalette = serde_json::from_str(
            r#"{"swatches":{"Custom":{"red":1,"green":2,"blue":3,"alpha":4}}}"#,
        )
        .unwrap();
        assert_eq!(legacy.swatches.len(), 1);
        assert_eq!(legacy.swatches[0].0, "Custom");
        assert_eq!(legacy.swatches[0].1.alpha, 4);
        let explicitly_empty: TextPalette = serde_json::from_str(r#"{"swatches":[]}"#).unwrap();
        assert!(explicitly_empty.swatches.is_empty());
    }

    #[test]
    fn prefs_and_one_time_restore_policy_round_trip() {
        let root = std::env::temp_dir().join(format!("scribbler-prefs-{}", Uuid::new_v4()));
        let path = root.join("preferences.json");
        let mut prefs = Preferences::read(&path).unwrap();
        assert_eq!(prefs.autosave_seconds, 2);
        assert!(prefs.reopen_last_project);
        prefs.autosave_seconds = 5;
        prefs.dark_appearance = true;
        prefs.binder_subdocument_counts = true;
        let ink = crate::rich_text::TextColor::rgb(10, 20, 30);
        let marker = crate::rich_text::TextColor::rgb(255, 240, 200);
        prefs.text_palette.foreground = Some(ink);
        prefs.text_palette.highlight = Some(marker);
        prefs.text_palette.set_swatch("Ink", ink);
        let session = WorkspaceSession {
            path: root.join("Book.scbr"),
            project: Uuid::new_v4(),
            selected: Some(Uuid::new_v4()),
            binder_reveal_selection: Some(Uuid::new_v4()),
            secondary: Some(Uuid::new_v4()),
            inspector: true,
            inspector_tab: InspectorTab::Snapshots,
            inspector_pinned: None,
            cards: false,
            stacked: true,
            secondary_cards: true,
            continuous: [false; 2],
            prefer_document_for_text_groups: [false; 2],
        };
        // Preferences saved before multi-window restore hold only a single session.
        prefs.session = Some(session.clone());
        prefs.write(&path).unwrap();
        let mut legacy = Preferences::read(&path).unwrap();
        assert_eq!(legacy.take_reopen(), (vec![session.clone()], false));

        let mut other_session = session.clone();
        other_session.path = root.join("Other.scbr");
        other_session.project = Uuid::new_v4();
        prefs.record_quit_sessions(vec![session.clone(), other_session.clone()], true);
        prefs.write(&path).unwrap();
        let mut loaded = Preferences::read(&path).unwrap();
        assert_eq!(loaded.take_reopen(), (Vec::new(), true));
        assert!(loaded.reopen_last_project);
        loaded.write(&path).unwrap();
        let mut reopened = Preferences::read(&path).unwrap();
        assert_eq!(reopened.autosave_seconds, 5);
        assert!(reopened.dark_appearance);
        assert!(reopened.binder_subdocument_counts);
        assert_eq!(reopened.text_palette, prefs.text_palette);
        assert_eq!(
            reopened.take_reopen(),
            (vec![session, other_session], false)
        );
        fs::remove_dir_all(root).unwrap();
    }
}
