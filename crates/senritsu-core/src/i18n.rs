use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const LOCALE_TR: &str = include_str!("../../../assets/i18n/tr.json");
const LOCALE_EN: &str = include_str!("../../../assets/i18n/en.json");
const LOCALE_JA: &str = include_str!("../../../assets/i18n/ja.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    Turkish,
    English,
    Japanese,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::Turkish, Language::English, Language::Japanese];

    pub fn code(&self) -> &'static str {
        match self {
            Language::Turkish => "tr",
            Language::English => "en",
            Language::Japanese => "ja",
        }
    }

    pub fn native_name(&self) -> &'static str {
        match self {
            Language::Turkish => "Türkçe",
            Language::English => "English",
            Language::Japanese => "日本語",
        }
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.native_name())
    }
}

/// Instant-switching modular i18n dictionary engine with automatic English fallback.
#[derive(Debug, Clone)]
pub struct I18n {
    language: Language,
    dictionaries: HashMap<Language, HashMap<String, String>>,
}

impl I18n {
    pub fn new(language: Language) -> Self {
        let mut dictionaries = HashMap::new();
        dictionaries.insert(
            Language::Turkish,
            serde_json::from_str(LOCALE_TR).expect("valid tr.json locale"),
        );
        dictionaries.insert(
            Language::English,
            serde_json::from_str(LOCALE_EN).expect("valid en.json locale"),
        );
        dictionaries.insert(
            Language::Japanese,
            serde_json::from_str(LOCALE_JA).expect("valid ja.json locale"),
        );
        Self {
            language,
            dictionaries,
        }
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn set_language(&mut self, language: Language) {
        self.language = language;
    }

    /// Translate a key immediately using the active language, falling back to English,
    /// and finally returning the key itself if missing.
    pub fn t<'a>(&'a self, key: &'a str) -> &'a str {
        if let Some(val) = self
            .dictionaries
            .get(&self.language)
            .and_then(|d| d.get(key))
        {
            return val.as_str();
        }
        if let Some(val) = self
            .dictionaries
            .get(&Language::English)
            .and_then(|d| d.get(key))
        {
            return val.as_str();
        }
        key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_language_instantly() {
        let mut i18n = I18n::new(Language::Turkish);
        assert_eq!(i18n.t("nav.home"), "Ana Sayfa");

        i18n.set_language(Language::English);
        assert_eq!(i18n.t("nav.home"), "Home");

        i18n.set_language(Language::Japanese);
        assert_eq!(i18n.t("nav.home"), "ホーム");
    }

    #[test]
    fn all_locales_cover_english_keys() {
        let i18n = I18n::new(Language::English);
        let en = i18n.dictionaries.get(&Language::English).unwrap();
        for lang in Language::ALL {
            let dict = i18n.dictionaries.get(&lang).unwrap();
            for key in en.keys() {
                assert!(
                    dict.contains_key(key),
                    "Locale {:?} is missing key '{}'",
                    lang,
                    key
                );
            }
        }
    }
}
