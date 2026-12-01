//! Aide : fenêtre des raccourcis clavier (F1) et fenêtre « À propos ».
//!
//! Les raccourcis de la coquille sont lus dans sa table
//! (`shortcuts::BINDINGS`) et ceux des outils dans la palette : ce sont les
//! listes mêmes qui sont exécutées, l'aide ne peut pas s'en écarter.
//!
//! Exceptions, recopiées ici à la main parce que le code qui lit ces touches
//! n'en publie pas la liste :
//!
//! - « Dans l'image » ([`canvas_rows`]) : terminer un tracé, contraindre,
//!   déplacer la vue, lus dans `Canvas::show` (`meteroscope_canvas`) ;
//! - « Mesures » ([`edit_rows`]) : tout sélectionner et dupliquer, lus par la
//!   liste (`meteroscope_panels::list`), flèches lues par la vue
//!   (`meteroscope_canvas::keys`). Un test de la coquille
//!   (`les_touches_d_edition_de_l_aide_agissent`) presse ces touches et
//!   vérifie qu'elles font ce que l'aide annonce.

use crate::shortcuts::BINDINGS;
use egui::{Key, KeyboardShortcut, Modifiers, RichText, Ui};
use meteroscope_i18n::tr;
use meteroscope_panels::{TOOLS, tool_name, tool_shortcut};

/// Dépôt du projet (champ `repository` du paquet).
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Version et licence, telles que déclarées par le paquet.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LICENSE: &str = env!("CARGO_PKG_LICENSE");
/// Page de soutien au projet (la même que pour LittleBigMouse).
const KOFI: &str = "https://ko-fi.com/mgth";
/// Rouge des boutons Ko-fi.
const KOFI_COLOR: egui::Color32 = egui::Color32::from_rgb(0xFF, 0x5E, 0x5B);

/// Bouton de soutien Ko-fi, aux couleurs de Ko-fi pour qu'on le remarque.
/// `text` : libellé (court dans la barre d'outils, complet ailleurs) ;
/// l'infobulle invite à soutenir le projet.
pub fn kofi_button(ui: &mut Ui, text: &str, size: f32) {
    let label = RichText::new(format!("☕  {text}")).size(size).strong().color(egui::Color32::WHITE);
    let r = ui.add(egui::Button::new(label).fill(KOFI_COLOR).corner_radius(6.0)).on_hover_text(tr!("about.support"));
    if r.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(KOFI));
    }
}

#[derive(Default)]
pub struct Help {
    pub shortcuts_open: bool,
    pub about_open: bool,
}

/// Un groupe de raccourcis : titre, puis (touches, effet).
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<(String, String)>,
}

/// Tout ce que montre la fenêtre des raccourcis.
pub fn sections(ctx: &egui::Context) -> Vec<Section> {
    let general = BINDINGS
        .iter()
        .map(|b| (b.keys.iter().map(|k| ctx.format_shortcut(k)).collect::<Vec<_>>().join("  ·  "), b.action.label().to_owned()))
        .collect();
    let tools = TOOLS.iter().filter_map(|t| Some((tool_shortcut(*t)?.name().to_owned(), tool_name(*t).to_owned()))).collect();
    let drawing = canvas_rows();
    vec![
        Section { title: tr!("help.general"), rows: general },
        Section { title: tr!("help.tools"), rows: tools },
        Section { title: tr!("help.drawing"), rows: drawing },
        Section { title: tr!("help.measures"), rows: edit_rows(ctx) },
    ]
}

/// Touches lues par la vue image (`Canvas::show`) : écrites à la main, voir
/// le commentaire du module.
fn canvas_rows() -> Vec<(String, String)> {
    let names = egui::ModifierNames::NAMES;
    vec![
        (Key::Enter.name().to_owned(), tr!("help.draw_finish").to_owned()),
        // Lue par l'éditeur de texte des annotations (`canvas/annotate`).
        (format!("{}+{}", names.shift, Key::Enter.name()), tr!("help.text_newline").to_owned()),
        (Key::Backspace.name().to_owned(), tr!("help.draw_back").to_owned()),
        (names.shift.to_owned(), tr!("help.draw_constrain").to_owned()),
        (names.alt.to_owned(), tr!("help.draw_free").to_owned()),
        (Key::Space.name().to_owned(), tr!("help.draw_pan").to_owned()),
    ]
}

/// Tout sélectionner, dupliquer (liste des mesures).
pub const SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);
pub const DUPLICATE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);
/// Flèches : déplacer la sélection ou la poignée active ; avec Maj, dix fois plus loin.
pub const ARROWS: [Key; 4] = [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown];

/// Édition des mesures au clavier (liste et vue image) : écrites à la main,
/// voir le commentaire du module.
fn edit_rows(ctx: &egui::Context) -> Vec<(String, String)> {
    let arrows = ARROWS.map(|k| k.symbol_or_name()).join(" ");
    vec![
        (ctx.format_shortcut(&SELECT_ALL), tr!("help.select_all").to_owned()),
        (ctx.format_shortcut(&DUPLICATE), tr!("multi.duplicate").to_owned()),
        (arrows.clone(), tr!("help.nudge").to_owned()),
        (format!("{}+{arrows}", egui::ModifierNames::NAMES.shift), tr!("help.nudge_fast").to_owned()),
    ]
}

fn section(ui: &mut Ui, s: &Section) {
    ui.label(RichText::new(s.title).strong());
    egui::Grid::new(s.title).num_columns(2).spacing([16.0, 3.0]).show(ui, |ui| {
        for (keys, label) in &s.rows {
            ui.label(RichText::new(keys).monospace());
            ui.label(label);
            ui.end_row();
        }
    });
}

impl Help {
    /// Menu « ? » de la barre d'état.
    pub fn menu(&mut self, ui: &mut Ui) {
        ui.menu_button("❓", |ui| {
            if ui.button(tr!("help.menu_shortcuts")).clicked() {
                self.shortcuts_open = true;
                ui.close();
            }
            if ui.button(tr!("about.menu")).clicked() {
                self.about_open = true;
                ui.close();
            }
        })
        .response
        .on_hover_text(tr!("help.tip"));
    }

    /// Ferme la fenêtre d'aide ouverte (Échap) ; faux s'il n'y en avait pas.
    pub fn close(&mut self) -> bool {
        let open = self.shortcuts_open || self.about_open;
        self.shortcuts_open = false;
        self.about_open = false;
        open
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let center = egui::Align2::CENTER_CENTER;
        egui::Window::new(tr!("help.title")).open(&mut self.shortcuts_open).collapsible(false).resizable(false).pivot(center).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            let all = sections(ctx);
            ui.horizontal_top(|ui| {
                // Deux colonnes : les raccourcis généraux et de tracé, puis les outils.
                ui.vertical(|ui| {
                    section(ui, &all[0]);
                    ui.add_space(10.0);
                    section(ui, &all[3]);
                    ui.add_space(10.0);
                    section(ui, &all[2]);
                });
                ui.add_space(24.0);
                ui.vertical(|ui| section(ui, &all[1]));
            });
        });
        egui::Window::new(tr!("about.title")).open(&mut self.about_open).collapsible(false).resizable(false).pivot(center).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new("MeterOscope").size(26.0).strong());
                ui.label(tr!("about.version", version = VERSION));
                ui.add_space(8.0);
                ui.label(tr!("welcome.tagline"));
                ui.add_space(8.0);
                ui.label(tr!("about.license", license = LICENSE));
                ui.hyperlink_to(REPOSITORY, REPOSITORY);
                ui.add_space(8.0);
                ui.label(tr!("about.support"));
                ui.add_space(4.0);
                kofi_button(ui, tr!("about.kofi"), 15.0);
                ui.add_space(6.0);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// L'aide montre tous les raccourcis définis, et rien d'autre, dans une
    /// langue latine comme dans une langue CJK.
    #[test]
    fn aide_generee_depuis_les_raccourcis() {
        let ctx = egui::Context::default();
        for lang in ["fr", "ja"] {
            meteroscope_i18n::set_language(lang);
            let all = sections(&ctx);
            assert_eq!(all[0].rows.len(), BINDINGS.len());
            let with_key = TOOLS.iter().filter(|t| tool_shortcut(**t).is_some()).count();
            assert_eq!(all[1].rows.len(), with_key);
            for s in &all {
                assert!(!s.title.contains('.'), "{lang} : titre non traduit {}", s.title);
                for (keys, label) in &s.rows {
                    assert!(!keys.is_empty() && !label.is_empty());
                    assert!(!label.starts_with("shortcut.") && !label.starts_with("help."), "{lang} : {label}");
                }
            }
        }
        meteroscope_i18n::set_language("fr");
        let all = sections(&ctx);
        assert!(all[0].rows.iter().any(|(k, l)| k.contains("F1") && l == tr!("shortcut.help")));
        // La capture caméra (touche lue dans la table par `app/live`) et les touches de la vue image.
        assert!(all[0].rows.iter().any(|(k, l)| k == "Enter" && l == tr!("shortcut.capture")));
        assert_eq!(all[2].rows.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["Enter", "Shift+Enter", "Backspace", "Shift", "Alt", "Space"]);
        // Édition des mesures (PR 28).
        assert_eq!(all[3].rows.len(), 4);
        assert!(all[3].rows[0].0.ends_with('A') && all[3].rows[1].0.ends_with('D') && all[3].rows[3].0.starts_with("Shift+"));
        assert!(all[1].rows.iter().any(|(k, l)| k == "L" && l == tool_name(meteroscope_core::Tool::Draw(meteroscope_core::ShapeKind::Length))));
    }

    #[test]
    fn version_et_depot() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        assert!(!VERSION.is_empty() && LICENSE == "GPL-3.0-or-later");
        assert!(REPOSITORY.starts_with("https://") && REPOSITORY.ends_with("MeterOscope"));
        assert!(KOFI.starts_with("https://ko-fi.com/"));
    }
}
