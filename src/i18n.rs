//! VV-specific i18n module.
//!
//! Uses compile-time `include_str!` for zero-overhead locale loading.

use std::collections::HashMap;
use std::sync::OnceLock;

type LocaleMap = HashMap<String, String>;

fn parse_locale(source: &str) -> LocaleMap {
    serde_json::from_str(source).unwrap_or_default()
}

fn en() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/en.json"
        )))
    })
}

fn zh_cn() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/zh-CN.json"
        )))
    })
}

fn zh_tw() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/zh-TW.json"
        )))
    })
}

fn de() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/de.json"
        )))
    })
}

fn es() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/es.json"
        )))
    })
}

fn fr() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/fr.json"
        )))
    })
}

fn ja() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/ja.json"
        )))
    })
}

fn ko() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/ko.json"
        )))
    })
}

fn ru() -> &'static LocaleMap {
    static LOCALE: OnceLock<LocaleMap> = OnceLock::new();
    LOCALE.get_or_init(|| {
        parse_locale(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/locales/ru.json"
        )))
    })
}

fn locale_for(lang: &str) -> &'static LocaleMap {
    match lang {
        "zh-CN" => zh_cn(),
        "zh-TW" => zh_tw(),
        "de" => de(),
        "es" => es(),
        "fr" => fr(),
        "ja" => ja(),
        "ko" => ko(),
        "ru" => ru(),
        _ => en(),
    }
}

pub fn t(key: &str, lang: &str) -> String {
    locale_for(lang)
        .get(key)
        .cloned()
        .or_else(|| en().get(key).cloned())
        .unwrap_or_else(|| key.to_string())
}

pub fn tf(key: &str, lang: &str, vars: &[(&str, &str)]) -> String {
    let mut message = t(key, lang);
    for (name, value) in vars {
        message = message.replace(&format!("{{{name}}}"), value);
    }
    message
}
