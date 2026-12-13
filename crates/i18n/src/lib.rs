//! Traductions de l'interface : mêmes langues et mêmes règles de choix que
//! LittleBigMouse (catalogues JSON clé → texte, anglais en secours).
//!
//! ```
//! use meteroscope_i18n::{set_language, tr};
//!
//! set_language("fr");
//! assert_eq!(tr!("panel.measurements"), "Mesures");
//! assert_eq!(tr!("calib.segment", px = "12,5"), "Segment tracé : 12,5 px");
//! ```
//!
//! La langue courante est globale (une seule interface par processus) ; elle
//! se change à chaud, l'interface egui étant redessinée à chaque image.

use mgth_i18n::{Catalogs, LocaleMatch};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Une langue proposée : étiquette BCP 47 et nom dans la langue elle-même.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    pub tag: &'static str,
    pub native_name: &'static str,
    /// Virgule décimale (sinon point).
    pub decimal_comma: bool,
}

/// Langues prises en charge, l'anglais (secours) en premier.
pub const LANGUAGES: [Language; 10] = [
    Language { tag: "en", native_name: "English", decimal_comma: false },
    Language { tag: "fr", native_name: "Français", decimal_comma: true },
    Language { tag: "de", native_name: "Deutsch", decimal_comma: true },
    Language { tag: "es", native_name: "Español", decimal_comma: true },
    Language { tag: "it", native_name: "Italiano", decimal_comma: true },
    Language { tag: "pl", native_name: "Polski", decimal_comma: true },
    Language { tag: "pt-BR", native_name: "Português (Brasil)", decimal_comma: true },
    Language { tag: "ja", native_name: "日本語", decimal_comma: false },
    Language { tag: "ko", native_name: "한국어", decimal_comma: false },
    Language { tag: "zh-CN", native_name: "简体中文", decimal_comma: false },
];

/// Catalogues, dans l'ordre de [`LANGUAGES`].
const SOURCES: [&str; LANGUAGES.len()] = [
    include_str!("../locales/en.json"),
    include_str!("../locales/fr.json"),
    include_str!("../locales/de.json"),
    include_str!("../locales/es.json"),
    include_str!("../locales/it.json"),
    include_str!("../locales/pl.json"),
    include_str!("../locales/pt-BR.json"),
    include_str!("../locales/ja.json"),
    include_str!("../locales/ko.json"),
    include_str!("../locales/zh-CN.json"),
];

static CATALOGS: LazyLock<Catalogs> = LazyLock::new(|| {
    let sources: [_; LANGUAGES.len()] = std::array::from_fn(|i| (LANGUAGES[i].tag, SOURCES[i]));
    Catalogs::from_json("en", &sources).expect("catalogues de traduction invalides")
});

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// Langue courante.
pub fn language() -> Language {
    LANGUAGES[CURRENT.load(Ordering::Relaxed)]
}

/// Change la langue courante ; `tag` est résolu comme [`resolve`].
pub fn set_language(tag: &str) {
    CURRENT.store(language_index(tag), Ordering::Relaxed);
}

/// Langue du système, ramenée à une langue prise en charge.
pub fn system_language() -> Language {
    resolve(&sys_locale::get_locale().unwrap_or_default())
}

/// Ramène une étiquette quelconque (« fr-CA », « pt_PT », « zh-Hant-TW »…) à
/// une langue prise en charge, comme LittleBigMouse : sous-étiquette
/// principale, tout le chinois vers le simplifié, anglais par défaut.
pub fn resolve(tag: &str) -> Language {
    LANGUAGES[language_index(tag)]
}

fn language_index(tag: &str) -> usize {
    let selected = CATALOGS.resolve(tag, LocaleMatch::Language);
    LANGUAGES.iter().position(|l| l.tag == selected).unwrap_or(0)
}

/// Texte de `key` dans la langue courante, sinon en anglais, sinon la clé.
pub fn tr(key: &'static str) -> &'static str {
    CATALOGS.tr(language().tag, key)
}

/// Remplace les paramètres nommés en préservant les accolades présentes dans les valeurs.
pub use mgth_i18n::fill;

/// Séparateur décimal de la langue courante.
pub fn decimal_separator() -> char {
    if language().decimal_comma { ',' } else { '.' }
}

/// `tr!("clé")` → `&'static str` ; `tr!("clé", n = 3, nom = x)` → `String`.
#[macro_export]
macro_rules! tr {
    ($key:literal) => {
        $crate::tr($key)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::fill($crate::tr($key), &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

#[cfg(test)]
mod tests;
