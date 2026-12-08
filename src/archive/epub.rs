//! Picture EPUBs (fixed-layout manga and comics): a ZIP whose package file lists the
//! pages in order (the spine), each page a small XHTML file around one picture.
//!
//! Only the pictures are shown; text EPUBs (novels that reflow) are refused with a
//! clear message, as are DRM-protected files, which no third-party reader can open.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};

use super::{Backend, is_page_name};

pub const EPUB_EXTS: &[&str] = &["epub"];

/// Font obfuscation is not DRM: the pictures stay readable.
const FONT_OBFUSCATION: &[&str] = &[
    "http://www.idpf.org/2008/embedding",
    "http://ns.adobe.com/pdf/enc#RC",
];

pub struct Book {
    pub pages: Vec<(String, usize)>,
    /// The spine's page-progression-direction, when it states one.
    pub rtl: Option<bool>,
}

pub fn is_epub_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| crate::source::has_ext(n, EPUB_EXTS))
}

pub fn is_epub(path: &Path, backend: &dyn Backend) -> bool {
    is_epub_path(path)
        || backend
            .entries()
            .iter()
            .any(|e| e.name == "META-INF/container.xml")
}

fn protected() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        crate::i18n::t("err.epub_drm"),
    )
}

pub fn read_book(backend: &dyn Backend) -> io::Result<Book> {
    let by_name: HashMap<&str, usize> = backend
        .entries()
        .iter()
        .map(|e| (e.name.as_str(), e.index))
        .collect();
    let text = |name: &str| -> Option<String> {
        let i = *by_name.get(name)?;
        let b = backend.read(i).ok()?;
        Some(String::from_utf8_lossy(&b).into_owned())
    };

    // Adobe ADEPT and Readium LCP leave these behind
    if by_name.contains_key("META-INF/rights.xml") || by_name.contains_key("META-INF/license.lcpl")
    {
        return Err(protected());
    }
    let mut encrypted: Vec<String> = Vec::new();
    if let Some(xml) = text("META-INF/encryption.xml") {
        let mut algorithm = String::new();
        for (tag, attrs) in elements(&xml) {
            match tag.as_str() {
                "EncryptionMethod" => algorithm = attr(&attrs, "Algorithm").unwrap_or_default(),
                "CipherReference" => {
                    if !FONT_OBFUSCATION.contains(&algorithm.as_str())
                        && let Some(uri) = attr(&attrs, "URI")
                    {
                        encrypted.push(resolve("", &uri));
                    }
                }
                _ => {}
            }
        }
    }

    let fallback = || {
        let mut pages: Vec<(String, usize)> = backend
            .entries()
            .iter()
            .filter(|e| is_page_name(&e.name))
            .map(|e| (e.name.clone(), e.index))
            .collect();
        pages.sort_by(|a, b| natord::compare_ignore_case(&a.0, &b.0));
        pages
    };

    let opf_path = text("META-INF/container.xml").and_then(|xml| {
        elements(&xml)
            .into_iter()
            .find(|(t, _)| t == "rootfile")
            .and_then(|(_, a)| attr(&a, "full-path"))
    });
    let Some(opf_path) = opf_path else {
        return check(fallback(), None, &encrypted);
    };
    let Some(opf) = text(&opf_path) else {
        return check(fallback(), None, &encrypted);
    };
    let base = opf_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");

    // manifest id -> (path, media type); spine order; direction
    let mut manifest: HashMap<String, (String, String)> = HashMap::new();
    let mut spine: Vec<String> = Vec::new();
    let mut rtl = None;
    for (tag, a) in elements(&opf) {
        match tag.as_str() {
            "item" => {
                if let (Some(id), Some(href)) = (attr(&a, "id"), attr(&a, "href")) {
                    let media = attr(&a, "media-type").unwrap_or_default();
                    manifest.insert(id, (resolve(base, &href), media));
                }
            }
            "itemref" => {
                if let Some(id) = attr(&a, "idref") {
                    spine.push(id);
                }
            }
            "spine" => {
                rtl = match attr(&a, "page-progression-direction").as_deref() {
                    Some("rtl") => Some(true),
                    Some("ltr") => Some(false),
                    _ => None,
                };
            }
            _ => {}
        }
    }

    let mut pages: Vec<(String, usize)> = Vec::new();
    let mut text_pages = 0usize;
    for id in &spine {
        let Some((path, media)) = manifest.get(id) else {
            continue;
        };
        let picture = if media.starts_with("image/") {
            Some(path.clone())
        } else {
            let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            text(path).and_then(|x| page_picture(&x).map(|src| resolve(dir, &src)))
        };
        match picture {
            Some(p) => {
                if let Some(&i) = by_name.get(p.as_str())
                    && pages.last().is_none_or(|l| l.1 != i)
                {
                    pages.push((p, i));
                }
            }
            None => text_pages += 1,
        }
    }
    if pages.is_empty() && spine.is_empty() {
        return check(fallback(), rtl, &encrypted);
    }
    // A novel with a cover picture and a few illustrations is still a novel.
    if text_pages > pages.len() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            crate::i18n::t("err.epub_text"),
        ));
    }
    check(pages, rtl, &encrypted)
}

fn check(pages: Vec<(String, usize)>, rtl: Option<bool>, encrypted: &[String]) -> io::Result<Book> {
    if pages.iter().any(|(n, _)| encrypted.iter().any(|e| e == n)) {
        return Err(protected());
    }
    Ok(Book { pages, rtl })
}

/// The picture of a fixed-layout page: its first `<img src>` or SVG `<image href>`.
fn page_picture(xhtml: &str) -> Option<String> {
    elements(xhtml)
        .into_iter()
        .find_map(|(tag, a)| match tag.as_str() {
            "img" => attr(&a, "src"),
            "image" => attr(&a, "href"),
            _ => None,
        })
}

/// Every start or empty element as (local name, [(local attribute name, value)]).
/// Lenient: stops quietly at the first malformed spot.
fn elements(xml: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut r = quick_xml::Reader::from_str(xml);
    let mut out = Vec::new();
    let take = |e: &BytesStart| {
        let name = e.local_name().as_ref().to_string();
        let attrs = e
            .attributes()
            .flatten()
            .map(|a| {
                let k = a.key.local_name().as_ref().to_string();
                let v = a
                    .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| a.value.to_string());
                (k, v)
            })
            .collect();
        (name, attrs)
    };
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => out.push(take(&e)),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn attr(attrs: &[(String, String)], key: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.trim().to_string())
}

/// A link relative to `dir`, as a path inside the ZIP: percent-escapes decoded, a
/// "#fragment" dropped, "." and ".." folded.
fn resolve(dir: &str, href: &str) -> String {
    let href = href.split(['#', '?']).next().unwrap_or("");
    let href = percent_decode(href);
    let mut parts: Vec<&str> = if href.starts_with('/') {
        Vec::new()
    } else {
        dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_resolve_inside_the_zip() {
        assert_eq!(
            resolve("OEBPS/Text", "../Images/p%2001.jpg#x"),
            "OEBPS/Images/p 01.jpg"
        );
        assert_eq!(resolve("", "item/image/i-001.jpg"), "item/image/i-001.jpg");
        assert_eq!(resolve("a/b", "/c.jpg"), "c.jpg");
    }

    #[test]
    fn picture_of_a_page() {
        let svg = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><svg xmlns:xlink="http://www.w3.org/1999/xlink"><image width="1" height="1" xlink:href="../image/i-002.jpg"/></svg></body></html>"#;
        assert_eq!(page_picture(svg).as_deref(), Some("../image/i-002.jpg"));
        let img = r#"<html><body><div><img src="p&amp;1.png" alt=""/></div></body></html>"#;
        assert_eq!(page_picture(img).as_deref(), Some("p&1.png"));
        assert_eq!(
            page_picture("<html><body><p>Chapter 1</p></body></html>"),
            None
        );
    }
}
