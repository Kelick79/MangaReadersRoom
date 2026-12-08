//! Archives: ZIP/CBZ, RAR/CBR, 7z/CB7 and picture EPUBs, behind one page source.
//!
//! The format is read from the file's first bytes, not its extension: plenty of ".cbr"
//! files are really ZIPs and the other way round.
//!
//! Nothing is unpacked to disk. Archives whose entries are compressed one by one (ZIP,
//! most RARs, 7z made with "non-solid") are read entry by entry, on whichever worker
//! thread asks. In a *solid* archive (7z's default, RAR's "solid" option) an entry can
//! only be decoded after everything before it, so one background thread streams the
//! archive once from the start and hands each page out as soon as it is done
//! ([`SolidCache`]): the first page shows after only the entries before it are decoded,
//! not the whole book.

mod epub;
pub mod names;
mod rar;
mod sevenz;
mod zip;

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use crate::source::{IMAGE_EXTS, PageSource, has_ext};

pub use epub::EPUB_EXTS;

/// One file inside an archive. `index` is the backend's own handle for it.
pub struct Entry {
    pub name: String,
    pub index: usize,
}

/// What every archive format provides. Implementations must allow `read` from several
/// threads at once.
pub trait Backend: Send + Sync {
    /// The files (not folders) in archive order.
    fn entries(&self) -> &[Entry];
    fn read(&self, index: usize) -> io::Result<Vec<u8>>;
    fn read_head(&self, index: usize, max: usize) -> io::Result<Vec<u8>> {
        let mut v = self.read(index)?;
        v.truncate(max);
        Ok(v)
    }
    /// Decoding one entry means decoding the ones before it.
    fn is_solid(&self) -> bool {
        false
    }
    /// Decodes `wanted` (backend indices in archive order) in one pass, handing each to
    /// `each`; stops early when `each` returns false.
    fn stream(
        &self,
        wanted: &[usize],
        each: &mut dyn FnMut(usize, Vec<u8>) -> bool,
    ) -> io::Result<()> {
        for &i in wanted {
            if !each(i, self.read(i)?) {
                break;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    Rar,
    SevenZ,
}

/// The archive format from the first bytes of the file.
pub fn sniff(path: &Path) -> io::Result<Option<Format>> {
    let mut head = [0u8; 8];
    let n = File::open(path)?.read(&mut head)?;
    let head = &head[..n];
    Ok(
        if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
            Some(Format::Zip)
        } else if head.starts_with(b"Rar!\x1a\x07") {
            Some(Format::Rar)
        } else if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
            Some(Format::SevenZ)
        } else {
            None
        },
    )
}

pub fn open_backend(path: &Path) -> io::Result<Arc<dyn Backend>> {
    Ok(match sniff(path)? {
        Some(Format::Zip) => Arc::new(zip::ZipBackend::open(path)?),
        Some(Format::Rar) => Arc::new(rar::RarBackend::open(path)?),
        Some(Format::SevenZ) => Arc::new(sevenz::SevenZBackend::open(path)?),
        None => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                crate::i18n::tf("err.not_archive", &[&name]),
            ));
        }
    })
}

/// Is this entry a page? Skips folders, macOS resource forks and hidden files.
pub fn is_page_name(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    !name.ends_with('/')
        && !name.starts_with("__MACOSX")
        && !base.starts_with('.')
        && has_ext(base, IMAGE_EXTS)
}

/// The names of every page in an archive (header only: nothing is decompressed).
pub fn page_names(path: &Path) -> io::Result<Vec<String>> {
    if epub::is_epub_path(path) {
        // an EPUB is one book; its folders are not volumes
        return Ok(Vec::new());
    }
    let backend = open_backend(path)?;
    Ok(backend
        .entries()
        .iter()
        .filter(|e| is_page_name(&e.name))
        .map(|e| e.name.clone())
        .collect())
}

// ---------------------------------------------------------------------------------------

pub struct ArchiveSource {
    path: PathBuf,
    /// The book's identity: the archive, or "archive/folder" for a volume inside it.
    id: PathBuf,
    /// Page names in reading order and their backend index.
    pages: Vec<(String, usize)>,
    backend: Arc<dyn Backend>,
    solid: Option<Arc<SolidCache>>,
    rtl: Option<bool>,
}

impl ArchiveSource {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_inner(path, None, path)
    }

    /// Only the pages under `folder` (a volume folder inside the archive).
    pub fn open_volume(path: &Path, folder: &str, id: &Path) -> io::Result<Self> {
        let src = Self::open_inner(path, Some(folder), id)?;
        if src.pages.is_empty() {
            return Err(io::Error::new(io::ErrorKind::NotFound, folder.to_string()));
        }
        Ok(src)
    }

    fn open_inner(path: &Path, folder: Option<&str>, id: &Path) -> io::Result<Self> {
        let backend = open_backend(path)?;
        let mut rtl = None;
        let pages: Vec<(String, usize)> = if epub::is_epub(path, backend.as_ref()) {
            let book = epub::read_book(backend.as_ref())?;
            rtl = book.rtl;
            book.pages
        } else {
            let prefix = folder.map(|f| format!("{}/", f.trim_end_matches('/')));
            let mut names: Vec<(String, usize)> = backend
                .entries()
                .iter()
                .filter(|e| {
                    is_page_name(&e.name)
                        && prefix
                            .as_ref()
                            .is_none_or(|p| e.name.starts_with(p.as_str()))
                })
                .map(|e| (e.name.clone(), e.index))
                .collect();
            names.sort_by(|a, b| natord::compare_ignore_case(&a.0, &b.0));
            names
        };
        let solid = backend.is_solid().then(|| {
            let mut order: Vec<usize> = pages.iter().map(|p| p.1).collect();
            order.sort_unstable();
            order.dedup();
            Arc::new(SolidCache::new(backend.clone(), order))
        });
        Ok(Self {
            path: path.to_path_buf(),
            id: id.to_path_buf(),
            pages,
            backend,
            solid,
            rtl,
        })
    }
}

impl Drop for ArchiveSource {
    fn drop(&mut self) {
        if let Some(c) = &self.solid {
            c.close();
        }
    }
}

impl PageSource for ArchiveSource {
    fn id(&self) -> &Path {
        &self.id
    }
    fn title(&self) -> String {
        let stem = self
            .path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if self.id != self.path {
            let folder = self
                .id
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            return format!("{} · {}", stem, folder.unwrap_or_default());
        }
        stem
    }
    fn len(&self) -> usize {
        self.pages.len()
    }
    fn page_name(&self, i: usize) -> &str {
        &self.pages[i].0
    }
    fn read(&self, i: usize) -> io::Result<Vec<u8>> {
        let idx = self.pages[i].1;
        match &self.solid {
            Some(c) => c.read(idx),
            None => self.backend.read(idx),
        }
    }
    fn read_head(&self, i: usize, max: usize) -> io::Result<Vec<u8>> {
        let idx = self.pages[i].1;
        match &self.solid {
            Some(c) => c.read_head(idx, max),
            None => self.backend.read_head(idx, max),
        }
    }
    fn prefers_rtl(&self) -> Option<bool> {
        self.rtl
    }
}

// ---------------------------------------------------------------------------------------

/// Pages kept whole in memory before older ones are cut down to their first bytes.
/// Pages are still compressed pictures here (JPEG, PNG …), so this is a few hundred
/// pages of a typical scan.
const SOLID_BUDGET: usize = 768 << 20;
/// What is kept of a page once the budget is spent: enough for its picture size.
const HEAD_KEEP: usize = 64 << 10;
/// Pages around the reading position that are never cut down.
const KEEP_NEAR: usize = 24;

enum Slot {
    Full(Arc<Vec<u8>>),
    Head(Vec<u8>),
}

#[derive(Default)]
struct SolidState {
    slots: HashMap<usize, Slot>,
    full_bytes: usize,
    /// Position in `order` the stream has reached.
    produced: usize,
    /// Latest position someone asked for whole.
    reading: usize,
    started: bool,
    finished: bool,
    closed: bool,
    error: Option<String>,
}

/// One pass over a solid archive, shared by every reader of the book.
pub struct SolidCache {
    backend: Arc<dyn Backend>,
    /// Page indices in archive order.
    order: Vec<usize>,
    state: Mutex<SolidState>,
    cv: Condvar,
}

impl SolidCache {
    fn new(backend: Arc<dyn Backend>, order: Vec<usize>) -> Self {
        Self {
            backend,
            order,
            state: Mutex::new(SolidState::default()),
            cv: Condvar::new(),
        }
    }

    fn close(&self) {
        self.state.lock().unwrap().closed = true;
        self.cv.notify_all();
    }

    fn start(self: &Arc<Self>, st: &mut SolidState) {
        if st.started {
            return;
        }
        st.started = true;
        // The stream holds only a weak link: when the book is closed it stops at the
        // next entry instead of decoding the rest for nobody.
        let weak = Arc::downgrade(self);
        let backend = self.backend.clone();
        let order = self.order.clone();
        let spawned = std::thread::Builder::new()
            .name("solid-stream".into())
            .spawn(move || {
                let mut pos = 0usize;
                let res = backend.stream(&order, &mut |idx, bytes| {
                    let Some(me) = weak.upgrade() else {
                        return false;
                    };
                    let mut st = me.state.lock().unwrap();
                    if st.closed {
                        return false;
                    }
                    pos = me.order.binary_search(&idx).map(|p| p + 1).unwrap_or(pos);
                    me.store(&mut st, idx, bytes);
                    st.produced = pos;
                    drop(st);
                    me.cv.notify_all();
                    true
                });
                if let Some(me) = weak.upgrade() {
                    let mut st = me.state.lock().unwrap();
                    st.finished = true;
                    if let Err(e) = res {
                        log::warn!("solid archive stream stopped: {e}");
                        st.error = Some(e.to_string());
                    }
                    drop(st);
                    me.cv.notify_all();
                }
            });
        if spawned.is_err() {
            st.finished = true;
        }
    }

    fn store(&self, st: &mut SolidState, idx: usize, bytes: Vec<u8>) {
        st.full_bytes += bytes.len();
        st.slots.insert(idx, Slot::Full(Arc::new(bytes)));
        if st.full_bytes <= SOLID_BUDGET {
            return;
        }
        // Over budget: cut down whole pages far from where the reader is, farthest
        // first, until back under it.
        let reading = st.reading;
        let mut far: Vec<(usize, usize)> = st
            .slots
            .iter()
            .filter(|(_, s)| matches!(s, Slot::Full(_)))
            .filter_map(|(&i, _)| {
                let p = self.order.binary_search(&i).ok()?;
                let d = p.abs_diff(reading);
                (d > KEEP_NEAR).then_some((d, i))
            })
            .collect();
        far.sort_unstable_by(|a, b| b.cmp(a));
        for (_, i) in far {
            if st.full_bytes <= SOLID_BUDGET {
                break;
            }
            if let Some(Slot::Full(b)) = st.slots.remove(&i) {
                st.full_bytes -= b.len();
                st.slots
                    .insert(i, Slot::Head(b[..b.len().min(HEAD_KEEP)].to_vec()));
            }
        }
    }

    fn pos(&self, idx: usize) -> usize {
        self.order.binary_search(&idx).unwrap_or(0)
    }

    fn read(self: &Arc<Self>, idx: usize) -> io::Result<Vec<u8>> {
        let pos = self.pos(idx);
        let mut st = self.state.lock().unwrap();
        st.reading = pos;
        self.start(&mut st);
        loop {
            if let Some(Slot::Full(b)) = st.slots.get(&idx) {
                return Ok(b.as_ref().clone());
            }
            if st.produced > pos || st.finished || st.closed {
                break;
            }
            st = self.cv.wait(st).unwrap();
        }
        drop(st);
        // Already streamed past and cut down to save memory, or the stream failed:
        // decode again from the start of the archive up to this page.
        let mut out = None;
        self.backend.stream(&self.order[..=pos], &mut |i, b| {
            if i == idx {
                out = Some(b);
                false
            } else {
                true
            }
        })?;
        out.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "page missing from archive"))
    }

    fn read_head(self: &Arc<Self>, idx: usize, max: usize) -> io::Result<Vec<u8>> {
        let pos = self.pos(idx);
        let mut st = self.state.lock().unwrap();
        self.start(&mut st);
        loop {
            match st.slots.get(&idx) {
                Some(Slot::Full(b)) => return Ok(b[..b.len().min(max)].to_vec()),
                Some(Slot::Head(h)) if h.len() >= max || max <= HEAD_KEEP => {
                    return Ok(h[..h.len().min(max)].to_vec());
                }
                _ => {}
            }
            if st.produced > pos || st.finished || st.closed {
                break;
            }
            st = self.cv.wait(st).unwrap();
        }
        drop(st);
        let mut b = self.read(idx)?;
        b.truncate(max);
        Ok(b)
    }
}

#[cfg(test)]
mod tests;
