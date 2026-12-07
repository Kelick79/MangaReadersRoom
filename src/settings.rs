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

/// Image quality defaults: Lanczos-2 in linear light with a light unsharp mask, which keeps
/// screen-tone dots and thin lines crisp when a large scan is shrunk to the window.
pub const DEFAULT_HIGH_QUALITY: bool = true;
pub const DEFAULT_SHARPEN: f32 = 0.15;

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
    /// Taken off the "continue reading" row; opening the book again puts it back.
    #[serde(default)]
    pub off_continue: bool,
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
    /// Face inside `custom_font` when it is a collection (.ttc).
    pub custom_font_index: u32,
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
            custom_font_index: 0,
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

/// How the library sidebar was left: folded sections and opened folders.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LibraryUi {
    /// Section ids that are folded ("lists", "folders").
    pub collapsed: Vec<String>,
    /// Folders opened in the tree (library folders are open unless listed in `closed`).
    pub open_folders: Vec<PathBuf>,
    pub closed_roots: Vec<PathBuf>,
}

/// A remembered place in a book.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bookmark {
    pub book: PathBuf,
    /// Comic page (first page of the spread).
    #[serde(default)]
    pub page: usize,
    /// Text novels: byte offset of the first character on screen.
    #[serde(default)]
    pub text_offset: usize,
    /// Text novels: the first words on screen, shown in the list.
    #[serde(default)]
    pub excerpt: String,
    #[serde(default)]
    pub note: String,
    pub created: u64,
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
    /// Sub-folders of library folders that are not scanned.
    #[serde(default)]
    pub excluded: Vec<PathBuf>,
    /// "보기 예약": books to read next, in the reader's order.
    #[serde(default)]
    pub queue: Vec<PathBuf>,
    /// Series ratings (1 to 5), keyed by the stack's group.
    #[serde(default)]
    pub series_ratings: HashMap<String, u8>,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
    /// What each archive holds: its volume folders, or nothing when it is one book.
    #[serde(default)]
    pub archives: HashMap<String, Vec<String>>,
    /// PDFs whose text layer has been checked (image book or text book), so the check
    /// runs once per file, in the background.
    #[serde(default)]
    pub pdf_checked: std::collections::HashSet<PathBuf>,
    /// The reader's own grouping ("이 시리즈에 합치기 / 시리즈에서 빼기"), by book path:
    /// the stack's group and series name. Kept across rescans.
    #[serde(default)]
    pub series_overrides: HashMap<String, (String, String)>,
    /// The reader's own volume order inside a series, by group.
    #[serde(default)]
    pub volume_order: HashMap<String, Vec<PathBuf>>,
    #[serde(default)]
    pub library_ui: LibraryUi,
    /// "AI Smart 도서 정보" switches.
    #[serde(default)]
    pub meta_prefs: crate::meta::MetaPrefs,
    /// Looked-up series information (its own file, `metadata.json`).
    #[serde(skip)]
    pub meta: crate::meta::MetaStore,
    /// Bumped on every change, so views can cache what they compute from the library.
    #[serde(skip)]
    pub rev: u64,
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
                high_quality: DEFAULT_HIGH_QUALITY,
                sharpen: DEFAULT_SHARPEN,
                ..Default::default()
            });
        s.meta = crate::meta::MetaStore::load(&data_dir());
        s.path = path;
        // names are re-read on every start, so better naming rules apply to old libraries
        for e in &mut s.entries {
            e.refresh();
        }
        s.regroup();
        s
    }

    /// Group the library into stacks: folder names, then the reader's own merges.
    pub fn regroup(&mut self) {
        crate::library::regroup(&mut self.entries);
        if !self.series_overrides.is_empty() {
            for e in &mut self.entries {
                if let Some((g, series)) = self.series_overrides.get(&Self::key(&e.path)) {
                    e.group = g.clone();
                    e.series = series.clone();
                }
            }
        }
        self.touch();
    }

    /// Note that the library changed (views recompute what they cached).
    pub fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    /// Put books into the stack `group` (named `series`), or with an empty group take
    /// them out of whatever stack they were in.
    pub fn set_series(&mut self, books: &[PathBuf], group: &str, series: &str) {
        for b in books {
            let Some(e) = self.entries.iter().find(|e| &e.path == b) else {
                continue;
            };
            let (g, s) = if group.is_empty() {
                (format!("one:{}", b.display()), e.title.clone())
            } else {
                (group.to_string(), series.to_string())
            };
            self.series_overrides.insert(Self::key(b), (g, s));
        }
        self.regroup();
    }

    /// The books of a stack in reading order: the reader's own order if set, else by
    /// volume number and name. Books new to the stack follow the ordered ones.
    pub fn volumes(&self, group: &str) -> Vec<&crate::library::Entry> {
        let mut vols: Vec<&crate::library::Entry> =
            self.entries.iter().filter(|e| e.group == group).collect();
        // numbered volumes first; extras without a number ("일러스트", "외전") after them
        vols.sort_by(|a, b| {
            (a.volume.is_none(), a.volume)
                .cmp(&(b.volume.is_none(), b.volume))
                .then_with(|| natord::compare_ignore_case(&a.title, &b.title))
        });
        if let Some(order) = self.volume_order.get(group) {
            let pos = |e: &crate::library::Entry| {
                order
                    .iter()
                    .position(|p| p == &e.path)
                    .unwrap_or(usize::MAX)
            };
            vols.sort_by_key(|e| pos(e)); // stable: unordered keep their volume order
        }
        vols
    }

    /// The next (`delta` = 1) or previous (-1) volume of a library book, in the stack's
    /// reading order. `None` if the book is not in the library or has no neighbour.
    pub fn neighbour(&self, book: &Path, delta: isize) -> Option<PathBuf> {
        let e = self.entries.iter().find(|e| e.path == book)?;
        let vols: Vec<&crate::library::Entry> = self
            .volumes(&e.group)
            .into_iter()
            .filter(|v| v.kind == e.kind && !v.hidden)
            .collect();
        let i = vols.iter().position(|v| v.path == book)? as isize + delta;
        (i >= 0).then(|| vols.get(i as usize).map(|v| v.path.clone()))?
    }

    /// Mark books read (finished) or unread. Unread forgets that they were opened, so
    /// they show under "안 읽음"; the page they were on is kept.
    pub fn mark_read(&mut self, books: &[PathBuf], read: bool) {
        let now = now_secs();
        for b in books {
            let st = self.books.entry(Self::key(b)).or_insert_with(|| BookState {
                layout: self.default_layout.clone(),
                ..Default::default()
            });
            st.finished = read;
            if read {
                if st.last_opened == 0 {
                    st.last_opened = now;
                }
            } else {
                st.last_opened = 0;
            }
        }
        self.touch();
    }

    /// Serialises now and writes on a background thread, so saving after every page
    /// turn never stalls the reader.
    pub fn save(&mut self) {
        self.rev = self.rev.wrapping_add(1);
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
        } else if self.meta_prefs.auto_direction
            && let Some(rtl) = self.meta.rtl_for(&self.series_key(book))
        {
            // the work's country of origin: Japanese right to left, others left to right
            opts.rtl = rtl;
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
        if b.last_opened == 0 && !b.finished {
            return None;
        }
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
