//! The library home's side of the app: applying what the shelf asked for (hide, rate,
//! queue, regroup …), dropped files and folders, and the notice bar with "되돌리기".

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use manga_readers_room::i18n::{self, t, tf};
use manga_readers_room::library;
use manga_readers_room::presence::{self, Place};
use manga_readers_room::settings::{self, Forgotten, Store};

use super::App;
use crate::library_view;

/// A message at the bottom of the library, with an optional button.
pub struct Notice {
    text: String,
    button: Option<(String, Fix)>,
    at: Instant,
}

/// What a notice's button does.
#[derive(Clone)]
enum Fix {
    Unhide(Vec<PathBuf>, bool),
    RemoveRoot(PathBuf),
    AddRoot(PathBuf),
    Unexclude(PathBuf),
    /// Put back what "기록 지우기" removed.
    Restore(Box<Forgotten>),
    Rescan,
    Relocate(PathBuf),
    ShowTidy,
}

const NOTICE_FOR: Duration = Duration::from_secs(10);

impl App {
    pub(super) fn library(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let dark = ctx.theme() == egui::Theme::Dark;
        let l = library_view::look(dark);
        if let Some(err) = self.error.clone() {
            egui::Panel::bottom("lib-error")
                .frame(egui::Frame::NONE.fill(l.panel).inner_margin(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(l.accent, &err);
                        if ui.small_button("✕").clicked() {
                            self.error = None;
                        }
                    });
                });
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|n| n.at.elapsed() > NOTICE_FOR)
        {
            self.notice = None;
        }
        let mut fix = None;
        let mut close = false;
        if let Some(n) = &self.notice {
            ctx.request_repaint_after(NOTICE_FOR.saturating_sub(n.at.elapsed()));
            egui::Panel::bottom("lib-notice")
                .frame(
                    egui::Frame::NONE
                        .fill(l.panel2)
                        .inner_margin(egui::Margin::symmetric(18, 10)),
                )
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(&n.text);
                        if let Some((label, f)) = &n.button {
                            ui.add_space(8.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(label).color(egui::Color32::WHITE),
                                    )
                                    .fill(l.accent),
                                )
                                .clicked()
                            {
                                fix = Some(f.clone());
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✕").clicked() {
                                close = true;
                            }
                        });
                    });
                });
        }
        if close {
            self.notice = None;
        }
        if let Some(f) = fix {
            self.notice = None;
            self.apply_fix(&ctx, f);
        }
        if let Some((missing, relinked)) = self.bg.scan_news.take() {
            if missing > 0 {
                let mut text = tf("lib.scan_missing", &[&missing.to_string()]);
                if relinked > 0 {
                    text = format!(
                        "{text} · {}",
                        tf("lib.scan_relinked", &[&relinked.to_string()])
                    );
                }
                self.notify(text, Some((t("lib.show_tidy"), Fix::ShowTidy)));
            } else {
                self.notify(tf("lib.scan_relinked", &[&relinked.to_string()]), None);
            }
        }
        let actions = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.lib.ui(ui, &self.store, &mut self.bg, dark))
            .inner;
        for a in actions {
            self.lib_action(&ctx, a);
        }
    }

    fn notify(&mut self, text: String, button: Option<(&str, Fix)>) {
        self.notice = Some(Notice {
            text,
            button: button.map(|(l, f)| (l.to_string(), f)),
            at: Instant::now(),
        });
    }

    fn changed(&mut self) {
        self.store.touch();
        self.dirty = true;
    }

    fn apply_fix(&mut self, ctx: &egui::Context, f: Fix) {
        match f {
            Fix::Unhide(books, hidden) => self.set_hidden(&books, hidden),
            Fix::RemoveRoot(r) => self.remove_root(&r, false),
            Fix::AddRoot(r) => self.add_root(ctx, r, false),
            Fix::Unexclude(p) => {
                self.store.excluded.retain(|x| x != &p);
                self.bg.rescan(ctx, &self.store);
                self.changed();
            }
            Fix::Restore(f) => {
                self.store.restore(*f);
                self.changed();
                self.bg.rescan(ctx, &self.store);
            }
            Fix::Rescan => self.bg.rescan(ctx, &self.store),
            Fix::Relocate(r) => self.relocate(ctx, &r),
            Fix::ShowTidy => self.lib.show(manga_readers_room::shelf::Shelf::Tidy),
        }
    }

    /// A book in a folder that is known to be away says why (drive unplugged, folder
    /// gone) instead of trying. Looks only at what is in memory: the disk is asked on the
    /// opening thread, never here. Returns true when the book cannot be opened.
    fn unavailable(&mut self, p: &Path) -> bool {
        match self.store.place_of(p) {
            Some(st @ (Place::Unplugged | Place::FolderGone)) => {
                self.say_away(p, st);
                true
            }
            _ => false,
        }
    }

    fn say_away(&mut self, p: &Path, place: Place) {
        let root = self.store.roots.iter().find(|r| p.starts_with(r)).cloned();
        let where_ = root
            .as_deref()
            .or(p.parent())
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        if place == Place::Unplugged {
            self.notify(
                tf("lib.open_unplugged", &[&where_]),
                Some((t("lib.rescan"), Fix::Rescan)),
            );
        } else {
            let fix = root.map(|r| (t("lib.relocate"), Fix::Relocate(r)));
            self.notify(tf("lib.open_folder_gone", &[&where_]), fix);
        }
    }

    /// The opening thread did not find the book; `place` is how its library folder (or
    /// its own folder) looks right now. Is the drive or the folder gone, or only the book?
    pub(super) fn book_gone(&mut self, p: &Path, place: Place) {
        if place != Place::Online {
            let root = self.store.roots.iter().find(|r| p.starts_with(r)).cloned();
            let key = match (root, p.parent()) {
                (Some(r), _) => Some(r),
                (None, Some(dir)) => {
                    Some(presence::mount_point(dir).unwrap_or_else(|| dir.to_path_buf()))
                }
                (None, None) => None,
            };
            if let Some(key) = key {
                self.store.places.insert(key, place);
                self.changed();
            }
            self.say_away(p, place);
            return;
        }
        let now = settings::now_secs();
        for e in &mut self.store.entries {
            if e.path == p && e.missing == 0 {
                e.missing = now;
            }
        }
        self.changed();
        self.notify(
            t("lib.open_missing").to_string(),
            Some((t("lib.show_tidy"), Fix::ShowTidy)),
        );
    }

    /// "위치 바꾸기": the reader shows where a library folder is now; every record follows.
    fn relocate(&mut self, ctx: &egui::Context, old: &Path) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(d) = old.ancestors().skip(1).find(|d| d.is_dir()) {
            dialog = dialog.set_directory(d);
        }
        let Some(new) = dialog.pick_folder() else {
            return;
        };
        if new == old {
            return;
        }
        let moved = self.store.rebase(old, &new);
        self.store.places.remove(&new);
        self.bg.move_covers(&moved);
        self.bg.rescan(ctx, &self.store);
        self.changed();
        self.notify(
            tf(
                "lib.relocated",
                &[&folder_name(&new), &moved.len().to_string()],
            ),
            None,
        );
    }

    pub(super) fn lib_action(&mut self, ctx: &egui::Context, action: library_view::Action) {
        use library_view::Action as A;
        match action {
            A::Open(p) if self.unavailable(&p) => {}
            A::OpenAt(p, ..) if self.unavailable(&p) => {}
            A::Open(p) => {
                self.open_checked = true;
                self.open(&p);
            }
            A::OpenAt(p, page, offset) => {
                self.jump = Some((page, offset));
                self.open_checked = true;
                self.open(&p);
            }
            A::OpenFile => self.act(ctx, super::Action::OpenFile),
            A::Meta(m) => self.meta_action(ctx, m),
            A::AddRoot => {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.add_root(ctx, p, true);
                }
            }
            A::RemoveRoot(r) => self.remove_root(&r, true),
            A::MoveRoot(r, by) => {
                if settings::move_root(&mut self.store.roots, &r, by) {
                    self.changed();
                }
            }
            A::ExcludeFolder(p) => {
                if !self.store.excluded.contains(&p) {
                    self.store.excluded.push(p.clone());
                }
                let before = self.store.entries.len();
                self.store.entries.retain(|e| !e.path.starts_with(&p));
                let n = before - self.store.entries.len();
                self.changed();
                let name = folder_name(&p);
                self.notify(
                    tf("lib.excluded_notice", &[&name, &n.to_string()]),
                    Some((t("lib.undo"), Fix::Unexclude(p))),
                );
            }
            A::Rescan => self.bg.rescan(ctx, &self.store),
            A::RescanFolder(dir) => self.bg.rescan_in(ctx, &self.store, Some(&dir)),
            A::Theme(th) => {
                self.store.ui_theme = th;
                self.dirty = true;
            }
            A::Settings => self.settings.open = !self.settings.open,
            A::Language(l) => {
                i18n::set_language(l.as_deref());
                self.store.language = l;
                self.dirty = true;
            }
            A::Hide(books, hidden) => {
                self.set_hidden(&books, hidden);
                let n = books.len().to_string();
                let text = if hidden {
                    tf("lib.hidden_notice", &[&n])
                } else {
                    tf("lib.unhidden_notice", &[&n])
                };
                self.notify(text, Some((t("lib.undo"), Fix::Unhide(books, !hidden))));
            }
            A::Queue(books, on) => {
                if on {
                    for b in books {
                        if !self.store.queue.contains(&b) {
                            self.store.queue.push(b);
                        }
                    }
                } else {
                    self.store.queue.retain(|q| !books.contains(q));
                }
                self.changed();
            }
            A::QueueOrder(order) => {
                // books not on screen (hidden, filtered) keep their place at the end
                let rest: Vec<PathBuf> = self
                    .store
                    .queue
                    .iter()
                    .filter(|q| !order.contains(q))
                    .cloned()
                    .collect();
                self.store.queue = order;
                self.store.queue.extend(rest);
                self.changed();
            }
            A::Rate(books, r) => {
                for e in &mut self.store.entries {
                    if books.contains(&e.path) {
                        e.rating = r.min(5);
                    }
                }
                self.changed();
            }
            A::RateSeries(g, r) => {
                if r == 0 {
                    self.store.series_ratings.remove(&g);
                } else {
                    self.store.series_ratings.insert(g, r.min(5));
                }
                self.changed();
            }
            A::MarkRead(books, read) => {
                self.store.mark_read(&books, read);
                self.changed();
            }
            A::OffContinue(p) => {
                if let Some(b) = self.store.books.get_mut(&Store::key(&p)) {
                    b.off_continue = true;
                }
                self.changed();
            }
            A::SetSeries(books, group, series) => {
                self.store.set_series(&books, &group, &series);
                self.changed();
            }
            A::VolumeOrder(g, order) => {
                self.store.volume_order.insert(g, order);
                self.changed();
            }
            A::Reveal(p) => reveal(&p),
            A::OpenFolder(p) => open_folder(&p),
            A::RemoveBookmark(i) => {
                if i < self.store.bookmarks.len() {
                    self.store.bookmarks.remove(i);
                    self.changed();
                }
            }
            A::SaveUi(u) => {
                self.store.library_ui = u;
                self.dirty = true;
            }
            A::Forget(books) => {
                let set: std::collections::HashSet<PathBuf> = books.into_iter().collect();
                let f = self.store.forget(&|p| set.contains(p), None);
                self.changed();
                self.notify(
                    tf("lib.forgotten", &[&f.entries.len().to_string()]),
                    Some((t("lib.undo"), Fix::Restore(Box::new(f)))),
                );
            }
            A::ForgetRoot(root) => {
                let f = self.store.forget(&|p| p.starts_with(&root), Some(&root));
                self.changed();
                self.notify(
                    tf(
                        "lib.root_forgotten",
                        &[&folder_name(&root), &f.entries.len().to_string()],
                    ),
                    Some((t("lib.undo"), Fix::Restore(Box::new(f)))),
                );
            }
            A::Relocate(root) => self.relocate(ctx, &root),
        }
    }

    fn set_hidden(&mut self, books: &[PathBuf], hidden: bool) {
        for e in &mut self.store.entries {
            if books.contains(&e.path) {
                e.hidden = hidden;
            }
        }
        self.changed();
    }

    fn add_root(&mut self, ctx: &egui::Context, p: PathBuf, with_undo: bool) {
        if self.store.roots.iter().any(|r| p.starts_with(r)) {
            self.notify(tf("lib.already_in", &[&folder_name(&p)]), None);
            self.bg.rescan(ctx, &self.store);
            return;
        }
        // a new root that contains old ones replaces them
        self.store.roots.retain(|r| !r.starts_with(&p));
        self.store.roots.push(p.clone());
        self.store.excluded.retain(|x| x != &p);
        self.bg.rescan(ctx, &self.store);
        self.changed();
        if with_undo {
            self.notify(
                tf("lib.root_added", &[&folder_name(&p)]),
                Some((t("lib.undo"), Fix::RemoveRoot(p))),
            );
        }
    }

    fn remove_root(&mut self, r: &Path, with_undo: bool) {
        self.store.roots.retain(|x| x != r);
        self.store.places.remove(r);
        // Books under that folder leave the shelf; their reading state is kept.
        self.store.entries.retain(|e| !e.path.starts_with(r));
        self.changed();
        if with_undo {
            self.notify(
                tf("lib.root_removed", &[&folder_name(r)]),
                Some((t("lib.undo"), Fix::AddRoot(r.to_path_buf()))),
            );
        }
    }

    /// A file or folder dropped on the window, or opened from Explorer ("Open with",
    /// the folder right-click menu, the command line). A folder with pictures in it is a
    /// book and opens. Any other folder (a series of volume files, a shelf of series, a
    /// folder of TXT or PDF) joins the library and the library shows it; a folder that
    /// holds a single series opens that series. A book opens and its folder joins too,
    /// unless that folder is a catch-all such as Downloads (then only the book is added,
    /// and the notice offers the folder).
    pub(super) fn dropped(&mut self, ctx: &egui::Context, p: &Path) {
        if p.is_dir() && !has_own_pages(p) {
            self.view = super::View::Library;
            self.book = None;
            self.text = None;
            self.lib.focus_folder(p);
            if self.store.roots.iter().any(|r| p.starts_with(r)) {
                self.bg.rescan(ctx, &self.store);
                return;
            }
            if guarded(p) {
                self.notify(
                    tf("lib.drop_guarded_folder", &[&folder_name(p)]),
                    Some((t("lib.add_anyway"), Fix::AddRoot(p.to_path_buf()))),
                );
                return;
            }
            self.add_root(ctx, p.to_path_buf(), true);
            return;
        }
        self.open(p);
        let Some(dir) = p.parent().map(Path::to_path_buf) else {
            return;
        };
        if self.store.roots.iter().any(|r| p.starts_with(r)) {
            return;
        }
        if guarded(&dir) {
            self.notify(
                tf("lib.drop_book_only", &[&folder_name(&dir)]),
                Some((t("lib.add_folder_too"), Fix::AddRoot(dir))),
            );
        } else {
            self.add_root(ctx, dir, true);
        }
    }
}

fn folder_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// Does a folder have pictures directly in it (so it is a book itself)?
fn has_own_pages(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok()).any(|e| {
                e.file_name().to_str().is_some_and(|n| {
                    !n.starts_with('.')
                        && manga_readers_room::source::has_ext(
                            n,
                            manga_readers_room::source::IMAGE_EXTS,
                        )
                })
            })
        })
        .unwrap_or(false)
}

/// Does a folder hold books in sub-folders or as files (not only its own pages)?
#[allow(dead_code)]
fn has_books_inside(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok()).any(|e| {
                let p = e.path();
                if p.is_dir() {
                    return true;
                }
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    let n = n.to_lowercase();
                    [
                        ".zip", ".cbz", ".rar", ".cbr", ".7z", ".cb7", ".epub", ".txt", ".pdf",
                    ]
                    .iter()
                    .any(|x| n.ends_with(x))
                })
            })
        })
        .unwrap_or(false)
}

/// Folders that should not become library folders by a drop: drive roots, the home
/// folder, Downloads / Desktop / Documents, and folders that are mostly not books.
fn guarded(dir: &Path) -> bool {
    if dir.parent().is_none() {
        return true;
    }
    if let Some(u) = directories::UserDirs::new() {
        let special = [
            Some(u.home_dir()),
            u.download_dir(),
            u.desktop_dir(),
            u.document_dir(),
        ];
        if special.iter().flatten().any(|s| *s == dir) {
            return true;
        }
    }
    // mostly other files: more than 10 files and under a third of them books
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    let (mut files, mut books) = (0usize, 0usize);
    for e in rd.filter_map(|e| e.ok()).take(2000) {
        let p = e.path();
        if p.is_file() {
            files += 1;
            if library::classify(&p).is_some()
                || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
            {
                books += 1;
            }
        }
    }
    files > 10 && books * 3 < files
}

/// Explorer reads its own command line: `/select,"C:\a b\c"` works, but the whole
/// argument in quotes (what `Command::arg` writes for a path with a space) is not
/// understood and Explorer opens Documents instead. So the line is written by hand.
#[cfg(windows)]
fn explorer(args: String) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer").raw_arg(args).spawn();
}

/// Windows paths in Explorer's form: backslashes, no quote marks (they cannot be in a
/// file name anyway).
#[cfg(windows)]
fn win_path(p: &Path) -> String {
    p.display().to_string().replace('/', "\\").replace('"', "")
}

/// Open a folder itself in Explorer (a folder of the sidebar's tree).
fn open_folder(p: &Path) {
    #[cfg(windows)]
    explorer(format!("\"{}\"", win_path(p)));
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    }
}

/// Show a book in Explorer: its folder opens with the book selected. A volume inside an
/// archive shows the archive.
fn reveal(p: &Path) {
    let target = manga_readers_room::source::split_archive_path(p)
        .map(|(a, _)| a)
        .unwrap_or_else(|| p.to_path_buf());
    #[cfg(windows)]
    explorer(format!("/select,\"{}\"", win_path(&target)));
    #[cfg(not(windows))]
    {
        let dir = if target.is_dir() {
            target.clone()
        } else {
            target
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(target.clone())
        };
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}
