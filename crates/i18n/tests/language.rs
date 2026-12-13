// SPDX-License-Identifier: GPL-3.0-or-later

use meteroscope_i18n::{LANGUAGES, decimal_separator, language, set_language, tr};

/// Seul test de ce binaire, pour changer la langue globale sans affecter les autres tests.
#[test]
fn language_switch_updates_labels_and_decimal_separator() {
    for lang in LANGUAGES {
        set_language(lang.tag);
        assert_eq!(language(), lang);
    }

    set_language("fr_CA.UTF-8");
    let french: &'static str = tr!("panel.measurements");
    assert_eq!(french, "Mesures");
    assert_eq!(decimal_separator(), ',');
    assert_eq!(tr!("calib.segment", px = "12,5"), "Segment tracé : 12,5 px");
    assert_eq!(
        tr!("session.item", name = "Piste {n}", n = 2),
        "Piste {n} — images : 2"
    );

    set_language("en-GB");
    assert_eq!(tr!("panel.measurements"), "Measurements");
    assert_eq!(decimal_separator(), '.');
    assert_eq!(tr!("calib.segment", px = 12.5), "Drawn segment: 12.5 px");

    set_language("zz");
    assert_eq!(language().tag, "en");
    assert_eq!(tr!("missing.key"), "missing.key");
}
