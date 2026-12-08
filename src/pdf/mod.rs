//! PDF books.
//!
//! Most manga and comic PDFs are scans: every page is one picture, usually a JPEG. Those
//! pictures are handed to the decoder exactly as they are stored in the file, which is
//! the fastest path and loses nothing. Pages that are anything else (JPEG 2000, fax or
//! JBIG2 black-and-white scans, real text, vector art) are rendered by pdfium, which is
//! loaded only the first time such a page is needed (see [`pdfium`]).

mod content;
pub mod pdfium;
pub mod syntax;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use syntax::{Doc, Obj, Page};

use crate::source::PageSource;

/// Height in pixels of pages rendered by pdfium (sharp on a 4K screen in two-page mode,
/// and the GPU mip chain makes it cheap to show smaller).
const RENDER_HEIGHT: f64 = 2600.0;
const RENDER_MAX_WIDTH: f64 = 4000.0;

/// How one page is turned into pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    /// The page is one embedded JPEG: pass its bytes through untouched.
    Jpeg { offset: u64, len: u64 },
    /// One embedded uncompressed or Flate-compressed bitmap.
    Bitmap {
        obj: u32,
        width: u32,
        height: u32,
        /// 1 (gray) or 3 (RGB)
        channels: u8,
        /// 1 or 8
        bits: u8,
        /// For 1-bit images: the PDF's Decode array maps 0 to white.
        inverted: bool,
    },
    /// Let pdfium draw the page.
    Render,
}

/// What the scanner learned about a page.
#[derive(Clone, Debug)]
pub struct PageFacts {
    pub plan: Plan,
    /// One picture covers (nearly) the whole page.
    pub full_page_image: bool,
    /// The page shows text that is meant to be seen (not an invisible OCR layer).
    pub visible_text: bool,
}

struct Slot {
    page: Option<Page>,
    /// Size in points after rotation, for the layout before any decoding.
    size_pt: (f64, f64),
    facts: OnceLock<PageFacts>,
}

pub struct PdfSource {
    path: PathBuf,
    doc: Option<Arc<Doc>>,
    pages: Vec<Slot>,
    names: Vec<String>,
    pdfium: OnceLock<Result<pdfium::Document, String>>,
    /// The catalog's /ViewerPreferences /Direction, when it says R2L or L2R.
    direction_rtl: Option<bool>,
}

impl PdfSource {
    pub fn open(path: &Path) -> io::Result<Self> {
        let parsed = Doc::open(path).and_then(|d| {
            let pages = d.pages(usize::MAX)?;
            Ok((d, pages))
        });
        let (doc, slots, pdfium_doc) = match parsed {
            Ok((doc, pages)) if !pages.is_empty() => {
                let slots: Vec<Slot> = pages
                    .into_iter()
                    .map(|p| {
                        let (w, h) = (p.width(), p.height());
                        let size_pt = if p.rotate % 180 == 90 { (h, w) } else { (w, h) };
                        Slot {
                            page: Some(p),
                            size_pt,
                            facts: OnceLock::new(),
                        }
                    })
                    .collect();
                (Some(Arc::new(doc)), slots, OnceLock::new())
            }
            other => {
                // Our reader could not follow this file (encrypted, damaged ...): pdfium
                // does everything, if it is there.
                let why = match other {
                    Err(e) => e.to_string(),
                    Ok(_) => "no pages".into(),
                };
                log::info!(
                    "{}: native PDF reader gave up ({why}); using pdfium",
                    path.display()
                );
                let d = pdfium::Document::open(path).map_err(io::Error::other)?;
                let slots: Vec<Slot> = d
                    .page_sizes()
                    .into_iter()
                    .map(|size_pt| Slot {
                        page: None,
                        size_pt,
                        facts: OnceLock::from(PageFacts {
                            plan: Plan::Render,
                            full_page_image: false,
                            visible_text: false,
                        }),
                    })
                    .collect();
                let cell = OnceLock::new();
                let _ = cell.set(Ok(d));
                (None, slots, cell)
            }
        };
        let direction_rtl = doc.as_ref().and_then(|d| reading_direction(d));
        let digits = slots.len().to_string().len();
        let names = (1..=slots.len())
            .map(|i| format!("{i:0digits$}.page"))
            .collect();
        Ok(Self {
            path: path.to_path_buf(),
            doc,
            pages: slots,
            names,
            pdfium: pdfium_doc,
            direction_rtl,
        })
    }

    pub fn facts(&self, i: usize) -> &PageFacts {
        self.pages[i].facts.get_or_init(|| {
            match (&self.doc, &self.pages[i].page) {
                (Some(doc), Some(p)) => analyse(doc, p),
                _ => None,
            }
            .unwrap_or(PageFacts {
                plan: Plan::Render,
                full_page_image: false,
                visible_text: false,
            })
        })
    }

    fn render_size(&self, i: usize) -> (u32, u32) {
        let (w, h) = self.pages[i].size_pt;
        let (w, h) = (w.max(1.0), h.max(1.0));
        let scale = (RENDER_HEIGHT / h).min(RENDER_MAX_WIDTH / w);
        (
            (w * scale).round().max(1.0) as u32,
            (h * scale).round().max(1.0) as u32,
        )
    }

    fn pdfium(&self) -> io::Result<&pdfium::Document> {
        self.pdfium
            .get_or_init(|| pdfium::Document::open(&self.path))
            .as_ref()
            .map_err(|e| io::Error::other(e.clone()))
    }

    fn render(&self, i: usize) -> io::Result<Vec<u8>> {
        let (w, h) = self.render_size(i);
        let (rgb, w, h) = self.pdfium()?.render(i, w, h).map_err(io::Error::other)?;
        Ok(pnm(&rgb, w, h, 3))
    }

    /// Page `i` as a picture about `height` pixels tall, for a cover: embedded pictures
    /// are decoded as they are, pages pdfium has to draw are drawn at that size.
    pub fn cover(&self, i: usize, height: u32) -> Option<image::DynamicImage> {
        if self.facts(i).plan == Plan::Render {
            let (w, h) = self.pages[i].size_pt;
            let h_px = height.max(16);
            let w_px = ((w / h.max(1.0)) * h_px as f64).round().max(1.0) as u32;
            let (rgb, w, h) = self.pdfium().ok()?.render(i, w_px, h_px).ok()?;
            return image::RgbImage::from_raw(w, h, rgb).map(image::DynamicImage::ImageRgb8);
        }
        image::load_from_memory(&self.read(i).ok()?).ok()
    }

    fn bitmap(&self, i: usize, plan: &Plan) -> Result<Vec<u8>, syntax::Error> {
        let Plan::Bitmap {
            obj,
            width,
            height,
            channels,
            bits,
            inverted,
        } = *plan
        else {
            unreachable!()
        };
        let doc = self
            .doc
            .as_ref()
            .ok_or(syntax::Error::Syntax("no document"))?;
        let data = doc.stream_decoded(&*doc.get(obj)?)?;
        let _ = i;
        let (w, h, c) = (width as usize, height as usize, channels as usize);
        let pixels = if bits == 8 {
            let need = w * h * c;
            if data.len() < need {
                return Err(syntax::Error::Syntax("short image data"));
            }
            data[..need].to_vec()
        } else {
            // 1 bit per pixel, rows padded to whole bytes; 0 = black unless inverted
            let row = w.div_ceil(8);
            if data.len() < row * h {
                return Err(syntax::Error::Syntax("short image data"));
            }
            let mut out = Vec::with_capacity(w * h);
            for y in 0..h {
                let r = &data[y * row..(y + 1) * row];
                for x in 0..w {
                    let bit = r[x / 8] >> (7 - x % 8) & 1;
                    let white = (bit == 1) != inverted;
                    out.push(if white { 255 } else { 0 });
                }
            }
            out
        };
        Ok(pnm(&pixels, width, height, c as u8))
    }

    /// True for a PDF that is a text book rather than a picture book (see [`is_text_book`]).
    pub fn looks_like_text(&self) -> bool {
        let n = self.pages.len();
        if self.doc.is_none() || n == 0 {
            return false;
        }
        verdict(sample(n).into_iter().map(|i| self.facts(i)))
    }
}

/// The document's declared reading direction (`/ViewerPreferences << /Direction /R2L >>`).
fn reading_direction(doc: &Doc) -> Option<bool> {
    let root = doc.dict(doc.trailer.get("Root")?).ok()?;
    let vp = doc.dict(root.get("ViewerPreferences")?).ok()?;
    match doc.resolve(vp.get("Direction")?).ok()?.as_name()? {
        b"R2L" => Some(true),
        b"L2R" => Some(false),
        _ => None,
    }
}

/// Spread up to 8 page indices over the book, skipping the cover when there is a choice.
fn sample(n: usize) -> Vec<usize> {
    if n <= 8 {
        return (0..n).collect();
    }
    let mut v: Vec<usize> = (0..8).map(|k| 1 + k * (n - 2) / 7).collect();
    v.dedup();
    v
}

fn verdict<'a>(facts: impl Iterator<Item = &'a PageFacts>) -> bool {
    let (mut pictures, mut texts, mut total) = (0, 0, 0);
    for f in facts {
        total += 1;
        if f.full_page_image {
            pictures += 1;
        } else if f.visible_text {
            texts += 1;
        }
    }
    // A scan with an OCR layer is still a picture book: only pages without a full-page
    // picture and with visible text count as text.
    total > 0 && texts * 2 > total && pictures * 2 < total
}

/// Does this PDF have a real text layer, i.e. is it a text book rather than a scan?
/// Reads only the file's index and a few sampled pages. Unreadable PDFs answer false.
pub fn is_text_book(path: &Path) -> bool {
    let Ok(doc) = Doc::open(path) else {
        return false;
    };
    // Only the sampled pages are needed, but their indices depend on the page count,
    // which the catalog's /Count gives without walking the tree.
    let count = doc
        .dict(doc.trailer.get("Root").unwrap_or(&Obj::Null))
        .ok()
        .and_then(|r| doc.dict(r.get("Pages")?).ok())
        .and_then(|p| p.get("Count")?.as_int())
        .unwrap_or(8)
        .max(1) as usize;
    let idx = sample(count);
    let last = idx.last().copied().unwrap_or(0);
    let Ok(pages) = doc.pages(last + 1) else {
        return false;
    };
    let facts: Vec<PageFacts> = idx
        .iter()
        .filter_map(|&i| pages.get(i))
        .filter_map(|p| analyse(&doc, p))
        .collect();
    verdict(facts.iter())
}

/// Binary PGM (1 channel) or PPM (3 channels).
fn pnm(pixels: &[u8], w: u32, h: u32, channels: u8) -> Vec<u8> {
    let magic = if channels == 1 { "P5" } else { "P6" };
    let mut out = format!("{magic}\n{w} {h}\n255\n").into_bytes();
    out.extend_from_slice(pixels);
    out
}

/// Work out how to show a page: is it one picture we can pass straight through?
fn analyse(doc: &Doc, page: &Page) -> Option<PageFacts> {
    let resources = page
        .resources
        .as_ref()
        .and_then(|r| doc.dict(r).ok())
        .unwrap_or_default();
    let xobjects = resources
        .get("XObject")
        .and_then(|x| doc.dict(x).ok())
        .unwrap_or_default();

    // Concatenate the content stream(s).
    let mut content = Vec::new();
    let contents = doc
        .resolve(page.dict.get("Contents").unwrap_or(&Obj::Null))
        .ok()?;
    let parts: Vec<Obj> = match contents {
        Obj::Array(a) => a,
        Obj::Null => vec![],
        o => vec![o],
    };
    for p in parts {
        let s = match p {
            Obj::Ref(n, _) => (*doc.get(n).ok()?).clone(),
            o => o,
        };
        content.extend(doc.stream_decoded(&s).ok()?);
        content.push(b'\n');
        if content.len() > 4 << 20 {
            break;
        }
    }
    let summary = content::scan(&content);

    let render = |full_page_image| {
        Some(PageFacts {
            plan: Plan::Render,
            full_page_image,
            visible_text: summary.visible_text,
        })
    };
    // Exactly one picture drawn, nothing else that pdfium would have to draw on top.
    if summary.draws.len() != 1 || summary.inline_image {
        return render(false);
    }
    let (name, bbox) = &summary.draws[0];
    let xo_ref = xobjects.get(std::str::from_utf8(name).ok()?)?;
    let obj_num = match xo_ref {
        Obj::Ref(n, _) => Some(*n),
        _ => None,
    };
    let xo = doc.resolve(xo_ref).ok()?;
    let Obj::Stream(d, data) = &xo else {
        return render(false);
    };
    if !d.get("Subtype").is_some_and(|s| s.is_name("Image")) {
        // a Form XObject: could be anything
        return render(false);
    }
    let width = doc.resolve(d.get("Width")?).ok()?.as_int()?.max(0) as u32;
    let height = doc.resolve(d.get("Height")?).ok()?.as_int()?.max(0) as u32;

    // Does it cover the page? Compare the drawn box with the visible page area.
    let r = page.rect;
    let page_area = (r[2] - r[0]) * (r[3] - r[1]);
    let ix0 = bbox[0].max(r[0]);
    let iy0 = bbox[1].max(r[1]);
    let ix1 = bbox[2].min(r[2]);
    let iy1 = bbox[3].min(r[3]);
    let covered = ((ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0)) / page_area.max(1.0);
    let full = covered > 0.9 && width >= 300 && height >= 300;
    if !full || summary.visible_text || summary.other_paint_after_image || page.rotate != 0 {
        return render(full);
    }
    // Rotated or mirrored placement would need transforming; leave it to pdfium.
    if !summary.upright {
        return render(full);
    }

    if d.get("ImageMask").is_some_and(|m| m == &Obj::Bool(true))
        || d.get("SMask").is_some()
        || d.get("Mask").is_some()
    {
        return render(full);
    }
    let filters = syntax::filter_names(d, doc).ok()?;
    let cs = doc
        .resolve(d.get("ColorSpace").unwrap_or(&Obj::Null))
        .ok()?;
    let channels = colour_channels(doc, &cs);
    let bits = doc
        .resolve(d.get("BitsPerComponent").unwrap_or(&Obj::Int(8)))
        .ok()?
        .as_int()
        .unwrap_or(8);
    let decode = doc
        .resolve(d.get("Decode").unwrap_or(&Obj::Null))
        .ok()?
        .as_array()
        .map(|a| a.iter().filter_map(Obj::as_f64).collect::<Vec<_>>());

    let plan = match filters.last().map(Vec::as_slice) {
        Some(b"DCTDecode" | b"DCT")
            if filters.len() == 1 && matches!(channels, Some(1 | 3)) && decode.is_none() =>
        {
            let syntax::StreamData::File { offset, len } = *data;
            Plan::Jpeg { offset, len }
        }
        None | Some(b"FlateDecode" | b"Fl")
            if filters.iter().all(|f| f == b"FlateDecode" || f == b"Fl") =>
        {
            let inverted = match decode.as_deref() {
                None => false,
                Some([a, b]) if *a == 0.0 && *b == 1.0 => false,
                Some([a, b]) if *a == 1.0 && *b == 0.0 && bits == 1 => true,
                _ => return render(full),
            };
            match (channels, bits, obj_num) {
                (Some(c @ (1 | 3)), 8, Some(obj)) if !inverted => Plan::Bitmap {
                    obj,
                    width,
                    height,
                    channels: c,
                    bits: 8,
                    inverted,
                },
                (Some(1), 1, Some(obj)) => Plan::Bitmap {
                    obj,
                    width,
                    height,
                    channels: 1,
                    bits: 1,
                    inverted,
                },
                _ => return render(full),
            }
        }
        // JPEG 2000, CCITT fax, JBIG2 ...
        _ => return render(full),
    };
    Some(PageFacts {
        plan,
        full_page_image: true,
        visible_text: false,
    })
}

/// Channel count of a colour space we can pass through, or None (CMYK, indexed, Lab ...).
fn colour_channels(doc: &Doc, cs: &Obj) -> Option<u8> {
    match cs {
        Obj::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"G" | b"CalGray" => Some(1),
            b"DeviceRGB" | b"RGB" | b"CalRGB" => Some(3),
            _ => None,
        },
        Obj::Array(a) => {
            let kind = a.first()?.as_name()?;
            match kind {
                b"ICCBased" => {
                    let n = doc.dict(a.get(1)?).ok()?.get("N")?.as_int()?;
                    match n {
                        1 => Some(1),
                        3 => Some(3),
                        _ => None,
                    }
                }
                b"CalGray" => Some(1),
                b"CalRGB" => Some(3),
                _ => None,
            }
        }
        // DCT images may leave it out; the JPEG itself says what it is.
        Obj::Null => Some(3),
        _ => None,
    }
}

impl PageSource for PdfSource {
    fn id(&self) -> &Path {
        &self.path
    }
    fn title(&self) -> String {
        self.path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
    fn len(&self) -> usize {
        self.pages.len()
    }
    fn page_name(&self, i: usize) -> &str {
        &self.names[i]
    }
    fn read(&self, i: usize) -> io::Result<Vec<u8>> {
        let plan = self.facts(i).plan.clone();
        let direct = match &plan {
            Plan::Jpeg { offset, len } => self
                .doc
                .as_ref()
                .map(|d| d.read_at(*offset, *len as usize))
                .transpose()
                .map_err(|e| e.to_string()),
            Plan::Bitmap { .. } => self.bitmap(i, &plan).map(Some).map_err(|e| e.to_string()),
            Plan::Render => Ok(None),
        };
        match direct {
            Ok(Some(bytes)) => Ok(bytes),
            Ok(None) => self.render(i),
            Err(e) => {
                log::warn!(
                    "{} page {}: {e}; rendering with pdfium",
                    self.path.display(),
                    i + 1
                );
                self.render(i)
            }
        }
    }
    fn read_pixels(&self, i: usize) -> Option<io::Result<crate::source::Pixels>> {
        if self.facts(i).plan != Plan::Render {
            return None;
        }
        let (w, h) = self.render_size(i);
        let page = self.pdfium().and_then(|d| {
            d.render_rgba(i, w, h)
                .map(|(rgba, width, height)| crate::source::Pixels {
                    width,
                    height,
                    rgba,
                })
                .map_err(io::Error::other)
        });
        Some(page)
    }
    fn read_head(&self, i: usize, max: usize) -> io::Result<Vec<u8>> {
        match &self.facts(i).plan {
            Plan::Jpeg { offset, len } => match &self.doc {
                Some(d) => d
                    .read_at(*offset, (*len as usize).min(max))
                    .map_err(io::Error::other),
                None => Ok(Vec::new()),
            },
            // A PNM header is enough for the size probe; no need to inflate or render.
            Plan::Bitmap {
                width,
                height,
                channels,
                ..
            } => Ok(pnm(&[], *width, *height, *channels)),
            Plan::Render => {
                let (w, h) = self.render_size(i);
                Ok(pnm(&[], w, h, 3))
            }
        }
    }
    fn is_text_book(&self) -> bool {
        self.looks_like_text()
    }
    fn prefers_rtl(&self) -> Option<bool> {
        self.direction_rtl
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page PDF whose page is `image` (a stream dict body + data), drawn by `content`.
    fn tiny_pdf(image_dict: &str, image: &[u8], content: &str, extra_catalog: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        let mut obj = |out: &mut Vec<u8>, body: Vec<u8>| {
            offs.push(out.len());
            out.extend(format!("{} 0 obj\n", offs.len()).bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        };
        obj(
            &mut out,
            format!("<< /Type /Catalog /Pages 2 0 R {extra_catalog} >>").into_bytes(),
        );
        obj(
            &mut out,
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 300 400] >>".to_vec(),
        );
        obj(
            &mut out,
            b"<< /Type /Page /Parent 2 0 R /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>"
                .to_vec(),
        );
        obj(
            &mut out,
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len() + 0
            )
            .into_bytes(),
        );
        let mut img = format!(
            "<< /Type /XObject /Subtype /Image {image_dict} /Length {} >>\nstream\n",
            image.len()
        )
        .into_bytes();
        img.extend_from_slice(image);
        img.extend(b"\nendstream");
        obj(&mut out, img);
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offs.len() + 1).bytes());
        for o in &offs {
            out.extend(format!("{o:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                offs.len() + 1
            )
            .bytes(),
        );
        out
    }

    fn write(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mrr-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn scanned_jpeg_page_passes_through() {
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(600, 800, image::Rgb([200, 10, 10]))
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let pdf = tiny_pdf(
            "/Width 600 /Height 800 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode",
            &jpeg,
            "q 300 0 0 400 0 0 cm /Im0 Do Q",
            "/ViewerPreferences << /Direction /R2L >>",
        );
        let p = write("スキャン 第1巻.pdf", &pdf);
        let src = PdfSource::open(&p).unwrap();
        assert_eq!(src.len(), 1);
        assert!(matches!(src.facts(0).plan, Plan::Jpeg { .. }));
        assert_eq!(src.read(0).unwrap(), jpeg);
        assert_eq!(src.prefers_rtl(), Some(true));
        assert!(!is_text_book(&p));
    }

    #[test]
    fn gray_flate_page_becomes_pgm() {
        use std::io::Write;
        let px: Vec<u8> = (0..400 * 500).map(|i| (i % 251) as u8).collect();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&px).unwrap();
        let data = z.finish().unwrap();
        let pdf = tiny_pdf(
            "/Width 400 /Height 500 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode",
            &data,
            "q 300 0 0 400 0 0 cm /Im0 Do Q BT 3 Tr (ocr) Tj ET",
            "",
        );
        let p = write("gray.pdf", &pdf);
        let src = PdfSource::open(&p).unwrap();
        assert!(matches!(src.facts(0).plan, Plan::Bitmap { bits: 8, .. }));
        let img = image::load_from_memory(&src.read(0).unwrap())
            .unwrap()
            .into_luma8();
        assert_eq!(img.dimensions(), (400, 500));
        assert_eq!(img.as_raw(), &px);
        // the size probe needs only the header
        let head = src.read_head(0, 64).unwrap();
        let dims = image::ImageReader::new(std::io::Cursor::new(head))
            .with_guessed_format()
            .unwrap()
            .into_dimensions()
            .unwrap();
        assert_eq!(dims, (400, 500));
    }

    #[test]
    fn small_or_partial_pictures_are_rendered() {
        let pdf = tiny_pdf(
            "/Width 600 /Height 800 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode",
            b"not really a jpeg",
            "q 100 0 0 120 20 20 cm /Im0 Do Q BT /F1 12 Tf (Chapter 1) Tj ET",
            "",
        );
        let p = write("partial.pdf", &pdf);
        let src = PdfSource::open(&p).unwrap();
        let f = src.facts(0);
        assert_eq!(f.plan, Plan::Render);
        assert!(!f.full_page_image && f.visible_text);
        assert!(is_text_book(&p));
    }
}
