//! RAR / CBR, every version from RAR 1.5 to RAR 7, through the pure-Rust `rars` crate
//! (Apache-2.0; no code from RARLAB's unRAR, whose licence does not mix with the GPL).

use std::io::{self, Read};
use std::path::Path;

use super::{Backend, Entry, names};

pub struct RarBackend {
    archive: rars::Archive,
    entries: Vec<Entry>,
    solid: bool,
}

fn err(e: rars::Error) -> io::Error {
    io::Error::other(e.to_string())
}

impl RarBackend {
    pub fn open(path: &Path) -> io::Result<Self> {
        let archive = rars::ArchiveReader::read_path(path).map_err(err)?;
        if archive.has_encrypted_headers() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                crate::i18n::t("err.archive_password"),
            ));
        }
        let mut raw: Vec<(Vec<u8>, bool, usize)> = Vec::new();
        let mut solid = archive.has_solid_flag();
        for (index, m) in archive.member_refs().enumerate() {
            if m.is_directory() || !m.has_payload() || m.is_split_before() {
                continue;
            }
            solid |= m.is_solid();
            raw.push((m.name_bytes().to_vec(), m.name_is_unicode(), index));
        }
        let pairs: Vec<(&[u8], bool)> = raw.iter().map(|(n, u, _)| (n.as_slice(), *u)).collect();
        let decoded = names::decode_all(&pairs);
        let entries = decoded
            .into_iter()
            .zip(raw.iter())
            .map(|(name, (_, _, index))| Entry {
                name: name.replace('\\', "/"),
                index: *index,
            })
            .collect();
        Ok(Self {
            archive,
            entries,
            solid,
        })
    }
}

impl Backend for RarBackend {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }
    fn read(&self, index: usize) -> io::Result<Vec<u8>> {
        match self.archive.read_member_at(index, None) {
            Ok(Some(b)) => Ok(b),
            Ok(None) => Err(io::Error::new(io::ErrorKind::NotFound, "no such entry")),
            Err(e) if is_password(&e) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                crate::i18n::t("err.archive_password"),
            )),
            Err(e) => Err(err(e)),
        }
    }
    fn read_head(&self, index: usize, max: usize) -> io::Result<Vec<u8>> {
        if self.solid {
            let mut v = self.read(index)?;
            v.truncate(max);
            return Ok(v);
        }
        // a stored page is read straight from the file; a compressed one stops
        // decoding once enough is out
        let r = self
            .archive
            .open_member(index, rars::ArchiveReadOptions::default())
            .map_err(err)?;
        let mut buf = Vec::with_capacity(max);
        r.take(max as u64).read_to_end(&mut buf)?;
        Ok(buf)
    }
    fn is_solid(&self) -> bool {
        self.solid
    }
    fn stream(
        &self,
        wanted: &[usize],
        each: &mut dyn FnMut(usize, Vec<u8>) -> bool,
    ) -> io::Result<()> {
        // one decoder session: solid predecessors are decoded once, not per page
        let iter = self
            .archive
            .read_members_iter(wanted, rars::ArchiveReadOptions::default())
            .map_err(err)?;
        for item in iter {
            match item {
                Ok((i, bytes)) => {
                    if !each(i, bytes) {
                        break;
                    }
                }
                Err(e) => return Err(err(e)),
            }
        }
        Ok(())
    }
}

fn is_password(e: &rars::Error) -> bool {
    let s = e.to_string().to_lowercase();
    s.contains("password") || s.contains("encrypt")
}
