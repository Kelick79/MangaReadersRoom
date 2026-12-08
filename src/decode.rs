//! Background decoding.
//!
//! * A small pool of worker threads decodes pages in the priority order the viewer asks
//!   for (current spread first, then the next spreads, then the previous one).
//! * Each decoded page carries a full mip chain built here, off the UI thread, with a
//!   gamma-correct 2x2 box filter. The GPU shader then only ever has to downscale by
//!   less than 2x from the nearest level, which keeps high-quality filtering cheap.
//! * A finished page goes through the `finish` step the viewer supplies, still on the
//!   worker thread. The viewer uploads the page to the GPU there, so the tens of megabytes
//!   a page weighs are never copied on the UI thread.
//! * A separate scanner reads only image headers to learn every page's size, so the
//!   spread layout can detect wide (already joined) pages without decoding them.

use std::collections::{HashSet, VecDeque};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;

use crate::source::PageSource;

/// RGBA8 (sRGB) pixels.
pub struct Level {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct DecodedPage {
    pub generation: u64,
    pub index: usize,
    /// Size of the original image (level 0 may be smaller if it exceeded the GPU limit).
    pub orig_size: (u32, u32),
    pub levels: Vec<Level>,
}

impl DecodedPage {
    pub fn byte_size(&self) -> usize {
        self.levels.iter().map(|l| l.pixels.len()).sum()
    }
}

pub enum Event<T> {
    /// A page, as the viewer's `finish` step returned it.
    Decoded {
        generation: u64,
        index: usize,
        orig_size: (u32, u32),
        page: T,
    },
    Failed {
        generation: u64,
        index: usize,
        error: String,
    },
    Size {
        generation: u64,
        index: usize,
        size: (u32, u32),
    },
}

struct Queue {
    generation: u64,
    source: Option<Arc<dyn PageSource>>,
    wanted: VecDeque<usize>,
    in_flight: HashSet<usize>,
}

struct Shared<T> {
    queue: Mutex<Queue>,
    cv: Condvar,
    max_dim: u32,
    wake: Box<dyn Fn() + Send + Sync>,
    finish: Box<dyn Fn(DecodedPage) -> T + Send + Sync>,
    tx: Mutex<Sender<Event<T>>>,
}

pub struct Decoder<T> {
    shared: Arc<Shared<T>>,
    pub events: Receiver<Event<T>>,
    generation: AtomicU64,
    scan_cancel: Mutex<Arc<AtomicBool>>,
}

impl<T: Send + 'static> Decoder<T> {
    /// `max_dim`: largest texture side the GPU accepts. `wake` is called after each event
    /// so the UI can repaint. `finish` turns a decoded page into what the viewer keeps
    /// (a GPU texture); it runs on the worker thread.
    pub fn new(
        max_dim: u32,
        wake: impl Fn() + Send + Sync + 'static,
        finish: impl Fn(DecodedPage) -> T + Send + Sync + 'static,
    ) -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                generation: 0,
                source: None,
                wanted: VecDeque::new(),
                in_flight: HashSet::new(),
            }),
            cv: Condvar::new(),
            max_dim,
            wake: Box::new(wake),
            finish: Box::new(finish),
            tx: Mutex::new(tx),
        });
        let workers = thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1))
            .unwrap_or(2)
            .clamp(1, 4);
        for i in 0..workers {
            let s = shared.clone();
            thread::Builder::new()
                .name(format!("decode-{i}"))
                .spawn(move || worker(s))
                .expect("spawn decoder");
        }
        Self {
            shared,
            events: rx,
            generation: AtomicU64::new(0),
            scan_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
        }
    }

    /// Switch to a new book. Returns the generation tag carried by its events.
    pub fn set_source(&self, source: Arc<dyn PageSource>) -> u64 {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut q = self.shared.queue.lock().unwrap();
            q.generation = generation;
            q.source = Some(source.clone());
            q.wanted.clear();
            q.in_flight.clear();
        }
        // Restart the size scanner.
        let cancel = Arc::new(AtomicBool::new(false));
        let old = std::mem::replace(&mut *self.scan_cancel.lock().unwrap(), cancel.clone());
        old.store(true, Ordering::SeqCst);
        let shared = self.shared.clone();
        thread::Builder::new()
            .name("size-scan".into())
            .spawn(move || scan_sizes(shared, source, generation, cancel))
            .expect("spawn scanner");
        generation
    }

    /// Replace the wanted list (highest priority first). Pages already decoded should be
    /// left out by the caller.
    pub fn request(&self, pages: impl IntoIterator<Item = usize>) {
        let mut q = self.shared.queue.lock().unwrap();
        let in_flight = q.in_flight.clone();
        q.wanted = pages
            .into_iter()
            .filter(|p| !in_flight.contains(p))
            .collect();
        drop(q);
        self.shared.cv.notify_all();
    }
}

fn send<T>(shared: &Shared<T>, ev: Event<T>) {
    let _ = shared.tx.lock().unwrap().send(ev);
    (shared.wake)();
}

fn worker<T>(shared: Arc<Shared<T>>) {
    loop {
        let (generation, source, index) = {
            let mut q = shared.queue.lock().unwrap();
            loop {
                if let (Some(i), Some(src)) = (q.wanted.front().copied(), q.source.clone()) {
                    q.wanted.pop_front();
                    q.in_flight.insert(i);
                    break (q.generation, src, i);
                }
                q = shared.cv.wait(q).unwrap();
            }
        };
        let result = match source.read_pixels(index) {
            Some(page) => page
                .map_err(|e| e.to_string())
                .and_then(|p| mips_of_pixels(p, shared.max_dim)),
            None => source
                .read(index)
                .map_err(|e| e.to_string())
                .and_then(|bytes| decode_with_mips(&bytes, shared.max_dim)),
        };
        // The book was closed while this page was being decoded: nobody wants it, so it
        // is dropped here instead of being uploaded.
        let current = || shared.queue.lock().unwrap().generation == generation;
        let result = match result {
            Ok(_) if !current() => continue,
            Ok((orig_size, levels)) => {
                let page = (shared.finish)(DecodedPage {
                    generation,
                    index,
                    orig_size,
                    levels,
                });
                Ok((orig_size, page))
            }
            Err(e) => Err(e),
        };
        {
            let mut q = shared.queue.lock().unwrap();
            if q.generation == generation {
                q.in_flight.remove(&index);
            }
        }
        match result {
            Ok((orig_size, page)) => send(
                &shared,
                Event::Decoded {
                    generation,
                    index,
                    orig_size,
                    page,
                },
            ),
            Err(error) => send(
                &shared,
                Event::Failed {
                    generation,
                    index,
                    error,
                },
            ),
        }
    }
}

fn scan_sizes<T>(
    shared: Arc<Shared<T>>,
    src: Arc<dyn PageSource>,
    generation: u64,
    cancel: Arc<AtomicBool>,
) {
    for index in 0..src.len() {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        if let Some(size) = probe_size(src.as_ref(), index) {
            let _ = shared.tx.lock().unwrap().send(Event::Size {
                generation,
                index,
                size,
            });
        }
        // Wake the UI in batches; a repaint per page would be wasteful for big books.
        if index % 32 == 31 || index + 1 == src.len() {
            (shared.wake)();
        }
    }
}

/// Teaches the `image` crate the formats it has no built-in decoder for here: AVIF
/// (pure-Rust AV1 from `imgalifier-avif`) and JPEG XL (`jxl-oxide`). Cheap after the
/// first call.
pub fn ensure_formats() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        imgalifier_avif::register_decoding_hooks();
        jxl_oxide::integration::register_image_decoding_hook();
    });
}

fn probe_size(src: &dyn PageSource, index: usize) -> Option<(u32, u32)> {
    ensure_formats();
    let dims = |bytes: Vec<u8>| {
        image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()
    };
    // JPEG headers can sit behind a large EXIF block, so fall back to a full read.
    src.read_head(index, 64 * 1024)
        .ok()
        .and_then(dims)
        .or_else(|| src.read(index).ok().and_then(dims))
}

// ---------------------------------------------------------------------------------------
// Decoding + gamma-correct mip chain

/// Pixels straight from the decoder, before the mip chain.
enum Raw {
    /// One byte per pixel. Most manga pages: the whole chain is built on a quarter of
    /// the data and widened to RGBA at the end.
    Gray(u32, u32, Vec<u8>),
    Rgba(u32, u32, Vec<u8>),
}

pub fn decode_with_mips(bytes: &[u8], max_dim: u32) -> Result<((u32, u32), Vec<Level>), String> {
    ensure_formats();
    let raw = match decode_jpeg(bytes) {
        Some(raw) => raw,
        None => decode_any(bytes)?,
    };
    Ok(match raw {
        Raw::Gray(width, height, pixels) => {
            let (orig, chain) = chain(
                Gray {
                    width,
                    height,
                    pixels,
                },
                max_dim,
            );
            (orig, chain.iter().map(Gray::widen).collect())
        }
        Raw::Rgba(width, height, pixels) => chain(
            Level {
                width,
                height,
                pixels,
            },
            max_dim,
        ),
    })
}

/// The mip chain of a page that came as plain pixels (a page pdfium drew).
pub fn mips_of_pixels(
    p: crate::source::Pixels,
    max_dim: u32,
) -> Result<((u32, u32), Vec<Level>), String> {
    if p.rgba.len() != p.width as usize * p.height as usize * 4 || p.rgba.is_empty() {
        return Err("page pixels do not match the page size".into());
    }
    let level = Level {
        width: p.width,
        height: p.height,
        pixels: p.rgba,
    };
    Ok(chain(level, max_dim))
}

/// JPEG, decoded straight into the layout the mip chain wants. `None` for anything that
/// is not a plain JPEG (the general decoder then has its say, and reports the error).
fn decode_jpeg(bytes: &[u8]) -> Option<Raw> {
    use zune_core::colorspace::ColorSpace;
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let options = zune_core::options::DecoderOptions::default()
        .set_strict_mode(false)
        .set_max_width(usize::MAX)
        .set_max_height(usize::MAX);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(
        zune_core::bytestream::ZCursor::new(bytes),
        options,
    );
    d.decode_headers().ok()?;
    let (w, h) = d.dimensions()?;
    let gray = match d.input_colorspace()? {
        ColorSpace::Luma => true,
        ColorSpace::RGB | ColorSpace::YCbCr => false,
        // CMYK and the like: leave to the general decoder
        _ => return None,
    };
    let out = if gray {
        ColorSpace::Luma
    } else {
        ColorSpace::RGB
    };
    d.set_options(options.jpeg_set_out_colorspace(out));
    let pixels = d.decode().ok()?;
    let (w, h) = (w as u32, h as u32);
    let px = w as usize * h as usize;
    if gray {
        (pixels.len() == px).then_some(Raw::Gray(w, h, pixels))
    } else {
        (pixels.len() == px * 3).then(|| Raw::Rgba(w, h, rgb_to_rgba(&pixels)))
    }
}

/// Shrink a picture by a whole factor, averaging each `k` x `k` block: the quick first
/// step of making a cover out of a full-size page. Pictures that are not plain 8-bit
/// grey or RGB come back as they are.
pub fn box_reduce(img: image::DynamicImage, k: u32) -> image::DynamicImage {
    use image::DynamicImage::{ImageLuma8, ImageRgb8};
    if k < 2 {
        return img;
    }
    let (w, h) = (img.width() / k, img.height() / k);
    let channels = match &img {
        ImageLuma8(_) => 1,
        ImageRgb8(_) => 3,
        _ => return img,
    };
    if w == 0 || h == 0 {
        return img;
    }
    let src = img.as_bytes();
    let (k, c) = (k as usize, channels);
    let stride = img.width() as usize * c;
    let mut out = vec![0u8; w as usize * h as usize * c];
    let mut sums = vec![0u32; w as usize * c];
    let half = (k * k / 2) as u32;
    for (y, row) in out.chunks_exact_mut(w as usize * c).enumerate() {
        sums.fill(0);
        for line in src[y * k * stride..(y * k + k) * stride].chunks_exact(stride) {
            for (sum, block) in sums.chunks_exact_mut(c).zip(line.chunks_exact(k * c)) {
                for px in block.chunks_exact(c) {
                    for (s, &v) in sum.iter_mut().zip(px) {
                        *s += v as u32;
                    }
                }
            }
        }
        for (o, s) in row.iter_mut().zip(&sums) {
            *o = ((s + half) / (k * k) as u32) as u8;
        }
    }
    if c == 1 {
        ImageLuma8(image::GrayImage::from_raw(w, h, out).expect("size matches"))
    } else {
        ImageRgb8(image::RgbImage::from_raw(w, h, out).expect("size matches"))
    }
}

fn rgb_to_rgba(rgb: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; rgb.len() / 3 * 4];
    for (o, i) in out.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
        o.copy_from_slice(&[i[0], i[1], i[2], 255]);
    }
    out
}

fn decode_any(bytes: &[u8]) -> Result<Raw, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    Ok(match img {
        image::DynamicImage::ImageLuma8(g) => {
            let (w, h) = g.dimensions();
            Raw::Gray(w, h, g.into_raw())
        }
        image::DynamicImage::ImageRgb8(rgb) => {
            let (w, h) = rgb.dimensions();
            Raw::Rgba(w, h, rgb_to_rgba(rgb.as_raw()))
        }
        other => {
            let rgba = other.into_rgba8();
            let (w, h) = rgba.dimensions();
            Raw::Rgba(w, h, rgba.into_raw())
        }
    })
}

/// Something `halve` can shrink: the RGBA level, or its one-channel twin.
trait Halve: Sized {
    fn dims(&self) -> (u32, u32);
    fn halved(&self) -> Self;
}

impl Halve for Level {
    fn dims(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    fn halved(&self) -> Self {
        halve(self)
    }
}

struct Gray {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Halve for Gray {
    fn dims(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    /// Same arithmetic as [`halve`] on one channel, so a grey page comes out
    /// bit-for-bit as it would through the RGBA path.
    fn halved(&self) -> Self {
        let (to_lin, to_srgb) = lut();
        let (sw, sh) = (self.width as usize, self.height as usize);
        let (w, h) = ((sw / 2).max(1), (sh / 2).max(1));
        let mut out = vec![0u8; w * h];
        if sw >= 2 && sh >= 2 {
            for (y, row) in out.chunks_exact_mut(w).enumerate() {
                let (a, b) = self.pixels[y * 2 * sw..(y * 2 + 2) * sw].split_at(sw);
                for ((o, a), b) in row.iter_mut().zip(a.chunks_exact(2)).zip(b.chunks_exact(2)) {
                    let s = to_lin[a[0] as usize] as u32
                        + to_lin[a[1] as usize] as u32
                        + to_lin[b[0] as usize] as u32
                        + to_lin[b[1] as usize] as u32;
                    *o = to_srgb[(s >> 6) as usize];
                }
            }
        } else {
            // a one-pixel-wide or one-pixel-tall strip: the neighbour is the pixel itself
            for y in 0..h {
                let (y0, y1) = ((y * 2).min(sh - 1), (y * 2 + 1).min(sh - 1));
                for x in 0..w {
                    let (x0, x1) = ((x * 2).min(sw - 1), (x * 2 + 1).min(sw - 1));
                    let s: u32 = [(y0, x0), (y0, x1), (y1, x0), (y1, x1)]
                        .iter()
                        .map(|&(y, x)| to_lin[self.pixels[y * sw + x] as usize] as u32)
                        .sum();
                    out[y * w + x] = to_srgb[(s >> 6) as usize];
                }
            }
        }
        Gray {
            width: w as u32,
            height: h as u32,
            pixels: out,
        }
    }
}

impl Gray {
    fn widen(&self) -> Level {
        let mut pixels = vec![0u8; self.pixels.len() * 4];
        for (o, &v) in pixels.chunks_exact_mut(4).zip(&self.pixels) {
            o.copy_from_slice(&(0xFF00_0000u32 | (v as u32 * 0x0001_0101)).to_le_bytes());
        }
        Level {
            width: self.width,
            height: self.height,
            pixels,
        }
    }
}

/// Fit the page under the GPU limit, then halve down to a small last level.
fn chain<L: Halve>(mut level: L, max_dim: u32) -> ((u32, u32), Vec<L>) {
    let orig = level.dims();
    while level.dims().0.max(level.dims().1) > max_dim {
        level = level.halved();
    }
    let mut levels = vec![level];
    // Stop once the level is small; nobody reads a manga page at 64px.
    while {
        let (w, h) = levels.last().unwrap().dims();
        w.max(h) > 128 && w > 1 && h > 1
    } {
        let next = levels.last().unwrap().halved();
        levels.push(next);
    }
    (orig, levels)
}

fn lut() -> &'static ([u16; 256], [u8; 4096]) {
    static L: OnceLock<([u16; 256], [u8; 4096])> = OnceLock::new();
    L.get_or_init(|| {
        let to_lin = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let to_srgb = |l: f32| {
            if l <= 0.003_130_8 {
                l * 12.92
            } else {
                1.055 * l.powf(1.0 / 2.4) - 0.055
            }
        };
        let mut a = [0u16; 256];
        for (i, v) in a.iter_mut().enumerate() {
            *v = (to_lin(i as f32 / 255.0) * 65535.0).round() as u16;
        }
        let mut b = [0u8; 4096];
        for (i, v) in b.iter_mut().enumerate() {
            *v = (to_srgb((i as f32 + 0.5) / 4096.0) * 255.0).round() as u8;
        }
        (a, b)
    })
}

/// 2x2 box downscale in linear light (averaging sRGB values directly darkens fine
/// line art, which is most of what manga is).
pub fn halve(src: &Level) -> Level {
    let (to_lin, to_srgb) = lut();
    let w = (src.width / 2).max(1);
    let h = (src.height / 2).max(1);
    let sw = src.width as usize;
    let mut out = vec![0u8; (w * h * 4) as usize];
    if src.width >= 2 && src.height >= 2 {
        // the usual case, written so the compiler can drop every bounds check
        let stride = sw * 4;
        for (y, row) in out.chunks_exact_mut(w as usize * 4).enumerate() {
            let (a, b) = src.pixels[y * 2 * stride..(y * 2 + 2) * stride].split_at(stride);
            for ((o, a), b) in row
                .chunks_exact_mut(4)
                .zip(a.chunks_exact(8))
                .zip(b.chunks_exact(8))
            {
                for c in 0..3 {
                    let s = to_lin[a[c] as usize] as u32
                        + to_lin[a[c + 4] as usize] as u32
                        + to_lin[b[c] as usize] as u32
                        + to_lin[b[c + 4] as usize] as u32;
                    o[c] = to_srgb[(s >> 6) as usize];
                }
                let alpha = a[3] as u32 + a[7] as u32 + b[3] as u32 + b[7] as u32;
                o[3] = ((alpha + 2) / 4) as u8;
            }
        }
        return Level {
            width: w,
            height: h,
            pixels: out,
        };
    }
    for y in 0..h as usize {
        let y0 = (y * 2).min(src.height as usize - 1);
        let y1 = (y * 2 + 1).min(src.height as usize - 1);
        for x in 0..w as usize {
            let x0 = (x * 2).min(sw - 1);
            let x1 = (x * 2 + 1).min(sw - 1);
            let idx = [
                (y0 * sw + x0) * 4,
                (y0 * sw + x1) * 4,
                (y1 * sw + x0) * 4,
                (y1 * sw + x1) * 4,
            ];
            let o = (y * w as usize + x) * 4;
            for c in 0..3 {
                let s: u32 = idx
                    .iter()
                    .map(|&i| to_lin[src.pixels[i + c] as usize] as u32)
                    .sum();
                out[o + c] = to_srgb[((s / 4) >> 4) as usize];
            }
            let a: u32 = idx.iter().map(|&i| src.pixels[i + 3] as u32).sum();
            out[o + 3] = ((a + 2) / 4) as u8;
        }
    }
    Level {
        width: w,
        height: h,
        pixels: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halve_is_gamma_correct() {
        // Black and white checker averages to sRGB ~188, not 128.
        let px = [
            0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255,
        ];
        let l = halve(&Level {
            width: 2,
            height: 2,
            pixels: px.to_vec(),
        });
        assert_eq!((l.width, l.height), (1, 1));
        assert!((186..=190).contains(&l.pixels[0]), "{}", l.pixels[0]);
        assert_eq!(l.pixels[3], 255);
    }

    #[test]
    fn mip_chain_and_gpu_limit() {
        let img = image::RgbaImage::from_pixel(1000, 600, image::Rgba([10, 20, 30, 255]));
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let (orig, levels) = decode_with_mips(&png, 512).unwrap();
        assert_eq!(orig, (1000, 600));
        assert_eq!((levels[0].width, levels[0].height), (500, 300));
        assert_eq!((levels[1].width, levels[1].height), (250, 150));
        assert_eq!(
            levels
                .last()
                .unwrap()
                .width
                .max(levels.last().unwrap().height),
            125
        );
        // flat colour survives the round trip
        assert_eq!(&levels[2].pixels[..4], &[10, 20, 30, 255]);
    }

    /// The page as the general decoder and the plain RGBA chain give it: what every
    /// shortcut has to match.
    fn reference(bytes: &[u8], max_dim: u32) -> Vec<Level> {
        let rgba = image::load_from_memory(bytes).unwrap().into_rgba8();
        let level = Level {
            width: rgba.width(),
            height: rgba.height(),
            pixels: rgba.into_raw(),
        };
        chain(level, max_dim).1
    }

    fn encode(img: image::DynamicImage, f: image::ImageFormat) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), f).unwrap();
        out
    }

    fn same(bytes: &[u8], max_dim: u32) {
        let (_, got) = decode_with_mips(bytes, max_dim).unwrap();
        let want = reference(bytes, max_dim);
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(&want) {
            assert_eq!((g.width, g.height), (w.width, w.height));
            let n = g
                .pixels
                .iter()
                .zip(&w.pixels)
                .filter(|(a, b)| a != b)
                .count();
            let d = g
                .pixels
                .iter()
                .zip(&w.pixels)
                .map(|(a, b)| a.abs_diff(*b))
                .max();
            assert!(
                n == 0,
                "level {}x{} differs: {n} bytes, max {d:?}, len {}",
                g.width,
                g.height,
                bytes.len()
            );
        }
    }

    #[test]
    fn shortcuts_match_the_general_path() {
        use image::{DynamicImage, ImageFormat};
        // odd sizes too: the last column and row are dropped the same way
        for (w, h) in [(301, 203), (64, 300), (1, 300), (300, 1), (2, 2)] {
            let gray = image::GrayImage::from_fn(w, h, |x, y| {
                image::Luma([((x * 7 + y * 13) % 256) as u8])
            });
            let rgb = image::RgbImage::from_fn(w, h, |x, y| {
                image::Rgb([
                    (x * 5 % 256) as u8,
                    (y * 3 % 256) as u8,
                    ((x + y) % 256) as u8,
                ])
            });
            let rgba = image::RgbaImage::from_fn(w, h, |x, y| {
                image::Rgba([(x % 256) as u8, (y % 256) as u8, 9, ((x * y) % 256) as u8])
            });
            for max_dim in [16384, 100] {
                same(
                    &encode(DynamicImage::ImageLuma8(gray.clone()), ImageFormat::Png),
                    max_dim,
                );
                same(
                    &encode(DynamicImage::ImageLuma8(gray.clone()), ImageFormat::Jpeg),
                    max_dim,
                );
                same(
                    &encode(DynamicImage::ImageRgb8(rgb.clone()), ImageFormat::Png),
                    max_dim,
                );
                same(
                    &encode(DynamicImage::ImageRgb8(rgb.clone()), ImageFormat::Jpeg),
                    max_dim,
                );
                same(
                    &encode(DynamicImage::ImageRgba8(rgba.clone()), ImageFormat::Png),
                    max_dim,
                );
            }
        }
    }

    #[test]
    fn box_reduce_averages_blocks() {
        let g = image::GrayImage::from_fn(7, 5, |x, y| {
            image::Luma([if x < 2 && y < 2 { 100 } else { 0 }])
        });
        let r = box_reduce(image::DynamicImage::ImageLuma8(g), 2);
        assert_eq!((r.width(), r.height()), (3, 2));
        assert_eq!(r.as_bytes(), &[100, 0, 0, 0, 0, 0]);
        let c =
            image::RgbImage::from_fn(4, 4, |x, _| image::Rgb([if x < 2 { 10 } else { 30 }, 7, 0]));
        let r = box_reduce(image::DynamicImage::ImageRgb8(c), 4);
        assert_eq!(r.as_bytes(), &[20, 7, 0]);
    }

    #[test]
    fn broken_pictures_report_an_error() {
        assert!(decode_with_mips(b"\xFF\xD8 not really a jpeg", 4096).is_err());
        assert!(decode_with_mips(b"", 4096).is_err());
    }
}
