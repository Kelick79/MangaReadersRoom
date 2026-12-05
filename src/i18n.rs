//! UI translations.
//!
//! One build carries every language (a few KB of text). English is the default and the
//! fallback for any missing string. The OS language is used unless the user picks one.
//!
//! Translation files live in `locales/<code>.txt` as `key = value` lines so that anyone
//! can fix a translation without touching Rust code.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lang {
    pub code: &'static str,
    /// The language's own name, shown in the picker.
    pub native: &'static str,
    source: &'static str,
}

pub const LANGS: &[Lang] = &[
    Lang {
        code: "en",
        native: "English",
        source: include_str!("../locales/en.txt"),
    },
    Lang {
        code: "ko",
        native: "한국어",
        source: include_str!("../locales/ko.txt"),
    },
    Lang {
        code: "ja",
        native: "日本語",
        source: include_str!("../locales/ja.txt"),
    },
    Lang {
        code: "zh-Hans",
        native: "简体中文",
        source: include_str!("../locales/zh-Hans.txt"),
    },
    Lang {
        code: "zh-Hant",
        native: "繁體中文",
        source: include_str!("../locales/zh-Hant.txt"),
    },
    Lang {
        code: "es",
        native: "Español",
        source: include_str!("../locales/es.txt"),
    },
    Lang {
        code: "pt-BR",
        native: "Português (Brasil)",
        source: include_str!("../locales/pt-BR.txt"),
    },
    Lang {
        code: "fr",
        native: "Français",
        source: include_str!("../locales/fr.txt"),
    },
    Lang {
        code: "de",
        native: "Deutsch",
        source: include_str!("../locales/de.txt"),
    },
    Lang {
        code: "ru",
        native: "Русский",
        source: include_str!("../locales/ru.txt"),
    },
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

fn tables() -> &'static Vec<HashMap<&'static str, String>> {
    static T: OnceLock<Vec<HashMap<&'static str, String>>> = OnceLock::new();
    T.get_or_init(|| LANGS.iter().map(|l| parse(l.source)).collect())
}

fn parse(src: &'static str) -> HashMap<&'static str, String> {
    src.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once(" = ").or_else(|| l.split_once('=')))
        .map(|(k, v)| (k.trim(), v.trim().replace("\\n", "\n")))
        .collect()
}

/// Map an OS locale such as "ko-KR", "zh-TW", "zh-Hans-CN" or "pt_PT" to a supported language.
pub fn match_locale(locale: &str) -> usize {
    let l = locale.replace('_', "-").to_ascii_lowercase();
    let primary = l.split('-').next().unwrap_or("");
    let find = |code: &str| LANGS.iter().position(|x| x.code == code);
    let pick = match primary {
        "zh" => {
            let trad = l.contains("hant") || ["-tw", "-hk", "-mo"].iter().any(|r| l.contains(r));
            find(if trad { "zh-Hant" } else { "zh-Hans" })
        }
        "pt" => find("pt-BR"),
        p => LANGS.iter().position(|x| x.code == p),
    };
    pick.unwrap_or(0)
}

pub fn system_lang() -> usize {
    sys_locale::get_locale()
        .map(|l| match_locale(&l))
        .unwrap_or(0)
}

/// `code`: a language code chosen by the user, or `None` to follow the OS.
pub fn set_language(code: Option<&str>) {
    let idx = code
        .and_then(|c| LANGS.iter().position(|l| l.code == c))
        .unwrap_or_else(system_lang);
    CURRENT.store(idx, Ordering::Relaxed);
}

pub fn current() -> &'static Lang {
    &LANGS[CURRENT.load(Ordering::Relaxed)]
}

/// Translate `key` in the current language, falling back to English, then to the key.
pub fn t(key: &'static str) -> &'static str {
    let t = tables();
    t[CURRENT.load(Ordering::Relaxed)]
        .get(key)
        .or_else(|| t[0].get(key))
        .map(String::as_str)
        .unwrap_or(key)
}

/// Translate and fill `{0}`, `{1}`, … placeholders.
pub fn tf(key: &'static str, args: &[&str]) -> String {
    let mut s = t(key).to_string();
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), a);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_key_and_placeholder() {
        let t = tables();
        let en = &t[0];
        for (lang, table) in LANGS.iter().zip(t) {
            for (k, v) in en {
                let tv = table
                    .get(k)
                    .unwrap_or_else(|| panic!("{}: missing {k}", lang.code));
                for i in 0..4 {
                    let ph = format!("{{{i}}}");
                    assert_eq!(
                        v.contains(&ph),
                        tv.contains(&ph),
                        "{}: placeholder {ph} in {k}",
                        lang.code
                    );
                }
            }
            for k in table.keys() {
                assert!(en.contains_key(k), "{}: unknown key {k}", lang.code);
            }
        }
    }

    #[test]
    fn locale_matching() {
        let code = |l| LANGS[match_locale(l)].code;
        assert_eq!(code("ko-KR"), "ko");
        assert_eq!(code("ja_JP"), "ja");
        assert_eq!(code("zh-CN"), "zh-Hans");
        assert_eq!(code("zh-TW"), "zh-Hant");
        assert_eq!(code("zh-Hant-HK"), "zh-Hant");
        assert_eq!(code("pt-PT"), "pt-BR");
        assert_eq!(code("de-AT"), "de");
        assert_eq!(code("it-IT"), "en");
        assert_eq!(code(""), "en");
    }

    #[test]
    fn fallback_and_format() {
        set_language(Some("ko"));
        assert_eq!(t("menu.language"), "언어");
        assert_eq!(tf("err.no_images", &["x"]), "이미지가 없습니다: x");
        assert_eq!(t("no.such.key"), "no.such.key");
        set_language(Some("en"));
    }
}
