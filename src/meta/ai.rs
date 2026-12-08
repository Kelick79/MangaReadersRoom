//! The AI step: a Claude or Codex CLI already installed on this computer settles the
//! matches the rules could not. It is asked only to choose among the APIs' candidates
//! (or suggest a better search query); every fact still comes from the APIs.
//!
//! Only series names and the candidates' titles, years and authors are sent. The CLI runs
//! in an empty temporary folder with its tools turned off, so it cannot see any files.
//! A call that fails or takes too long is simply given up on: those series go to
//! "확인 필요" and the app carries on.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{Candidate, CliKind};

/// Series settled per CLI call.
pub const BATCH: usize = 25;
const TIMEOUT: Duration = Duration::from_secs(120);

/// An installed CLI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cli {
    pub kind: CliKind,
    pub path: PathBuf,
    /// What `--version` printed (first line), when it answered quickly.
    pub version: Option<String>,
}

/// Official install pages (checked 2026-12-07).
pub const CLAUDE_INSTALL: &str = "https://code.claude.com/docs/en/setup";
pub const CODEX_INSTALL: &str = "https://developers.openai.com/codex/cli/";

/// Claude Code's setup page in the UI language when it has one.
pub fn claude_install_url() -> String {
    match crate::i18n::current().code {
        c @ ("ko" | "ja") => CLAUDE_INSTALL.replace("/en/", &format!("/{c}/")),
        _ => CLAUDE_INSTALL.to_string(),
    }
}

/// Open a web page in the default browser, without a console window.
pub fn open_link(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

/// Look for the CLIs on PATH (and where their installers usually put them).
pub fn detect() -> Vec<Cli> {
    let mut out = Vec::new();
    for kind in [CliKind::Claude, CliKind::Codex] {
        if let Some(path) = find(kind) {
            let version = version_of(&path);
            out.push(Cli {
                kind,
                path,
                version,
            });
        }
    }
    out
}

/// `<cli> --version`, first non-empty line, or None after a few seconds.
fn version_of(path: &Path) -> Option<String> {
    let mut c = Command::new(path);
    c.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir(scratch_dir());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let mut child = c.spawn().ok()?;
    let mut so = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = so.read_to_string(&mut s);
        s
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > Duration::from_secs(8) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return None,
        }
    }
    let out = reader.join().ok()?;
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(48).collect())
}

fn find(kind: CliKind) -> Option<PathBuf> {
    let base = match kind {
        CliKind::Claude => "claude",
        CliKind::Codex => "codex",
    };
    let names: &[&str] = if cfg!(windows) {
        &["exe", "cmd", "bat"]
    } else {
        &[""]
    };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".claude").join("local"));
        if cfg!(windows) {
            if let Some(appdata) = std::env::var_os("APPDATA") {
                dirs.push(PathBuf::from(appdata).join("npm"));
            }
        } else {
            dirs.push(home.join(".npm-global").join("bin"));
        }
    }
    for d in dirs {
        for ext in names {
            let p = if ext.is_empty() {
                d.join(base)
            } else {
                d.join(format!("{base}.{ext}"))
            };
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// The CLI to use: the reader's choice if installed, else Claude, else Codex.
pub fn pick(found: &[Cli], want: Option<CliKind>) -> Option<Cli> {
    if let Some(w) = want {
        return found.iter().find(|c| c.kind == w).cloned();
    }
    found.first().cloned()
}

/// One series to settle.
#[derive(Clone, Debug)]
pub struct Ask {
    pub name: String,
    pub novel: bool,
    pub candidates: Vec<Candidate>,
}

/// The AI's answer for one series.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Index into the series' candidates.
    Pick(usize),
    /// None fits; search again with this.
    Search(String),
    /// None fits and there is no better query.
    Nothing,
}

#[derive(Debug)]
pub enum AiError {
    Start(String),
    Timeout,
    Failed(String),
    BadAnswer,
}

impl AiError {
    /// Locale key of a plain-language hint about what to do.
    pub fn hint_key(&self) -> &'static str {
        match self {
            AiError::Start(_) => "meta.diag.start",
            AiError::Timeout => "meta.diag.timeout",
            AiError::BadAnswer => "meta.diag.answer",
            AiError::Failed(m) => {
                let m = m.to_lowercase();
                if ["login", "log in", "auth", "api key", "api_key", "unauthorized", "401", "403", "credential", "sign in"]
                    .iter()
                    .any(|k| m.contains(k))
                {
                    "meta.diag.login"
                } else if m.contains("model") {
                    "meta.diag.model"
                } else if ["rate", "quota", "429", "usage limit", "limit reached"]
                    .iter()
                    .any(|k| m.contains(k))
                {
                    "meta.diag.limit"
                } else {
                    "meta.diag.failed"
                }
            }
        }
    }
}

impl std::fmt::Display for AiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AiError::Start(e) => write!(f, "could not start: {e}"),
            AiError::Timeout => write!(f, "no answer in {} s", TIMEOUT.as_secs()),
            AiError::Failed(e) => write!(f, "{e}"),
            AiError::BadAnswer => write!(f, "answer was not in the expected form"),
        }
    }
}

pub fn prompt(asks: &[Ask]) -> String {
    let items: Vec<serde_json::Value> = asks
        .iter()
        .enumerate()
        .map(|(i, a)| {
            serde_json::json!({
                "i": i,
                "name": a.name,
                "kind": if a.novel { "novel" } else { "comic" },
                "candidates": a.candidates.iter().enumerate().map(|(k, c)| serde_json::json!({
                    "k": k,
                    "titles": c.titles.iter().take(8).collect::<Vec<_>>(),
                    "year": c.year,
                    "format": c.format,
                    "authors": c.authors.iter().take(3).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    format!(
        "You match comic and novel series names from a personal e-book library to database \
entries. The names come from file and folder names and may be in Korean, Japanese or English, \
abbreviated, or carry noise words.\n\
For each item choose the candidate (by k) that is the same work and the same kind (a novel \
is not its manga adaptation). If no candidate is clearly the same work, give a better search \
query instead (the official title in Japanese, romaji or English, as you know it), or null if \
you do not know one. Never guess a candidate you are unsure of.\n\
Reply with JSON only, no prose: an array of objects \
{{\"i\": <item>, \"pick\": <k or null>, \"query\": <string or null>}}.\n\nItems:\n{}",
        serde_json::to_string(&items).unwrap_or_default()
    )
}

/// Read the answers out of the CLI's text: the last JSON array in it.
pub fn parse_answers(text: &str, asks: &[Ask]) -> Option<Vec<Answer>> {
    let end = text.rfind(']')?;
    let mut start = None;
    // the array that ends at `end`: scan back for its matching '['
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for i in (0..=end).rev() {
        match bytes[i] {
            b']' => depth += 1,
            b'[' => {
                depth -= 1;
                if depth == 0 {
                    start = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let arr: Vec<serde_json::Value> = serde_json::from_str(&text[start?..=end]).ok()?;
    let mut out = vec![Answer::Nothing; asks.len()];
    for v in arr {
        let Some(i) = v.get("i").and_then(|x| x.as_u64()).map(|x| x as usize) else {
            continue;
        };
        if i >= asks.len() {
            continue;
        }
        if let Some(k) = v.get("pick").and_then(|x| x.as_u64()).map(|x| x as usize)
            && k < asks[i].candidates.len()
        {
            out[i] = Answer::Pick(k);
        } else if let Some(q) = v
            .get("query")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|q| !q.is_empty() && q.chars().count() <= 120)
        {
            out[i] = Answer::Search(q.to_string());
        }
    }
    Some(out)
}

fn command(cli: &Cli, model: &str) -> Command {
    let mut c = Command::new(&cli.path);
    match cli.kind {
        CliKind::Claude => {
            c.args([
                "-p",
                "--model",
                model,
                "--output-format",
                "json",
                "--disallowedTools",
                "*",
                "--strict-mcp-config",
                "--no-session-persistence",
                "--max-turns",
                "1",
            ]);
        }
        CliKind::Codex => {
            c.args([
                "exec",
                "-m",
                model,
                "--sandbox",
                "read-only",
                "--skip-git-repo-check",
                "--color",
                "never",
                "-",
            ]);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Run the CLI with `input` on stdin; returns its stdout. Gives up after the timeout.
fn run(cli: &Cli, model: &str, input: &str, timeout: Duration) -> Result<String, AiError> {
    let dir = scratch_dir();
    let mut child = command(cli, model)
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AiError::Start(e.to_string()))?;
    if let Some(mut si) = child.stdin.take() {
        let input = input.to_string();
        std::thread::spawn(move || {
            let _ = si.write_all(input.as_bytes());
        });
    }
    let mut so = child.stdout.take();
    let mut se = child.stderr.take();
    let out_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(o) = so.as_mut() {
            let _ = o.read_to_string(&mut s);
        }
        s
    });
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(o) = se.as_mut() {
            let _ = o.read_to_string(&mut s);
        }
        s
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AiError::Timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(AiError::Failed(e.to_string())),
        }
    };
    let out = out_t.join().unwrap_or_default();
    let err = err_t.join().unwrap_or_default();
    if !status.success() {
        let msg = err
            .lines()
            .chain(out.lines())
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .chars()
            .take(200)
            .collect::<String>();
        return Err(AiError::Failed(if msg.is_empty() {
            format!("exit {status}")
        } else {
            msg
        }));
    }
    Ok(out)
}

/// The model's text: Claude's JSON envelope holds it in "result"; Codex prints it plainly.
fn text_of(kind: CliKind, out: &str) -> String {
    if kind == CliKind::Claude
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(out.trim())
        && let Some(r) = v.get("result").and_then(|r| r.as_str())
    {
        return r.to_string();
    }
    out.to_string()
}

fn scratch_dir() -> PathBuf {
    let d = std::env::temp_dir().join("MangaReadersRoom-ai");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Translate a synopsis into `language` (an English language name).
/// Only the synopsis text is sent.
pub fn translate(cli: &Cli, model: &str, text: &str, language: &str) -> Result<String, AiError> {
    let input = format!(
        "Translate this synopsis of a comic or novel into {language}. Write names the way \
{language} readers usually see them; when unsure, keep them as in the original. Keep the \
paragraph breaks. Output only the translation, with no notes or quotes.\n\n{text}"
    );
    let out = run(cli, model, &input, TIMEOUT)?;
    let mut t = text_of(cli.kind, &out).trim().to_string();
    if t.starts_with("```") {
        t = t.trim_matches('`').trim().to_string();
    }
    if t.is_empty() {
        return Err(AiError::BadAnswer);
    }
    Ok(t)
}

/// English name of a UI language, for the translation prompt.
pub fn language_name(code: &str) -> &'static str {
    match code {
        "ko" => "Korean",
        "ja" => "Japanese",
        "zh-Hans" => "Simplified Chinese",
        "zh-Hant" => "Traditional Chinese",
        "es" => "Spanish",
        "pt-BR" => "Brazilian Portuguese",
        "fr" => "French",
        "de" => "German",
        "ru" => "Russian",
        _ => "English",
    }
}

/// Settle up to [`BATCH`] series in one call.
pub fn settle(cli: &Cli, model: &str, asks: &[Ask]) -> Result<Vec<Answer>, AiError> {
    let out = run(cli, model, &prompt(asks), TIMEOUT)?;
    let text = text_of(cli.kind, &out);
    parse_answers(&text, asks).ok_or(AiError::BadAnswer)
}

/// A tiny call to check that the CLI answers (Options → "AI 연결 시험").
pub fn check(cli: &Cli, model: &str) -> Result<Duration, AiError> {
    let t = Instant::now();
    let out = run(
        cli,
        model,
        "Reply with exactly this JSON and nothing else: [{\"i\":0,\"pick\":0,\"query\":null}]",
        Duration::from_secs(60),
    )?;
    let asks = [Ask {
        name: String::new(),
        novel: false,
        candidates: vec![Candidate::default()],
    }];
    match parse_answers(&text_of(cli.kind, &out), &asks) {
        Some(a) if a == vec![Answer::Pick(0)] => Ok(t.elapsed()),
        _ => Err(AiError::BadAnswer),
    }
}

#[allow(dead_code)]
fn _assert_path(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(n: usize) -> Ask {
        Ask {
            name: "x".into(),
            novel: false,
            candidates: vec![Candidate::default(); n],
        }
    }

    #[test]
    fn answers_from_noisy_text() {
        let asks = vec![ask(2), ask(1), ask(0)];
        let text = "Sure! [ignored]\n```json\n[{\"i\":0,\"pick\":1,\"query\":null},\
                    {\"i\":1,\"pick\":5,\"query\":\"Shingeki no Kyojin\"},{\"i\":2,\"pick\":null,\"query\":null}]\n```";
        assert_eq!(
            parse_answers(text, &asks).unwrap(),
            vec![
                Answer::Pick(1),
                Answer::Search("Shingeki no Kyojin".into()), // pick out of range
                Answer::Nothing
            ]
        );
        assert!(parse_answers("no json here", &asks).is_none());
    }

    #[test]
    fn claude_envelope() {
        let out = r#"{"type":"result","result":"[{\"i\":0,\"pick\":0}]"}"#;
        assert_eq!(text_of(CliKind::Claude, out), "[{\"i\":0,\"pick\":0}]");
    }

    #[test]
    fn prompt_holds_names_only() {
        let mut a = ask(1);
        a.name = "진격의 거인".into();
        a.candidates[0].titles = vec!["進撃の巨人".into()];
        let p = prompt(&[a]);
        assert!(p.contains("진격의 거인") && p.contains("進撃の巨人"));
        assert!(!p.contains(":\\") && !p.contains("H:/"));
    }

    #[test]
    fn errors_get_a_plain_hint() {
        let f = |m: &str| AiError::Failed(m.into()).hint_key();
        assert_eq!(f("Invalid API key · Please run /login"), "meta.diag.login");
        assert_eq!(f("model 'gpt-x' not found"), "meta.diag.model");
        assert_eq!(f("429 Too Many Requests"), "meta.diag.limit");
        assert_eq!(f("boom"), "meta.diag.failed");
        assert_eq!(AiError::Timeout.hint_key(), "meta.diag.timeout");
        assert_eq!(version_of(Path::new("/nonexistent/codex")), None);
    }

    #[test]
    fn missing_cli_fails_quietly() {
        let cli = Cli {
            kind: CliKind::Claude,
            path: PathBuf::from("/nonexistent/claude"),
            version: None,
        };
        assert!(matches!(
            settle(&cli, "haiku", &[ask(1)]),
            Err(AiError::Start(_))
        ));
    }
}
