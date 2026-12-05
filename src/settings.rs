//! Everything the app writes lives in ONE folder, so uninstalling is "delete the exe and
//! this folder" and the uninstaller can remove it completely.
//!
//! * Portable mode: if a file named `portable.txt` (or a `data` folder) sits next to the
//!   exe, data goes to `<exe dir>/data`. Nothing touches the registry or %APPDATA%.
//! * Otherwise: `%APPDATA%\MangaReadersRoom` on Windows (platform equivalent elsewhere).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::layout::LayoutOpts;

pub fn data_dir() -> PathBuf {
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        && (exe_dir.join("portable.txt").exists() || exe_dir.join("data").is_dir())
    {
        return exe_dir.join("data");
    }
    // %APPDATA%\MangaReadersRoom on Windows, ~/.config/MangaReadersRoom on Linux
    directories::BaseDirs::new()
        .map(|d| d.config_dir().join("MangaReadersRoom"))
        .unwrap_or_else(|| PathBuf::from("data"))
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct BookState {
    pub page: usize,
    pub page_count: usize,
    pub layout: LayoutOpts,
    /// Unix seconds; used to sort "recently read".
    pub last_opened: u64,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Store {
    /// Defaults applied to books opened for the first time.
    pub default_layout: LayoutOpts,
    pub high_quality: bool,
    pub sharpen: f32,
    pub books: HashMap<String, BookState>,
    #[serde(skip)]
    path: PathBuf,
}

impl Store {
    pub fn load() -> Self {
        let path = data_dir().join("library.json");
        let mut s: Store = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| Store {
                high_quality: true,
                sharpen: 0.15,
                ..Default::default()
            });
        s.path = path;
        s
    }

    pub fn save(&self) {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // write-then-rename so a crash never leaves a truncated library file
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(bytes) = serde_json::to_vec_pretty(self)
            && std::fs::write(&tmp, bytes).is_ok()
        {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    pub fn key(book: &Path) -> String {
        book.to_string_lossy().into_owned()
    }
}
