//! Background decoding.
//!
//! * A small pool of worker threads decodes pages in the priority order the viewer asks
//!   for (current spread first, then the next spreads, then the previous one).
//! * Each decoded page carries a full mip chain built here, off the UI thread, with a
//!   gamma-correct 2x2 box filter. The GPU shader then only ever has to downscale by
//!   less than 2x from the nearest level, which keeps high-quality filtering cheap.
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

pub enum Event {
    Decoded(DecodedPage),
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

struct Shared {
    queue: Mutex<Queue>,
    cv: Condvar,
    max_dim: u32,
    wake: Box<dyn Fn() + Send + Sync>,
    tx: Mutex<Sender<Event>>,
}

pub struct Decoder {
    shared: Arc<Shared>,
    pub events: Receiver<Event>,
    generation: AtomicU64,
    scan_cancel: Mutex<Arc<AtomicBool>>,
}

impl Decoder {
    /// `max_dim`: largest texture side the GPU accepts. `wake` is called after each event
    /// so the UI can repaint.
    pub fn new(max_dim: u32, wake: impl Fn() + Send + Sync + 'static) -> Self {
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

fn send(shared: &Shared, ev: Event) {
    let _ = shared.tx.lock().unwrap().send(ev);
    (shared.wake)();
}

fn worker(shared: Arc<Shared>) {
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
        let result = source
            .read(index)
            .map_err(|e| e.to_string())
            .and_then(|bytes| decode_with_mips(&bytes, shared.max_dim));
        {
            let mut q = shared.queue.lock().unwrap();
            if q.generation == generation {
                q.in_flight.remove(&index);
            }
        }
        match result {
            Ok((orig_size, levels)) => send(
                &shared,
                Event::Decoded(DecodedPage {
                    generation,
                    index,
                    orig_size,
                    levels,
                }),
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

fn scan_sizes(
    shared: Arc<Shared>,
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

fn probe_size(src: &dyn PageSource, index: usize) -> Option<(u32, u32)> {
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

pub fn decode_with_mips(bytes: &[u8], max_dim: u32) -> Result<((u32, u32), Vec<Level>), String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let orig = (img.width(), img.height());
    let rgba = img.into_rgba8();
    let mut level = Level {
        width: rgba.width(),
        height: rgba.height(),
        pixels: rgba.into_raw(),
    };
    while level.width.max(level.height) > max_dim {
        level = halve(&level);
    }
    let mut levels = vec![level];
    // Stop once the level is small; nobody reads a manga page at 64px.
    while {
        let l = levels.last().unwrap();
        l.width.max(l.height) > 128 && l.width > 1 && l.height > 1
    } {
        let next = halve(levels.last().unwrap());
        levels.push(next);
    }
    Ok((orig, levels))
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
}
