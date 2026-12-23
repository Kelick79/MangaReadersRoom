//! The app's side of "AI Smart 도서 정보": feeding the background lookup, taking its
//! results, saving `metadata.json`, and the actions from the shelf and Options.
//!
//! Everything slow (network, the AI CLI, even finding the CLI on disk) runs on other
//! threads; this file only moves small messages, so the window never waits.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use manga_readers_room::i18n::{t, tf};
use manga_readers_room::library::Kind;
use manga_readers_room::meta::ai::{self, Cli};
use manga_readers_room::meta::worker::{AiConf, Cmd, Event, Job, Worker};
use manga_readers_room::meta::{CliKind, SeriesMeta, State, Via};

use super::{App, View};
use crate::library_view::MetaAct;

/// Wait this long after a scan before looking series up, so a big import settles first.
const SETTLE: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct MetaRun {
    worker: Option<Worker>,
    /// Groups sent to the worker and not back yet.
    queued: HashSet<String>,
    /// Size of the current round, for "12/40".
    round: usize,
    idle_since: Option<Instant>,
    last_look: Option<Instant>,
    dirty_since: Option<Instant>,
    clis: Vec<Cli>,
    detect_rx: Option<Receiver<Vec<Cli>>>,
    check_rx: Option<Receiver<(CliKind, Result<ai::Timing, String>)>>,
    #[allow(clippy::type_complexity)]
    desc_rx: Option<Receiver<(String, Result<Option<(String, &'static str)>, ()>)>>,
    tr_rx: Option<Receiver<(String, String, Result<String, String>)>>,
    sent_ai: Option<(Option<Cli>, String, u32)>,
    /// The user pressed "check again": say what was found.
    redetect: bool,
}

impl App {
    /// Start-up: look for the AI CLIs without holding up the first frame.
    pub(super) fn meta_start(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let paths = self.store.meta_prefs.cli_paths();
        std::thread::spawn(move || {
            let _ = tx.send(ai::detect(&paths));
            ctx.request_repaint();
        });
        self.meta.detect_rx = Some(rx);
    }

    /// Every frame: cheap bookkeeping only.
    pub(super) fn meta_tick(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.meta.detect_rx
            && let Ok(found) = rx.try_recv()
        {
            self.store.meta.clis = found.iter().map(|c| c.kind).collect();
            self.store.meta.cli_found = found
                .iter()
                .map(|c| (c.kind, c.path.display().to_string(), c.version.clone()))
                .collect();
            self.store.meta.cli_notes = ai::search_notes();
            // a file the reader chose that is gone (an update moved it): back to looking
            // for it automatically, so the next update cannot strand it again
            for kind in [CliKind::Claude, CliKind::Codex] {
                let chosen = self.store.meta_prefs.path_mut(kind).trim().to_string();
                if !chosen.is_empty()
                    && !found
                        .iter()
                        .any(|c| c.kind == kind && c.path == std::path::Path::new(&chosen))
                {
                    log::info!("chosen {} file is gone; looking for it automatically", kind.name());
                    self.store.meta_prefs.path_mut(kind).clear();
                    self.dirty = true;
                }
            }
            self.meta.clis = found;
            self.meta.detect_rx = None;
            self.store.meta.detecting = false;
            if std::mem::take(&mut self.meta.redetect) {
                self.store.meta.ai_note = Some(if self.store.meta.clis.is_empty() {
                    (false, t("meta.cli_still_none").to_string())
                } else {
                    let names: Vec<_> = self.store.meta.clis.iter().map(|c| c.name()).collect();
                    (true, tf("set.info.ai_found", &[&names.join(", ")]))
                });
            } else if self.store.meta.clis.is_empty() && self.store.meta_prefs.ai {
                self.store.meta.ai_note = Some((false, t("meta.ai_missing").to_string()));
            }
        }
        if let Some(rx) = &self.meta.check_rx
            && let Ok(r) = rx.try_recv()
        {
            let (kind, r) = r;
            self.store.meta.checking = None;
            self.store.meta.checking_since = None;
            let note = match r {
                Ok(d) => (
                    true,
                    match (d.cli(), d.model) {
                        (Some(c), Some(m)) => tf(
                            "meta.ai_ok_split",
                            &[
                                &format!("{:.1}", d.total.as_secs_f32()),
                                &format!("{:.1}", c.as_secs_f32()),
                                &format!("{:.1}", m.as_secs_f32()),
                            ],
                        ),
                        _ => tf("meta.ai_ok", &[&format!("{:.1}", d.total.as_secs_f32())]),
                    },
                ),
                Err(e) => (false, e),
            };
            self.store.meta.cli_checks.insert(kind, note.clone());
            self.store.meta.ai_note = Some(note);
            self.meta.check_rx = None;
        }
        if let Some(rx) = &self.meta.desc_rx
            && let Ok((group, r)) = rx.try_recv()
        {
            self.meta.desc_rx = None;
            self.store.meta.describing = None;
            // offline: leave it to ask again next time the window opens
            if let Ok(found) = r
                && let Some(m) = self.store.meta.series.get_mut(&group)
            {
                m.desc_checked = true;
                if let Some((d, src)) = found {
                    m.description = Some(d);
                    m.description_source = Some(src.to_string());
                }
                self.meta.dirty_since.get_or_insert_with(Instant::now);
            }
        }
        if let Some(rx) = &self.meta.tr_rx
            && let Ok((group, lang, r)) = rx.try_recv()
        {
            self.meta.tr_rx = None;
            self.store.meta.translating = None;
            match r {
                Ok(text) => {
                    if let Some(m) = self.store.meta.series.get_mut(&group) {
                        m.translation = Some((lang, text));
                    }
                    self.store.meta.translate_note = None;
                    self.meta.dirty_since.get_or_insert_with(Instant::now);
                }
                Err(e) => self.store.meta.translate_note = Some((group, e)),
            }
        }
        self.meta_pump();
        if !self.store.meta_prefs.online {
            self.store.meta.progress = Default::default();
            return;
        }
        let reading = self.view == View::Reader;
        self.meta_worker(ctx).pause(reading);
        self.store.meta.progress.paused = self.view == View::Reader && !self.meta.queued.is_empty();
        self.meta_sync_ai();
        // look for series without information once scans have settled
        if self.bg.scanning {
            self.meta.idle_since = None;
        } else {
            let idle = *self.meta.idle_since.get_or_insert_with(Instant::now);
            let due = self
                .meta
                .last_look
                .is_none_or(|t| t.elapsed() > Duration::from_secs(10));
            if idle.elapsed() >= SETTLE && due && self.view == View::Library {
                self.meta.last_look = Some(Instant::now());
                self.meta_enqueue_missing();
            } else if idle.elapsed() < SETTLE {
                ctx.request_repaint_after(SETTLE.saturating_sub(idle.elapsed()));
            }
        }
        // save shortly after results stop arriving
        if let Some(t0) = self.meta.dirty_since
            && t0.elapsed() > Duration::from_secs(2)
        {
            self.store.meta.save();
            self.meta.dirty_since = None;
        } else if self.meta.dirty_since.is_some() {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
    }

    fn meta_worker(&mut self, ctx: &egui::Context) -> &Worker {
        if self.meta.worker.is_none() {
            let ctx = ctx.clone();
            self.meta.worker = Some(Worker::start(move || ctx.request_repaint()));
        }
        self.meta.worker.as_ref().unwrap()
    }

    /// Tell the worker which AI to use (or none) whenever that changes.
    fn meta_sync_ai(&mut self) {
        let p = &self.store.meta_prefs;
        let cli = if p.ai {
            // "Automatic": skip a CLI whose last test failed when the other one is there
            let checks = &self.store.meta.cli_checks;
            let usable: Vec<Cli> = self
                .meta
                .clis
                .iter()
                .filter(|c| checks.get(&c.kind).is_none_or(|(ok, _)| *ok))
                .cloned()
                .collect();
            let pool = if p.cli.is_none() && !usable.is_empty() {
                &usable
            } else {
                &self.meta.clis
            };
            ai::pick(pool, p.cli)
        } else {
            None
        };
        let left = p
            .daily_ai_calls
            .saturating_sub(self.store.meta.ai_calls_today());
        let model = cli
            .as_ref()
            .map(|c| p.model(c.kind).to_string())
            .unwrap_or_default();
        let want = (cli.clone(), model.clone(), left);
        if self.meta.sent_ai.as_ref() == Some(&want) {
            return;
        }
        if let Some(w) = &self.meta.worker {
            w.send(Cmd::Ai(cli.map(|cli| AiConf {
                cli,
                model,
                calls_left: left,
            })));
        }
        self.meta.sent_ai = Some(want);
    }

    fn meta_pump(&mut self) {
        let Some(w) = &self.meta.worker else { return };
        let events: Vec<Event> = w.rx.try_iter().collect();
        if events.is_empty() {
            return;
        }
        let mut changed = false;
        for ev in events {
            match ev {
                Event::Done(group, m) => {
                    self.meta.queued.remove(&group);
                    self.store.meta.searching.remove(&group);
                    self.store.meta.progress.done += 1;
                    changed |= self.meta_apply(&group, m);
                }
                Event::AiCalled => {
                    self.store.meta.note_ai_call();
                    self.meta.dirty_since.get_or_insert_with(Instant::now);
                }
                Event::AiFailed(e) => {
                    self.store.meta.ai_note = Some((false, tf("meta.ai_failed", &[&e])));
                }
                Event::Offline(o) => self.store.meta.progress.offline = o,
                Event::Unreachable(group) => {
                    self.meta.queued.remove(&group);
                    self.store.meta.searching.remove(&group);
                    self.store.meta.search_note =
                        Some((group, t("meta.search_unreachable").to_string()));
                }
            }
        }
        if self.meta.queued.is_empty() {
            self.store.meta.progress = Default::default();
            self.meta.round = 0;
        } else {
            self.store.meta.progress.total = self.meta.round;
        }
        if changed {
            self.store.touch();
        }
    }

    fn meta_apply(&mut self, group: &str, m: SeriesMeta) -> bool {
        // a group that no longer exists (books removed, regrouped) is not kept
        if !self.store.entries.iter().any(|e| e.group == group) {
            return false;
        }
        let mut m = m;
        // keep the candidates around, so a wrong match can still be switched
        if m.candidates.is_empty()
            && let Some(old) = self.store.meta.get(group)
        {
            m.candidates = old.candidates.clone();
        }
        let ok = self.store.meta.put(group, m);
        if ok {
            self.meta.dirty_since.get_or_insert_with(Instant::now);
        }
        ok
    }

    /// The series (stacks and single books) as lookup jobs, by group.
    fn meta_jobs(&self, only: Option<&HashSet<String>>) -> Vec<Job> {
        let mut by: HashMap<&str, (String, usize, usize)> = HashMap::new();
        for e in self.store.entries.iter().filter(|e| !e.hidden) {
            if only.is_some_and(|o| !o.contains(&e.group)) {
                continue;
            }
            let name = if e.series.is_empty() {
                &e.title
            } else {
                &e.series
            };
            let slot = by.entry(e.group.as_str()).or_insert((name.clone(), 0, 0));
            if e.kind == Kind::Novel {
                slot.2 += 1;
            } else {
                slot.1 += 1;
            }
        }
        let mut jobs: Vec<Job> = by
            .into_iter()
            .map(|(g, (name, comics, novels))| Job {
                group: g.to_string(),
                name,
                kind: if novels > comics {
                    Kind::Novel
                } else {
                    Kind::Comic
                },
                query: None,
                pick: None,
                urgent: false,
            })
            .collect();
        jobs.sort_by(|a, b| a.name.cmp(&b.name));
        jobs
    }

    fn meta_send(&mut self, jobs: Vec<Job>) {
        if jobs.is_empty() || !self.store.meta_prefs.online {
            return;
        }
        for j in &jobs {
            if j.urgent {
                self.store
                    .meta
                    .searching
                    .insert(j.group.clone(), Instant::now());
                if self
                    .store
                    .meta
                    .search_note
                    .as_ref()
                    .is_some_and(|n| n.0 == j.group)
                {
                    self.store.meta.search_note = None;
                }
            }
            if self.meta.queued.insert(j.group.clone()) {
                self.meta.round += 1;
            }
        }
        self.store.meta.progress.total = self.meta.round;
        if let Some(w) = &self.meta.worker {
            w.send(Cmd::Jobs(jobs));
        }
    }

    fn meta_enqueue_missing(&mut self) {
        let jobs: Vec<Job> = self
            .meta_jobs(None)
            .into_iter()
            .filter(|j| {
                !self.meta.queued.contains(&j.group) && self.store.meta.get(&j.group).is_none()
            })
            .collect();
        self.meta_send(jobs);
    }

    pub(super) fn meta_action(&mut self, ctx: &egui::Context, a: MetaAct) {
        match a {
            MetaAct::Offer { online, ai } => {
                let p = &mut self.store.meta_prefs;
                p.asked = true;
                p.online = online;
                p.ai = ai && !self.meta.clis.is_empty();
                self.dirty = true;
                if online {
                    self.meta_worker(ctx);
                    self.meta.last_look = None;
                    self.meta.idle_since = Some(Instant::now() - SETTLE);
                }
            }
            MetaAct::Refind(groups) => {
                let set: HashSet<String> = groups.into_iter().collect();
                // asked for explicitly: even the reader's own edits are looked up again
                for g in &set {
                    self.store.meta.series.remove(g);
                }
                self.store.touch();
                self.meta.dirty_since.get_or_insert_with(Instant::now);
                if self.store.meta_prefs.online {
                    self.meta_worker(ctx);
                    let few = set.len() <= 5;
                    let jobs = self
                        .meta_jobs(Some(&set))
                        .into_iter()
                        .map(|mut j| {
                            j.urgent = few;
                            j
                        })
                        .collect();
                    self.meta_send(jobs);
                }
            }
            MetaAct::Search(group, q) => {
                if !self.store.meta_prefs.online {
                    self.store.meta_prefs.online = true;
                    self.dirty = true;
                }
                self.meta_worker(ctx);
                let set = HashSet::from([group]);
                let jobs: Vec<Job> = self
                    .meta_jobs(Some(&set))
                    .into_iter()
                    .map(|mut j| {
                        j.query = Some(q.clone());
                        j.urgent = true;
                        j
                    })
                    .collect();
                if let Some(m) = jobs
                    .first()
                    .and_then(|j| self.store.meta.series.get_mut(&j.group))
                {
                    m.locked = false;
                }
                self.meta_send(jobs);
            }
            MetaAct::Pick(group, k) => {
                let Some(m) = self.store.meta.get(&group).cloned() else {
                    return;
                };
                let Some(c) = m.candidates.get(k).cloned() else {
                    return;
                };
                // the reader's choice shows at once from what the search returned; the
                // other source's entry and the details follow in the background
                let mut n = SeriesMeta::from_match(&m.query, &c, None, Via::Reader);
                n.candidates = m.candidates.clone();
                self.store.meta.put(&group, n);
                self.store.touch();
                self.meta.dirty_since.get_or_insert_with(Instant::now);
                if self.store.meta_prefs.online {
                    self.meta_worker(ctx);
                    let set = HashSet::from([group]);
                    let jobs: Vec<Job> = self
                        .meta_jobs(Some(&set))
                        .into_iter()
                        .map(|mut j| {
                            j.query = Some(m.query.clone());
                            j.pick = Some(c.clone());
                            j.urgent = true;
                            j
                        })
                        .collect();
                    self.meta_send(jobs);
                }
            }
            MetaAct::Skip(group) => {
                let q = self
                    .store
                    .meta
                    .get(&group)
                    .map(|m| m.query.clone())
                    .unwrap_or_default();
                self.store.meta.series.insert(
                    group,
                    SeriesMeta {
                        state: State::Skipped,
                        via: Via::Reader,
                        query: q,
                        locked: true,
                        fetched: manga_readers_room::settings::now_secs(),
                        ..Default::default()
                    },
                );
                self.store.touch();
                self.meta.dirty_since.get_or_insert_with(Instant::now);
            }
            MetaAct::Clear(groups) => {
                for g in groups {
                    self.store.meta.series.remove(&g);
                    // cleared series are not looked up again until asked
                    self.store.meta.series.insert(
                        g,
                        SeriesMeta {
                            state: State::Skipped,
                            locked: true,
                            ..Default::default()
                        },
                    );
                }
                self.store.touch();
                self.meta.dirty_since.get_or_insert_with(Instant::now);
            }
            MetaAct::Edit(group, m) => {
                let mut m = *m;
                m.locked = true;
                if m.state != State::Found {
                    m.state = State::Found;
                    m.via = Via::Reader;
                }
                self.store.meta.series.insert(group, m);
                self.store.touch();
                self.meta.dirty_since.get_or_insert_with(Instant::now);
            }
            MetaAct::Settings => {
                self.settings.open = true;
                self.settings.tab = crate::settings_view::Tab::BookInfo;
                self.settings.highlight_ai = Some(Instant::now());
            }
            MetaAct::Describe(group) => {
                if self.meta.desc_rx.is_some() || !self.store.meta_prefs.online {
                    return;
                }
                let Some(m) = self.store.meta.series.get(&group) else {
                    return;
                };
                let (al, mu) = (m.anilist, m.mangaupdates);
                if al.is_none() && mu.is_none() {
                    if let Some(m) = self.store.meta.series.get_mut(&group) {
                        m.desc_checked = true;
                    }
                    return;
                }
                self.store.meta.describing = Some(group.clone());
                let (tx, rx) = channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let r = manga_readers_room::meta::sources::describe(al, mu).map_err(|_| ());
                    let _ = tx.send((group, r));
                    ctx.request_repaint();
                });
                self.meta.desc_rx = Some(rx);
            }
            MetaAct::Translate(group) => {
                if self.meta.tr_rx.is_some() {
                    return;
                }
                let Some(text) = self
                    .store
                    .meta
                    .series
                    .get(&group)
                    .and_then(|m| m.description.clone())
                else {
                    return;
                };
                let Some((Some(cli), model, left)) = self.meta.sent_ai.clone() else {
                    self.store.meta.translate_note = Some((group, t("meta.translate_off").to_string()));
                    return;
                };
                if left == 0 {
                    self.store.meta.translate_note =
                        Some((group, t("meta.translate_cap").to_string()));
                    return;
                }
                self.store.meta.translating = Some(group.clone());
                self.store.meta.translate_note = None;
                self.store.meta.note_ai_call();
                self.meta.sent_ai = None; // the daily count changed: tell the worker again
                let lang = manga_readers_room::i18n::current().code.to_string();
                let (tx, rx) = channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let r = ai::translate(&cli, &model, &text, ai::language_name(&lang))
                        .map_err(|e| format!("{} ({e})", t(e.hint_key())));
                    let _ = tx.send((group, lang, r));
                    ctx.request_repaint();
                });
                self.meta.tr_rx = Some(rx);
            }
        }
    }

    pub(super) fn meta_request(&mut self, ctx: &egui::Context, r: &crate::settings_view::Request) {
        use crate::settings_view::Request as R;
        match r {
            R::MetaFindNow => {
                self.meta_worker(ctx);
                self.meta.last_look = Some(Instant::now());
                // also retry the ones that found nothing before
                let retry: Vec<String> = self
                    .store
                    .meta
                    .series
                    .iter()
                    .filter(|(_, m)| m.state == State::NotFound && !m.locked)
                    .map(|(g, _)| g.clone())
                    .collect();
                for g in retry {
                    self.store.meta.series.remove(&g);
                }
                self.meta_enqueue_missing();
            }
            R::MetaClearAll => {
                self.store
                    .meta
                    .series
                    .retain(|_, m| m.locked && m.state == State::Found);
                if let Some(w) = &self.meta.worker {
                    w.send(Cmd::Clear);
                }
                self.meta.queued.clear();
                self.meta.round = 0;
                self.store.touch();
                self.store.meta.save();
            }
            R::MetaRedetect => {
                if self.meta.detect_rx.is_none() {
                    self.meta.redetect = true;
                    self.store.meta.detecting = true;
                    self.store.meta.ai_note = None;
                    self.meta_start(ctx);
                }
            }
            R::MetaCheckCli(kind) => {
                if self.store.meta.checking.is_some() {
                    return;
                }
                let kind = *kind;
                self.store.meta.checking = Some(kind);
                self.store.meta.checking_since = Some(std::time::Instant::now());
                self.store.meta.cli_checks.remove(&kind);
                let paths = self.store.meta_prefs.cli_paths();
                let model = self.store.meta_prefs.model(kind).to_string();
                let (tx, rx) = channel();
                let (dtx, drx) = channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    // look again first, so a CLI installed a minute ago is found
                    let found = ai::detect(&paths);
                    let _ = dtx.send(found.clone());
                    let r = match found.iter().find(|c| c.kind == kind) {
                        None => Err(t("meta.diag.missing").to_string()),
                        Some(cli) => ai::check(cli, &model).map_err(|e| {
                            format!("{} ({e})", t(e.hint_key()))
                        }),
                    };
                    let _ = tx.send((kind, r));
                    ctx.request_repaint();
                });
                self.meta.check_rx = Some(rx);
                self.meta.detect_rx = Some(drx);
            }
            R::MetaPrefsChanged => {
                self.dirty = true;
                if self.store.meta_prefs.online {
                    self.meta_worker(ctx);
                    self.meta.last_look = None;
                } else if let Some(w) = &self.meta.worker {
                    w.send(Cmd::Clear);
                    self.meta.queued.clear();
                    self.meta.round = 0;
                }
            }
            _ => {}
        }
    }

    pub(super) fn meta_exit(&mut self) {
        if self.meta.dirty_since.is_some() {
            self.store.meta.save_now();
        }
    }
}
