//! What the library home shows: which books are on the chosen shelf, in which order,
//! stacked by series. Computed once per library change (not every frame), so thousands
//! of books scroll smoothly.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::library::{Entry, Kind};
use crate::settings::{Store, now_secs};

/// Sidebar shelves.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Shelf {
    All,
    Reading,
    Unread,
    Finished,
    Hidden,
    /// "보기 예약": the reader's read-next list, in their order.
    Queue,
    Bookmarks,
    /// Added in the last two weeks.
    Recent,
    /// Series with a finished volume and unread volumes added after the last reading.
    NewVolumes,
    /// Books that need a hand: not stacked, the same volume twice, missing volumes.
    Tidy,
    /// Series whose book information lookup was unsure ("확인 필요").
    Review,
    /// Books under a folder (a library folder or any folder inside one).
    Folder(PathBuf),
}

/// Image books (archives, image folders) or text books. Format, not genre.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Format {
    #[default]
    Any,
    Image,
    Text,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sort {
    #[default]
    Recent,
    Title,
    Added,
    Rating,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Query {
    pub shelf: Shelf,
    pub format: Format,
    pub sort: Sort,
    pub search: String,
    /// Only books and series rated at least this many stars (0 = all).
    pub min_rating: u8,
    /// The stack being browsed (drilled into), by group.
    pub series: Option<String>,
    /// Genre/tag filter (canonical ids); a series must have all of them.
    pub tags: Vec<String>,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            shelf: Shelf::All,
            format: Format::Any,
            sort: Sort::Recent,
            search: String::new(),
            min_rating: 0,
            series: None,
            tags: Vec::new(),
        }
    }
}

/// Why a book or stack is on the "정리 필요" shelf.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    /// Alone, in a folder whose other books form a stack.
    Ungrouped,
    /// The same volume number more than once.
    Duplicate(u32),
    /// Volume numbers missing between the first and last.
    Gaps(Vec<u32>),
    /// Gone from a library folder that can be read (deleted, or moved out of the
    /// library): kept with its records until the reader forgets it.
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Indices into `store.entries`, in reading order. One book, or a stack.
    pub books: Vec<usize>,
    /// The stack's group when this is a stack (or a series shown as one).
    pub group: Option<String>,
    pub note: Option<Note>,
}

/// Per-book reading state, read once per library change.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stat {
    pub progress: Option<f32>,
    pub last: u64,
    pub off_continue: bool,
}

impl Stat {
    pub fn reading(&self) -> bool {
        matches!(self.progress, Some(p) if p < 0.995)
    }
    pub fn finished(&self) -> bool {
        matches!(self.progress, Some(p) if p >= 0.995)
    }
}

/// A folder in the sidebar tree.
#[derive(Clone, Debug, PartialEq)]
pub struct FolderNode {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub count: usize,
    pub has_children: bool,
}

/// Everything about the library that does not depend on the query.
#[derive(Default)]
pub struct Index {
    pub rev: u64,
    pub len: usize,
    pub stats: Vec<Stat>,
    pub counts: HashMap<Shelf, usize>,
    /// Library folders and the folders inside them that hold books, depth-first.
    pub folders: Vec<FolderNode>,
    pub tidy: Vec<Item>,
    pub new_volumes: HashSet<usize>,
    /// Books per genre/tag (canonical id), in the tag list's order; only tags in use.
    pub tags: Vec<(String, usize)>,
}

const RECENT_SECS: u64 = 14 * 86_400;

impl Index {
    pub fn build(store: &Store) -> Self {
        let stats: Vec<Stat> = store
            .entries
            .iter()
            .map(|e| {
                let st = store.books.get(&Store::key(&e.path));
                Stat {
                    progress: store.progress(&e.path),
                    last: st.map(|b| b.last_opened).unwrap_or(0),
                    off_continue: st.is_some_and(|b| b.off_continue),
                }
            })
            .collect();
        let now = now_secs();
        let first = first_import(store);
        let mut idx = Self {
            rev: store.rev,
            len: store.entries.len(),
            ..Default::default()
        };
        // new volumes: per stack, unread books added after the stack was last read,
        // in stacks with at least one finished volume
        let mut by_group: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, e) in store.entries.iter().enumerate() {
            if !e.hidden && e.missing == 0 {
                by_group.entry(e.group.as_str()).or_default().push(i);
            }
        }
        for books in by_group.values() {
            if books.len() < 2 || !books.iter().any(|&i| stats[i].finished()) {
                continue;
            }
            let last_read = books.iter().map(|&i| stats[i].last).max().unwrap_or(0);
            for &i in books {
                let added = store.entries[i].added;
                if stats[i].progress.is_none() && added > last_read && added > first {
                    idx.new_volumes.insert(i);
                }
            }
        }
        idx.tidy = tidy(store, &by_group);
        let queue: HashSet<&Path> = store.queue.iter().map(PathBuf::as_path).collect();
        let mut tag_n: HashMap<&str, usize> = HashMap::new();
        let mut c = |s: Shelf| *idx.counts.entry(s).or_default() += 1;
        for (i, e) in store.entries.iter().enumerate() {
            if e.missing != 0 {
                continue; // on "정리 필요" only
            }
            if e.hidden {
                c(Shelf::Hidden);
                continue;
            }
            let s = stats[i];
            c(Shelf::All);
            if s.reading() {
                c(Shelf::Reading);
            } else if s.finished() {
                c(Shelf::Finished);
            } else {
                c(Shelf::Unread);
            }
            if queue.contains(e.path.as_path()) {
                c(Shelf::Queue);
            }
            if recent(now, first, e.added) {
                c(Shelf::Recent);
            }
            if let Some(m) = store.meta.get(&e.group) {
                if m.state == crate::meta::State::Review {
                    c(Shelf::Review);
                }
                for t in &m.tags {
                    *tag_n.entry(t.as_str()).or_default() += 1;
                }
            }
        }
        idx.tags = crate::meta::tags::TAGS
            .iter()
            .filter_map(|t| tag_n.get(t).map(|n| (t.to_string(), *n)))
            .collect();
        idx.counts.insert(Shelf::NewVolumes, idx.new_volumes.len());
        idx.counts.insert(Shelf::Bookmarks, store.bookmarks.len());
        idx.counts
            .insert(Shelf::Tidy, idx.tidy.iter().map(|t| t.books.len()).sum());
        idx.folders = folder_tree(store);
        for f in &idx.folders {
            idx.counts.insert(Shelf::Folder(f.path.clone()), f.count);
        }
        idx.stats = stats;
        idx
    }

    pub fn count(&self, s: &Shelf) -> usize {
        self.counts.get(s).copied().unwrap_or(0)
    }

    pub fn stale(&self, store: &Store) -> bool {
        self.rev != store.rev || self.len != store.entries.len()
    }
}

/// The books on screen for a query.
#[derive(Default)]
pub struct Page {
    /// "이어 읽기": books being read, most recent first.
    pub reading: Vec<usize>,
    /// The front of "보기 예약", shown after the books being read.
    pub up_next: Vec<usize>,
    pub items: Vec<Item>,
    /// Items are in the reader's own order and can be dragged (보기 예약, a series).
    pub reorderable: bool,
}

pub fn page(store: &Store, idx: &Index, q: &Query) -> Page {
    let e = &store.entries;
    let st = &idx.stats;
    let needle = q.search.to_lowercase();
    let meta = |i: usize| store.meta.get(&e[i].group);
    let text_ok = |i: usize| {
        needle.is_empty()
            || e[i].title.to_lowercase().contains(&needle)
            || e[i].series.to_lowercase().contains(&needle)
            || e[i].path.to_string_lossy().to_lowercase().contains(&needle)
            // the original title or an author found online
            || meta(i).is_some_and(|m| {
                m.has_info()
                    && m.titles
                        .iter()
                        .chain(&m.authors)
                        .any(|t| t.to_lowercase().contains(&needle))
            })
    };
    let tags_ok = |i: usize| {
        q.tags.is_empty()
            || meta(i).is_some_and(|m| m.has_info() && q.tags.iter().all(|t| m.tags.contains(t)))
    };
    let format_ok = |i: usize| match q.format {
        Format::Any => true,
        Format::Image => e[i].kind == Kind::Comic,
        Format::Text => e[i].kind == Kind::Novel,
    };
    let mut out = Page::default();

    if let Some(group) = &q.series {
        let hidden = q.shelf == Shelf::Hidden;
        let pos: HashMap<&Path, usize> = e
            .iter()
            .enumerate()
            .map(|(i, b)| (b.path.as_path(), i))
            .collect();
        let missing_ok = q.shelf == Shelf::Tidy;
        out.items = store
            .volumes(group)
            .into_iter()
            .filter(|b| b.hidden == hidden && (b.missing == 0 || missing_ok))
            .filter_map(|b| pos.get(b.path.as_path()).copied())
            .map(single)
            .collect();
        out.reorderable = !hidden && out.items.len() > 1;
        return out;
    }

    match &q.shelf {
        Shelf::Queue => {
            let pos: HashMap<&Path, usize> = e
                .iter()
                .enumerate()
                .map(|(i, b)| (b.path.as_path(), i))
                .collect();
            out.items = store
                .queue
                .iter()
                .filter_map(|p| pos.get(p.as_path()).copied())
                .filter(|&i| {
                    !e[i].hidden && e[i].missing == 0 && text_ok(i) && format_ok(i) && tags_ok(i)
                })
                .map(single)
                .collect();
            out.reorderable = needle.is_empty() && q.format == Format::Any;
            return out;
        }
        Shelf::Tidy => {
            out.items = idx
                .tidy
                .iter()
                .filter(|t| t.books.iter().any(|&i| text_ok(i) && format_ok(i)))
                .cloned()
                .collect();
            return out;
        }
        Shelf::Bookmarks => return out, // drawn as a list by the view
        _ => {}
    }

    let now = now_secs();
    let first = first_import(store);
    let on_shelf = |i: usize| -> bool {
        let b = &e[i];
        match &q.shelf {
            _ if b.missing != 0 => false,
            Shelf::Hidden => b.hidden,
            _ if b.hidden => false,
            Shelf::All => true,
            Shelf::Reading => st[i].reading(),
            Shelf::Unread => st[i].progress.is_none(),
            Shelf::Finished => st[i].finished(),
            Shelf::Recent => recent(now, first, b.added),
            Shelf::NewVolumes => idx.new_volumes.contains(&i),
            Shelf::Folder(f) => b.path.starts_with(f),
            Shelf::Review => meta(i).is_some_and(|m| m.state == crate::meta::State::Review),
            Shelf::Queue | Shelf::Tidy | Shelf::Bookmarks => false,
        }
    };
    let list: Vec<usize> = (0..e.len())
        .filter(|&i| on_shelf(i) && format_ok(i) && text_ok(i) && tags_ok(i))
        .collect();

    if needle.is_empty() && q.min_rating == 0 && matches!(q.shelf, Shelf::All | Shelf::Reading) {
        let mut reading: Vec<usize> = list
            .iter()
            .copied()
            .filter(|&i| st[i].reading() && !st[i].off_continue)
            .collect();
        reading.sort_by_key(|&i| std::cmp::Reverse(st[i].last));
        reading.truncate(4);
        out.reading = reading;
        if q.shelf == Shelf::All {
            let pos: HashMap<&Path, usize> = e
                .iter()
                .enumerate()
                .map(|(i, b)| (b.path.as_path(), i))
                .collect();
            out.up_next = store
                .queue
                .iter()
                .filter_map(|p| pos.get(p.as_path()).copied())
                .filter(|&i| {
                    !e[i].hidden && e[i].missing == 0 && !out.reading.contains(&i) && format_ok(i)
                })
                .take(2)
                .collect();
        }
    }

    // Hidden books are listed one by one, so each can be brought back.
    let stacked = q.shelf != Shelf::Hidden;
    let mut items: Vec<Item> = if stacked {
        let mut order: Vec<&str> = Vec::new();
        let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
        for &i in &list {
            let g = e[i].group.as_str();
            groups
                .entry(g)
                .or_insert_with(|| {
                    order.push(g);
                    Vec::new()
                })
                .push(i);
        }
        order
            .into_iter()
            .map(|g| {
                let mut books = groups.remove(g).unwrap_or_default();
                if books.len() > 1 {
                    let ordered = store.volumes(g);
                    let rank: HashMap<&Path, usize> = ordered
                        .iter()
                        .enumerate()
                        .map(|(r, b)| (b.path.as_path(), r))
                        .collect();
                    books.sort_by_key(|&i| rank.get(e[i].path.as_path()).copied().unwrap_or(0));
                }
                Item {
                    group: (books.len() > 1).then(|| g.to_string()),
                    books,
                    note: None,
                }
            })
            .collect()
    } else {
        list.iter().map(|&i| single(i)).collect()
    };

    let rating = |it: &Item| -> u32 {
        // tenths of a star, so a series average of 4.5 sorts above 4
        match &it.group {
            Some(g) => series_rating(store, g, &it.books)
                .map(|(r, _)| (r * 10.0).round() as u32)
                .unwrap_or(0),
            None => e[it.books[0]].rating as u32 * 10,
        }
    };
    if q.min_rating > 0 {
        let min = q.min_rating as u32 * 10;
        // a series counts by its own rating, else the average of its rated volumes;
        // a book alone by its own
        items.retain(|it| rating(it) >= min);
    }
    match q.sort {
        Sort::Recent => items.sort_by_cached_key(|it| {
            let last = it.books.iter().map(|&i| st[i].last).max().unwrap_or(0);
            let added = it.books.iter().map(|&i| e[i].added).max().unwrap_or(0);
            (std::cmp::Reverse(last), std::cmp::Reverse(added))
        }),
        Sort::Title => items.sort_by(|a, b| {
            natord::compare_ignore_case(&item_title(store, a), &item_title(store, b))
        }),
        Sort::Added => items.sort_by_cached_key(|it| {
            std::cmp::Reverse(it.books.iter().map(|&i| e[i].added).max().unwrap_or(0))
        }),
        Sort::Rating => items.sort_by_cached_key(|it| std::cmp::Reverse(rating(it))),
    }
    out.items = items;
    out
}

/// When the library was first filled: books from that first scan are not "new".
fn first_import(store: &Store) -> u64 {
    store
        .entries
        .iter()
        .map(|e| e.added)
        .filter(|&a| a > 0)
        .min()
        .map(|a| a + 120)
        .unwrap_or(0)
}

fn recent(now: u64, first: u64, added: u64) -> bool {
    added > first && now.saturating_sub(added) < RECENT_SECS
}

fn single(i: usize) -> Item {
    Item {
        books: vec![i],
        group: None,
        note: None,
    }
}

/// The name under a cover: the series for a stack, else the book's title.
pub fn item_title(store: &Store, it: &Item) -> String {
    let b = &store.entries[it.books[0]];
    if it.group.is_some() && !b.series.is_empty() {
        b.series.clone()
    } else {
        b.title.clone()
    }
}

/// A series' rating: its own (`true`) if the reader set one, else the average of its
/// rated volumes (`false`, shown dim).
pub fn series_rating(store: &Store, group: &str, books: &[usize]) -> Option<(f32, bool)> {
    if let Some(&r) = store.series_ratings.get(group).filter(|r| **r > 0) {
        return Some((r as f32, true));
    }
    let rated: Vec<f32> = books
        .iter()
        .map(|&i| store.entries[i].rating)
        .filter(|&r| r > 0)
        .map(f32::from)
        .collect();
    (!rated.is_empty()).then(|| (rated.iter().sum::<f32>() / rated.len() as f32, false))
}

/// "정리 필요": books alone in a folder whose other books are stacked, stacks with the
/// same volume twice, and stacks with missing volumes.
fn tidy(store: &Store, by_group: &HashMap<&str, Vec<usize>>) -> Vec<Item> {
    let e = &store.entries;
    let mut out = Vec::new();
    // gone from disk, by stack: first, as they are what the reader may want to clear
    let mut order: Vec<&str> = Vec::new();
    let mut gone: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, b) in e.iter().enumerate() {
        if b.missing != 0 {
            gone.entry(b.group.as_str())
                .or_insert_with(|| {
                    order.push(b.group.as_str());
                    Vec::new()
                })
                .push(i);
        }
    }
    order.sort_unstable();
    for g in order {
        let mut books = gone.remove(g).unwrap_or_default();
        books.sort_by(|&a, &b| e[a].path.cmp(&e[b].path));
        out.push(Item {
            group: (books.len() > 1).then(|| g.to_string()),
            books,
            note: Some(Note::Missing),
        });
    }
    // alone, beside a stack in the same folder
    let mut by_dir: HashMap<&Path, Vec<usize>> = HashMap::new();
    for (i, b) in e.iter().enumerate() {
        if !b.hidden
            && b.missing == 0
            && let Some(d) = b.path.parent()
        {
            by_dir.entry(d).or_default().push(i);
        }
    }
    let mut ungrouped: Vec<usize> = Vec::new();
    for books in by_dir.values() {
        if books.len() < 3 {
            continue;
        }
        let stacked = books
            .iter()
            .filter(|&&i| {
                by_group
                    .get(e[i].group.as_str())
                    .is_some_and(|g| g.len() > 1)
            })
            .count();
        if stacked * 2 < books.len() {
            continue; // a folder of unrelated books (a collection), not a series
        }
        ungrouped.extend(books.iter().copied().filter(|&i| {
            by_group
                .get(e[i].group.as_str())
                .is_none_or(|g| g.len() < 2)
        }));
    }
    ungrouped.sort_by(|&a, &b| e[a].path.cmp(&e[b].path));
    out.extend(ungrouped.into_iter().map(|i| Item {
        books: vec![i],
        group: None,
        note: Some(Note::Ungrouped),
    }));
    // duplicates and gaps, per stack
    let mut stacks: Vec<(&str, &Vec<usize>)> = by_group
        .iter()
        .filter(|(_, b)| b.len() > 1)
        .map(|(g, b)| (*g, b))
        .collect();
    stacks.sort_by(|a, b| a.0.cmp(b.0));
    for (g, books) in stacks {
        let mut seen: BTreeMap<u32, usize> = BTreeMap::new();
        for &i in books {
            if let Some(v) = e[i].volume {
                *seen.entry(v).or_default() += 1;
            }
        }
        let note = if let Some((&v, _)) = seen.iter().find(|(_, n)| **n > 1) {
            Some(Note::Duplicate(v))
        } else {
            let (Some(&lo), Some(&hi)) = (seen.keys().next(), seen.keys().last()) else {
                continue;
            };
            // a missing volume or two in a run; chapter lists with wide gaps are left alone
            let gaps: Vec<u32> = (lo..hi).filter(|v| !seen.contains_key(v)).collect();
            (!gaps.is_empty() && gaps.len() <= 3 && hi - lo < 200).then_some(Note::Gaps(gaps))
        };
        if let Some(note) = note {
            let ordered = store.volumes(g);
            let rank: HashMap<&Path, usize> = ordered
                .iter()
                .enumerate()
                .map(|(r, b)| (b.path.as_path(), r))
                .collect();
            let mut books = books.clone();
            books.sort_by_key(|&i| rank.get(e[i].path.as_path()).copied().unwrap_or(0));
            out.push(Item {
                books,
                group: Some(g.to_string()),
                note: Some(note),
            });
        }
    }
    out
}

/// Library folders and every folder inside them that holds books (not hidden).
fn folder_tree(store: &Store) -> Vec<FolderNode> {
    let mut out = Vec::new();
    for root in &store.roots {
        let mut counts: BTreeMap<PathBuf, usize> = BTreeMap::new();
        let mut total = 0;
        for b in store.entries.iter().filter(|b| !b.hidden && b.missing == 0) {
            let Ok(rel) = b.path.strip_prefix(root) else {
                continue;
            };
            total += 1;
            // every folder between the root and the book (not the book itself)
            let mut acc = root.clone();
            let comps: Vec<_> = rel.components().collect();
            for c in comps.iter().take(comps.len().saturating_sub(1)) {
                acc.push(c);
                // an archive's volume folders are not folders on disk
                if acc.extension().is_some_and(|x| {
                    crate::source::ARCHIVE_EXTS
                        .iter()
                        .any(|a| x.eq_ignore_ascii_case(a))
                }) {
                    break;
                }
                *counts.entry(acc.clone()).or_default() += 1;
            }
        }
        out.push(FolderNode {
            path: root.clone(),
            name: root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string()),
            depth: 0,
            count: total,
            has_children: !counts.is_empty(),
        });
        // BTreeMap order is depth-first by path, but sort names naturally per level
        let mut nodes: Vec<(PathBuf, usize)> = counts.into_iter().collect();
        nodes.sort_by(|a, b| {
            let ca: Vec<String> = comps_of(&a.0, root);
            let cb: Vec<String> = comps_of(&b.0, root);
            for (x, y) in ca.iter().zip(cb.iter()) {
                let o = natord::compare_ignore_case(x, y);
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            ca.len().cmp(&cb.len())
        });
        for (i, (p, n)) in nodes.iter().enumerate() {
            let depth = p
                .strip_prefix(root)
                .map(|r| r.components().count())
                .unwrap_or(1);
            let has_children = nodes
                .get(i + 1)
                .is_some_and(|(q, _)| q.starts_with(p) && q != p);
            out.push(FolderNode {
                path: p.clone(),
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                depth,
                count: *n,
                has_children,
            });
        }
    }
    out
}

fn comps_of(p: &Path, root: &Path) -> Vec<String> {
    p.strip_prefix(root)
        .map(|r| {
            r.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The paths of all books in the given items (a stack counts as all its volumes).
pub fn paths(store: &Store, items: &[&Item]) -> Vec<PathBuf> {
    items
        .iter()
        .flat_map(|it| it.books.iter().map(|&i| store.entries[i].path.clone()))
        .collect()
}

/// Is `e` in the read-next list?
pub fn queued(store: &Store, e: &Entry) -> bool {
    store.queue.iter().any(|p| p == &e.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(paths: &[&str]) -> Store {
        let mut s = Store::default();
        let now = now_secs();
        for p in paths {
            s.entries
                .push(Entry::new(Path::new(p), Kind::Comic, now - 30 * 86_400));
        }
        s.regroup();
        s
    }

    #[test]
    fn shelves_count_and_filter() {
        let mut s = store(&["/m/A/A 1.zip", "/m/A/A 2.zip", "/m/A/A 3.zip", "/m/B.zip"]);
        s.roots.push(PathBuf::from("/m"));
        let p = |i: usize| s.entries[i].path.clone();
        let (a1, a2, b) = (p(0), p(1), p(3));
        s.mark_read(&[a1.clone()], true);
        s.entries[3].hidden = true;
        s.queue = vec![a2.clone(), b];
        s.touch();
        let idx = Index::build(&s);
        assert_eq!(idx.count(&Shelf::All), 3);
        assert_eq!(idx.count(&Shelf::Finished), 1);
        assert_eq!(idx.count(&Shelf::Unread), 2);
        assert_eq!(idx.count(&Shelf::Hidden), 1);
        assert_eq!(
            idx.count(&Shelf::Queue),
            1,
            "hidden books leave the queue view"
        );
        assert_eq!(idx.count(&Shelf::Folder(PathBuf::from("/m/A"))), 3);
        let all = page(&s, &idx, &Query::default());
        assert_eq!(all.items.len(), 1, "A's volumes stack; B is hidden");
        assert_eq!(all.items[0].books.len(), 3);
        let unread = page(
            &s,
            &idx,
            &Query {
                shelf: Shelf::Unread,
                ..Default::default()
            },
        );
        assert_eq!(unread.items[0].books.len(), 2);
        let q = page(
            &s,
            &idx,
            &Query {
                shelf: Shelf::Queue,
                ..Default::default()
            },
        );
        assert!(q.reorderable);
        assert_eq!(s.entries[q.items[0].books[0]].path, a2);
        let hidden = page(
            &s,
            &idx,
            &Query {
                shelf: Shelf::Hidden,
                ..Default::default()
            },
        );
        assert_eq!(hidden.items.len(), 1);
    }

    #[test]
    fn minimum_rating_filters_books_and_series() {
        let mut s = store(&["/m/A/A 1.zip", "/m/A/A 2.zip", "/m/B.zip", "/m/C.zip"]);
        s.entries[0].rating = 5; // series A averages 5 until it has its own rating
        s.entries[2].rating = 3;
        s.touch();
        let idx = Index::build(&s);
        let q = |min| Query {
            min_rating: min,
            ..Default::default()
        };
        assert_eq!(page(&s, &idx, &q(0)).items.len(), 3);
        assert_eq!(page(&s, &idx, &q(3)).items.len(), 2);
        assert_eq!(page(&s, &idx, &q(4)).items.len(), 1);
        let g = s.entries[0].group.clone();
        s.series_ratings.insert(g, 2);
        s.touch();
        let idx = Index::build(&s);
        assert_eq!(
            page(&s, &idx, &q(4)).items.len(),
            0,
            "own series rating wins"
        );
    }

    #[test]
    fn own_volume_order_wins() {
        let mut s = store(&["/m/A/A 1.zip", "/m/A/A 2.zip", "/m/A/A 3.zip"]);
        let g = s.entries[0].group.clone();
        s.volume_order
            .insert(g.clone(), vec![PathBuf::from("/m/A/A 3.zip")]);
        let v: Vec<_> = s.volumes(&g).iter().map(|e| e.volume).collect();
        assert_eq!(v, [Some(3), Some(1), Some(2)]);
        assert_eq!(
            s.neighbour(Path::new("/m/A/A 3.zip"), 1),
            Some(PathBuf::from("/m/A/A 1.zip"))
        );
    }

    #[test]
    fn merge_and_split_survive_regroup() {
        let mut s = store(&["/m/A/A 1.zip", "/m/A/A 2.zip", "/m/x/Side story.zip"]);
        let g = s.entries[0].group.clone();
        s.set_series(&[PathBuf::from("/m/x/Side story.zip")], &g, "A");
        assert_eq!(s.entries[2].group, g);
        s.regroup();
        assert_eq!(s.entries[2].group, g);
        s.set_series(&[PathBuf::from("/m/A/A 2.zip")], "", "");
        assert_ne!(s.entries[1].group, g);
    }

    #[test]
    fn tidy_finds_duplicates_gaps_and_strays() {
        let s = store(&[
            "/m/A/A 1.zip",
            "/m/A/A 2.zip",
            "/m/A/A 4.zip",
            "/m/A/zzz.zip",
            "/m/B/B 1.zip",
            "/m/B/B 1~2권/B 1.zip",
        ]);
        let idx = Index::build(&s);
        let notes: Vec<_> = idx.tidy.iter().map(|t| t.note.clone().unwrap()).collect();
        assert!(notes.contains(&Note::Ungrouped), "{notes:?}");
        assert!(notes.contains(&Note::Gaps(vec![3])), "{notes:?}");
        assert!(notes.contains(&Note::Duplicate(1)), "{notes:?}");
    }

    #[test]
    fn new_volumes_after_finishing() {
        let mut s = store(&["/m/A/A 1.zip", "/m/A/A 2.zip"]);
        let a1 = s.entries[0].path.clone();
        s.mark_read(&[a1], true);
        s.entries.push(Entry::new(
            Path::new("/m/A/A 3.zip"),
            Kind::Comic,
            now_secs() + 5,
        ));
        s.regroup();
        let idx = Index::build(&s);
        assert_eq!(idx.count(&Shelf::NewVolumes), 1);
    }
}
