//! Reading series names and volume numbers out of messy file and folder names.
//!
//! Collections gathered from many places name things every possible way:
//! "Title 07", "Title v07", "Title 7권 완결", "[Author] Title 第7巻", "Title 8.5권",
//! "Title 1-2권", "Title 5 - Subtitle", "Title 3권 일러스트", or just "003" inside a
//! folder named "Title 1~201화". The rules here are deliberately plain string rules
//! (no guessing from contents) and are measured against real collections in tests.

/// Words that may follow a volume number without being part of the title.
const TAIL_WORDS: &[&str] = &[
    "일러스트",
    "illust",
    "illustration",
    "완결",
    "完",
    "完結",
    "end",
    "fin",
    "final",
    "上",
    "中",
    "下",
    "상",
    "중",
    "하",
    "전편",
    "후편",
    "전",
    "후",
    "외전",
    "번외",
    "특별편",
    "합본",
    "단편",
    "개정판",
    "신장판",
    "애장판",
    "완전판",
    "포함",
];

/// Units written right after a volume number.
const UNITS: &[&str] = &[
    "권", "巻", "卷", "화", "話", "话", "편", "부", "集", "册", "冊", "장", "章",
];

/// Markers written right before a volume number.
const PREFIXES: &[&str] = &[
    "volume", "vol", "v", "第", "제", "#", "-", "～", "~", "ep", "ch", "chapter", "no",
];

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}

fn digit_value(c: char) -> char {
    if c.is_ascii_digit() {
        c
    } else {
        char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or('0')
    }
}

/// Remove bracketed tags: "[Author] Title (2019) 【完】" -> "Title". An unmatched closing
/// bracket drops everything before it ("Author] Title" -> "Title").
pub fn strip_brackets(s: &str) -> String {
    let s = match s.rfind([']', '】']) {
        Some(i) if !s[..i].contains(['[', '【']) => {
            &s[i + s[i..].chars().next().unwrap().len_utf8()..]
        }
        _ => s,
    };
    let mut out = String::new();
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '[' | '(' | '【' | '（' | '{' => depth += 1,
            ']' | ')' | '】' | '）' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// A key that ignores case, spacing and punctuation, so "나는친구가적다" and
/// "나는 친구가 적다" or "Re:Zero" and "Re：ZERO" land together.
pub fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn tidy(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, '-' | '~' | '～' | '_' | '+' | ',' | '.' | ':' | '·')
        })
        .to_string()
}

/// Is `rest` (what follows a volume number and its unit) ignorable: nothing, tail words,
/// or a subtitle after " - " / "+"?
fn tail_ok(rest: &str) -> bool {
    let r = rest.trim();
    if r.is_empty() || r.starts_with(['-', '+', '~', '～', ':']) {
        return true;
    }
    r.split(|c: char| c.is_whitespace() || matches!(c, ',' | '+' | '&' | '/'))
        .filter(|w| !w.is_empty())
        .all(|w| {
            let w = w.to_lowercase();
            TAIL_WORDS.iter().any(|t| w == *t)
        })
}

/// Split a book name into (series as written, volume). The volume is `None` when the name
/// carries no volume number; the series is empty when the name is only a number ("003권").
pub fn split(title: &str) -> (String, Option<u32>) {
    let t = strip_brackets(title);
    // "_" and "." separate words, except a dot between digits ("8.5권")
    let chars: Vec<char> = t.chars().collect();
    let t: String = chars
        .iter()
        .enumerate()
        .map(|(i, &c)| match c {
            '_' => ' ',
            '.' if !(i > 0
                && is_digit(chars[i - 1])
                && chars.get(i + 1).is_some_and(|&n| is_digit(n))) =>
            {
                ' '
            }
            _ => c,
        })
        .collect();
    let chars: Vec<char> = t.trim().chars().collect();

    // Try digit runs from the right; the first one whose tail is ignorable is the volume.
    let mut end = chars.len();
    while let Some(e) = chars[..end].iter().rposition(|&c| is_digit(c)) {
        let mut start = e;
        while start > 0 && is_digit(chars[start - 1]) {
            start -= 1;
        }
        let after: String = chars[e + 1..].iter().collect();
        let after_trim = after.trim_start();
        let unit = UNITS.iter().find(|u| after_trim.starts_with(*u));
        let rest = match unit {
            Some(u) => &after_trim[u.len()..],
            None => after_trim,
        };
        // a number glued to letters ("x2", "4th") is part of the title
        let glued_after = unit.is_none()
            && after
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            && !rest.is_empty();
        // "Novels2", "Z3" keep their number, unless the word is a marker like "v" or "vol"
        let glued_before = start > 0 && chars[start - 1].is_ascii_alphabetic() && {
            let mut w = start;
            while w > 0 && chars[w - 1].is_ascii_alphabetic() {
                w -= 1;
            }
            let word: String = chars[w..start].iter().collect::<String>().to_lowercase();
            !PREFIXES.contains(&word.as_str())
        };
        // "마리미떼 10부 레이니블루": a number with a unit may be followed by a subtitle
        let unit_with_subtitle = unit.is_some()
            && start > 0
            && !chars[..start].iter().collect::<String>().trim().is_empty()
            && rest.starts_with(char::is_whitespace);
        if !glued_after && !glued_before && (tail_ok(rest) || unit_with_subtitle) {
            let digits: String = chars[start..=e].iter().map(|&c| digit_value(c)).collect();
            let mut vol = digits.parse::<u32>().ok().filter(|&v| v < 100_000);
            let mut head_end = start;
            // "8.5권": the volume is 8 (the half volume sorts after it by title)
            if head_end >= 2 && chars[head_end - 1] == '.' && is_digit(chars[head_end - 2]) {
                let mut s = head_end - 1;
                while s > 0 && is_digit(chars[s - 1]) {
                    s -= 1;
                }
                let whole: String = chars[s..head_end - 1]
                    .iter()
                    .map(|&c| digit_value(c))
                    .collect();
                vol = whole.parse().ok();
                head_end = s;
            }
            // "1-2권", "1~6권", "30~31": a range starts at its first number
            {
                let mut h = head_end;
                // skip a unit before the dash: "358화~368화"
                let head_str: String = chars[..h].iter().collect();
                let trimmed = head_str.trim_end();
                if trimmed.ends_with(['-', '~', '～']) {
                    let before = trimmed
                        [..trimmed.len() - trimmed.chars().last().unwrap().len_utf8()]
                        .trim_end();
                    let before = UNITS
                        .iter()
                        .find_map(|u| before.strip_suffix(u))
                        .unwrap_or(before);
                    let bchars: Vec<char> = before.chars().collect();
                    if bchars.last().is_some_and(|&c| is_digit(c)) {
                        let mut s = bchars.len();
                        while s > 0 && is_digit(bchars[s - 1]) {
                            s -= 1;
                        }
                        let first: String = bchars[s..].iter().map(|&c| digit_value(c)).collect();
                        vol = first.parse().ok();
                        h = s;
                        head_end = h;
                    }
                }
            }
            let mut head: String = chars[..head_end].iter().collect();
            loop {
                let h = head.trim_end();
                let lower = h.to_lowercase();
                let cut = PREFIXES
                    .iter()
                    .find(|p| {
                        lower.ends_with(*p)
                            && (p.len() > 1
                                || !lower[..lower.len() - p.len()]
                                    .chars()
                                    .last()
                                    .is_some_and(|c| c.is_ascii_alphabetic()))
                    })
                    .map(|p| h.len() - p.len());
                match cut {
                    Some(n) if n < h.len() => head = h[..n].to_string(),
                    _ => break,
                }
            }
            let series = tidy(&head);
            return (series, vol);
        }
        end = start;
    }
    // "가스라기 - 상 / 중 / 하", "Title 上": parts without a number
    let tt = tidy(&t);
    for (marks, v) in [
        (["상", "上", "전편"], 1),
        (["중", "中", "중편"], 2),
        (["하", "下", "후편"], 3),
    ] {
        for m in marks {
            if let Some(head) = tt.strip_suffix(m)
                && head.ends_with([' ', '-', '_'])
                && !tidy(head).is_empty()
            {
                return (tidy(head), Some(v));
            }
        }
    }
    (tt, None)
}

/// A volume number written first: "01. Title - Subtitle", "27 Subtitle", "03_Title".
/// Returns the number and the text after it. Only 1 to 3 digits, so "2001 space" stays a
/// title.
pub fn leading_number(title: &str) -> Option<(u32, String)> {
    let t = strip_brackets(title);
    let t = t.trim_start();
    let digits: String = t.chars().take_while(|&c| is_digit(c)).collect();
    let n = digits.chars().count();
    if n == 0 || n > 3 {
        return None;
    }
    let mut rest = &t[digits.len()..];
    // "1권 오늘부터…": a unit may sit between the number and the text
    if let Some(u) = UNITS.iter().find(|u| rest.starts_with(*u))
        && rest[u.len()..].starts_with(' ')
    {
        rest = &rest[u.len()..];
    }
    let sep = rest.chars().next()?;
    if !matches!(sep, '.' | ' ' | '_' | '-') {
        return None;
    }
    let rest = rest.trim_start_matches(['.', ' ', '_', '-']);
    if rest.is_empty() {
        return None;
    }
    let v = digits
        .chars()
        .map(digit_value)
        .collect::<String>()
        .parse()
        .ok()?;
    Some((v, rest.replace('_', " ")))
}

/// The first number written after the series name: "테메레르 01 왕의 용" -> 1,
/// "풀 메탈 패닉! (03) 늑대" -> 3, "쓰르라미 울 적에 - 2.와타나가시" -> 2. For names whose
/// volume number is followed by a subtitle instead of sitting at the end.
pub fn number_after_series(title: &str, series: &str) -> Option<u32> {
    let key = compact(series);
    if key.chars().count() < 2 {
        return None;
    }
    let chars: Vec<char> = title
        .chars()
        .map(|c| {
            if "[]()【】（）{}".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut i = 0;
    while i < chars.len() {
        if is_digit(chars[i])
            && (i == 0
                || !chars[i - 1].is_alphanumeric()
                || is_digit(chars[i - 1]) == false && !chars[i - 1].is_alphabetic())
        {
            let mut j = i;
            while j < chars.len() && is_digit(chars[j]) {
                j += 1;
            }
            let before: String = chars[..i].iter().collect();
            let b = compact(&strip_brackets(&before));
            if j - i <= 4 && !b.is_empty() && (b.contains(&key) || key.contains(&b)) {
                return chars[i..j]
                    .iter()
                    .map(|&c| digit_value(c))
                    .collect::<String>()
                    .parse()
                    .ok();
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

/// The series a folder name stands for: "Title 1~201화, 번외 포함" -> "Title",
/// "킹덤 077" -> "킹덤", "pdf_헌터X헌터 신장판 01~38" -> "헌터X헌터 신장판",
/// "나는 친구가 적다 1~6권+일러스트" -> "나는 친구가 적다". Empty when nothing is left.
pub fn folder_series(name: &str) -> String {
    let mut s = strip_brackets(name);
    if let Some((_, rest)) = leading_number(&s) {
        s = rest;
    }
    for p in ["pdf_", "pdf ", "zip_", "txt_"] {
        if s.to_lowercase().starts_with(p) {
            s = s[p.len()..].to_string();
        }
    }
    for p in [" pdf", " zip", " txt"] {
        if s.to_lowercase().ends_with(p) {
            s.truncate(s.len() - p.len());
        }
    }
    // cut at the first number range or "+": "Title 1~201화", "Title 1-9 完", "Title 1~6권+일러스트"
    let chars: Vec<char> = s.chars().collect();
    let mut cut = chars.len();
    for i in 0..chars.len() {
        if chars[i] == '+' {
            cut = i;
            break;
        }
        if is_digit(chars[i]) && (i == 0 || !chars[i - 1].is_alphanumeric()) {
            let mut j = i;
            while j < chars.len() && is_digit(chars[j]) {
                j += 1;
            }
            let rest: String = chars[j..].iter().collect();
            let rest = rest.trim_start();
            let rest = UNITS
                .iter()
                .find_map(|u| rest.strip_prefix(u))
                .unwrap_or(rest)
                .trim_start();
            if rest.starts_with(['~', '-', '～']) {
                let r2 = rest[rest.chars().next().unwrap().len_utf8()..].trim_start();
                if r2.chars().next().is_some_and(is_digit) {
                    cut = i;
                    break;
                }
            }
        }
    }
    let s: String = chars[..cut].iter().collect();
    let (series, _) = split(&s);
    let series = tidy(&series);
    // a folder that only says what it holds ("pdf", "완결", "1권") names no series
    if compact(&series).chars().count() < 2 || tail_ok(&series) {
        return String::new();
    }
    series
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_common_names() {
        let s = |t| split(t);
        assert_eq!(s("별빛 항로 07"), ("별빛 항로".into(), Some(7)));
        assert_eq!(s("별빛 항로 7권"), ("별빛 항로".into(), Some(7)));
        assert_eq!(s("[작가] 별빛 항로 v03"), ("별빛 항로".into(), Some(3)));
        assert_eq!(s("Star Route Vol.12"), ("Star Route".into(), Some(12)));
        assert_eq!(s("海の家 第２巻"), ("海の家".into(), Some(2)));
        assert_eq!(s("Title - 05화"), ("Title".into(), Some(5)));
        assert_eq!(s("Title_v01"), ("Title".into(), Some(1)));
        assert_eq!(s("달빛 서점"), ("달빛 서점".into(), None));
        assert_eq!(s("2001 space"), ("2001 space".into(), None));
    }

    #[test]
    fn splits_messy_tails() {
        let s = |t| split(t);
        assert_eq!(
            s("나는 친구가 적다 5 - 부제"),
            ("나는 친구가 적다".into(), Some(5))
        );
        assert_eq!(
            s("나는 친구가 적다 6권 上"),
            ("나는 친구가 적다".into(), Some(6))
        );
        assert_eq!(
            s("나는 친구가 적다 10권 완결"),
            ("나는 친구가 적다".into(), Some(10))
        );
        assert_eq!(
            s("나는 친구가 적다 1권 일러스트"),
            ("나는 친구가 적다".into(), Some(1))
        );
        assert_eq!(
            s("나는 친구가 적다 8.5권"),
            ("나는 친구가 적다".into(), Some(8))
        );
        assert_eq!(
            s("나는 친구가 적다 1-2권"),
            ("나는 친구가 적다".into(), Some(1))
        );
        assert_eq!(
            s("강식장갑 가이버 30~31"),
            ("강식장갑 가이버".into(), Some(30))
        );
        assert_eq!(
            s("베르세르크 358화~368화"),
            ("베르세르크".into(), Some(358))
        );
        assert_eq!(s("가스라기 - 하 [완결]"), ("가스라기".into(), Some(3)));
        assert_eq!(s("가스라기 - 상"), ("가스라기".into(), Some(1)));
        assert_eq!(s("15完"), ("".into(), Some(15)));
    }

    #[test]
    fn unit_then_subtitle() {
        assert_eq!(
            split("마리미떼 10부 레이니블루"),
            ("마리미떼".into(), Some(10))
        );
    }

    #[test]
    fn leading_numbers() {
        assert_eq!(
            leading_number("01. 마리아님이 보고 계셔-황장미혁명"),
            Some((1, "마리아님이 보고 계셔-황장미혁명".into()))
        );
        assert_eq!(
            leading_number("27 당신을 찾아서"),
            Some((27, "당신을 찾아서".into()))
        );
        assert_eq!(leading_number("2001 space"), None);
        assert_eq!(leading_number("13써클"), None);
    }

    #[test]
    fn numbers_before_subtitles() {
        assert_eq!(
            number_after_series("테메레르 01 왕의 용", "테메레르"),
            Some(1)
        );
        assert_eq!(
            number_after_series("풀 메탈 패닉! (03) 늑대", "풀 메탈 패닉"),
            Some(3)
        );
        assert_eq!(
            number_after_series("쓰르라미 울 적에 - 2.와타나가시", "쓰르라미 울 적에"),
            Some(2)
        );
        assert_eq!(number_after_series("13써클", "13써클"), None);
        assert_eq!(
            leading_number("1권 오늘부터 (마)가 붙는 자유업!").map(|x| x.0),
            Some(1)
        );
    }

    #[test]
    fn number_only_names_have_no_series() {
        assert_eq!(split("003권"), ("".into(), Some(3)));
        assert_eq!(split("003"), ("".into(), Some(3)));
        assert_eq!(split("Vol.2"), ("".into(), Some(2)));
    }

    #[test]
    fn folder_names() {
        let f = folder_series;
        assert_eq!(
            f("똥겜헌터, 갓겜에 도전하려하다 1~201화"),
            "똥겜헌터, 갓겜에 도전하려하다"
        );
        assert_eq!(
            f("유라기장의 유우나 1~202화, 번외, 특별편 포함"),
            "유라기장의 유우나"
        );
        assert_eq!(f("킹덤 077"), "킹덤");
        assert_eq!(f("pdf_헌터X헌터 신장판 01~38"), "헌터X헌터 신장판");
        assert_eq!(f("나는 친구가 적다 1~6권+일러스트"), "나는 친구가 적다");
        assert_eq!(f("[나오미 노빅]테메레르 1-9 完"), "테메레르");
        assert_eq!(
            f("오오쿠보 아츠시] 불꽃 소방대(염염의 소방대) 1~263화"),
            "불꽃 소방대"
        );
        assert_eq!(f("센고쿠 2부 천정기[미야시타 히데키] 01~15完"), "센고쿠");
        assert_eq!(f("_Novels2"), "Novels2");
        assert_eq!(f("1~6권"), "");
        assert_eq!(f("02 부기팝 VS 이미지네이터"), "부기팝 VS 이미지네이터");
        assert_eq!(f("완결"), "");
    }
}
