//! Text novels: encoding detection, paragraph split, chapter detection.
//!
//! Korean and Japanese `.txt` files are very often not UTF-8 (CP949 / EUC-KR,
//! Shift-JIS), so we detect the encoding instead of assuming it.

use encoding_rs::{BIG5, EUC_KR, Encoding, GBK, SHIFT_JIS};

/// Encodings the reader can pick by hand when the guess is wrong, by their
/// `encoding_rs` names.
pub const MANUAL: &[&str] = &[
    "UTF-8",
    "EUC-KR",
    "Shift_JIS",
    "GBK",
    "Big5",
    "UTF-16LE",
    "UTF-16BE",
    "windows-1252",
];

/// Legacy CJK code pages, most common first among this app's readers. (`EUC-KR` in
/// `encoding_rs` is the whole of CP949, the extended Hangul included.)
const CJK: &[&Encoding] = &[EUC_KR, SHIFT_JIS, GBK, BIG5];

/// Decode bytes of unknown encoding. Returns the text and the encoding's name.
pub fn decode(bytes: &[u8]) -> (String, &'static str) {
    // A BOM is authoritative (UTF-8, UTF-16LE/BE).
    if let Some((enc, bom_len)) = Encoding::for_bom(bytes) {
        let (text, _) = enc.decode_without_bom_handling(&bytes[bom_len..]);
        return (text.into_owned(), enc.name());
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_owned(), "UTF-8");
    }
    // Guessing reads every byte through a dozen candidate decoders, so a 5 MB novel
    // took half a second. A sample from where the text stops being plain ASCII says the
    // same; the whole file is only read when that guess leaves broken characters.
    const SAMPLE: usize = 128 * 1024;
    let start = bytes.iter().position(|b| !b.is_ascii()).unwrap_or(0);
    // End the sample at a line break: a sample cut through a two-byte character ends
    // in a broken one, and that alone made the detector give up on CP949 for any
    // novel longer than the sample. (A newline is never part of a CJK character;
    // other ASCII bytes can be a second byte in Shift-JIS, GBK, Big5 and CP949.)
    let mut end = bytes.len().min(start + SAMPLE);
    if end < bytes.len() {
        end = bytes[end..]
            .iter()
            .take(16 * 1024)
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| end + i + 1);
    }
    let sample = &bytes[start..end];
    let mut enc = detect(sample);
    let (mut text, broken) = enc.decode_without_bom_handling(bytes);
    // A few broken characters are the file's own (see `detect`); many mean the rest of
    // the file may say otherwise. Then guess from all of it, and switch only if that
    // decodes better.
    if broken && sample.len() < bytes.len() && replacements(&text) * 2000 > text.len() {
        let whole = detect(&bytes[start..]);
        if whole != enc {
            let (other, _) = whole.decode_without_bom_handling(bytes);
            if replacements(&other) < replacements(&text) {
                enc = whole;
                text = other;
            }
        }
    }
    (text.into_owned(), enc.name())
}

/// Decode with an encoding the reader picked (an `encoding_rs` name, see [`MANUAL`]).
/// `None` for a name it does not know.
pub fn decode_as(bytes: &[u8], name: &str) -> Option<(String, &'static str)> {
    let enc = Encoding::for_label(name.as_bytes())?;
    // a BOM still tells where the text starts; the reader's choice decides the rest
    let skip = match Encoding::for_bom(bytes) {
        Some((bom, len)) if bom == enc => len,
        _ => 0,
    };
    let (text, _) = enc.decode_without_bom_handling(&bytes[skip..]);
    Some((text.into_owned(), enc.name()))
}

fn replacements(s: &str) -> usize {
    s.matches('\u{FFFD}').count()
}

/// The detector's guess, with a second look when it lands on a Western code page.
///
/// The detector rules out an encoding at its first invalid byte sequence. Old Korean
/// and Japanese text files often have one: a character split by a BBS line wrap, a file
/// cut in the middle of one, a stray byte. Then CP949 was out and the text came up as
/// Latin-1 mojibake ("ÀÌ¿µµµ"). Windows-1252 decodes every byte, so nothing downstream
/// noticed. So when the guess is not a CJK code page, each CJK one is tried again: if it
/// decodes all but a handful of characters, the broken ones are dropped and the
/// detector is asked whether what is left reads as that language.
fn detect(sample: &[u8]) -> &'static Encoding {
    let guess = chardet(sample);
    if CJK.contains(&guess) || guess == encoding_rs::UTF_8 {
        return guess;
    }
    let high = sample.iter().filter(|b| !b.is_ascii()).count();
    if high < 64 {
        return guess;
    }
    let mut fallback: Option<(&'static Encoding, usize)> = None;
    for &enc in CJK {
        let (text, _) = enc.decode_without_bom_handling(sample);
        let bad = replacements(&text);
        let chars = text.chars().filter(|c| !c.is_ascii()).count();
        // at most one broken character in a hundred, as two-byte characters
        if bad == 0 || bad * 100 > chars {
            continue;
        }
        let cleaned = text.replace('\u{FFFD}', "");
        let (bytes, _, _) = enc.encode(&cleaned);
        let again = chardet(&bytes);
        // the detector reports CP949 as EUC-KR and may see Shift-JIS as EUC-JP
        if again == enc || (enc == SHIFT_JIS && again == encoding_rs::EUC_JP) {
            return enc;
        }
        if fallback.is_none_or(|(_, b)| bad < b) {
            fallback = Some((enc, bad));
        }
    }
    fallback.map_or(guess, |(e, _)| e)
}

fn chardet(bytes: &[u8]) -> &'static Encoding {
    let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    det.feed(bytes, true);
    det.guess(None, chardetng::Utf8Detection::Allow)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub para: usize,
    pub title: String,
}

pub struct TextDoc {
    pub encoding: &'static str,
    /// One entry per line of the file. Empty strings are blank lines (kept, but runs of
    /// blank lines are collapsed to one).
    pub paras: Vec<String>,
    /// `starts[i]` = byte offset of paragraph i in the joined text; used to store the
    /// reading position as one number that survives font/size/window changes.
    starts: Vec<usize>,
    pub chapters: Vec<Chapter>,
    total: usize,
}

impl TextDoc {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self::from_bytes_as(bytes, None)
    }

    /// Like [`from_bytes`](Self::from_bytes), in the encoding the reader picked, if any.
    pub fn from_bytes_as(bytes: &[u8], encoding: Option<&str>) -> Self {
        let (text, encoding) = encoding
            .and_then(|e| decode_as(bytes, e))
            .unwrap_or_else(|| decode(bytes));
        Self::from_text(&text, encoding)
    }

    pub fn from_text(text: &str, encoding: &'static str) -> Self {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut paras: Vec<String> = Vec::new();
        for line in text.split('\n') {
            let line = line.trim_end();
            if line.trim().is_empty() {
                if paras.last().is_some_and(|p| !p.is_empty()) {
                    paras.push(String::new());
                }
            } else {
                paras.push(line.to_string());
            }
        }
        while paras.last().is_some_and(|p| p.is_empty()) {
            paras.pop();
        }
        if paras.is_empty() {
            paras.push(String::new());
        }
        let mut starts = Vec::with_capacity(paras.len());
        let mut acc = 0;
        for p in &paras {
            starts.push(acc);
            acc += p.len() + 1;
        }
        let chapters = find_chapters(&paras);
        Self {
            encoding,
            paras,
            starts,
            chapters,
            total: acc,
        }
    }

    pub fn total_len(&self) -> usize {
        self.total
    }

    /// (paragraph, byte offset inside it) -> global offset
    pub fn to_offset(&self, para: usize, byte: usize) -> usize {
        self.starts.get(para).copied().unwrap_or(self.total) + byte
    }

    /// global offset -> (paragraph, byte offset snapped to a char boundary)
    pub fn from_offset(&self, offset: usize) -> (usize, usize) {
        let para = match self.starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let p = &self.paras[para];
        let mut b = (offset - self.starts[para]).min(p.len());
        while !p.is_char_boundary(b) {
            b -= 1;
        }
        (para, b)
    }

    pub fn is_chapter(&self, para: usize) -> bool {
        self.chapters
            .binary_search_by_key(&para, |c| c.para)
            .is_ok()
    }

    /// The chapter containing paragraph `para`, if any.
    pub fn chapter_at(&self, para: usize) -> Option<&Chapter> {
        let i = self.chapters.partition_point(|c| c.para <= para);
        i.checked_sub(1).map(|i| &self.chapters[i])
    }
}

const NUM_CHARS: &str = "0123456789０１２３４５６７８９一二三四五六七八九十百千零〇壱弐参";

fn strip_number(s: &str) -> Option<&str> {
    let end = s
        .char_indices()
        .find(|(_, c)| !NUM_CHARS.contains(*c))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    (end > 0).then(|| &s[end..])
}

/// Heuristic: short line that looks like "제3장 …", "12화", "第一章", "프롤로그",
/// "Chapter 4", "外伝" …
/// Chapter headings, minus a table of contents: three or more heading-like lines in a
/// row with no text between them are a list of chapters ("차례"), not the chapters.
fn find_chapters(paras: &[String]) -> Vec<Chapter> {
    let heads: Vec<usize> = paras
        .iter()
        .enumerate()
        .filter(|(_, p)| is_chapter_title(p))
        .map(|(i, _)| i)
        .collect();
    let mut keep = vec![true; heads.len()];
    let mut i = 0;
    while i < heads.len() {
        let mut j = i;
        while j + 1 < heads.len() && heads[j + 1] == heads[j] + 1 {
            j += 1;
        }
        if j - i + 1 >= 3 {
            keep[i..=j].iter_mut().for_each(|k| *k = false);
        }
        i = j + 1;
    }
    heads
        .into_iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(i, _)| Chapter {
            para: i,
            title: paras[i].trim().to_string(),
        })
        .collect()
}

pub fn is_chapter_title(line: &str) -> bool {
    let s = line.trim();
    let s = s
        .trim_start_matches([
            '#', '=', '-', '*', '[', '【', '<', '《', '〈', '「', ' ', '　',
        ])
        .trim();
    if s.is_empty() || s.chars().count() > 40 {
        return false;
    }
    const WORDS: &[&str] = &[
        "프롤로그",
        "에필로그",
        "외전",
        "서장",
        "종장",
        "序章",
        "終章",
        "外伝",
        "番外",
        "プロローグ",
        "エピローグ",
        "あとがき",
        "작가 후기",
        "후기",
    ];
    if WORDS.iter().any(|w| s.starts_with(w)) {
        return true;
    }
    let lower = s.to_lowercase();
    for w in [
        "chapter",
        "prologue",
        "epilogue",
        "episode",
        "capítulo",
        "prólogo",
        "epílogo",
        "chapitre",
        "épilogue",
        "kapitel",
        "prolog",
        "epilog",
        "глава",
        "пролог",
        "эпилог",
        "序幕",
        "楔子",
        "尾声",
        "尾聲",
    ] {
        if lower.starts_with(w) {
            return true;
        }
    }
    const UNITS: [char; 12] = [
        '장', '화', '부', '편', '권', '章', '話', '節', '回', '节', '卷', '话',
    ];
    // 제N장 / 第N章
    for prefix in ["제", "第"] {
        if let Some(rest) = s.strip_prefix(prefix)
            && let Some(after) = strip_number(rest.trim_start())
        {
            return after.trim_start().starts_with(UNITS);
        }
    }
    // N화 / N장 / N話 (but not "3장의 종이를…" in prose: require the line to be short)
    if let Some(after) = strip_number(s) {
        let after = after.trim_start();
        return after.starts_with(UNITS) && s.chars().count() <= 25;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_cp949_korean() {
        let src = "제1장 시작\n그날 밤, 비가 내렸다. 우리는 아무 말도 하지 않았다.\n".repeat(20);
        let (bytes, _, _) = encoding_rs::EUC_KR.encode(&src);
        let (text, enc) = decode(&bytes);
        assert_eq!(enc, "EUC-KR");
        assert_eq!(text, src);
    }

    #[test]
    fn detects_shift_jis() {
        let src = "第一章\n吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。\n"
            .repeat(20);
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(&src);
        let (text, enc) = decode(&bytes);
        assert_eq!(enc, "Shift_JIS");
        assert_eq!(text, src);
    }

    #[test]
    fn utf16_bom_and_utf8() {
        let mut b = vec![0xFF, 0xFE];
        for u in "안녕".encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode(&b), ("안녕".to_string(), "UTF-16LE"));
        assert_eq!(decode("héllo".as_bytes()).1, "UTF-8");
    }

    #[test]
    fn a_long_novel_is_guessed_from_a_sample() {
        // plain ASCII first (a long licence header), Korean far beyond the sample
        let body = "그날 밤, 하늘에는 별이 가득했다. 소년은 말없이 걷고 있었다.\r\n".repeat(8000);
        let text = format!("{}{body}", "chapter list\r\n".repeat(30_000));
        let (cp949, _, _) = encoding_rs::EUC_KR.encode(&text);
        assert!(cp949.len() > 512 * 1024);
        let (back, enc) = decode(&cp949);
        assert_eq!(enc, "EUC-KR");
        assert_eq!(back, text);
        let line = "その夜、空には星が満ちていた。少年は黙って歩いていた。\r\n".repeat(8000);
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode(&line);
        let (back, enc) = decode(&sjis);
        assert_eq!(enc, "Shift_JIS");
        assert_eq!(back, line);
    }

    /// A Korean novel the way old BBS captures come: mostly fine, a few characters broken.
    fn cp949_novel(repeat: usize) -> (String, Vec<u8>) {
        let src = "#4670 작가 (abc12 )\r\n[연재] 붉은 탑의 기사 3\r\n\r\n    그날 밤, 성벽 위로 \
                   바람이 불었다. 기사는 말없이 검을 닦았다. \"내일이면 끝나겠지.\" 소년이 물었다.\r\n"
            .repeat(repeat);
        let bytes = EUC_KR.encode(&src).0.into_owned();
        (src, bytes)
    }

    #[test]
    fn cp949_with_a_broken_character_is_still_korean() {
        let (src, bytes) = cp949_novel(40);
        // a character split by a line wrap
        let mut split = bytes.clone();
        let i = split.iter().position(|&b| b >= 0xB0).unwrap();
        split.insert(i + 1, b'\n');
        // a file cut in the middle of a character
        let mut cut = bytes.clone();
        cut.push(0xB0);
        for b in [split, cut] {
            assert_eq!(chardet(&b), encoding_rs::WINDOWS_1252); // what went wrong before
            let (text, enc) = decode(&b);
            assert_eq!(enc, "EUC-KR");
            assert!(text.contains("기사는 말없이 검을 닦았다"));
        }
        assert_eq!(decode(&bytes), (src, "EUC-KR"));
    }

    #[test]
    fn a_sample_never_ends_inside_a_character() {
        // Korean longer than the sample: the old sample was cut at exactly 128 KB, through
        // a two-byte character whenever that mark fell on its second byte.
        let (src, base) = cp949_novel(1200);
        let start = base.iter().position(|b| !b.is_ascii()).unwrap();
        let mark = start + 128 * 1024;
        // a few spaces after the first character move the mark onto a second byte
        let (src, bytes) = (0..8)
            .map(|k| {
                let mut b = base.clone();
                b.splice(start + 2..start + 2, std::iter::repeat_n(b' ', k));
                let mut s = src.clone();
                let at = s.char_indices().find(|(_, c)| !c.is_ascii()).unwrap().0;
                let at = at + s[at..].chars().next().unwrap().len_utf8();
                s.insert_str(at, &" ".repeat(k));
                (s, b)
            })
            .find(|(_, b)| {
                let run = b[..mark].iter().rev().take_while(|x| !x.is_ascii()).count();
                !b[mark].is_ascii() && run % 2 == 1
            })
            .unwrap();
        assert_eq!(chardet(&bytes[start..mark]), encoding_rs::WINDOWS_1252);
        assert_eq!(decode(&bytes), (src, "EUC-KR"));
    }

    #[test]
    fn shift_jis_with_a_broken_character_is_still_japanese() {
        let src =
            "第三章　夜明け\r\nその夜、城壁の上を風が吹いた。騎士は黙って剣を拭いていた。\r\n"
                .repeat(40);
        let mut bytes = SHIFT_JIS.encode(&src).0.into_owned();
        bytes.push(0x82); // cut after a lead byte
        let (text, enc) = decode(&bytes);
        assert_eq!(enc, "Shift_JIS");
        assert!(text.starts_with("第三章"));
    }

    #[test]
    fn western_text_stays_western() {
        let src = "Il était une fois, dans un château près de la forêt, une fée très âgée \
                   qui révait d'été. Ça commençait à la fenêtre où l'on voyait l'église.\r\n"
            .repeat(60);
        let bytes = encoding_rs::WINDOWS_1252.encode(&src).0.into_owned();
        assert_eq!(decode(&bytes), (src, "windows-1252"));
        let src = "Жил-был старик со своею старухой у самого синего моря; они жили в ветхой \
                   землянке ровно тридцать лет и три года.\r\n"
            .repeat(60);
        let bytes = encoding_rs::WINDOWS_1251.encode(&src).0.into_owned();
        assert_eq!(decode(&bytes), (src, "windows-1251"));
    }

    #[test]
    fn a_picked_encoding_wins() {
        let (src, bytes) = cp949_novel(5);
        assert_eq!(decode_as(&bytes, "EUC-KR").unwrap(), (src, "EUC-KR"));
        assert_eq!(decode_as(&bytes, "windows-1252").unwrap().1, "windows-1252");
        assert!(decode_as(&bytes, "nonsense").is_none());
        let d = TextDoc::from_bytes_as(&bytes, Some("EUC-KR"));
        assert_eq!(d.encoding, "EUC-KR");
        for name in MANUAL {
            assert!(decode_as(b"abc", name).is_some(), "{name}");
        }
    }

    #[test]
    fn paragraphs_and_offsets() {
        let d = TextDoc::from_text("a\r\n\r\n\r\nbb\n가나\n\n", "UTF-8");
        assert_eq!(d.paras, ["a", "", "bb", "가나"]);
        let off = d.to_offset(3, 3); // after '가'
        assert_eq!(d.from_offset(off), (3, 3));
        assert_eq!(d.from_offset(off + 1), (3, 3)); // snapped to char boundary
        assert_eq!(d.from_offset(0), (0, 0));
    }

    #[test]
    fn chapter_heuristics() {
        for yes in [
            "제1장 시작",
            "제 12 화",
            "第一章　始まり",
            "12화",
            "프롤로그",
            "Chapter 3",
            "【외전】 그 후",
            "# 3화 - 재회",
        ] {
            assert!(is_chapter_title(yes), "{yes}");
        }
        for no in [
            "그는 3장의 종이를 꺼내 책상 위에 올려 두고 한참을 바라보았다.",
            "제가 갈게요",
            "2024년 여름",
            "",
        ] {
            assert!(!is_chapter_title(no), "{no}");
        }
        let d = TextDoc::from_text("서문\n제1장\n본문\n제2장\n본문", "UTF-8");
        assert_eq!(d.chapters.len(), 2);
        assert_eq!(d.chapter_at(2).unwrap().title, "제1장");
        assert!(d.chapter_at(0).is_none());
    }

    #[test]
    fn table_of_contents_is_not_chapters() {
        let d = TextDoc::from_text(
            "차례\n제 1장 시작\n제 2장 여행\n제 3장 귀환\n\n책 제목 - 상\n제 1장 시작\n본문\n제 2장 여행\n본문",
            "UTF-8",
        );
        let titles: Vec<usize> = d.chapters.iter().map(|c| c.para).collect();
        assert_eq!(titles, vec![6, 8]);
        // a part heading right above a chapter heading still counts as both
        let d = TextDoc::from_text("제1부\n제1장\n본문\n제2장\n본문", "UTF-8");
        assert_eq!(d.chapters.len(), 3);
    }
}
