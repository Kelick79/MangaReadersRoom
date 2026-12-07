//! Whether a library folder can be read right now, and where it went when it cannot.
//!
//! The library lives on external drives as often as not. A folder that cannot be read
//! is never taken to mean its books were deleted: an unplugged drive (or a folder that
//! is gone from a drive that is plugged in) only greys the books out, and nothing about
//! them is forgotten.

use std::path::{Path, PathBuf};

/// The state of a library folder (or the folder of a book opened on its own).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Online,
    /// The drive it is on is not connected (or another disk now has its letter).
    Unplugged,
    /// The drive is there but the folder is not: deleted, renamed or moved.
    FolderGone,
}

/// Where a folder stands. `serial` is the volume serial number recorded while the
/// folder could be read (Windows), so a different disk that took the same drive letter
/// reads as "unplugged", not as "folder gone".
pub fn place(dir: &Path, serial: Option<u32>) -> Place {
    if dir.is_dir() {
        return Place::Online;
    }
    let Some(top) = mount_point(dir) else {
        return Place::Unplugged;
    };
    if !top.is_dir() {
        return Place::Unplugged;
    }
    match (serial, volume_serial(&top)) {
        (Some(want), Some(have)) if want != have => Place::Unplugged,
        _ => Place::FolderGone,
    }
}

/// The drive a path is on: "H:\" on Windows; elsewhere the folder a drive is mounted
/// at when the path says so (/Volumes/X, /media/user/X, /run/media/user/X, /mnt/X),
/// else the folder the path sits in.
pub fn mount_point(dir: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        return dir.ancestors().last().map(Path::to_path_buf);
    }
    let parts: Vec<_> = dir.components().collect();
    let names: Vec<String> = parts
        .iter()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let depth = match names.get(1).map(String::as_str) {
        Some("Volumes") | Some("mnt") => 3,
        Some("media") => 4,
        Some("run") if names.get(2).map(String::as_str) == Some("media") => 5,
        _ => return dir.parent().map(Path::to_path_buf),
    };
    (parts.len() >= depth).then(|| parts[..depth].iter().collect())
}

/// The volume serial number of the drive at `root` (Windows only).
#[cfg(windows)]
pub fn volume_serial(root: &Path) -> Option<u32> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetVolumeInformationW(
            root: *const u16,
            name: *mut u16,
            name_len: u32,
            serial: *mut u32,
            max_component: *mut u32,
            flags: *mut u32,
            fs_name: *mut u16,
            fs_name_len: u32,
        ) -> i32;
    }
    let top = mount_point(root)?;
    let mut wide: Vec<u16> = top.as_os_str().encode_wide().collect();
    if wide.last() != Some(&(b'\\' as u16)) {
        wide.push(b'\\' as u16);
    }
    wide.push(0);
    let mut serial = 0u32;
    // SAFETY: a NUL-terminated path, one out pointer to a live u32, every other
    // optional buffer null with length 0, as the API allows.
    let ok = unsafe {
        GetVolumeInformationW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            0,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    (ok != 0).then_some(serial)
}

#[cfg(not(windows))]
pub fn volume_serial(_root: &Path) -> Option<u32> {
    None
}

/// The drive letters in use, as a bit mask (A = bit 0). Asks Windows' list of drives,
/// so no drive is touched (a sleeping disk stays asleep). 0 elsewhere.
#[cfg(windows)]
pub fn drive_mask() -> u32 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    // SAFETY: no arguments, returns a bit mask.
    unsafe { GetLogicalDrives() }
}

#[cfg(not(windows))]
pub fn drive_mask() -> u32 {
    0
}

/// A library folder whose drive came back under another letter: the same folder on
/// the drive with the recorded serial number. Windows only (elsewhere drives keep their
/// mount folder); needs a serial number, so another disk with a look-alike folder (a
/// backup copy) is never taken for it.
pub fn find_moved(dir: &Path, serial: Option<u32>) -> Option<PathBuf> {
    let want = serial?;
    if !cfg!(windows) {
        return None;
    }
    let top = mount_point(dir)?;
    let rest = dir.strip_prefix(&top).ok()?;
    let mask = drive_mask();
    (b'C'..=b'Z')
        .filter(|l| mask & (1 << (l - b'A')) != 0)
        .map(|l| PathBuf::from(format!("{}:\\", l as char)))
        .filter(|t| *t != top)
        .filter(|t| volume_serial(t) == Some(want))
        .map(|t| t.join(rest))
        .find(|d| d.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readable_folder_is_online() {
        assert_eq!(place(&std::env::temp_dir(), None), Place::Online);
    }

    #[test]
    fn a_missing_folder_on_a_present_drive_is_gone() {
        let dir = std::env::temp_dir().join(format!("mrr-gone-{}", std::process::id()));
        assert_eq!(place(&dir, None), Place::FolderGone);
    }

    #[cfg(not(windows))]
    #[test]
    fn an_absent_mount_is_unplugged() {
        let dir = Path::new("/media/nobody/NO_SUCH_DISK_mrr/Manga");
        assert_eq!(
            mount_point(dir).unwrap(),
            Path::new("/media/nobody/NO_SUCH_DISK_mrr")
        );
        assert_eq!(place(dir, None), Place::Unplugged);
        assert_eq!(
            place(Path::new("/Volumes/NO_SUCH_DISK_mrr/x"), None),
            Place::Unplugged
        );
    }
}
