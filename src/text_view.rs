//! Paginated, book-like text reader.
//!
//! The reading position is a byte offset into the text, so changing the font, size or
//! window never loses your place. Pages are computed on the fly from that anchor,
//! paragraph by paragraph, so opening a 10 MB novel costs nothing up front.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Galley, Pos2, Rect,
    Stroke, text::LayoutJob, text::LayoutSection, text::TextFormat,
};

use manga_readers_room::settings::{TextFont, TextStyle, TextTheme};
use manga_readers_room::text::TextDoc;

pub struct Palette {
    pub bg: Color32,
    pub fg: Color32,
    pub dim: Color32,
}

pub fn palette(t: TextTheme) -> Palette {
    match t {
        TextTheme::Paper => Palette {
            bg: Color32::from_rgb(0xFB, 0xF8, 0xF1),
            fg: Color32::from_rgb(0x2B, 0x2A, 0x28),
            dim: Color32::from_rgb(0xA8, 0xA2, 0x96),
        },
        // Lighter, less yellow paper with a deep brown ink (9.2:1, was 7.2:1), in the
        // family of the Kindle and Apple Books sepia pages.
        TextTheme::Sepia => Palette {
            bg: Color32::from_rgb(0xF5, 0xEC, 0xD9),
            fg: Color32::from_rgb(0x4A, 0x3B, 0x2C),
            dim: Color32::from_rgb(0xA8, 0x93, 0x76),
        },
        // The app's graphite night with warm grey ink, never pure white on black.
        TextTheme::Dark => Palette {
            bg: Color32::from_rgb(0x1C, 0x1C, 0x1F),
            fg: Color32::from_rgb(0xD2, 0xCD, 0xC3),
            dim: Color32::from_rgb(0x76, 0x72, 0x6B),
        },
        // OLED black with a dimmed warm grey (9.5:1) so it doesn't glare in the dark.
        TextTheme::Black => Palette {
            bg: Color32::BLACK,
            fg: Color32::from_rgb(0xB3, 0xAE, 0xA5),
            dim: Color32::from_rgb(0x5E, 0x5B, 0x56),
        },
    }
}

/// Sections for a justified paragraph laid out unjustified as `g`: inner word spaces of
/// every line but the last get the line's slack as extra letter spacing.
fn justify_sections(
    g: &Galley,
    text: &str,
    width: f32,
    size: f32,
    indent: f32,
    format: &TextFormat,
    // Also returns how wide the widest line-ending space is: egui keeps a line only when its
    // trailing space fits too, so the second layout pass needs that much more room.
) -> (Vec<LayoutSection>, f32) {
    let mut trailing = 0.0f32;
    let offs: Vec<usize> = text
        .char_indices()
        .map(|(b, _)| b)
        .chain(std::iter::once(text.len()))
        .collect();
    // (byte start, byte end, extra spacing after each glyph)
    let mut spans: Vec<(usize, usize, f32)> = Vec::new();
    let mut push = |a: usize, b: usize, e: f32| {
        if a >= b {
            return;
        }
        match spans.last_mut() {
            Some(last) if last.1 == a && (last.2 - e).abs() < 1e-3 => last.1 = b,
            _ => spans.push((a, b, e)),
        }
    };
    let mut c = 0usize;
    let last = g.rows.len() - 1;
    for (ri, placed) in g.rows.iter().enumerate() {
        let glyphs = &placed.row.glyphs;
        let n = placed.char_count_including_newline().0;
        let first_ink = glyphs.iter().position(|q| !q.chr.is_whitespace());
        let last_ink = glyphs.iter().rposition(|q| !q.chr.is_whitespace());
        let (Some(f), Some(l)) = (first_ink, last_ink) else {
            push(
                offs[c.min(offs.len() - 1)],
                offs[(c + n).min(offs.len() - 1)],
                0.0,
            );
            c += n;
            continue;
        };
        let used = placed.pos.x + glyphs[l].logical_rect().max.x;
        if let Some(q) = glyphs.last() {
            trailing = trailing.max(q.logical_rect().max.x - glyphs[l].logical_rect().max.x);
        }
        let slack = width - used;
        let spaces = glyphs[f..=l].iter().filter(|q| q.chr == ' ').count();
        let byte = |k: usize| offs[(c + k).min(offs.len() - 1)];
        if ri == last || slack <= 0.5 {
            push(byte(0), byte(n), 0.0);
        } else if spaces > 0 {
            let e = slack / spaces as f32;
            // a nearly empty line would turn into a few words with huge gaps: leave it ragged
            let e = if e > size * 2.5 { 0.0 } else { e };
            for k in 0..n {
                let inner = k > f && k < l && glyphs.get(k).is_some_and(|q| q.chr == ' ');
                push(byte(k), byte(k + 1), if inner { e } else { 0.0 });
            }
        } else if l > f {
            let e = (slack / (l - f) as f32).min(size * 0.5);
            push(byte(0), byte(l), e);
            push(byte(l), byte(n), 0.0);
        } else {
            push(byte(0), byte(n), 0.0);
        }
        c += n;
    }
    if spans.is_empty() || spans.last().unwrap().1 < text.len() {
        let a = spans.last().map_or(0, |s| s.1);
        spans.push((a, text.len(), 0.0));
    }
    let sections = spans
        .into_iter()
        .enumerate()
        .map(|(i, (a, b, e))| LayoutSection {
            leading_space: if i == 0 { indent } else { 0.0 },
            byte_range: egui::text::ByteIndex(a)..egui::text::ByteIndex(b),
            format: TextFormat {
                extra_letter_spacing: e,
                ..format.clone()
            },
            wrap_indent: 0.0,
        })
        .collect();
    (sections, trailing)
}

/// Position: (paragraph, byte offset inside it), always at a row start when produced here.
pub type Pos = (usize, usize);

pub struct TextBook {
    pub path: PathBuf,
    pub doc: TextDoc,
    pub pos: Pos,
    cache: HashMap<usize, Arc<Galley>>,
    cache_key: Option<(u32, u64)>,
    /// Where the page after the current one starts (from the last frame).
    next: Option<Pos>,
    /// Distance in "screens" to move on the next frame (needs layout, so deferred).
    pending: isize,
    pub show_toc: bool,
    /// Page starts we came from, so "back" returns exactly where "forward" left.
    history: Vec<Pos>,
    /// egui rebuilds its glyph atlas when the text options change (light and dark
    /// visuals use different ones) or when the atlas fills up. Galleys we keep across
    /// frames then point at glyphs that are gone, and the page draws blank or garbled.
    atlas: Option<(egui::epaint::text::TextOptions, f32)>,
}

impl TextBook {
    pub fn open(path: &Path, offset: usize) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        let doc = TextDoc::from_bytes(&bytes);
        let pos = doc.from_offset(offset.min(doc.total_len()));
        Ok(Self {
            path: path.to_path_buf(),
            doc,
            pos,
            cache: HashMap::new(),
            cache_key: None,
            next: None,
            pending: 0,
            show_toc: false,
            history: Vec::new(),
            atlas: None,
        })
    }

    /// The paragraph before `p`, skipping blank ones, is a chapter heading.
    fn heading_above(&self, p: usize) -> bool {
        (0..p)
            .rev()
            .find(|&i| !self.doc.paras[i].is_empty())
            .is_some_and(|i| self.doc.is_chapter(i))
    }

    /// Forget laid-out paragraphs (their glyphs may no longer exist).
    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    pub fn title(&self) -> String {
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn offset(&self) -> usize {
        self.doc.to_offset(self.pos.0, self.pos.1)
    }

    /// The last page is on screen (known only after the book has been drawn).
    pub fn at_end(&self) -> bool {
        self.next.is_none() && !self.cache.is_empty()
    }

    pub fn progress(&self) -> f32 {
        self.offset() as f32 / self.doc.total_len().max(1) as f32
    }

    pub fn turn(&mut self, delta: isize) {
        self.pending += delta;
    }

    pub fn jump_para(&mut self, para: usize) {
        self.pos = (para.min(self.doc.paras.len() - 1), 0);
        self.pending = 0;
        self.history.clear();
    }

    pub fn jump_fraction(&mut self, f: f32) {
        let off = (f.clamp(0.0, 1.0) * self.doc.total_len() as f32) as usize;
        let (p, _) = self.doc.from_offset(off);
        self.jump_para(p);
    }
}

// ---------------------------------------------------------------------------------------
// Fonts

const BODY: &str = "mrr-body";

/// Reading fonts, best first. Well-regarded free book faces are used when the reader has
/// installed them (Windows keeps per-user fonts in %LOCALAPPDATA%), then the system's own.
fn candidates(font: TextFont) -> Vec<(PathBuf, u32)> {
    let mut dirs = vec![PathBuf::from("C:/Windows/Fonts")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.insert(0, PathBuf::from(local).join("Microsoft/Windows/Fonts"));
    }
    let installed: &[&str] = match font {
        TextFont::Serif => &[
            "RIDIBatang.otf",               // 리디바탕
            "KoPubWorld Batang Medium.ttf", // KoPub월드바탕
            "KoPubWorldBatangMedium.ttf",
            "NotoSerifKR-Regular.otf", // 본명조 / Noto Serif KR
            "NotoSerifKR-Regular.ttf",
            "NanumMyeongjo.ttf", // 나눔명조
        ],
        TextFont::Sans => &[
            "Pretendard-Regular.otf",
            "Pretendard-Regular.ttf",
            "NotoSansKR-Regular.otf",
            "NotoSansKR-Regular.ttf",
            "NanumBarunGothic.ttf", // 나눔바른고딕
        ],
    };
    let system: &[(&str, u32)] = match font {
        TextFont::Serif => &[
            ("C:/Windows/Fonts/batang.ttc", 0),   // 바탕 (Korean)
            ("C:/Windows/Fonts/yumin.ttf", 0),    // 游明朝 (Japanese)
            ("C:/Windows/Fonts/msmincho.ttc", 0), // ＭＳ 明朝
            ("/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc", 1),
            ("/System/Library/Fonts/AppleMyungjo.ttf", 0),
            ("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc", 0),
        ],
        TextFont::Sans => &[
            ("C:/Windows/Fonts/malgun.ttf", 0),  // 맑은 고딕
            ("C:/Windows/Fonts/YuGothR.ttc", 0), // 游ゴシック
            ("C:/Windows/Fonts/meiryo.ttc", 0),
            ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 1),
            ("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
            ("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc", 0),
        ],
    };
    let mut out = Vec::new();
    // RIDIBatang ships next to the exe (fonts\RIDIBatang.otf, OFL); a source build without
    // it falls through to the faces below.
    if font == TextFont::Serif
        && let Some(p) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("fonts").join("RIDIBatang.otf")))
            .filter(|p| p.exists())
    {
        out.push((p, 0));
        out.extend(system.iter().map(|(p, i)| (PathBuf::from(p), *i)));
        return out;
    }
    // at most one of the optional faces: the rest of the chain is for missing glyphs
    if let Some(p) = installed
        .iter()
        .flat_map(|f| dirs.iter().map(move |d| d.join(f)))
        .find(|p| p.exists())
    {
        out.push((p, 0));
    }
    out.extend(system.iter().map(|(p, i)| (PathBuf::from(p), *i)));
    out
}

/// Install the reading font as its own family, in front of egui's default fonts.
/// Loads from the system's font folder: nothing is bundled with the app.
/// Returns a description of the font in use.
pub fn install_font(ctx: &egui::Context, style: &TextStyle) -> String {
    let mut defs = FontDefinitions::default();
    let mut chain: Vec<String> = Vec::new();
    let default_name = manga_readers_room::i18n::t("txt.default_font");
    let mut used = default_name.to_string();

    let mut try_load = |path: &Path, index: u32, defs: &mut FontDefinitions| -> bool {
        match std::fs::read(path) {
            Ok(bytes) => {
                let mut fd = FontData::from_owned(bytes);
                fd.index = index;
                let name = format!("{BODY}:{}", path.display());
                defs.font_data.insert(name.clone(), Arc::new(fd));
                chain.push(name);
                true
            }
            Err(_) => false,
        }
    };
    if let Some(p) = &style.custom_font
        && try_load(p, 0, &mut defs)
    {
        used = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    // Korean font first, then a Japanese one, so mixed text gets matching glyphs.
    for (path, index) in candidates(style.font) {
        let p = path.as_path();
        if p.exists() && try_load(p, index, &mut defs) && used == default_name {
            used = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
    }
    let mut family = chain;
    family.extend(defs.families[&FontFamily::Proportional].iter().cloned());
    defs.families.insert(FontFamily::Name(BODY.into()), family);
    add_cover_family(&mut defs);
    ctx.set_fonts(defs);
    used
}

/// The face placeholder covers set their titles in: the bundled RIDIBatang when it is
/// there (1.5 MB), otherwise the UI font. Never a large system CJK font, which would slow
/// every start for a decoration.
pub const COVER: &str = "mrr-cover";

fn bundled_serif() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("fonts").join("RIDIBatang.otf")))
        .filter(|p| p.exists())
}

fn add_cover_family(defs: &mut FontDefinitions) {
    let mut family = Vec::new();
    if let Some(bytes) = bundled_serif().and_then(|p| std::fs::read(p).ok()) {
        defs.font_data.insert(
            "mrr-cover:ridi".into(),
            Arc::new(FontData::from_owned(bytes)),
        );
        family.push("mrr-cover:ridi".to_string());
    }
    family.extend(defs.families[&FontFamily::Proportional].iter().cloned());
    defs.families.insert(FontFamily::Name(COVER.into()), family);
}

/// Fonts for the library, set once at start: egui's defaults plus the cover face.
pub fn install_ui_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    add_cover_family(&mut defs);
    ctx.set_fonts(defs);
}

// ---------------------------------------------------------------------------------------
// Layout

struct Metrics {
    col_w: f32,
    col_h: f32,
    cols: usize,
    line: f32,
    gap: f32,
}

fn style_hash(s: &TextStyle, fg: Color32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.size.to_bits().hash(&mut h);
    s.line_height.to_bits().hash(&mut h);
    s.justify.hash(&mut h);
    s.indent.hash(&mut h);
    fg.hash(&mut h);
    h.finish()
}

impl TextBook {
    fn galley(
        &mut self,
        painter: &egui::Painter,
        i: usize,
        m: &Metrics,
        s: &TextStyle,
        fg: Color32,
    ) -> Arc<Galley> {
        if let Some(g) = self.cache.get(&i) {
            return g.clone();
        }
        let text = self.doc.paras[i].clone();
        let heading = self.doc.is_chapter(i);
        let size = if heading {
            (s.size * 1.35).round()
        } else {
            s.size
        };
        let font_id = FontId::new(size, FontFamily::Name(BODY.into()));
        let format = TextFormat {
            font_id,
            color: fg,
            line_height: Some(if heading {
                (m.line * 1.35).round()
            } else {
                m.line
            }),
            ..Default::default()
        };
        let indent = if s.indent && !heading && !text.is_empty() {
            s.size
        } else {
            0.0
        };
        let mut job = LayoutJob {
            sections: vec![LayoutSection {
                leading_space: indent,
                byte_range: egui::text::ByteIndex(0)..egui::text::ByteIndex(text.len()),
                wrap_indent: 0.0,
                format: format.clone(),
            }],
            text,
            ..Default::default()
        };
        job.wrap.max_width = m.col_w;
        let mut g = painter.layout_job(job.clone());
        if s.justify && !heading && g.rows.len() > 1 {
            // egui's own justify adds whole pixels between every glyph, which letter-spaces
            // Latin and Hangul words ("s p e n t"). Set it like a book instead: the slack of
            // each line goes into its word spaces; lines without spaces (Japanese) spread it
            // evenly between characters.
            let (sections, trailing) =
                justify_sections(&g, &job.text, m.col_w, s.size, indent, &format);
            job.sections = sections;
            job.wrap.max_width = m.col_w + trailing + 0.5;
            g = painter.layout_job(job);
        }
        if self.cache.len() > 4000 {
            self.cache.clear();
        }
        self.cache.insert(i, g.clone());
        g
    }

    /// Byte offset where each row of paragraph `i` starts.
    fn row_starts(&self, i: usize, g: &Galley) -> Vec<usize> {
        let text = &self.doc.paras[i];
        let offs: Vec<usize> = text
            .char_indices()
            .map(|(b, _)| b)
            .chain(std::iter::once(text.len()))
            .collect();
        let mut consumed = 0usize;
        g.rows
            .iter()
            .map(|row| {
                let start = offs[consumed.min(offs.len() - 1)];
                consumed += row.char_count_including_newline().0;
                start
            })
            .collect()
    }

    fn para_rows(
        &mut self,
        painter: &egui::Painter,
        i: usize,
        m: &Metrics,
        s: &TextStyle,
        fg: Color32,
    ) -> (Arc<Galley>, Vec<usize>, Vec<f32>) {
        let g = self.galley(painter, i, m, s, fg);
        let starts = self.row_starts(i, &g);
        let heights = if self.doc.paras[i].is_empty() {
            vec![m.line * 0.5]
        } else {
            g.rows
                .iter()
                .map(|r| r.rect().height().max(m.line))
                .collect()
        };
        (g, starts, heights)
    }

    /// Fill one column starting at `from`. Returns draw items and the next position.
    #[allow(clippy::type_complexity)]
    fn fill(
        &mut self,
        painter: &egui::Painter,
        from: Pos,
        m: &Metrics,
        s: &TextStyle,
        fg: Color32,
    ) -> (Vec<(Arc<Galley>, f32, f32, f32)>, Option<Pos>) {
        let mut items = Vec::new();
        let mut y = 0.0;
        let (mut p, mut byte) = from;
        let n = self.doc.paras.len();
        while p < n {
            let (g, starts, heights) = self.para_rows(painter, p, m, s, fg);
            let r0 = starts.iter().rposition(|&b| b <= byte).unwrap_or(0);
            // Skip a blank paragraph at the very top of a column.
            if self.doc.paras[p].is_empty() && y == 0.0 {
                p += 1;
                byte = 0;
                continue;
            }
            // Chapters start on a fresh column, like a printed book.
            // ...unless a heading sits right above (a part title over a chapter title).
            if y > 0.0 && byte == 0 && self.doc.is_chapter(p) && !self.heading_above(p) {
                return (items, Some((p, 0)));
            }
            let mut r = r0;
            let top = y;
            while r < heights.len() {
                if y + heights[r] > m.col_h + 0.5 {
                    if r > r0 {
                        let (ry0, ry1) = row_span(&g, r0, r);
                        items.push((g.clone(), top, ry0, ry1));
                    }
                    return (items, Some((p, starts[r])));
                }
                y += heights[r];
                r += 1;
            }
            if !self.doc.paras[p].is_empty() {
                let (ry0, ry1) = row_span(&g, r0, r);
                items.push((g, top, ry0, ry1));
                y += m.gap;
            }
            p += 1;
            byte = 0;
        }
        (items, None)
    }

    /// Find where the page *before* `pos` starts, by walking rows backwards.
    fn back(
        &mut self,
        painter: &egui::Painter,
        pos: Pos,
        m: &Metrics,
        s: &TextStyle,
        fg: Color32,
    ) -> Pos {
        let mut cur = pos;
        for _ in 0..m.cols {
            let mut y = 0.0;
            let (mut p, mut byte) = cur;
            let mut first = true;
            'col: loop {
                let (_, starts, heights) = self.para_rows(painter, p, m, s, fg);
                let mut r = if first {
                    starts
                        .iter()
                        .position(|&b| b >= byte)
                        .unwrap_or(starts.len())
                } else {
                    if !self.doc.paras[p].is_empty() {
                        y += m.gap;
                    }
                    starts.len()
                };
                first = false;
                while r > 0 {
                    if y + heights[r - 1] > m.col_h + 0.5 {
                        // nothing more fits: the column starts at the row after this one
                        cur = if r < starts.len() {
                            (p, starts[r])
                        } else {
                            (p + 1, 0)
                        };
                        break 'col;
                    }
                    y += heights[r - 1];
                    r -= 1;
                    byte = starts[r];
                }
                if y > 0.0 && byte == 0 && self.doc.is_chapter(p) && !self.heading_above(p) {
                    cur = (p, 0);
                    break 'col;
                }
                if p == 0 {
                    return (0, 0);
                }
                p -= 1;
            }
        }
        cur
    }
}

fn row_span(g: &Galley, r0: usize, r1: usize) -> (f32, f32) {
    let y0 = g.rows[r0].rect().top();
    let y1 = g.rows[r1 - 1].rect().bottom();
    (y0, y1)
}

/// Draws the reader into the whole of `ui`. Returns true if the position changed.
pub fn draw(ui: &mut egui::Ui, book: &mut TextBook, s: &TextStyle) -> bool {
    let full = ui.max_rect();
    let pal = palette(s.theme);
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, pal.bg);

    let margin = (full.width().min(full.height()) * s.margin).max(16.0);
    let header = s.size * 1.6;
    let area = full.shrink2(egui::vec2(margin, margin * 0.6));
    let body = Rect::from_min_max(
        area.min + egui::vec2(0.0, header),
        area.max - egui::vec2(0.0, header),
    );
    let measure_w = s.size * s.measure;
    let cols = if s.two_page && area.width() > measure_w * 1.6 && area.width() > area.height() {
        2
    } else {
        1
    };
    let gutter = if cols == 2 { margin * 1.5 } else { 0.0 };
    let col_w = ((body.width() - gutter) / cols as f32).min(measure_w);
    let line = (s.size * s.line_height).round();
    let m = Metrics {
        col_w,
        col_h: (body.height() / line).floor() * line,
        cols,
        line,
        gap: (line * s.para_gap).round(),
    };
    // what the atlas was actually built with (the style may already have moved on)
    let (opts, fill) = ui
        .ctx()
        .fonts(|f| (*f.options(), f.font_atlas_fill_ratio()));
    if let Some((o, f)) = book.atlas
        && (o != opts || fill < f)
    {
        // the atlas was rebuilt since last frame: every cached galley is stale
        book.cache.clear();
    }
    let key = (col_w.to_bits(), style_hash(s, pal.fg));
    if book.cache_key != Some(key) {
        book.cache.clear();
        book.cache_key = Some(key);
        book.history.clear();
        // re-snap the anchor to a row start under the new layout
        let (p, b) = book.pos;
        let (_, starts, _) = book.para_rows(&painter, p, &m, s, pal.fg);
        book.pos = (
            p,
            starts.iter().rev().find(|&&x| x <= b).copied().unwrap_or(0),
        );
    }

    let before = book.pos;
    while book.pending > 0 {
        let (_, next) = layout_page(book, &painter, &m, s, pal.fg);
        match next {
            Some(n) => {
                book.history.push(book.pos);
                book.pos = n;
            }
            None => {
                book.pending = 0;
                break;
            }
        }
        book.pending -= 1;
    }
    while book.pending < 0 {
        book.pos = match book.history.pop() {
            Some(p) => p,
            None => book.back(&painter, book.pos, &m, s, pal.fg),
        };
        book.pending += 1;
    }

    let (columns, next) = layout_page(book, &painter, &m, s, pal.fg);
    book.next = next;

    let total_w = col_w * cols as f32 + gutter;
    let x0 = full.center().x - total_w / 2.0;
    for (ci, items) in columns.into_iter().enumerate() {
        let cx = x0 + ci as f32 * (col_w + gutter);
        for (g, top, ry0, ry1) in items {
            let clip = Rect::from_min_max(
                Pos2::new(cx - 4.0, body.top() + top),
                Pos2::new(cx + col_w + 4.0, body.top() + top + (ry1 - ry0) + 0.5),
            );
            painter.with_clip_rect(clip.intersect(full)).galley(
                Pos2::new(cx, body.top() + top - ry0),
                g,
                pal.fg,
            );
        }
    }
    if cols == 2 {
        let x = x0 + col_w + gutter / 2.0;
        painter.line_segment(
            [Pos2::new(x, body.top()), Pos2::new(x, body.bottom())],
            Stroke::new(1.0, pal.dim.gamma_multiply(0.35)),
        );
    }

    // Running head and folio, like a printed book.
    let small = FontId::new((s.size * 0.62).max(11.0), FontFamily::Name(BODY.into()));
    let head = book
        .doc
        .chapter_at(book.pos.0)
        .map(|c| c.title.clone())
        .unwrap_or_else(|| book.title());
    painter.text(
        Pos2::new(x0, area.top()),
        Align2::LEFT_TOP,
        head,
        small.clone(),
        pal.dim,
    );
    let pct = format!("{:.1}%", book.progress() * 100.0);
    painter.text(
        Pos2::new(x0 + total_w, area.bottom()),
        Align2::RIGHT_BOTTOM,
        pct,
        small.clone(),
        pal.dim,
    );
    painter.text(
        Pos2::new(x0, area.bottom()),
        Align2::LEFT_BOTTOM,
        book.doc.encoding,
        small,
        pal.dim,
    );

    book.atlas = Some(
        ui.ctx()
            .fonts(|f| (*f.options(), f.font_atlas_fill_ratio())),
    );
    book.pos != before
}

#[allow(clippy::type_complexity)]
fn layout_page(
    book: &mut TextBook,
    painter: &egui::Painter,
    m: &Metrics,
    s: &TextStyle,
    fg: Color32,
) -> (Vec<Vec<(Arc<Galley>, f32, f32, f32)>>, Option<Pos>) {
    let mut cols = Vec::new();
    let mut at = Some(book.pos);
    for _ in 0..m.cols {
        match at {
            Some(p) => {
                let (items, next) = book.fill(painter, p, m, s, fg);
                cols.push(items);
                at = next;
            }
            None => cols.push(Vec::new()),
        }
    }
    (cols, at)
}

/// Table of contents window. Returns a paragraph to jump to.
pub fn toc(ctx: &egui::Context, book: &mut TextBook) -> Option<usize> {
    let mut jump = None;
    let mut open = book.show_toc;
    egui::Window::new(manga_readers_room::i18n::t("txt.toc_title"))
        .open(&mut open)
        .default_width(320.0)
        .default_height(480.0)
        .show(ctx, |ui| {
            if book.doc.chapters.is_empty() {
                ui.label(manga_readers_room::i18n::t("txt.toc_empty"));
            }
            let cur = book.doc.chapter_at(book.pos.0).map(|c| c.para);
            egui::ScrollArea::vertical().show(ui, |ui| {
                for c in &book.doc.chapters {
                    if ui.selectable_label(Some(c.para) == cur, &c.title).clicked() {
                        jump = Some(c.para);
                    }
                }
            });
        });
    book.show_toc = open && jump.is_none();
    jump
}
