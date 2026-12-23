//! "AI Smart 도서 정보": genres, tags, authors and publication status for each series,
//! looked up from free, keyless sources (AniList, MangaUpdates, Open Library).
//!
//! The order is always: naming rules → free APIs → (only if still unsure, and only when
//! the reader turned it on) a locally installed Claude or Codex CLI that picks among the
//! API's candidates. Facts only ever come from the APIs; the AI chooses, it never writes
//! a genre or an author. Nothing about the books themselves (paths, pages, text) leaves
//! the computer: only cleaned-up series names are searched for.
//!
//! What was found is kept in `metadata.json` next to `library.json`, so the library works
//! the same offline and the app never asks twice for the same series.

pub mod ai;
pub mod query;
pub mod score;
pub mod sources;
pub mod tags;
pub mod worker;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How a series' lookup ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum State {
    /// Matched (automatically, by the AI, or by the reader).
    #[default]
    Found,
    /// Unsure: the reader picks among `candidates` ("확인 필요").
    Review,
    /// Nothing found anywhere.
    NotFound,
    /// The reader said this series has no information to find.
    Skipped,
}

/// Where a series' information came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Via {
    #[default]
    Rules,
    Ai,
    Reader,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PubStatus {
    Finished,
    Releasing,
    Hiatus,
    Cancelled,
}

impl PubStatus {
    pub fn key(self) -> &'static str {
        match self {
            PubStatus::Finished => "meta.status.finished",
            PubStatus::Releasing => "meta.status.releasing",
            PubStatus::Hiatus => "meta.status.hiatus",
            PubStatus::Cancelled => "meta.status.cancelled",
        }
    }
}

/// One search result, kept for "확인 필요" and for applying a pick without asking again.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Candidate {
    /// "anilist" or "mangaupdates".
    pub source: String,
    pub id: u64,
    /// Main title first, then every other name the source knows.
    pub titles: Vec<String>,
    #[serde(default)]
    pub year: Option<u32>,
    #[serde(default)]
    pub authors: Vec<String>,
    /// The source's own word: MANGA, NOVEL, ONE_SHOT, Manhwa, Novel...
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub genres: Vec<String>,
    /// AniList tags with their relevance (0-100); spoilers are left out.
    #[serde(default)]
    pub tags: Vec<(String, u8)>,
    #[serde(default)]
    pub status: Option<PubStatus>,
    #[serde(default)]
    pub score: Option<u8>,
    #[serde(default)]
    pub publishers: Vec<String>,
    /// The source's short synopsis, as plain text (usually English).
    #[serde(default)]
    pub description: Option<String>,
    /// Filled once the source's detail page was read (MangaUpdates search results are
    /// thin; the series page has every associated name, the authors and publishers).
    #[serde(default)]
    pub detailed: bool,
    /// Wikidata: its Wikipedia articles as (language, title), for the synopsis.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wiki: Vec<(String, String)>,
    /// Wikidata ids still to be named while a search runs (never saved).
    #[serde(skip)]
    pub wd_refs: Vec<u64>,
}

impl Candidate {
    pub fn title(&self) -> &str {
        self.titles.first().map(String::as_str).unwrap_or("")
    }
}

/// Everything known about one series (one stack), by its group.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SeriesMeta {
    pub state: State,
    #[serde(default)]
    pub via: Via,
    /// What was searched for.
    #[serde(default)]
    pub query: String,
    /// Unix seconds of the lookup.
    #[serde(default)]
    pub fetched: u64,
    #[serde(default)]
    pub anilist: Option<u64>,
    #[serde(default)]
    pub mangaupdates: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wikidata: Option<u64>,
    /// Original-language title (e.g. 進撃の巨人), then romaji, then English.
    #[serde(default)]
    pub titles: Vec<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub status: Option<PubStatus>,
    /// ISO country of origin: JP, KR, CN, TW, US...
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub year: Option<u32>,
    /// AniList average score, 0-100.
    #[serde(default)]
    pub score: Option<u8>,
    /// Canonical tag ids (see [`tags`]).
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub publishers: Vec<String>,
    /// (source name, url) to open the source page.
    #[serde(default)]
    pub links: Vec<(String, String)>,
    /// For "확인 필요": the best few candidates.
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    /// The reader edited this; lookups never overwrite it.
    #[serde(default)]
    pub locked: bool,
    /// Short synopsis from the source, as plain text (usually English).
    #[serde(default)]
    pub description: Option<String>,
    /// Where the synopsis came from ("AniList", "MangaUpdates").
    #[serde(default)]
    pub description_source: Option<String>,
    /// The synopsis translated by the reader's AI: (language code, text).
    #[serde(default)]
    pub translation: Option<(String, String)>,
    /// The synopsis was asked for (so an older entry is filled in only once).
    #[serde(default)]
    pub desc_checked: bool,
}

impl SeriesMeta {
    pub fn has_info(&self) -> bool {
        self.state == State::Found
    }

    /// Fill from one or two matched candidates (AniList first, then MangaUpdates).
    pub fn from_match(
        query: &str,
        primary: &Candidate,
        second: Option<&Candidate>,
        via: Via,
    ) -> Self {
        let mut m = SeriesMeta {
            state: State::Found,
            via,
            query: query.to_string(),
            fetched: crate::settings::now_secs(),
            ..Default::default()
        };
        let mut genres: Vec<String> = Vec::new();
        let mut tag_list: Vec<(String, u8)> = Vec::new();
        for c in std::iter::once(primary).chain(second) {
            match c.source.as_str() {
                "anilist" => m.anilist = Some(c.id),
                "mangaupdates" => m.mangaupdates = Some(c.id),
                "wikidata" => m.wikidata = Some(c.id),
                _ => {}
            }
            if !c.url.is_empty() {
                m.links
                    .push((source_name(&c.source).to_string(), c.url.clone()));
            }
            push_unique(&mut m.authors, &c.authors);
            push_unique(&mut m.publishers, &c.publishers);
            genres.extend(c.genres.iter().cloned());
            tag_list.extend(c.tags.iter().cloned());
            m.status = m.status.or(c.status);
            m.country = m.country.clone().or_else(|| c.country.clone());
            m.year = m.year.or(c.year);
            m.score = m.score.or(c.score);
        }
        m.titles = primary.titles.iter().take(3).cloned().collect();
        m.tags = tags::canonical(&genres, &tag_list);
        // AniList's synopsis reads best; MangaUpdates' when AniList has none
        let mut with_desc: Vec<&Candidate> = std::iter::once(primary)
            .chain(second)
            .filter(|c| c.description.is_some())
            .collect();
        with_desc.sort_by_key(|c| c.source != "anilist");
        if let Some(c) = with_desc.first() {
            m.description = c.description.clone();
            m.description_source = Some(source_name(&c.source).to_string());
        }
        m.desc_checked = true;
        m
    }
}

fn push_unique(into: &mut Vec<String>, from: &[String]) {
    for s in from {
        let k = crate::naming::compact(s);
        if !k.is_empty() && !into.iter().any(|x| crate::naming::compact(x) == k) {
            into.push(s.clone());
        }
    }
}

pub fn source_name(source: &str) -> &'static str {
    match source {
        "anilist" => "AniList",
        "mangaupdates" => "MangaUpdates",
        "openlibrary" => "Open Library",
        "wikidata" => "Wikidata",
        "wikipedia" => "Wikipedia",
        _ => "",
    }
}

/// Which CLI asks the AI.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum CliKind {
    #[default]
    Claude,
    Codex,
}

impl CliKind {
    pub fn name(self) -> &'static str {
        match self {
            CliKind::Claude => "Claude",
            CliKind::Codex => "Codex",
        }
    }
    /// The cheapest model, by the name the CLI understands.
    pub fn default_model(self) -> &'static str {
        match self {
            CliKind::Claude => "haiku",
            CliKind::Codex => "gpt-6-luna",
        }
    }
}

/// The reader's choices (kept in `library.json` with the other settings).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MetaPrefs {
    /// Look series up online (AniList, MangaUpdates, Open Library). Off until the reader
    /// turns it on.
    pub online: bool,
    /// Let a local AI CLI settle unsure matches.
    pub ai: bool,
    /// The one-time offer on the library home was answered.
    pub asked: bool,
    /// `None` picks whichever CLI is installed (Claude first).
    pub cli: Option<CliKind>,
    pub claude_model: String,
    pub codex_model: String,
    /// AI calls per day (each settles up to [`ai::BATCH`] series).
    pub daily_ai_calls: u32,
    /// Set a series' reading direction from its country of origin.
    pub auto_direction: bool,
    /// Where the reader pointed us to the CLI by hand; empty = look for it.
    pub claude_path: String,
    pub codex_path: String,
}

impl Default for MetaPrefs {
    fn default() -> Self {
        Self {
            online: false,
            ai: false,
            asked: false,
            cli: None,
            claude_model: CliKind::Claude.default_model().to_string(),
            codex_model: CliKind::Codex.default_model().to_string(),
            daily_ai_calls: 10,
            auto_direction: true,
            claude_path: String::new(),
            codex_path: String::new(),
        }
    }
}

impl MetaPrefs {
    /// Paths chosen by hand, for [`ai::detect`].
    pub fn cli_paths(&self) -> Vec<(CliKind, std::path::PathBuf)> {
        [
            (CliKind::Claude, &self.claude_path),
            (CliKind::Codex, &self.codex_path),
        ]
        .into_iter()
        .filter(|(_, p)| !p.trim().is_empty())
        .map(|(k, p)| (k, std::path::PathBuf::from(p.trim())))
        .collect()
    }

    pub fn path_mut(&mut self, cli: CliKind) -> &mut String {
        match cli {
            CliKind::Claude => &mut self.claude_path,
            CliKind::Codex => &mut self.codex_path,
        }
    }

    pub fn model(&self, cli: CliKind) -> &str {
        let m = match cli {
            CliKind::Claude => &self.claude_model,
            CliKind::Codex => &self.codex_model,
        };
        if m.trim().is_empty() {
            cli.default_model()
        } else {
            m.trim()
        }
    }
}

/// Progress of the background lookup, for the sidebar line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub paused: bool,
    pub offline: bool,
}

/// `metadata.json`.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct MetaStore {
    #[serde(default)]
    pub series: HashMap<String, SeriesMeta>,
    /// (day number, AI calls made that day), for the daily cap.
    #[serde(default)]
    pub ai_day: (u64, u32),
    #[serde(skip)]
    pub progress: Progress,
    /// The AI CLIs found on this computer (checked in the background at start).
    #[serde(skip)]
    pub clis: Vec<CliKind>,
    /// The last AI check or failure, shown quietly in Options and the info panel:
    /// (worked, message).
    #[serde(skip)]
    pub ai_note: Option<(bool, String)>,
    /// Path and version of each CLI found, for Settings.
    #[serde(skip)]
    pub cli_found: Vec<(CliKind, String, Option<String>)>,
    /// What the last search ran into (paths there but unusable), for Settings.
    #[serde(skip)]
    pub cli_notes: Vec<String>,
    /// The last connection test of each CLI: (worked, message).
    #[serde(skip)]
    pub cli_checks: HashMap<CliKind, (bool, String)>,
    /// The CLI whose connection test is running.
    #[serde(skip)]
    pub checking: Option<CliKind>,
    /// Series the reader is waiting on (searched from the info window), since when.
    #[serde(skip)]
    pub searching: HashMap<String, std::time::Instant>,
    /// (group, message) after a search could not reach any source.
    #[serde(skip)]
    pub search_note: Option<(String, String)>,
    /// When the running connection test started (for the seconds counter).
    #[serde(skip)]
    pub checking_since: Option<std::time::Instant>,
    /// The series whose synopsis is being fetched, and being translated.
    #[serde(skip)]
    pub describing: Option<String>,
    #[serde(skip)]
    pub translating: Option<String>,
    /// A translation that failed: (group, message), shown quietly in its window.
    #[serde(skip)]
    pub translate_note: Option<(String, String)>,
    /// Looking for the CLIs again after "check again".
    #[serde(skip)]
    pub detecting: bool,
    #[serde(skip)]
    path: PathBuf,
}

impl MetaStore {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("metadata.json");
        let mut s: MetaStore = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.path = path;
        s
    }

    pub fn get(&self, group: &str) -> Option<&SeriesMeta> {
        self.series.get(group)
    }

    /// Store a lookup result, unless the reader's own edit is there.
    pub fn put(&mut self, group: &str, m: SeriesMeta) -> bool {
        if self.series.get(group).is_some_and(|o| o.locked) && !m.locked {
            return false;
        }
        self.series.insert(group.to_string(), m);
        true
    }

    /// Reading direction from the country of origin: Japanese works right to left,
    /// Korean, Chinese and Western works left to right.
    pub fn rtl_for(&self, group: &str) -> Option<bool> {
        let c = self.series.get(group)?.country.as_deref()?;
        match c {
            "JP" => Some(true),
            "KR" | "CN" | "TW" | "HK" | "US" | "GB" | "FR" => Some(false),
            _ => None,
        }
    }

    pub fn ai_calls_today(&self) -> u32 {
        if self.ai_day.0 == today() {
            self.ai_day.1
        } else {
            0
        }
    }

    pub fn note_ai_call(&mut self) {
        let d = today();
        if self.ai_day.0 != d {
            self.ai_day = (d, 0);
        }
        self.ai_day.1 += 1;
    }

    /// Write on a background thread (write-then-rename, like `library.json`).
    pub fn save(&self) {
        static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let Ok(bytes) = serde_json::to_vec(self) else {
            return;
        };
        let path = self.path.clone();
        if path.as_os_str().is_empty() {
            return;
        }
        std::thread::spawn(move || {
            let _g = WRITE.lock();
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        });
    }

    pub fn save_now(&self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(bytes) = serde_json::to_vec(self)
            && std::fs::write(&tmp, bytes).is_ok()
        {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}

fn today() -> u64 {
    crate::settings::now_secs() / 86_400
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(source: &str, country: &str) -> Candidate {
        Candidate {
            source: source.into(),
            id: 7,
            titles: vec!["進撃の巨人".into(), "Shingeki no Kyojin".into()],
            country: Some(country.into()),
            genres: vec!["Action".into(), "Drama".into()],
            tags: vec![("Military".into(), 90), ("Gore".into(), 40)],
            authors: vec!["Isayama Hajime".into()],
            url: "https://anilist.co/manga/7".into(),
            status: Some(PubStatus::Finished),
            ..Default::default()
        }
    }

    #[test]
    fn match_fills_and_direction_follows_country() {
        let a = cand("anilist", "JP");
        let mut m = cand("mangaupdates", "JP");
        m.authors = vec!["ISAYAMA Hajime".into(), "Isayama Hajime".into()];
        m.publishers = vec!["Kodansha".into()];
        let s = SeriesMeta::from_match("진격의 거인", &a, Some(&m), Via::Rules);
        assert_eq!(s.anilist, Some(7));
        assert_eq!(s.mangaupdates, Some(7));
        assert_eq!(s.authors, vec!["Isayama Hajime".to_string()]);
        assert_eq!(s.publishers, vec!["Kodansha".to_string()]);
        assert!(s.tags.contains(&"action".to_string()));
        assert!(s.tags.contains(&"military".to_string()));
        assert_eq!(s.links.len(), 2);
        let mut st = MetaStore::default();
        st.put("g", s.clone());
        assert_eq!(st.rtl_for("g"), Some(true));
        let mut k = s;
        k.country = Some("KR".into());
        st.put("g", k);
        assert_eq!(st.rtl_for("g"), Some(false));
    }

    #[test]
    fn reader_edits_are_never_overwritten() {
        let mut st = MetaStore::default();
        st.put(
            "g",
            SeriesMeta {
                locked: true,
                tags: vec!["romance".into()],
                ..Default::default()
            },
        );
        assert!(!st.put("g", SeriesMeta::default()));
        assert_eq!(st.get("g").unwrap().tags, vec!["romance".to_string()]);
    }
}
