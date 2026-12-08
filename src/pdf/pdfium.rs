//! pdfium, for the PDF pages that are not plain embedded pictures.
//!
//! The library (`pdfium.dll` / `libpdfium.so`) ships next to the exe and is loaded the
//! first time a page needs it, so the app starts and reads image books without it. All
//! pdfium calls are serialised behind one lock (pdfium is not thread-safe).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use pdfium_render::prelude::*;

static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

fn library_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        v.push(d);
    }
    if let Ok(d) = std::env::current_dir() {
        v.push(d);
    }
    v
}

pub fn library() -> Result<&'static Pdfium, String> {
    PDFIUM
        .get_or_init(|| {
            let mut last = String::new();
            for dir in library_dirs() {
                let p = Pdfium::pdfium_platform_library_name_at_path(&dir);
                if !p.exists() {
                    continue;
                }
                match Pdfium::bind_to_library(&p) {
                    Ok(b) => {
                        log::info!("pdfium loaded from {}", p.display());
                        return Ok(Pdfium::new(b));
                    }
                    Err(e) => last = format!("{}: {e}", p.display()),
                }
            }
            log::warn!("pdfium not available {last}");
            Err(crate::i18n::t("err.pdfium_missing").to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Whether the pdfium library has been found and loaded (without trying to load it).
pub fn is_loaded() -> bool {
    matches!(PDFIUM.get(), Some(Ok(_)))
}

pub struct Document {
    doc: Mutex<PdfDocument<'static>>,
}

impl Document {
    pub fn open(path: &Path) -> Result<Self, String> {
        let lib = library()?;
        let doc = lib
            .load_pdf_from_file(path, None)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self {
            doc: Mutex::new(doc),
        })
    }

    /// Page sizes in points, after the page's own rotation.
    pub fn page_sizes(&self) -> Vec<(f64, f64)> {
        let doc = self.doc.lock().unwrap();
        let pages = doc.pages();
        (0..pages.len())
            .map(|i| match pages.page_size(i) {
                Ok(r) => (r.width().value as f64, r.height().value as f64),
                Err(_) => (595.0, 842.0),
            })
            .collect()
    }

    /// Render page `i` to exactly `w` x `h` RGB pixels on white.
    pub fn render(&self, i: usize, w: u32, h: u32) -> Result<(Vec<u8>, u32, u32), String> {
        let doc = self.doc.lock().unwrap();
        let page = doc
            .pages()
            .get(i as PdfPageIndex)
            .map_err(|e| e.to_string())?;
        let cfg = PdfRenderConfig::new()
            .set_fixed_size(w as Pixels, h as Pixels)
            .set_clear_color(PdfColor::WHITE)
            .render_form_data(true);
        let bmp = page.render_with_config(&cfg).map_err(|e| e.to_string())?;
        let (bw, bh) = (bmp.width() as u32, bmp.height() as u32);
        let rgba = bmp.as_rgba_bytes();
        let mut rgb = Vec::with_capacity((bw * bh * 3) as usize);
        for px in rgba.chunks_exact(4) {
            rgb.extend_from_slice(&px[..3]);
        }
        Ok((rgb, bw, bh))
    }

    /// Render page `i` to `w` x `h` opaque RGBA pixels on white, for reading. The page
    /// is tens of megabytes, so pdfium's buffer is used as it is instead of being
    /// copied from format to format.
    pub fn render_rgba(&self, i: usize, w: u32, h: u32) -> Result<(Vec<u8>, u32, u32), String> {
        let doc = self.doc.lock().unwrap();
        let page = doc
            .pages()
            .get(i as PdfPageIndex)
            .map_err(|e| e.to_string())?;
        // "reverse byte order" makes pdfium write RGBA instead of its native BGRA
        let cfg = PdfRenderConfig::new()
            .set_fixed_size(w as Pixels, h as Pixels)
            .set_clear_color(PdfColor::WHITE)
            .set_reverse_byte_order(true)
            .render_form_data(true);
        let bmp = page.render_with_config(&cfg).map_err(|e| e.to_string())?;
        let (bw, bh) = (bmp.width() as u32, bmp.height() as u32);
        let four = matches!(
            bmp.format(),
            Ok(PdfBitmapFormat::BGRA | PdfBitmapFormat::BGRx)
        );
        let mut px = bmp.as_raw_bytes();
        if !four || px.len() != (bw * bh * 4) as usize {
            // an unusual layout (padded rows, three bytes a pixel): let the library sort it out
            return Ok((bmp.as_rgba_bytes(), bw, bh));
        }
        drop(doc);
        // the fourth byte is unused in pdfium's "BGRx": make the page opaque
        for p in px.chunks_exact_mut(4) {
            p[3] = 255;
        }
        Ok((px, bw, bh))
    }
}
