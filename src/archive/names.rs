//! Entry names stored without a Unicode flag.
//!
//! ZIPs made by Windows tools in Japan or Korea (and RAR 4 archives) store names in the
//! maker's legacy code page: CP932 (Shift-JIS) or CP949, sometimes GBK or Big5. Nothing in
//! the file says which, so all of an archive's legacy names are judged together: a
//! code page that cannot decode every one of them is out, and among the rest the
//! detector picks the likeliest. Names that are valid UTF-8 are taken as UTF-8 (many
//! tools write UTF-8 without setting the flag; CJK legacy names almost never pass as
//! UTF-8 by accident).

use encoding_rs::{BIG5, EUC_KR, Encoding, GBK, SHIFT_JIS, WINDOWS_1252};

/// Code pages tried, most common first among manga archives.
const CANDIDATES: &[&Encoding] = &[SHIFT_JIS, EUC_KR, GBK, BIG5];

/// Decodes every name. `raw[i].1` says the archive marked that name as Unicode.
pub fn decode_all(raw: &[(&[u8], bool)]) -> Vec<String> {
    let legacy: Vec<&[u8]> = raw
        .iter()
        .filter(|(b, unicode)| !*unicode && std::str::from_utf8(b).is_err())
        .map(|(b, _)| *b)
        .collect();
    let enc = if legacy.is_empty() {
        None
    } else {
        Some(guess(&legacy))
    };
    raw.iter()
        .map(|(b, unicode)| match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            Err(_) if *unicode => String::from_utf8_lossy(b).into_owned(),
            Err(_) => enc
                .unwrap_or(WINDOWS_1252)
                .decode_without_bom_handling(b)
                .0
                .into_owned(),
        })
        .collect()
}

/// The code page for a set of legacy names.
pub fn guess(names: &[&[u8]]) -> &'static Encoding {
    let clean: Vec<&'static Encoding> = CANDIDATES
        .iter()
        .copied()
        .filter(|e| {
            names.iter().all(|n| {
                e.decode_without_bom_handling_and_without_replacement(n)
                    .is_some()
            })
        })
        .collect();
    if clean.len() == 1 {
        return clean[0];
    }
    // Several (or none) decode cleanly: let the detector weigh the text. Names are
    // joined with spaces and a slash, so the detector sees word boundaries.
    let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    for n in names {
        det.feed(n, false);
        det.feed(b" / ", false);
    }
    det.feed(b"", true);
    let g = det.guess(None, chardetng::Utf8Detection::Deny);
    let g = if g == encoding_rs::EUC_JP {
        SHIFT_JIS
    } else {
        g
    };
    if clean.contains(&g) {
        return g;
    }
    if clean.is_empty() {
        // nothing decodes every name (a damaged name or a mixed archive): the
        // detector's pick, as long as it is a CJK code page
        return if CANDIDATES.contains(&g) {
            g
        } else {
            SHIFT_JIS
        };
    }
    // The detector chose something outside the clean set (a Western code page for
    // short names): trust the clean decode instead, best by how much CJK it yields.
    // (reversed so that a tie keeps the earlier, more common code page)
    clean
        .into_iter()
        .rev()
        .max_by_key(|e| cjk_score(e, names))
        .unwrap_or(SHIFT_JIS)
}

/// How many decoded characters are kana, Hangul syllables or common CJK ideographs.
fn cjk_score(e: &'static Encoding, names: &[&[u8]]) -> usize {
    names
        .iter()
        .map(|n| {
            e.decode_without_bom_handling(n)
                .0
                .chars()
                .filter(|&c| {
                    matches!(c,
                        '\u{3040}'..='\u{30FF}'   // kana
                        | '\u{AC00}'..='\u{D7A3}' // Hangul syllables
                        | '\u{4E00}'..='\u{9FFF}' // ideographs
                    )
                })
                .count()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(e: &'static Encoding, s: &str) -> Vec<u8> {
        e.encode(s).0.into_owned()
    }

    #[test]
    fn japanese_names_in_cp932() {
        let a = enc(SHIFT_JIS, "星降る坂道 第01巻/001.jpg");
        let b = enc(SHIFT_JIS, "星降る坂道 第01巻/表紙.jpg");
        let out = decode_all(&[(&a, false), (&b, false), (b"readme.txt", false)]);
        assert_eq!(out[0], "星降る坂道 第01巻/001.jpg");
        assert_eq!(out[1], "星降る坂道 第01巻/表紙.jpg");
        assert_eq!(out[2], "readme.txt");
    }

    #[test]
    fn korean_names_in_cp949() {
        let a = enc(EUC_KR, "달빛 정원 1권/표지.jpg");
        let b = enc(EUC_KR, "달빛 정원 1권/002.jpg");
        let out = decode_all(&[(&a, false), (&b, false)]);
        assert_eq!(out, ["달빛 정원 1권/표지.jpg", "달빛 정원 1권/002.jpg"]);
    }

    #[test]
    fn utf8_without_the_flag_and_flagged_names() {
        let out = decode_all(&[
            ("夜の図書館/01.png".as_bytes(), false),
            ("책/01.png".as_bytes(), true),
        ]);
        assert_eq!(out, ["夜の図書館/01.png", "책/01.png"]);
    }
}
