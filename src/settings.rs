//! Everything the app writes lives in ONE folder, so uninstalling is "delete the exe and
//! this folder" and the uninstaller can remove it completely.
//!
//! * Portable mode: if a file named `portable.txt` (or a `data` folder) sits next to the
//!   exe, data goes to `<exe dir>/data`. Nothing touches the registry or %APPDATA%.
//! * Otherwise: `%APPDATA%\MangaReadersRoom` on Windows (platform equivalent elsewhere).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::layout::LayoutOpts;

pub fn data_dir() -> PathBuf {
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        && (exe_dir.join("portable.txt").exists() || exe_dir.join("data").is_dir())
    {
        return exe_dir.join("data");
    }
    // %APPDATA%\MangaReadersRoom on Windows, ~/.config/MangaReadersRoom on Linux
    directories::BaseDirs::new()
        .map(|d| d.config_dir().join("MangaReadersRoom"))
        .unwrap_or_else(|| PathBuf::from("data"))
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct BookState {
    pub page: usize,
    pub page_count: usize,
    pub layout: LayoutOpts,
    /// Unix seconds; used to sort "recently read".
    pub last_opened: u64,
    /// Text novels: byte offset of the first character on screen.
    #[serde(default)]
    pub text_offset: usize,
    /// The last page (or spread) was on screen.
    #[serde(default)]
    pub finished: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UiTheme {
    /// Follow Windows' light/dark setting.
    #[default]
    System,
    /// "Night library": deep indigo.
    Night,
    /// "Day library": warm paper and wood.
    Day,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TextTheme {
    Paper,
    Sepia,
    Dark,
    Black,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TextFont {
    /// Serif / Myeongjo (바탕, 游明朝 …) found on the system
    Serif,
    /// Sans / Gothic (맑은 고딕, 游ゴシック …) found on the system
    Sans,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub theme: TextTheme,
    pub font: TextFont,
    /// A user-chosen .ttf/.otf/.ttc that overrides `font`.
    pub custom_font: Option<std::path::PathBuf>,
    pub size: f32,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    /// Extra space between paragraphs, in lines.
    pub para_gap: f32,
    /// Outer margin as a fraction of the window's shorter side.
    pub margin: f32,
    /// Maximum characters per line; long lines are hard to read.
    pub measure: f32,
    pub two_page: bool,
    pub justify: bool,
    pub indent: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            theme: TextTheme::Paper,
            font: TextFont::Serif,
            custom_font: None,
            size: 19.0,
            line_height: 1.8,
            para_gap: 0.35,
            margin: 0.06,
            measure: 36.0,
            two_page: true,
            justify: true,
            indent: false,
        }
    }
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Store {
    /// Defaults applied to books opened for the first time.
    pub default_layout: LayoutOpts,
    pub high_quality: bool,
    pub sharpen: f32,
    #[serde(default)]
    pub text_style: TextStyle,
    /// UI language code; `None` follows the OS language.
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub ui_theme: UiTheme,
    /// Library folders that are scanned for books.
    #[serde(default)]
    pub roots: Vec<PathBuf>,
    /// Every known book (scanned or opened at least once).
    #[serde(default)]
    pub entries: Vec<crate::library::Entry>,
    pub books: HashMap<String, BookState>,
    #[serde(skip)]
    path: PathBuf,
}

impl Store {
    pub fn load() -> Self {
        let path = data_dir().join("library.json");
        let mut s: Store = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| Store {
                high_quality: true,
                sharpen: 0.15,
                ..Default::default()
            });
        s.path = path;
        s
    }

    pub fn save(&self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // write-then-rename so a crash never leaves a truncated library file
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(bytes) = serde_json::to_vec_pretty(self)
            && std::fs::write(&tmp, bytes).is_ok()
        {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    /// Reading progress 0..=1 of a book, if it was ever opened.
    pub fn progress(&self, book: &Path) -> Option<f32> {
        let b = self.books.get(&Self::key(book))?;
        if b.finished {
            return Some(1.0);
        }
        if b.page_count == 0 {
            return Some(0.0);
        }
        let done = if b.text_offset > 0 {
            b.text_offset as f32 / b.page_count as f32
        } else if b.page_count > 1 {
            b.page as f32 / (b.page_count - 1) as f32
        } else {
            1.0
        };
        Some(done.clamp(0.0, 1.0))
    }

    /// Add a book to the library if it is not there yet.
    pub fn remember(&mut self, path: &Path, kind: crate::library::Kind) {
        if !self.entries.iter().any(|e| e.path == path) {
            let now = now_secs();
            self.entries
                .push(crate::library::Entry::new(path, kind, now));
        }
    }

    pub fn key(book: &Path) -> String {
        book.to_string_lossy().into_owned()
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
