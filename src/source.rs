//! Page sources: an image folder or a ZIP/CBZ archive.
//!
//! A source only hands out encoded bytes; decoding happens on worker threads.
//! PDF is another `PageSource` (see `crate::pdf`), so the viewer core does not change.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];
pub const ARCHIVE_EXTS: &[&str] = &["zip", "cbz"];
pub const PDF_EXTS: &[&str] = &["pdf"];

pub fn has_ext(name: &str, exts: &[&str]) -> bool {
    name.rsplit_once('.')
        .map(|(_, e)| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
        .unwrap_or(false)
}

fn natural_sort(names: &mut [String]) {
    names.sort_by(|a, b| natord::compare_ignore_case(a, b));
}

pub trait PageSource: Send + Sync {
    /// Stable identity of the book (used as the key for per-book settings).
    fn id(&self) -> &Path;
    fn title(&self) -> String;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn page_name(&self, i: usize) -> &str;
    fn read(&self, i: usize) -> io::Result<Vec<u8>>;
    /// The first `max` bytes of a page; enough to read the image header for its size.
    fn read_head(&self, i: usize, max: usize) -> io::Result<Vec<u8>>;
    /// A book of text pages (a PDF with a real text layer) rather than pictures.
    fn is_text_book(&self) -> bool {
        false
    }
    /// The file's own reading direction, when it states one (a PDF's /Direction R2L).
    fn prefers_rtl(&self) -> Option<bool> {
        None
    }
}

/// Opens whatever the user pointed at. Returns the source and the page to start on
/// (non-zero when a single image file inside a folder was opened).
pub fn open(path: &Path) -> io::Result<(Box<dyn PageSource>, usize)> {
    if path.is_dir() {
        return Ok((Box::new(FolderSource::open(path)?), 0));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if has_ext(name, ARCHIVE_EXTS) {
        return Ok((Box::new(ZipSource::open(path)?), 0));
    }
    if has_ext(name, PDF_EXTS) {
        return Ok((Box::new(crate::pdf::PdfSource::open(path)?), 0));
    }
    if has_ext(name, IMAGE_EXTS) {
        let dir = path.parent().unwrap_or(Path::new("."));
        let src = FolderSource::open(dir)?;
        let start = src.names.iter().position(|n| n == name).unwrap_or(0);
        return Ok((Box::new(src), start));
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        crate::i18n::tf("err.unsupported", &[name]),
    ))
}

// ---------------------------------------------------------------------------------------

pub struct FolderSource {
    dir: PathBuf,
    names: Vec<String>,
}

impl FolderSource {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let mut names: Vec<String> = std::fs::read_dir(dir)?
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.') && has_ext(n, IMAGE_EXTS))
            .collect();
        natural_sort(&mut names);
        Ok(Self {
            dir: dir.to_path_buf(),
            names,
        })
    }
}

impl PageSource for FolderSource {
    fn id(&self) -> &Path {
        &self.dir
    }
    fn title(&self) -> String {
        self.dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.dir.display().to_string())
    }
    fn len(&self) -> usize {
        self.names.len()
    }
    fn page_name(&self, i: usize) -> &str {
        &self.names[i]
    }
    fn read(&self, i: usize) -> io::Result<Vec<u8>> {
        std::fs::read(self.dir.join(&self.names[i]))
    }
    fn read_head(&self, i: usize, max: usize) -> io::Result<Vec<u8>> {
        let mut buf = Vec::with_capacity(max);
        File::open(self.dir.join(&self.names[i]))?
            .take(max as u64)
            .read_to_end(&mut buf)?;
        Ok(buf)
    }
}

// ---------------------------------------------------------------------------------------

type Archive = zip::ZipArchive<BufReader<File>>;

pub struct ZipSource {
    path: PathBuf,
    /// Sorted page names and their index inside the archive.
    pages: Vec<(String, usize)>,
    /// `ZipArchive` needs `&mut` to read, so each worker thread checks one out of this
    /// pool instead of serialising all reads (and decompression) behind one lock.
    pool: Mutex<Vec<Archive>>,
}

impl ZipSource {
    pub fn open(path: &Path) -> io::Result<Self> {
        let archive = Self::open_archive(path)?;
        let mut names: Vec<(String, usize)> = (0..archive.len())
            .filter_map(|i| {
                let name = archive.name_for_index(i)?.ok()?.to_string();
                let base = name.rsplit('/').next().unwrap_or(&name);
                let ok = !name.ends_with('/')
                    && !name.starts_with("__MACOSX")
                    && !base.starts_with('.')
                    && has_ext(base, IMAGE_EXTS);
                ok.then_some((name, i))
            })
            .collect();
        names.sort_by(|a, b| natord::compare_ignore_case(&a.0, &b.0));
        Ok(Self {
            path: path.to_path_buf(),
            pages: names,
            pool: Mutex::new(vec![archive]),
        })
    }

    fn open_archive(path: &Path) -> io::Result<Archive> {
        zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(io::Error::other)
    }

    fn with_archive<T>(&self, f: impl FnOnce(&mut Archive) -> io::Result<T>) -> io::Result<T> {
        let taken = self.pool.lock().unwrap().pop();
        let mut archive = match taken {
            Some(a) => a,
            None => Self::open_archive(&self.path)?,
        };
        let out = f(&mut archive);
        self.pool.lock().unwrap().push(archive);
        out
    }
}

impl PageSource for ZipSource {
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
        &self.pages[i].0
    }
    fn read(&self, i: usize) -> io::Result<Vec<u8>> {
        let idx = self.pages[i].1;
        self.with_archive(|a| {
            let mut f = a.by_index(idx).map_err(io::Error::other)?;
            let mut buf = Vec::with_capacity(f.size() as usize);
            f.read_to_end(&mut buf)?;
            Ok(buf)
        })
    }
    fn read_head(&self, i: usize, max: usize) -> io::Result<Vec<u8>> {
        let idx = self.pages[i].1;
        self.with_archive(|a| {
            let f = a.by_index(idx).map_err(io::Error::other)?;
            let mut buf = Vec::with_capacity(max);
            f.take(max as u64).read_to_end(&mut buf)?;
            Ok(buf)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn natural_order() {
        let mut v: Vec<String> = ["p10.jpg", "p2.jpg", "P1.jpg"].map(String::from).to_vec();
        natural_sort(&mut v);
        assert_eq!(v, ["P1.jpg", "p2.jpg", "p10.jpg"]);
    }

    #[test]
    fn zip_filters_and_sorts() {
        let dir = std::env::temp_dir().join(format!("mrr-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.cbz");
        {
            let mut w = zip::ZipWriter::new(File::create(&path).unwrap());
            let o = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for n in [
                "c/10.png",
                "c/2.png",
                "__MACOSX/c/._2.png",
                "c/notes.txt",
                "c/.hidden.png",
            ] {
                w.start_file(n, o).unwrap();
                w.write_all(n.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        let src = ZipSource::open(&path).unwrap();
        assert_eq!(src.len(), 2);
        assert_eq!(src.page_name(0), "c/2.png");
        assert_eq!(src.read(1).unwrap(), b"c/10.png");
        assert_eq!(src.read_head(1, 3).unwrap(), b"c/1");
        std::fs::remove_dir_all(&dir).ok();
    }
}
