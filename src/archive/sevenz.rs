//! 7z / CB7 through the pure-Rust `sevenz-rust2` crate (Apache-2.0).
//!
//! A 7z archive is made of blocks. 7-Zip packs many files into one block by default
//! (a solid archive); such a block can only be decoded from its start.

use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use sevenz_rust2::{Archive, BlockDecoder, Password};

use super::{Backend, Entry};

pub struct SevenZBackend {
    path: PathBuf,
    archive: Archive,
    entries: Vec<Entry>,
    solid: bool,
}

fn err(e: sevenz_rust2::Error) -> io::Error {
    let s = e.to_string();
    let l = s.to_lowercase();
    if l.contains("password") || l.contains("aes") || l.contains("encrypt") {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            crate::i18n::t("err.archive_password"),
        )
    } else {
        io::Error::other(s)
    }
}

impl SevenZBackend {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut f = BufReader::new(File::open(path)?);
        let archive = Archive::read(&mut f, &Password::empty()).map_err(err)?;
        let entries = archive
            .files
            .iter()
            .enumerate()
            .filter(|(_, e)| e.has_stream && !e.is_directory)
            .map(|(index, e)| Entry {
                // 7z stores names as UTF-16, so there is no code page to guess
                name: e.name.replace('\\', "/"),
                index,
            })
            .collect();
        let solid = archive.is_solid;
        Ok(Self {
            path: path.to_path_buf(),
            archive,
            entries,
            solid,
        })
    }

    /// Decodes the blocks holding `wanted` (file indices, ascending), each from its
    /// start, handing out the wanted files. Returns false when `each` asked to stop.
    fn decode(
        &self,
        wanted: &[usize],
        each: &mut dyn FnMut(usize, Vec<u8>) -> bool,
    ) -> io::Result<bool> {
        let map = &self.archive.stream_map;
        let mut blocks: Vec<usize> = wanted
            .iter()
            .filter_map(|&i| map.file_block_index.get(i).copied().flatten())
            .collect();
        blocks.dedup();
        let mut file = BufReader::new(File::open(&self.path)?);
        let password = Password::empty();
        for b in blocks {
            let first = map.block_first_file_index[b];
            let last_wanted = wanted
                .iter()
                .copied()
                .filter(|&i| map.file_block_index.get(i).copied().flatten() == Some(b))
                .max()
                .unwrap_or(first);
            let mut k = first;
            let mut stopped = false;
            let mut failure: Option<io::Error> = None;
            // One thread: the multi-threaded LZMA2 decoder buffers the whole block
            // before handing out its first byte, which made the first page of a solid
            // book wait for the last (measured: 174 ms against 5 ms for 30 MB).
            let threads = 1;
            BlockDecoder::new(threads, b, &self.archive, &password, &mut file)
                .for_each_entries(&mut |_entry, reader| {
                    let idx = k;
                    k += 1;
                    if wanted.binary_search(&idx).is_ok() {
                        let mut buf = Vec::new();
                        if let Err(e) = reader.read_to_end(&mut buf) {
                            failure = Some(e);
                            return Ok(false);
                        }
                        if !each(idx, buf) {
                            stopped = true;
                            return Ok(false);
                        }
                    }
                    // nothing wanted further in this block: stop decoding it
                    Ok(idx < last_wanted)
                })
                .map_err(err)?;
            if let Some(e) = failure {
                return Err(e);
            }
            if stopped {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl Backend for SevenZBackend {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }
    fn read(&self, index: usize) -> io::Result<Vec<u8>> {
        let mut out = None;
        self.decode(&[index], &mut |_, b| {
            out = Some(b);
            false
        })?;
        out.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such entry"))
    }
    fn is_solid(&self) -> bool {
        self.solid
    }
    fn stream(
        &self,
        wanted: &[usize],
        each: &mut dyn FnMut(usize, Vec<u8>) -> bool,
    ) -> io::Result<()> {
        self.decode(wanted, each).map(|_| ())
    }
}
