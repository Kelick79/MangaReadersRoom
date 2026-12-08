//! The free, keyless sources: AniList (GraphQL), MangaUpdates (REST) and Open Library.
//!
//! Each is called at a polite pace (well under its published limit) with a User-Agent
//! that names the app. Parsing is kept apart from the network so it can be tested on
//! saved responses.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{Candidate, PubStatus};

pub const USER_AGENT: &str = concat!(
    "MangaReadersRoom/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/Kelick79/MangaReadersRoom)"
);

#[derive(Debug)]
pub enum NetError {
    /// No connection (or the host could not be reached).
    Offline,
    Http(u16),
    Parse,
}

/// Minimum time between two calls to the same source.
fn interval(source: &str) -> Duration {
    match source {
        // AniList allows 90/min (30/min while degraded): 25/min stays under both
        "anilist" => Duration::from_millis(2400),
        "mangaupdates" => Duration::from_millis(1000),
        "openlibrary" => Duration::from_millis(1000),
        _ => Duration::from_millis(1000),
    }
}

static LAST: Mutex<Option<HashMap<&'static str, Instant>>> = Mutex::new(None);

fn pace(source: &'static str) {
    let wait = {
        let mut g = LAST.lock().unwrap();
        let map = g.get_or_insert_with(HashMap::new);
        let now = Instant::now();
        let next = map
            .get(source)
            .map(|t| *t + interval(source))
            .unwrap_or(now);
        let at = next.max(now);
        map.insert(source, at);
        at - now
    };
    if !wait.is_zero() {
        std::thread::sleep(wait);
    }
}

fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(USER_AGENT)
            .tls_config(tls)
            .http_status_as_error(false)
            .build()
            .into()
    })
}

/// One request with pacing and a single retry after "429 Too Many Requests".
fn call(
    source: &'static str,
    req: impl Fn() -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, NetError> {
    for attempt in 0..2 {
        pace(source);
        let mut resp = match req() {
            Ok(r) => r,
            Err(e) => {
                log::info!("{source}: {e}");
                return Err(NetError::Offline);
            }
        };
        let status = resp.status().as_u16();
        if status == 429 && attempt == 0 {
            let secs = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(60)
                .min(90);
            std::thread::sleep(Duration::from_secs(secs));
            continue;
        }
        if status == 404 {
            return Err(NetError::Http(404));
        }
        if !(200..300).contains(&status) {
            return Err(NetError::Http(status));
        }
        let text = resp
            .body_mut()
            .with_config()
            .limit(4 << 20)
            .read_to_string()
            .map_err(|_| NetError::Parse)?;
        return serde_json::from_str(&text).map_err(|_| NetError::Parse);
    }
    Err(NetError::Http(429))
}

// ------------------------------------------------------------------------- AniList

const ANILIST_QUERY: &str = "query($q:String){Page(perPage:8){media(search:$q,type:MANGA){\
id title{romaji english native} synonyms format status countryOfOrigin startDate{year} \
genres tags{name rank isMediaSpoiler isGeneralSpoiler} averageScore siteUrl description(asHtml:false) \
staff(perPage:4,sort:RELEVANCE){edges{role node{name{full}}}}}}}";

pub fn anilist_search(q: &str) -> Result<Vec<Candidate>, NetError> {
    let body = serde_json::json!({ "query": ANILIST_QUERY, "variables": { "q": q } }).to_string();
    let v = call("anilist", || {
        agent()
            .post("https://graphql.anilist.co")
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send(body.as_str())
    })?;
    Ok(parse_anilist(&v))
}

fn s(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

pub fn parse_anilist(v: &Value) -> Vec<Candidate> {
    let Some(list) = v.pointer("/data/Page/media").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_u64()?;
            let t = m.get("title")?;
            let mut titles: Vec<String> = Vec::new();
            for k in ["native", "romaji", "english"] {
                if let Some(x) = t.get(k).and_then(s)
                    && !titles.contains(&x)
                {
                    titles.push(x);
                }
            }
            for x in m
                .get("synonyms")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(x) = s(x)
                    && !titles.contains(&x)
                {
                    titles.push(x);
                }
            }
            let authors = m
                .pointer("/staff/edges")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|e| {
                    let r = e.get("role").and_then(Value::as_str).unwrap_or("");
                    r.contains("Story") || r.contains("Art") || r.contains("Original")
                })
                .filter_map(|e| e.pointer("/node/name/full").and_then(s))
                .collect::<Vec<_>>();
            let mut au: Vec<String> = Vec::new();
            for a in authors {
                if !au.contains(&a) {
                    au.push(a);
                }
            }
            Some(Candidate {
                source: "anilist".into(),
                id,
                titles,
                year: m
                    .pointer("/startDate/year")
                    .and_then(Value::as_u64)
                    .map(|y| y as u32),
                authors: au,
                format: m.get("format").and_then(s).unwrap_or_default(),
                country: m.get("countryOfOrigin").and_then(s),
                url: m.get("siteUrl").and_then(s).unwrap_or_default(),
                genres: m
                    .get("genres")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(s)
                    .collect(),
                tags: m
                    .get("tags")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|t| {
                        !t.get("isMediaSpoiler")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                            && !t
                                .get("isGeneralSpoiler")
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                    })
                    .filter_map(|t| {
                        Some((s(t.get("name")?)?, t.get("rank")?.as_u64()?.min(100) as u8))
                    })
                    .collect(),
                status: match m.get("status").and_then(Value::as_str) {
                    Some("FINISHED") => Some(PubStatus::Finished),
                    Some("RELEASING") => Some(PubStatus::Releasing),
                    Some("HIATUS") => Some(PubStatus::Hiatus),
                    Some("CANCELLED") => Some(PubStatus::Cancelled),
                    _ => None,
                },
                score: m
                    .get("averageScore")
                    .and_then(Value::as_u64)
                    .map(|x| x.min(100) as u8),
                publishers: Vec::new(),
                description: m.get("description").and_then(Value::as_str).and_then(clean_description),
                detailed: true,
            })
        })
        .collect()
}

/// A synopsis as plain text: line breaks kept, HTML tags and entities gone,
/// at most about 1,500 characters. None when nothing is left.
pub fn clean_description(raw: &str) -> Option<String> {
    // AniList writes "<br>" followed by a real line break: count that once
    let mut text = raw.replace("\r\n", "\n");
    for br in ["<br>", "<br/>", "<br />"] {
        text = text.replace(&format!("{br}\n"), "\n").replace(br, "\n");
    }
    // drop any other tag
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    text = unescape(&out).replace("&nbsp;", " ");
    let mut lines: Vec<&str> = Vec::new();
    for l in text.lines().map(str::trim) {
        if l.is_empty() && lines.last().is_none_or(|p: &&str| p.is_empty()) {
            continue;
        }
        lines.push(l);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let joined = lines.join("\n");
    if joined.trim().is_empty() {
        return None;
    }
    if joined.chars().count() > 1500 {
        let cut: String = joined.chars().take(1500).collect();
        let end = cut.rfind(['.', '!', '?', '\n']).filter(|&i| i > 500).map(|i| i + 1).unwrap_or(cut.len());
        return Some(format!("{}…", cut[..end].trim_end()));
    }
    Some(joined)
}

/// The synopsis of a series found before synopses were kept: AniList first.
/// Ok(None) when neither source has one.
pub fn describe(
    anilist: Option<u64>,
    mangaupdates: Option<u64>,
) -> Result<Option<(String, &'static str)>, NetError> {
    if let Some(id) = anilist {
        let body = serde_json::json!({
            "query": "query($id:Int){Media(id:$id,type:MANGA){description(asHtml:false)}}",
            "variables": { "id": id }
        })
        .to_string();
        let v = call("anilist", || {
            agent()
                .post("https://graphql.anilist.co")
                .header("Content-Type", "application/json")
                .header("Accept", "application/json")
                .send(body.as_str())
        })?;
        if let Some(d) = v
            .pointer("/data/Media/description")
            .and_then(Value::as_str)
            .and_then(clean_description)
        {
            return Ok(Some((d, "AniList")));
        }
    }
    if let Some(id) = mangaupdates {
        let mut c = Candidate {
            source: "mangaupdates".into(),
            id,
            ..Default::default()
        };
        mangaupdates_detail(&mut c)?;
        if let Some(d) = c.description {
            return Ok(Some((d, "MangaUpdates")));
        }
    }
    Ok(None)
}

// -------------------------------------------------------------------- MangaUpdates

pub fn mangaupdates_search(q: &str) -> Result<Vec<Candidate>, NetError> {
    let body = serde_json::json!({ "search": q, "perpage": 8, "page": 1 }).to_string();
    let v = call("mangaupdates", || {
        agent()
            .post("https://api.mangaupdates.com/v1/series/search")
            .header("Content-Type", "application/json")
            .send(body.as_str())
    })?;
    Ok(parse_mangaupdates_search(&v))
}

/// The series page: every associated name, authors, publishers, status.
pub fn mangaupdates_detail(c: &mut Candidate) -> Result<(), NetError> {
    let url = format!("https://api.mangaupdates.com/v1/series/{}", c.id);
    let v = call("mangaupdates", || agent().get(&url).call())?;
    merge_mangaupdates_detail(c, &v);
    Ok(())
}

fn mu_year(v: Option<&Value>) -> Option<u32> {
    let v = v?;
    v.as_u64()
        .map(|y| y as u32)
        .or_else(|| v.as_str().and_then(|s| s.trim().get(..4)?.parse().ok()))
}

fn mu_country(kind: &str) -> Option<String> {
    match kind.to_lowercase().as_str() {
        "manga" | "doujinshi" => Some("JP".into()),
        "manhwa" => Some("KR".into()),
        "manhua" => Some("CN".into()),
        "oel" => Some("US".into()),
        _ => None,
    }
}

fn genres_of(v: &Value) -> Vec<String> {
    v.get("genres")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| g.get("genre").and_then(s))
        .collect()
}

pub fn parse_mangaupdates_search(v: &Value) -> Vec<Candidate> {
    let Some(list) = v.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|r| {
            let rec = r.get("record")?;
            let id = rec.get("series_id")?.as_u64()?;
            let mut titles: Vec<String> = Vec::new();
            for x in [rec.get("title"), r.get("hit_title")].into_iter().flatten() {
                // titles come HTML-escaped ("&amp;")
                if let Some(x) = s(x).map(|x| unescape(&x))
                    && !titles.contains(&x)
                {
                    titles.push(x);
                }
            }
            let kind = rec.get("type").and_then(s).unwrap_or_default();
            Some(Candidate {
                source: "mangaupdates".into(),
                id,
                titles,
                year: mu_year(rec.get("year")),
                country: mu_country(&kind),
                format: kind,
                url: rec.get("url").and_then(s).unwrap_or_default(),
                genres: genres_of(rec),
                ..Default::default()
            })
        })
        .collect()
}

pub fn merge_mangaupdates_detail(c: &mut Candidate, v: &Value) {
    if let Some(t) = v.get("title").and_then(s).map(|x| unescape(&x)) {
        c.titles.retain(|x| x != &t);
        c.titles.insert(0, t);
    }
    for a in v
        .get("associated")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(t) = a.get("title").and_then(s).map(|x| unescape(&x))
            && !c.titles.contains(&t)
        {
            c.titles.push(t);
        }
    }
    let mut authors: Vec<String> = Vec::new();
    for a in v
        .get("authors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(n) = a.get("name").and_then(s)
            && !authors.contains(&n)
        {
            authors.push(n);
        }
    }
    if !authors.is_empty() {
        c.authors = authors;
    }
    c.publishers = v
        .get("publishers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| p.get("type").and_then(Value::as_str) != Some("English"))
        .filter_map(|p| p.get("publisher_name").and_then(s))
        .take(3)
        .collect();
    let g = genres_of(v);
    if !g.is_empty() {
        c.genres = g;
    }
    // categories are the community's tags: keep the ones several people voted for
    c.tags = v
        .get("categories")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|x| x.get("votes").and_then(Value::as_i64).unwrap_or(0) >= 2)
        .filter_map(|x| Some((x.get("category").and_then(s)?, 70u8)))
        .collect();
    let status_text = v
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    c.status = if v.get("completed").and_then(Value::as_bool) == Some(true)
        || status_text.contains("complete")
    {
        Some(PubStatus::Finished)
    } else if status_text.contains("hiatus") {
        Some(PubStatus::Hiatus)
    } else if status_text.contains("cancel") || status_text.contains("discontinu") {
        Some(PubStatus::Cancelled)
    } else if status_text.contains("ongoing") {
        Some(PubStatus::Releasing)
    } else {
        c.status
    };
    if let Some(k) = v.get("type").and_then(s) {
        c.country = c.country.clone().or_else(|| mu_country(&k));
        c.format = k;
    }
    c.year = c.year.or_else(|| mu_year(v.get("year")));
    if let Some(d) = v.get("description").and_then(Value::as_str).and_then(clean_description) {
        c.description = Some(d);
    }
    c.detailed = true;
}

fn unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

// ---------------------------------------------------------------------- Open Library

/// English editions: the publisher and first publication year of a Latin-script title.
pub fn openlibrary_search(q: &str) -> Result<Vec<Candidate>, NetError> {
    let v = call("openlibrary", || {
        agent()
            .get("https://openlibrary.org/search.json")
            .query("title", q)
            .query("limit", "5")
            .query(
                "fields",
                "key,title,author_name,publisher,first_publish_year",
            )
            .call()
    })?;
    Ok(parse_openlibrary(&v))
}

pub fn parse_openlibrary(v: &Value) -> Vec<Candidate> {
    let Some(list) = v.get("docs").and_then(Value::as_array) else {
        return Vec::new();
    };
    let strs = |d: &Value, k: &str| -> Vec<String> {
        d.get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(s)
            .collect()
    };
    list.iter()
        .filter_map(|d| {
            let key = d.get("key").and_then(s)?;
            let id: u64 = key
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .ok()?;
            Some(Candidate {
                source: "openlibrary".into(),
                id,
                titles: vec![d.get("title").and_then(s)?],
                year: d
                    .get("first_publish_year")
                    .and_then(Value::as_u64)
                    .map(|y| y as u32),
                authors: strs(d, "author_name").into_iter().take(3).collect(),
                publishers: strs(d, "publisher").into_iter().take(2).collect(),
                url: format!("https://openlibrary.org{key}"),
                detailed: true,
                ..Default::default()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anilist_response() {
        let v: Value = serde_json::from_str(include_str!("testdata/anilist.json")).unwrap();
        let c = parse_anilist(&v);
        assert_eq!(c.len(), 2);
        let a = &c[0];
        assert_eq!(a.id, 53390);
        assert_eq!(a.titles[0], "進撃の巨人");
        assert!(a.titles.contains(&"Attack on Titan".to_string()));
        assert!(a.titles.contains(&"진격의 거인".to_string()));
        assert_eq!(a.country.as_deref(), Some("JP"));
        assert_eq!(a.status, Some(PubStatus::Finished));
        assert_eq!(a.year, Some(2009));
        assert_eq!(a.authors, vec!["Hajime Isayama".to_string()]);
        assert!(a.tags.iter().all(|(t, _)| t != "Twins")); // spoiler tag left out
        assert_eq!(a.score, Some(84));
        assert_eq!(
            a.description.as_deref(),
            Some("A short test synopsis.\n\nSecond line with \"quotes\" and italics.\n(Source: Test)")
        );
        assert_eq!(c[1].description, None);
    }

    #[test]
    fn descriptions_are_plain_and_short() {
        assert_eq!(clean_description("  <br> "), None);
        let long = "Word. ".repeat(400);
        let d = clean_description(&long).unwrap();
        assert!(d.chars().count() <= 1501 && d.ends_with('…'));
        assert_eq!(clean_description("a &amp; b&nbsp;c").as_deref(), Some("a & b c"));
    }

    #[test]
    fn mangaupdates_search_and_detail() {
        let v: Value = serde_json::from_str(include_str!("testdata/mu_search.json")).unwrap();
        let mut c = parse_mangaupdates_search(&v);
        assert_eq!(c.len(), 2);
        assert_eq!(
            c[0].titles,
            vec!["Shingeki no Kyojin".to_string(), "진격의 거인".to_string()]
        );
        assert_eq!(c[0].year, Some(2009));
        assert_eq!(c[0].country.as_deref(), Some("JP"));
        let d: Value = serde_json::from_str(include_str!("testdata/mu_detail.json")).unwrap();
        merge_mangaupdates_detail(&mut c[0], &d);
        assert!(c[0].titles.contains(&"進撃の巨人".to_string()));
        assert_eq!(c[0].authors, vec!["ISAYAMA Hajime".to_string()]);
        assert_eq!(c[0].publishers, vec!["Kodansha".to_string()]);
        assert_eq!(c[0].status, Some(PubStatus::Finished));
        assert!(c[0].tags.iter().any(|(t, _)| t == "Military"));
        assert!(c[0].tags.iter().all(|(t, _)| t != "Walls")); // one vote only
    }

    #[test]
    fn openlibrary_response() {
        let v: Value = serde_json::from_str(include_str!("testdata/openlibrary.json")).unwrap();
        let c = parse_openlibrary(&v);
        assert_eq!(c[0].id, 17352669);
        assert_eq!(c[0].publishers, vec!["Kodansha Comics".to_string()]);
        assert_eq!(c[0].url, "https://openlibrary.org/works/OL17352669W");
    }
}
