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
    /// How pages fit the window in this book; `None` = series or global default.
    #[serde(default)]
    pub fit: Option<Fit>,
    /// The reader chose "this book only": layout and fit no longer follow the series.
    #[serde(default)]
    pub own_layout: bool,
}

/// `wide_ratio` that never treats a page as an already-joined spread.
pub const NEVER_WIDE: f32 = 1.0e6;

/// How a page (or spread) is sized to the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Fit {
    /// The whole spread is visible.
    #[default]
    Page,
    Width,
    Height,
    /// One image pixel per screen pixel.
    Original,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Backdrop {
    /// Near-black at night, paper at day.
    #[default]
    Theme,
    Black,
    Gray,
    Paper,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ClickZones {
    /// Left half / right half (direction follows the book).
    #[default]
    Halves,
    /// Only the outer thirds turn pages; the middle does nothing.
    Edges,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WheelMode {
    /// Scroll a page that does not fit first, then turn.
    #[default]
    ScrollThenTurn,
    Turn,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NextVolume {
    /// At the last page, say so once; the next "next" opens the following volume.
    #[default]
    Confirm,
    Immediate,
    Never,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Resume {
    #[default]
    Continue,
    FromStart,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Startup {
    #[default]
    Library,
    LastBook,
}

/// Global viewing and control preferences (the settings window).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ViewPrefs {
    pub fit: Fit,
    pub backdrop: Backdrop,
    pub upscale_small: bool,
    pub auto_wide_single: bool,
    /// Gap between the two pages of a spread, in points.
    pub spread_gap: f32,
    pub gutter_shadow: bool,
    pub page_turn_anim: bool,
    pub page_number: bool,
    pub click_zones: ClickZones,
    pub wheel: WheelMode,
    pub next_volume: NextVolume,
    pub resume: Resume,
    pub startup: Startup,
}

impl Default for ViewPrefs {
    fn default() -> Self {
        Self {
            fit: Fit::Page,
            backdrop: Backdrop::Theme,
            upscale_small: true,
            auto_wide_single: true,
            spread_gap: 0.0,
            gutter_shadow: true,
            page_turn_anim: false,
            page_number: false,
            click_zones: ClickZones::Halves,
            wheel: WheelMode::ScrollThenTurn,
            next_volume: NextVolume::Confirm,
            resume: Resume::Continue,
            startup: Startup::Library,
        }
    }
}

/// What a series remembers, so volume 2 opens the way volume 1 was read.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SeriesPrefs {
    pub mode: crate::layout::ViewMode,
    pub rtl: bool,
    pub cover_alone: bool,
    #[serde(default)]
    pub fit: Option<Fit>,
}

/// Where the current value of a book's view setting comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefSource {
    Default,
    Series,
    Book,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UiTheme {
    /// Follow Windows' light/dark setting.
    #[default]
    System,
    /// "Night library": graphite.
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
    #[serde(default)]
    pub view: ViewPrefs,
    /// Keyed by `library::series_key`.
    #[serde(default)]
    pub series: HashMap<String, SeriesPrefs>,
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
        // names are re-read on every start, so better naming rules apply to old libraries
        for e in &mut s.entries {
            e.refresh();
        }
        crate::library::regroup(&mut s.entries);
        s
    }

    /// Serialises now and writes on a background thread, so saving after every page
    /// turn never stalls the reader.
    pub fn save(&self) {
        static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let Ok(bytes) = serde_json::to_vec(self) else {
            return;
        };
        let path = self.path.clone();
        std::thread::spawn(move || {
            let _guard = WRITE.lock();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            // write-then-rename so a crash never leaves a truncated library file
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        });
    }

    /// Writes synchronously (on exit, so the process does not end mid-write).
    pub fn save_now(&self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(bytes) = serde_json::to_vec(self)
            && std::fs::write(&tmp, bytes).is_ok()
        {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    /// How a comic opens: the book's own choice, else its series', else the defaults.
    /// Pages the reader re-paired in this book (`forced_single`) always stay.
    pub fn resolve_view(&self, book: &Path) -> (LayoutOpts, Fit, PrefSource) {
        let saved = self.books.get(&Self::key(book));
        if let Some(b) = saved.filter(|b| b.own_layout) {
            return (
                b.layout.clone(),
                b.fit.unwrap_or(self.view.fit),
                PrefSource::Book,
            );
        }
        let mut opts = LayoutOpts {
            forced_single: Default::default(),
            ..self.default_layout.clone()
        };
        let mut fit = self.view.fit;
        let mut src = PrefSource::Default;
        let series = self
            .series
            .get(&self.series_key(book))
            .or_else(|| self.series.get(&crate::library::legacy_series_key(book)));
        if let Some(s) = series {
            opts.mode = s.mode;
            opts.rtl = s.rtl;
            opts.cover_alone = s.cover_alone;
            fit = s.fit.unwrap_or(fit);
            src = PrefSource::Series;
        }
        if let Some(b) = saved {
            opts.forced_single = b.layout.forced_single.clone();
        }
        // (finite on purpose: JSON cannot hold infinity)
        opts.wide_ratio = if self.view.auto_wide_single {
            1.0
        } else {
            NEVER_WIDE
        };
        (opts, fit, src)
    }

    /// Remember a view change for every volume of the book's series.
    pub fn remember_series(&mut self, book: &Path, opts: &LayoutOpts, fit: Fit) {
        self.series.insert(
            self.series_key(book),
            SeriesPrefs {
                mode: opts.mode,
                rtl: opts.rtl,
                cover_alone: opts.cover_alone,
                fit: (fit != self.view.fit).then_some(fit),
            },
        );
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

    /// The stack a book belongs to: the library's (which may have been regrouped by
    /// folder), else what its path says.
    pub fn series_key(&self, book: &Path) -> String {
        self.entries
            .iter()
            .find(|e| e.path == book)
            .map(|e| e.group.clone())
            .unwrap_or_else(|| crate::library::series_key(book))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::ViewMode;

    #[test]
    fn view_inherits_default_then_series_then_book() {
        let mut s = Store::default();
        let v1 = Path::new("/m/One Piece 01.zip");
        let v2 = Path::new("/m/One Piece 02.zip");
        // nothing saved: the defaults (spread, RTL, cover alone)
        let (o, fit, src) = s.resolve_view(v1);
        assert_eq!(
            (o.mode, o.rtl, o.cover_alone),
            (ViewMode::Double, true, true)
        );
        assert_eq!((fit, src), (Fit::Page, PrefSource::Default));
        // a change in volume 1 carries over to volume 2
        let mut changed = o.clone();
        changed.rtl = false;
        s.remember_series(v1, &changed, Fit::Width);
        let (o2, fit2, src2) = s.resolve_view(v2);
        assert!(!o2.rtl);
        assert_eq!((fit2, src2), (Fit::Width, PrefSource::Series));
        // "this book only" wins over the series
        let mut own = LayoutOpts {
            mode: ViewMode::Single,
            ..Default::default()
        };
        own.forced_single.insert(7);
        s.books.insert(
            Store::key(v2),
            BookState {
                layout: own,
                own_layout: true,
                fit: Some(Fit::Height),
                ..Default::default()
            },
        );
        let (o3, fit3, src3) = s.resolve_view(v2);
        assert_eq!(
            (o3.mode, fit3, src3),
            (ViewMode::Single, Fit::Height, PrefSource::Book)
        );
        // re-paired pages stay with the book even when it follows the series
        s.books.get_mut(&Store::key(v2)).unwrap().own_layout = false;
        let (o4, _, src4) = s.resolve_view(v2);
        assert!(o4.forced_single.contains(&7));
        assert_eq!(src4, PrefSource::Series);
    }

    #[test]
    fn never_wide_survives_json() {
        let mut s = Store::default();
        s.view.auto_wide_single = false;
        let (o, _, _) = s.resolve_view(Path::new("/a/b.zip"));
        let json = serde_json::to_string(&o).unwrap();
        let back: LayoutOpts = serde_json::from_str(&json).unwrap();
        assert_eq!(back.wide_ratio, NEVER_WIDE);
    }
}
