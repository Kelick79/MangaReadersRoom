//! Text novels: encoding detection, paragraph split, chapter detection.
//!
//! Korean and Japanese `.txt` files are very often not UTF-8 (CP949 / EUC-KR,
//! Shift-JIS), so we detect the encoding instead of assuming it.

use encoding_rs::Encoding;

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
    let guess = |part: &[u8]| {
        let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
        det.feed(part, true);
        det.guess(None, chardetng::Utf8Detection::Allow)
    };
    let start = bytes.iter().position(|b| !b.is_ascii()).unwrap_or(0);
    let sample = &bytes[start..bytes.len().min(start + SAMPLE)];
    let mut enc = guess(sample);
    let (mut text, _, broken) = enc.decode(bytes);
    if broken && sample.len() < bytes.len() {
        let whole = guess(bytes);
        if whole != enc {
            enc = whole;
            text = enc.decode(bytes).0;
        }
    }
    (text.into_owned(), enc.name())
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
        let (text, encoding) = decode(bytes);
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
