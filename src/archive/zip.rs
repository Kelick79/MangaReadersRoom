//! ZIP / CBZ (and the ZIP inside an EPUB).

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{Backend, Entry, names};

type Archive = ::zip::ZipArchive<BufReader<File>>;

pub struct ZipBackend {
    path: PathBuf,
    entries: Vec<Entry>,
    /// `ZipArchive` needs `&mut` to read, so each worker thread checks one out of this
    /// pool instead of serialising all reads (and decompression) behind one lock.
    pool: Mutex<Vec<Archive>>,
}

impl ZipBackend {
    pub fn open(path: &Path) -> io::Result<Self> {
        let archive = open_archive(path)?;
        // The raw names, so legacy code pages (CP932, CP949 …) can be told apart; the
        // zip crate itself would read them as CP437. A name the zip crate turned into
        // UTF-8 from an Info-ZIP Unicode Path field is already UTF-8 here.
        let raw: Vec<(&[u8], bool)> = archive.file_names_raw().map(|n| (n, false)).collect();
        let decoded = names::decode_all(&raw);
        let entries = decoded
            .into_iter()
            .enumerate()
            .filter(|(_, n)| !n.ends_with('/'))
            .map(|(index, name)| Entry {
                name: name.replace('\\', "/"),
                index,
            })
            .collect();
        Ok(Self {
            path: path.to_path_buf(),
            entries,
            pool: Mutex::new(vec![archive]),
        })
    }

    fn with_archive<T>(&self, f: impl FnOnce(&mut Archive) -> io::Result<T>) -> io::Result<T> {
        let taken = self.pool.lock().unwrap().pop();
        let mut archive = match taken {
            Some(a) => a,
            None => open_archive(&self.path)?,
        };
        let out = f(&mut archive);
        self.pool.lock().unwrap().push(archive);
        out
    }
}

fn open_archive(path: &Path) -> io::Result<Archive> {
    ::zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(io::Error::other)
}

impl Backend for ZipBackend {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }
    fn read(&self, index: usize) -> io::Result<Vec<u8>> {
        self.with_archive(|a| {
            let mut f = a.by_index(index).map_err(io::Error::other)?;
            let mut buf = Vec::with_capacity(f.size() as usize);
            f.read_to_end(&mut buf)?;
            Ok(buf)
        })
    }
    fn read_head(&self, index: usize, max: usize) -> io::Result<Vec<u8>> {
        self.with_archive(|a| {
            let f = a.by_index(index).map_err(io::Error::other)?;
            let mut buf = Vec::with_capacity(max);
            f.take(max as u64).read_to_end(&mut buf)?;
            Ok(buf)
        })
    }
}
