use super::Preferences;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

const FORMAT_VERSION: u8 = 1;
const MAX_THEME_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy)]
pub struct ThemeCategories {
    pub mode: bool,
    pub editor_colors: bool,
    pub page_background: bool,
    pub reference_colors: bool,
}

impl Default for ThemeCategories {
    fn default() -> Self {
        Self {
            mode: true,
            editor_colors: true,
            page_background: true,
            reference_colors: true,
        }
    }
}

impl ThemeCategories {
    pub fn is_empty(self) -> bool {
        !(self.mode || self.editor_colors || self.page_background || self.reference_colors)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppearanceTheme {
    version: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    dark_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    editor_colors: Option<EditorColors>,
    #[serde(skip_serializing_if = "Option::is_none")]
    page_background: Option<PageBackground>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_colors: Option<ReferenceColors>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct EditorColors {
    paper: Option<[u8; 3]>,
    fixed_width_background: Option<[u8; 3]>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct PageBackground {
    color: Option<[u8; 3]>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct ReferenceColors {
    paper: Option<[u8; 3]>,
    background: Option<[u8; 3]>,
}

impl AppearanceTheme {
    pub fn capture(preferences: &Preferences, categories: ThemeCategories) -> Self {
        let page = &preferences.page_view;
        Self {
            version: FORMAT_VERSION,
            dark_mode: categories.mode.then_some(preferences.dark_appearance),
            editor_colors: categories.editor_colors.then_some(EditorColors {
                paper: page.paper_color,
                fixed_width_background: page.fixed_width_background,
            }),
            page_background: categories.page_background.then_some(PageBackground {
                color: page.background,
            }),
            reference_colors: categories.reference_colors.then_some(ReferenceColors {
                paper: page.reference_paper_color,
                background: page.reference_background,
            }),
        }
    }

    pub fn dark_mode(&self) -> Option<bool> {
        self.dark_mode
    }

    pub fn apply(&self, preferences: &mut Preferences, change_mode: bool) -> io::Result<()> {
        self.validate()?;
        if change_mode && let Some(dark) = self.dark_mode {
            preferences.dark_appearance = dark;
        }
        let page = &mut preferences.page_view;
        if let Some(colors) = &self.editor_colors {
            page.paper_color = colors.paper;
            page.fixed_width_background = colors.fixed_width_background;
        }
        if let Some(background) = &self.page_background {
            page.background = background.color;
        }
        if let Some(colors) = &self.reference_colors {
            page.reference_paper_color = colors.paper;
            page.reference_background = colors.background;
        }
        Ok(())
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Choose a theme file.",
            ));
        }
        let mut bytes = Vec::new();
        file.take(MAX_THEME_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_THEME_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Theme exceeds 64 KiB.",
            ));
        }
        let theme: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        theme.validate()?;
        Ok(theme)
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        crate::writing::write_output(&bytes, path)
    }

    fn validate(&self) -> io::Result<()> {
        if self.version != FORMAT_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unsupported theme format version.",
            ));
        }
        if self.dark_mode.is_none()
            && self.editor_colors.is_none()
            && self.page_background.is_none()
            && self.reference_colors.is_none()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The theme has no appearance categories.",
            ));
        }
        Ok(())
    }
}
