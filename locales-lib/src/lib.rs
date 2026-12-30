//! The texts in all languages. They are a crate of their own because they are one huge
//! function, which takes the compiler ten minutes to optimize for nothing.

rust_i18n::i18n!("../locales");

pub struct Locales;

impl rust_i18n::Backend for Locales {
    fn available_locales(&self) -> Vec<&str> {
        _RUST_I18N_BACKEND.available_locales()
    }

    fn translate(&self, locale: &str, key: &str) -> Option<&str> {
        _RUST_I18N_BACKEND.translate(locale, key)
    }
}
