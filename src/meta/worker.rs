//! The background lookup: one thread that works through series one at a time, at the
//! sources' pace, so the app never waits on the network or on the AI.
//!
//! It pauses while a book is open, waits and retries when the computer is offline, and
//! sends each finished series back over a channel. Anything that fails just ends as
//! "확인 필요" or "정보 없음"; nothing here can stop the app.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use super::ai::{self, Answer, Ask, Cli};
use super::query::{self, Lang};
use super::score;
use super::sources::{self, NetError};
use super::{Candidate, SeriesMeta, State, Via};
use crate::library::Kind;

/// One series to look up.
#[derive(Clone, Debug)]
pub struct Job {
    pub group: String,
    /// The series name as the library shows it.
    pub name: String,
    pub kind: Kind,
    /// The reader typed this query ("정보 다시 찾기" with a query of their own).
    pub query: Option<String>,
    /// The reader chose this candidate: complete it (partner source, details) as is.
    pub pick: Option<Candidate>,
    /// The reader is waiting on this one (a search or "다시 찾기" from the info window):
    /// it runs at once on its own thread instead of behind the whole library.
    pub urgent: bool,
}

#[derive(Clone, Debug)]
pub struct AiConf {
    pub cli: Cli,
    pub model: String,
    /// Calls still allowed today.
    pub calls_left: u32,
}

pub enum Cmd {
    Jobs(Vec<Job>),
    /// These are being looked up elsewhere (urgent): drop them from the queue.
    Forget(Vec<String>),
    Ai(Option<AiConf>),
    /// Drop everything queued.
    Clear,
}

#[derive(Debug)]
pub enum Event {
    Done(String, SeriesMeta),
    /// One AI call was made (for the daily count).
    AiCalled,
    /// The AI call failed; its series went to "확인 필요".
    AiFailed(String),
    /// Offline (true) or back online (false).
    Offline(bool),
    /// An urgent lookup could not reach any source; the series is left as it was.
    Unreachable(String),
}

type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct Worker {
    tx: Sender<Cmd>,
    pub rx: Receiver<Event>,
    paused: Arc<AtomicBool>,
    etx: Sender<Event>,
    wake: Wake,
    ai: std::sync::Mutex<Option<AiConf>>,
}

impl Worker {
    pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, crx) = channel::<Cmd>();
        let (etx, rx) = channel::<Event>();
        let paused = Arc::new(AtomicBool::new(false));
        let p = paused.clone();
        let wake: Wake = Arc::new(wake);
        let (e2, w2) = (etx.clone(), wake.clone());
        std::thread::Builder::new()
            .name("book-info".into())
            .spawn(move || run(crx, e2, p, move || w2()))
            .expect("spawn book-info worker");
        Self {
            tx,
            rx,
            paused,
            etx,
            wake,
            ai: std::sync::Mutex::new(None),
        }
    }

    pub fn send(&self, c: Cmd) {
        let c = match c {
            Cmd::Jobs(jobs) => {
                let (now, later): (Vec<Job>, Vec<Job>) = jobs.into_iter().partition(|j| j.urgent);
                if !now.is_empty() {
                    let _ = self
                        .tx
                        .send(Cmd::Forget(now.iter().map(|j| j.group.clone()).collect()));
                    let ai = self.ai.lock().ok().and_then(|a| a.clone());
                    for job in now {
                        let (tx, wake, ai) = (self.etx.clone(), self.wake.clone(), ai.clone());
                        let _ = std::thread::Builder::new()
                            .name("book-info-now".into())
                            .spawn(move || urgent(job, ai, tx, wake));
                    }
                }
                if later.is_empty() {
                    return;
                }
                Cmd::Jobs(later)
            }
            Cmd::Ai(a) => {
                if let Ok(mut g) = self.ai.lock() {
                    *g = a.clone();
                }
                Cmd::Ai(a)
            }
            c => c,
        };
        let _ = self.tx.send(c);
    }

    pub fn pause(&self, on: bool) {
        self.paused.store(on, Ordering::Relaxed);
    }
}

/// What looking up one series ended with.
enum Outcome {
    Sure(SeriesMeta),
    Unsure(String, Vec<Candidate>),
    Nothing(String),
    Offline,
}

fn run(rx: Receiver<Cmd>, tx: Sender<Event>, paused: Arc<AtomicBool>, wake: impl Fn()) {
    let mut queue: VecDeque<Job> = VecDeque::new();
    let mut ai_conf: Option<AiConf> = None;
    let mut waiting: Vec<(Job, String, Vec<Candidate>)> = Vec::new();
    let mut offline = false;
    let send = |e: Event| {
        let _ = tx.send(e);
        wake();
    };
    loop {
        // take every command; block only when there is nothing to do
        let idle = queue.is_empty() && waiting.is_empty();
        let first = if idle {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            }
        } else {
            None
        };
        for c in first.into_iter().chain(rx.try_iter()) {
            match c {
                Cmd::Jobs(j) => {
                    for job in j {
                        // a re-request moves to the front; duplicates are dropped
                        queue.retain(|q| q.group != job.group);
                        waiting.retain(|w| w.0.group != job.group);
                        if job.query.is_some() || job.pick.is_some() {
                            queue.push_front(job);
                        } else {
                            queue.push_back(job);
                        }
                    }
                }
                Cmd::Ai(a) => ai_conf = a,
                Cmd::Forget(groups) => {
                    queue.retain(|q| !groups.contains(&q.group));
                    waiting.retain(|w| !groups.contains(&w.0.group));
                }
                Cmd::Clear => {
                    queue.clear();
                    waiting.clear();
                }
            }
        }
        if paused.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        let ai_ready = ai_conf.as_ref().is_some_and(|a| a.calls_left > 0);
        // settle the unsure ones in batches (or now, when nothing else is left)
        if !waiting.is_empty() && (waiting.len() >= ai::BATCH || queue.is_empty() || !ai_ready) {
            let batch: Vec<_> = waiting.drain(..waiting.len().min(ai::BATCH)).collect();
            settle_batch(batch, &mut ai_conf, &send);
            continue;
        }
        let Some(job) = queue.pop_front() else {
            continue;
        };
        if let Some(c) = job.pick.clone() {
            let q = job.query.clone().unwrap_or_default();
            match finish(&q, job.kind, c.clone(), &[], Via::Reader) {
                Ok(m) => send(Event::Done(job.group.clone(), m)),
                Err(NetError::Offline) => {
                    // keep the choice as it is; details come on a later "다시 찾기"
                    send(Event::Done(
                        job.group.clone(),
                        SeriesMeta::from_match(&q, &c, None, Via::Reader),
                    ));
                }
                Err(_) => send(Event::Done(
                    job.group.clone(),
                    SeriesMeta::from_match(&q, &c, None, Via::Reader),
                )),
            }
            continue;
        }
        match look_up(&job, job.query.as_deref()) {
            Outcome::Offline => {
                if !offline {
                    offline = true;
                    send(Event::Offline(true));
                }
                queue.push_front(job);
                // wait a minute, still listening for commands
                for _ in 0..60 {
                    std::thread::sleep(Duration::from_secs(1));
                    if paused.load(Ordering::Relaxed) {
                        break;
                    }
                }
                continue;
            }
            o => {
                if offline {
                    offline = false;
                    send(Event::Offline(false));
                }
                match o {
                    Outcome::Sure(m) => send(Event::Done(job.group.clone(), m)),
                    Outcome::Unsure(q, c) if ai_ready && job.query.is_none() => {
                        waiting.push((job, q, c))
                    }
                    Outcome::Unsure(q, c) => send(Event::Done(job.group.clone(), review(&q, c))),
                    Outcome::Nothing(q) => {
                        // a name the APIs do not know may still be known to the AI
                        if ai_ready && job.query.is_none() {
                            waiting.push((job, q, Vec::new()));
                        } else {
                            send(Event::Done(job.group.clone(), not_found(&q)));
                        }
                    }
                    Outcome::Offline => unreachable!(),
                }
            }
        }
    }
}

/// One series the reader is waiting on, on its own thread: the same steps as the queue,
/// with the AI (when on) for an unsure result. Nothing here waits for the queue.
fn urgent(job: Job, mut ai_conf: Option<AiConf>, tx: Sender<Event>, wake: Wake) {
    let send = |e: Event| {
        let _ = tx.send(e);
        wake();
    };
    if let Some(c) = job.pick.clone() {
        let q = job.query.clone().unwrap_or_default();
        let m = finish(&q, job.kind, c.clone(), &[], Via::Reader)
            .unwrap_or_else(|_| SeriesMeta::from_match(&q, &c, None, Via::Reader));
        send(Event::Done(job.group, m));
        return;
    }
    let ai_ready = ai_conf.as_ref().is_some_and(|a| a.calls_left > 0);
    match look_up(&job, job.query.as_deref()) {
        Outcome::Offline => send(Event::Unreachable(job.group)),
        Outcome::Sure(m) => send(Event::Done(job.group, m)),
        Outcome::Unsure(q, c) if ai_ready && job.query.is_none() => {
            settle_batch(vec![(job, q, c)], &mut ai_conf, &send)
        }
        Outcome::Nothing(q) if ai_ready && job.query.is_none() => {
            settle_batch(vec![(job, q, Vec::new())], &mut ai_conf, &send)
        }
        Outcome::Unsure(q, c) => send(Event::Done(job.group, review(&q, c))),
        Outcome::Nothing(q) => send(Event::Done(job.group, not_found(&q))),
    }
}

fn review(q: &str, cands: Vec<Candidate>) -> SeriesMeta {
    if cands.is_empty() {
        return not_found(q);
    }
    SeriesMeta {
        state: State::Review,
        query: q.to_string(),
        fetched: crate::settings::now_secs(),
        candidates: cands,
        ..Default::default()
    }
}

fn not_found(q: &str) -> SeriesMeta {
    SeriesMeta {
        state: State::NotFound,
        query: q.to_string(),
        fetched: crate::settings::now_secs(),
        ..Default::default()
    }
}

fn settle_batch(
    batch: Vec<(Job, String, Vec<Candidate>)>,
    ai_conf: &mut Option<AiConf>,
    send: &impl Fn(Event),
) {
    let Some(conf) = ai_conf.as_mut().filter(|c| c.calls_left > 0) else {
        for (j, q, c) in batch {
            send(Event::Done(j.group, review(&q, c)));
        }
        return;
    };
    let asks: Vec<Ask> = batch
        .iter()
        .map(|(j, q, c)| Ask {
            name: if q.is_empty() {
                j.name.clone()
            } else {
                q.clone()
            },
            novel: j.kind == Kind::Novel,
            candidates: c.clone(),
        })
        .collect();
    conf.calls_left -= 1;
    send(Event::AiCalled);
    let answers = match ai::settle(&conf.cli, &conf.model, &asks) {
        Ok(a) => a,
        Err(e) => {
            log::warn!("AI: {e}");
            send(Event::AiFailed(e.to_string()));
            for (j, q, c) in batch {
                send(Event::Done(j.group, review(&q, c)));
            }
            return;
        }
    };
    for ((job, q, cands), ans) in batch.into_iter().zip(answers) {
        let meta = match ans {
            Answer::Pick(k) => match finish(&q, job.kind, cands[k].clone(), &cands, Via::Ai) {
                Ok(m) => m,
                Err(_) => review(&q, cands),
            },
            Answer::Search(q2) => match look_up(&job, Some(&q2)) {
                Outcome::Sure(mut m) => {
                    m.via = Via::Ai;
                    m.query = q.clone();
                    m
                }
                Outcome::Unsure(_, mut c2) => {
                    // show both searches' candidates
                    for c in cands {
                        if !c2.iter().any(|x| x.source == c.source && x.id == c.id) {
                            c2.push(c);
                        }
                    }
                    review(&q, c2)
                }
                _ => review(&q, cands),
            },
            Answer::Nothing => review(&q, cands),
        };
        send(Event::Done(job.group, meta));
    }
}

/// Rules and APIs only (no AI).
fn look_up(job: &Job, query: Option<&str>) -> Outcome {
    let q = match query {
        Some(q) => q.trim().to_string(),
        None => query::clean(&job.name),
    };
    if q.is_empty() {
        return Outcome::Nothing(q);
    }
    // The sources are different sites, each with its own pace, so they are asked side by
    // side: a series takes as long as its slowest source instead of all of them added up.
    // A novel is always looked for on Wikidata, so that search starts at once too.
    let (a, m, early_wd) = std::thread::scope(|s| {
        let a = s.spawn(|| sources::anilist_search(&q));
        let w = (job.kind == Kind::Novel).then(|| s.spawn(|| sources::wikidata_search(&q)));
        let m = sources::mangaupdates_search(&q);
        let joined = |r: std::thread::Result<Result<Vec<Candidate>, NetError>>| {
            r.unwrap_or(Err(NetError::Parse))
        };
        (joined(a.join()), m, w.map(|w| joined(w.join())))
    });
    let offline = matches!(a, Err(NetError::Offline)) && matches!(m, Err(NetError::Offline));
    let mut all: Vec<Candidate> = a.unwrap_or_default();
    all.extend(m.unwrap_or_default());
    // novels and general books (and comics the comic databases do not know) are looked
    // for on Wikipedia + Wikidata too
    let comics_sure = score::rank(&q, job.kind, all.clone())
        .first()
        .is_some_and(|r| r.0 >= score::SURE);
    let mut wd_offline = true;
    if job.kind == Kind::Novel || !comics_sure {
        match early_wd.unwrap_or_else(|| sources::wikidata_search(&q)) {
            Ok(w) => {
                wd_offline = false;
                all.extend(w);
            }
            Err(NetError::Offline) => {}
            Err(_) => wd_offline = false,
        }
    }
    if offline && wd_offline {
        return Outcome::Offline;
    }
    let ranked = score::rank(&q, job.kind, all);
    let pool: Vec<Candidate> = ranked.iter().map(|r| r.1.clone()).collect();
    if let Some(c) = score::sure(&ranked).cloned() {
        // the same work from the other source is not a rival
        return match finish(&q, job.kind, c, &pool, Via::Rules) {
            Ok(m) => Outcome::Sure(m),
            Err(NetError::Offline) => Outcome::Offline,
            Err(_) => Outcome::Unsure(q, top(&ranked)),
        };
    }
    // the best two may be one work seen by both sources: then it is sure after all
    if ranked.len() >= 2 && ranked[0].0 >= score::SURE {
        let (x, y) = (&ranked[0].1, &ranked[1].1);
        let third = ranked.get(2).map(|r| r.0).unwrap_or(0.0);
        if x.source != y.source && score::same_work(x, y) && ranked[0].0 - third >= score::MARGIN {
            if let Ok(m) = finish(&q, job.kind, x.clone(), &pool, Via::Rules) {
                return Outcome::Sure(m);
            }
        }
    }
    let t = top(&ranked);
    if t.is_empty() {
        Outcome::Nothing(q)
    } else {
        Outcome::Unsure(q, t)
    }
}

fn top(ranked: &[(f32, Candidate)]) -> Vec<Candidate> {
    ranked
        .iter()
        .filter(|r| r.0 >= score::SHOW)
        .take(5)
        .map(|r| r.1.clone())
        .collect()
}

/// A chosen candidate, completed with its partner from the other source (and an English
/// edition from Open Library for Latin-script names).
fn finish(
    q: &str,
    kind: Kind,
    mut chosen: Candidate,
    pool: &[Candidate],
    via: Via,
) -> Result<SeriesMeta, NetError> {
    if chosen.source == "mangaupdates" && !chosen.detailed {
        sources::mangaupdates_detail(&mut chosen)?;
    }
    let partner = partner(&chosen, kind, pool);
    let (primary, second) = if chosen.source == "anilist" {
        (chosen, partner)
    } else {
        match partner {
            Some(p) => (p, Some(chosen)),
            None => (chosen, None),
        }
    };
    let mut m = SeriesMeta::from_match(q, &primary, second.as_ref(), via);
    // a Wikidata match: the lead of its Wikipedia article is the synopsis
    if m.description.is_none()
        && let Some(w) = std::iter::once(&primary)
            .chain(second.as_ref())
            .find(|c| c.source == "wikidata")
        && let Some((text, url)) = sources::wiki_synopsis(w)
    {
        m.description = Some(text);
        m.description_source = Some("Wikipedia".into());
        m.links.push(("Wikipedia".into(), url));
    }
    if Lang::of(q) == Lang::Latin
        && let Ok(ol) = sources::openlibrary_search(q)
        && let Some(e) = ol
            .iter()
            .find(|e| score::similarity(q, e.title()) >= score::SURE)
    {
        if m.publishers.is_empty() {
            m.publishers = e.publishers.clone();
        }
        m.links.push(("Open Library".into(), e.url.clone()));
    }
    Ok(m)
}

/// The same work in the other source: among the candidates already found, else by
/// searching the other source for the chosen one's main titles.
fn partner(c: &Candidate, kind: Kind, pool: &[Candidate]) -> Option<Candidate> {
    if c.source == "wikidata" {
        // the comic databases' entry for the same work, when the search already found it
        return pool
            .iter()
            .find(|x| x.source != "wikidata" && score::same_work(c, x))
            .cloned();
    }
    let other = if c.source == "anilist" {
        "mangaupdates"
    } else {
        "anilist"
    };
    let fits = |x: &Candidate| {
        let novel = x.format.to_lowercase().contains("novel");
        novel == (kind == Kind::Novel) || x.format.is_empty()
    };
    let mut tried: Vec<u64> = Vec::new();
    let mut check = |mut x: Candidate| -> Option<Candidate> {
        if tried.contains(&x.id) || !fits(&x) {
            return None;
        }
        tried.push(x.id);
        if x.source == "mangaupdates"
            && !x.detailed
            && sources::mangaupdates_detail(&mut x).is_err()
        {
            return None;
        }
        score::same_work(c, &x).then_some(x)
    };
    for x in pool.iter().filter(|x| x.source == other).take(2) {
        if let Some(p) = check(x.clone()) {
            return Some(p);
        }
    }
    for t in c.titles.iter().take(2) {
        let found = if other == "anilist" {
            sources::anilist_search(t)
        } else {
            sources::mangaupdates_search(t)
        };
        let Ok(found) = found else { continue };
        let ranked = score::rank(t, kind, found);
        for (s, x) in ranked.into_iter().take(2) {
            if s < score::SURE {
                break;
            }
            if let Some(p) = check(x) {
                return Some(p);
            }
        }
    }
    None
}
