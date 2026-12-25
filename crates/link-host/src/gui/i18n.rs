//! The texts of the window in Korean, English and Chinese.
//!
//! The Korean text is written where it is shown, and is the key of its translations: `t("저장")`, or
//! `tf!("{count}개 파일을 보냈습니다.", count = n)` for a text with values in it.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use super::texts::TEXTS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Korean,
    English,
    Chinese,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::Korean, Self::English, Self::Chinese];

    pub fn code(self) -> &'static str {
        match self {
            Self::Korean => "ko",
            Self::English => "en",
            Self::Chinese => "zh",
        }
    }

    pub fn own_name(self) -> &'static str {
        match self {
            Self::Korean => "한국어",
            Self::English => "English",
            Self::Chinese => "中文",
        }
    }

    /// Understands "ko", "ko-KR", "zh_CN.UTF-8" and the like.
    fn from_locale(locale: &str) -> Option<Self> {
        let language = locale.split(['-', '_', '.']).next()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|l| l.code() == language)
    }
}

/// The language of the only window: an index into [`Language::ALL`].
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The languages that the user wants for texts, the best one first.
#[cfg(target_os = "linux")]
fn wanted_locales() -> impl Iterator<Item = String> {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .flat_map(|list| list.split(':').map(str::to_string).collect::<Vec<_>>())
}
#[cfg(not(target_os = "linux"))]
use sys_locale::get_locales as wanted_locales;

/// Uses the language with this code, or else the first one that the system asks for.
pub fn choose(code: Option<&str>) {
    let language = code
        .and_then(Language::from_locale)
        .or_else(|| wanted_locales().find_map(|l| Language::from_locale(&l)))
        .unwrap_or(Language::English);
    CURRENT.store(language as u8, Ordering::Relaxed);
}

pub fn current() -> Language {
    Language::ALL[CURRENT.load(Ordering::Relaxed) as usize]
}

fn pick(entry: &[&'static str; 3], language: Language) -> &'static str {
    entry[language as usize]
}

/// The text in the current language.
pub fn t(korean: &'static str) -> &'static str {
    static BY_KOREAN: OnceLock<HashMap<&str, &[&str; 3]>> = OnceLock::new();
    let language = current();
    if language == Language::Korean {
        return korean;
    }
    let texts = BY_KOREAN.get_or_init(|| TEXTS.iter().map(|e| (e[0], e)).collect());
    texts.get(korean).map_or(korean, |e| pick(e, language))
}

/// Marks a text that is translated where it is used.
pub const fn key(korean: &'static str) -> &'static str {
    korean
}

/// Translates an English text of another crate. One that is not known stays as it is. Of several
/// entries with the same English text, the last one counts.
pub fn from_english(english: &str) -> &str {
    static BY_ENGLISH: OnceLock<HashMap<&str, &[&str; 3]>> = OnceLock::new();
    let texts = BY_ENGLISH.get_or_init(|| TEXTS.iter().map(|e| (e[1], e)).collect());
    texts.get(english).map_or(english, |e| pick(e, current()))
}

/// Replaces each `{name}` in `text` by the value of that name.
pub fn fill(text: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut filled = String::with_capacity(text.len() + 32);
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let Some(length) = rest[start..].find('}') else {
            break;
        };
        let name = &rest[start + 1..start + length];
        filled.push_str(&rest[..start]);
        match values.iter().find(|(n, _)| *n == name) {
            Some((_, value)) => filled.push_str(&value.to_string()),
            None => filled.push_str(&rest[start..=start + length]),
        }
        rest = &rest[start + length + 1..];
    }
    filled.push_str(rest);
    filled
}

/// A translated text with values: `tf!("{name}에 연결하는 중", name = host)`.
macro_rules! tf {
    ($korean:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::gui::i18n::fill(
            $crate::gui::i18n::t($korean),
            &[$((stringify!($name), &$value as &dyn std::fmt::Display)),+],
        )
    };
}
pub(crate) use tf;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn has_korean(text: &str) -> bool {
        text.chars().any(|c| ('가'..='힣').contains(&c))
    }

    fn placeholders(text: &str) -> BTreeSet<&str> {
        text.split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}'))
            .map(|(name, _)| name)
            .collect()
    }

    /// The string literals of a source file, each with the code in front of it. Comments and the
    /// tests at the end of the file do not count.
    fn literals(source: &str) -> Vec<(String, String)> {
        let source = source
            .split_once("\n#[cfg(test)]\nmod tests")
            .map_or(source, |(code, _)| code);
        let mut found = Vec::new();
        let mut before = String::new();
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '/' if chars.peek() == Some(&'/') => {
                    for c in chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                '\'' => {
                    // A character such as '"' or '\''. Anything else is a lifetime.
                    let rest: String = chars.clone().take(3).collect();
                    let length = if rest.starts_with('\\') {
                        3
                    } else if rest.chars().nth(1) == Some('\'') {
                        2
                    } else {
                        0
                    };
                    for _ in 0..length {
                        chars.next();
                    }
                    before.push('\'');
                }
                '"' => {
                    let mut text = String::new();
                    while let Some(c) = chars.next() {
                        match c {
                            '"' => break,
                            '\\' => match chars.next() {
                                Some('\n') => {
                                    while chars.peek().is_some_and(|c| c.is_whitespace()) {
                                        chars.next();
                                    }
                                }
                                Some('n') => text.push('\n'),
                                Some(c) => text.push(c),
                                None => {}
                            },
                            c => text.push(c),
                        }
                    }
                    let near = before.trim_end();
                    let start = near.char_indices().rev().nth(7).map_or(0, |(i, _)| i);
                    found.push((near[start..].to_string(), text));
                    before.push('"');
                }
                c => before.push(c),
            }
        }
        found
    }

    #[test]
    fn every_text_is_translated_and_every_translation_is_used() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gui");
        let mut used = BTreeSet::new();
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name == "texts.rs" || name == "i18n.rs" {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for (before, text) in literals(&source.replace("\r\n", "\n")) {
                // The whole name counts: `hint_text(` is not `t(`.
                let is_key = ["t(", "tf!(", "key("].iter().any(|k| {
                    before
                        .strip_suffix(k)
                        .is_some_and(|b| !b.ends_with(|c: char| c.is_alphanumeric() || c == '_'))
                });
                assert!(
                    is_key || !has_korean(&text),
                    "{name}: {text:?} is not translated"
                );
                if has_korean(&text) {
                    used.insert(text);
                }
            }
        }
        let known: BTreeSet<String> = TEXTS.iter().map(|e| e[0].to_string()).collect();
        assert_eq!(known.len(), TEXTS.len(), "a text is listed twice");
        let missing: Vec<_> = used.difference(&known).collect();
        assert!(missing.is_empty(), "no translation of {missing:#?}");
        // Those of the system check are found by their English text.
        let system_check: String = ["linux/mod.rs", "macos/mod.rs", "windows/mod.rs", "lib.rs"]
            .iter()
            .map(|file| std::fs::read_to_string(format!("../link-capture/src/{file}")).unwrap())
            .collect();
        let unused: Vec<_> = TEXTS
            .iter()
            .filter(|e| !used.contains(e[0]) && !system_check.contains(e[1]))
            .map(|e| e[0])
            .collect();
        assert!(unused.is_empty(), "nothing shows {unused:#?}");
    }

    #[test]
    fn translations_keep_the_values_and_are_in_their_language() {
        for [korean, english, chinese] in TEXTS {
            for other in [english, chinese] {
                assert_eq!(placeholders(korean), placeholders(other), "{korean}");
                assert!(!has_korean(other) || korean == other, "{other}");
                assert!(!other.trim().is_empty(), "{korean}");
            }
        }
    }

    #[test]
    fn the_system_check_of_this_computer_is_translated() {
        let found = link_capture::diagnose_system();
        for text in found.checks.iter().map(|(l, _, _)| l).chain(&found.hints) {
            assert!(
                TEXTS.iter().any(|e| e[1] == text),
                "{text:?} is not translated"
            );
        }
    }

    #[test]
    fn values_go_to_their_names() {
        let text = fill("{b}, {a}{a} {c} {", &[("a", &1), ("b", &"{a}")]);
        assert_eq!(text, "{a}, 11 {c} {");
    }

    #[test]
    fn locales_are_understood() {
        assert_eq!(Language::from_locale("ko-KR"), Some(Language::Korean));
        assert_eq!(
            Language::from_locale("zh_TW.UTF-8"),
            Some(Language::Chinese)
        );
        assert_eq!(Language::from_locale("EN"), Some(Language::English));
        assert_eq!(Language::from_locale("de-DE"), None);
        assert_eq!(Language::from_locale("C"), None);
    }
}
