//! A library rescan: what is on disk now, and how the library follows it.
//!
//! The rule that matters: a book is only taken for missing when the folder it was in
//! can be read. Books on an unplugged drive (or under a library folder that is gone)
//! keep every record and are greyed out. Books moved or renamed inside the library are
//! recognised by their fingerprint and keep their records too. A missing book is kept
//! ("정리 필요") until the reader forgets it; nothing is forgotten on its own.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::library::{self, Entry, Kind};
use crate::presence::{self, Place};
use crate::settings::{self, Store};

/// What a rescan needs from the library (copied, so it runs on its own thread).
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub roots: Vec<PathBuf>,
    pub excluded: Vec<PathBuf>,
    pub known: Vec<PathBuf>,
    pub archives: HashMap<String, Vec<String>>,
    pub serials: HashMap<String, u32>,
    /// Look only in this folder (one inside a library folder, or a library folder
    /// itself): known books elsewhere are left as they are.
    pub only: Option<PathBuf>,
}

/// How many folders deep a library folder is searched for books.
const DEPTH: usize = 6;

impl Input {
    pub fn of(store: &Store) -> Self {
        Self {
            roots: store.roots.clone(),
            excluded: store.excluded.clone(),
            known: store.entries.iter().map(|e| e.path.clone()).collect(),
            archives: store.archives.clone(),
            serials: store.root_serials.clone(),
            only: None,
        }
    }

    /// The same, for a scan of one folder only.
    pub fn of_folder(store: &Store, dir: &Path) -> Self {
        let mut i = Self::of(store);
        if i.roots.iter().any(|r| dir.starts_with(r)) {
            i.known.retain(|p| p.starts_with(dir));
            i.only = Some(dir.to_path_buf());
        }
        i
    }
}

/// What a background scan found.
#[derive(Debug, Default)]
pub struct Found {
    /// Every book under the library folders that can be read, with its fingerprint.
    pub books: Vec<(PathBuf, Kind, u64)>,
    /// Known books gone from a folder that can be read.
    pub missing: Vec<PathBuf>,
    /// Known books to drop: under an excluded folder, or an archive now split into its
    /// volumes.
    pub dropped: Vec<PathBuf>,
    /// Archives opened for the first time, and the volume folders found in them.
    pub probed: HashMap<String, Vec<String>>,
    /// Folders that cannot be read right now (library folders, folders of books opened
    /// on their own).
    pub places: HashMap<PathBuf, Place>,
    /// Volume serial numbers of the library folders that could be read.
    pub serials: HashMap<String, u32>,
    /// Library folders whose drive came back under another letter: (old, new).
    pub moved: Vec<(PathBuf, PathBuf)>,
}

/// Where each library folder stands, and where an unplugged one turned up (looked for
/// only when `look_elsewhere`, as it asks every drive for its serial number).
pub fn check_places(
    roots: &[PathBuf],
    serials: &HashMap<String, u32>,
    look_elsewhere: bool,
) -> (HashMap<PathBuf, Place>, Vec<(PathBuf, PathBuf)>) {
    let mut places = HashMap::new();
    let mut moved = Vec::new();
    for r in roots {
        let serial = serials.get(&Store::key(r)).copied();
        match presence::place(r, serial) {
            Place::Online => {}
            Place::Unplugged => match presence::find_moved(r, serial).filter(|_| look_elsewhere) {
                Some(n) => moved.push((r.clone(), n)),
                None => {
                    places.insert(r.clone(), Place::Unplugged);
                }
            },
            st => {
                places.insert(r.clone(), st);
            }
        }
    }
    (places, moved)
}

/// Walk the library folders that can be read. Runs on a background thread.
pub fn scan(input: Input) -> Found {
    let (mut places, moved) = check_places(&input.roots, &input.serials, true);
    // paths as they will be once the moved folders are followed
    let follow = |p: &Path| -> PathBuf {
        moved
            .iter()
            .find_map(|(o, n)| p.strip_prefix(o).ok().map(|r| n.join(r)))
            .unwrap_or_else(|| p.to_path_buf())
    };
    let roots: Vec<PathBuf> = input
        .roots
        .iter()
        .filter(|r| !places.contains_key(*r))
        .map(|r| follow(r))
        .collect();
    let excluded: Vec<PathBuf> = input.excluded.iter().map(|x| follow(x)).collect();
    let mut serials = HashMap::new();
    for r in &roots {
        if let Some(s) = presence::volume_serial(r) {
            serials.insert(Store::key(r), s);
        }
    }
    // One folder only: walked as deep as the full scan would reach under it. A drive
    // that came back under another letter, or a folder whose library folder cannot be
    // read, falls back to the whole library.
    let only = input
        .only
        .as_ref()
        .filter(|_| moved.is_empty())
        .and_then(|d| {
            let root = roots.iter().find(|r| d.starts_with(r))?;
            let below = d.strip_prefix(root).ok()?.components().count();
            Some((d.clone(), DEPTH.saturating_sub(below)))
        });
    let walk: Vec<(PathBuf, usize)> = match &only {
        Some(o) => vec![o.clone()],
        None => roots.iter().map(|r| (r.clone(), DEPTH)).collect(),
    };
    let mut books: Vec<(PathBuf, Kind, u64)> = walk
        .iter()
        .flat_map(|(r, depth)| library::scan(r, *depth))
        .filter(|(p, _, _)| !excluded.iter().any(|x| p.starts_with(x)))
        .collect();
    let probed = library::expand_archives(&mut books, &input.archives);
    let split = |p: &Path| {
        let k = p.to_string_lossy();
        probed
            .get(k.as_ref())
            .or_else(|| input.archives.get(k.as_ref()))
            .is_some_and(|v| !v.is_empty())
    };
    let seen: HashSet<&Path> = books.iter().map(|(p, _, _)| p.as_path()).collect();
    let (mut missing, mut dropped) = (Vec::new(), Vec::new());
    for p in input.known.iter().map(|p| follow(p)) {
        if seen.contains(p.as_path()) {
            continue;
        }
        if excluded.iter().any(|x| p.starts_with(x)) || split(&p) {
            dropped.push(p);
            continue;
        }
        if places.keys().any(|d| p.starts_with(d)) {
            continue; // its drive is unplugged or its folder gone: kept as it is
        }
        if library::book_exists(&p) {
            continue; // deeper than the scan goes, or a book opened from elsewhere
        }
        if !roots.iter().any(|r| p.starts_with(r)) {
            // a book opened on its own: an unplugged drive is not a deleted book
            let file = library_file(&p);
            if let Some(dir) = file.parent()
                && presence::place(dir, None) == Place::Unplugged
            {
                let top = presence::mount_point(dir).unwrap_or_else(|| dir.to_path_buf());
                places.insert(top, Place::Unplugged);
                continue;
            }
        }
        missing.push(p);
    }
    Found {
        books,
        missing,
        dropped,
        probed,
        places,
        serials,
        moved,
    }
}

/// The file on disk for a book path (an archive for a volume inside one).
fn library_file(p: &Path) -> PathBuf {
    crate::source::split_archive_path(p)
        .map(|(a, _)| a)
        .unwrap_or_else(|| p.to_path_buf())
}

/// What applying a scan changed.
#[derive(Debug, Default)]
pub struct Merged {
    pub changed: bool,
    /// Books whose path changed (moved folder, drive letter, moved or renamed book):
    /// their cached covers are renamed too.
    pub renamed: Vec<(PathBuf, PathBuf)>,
    /// Books newly missing, and books found moved, for a quiet notice.
    pub newly_missing: usize,
    pub relinked: usize,
}

/// Apply a finished scan to the library (in one pass: thousands of books, no quadratic
/// search).
pub fn merge(store: &mut Store, r: Found) -> Merged {
    let mut out = Merged {
        changed: !r.probed.is_empty(),
        ..Default::default()
    };
    for (o, n) in &r.moved {
        out.renamed.extend(store.rebase(o, n));
        out.changed = true;
    }
    if store.places != r.places {
        store.places = r.places;
        out.changed = true;
    }
    for (k, s) in r.serials {
        if store.root_serials.insert(k, s) != Some(s) {
            out.changed = true;
        }
    }
    store.archives.extend(r.probed);
    if !r.dropped.is_empty() {
        let gone: HashSet<PathBuf> = r.dropped.into_iter().collect();
        store.entries.retain(|e| !gone.contains(&e.path));
        store.queue.retain(|p| !gone.contains(p));
        out.changed = true;
    }
    let pos: HashMap<PathBuf, usize> = store
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.path.clone(), i))
        .collect();
    let mut fresh = Vec::new();
    for (p, k, fp) in r.books {
        match pos.get(&p) {
            Some(&i) => {
                let e = &mut store.entries[i];
                if e.missing != 0 {
                    e.missing = 0; // it came back
                    out.changed = true;
                }
                if fp != 0 && e.fp != fp {
                    e.fp = fp;
                    out.changed = true;
                }
            }
            None => fresh.push((p, k, fp)),
        }
    }
    // moved or renamed: a book gone and a new one that look the same on disk, one each
    let missing: HashSet<PathBuf> = r.missing.into_iter().collect();
    let mut gone_by_fp: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    for e in &store.entries {
        if e.fp != 0 && (e.missing != 0 || missing.contains(&e.path)) {
            gone_by_fp.entry(e.fp).or_default().push(e.path.clone());
        }
    }
    let mut new_by_fp: HashMap<u64, usize> = HashMap::new();
    for (_, _, fp) in &fresh {
        *new_by_fp.entry(*fp).or_default() += 1;
    }
    let mut relink = HashMap::new();
    fresh.retain(|(p, _, fp)| {
        let one_new = *fp != 0 && new_by_fp.get(fp) == Some(&1);
        match gone_by_fp.get(fp) {
            Some(old) if one_new && old.len() == 1 => {
                relink.insert(old[0].clone(), p.clone());
                false
            }
            _ => true,
        }
    });
    if !relink.is_empty() {
        let landed: HashSet<PathBuf> = relink.values().cloned().collect();
        out.relinked = relink.len();
        out.renamed.extend(store.move_books(&relink));
        for e in &mut store.entries {
            if landed.contains(&e.path) {
                e.missing = 0;
            }
        }
        out.changed = true;
    }
    let now = settings::now_secs();
    for e in &mut store.entries {
        if e.missing == 0 && missing.contains(&e.path) {
            e.missing = now;
            out.newly_missing += 1;
            out.changed = true;
        }
    }
    for (p, k, fp) in fresh {
        let mut e = Entry::new(&p, k, now);
        e.fp = fp;
        store.entries.push(e);
        out.changed = true;
    }
    if out.changed {
        store.regroup();
        store.touch();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }
    fn tmp(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("mrr-rescan-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn book(dir: &Path, name: &str, bytes: usize) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, vec![b'x'; bytes]).unwrap();
        p
    }
    fn rescan(store: &mut Store) -> Merged {
        merge(store, scan(Input::of(store)))
    }
    fn entry<'a>(store: &'a Store, p: &Path) -> &'a Entry {
        store.entries.iter().find(|e| e.path == p).unwrap()
    }

    /// A library whose first scan is done and whose first book has a rating, hiding,
    /// reading state and a bookmark.
    fn library(root: &Path) -> (Store, PathBuf) {
        let a = book(&root.join("Series A"), "Series A 01.cbz", 10);
        book(&root.join("Series A"), "Series A 02.cbz", 20);
        book(&root.join("Other"), "Lone book.cbz", 30);
        let mut s = Store::default();
        s.roots = vec![root.to_path_buf()];
        rescan(&mut s);
        assert_eq!(s.entries.len(), 3);
        for e in &mut s.entries {
            e.added = 1; // as if from long ago
        }
        let e = s.entries.iter_mut().find(|e| e.path == a).unwrap();
        e.rating = 4;
        e.hidden = true;
        s.books
            .insert(Store::key(&a), settings::BookState::default());
        s.bookmarks.push(settings::Bookmark {
            book: a.clone(),
            ..Default::default()
        });
        (s, a)
    }

    #[test]
    fn a_folder_scan_looks_only_in_that_folder() {
        let t = tmp("folder");
        let (mut s, a) = library(&t.0);
        // a new book in Series A, and the lone book deleted in Other
        let b = book(&t.0.join("Series A"), "Series A 03.cbz", 40);
        let lone = t.0.join("Other").join("Lone book.cbz");
        std::fs::remove_file(&lone).unwrap();
        let m = {
            let f = scan(Input::of_folder(&s, &t.0.join("Series A")));
            merge(&mut s, f)
        };
        assert_eq!(m.newly_missing, 0, "Other was not looked at");
        assert_eq!(entry(&s, &lone).missing, 0);
        assert_eq!(entry(&s, &b).missing, 0);
        assert_eq!(s.entries.len(), 4);
        assert_eq!(entry(&s, &a).rating, 4);
        // Other on its own then notices its book is gone
        let m = {
            let f = scan(Input::of_folder(&s, &t.0.join("Other")));
            merge(&mut s, f)
        };
        assert_eq!(m.newly_missing, 1);
        // a folder outside the library means the whole library
        assert!(Input::of_folder(&s, Path::new("/elsewhere")).only.is_none());
    }

    #[test]
    fn an_unplugged_library_folder_keeps_every_book() {
        let t = tmp("unplug");
        let root = t.0.join("Drive").join("Manga");
        let (mut s, a) = library(&root);
        // the drive goes away: rename its folder out of reach
        let away = t.0.join("away");
        std::fs::rename(t.0.join("Drive"), &away).unwrap();
        let m = rescan(&mut s);
        assert_eq!(s.entries.len(), 3, "nothing is pruned");
        assert_eq!(m.newly_missing, 0);
        assert!(s.place_of(&a).is_some(), "greyed out");
        assert!(s.entries.iter().all(|e| e.missing == 0));
        // it comes back: nothing is new, the records are all there
        std::fs::rename(&away, t.0.join("Drive")).unwrap();
        rescan(&mut s);
        assert!(s.place_of(&a).is_none());
        assert_eq!(s.entries.len(), 3);
        assert!(
            s.entries.iter().all(|e| e.added == 1),
            "not 'recently added'"
        );
        let e = entry(&s, &a);
        assert_eq!((e.rating, e.hidden), (4, true));
    }

    #[test]
    fn a_deleted_book_is_kept_as_missing_until_forgotten() {
        let t = tmp("deleted");
        let (mut s, a) = library(&t.0);
        std::fs::remove_file(&a).unwrap();
        let m = rescan(&mut s);
        assert_eq!(m.newly_missing, 1);
        assert_ne!(entry(&s, &a).missing, 0);
        assert_eq!(entry(&s, &a).rating, 4);
        // the same file put back: as it was
        book(a.parent().unwrap(), "Series A 01.cbz", 10);
        rescan(&mut s);
        assert_eq!(entry(&s, &a).missing, 0);
        assert_eq!(entry(&s, &a).rating, 4);
        // deleted again and forgotten on purpose, then undone
        std::fs::remove_file(&a).unwrap();
        rescan(&mut s);
        let gone: HashSet<PathBuf> = [a.clone()].into();
        let f = s.forget(&|p| gone.contains(p), None);
        assert_eq!(s.entries.len(), 2);
        assert!(s.books.is_empty() && s.bookmarks.is_empty());
        s.restore(f);
        assert_eq!(entry(&s, &a).rating, 4);
        assert_eq!(s.bookmarks.len(), 1);
    }

    #[test]
    fn a_moved_or_renamed_book_keeps_its_records() {
        let t = tmp("moved");
        let (mut s, a) = library(&t.0);
        let to = t.0.join("Elsewhere").join("renamed.cbz");
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::rename(&a, &to).unwrap();
        let m = rescan(&mut s);
        assert_eq!((m.relinked, m.newly_missing), (1, 0));
        assert_eq!(s.entries.len(), 3);
        let e = entry(&s, &to);
        assert_eq!((e.rating, e.hidden, e.added, e.missing), (4, true, 1, 0));
        assert!(s.books.contains_key(&Store::key(&to)));
        assert_eq!(s.bookmarks[0].book, to);
        assert!(m.renamed.contains(&(a, to)));
    }

    #[test]
    fn a_moved_series_folder_takes_its_series_records() {
        let t = tmp("series");
        let (mut s, a) = library(&t.0);
        let g = entry(&s, &a).group.clone();
        s.series_ratings.insert(g.clone(), 5);
        std::fs::create_dir_all(t.0.join("Shelf")).unwrap();
        std::fs::rename(t.0.join("Series A"), t.0.join("Shelf").join("Series A")).unwrap();
        let m = rescan(&mut s);
        assert_eq!(m.relinked, 2);
        let moved = t.0.join("Shelf").join("Series A").join("Series A 01.cbz");
        let ng = entry(&s, &moved).group.clone();
        assert_ne!(ng, g);
        assert_eq!(s.series_ratings.get(&ng), Some(&5));
        assert!(!s.series_ratings.contains_key(&g));
    }

    #[test]
    fn a_library_folder_somewhere_else_takes_everything_along() {
        let t = tmp("rebase");
        let old = t.0.join("H").join("Manga");
        let (mut s, a) = library(&old);
        let g = entry(&s, &a).group.clone();
        s.series_ratings.insert(g.clone(), 5);
        s.queue.push(a.clone());
        s.meta.series.insert(g.clone(), Default::default());
        let new = t.0.join("I").join("Manga");
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::rename(&old, &new).unwrap();
        s.rebase(&old, &new);
        rescan(&mut s);
        let na = new.join("Series A").join("Series A 01.cbz");
        let e = entry(&s, &na);
        assert_eq!((e.rating, e.hidden, e.added), (4, true, 1));
        assert_eq!(s.series_ratings.get(&e.group), Some(&5));
        assert!(s.meta.series.contains_key(&e.group));
        // no record anywhere still names the old place
        let json = serde_json::to_string(&s).unwrap() + &serde_json::to_string(&s.meta).unwrap();
        let old_s = serde_json::to_string(&old.to_string_lossy()).unwrap();
        let old_s = old_s.trim_matches('"');
        assert!(!json.contains(old_s), "old path left in {json}");
        assert!(!json.contains(&old_s.to_lowercase()));
    }

    #[test]
    fn a_whole_library_folder_can_be_forgotten_and_brought_back() {
        let t = tmp("forget-root");
        let root = t.0.join("Manga");
        let (mut s, a) = library(&root);
        let g = entry(&s, &a).group.clone();
        s.series_ratings.insert(g.clone(), 5);
        let f = s.forget(&|p| p.starts_with(&root), Some(&root));
        assert!(s.entries.is_empty() && s.roots.is_empty() && s.books.is_empty());
        assert!(s.series_ratings.is_empty() && s.bookmarks.is_empty());
        s.restore(f);
        assert_eq!(s.entries.len(), 3);
        assert_eq!(s.roots, vec![root]);
        assert_eq!(s.series_ratings.get(&g), Some(&5));
    }

    #[test]
    fn group_keys_follow_a_folder() {
        use settings::rebase_group;
        assert_eq!(
            rebase_group("h:\\manga|abc", "H:\\Manga", "I:\\Manga").as_deref(),
            Some("i:\\manga|abc")
        );
        assert_eq!(
            rebase_group("one:H:\\Manga\\x.cbz", "H:\\Manga", "I:\\M").as_deref(),
            Some("one:I:\\M\\x.cbz")
        );
        assert_eq!(
            rebase_group("h:\\manga2|abc", "H:\\Manga", "I:\\Manga"),
            None
        );
        assert_eq!(
            rebase_group("zip:h:\\a.zip", "H:\\", "I:\\").as_deref(),
            Some("zip:i:\\a.zip")
        );
    }
}
