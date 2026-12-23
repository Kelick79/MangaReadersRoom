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

/// Look for the CLIs on PATH (and where their installers usually put them). A path the
/// reader chose in Settings wins over the search.
pub fn detect(custom: &[(CliKind, PathBuf)]) -> Vec<Cli> {
    if let Ok(mut n) = NOTES.lock() {
        n.clear();
    }
    let mut out = Vec::new();
    for kind in [CliKind::Claude, CliKind::Codex] {
        let chosen = custom
            .iter()
            .find(|(k, p)| *k == kind && !p.as_os_str().is_empty())
            .map(|(_, p)| p.clone())
            // the reader picked this file: it counts if it is there or if it runs
            .filter(|p| present(p) || version_of(p).is_some());
        if let Some(path) = chosen.or_else(|| find(kind)) {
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

/// A file that is there. Windows "app execution aliases" (what a Microsoft Store app puts
/// in `WindowsApps`) are reparse points that `Path::is_file` cannot follow, so only the
/// link itself is checked.
fn present(p: &Path) -> bool {
    if p.is_file() || std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir()) {
        return true;
    }
    // Something is there but cannot be read as a file (a link or folder junction that
    // will not resolve for us, a permission): if it answers `--version`, it is the CLI.
    match std::fs::metadata(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            let ok = version_of(p).is_some();
            note(format!("{}: {e}{}", p.display(), if ok { " (runs)" } else { "" }));
            ok
        }
        _ => false,
    }
}

/// What the last search ran into, for Settings to show when a CLI is not found.
static NOTES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn note(s: String) {
    log::info!("CLI search: {s}");
    if let Ok(mut n) = NOTES.lock()
        && n.len() < 8
        && !n.contains(&s)
    {
        n.push(s);
    }
}

/// Paths that exist but could not be used, from the last [`detect`] (empty when none).
pub fn search_notes() -> Vec<String> {
    NOTES.lock().map(|n| n.clone()).unwrap_or_default()
}

/// `<cli> --version`, first non-empty line, or None after a few seconds.
fn version_of(path: &Path) -> Option<String> {
    let mut c = launcher(path);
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
                kill_tree(&mut child);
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
    search_dirs().into_iter().find_map(|d| {
        names.iter().find_map(|ext| {
            let p = if ext.is_empty() {
                d.join(base)
            } else {
                d.join(format!("{base}.{ext}"))
            };
            present(&p).then_some(p)
        })
    })
    .or_else(|| installed_elsewhere(kind))
    .or_else(|| ask_shell(base))
}

/// The program to start for a CLI path: a PowerShell script (`codex.ps1`, all some
/// installers leave) goes through PowerShell; anything else starts as it is.
fn launcher(path: &Path) -> Command {
    let ps1 = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ps1"));
    if cfg!(windows) && ps1 {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoLogo", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(path);
        c
    } else {
        Command::new(path)
    }
}

/// Install layouts that are not a plain folder on PATH: Codex's standalone package
/// (`<CODEX_HOME>\packages\standalone\current\bin`), the copy the Codex desktop app
/// keeps under `%LOCALAPPDATA%\OpenAI\Codex\bin\<hash>\`, and npm's native binary.
fn installed_elsewhere(kind: CliKind) -> Option<PathBuf> {
    if kind != CliKind::Codex {
        return None;
    }
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let exe = if cfg!(windows) { "codex.exe" } else { "codex" };
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let codex_home = env("CODEX_HOME").or_else(|| home.as_ref().map(|h| h.join(".codex")));
    // Codex's standalone installer: ...\Programs\OpenAI\Codex\bin is a junction to
    // <CODEX_HOME>\packages\standalone\current\bin, and `current` a link to
    // releases\<version>-<target>. Some programs (Explorer among them) cannot follow
    // that chain, so the release folder is reached directly.
    if let Some(ch) = &codex_home
        && let Some(p) = codex_release(&ch.join("packages").join("standalone"), exe)
    {
        return Some(p);
    }
    let mut direct: Vec<PathBuf> = Vec::new();
    if let Some(a) = env("APPDATA") {
        direct.push(
            a.join("npm")
                .join("node_modules")
                .join("@openai")
                .join("codex")
                .join("node_modules")
                .join("@openai")
                .join("codex-win32-x64")
                .join("vendor")
                .join("x86_64-pc-windows-msvc")
                .join("bin"),
        );
    }
    // An installer or updater run from a terminal inside a packaged (Store/MSIX) app
    // writes AppData into that app's private copy, which only its own terminals see:
    // ...\Packages\<app>\LocalCache\Local\Programs\OpenAI\Codex\bin
    if let Some(l) = env("LOCALAPPDATA")
        && let Ok(rd) = std::fs::read_dir(l.join("Packages"))
    {
        for e in rd.flatten() {
            direct.push(
                e.path()
                    .join("LocalCache")
                    .join("Local")
                    .join("Programs")
                    .join("OpenAI")
                    .join("Codex")
                    .join("bin"),
            );
        }
    }
    if let Some(p) = direct.iter().map(|d| d.join(exe)).find(|p| present(p)) {
        if p.components().any(|c| c.as_os_str() == "Packages") {
            note(format!("found in a packaged app's private copy: {}", p.display()));
        }
        return Some(p);
    }
    // folders holding one copy each (newest wins), e.g. ...\Codex\bin\<hash>\codex.exe
    let mut parents: Vec<PathBuf> = Vec::new();
    if let Some(l) = env("LOCALAPPDATA") {
        parents.push(l.join("OpenAI").join("Codex").join("bin"));
    }
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for parent in parents {
        let direct = parent.join(exe);
        if present(&direct) {
            return Some(direct);
        }
        let Ok(rd) = std::fs::read_dir(&parent) else {
            continue;
        };
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with('.') {
                continue; // ".staging-…" copies in progress
            }
            for p in [e.path().join(exe), e.path().join("bin").join(exe)] {
                if let Ok(m) = std::fs::metadata(&p)
                    && m.is_file()
                {
                    let t = m.modified().unwrap_or(std::time::UNIX_EPOCH);
                    if best.as_ref().is_none_or(|b| t > b.0) {
                        best = Some((t, p));
                    }
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// The Codex the standalone package runs: where `current` points (read as a link, not
/// followed), else the newest release by version number.
fn codex_release(standalone: &Path, exe: &str) -> Option<PathBuf> {
    let releases = standalone.join("releases");
    if let Ok(t) = std::fs::read_link(standalone.join("current")) {
        let t = if t.is_absolute() { t } else { standalone.join(t) };
        // a junction's target can come back as \\?\C:\...; the folder name is enough
        if let Some(name) = t.file_name() {
            let p = releases.join(name).join("bin").join(exe);
            if present(&p) {
                return Some(p);
            }
        }
    }
    let mut best: Option<(Vec<u64>, PathBuf)> = None;
    for e in std::fs::read_dir(&releases).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(v) = release_version(&name) else {
            continue;
        };
        let p = e.path().join("bin").join(exe);
        if present(&p) && best.as_ref().is_none_or(|b| v > b.0) {
            best = Some((v, p));
        }
    }
    best.map(|b| b.1)
}

/// "0.180.0-x86_64-pc-windows-msvc" → [0, 180, 0]; compared as numbers, so 0.180
/// is newer than 0.99.
fn release_version(name: &str) -> Option<Vec<u64>> {
    let v = name.split('-').next()?;
    let parts: Vec<u64> = v.split('.').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    (!parts.is_empty()).then_some(parts)
}

/// Last resort: ask the reader's own shell where the command is, the way their terminal
/// finds it (a PATH their PowerShell profile sets, e.g. by a Node version manager, is
/// only there). Takes about a second, and only runs when nothing else found the CLI.
fn ask_shell(base: &str) -> Option<PathBuf> {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("powershell.exe");
        c.args([
            "-NoLogo",
            "-NonInteractive",
            "-Command",
            &format!(
                "(Get-Command {base} -CommandType Application,ExternalScript \
                 -ErrorAction SilentlyContinue | Select-Object -First 1).Source"
            ),
        ]);
        c
    } else {
        let mut c = Command::new(std::env::var_os("SHELL").unwrap_or_else(|| "sh".into()));
        c.args(["-lc", &format!("command -v {base}")]);
        c
    };
    let out = output_within(&mut c, Duration::from_secs(8))?;
    let line = out.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let p = PathBuf::from(line);
    // the shell found it, so it is there even if this app cannot read it as a file
    if !p.is_absolute() {
        return None;
    }
    note(format!("found by the shell: {}", p.display()));
    // a .ps1 shim usually has a .cmd or .exe twin that starts without PowerShell
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ps1")) {
        for ext in ["exe", "cmd"] {
            let twin = p.with_extension(ext);
            if present(&twin) {
                return Some(twin);
            }
        }
    }
    Some(p)
}

/// A command's stdout, or None if it fails to start or takes longer than `limit`.
fn output_within(c: &mut Command, limit: Duration) -> Option<String> {
    c.stdin(Stdio::null())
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
            Ok(None) if started.elapsed() > limit => {
                kill_tree(&mut child);
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
    reader.join().ok()
}

/// PATH as this app got it, then PATH as the registry has it now (a CLI installed after
/// Windows started this app's parent is only there), then the usual install folders of
/// Codex's installer, npm, Volta, pnpm, Bun, Scoop, WinGet, nvm and the Microsoft Store.
fn search_dirs() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    #[cfg(windows)]
    dirs.extend(registry_path());
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    if let Some(home) = &home {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".claude").join("local"));
        dirs.push(home.join(".bun").join("bin"));
        dirs.push(home.join(".volta").join("bin"));
        if cfg!(windows) {
            dirs.push(home.join("scoop").join("shims"));
        } else {
            dirs.push(home.join(".npm-global").join("bin"));
            dirs.push(PathBuf::from("/usr/local/bin"));
            dirs.push(PathBuf::from("/opt/homebrew/bin"));
        }
    }
    if cfg!(windows) {
        if let Some(a) = env("APPDATA") {
            dirs.push(a.join("npm"));
        }
        if let Some(l) = env("LOCALAPPDATA") {
            dirs.push(l.join("Volta").join("bin"));
            dirs.push(l.join("pnpm"));
            dirs.push(l.join("Microsoft").join("WinGet").join("Links"));
            dirs.push(l.join("Microsoft").join("WindowsApps"));
            // Codex's own Windows installer (install.ps1)
            dirs.push(l.join("Programs").join("OpenAI").join("Codex").join("bin"));
        }
        if let Some(d) = env("CODEX_INSTALL_DIR") {
            dirs.push(d);
        }
        for k in ["NVM_SYMLINK", "VOLTA_HOME", "PNPM_HOME"] {
            if let Some(d) = env(k) {
                dirs.push(d.clone());
                dirs.push(d.join("bin"));
            }
        }
        if let Some(pf) = env("ProgramFiles") {
            dirs.push(pf.join("nodejs"));
        }
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| !d.as_os_str().is_empty() && seen.insert(d.clone()));
    dirs
}

/// The user and system PATH from the registry, with `%VARS%` filled in.
#[cfg(windows)]
fn registry_path() -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;
    let keys = [
        r"HKCU\Environment",
        r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    ];
    let mut out = Vec::new();
    for key in keys {
        let Ok(o) = Command::new("reg")
            .args(["query", key, "/v", "Path"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .output()
        else {
            continue;
        };
        let text = String::from_utf8_lossy(&o.stdout);
        for line in text.lines() {
            let Some(at) = line.find("REG_") else { continue };
            let rest = &line[at..];
            let Some(sp) = rest.find(char::is_whitespace) else {
                continue;
            };
            out.extend(rest[sp..].trim().split(';').map(expand_vars).map(PathBuf::from));
        }
    }
    out
}

/// `%NAME%` replaced by the environment variable, left as it is when unknown.
#[cfg_attr(not(windows), allow(dead_code))]
fn expand_vars(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s.trim();
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%') {
            Some(b) => {
                let name = &after[..b];
                match std::env::var(name) {
                    Ok(v) if !name.is_empty() => out.push_str(&v),
                    _ => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[b + 1..];
            }
            None => {
                out.push_str(&rest[a..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Stop a CLI and whatever it started: an npm `.cmd` shim runs node as a child, which
/// a plain kill would leave running.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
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
        "You match comic, novel and book series names from a personal e-book library to database \
entries. The names come from file and folder names and may be in Korean, Japanese or English, \
abbreviated, or carry noise words.\n\
For each item choose the candidate (by k) that is the same work and the same kind (a novel \
is not its manga adaptation). If no candidate is clearly the same work, give a better search \
query instead: the work's official title as published in its original language, or its \
English title (for a Korean or translated name of a novel or general book, the original or \
English title), or null if you do not know one. Only give a title you are sure exists; \
the app looks it up and takes every fact from the databases. Never guess a candidate you are unsure of.\n\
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

/// What the model is told instead of the CLI's long built-in coding prompt.
const SYSTEM: &str = "You answer short data questions for a book-library app. \
Reply with exactly what the request asks for and nothing else.";

/// CLIs that rejected the start-up-trimming flags (too old): asked the plain way.
static PLAIN: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// `lean` adds the flags that skip what a one-question call does not need: the reader's
/// own settings, hooks and plugins, project instruction files, the coding system prompt
/// and tools (Claude); config, rules, saved sessions and long reasoning (Codex). The
/// sign-in is still the reader's own.
fn command(cli: &Cli, model: &str, lean: bool) -> Command {
    let mut c = launcher(&cli.path);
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
            if lean {
                // run in an empty folder, so "project,local" loads nothing either
                c.args([
                    "--setting-sources",
                    "project,local",
                    "--tools",
                    "",
                    "--disable-slash-commands",
                    "--system-prompt",
                    SYSTEM,
                ]);
                // claude.ai connectors (Notion, Slack…), memory files, update checks and
                // telemetry are not needed for one short answer
                c.env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
                    .env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")
                    .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
                    .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
            }
        }
        CliKind::Codex => {
            c.args(["exec", "-m", model, "--sandbox", "read-only"]);
            if lean {
                c.args([
                    "--ephemeral",
                    "--ignore-user-config",
                    "--ignore-rules",
                    "-c",
                    "model_reasoning_effort=\"low\"",
                ]);
            }
            c.args(["--skip-git-repo-check", "--color", "never", "-"]);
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

/// An error that means "this CLI does not know one of the flags".
fn unknown_flag(e: &AiError) -> bool {
    let AiError::Failed(m) = e else { return false };
    let m = m.to_ascii_lowercase();
    ["unknown option", "unexpected argument", "unrecognized", "unknown argument"]
        .iter()
        .any(|w| m.contains(w))
}

/// Run the CLI, trimmed first; a CLI too old for those flags is asked the plain way
/// (and remembered).
fn run(cli: &Cli, model: &str, input: &str, timeout: Duration) -> Result<String, AiError> {
    let plain = PLAIN.lock().is_ok_and(|p| p.contains(&cli.path));
    if plain {
        return run_once(cli, model, false, input, timeout);
    }
    match run_once(cli, model, true, input, timeout) {
        Err(e) if unknown_flag(&e) => {
            if let Ok(mut p) = PLAIN.lock() {
                p.push(cli.path.clone());
            }
            run_once(cli, model, false, input, timeout)
        }
        r => r,
    }
}

/// Run the CLI with `input` on stdin; returns its stdout. Gives up after the timeout.
fn run_once(
    cli: &Cli,
    model: &str,
    lean: bool,
    input: &str,
    timeout: Duration,
) -> Result<String, AiError> {
    let dir = scratch_dir();
    let mut child = command(cli, model, lean)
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
                kill_tree(&mut child);
                return Err(AiError::Timeout);
            }
            // checked often: the answer is used the moment the tool exits
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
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
/// How long a connection test took: in all, and (when the CLI reports it, as Claude Code
/// does) how much of that was the model answering; the rest is the CLI starting up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub total: Duration,
    pub model: Option<Duration>,
}

impl Timing {
    /// The CLI's own share (start-up, loading, sending): total minus the model's.
    pub fn cli(&self) -> Option<Duration> {
        self.model.map(|m| self.total.saturating_sub(m))
    }
}

/// Claude Code's JSON envelope: the time spent waiting on the API.
fn api_time(kind: CliKind, out: &str) -> Option<Duration> {
    if kind != CliKind::Claude {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    v.get("duration_api_ms")
        .and_then(|x| x.as_f64())
        .map(|ms| Duration::from_millis(ms.max(0.0) as u64))
}

pub fn check(cli: &Cli, model: &str) -> Result<Timing, AiError> {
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
        Some(a) if a == vec![Answer::Pick(0)] => {
            let total = t.elapsed();
            Ok(Timing {
                total,
                model: api_time(cli.kind, &out).filter(|m| *m <= total),
            })
        }
        _ => Err(AiError::BadAnswer),
    }
}

#[allow(dead_code)]
fn _assert_path(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CLI too old for the trimming flags is asked again the plain way.
    #[cfg(unix)]
    #[test]
    fn old_cli_falls_back_to_plain_flags() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join("mrr-fallback-test");
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("claude");
        std::fs::write(
            &fake,
            "#!/bin/sh\ncat >/dev/null\nfor a in \"$@\"; do [ \"$a\" = --setting-sources ] && \
             { echo 'error: unknown option --setting-sources' >&2; exit 1; }; done\n\
             echo '{\"result\":\"[{\\\"i\\\":0,\\\"pick\\\":0,\\\"query\\\":null}]\"}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cli = Cli {
            kind: CliKind::Claude,
            path: fake.clone(),
            version: None,
        };
        assert!(check(&cli, "haiku").is_ok());
        assert!(PLAIN.lock().unwrap().contains(&fake));
    }

    #[test]
    fn claude_reports_model_time() {
        let out = r#"{"type":"result","result":"x","duration_ms":4200,"duration_api_ms":1800}"#;
        assert_eq!(api_time(CliKind::Claude, out), Some(Duration::from_millis(1800)));
        assert_eq!(api_time(CliKind::Codex, out), None);
        let t = Timing {
            total: Duration::from_millis(5000),
            model: Some(Duration::from_millis(1800)),
        };
        assert_eq!(t.cli(), Some(Duration::from_millis(3200)));
    }

    #[test]
    fn newest_codex_release_by_number() {
        let root = std::env::temp_dir().join("mrr-codex-release-test");
        let _ = std::fs::remove_dir_all(&root);
        let exe = "codex";
        for v in ["0.99.0-x86_64-pc-windows-msvc", "0.180.0-x86_64-pc-windows-msvc", "junk"] {
            let bin = root.join("releases").join(v).join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join(exe), "").unwrap();
        }
        let p = codex_release(&root, exe).unwrap();
        assert!(p.to_string_lossy().contains("0.180.0"), "{}", p.display());
        assert_eq!(release_version("0.180.0-x86_64-pc-windows-msvc"), Some(vec![0, 180, 0]));
        assert_eq!(release_version("junk"), None);
        // `current` names the release in use, even when it is not the newest
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("releases/0.99.0-x86_64-pc-windows-msvc", root.join("current"))
                .unwrap();
            let p = codex_release(&root, exe).unwrap();
            assert!(p.to_string_lossy().contains("0.99.0"), "{}", p.display());
        }
    }

    #[test]
    fn path_variables_are_filled_in() {
        // SAFETY: tests in this module do not read MRR_TEST_DIR concurrently.
        unsafe { std::env::set_var("MRR_TEST_DIR", "C:\\Users\\k") };
        assert_eq!(expand_vars("%MRR_TEST_DIR%\\npm"), "C:\\Users\\k\\npm");
        assert_eq!(expand_vars("%NO_SUCH_VAR_X%\\a"), "%NO_SUCH_VAR_X%\\a");
        assert_eq!(expand_vars("100%"), "100%");
    }

    #[test]
    fn a_chosen_path_wins_and_a_missing_one_is_ignored() {
        let dir = std::env::temp_dir().join("mrr-detect-test");
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("my-codex");
        std::fs::write(&fake, "").unwrap();
        let found = detect(&[(CliKind::Codex, fake.clone())]);
        assert!(found.iter().any(|c| c.kind == CliKind::Codex && c.path == fake));
        let gone = dir.join("nope");
        let found = detect(&[(CliKind::Codex, gone.clone())]);
        assert!(!found.iter().any(|c| c.path == gone));
    }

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
