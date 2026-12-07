//! Rules: turn a series name as the files spell it into a search query, and tell which
//! language the book is in from the letters of its name.

use crate::naming;

/// The book's language, judged from the script of its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Lang {
    Korean,
    Japanese,
    Chinese,
    Latin,
}

impl Lang {
    pub fn of(s: &str) -> Lang {
        let (mut hangul, mut kana, mut han, mut latin) = (0, 0, 0, 0);
        for c in s.chars() {
            match c as u32 {
                0xAC00..=0xD7A3 | 0x1100..=0x11FF | 0x3130..=0x318F => hangul += 1,
                0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => kana += 1,
                0x4E00..=0x9FFF | 0x3400..=0x4DBF => han += 1,
                _ if c.is_ascii_alphabetic() => latin += 1,
                _ => {}
            }
        }
        if hangul > 0 && hangul >= kana {
            Lang::Korean
        } else if kana > 0 {
            Lang::Japanese
        } else if han > 0 && han * 2 >= latin {
            // kanji only: most often a Japanese title in a manga library
            if han >= 1 && latin == 0 {
                Lang::Japanese
            } else {
                Lang::Chinese
            }
        } else {
            Lang::Latin
        }
    }
}

/// Words in a series name that describe the files, not the work.
const NOISE: &[&str] = &[
    "완결",
    "완",
    "完",
    "完結",
    "全巻",
    "전권",
    "e북",
    "ebook",
    "e-book",
    "고화질",
    "hq",
    "스캔",
    "scan",
    "번역",
    "한글",
    "자막",
    "complete",
    "completed",
    "raw",
    "digital",
    "컬러",
    "color",
    "colored",
    "단행본",
    "애장판",
    "완전판",
    "개정판",
    "신장판",
    "合本",
    "외전포함",
    "일반판",
    "합본",
    "pdf",
    "zip",
    "cbz",
    "txt",
    "epub",
    "jpg",
];

/// A search query from a series name: brackets, volume ranges ("1~37권", "1-201화"),
/// resolution and release words are dropped. Empty if nothing searchable is left.
pub fn clean(series: &str) -> String {
    let s = naming::strip_brackets(series);
    let mut words: Vec<String> = Vec::new();
    for w in s.split(|c: char| c.is_whitespace() || c == '_') {
        let lw = w.to_lowercase();
        let bare = lw.trim_matches(|c: char| !c.is_alphanumeric());
        if bare.is_empty() || NOISE.contains(&bare) {
            continue;
        }
        if is_count(bare) {
            continue;
        }
        words.push(w.to_string());
    }
    // "Title 01~37권" leaves "Title"; "Title - 부제" keeps both: the subtitle often is
    // part of the official name, and scoring copes with either
    let q = naming::tidy(&words.join(" "));
    if naming::compact(&q).is_empty() {
        String::new()
    } else {
        q
    }
}

/// "01~37권", "1-201화", "37권", "vol.3", "v01-12", "1080p", "2권까지", "외전"...
fn is_count(w: &str) -> bool {
    let units = [
        "권", "화", "부", "편", "巻", "話", "vol", "v", "ch", "p", "까지", "기", "시즌", "season",
    ];
    let mut rest = w;
    for u in ["vol.", "vol", "v.", "ch.", "ch", "season", "시즌", "v"] {
        if let Some(r) = rest.strip_prefix(u)
            && r.starts_with(|c: char| c.is_ascii_digit())
        {
            rest = r;
            break;
        }
    }
    if !rest.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    let tail: String = rest
        .chars()
        .skip_while(|c| c.is_ascii_digit() || matches!(c, '~' | '-' | '～' | '.' | '+' | ','))
        .collect();
    tail.is_empty() || units.iter().any(|u| tail.starts_with(u))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        assert_eq!(Lang::of("진격의 거인"), Lang::Korean);
        assert_eq!(Lang::of("進撃の巨人"), Lang::Japanese);
        assert_eq!(Lang::of("寄生獣"), Lang::Japanese);
        assert_eq!(Lang::of("Attack on Titan"), Lang::Latin);
        assert_eq!(Lang::of("레이디x바틀러"), Lang::Korean);
    }

    #[test]
    fn queries() {
        assert_eq!(clean("간츠 01~37권 (완) e북"), "간츠");
        assert_eq!(
            clean("똥겜헌터, 갓겜에 도전하려하다 1~201화"),
            "똥겜헌터, 갓겜에 도전하려하다"
        );
        assert_eq!(clean("[스캔] 몬스터 완전판 1-9권 완결"), "몬스터");
        assert_eq!(clean("Berserk v01-41 Digital"), "Berserk");
        assert_eq!(clean("드래곤볼 1080p"), "드래곤볼");
        assert_eq!(clean("H2"), "H2");
        assert_eq!(clean("20세기 소년"), "20세기 소년");
        assert_eq!(clean("001권"), "");
    }
}
