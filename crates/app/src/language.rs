//! Choix de la langue : celle du système par défaut, ou une langue imposée,
//! retenue dans les réglages (comme le fait LittleBigMouse).

use crate::settings::Settings;
use egui::{ComboBox, Ui};
use meteroscope_i18n::{LANGUAGES, set_language, system_language, tr};

fn apply(choice: Option<&str>) {
    set_language(choice.unwrap_or(system_language().tag));
}

/// À appeler au démarrage, avant la première image.
pub fn init(settings: &Settings) {
    apply(settings.language.as_deref());
}

/// Liste déroulante des langues (barre d'état).
pub fn selector(ui: &mut Ui, settings: &mut Settings) {
    let current = LANGUAGES.iter().find(|l| Some(l.tag) == settings.language.as_deref()).map(|l| l.tag);
    let auto_label = tr!("language.auto", language = system_language().native_name);
    let shown = match current {
        None => auto_label.clone(),
        Some(tag) => LANGUAGES.iter().find(|l| l.tag == tag).map_or(tag, |l| l.native_name).to_owned(),
    };
    let mut wanted = current;
    ComboBox::from_id_salt("meteroscope_language").selected_text(shown).show_ui(ui, |ui| {
        ui.selectable_value(&mut wanted, None, auto_label);
        ui.separator();
        for l in LANGUAGES {
            ui.selectable_value(&mut wanted, Some(l.tag), l.native_name);
        }
    })
    .response
    .on_hover_text(tr!("language.tip"));
    if wanted != current {
        apply(wanted);
        settings.set_language(wanted);
    }
}
