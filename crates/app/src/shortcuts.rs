//! Raccourcis clavier de la coquille : une seule table, lue à la fois par
//! l'application (qui les exécute) et par la fenêtre d'aide (qui les
//! affiche). Un raccourci ajouté ici apparaît donc dans l'aide, et l'aide ne
//! peut pas en annoncer un qui n'existe pas.
//!
//! Les raccourcis d'outils (une lettre) viennent de
//! `meteroscope_panels::tool_shortcut`, lus de la même façon des deux côtés.

use egui::{Key, KeyboardShortcut, Modifiers};
use meteroscope_i18n::tr;

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const NONE: Modifiers = Modifiers::NONE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    New,
    SaveAs,
    Save,
    ExportCsv,
    Redo,
    Undo,
    Paste,
    Fit,
    ActualSize,
    Help,
    Cancel,
    Delete,
    PreviousImage,
    NextImage,
    Capture,
}

impl Action {
    /// Ce que fait le raccourci, pour la fenêtre d'aide.
    pub fn label(self) -> &'static str {
        match self {
            Action::Open => tr!("shortcut.open"),
            Action::New => tr!("shortcut.new"),
            Action::SaveAs => tr!("shortcut.save_as"),
            Action::Save => tr!("shortcut.save"),
            Action::ExportCsv => tr!("shortcut.export_csv"),
            Action::Redo => tr!("shortcut.redo"),
            Action::Undo => tr!("shortcut.undo"),
            Action::Paste => tr!("shortcut.paste"),
            Action::Fit => tr!("shortcut.fit"),
            Action::ActualSize => tr!("shortcut.actual_size"),
            Action::Help => tr!("shortcut.help"),
            Action::Cancel => tr!("shortcut.cancel"),
            Action::Delete => tr!("shortcut.delete"),
            Action::PreviousImage => tr!("shortcut.previous_image"),
            Action::NextImage => tr!("shortcut.next_image"),
            Action::Capture => tr!("shortcut.capture"),
        }
    }
}

pub struct Binding {
    pub action: Action,
    /// Touches équivalentes.
    pub keys: &'static [KeyboardShortcut],
    /// Touche simple : sans effet pendant la saisie d'un texte.
    pub plain: bool,
    /// Exécuté ailleurs que par `MeterOscopeApp::shortcuts` : le collage
    /// (`clipboard`) et la capture caméra (`app/live`) lisent leur touche ici
    /// par [`key_of`] ; le changement d'image est dans la série, qu'un test
    /// confronte à cette table.
    pub elsewhere: bool,
}

const fn key(modifiers: Modifiers, key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(modifiers, key)
}

const fn combo(action: Action, keys: &'static [KeyboardShortcut]) -> Binding {
    Binding { action, keys, plain: false, elsewhere: false }
}

const fn plain(action: Action, keys: &'static [KeyboardShortcut]) -> Binding {
    Binding { action, keys, plain: true, elsewhere: false }
}

const fn elsewhere(b: Binding) -> Binding {
    Binding { elsewhere: true, ..b }
}

/// Tous les raccourcis de la coquille. L'ordre compte : une combinaison avec
/// Maj passe avant la même sans Maj, qui l'accepterait aussi.
pub const BINDINGS: &[Binding] = &[
    combo(Action::Open, &[key(CTRL, Key::O)]),
    combo(Action::New, &[key(CTRL, Key::N)]),
    combo(Action::SaveAs, &[key(CTRL_SHIFT, Key::S)]),
    combo(Action::Save, &[key(CTRL, Key::S)]),
    combo(Action::ExportCsv, &[key(CTRL, Key::E)]),
    combo(Action::Redo, &[key(CTRL_SHIFT, Key::Z), key(CTRL, Key::Y)]),
    combo(Action::Undo, &[key(CTRL, Key::Z)]),
    elsewhere(combo(Action::Paste, &[key(CTRL, Key::V)])),
    combo(Action::Fit, &[key(CTRL, Key::Num0)]),
    combo(Action::ActualSize, &[key(CTRL, Key::Num1)]),
    combo(Action::Help, &[key(NONE, Key::F1)]),
    plain(Action::Cancel, &[key(NONE, Key::Escape)]),
    plain(Action::Delete, &[key(NONE, Key::Delete), key(NONE, Key::Backspace)]),
    elsewhere(plain(Action::PreviousImage, &[key(NONE, Key::PageUp)])),
    elsewhere(plain(Action::NextImage, &[key(NONE, Key::PageDown)])),
    elsewhere(plain(Action::Capture, &[key(NONE, Key::Enter)])),
];

/// Touche (la première) d'une action : pour le code qui l'exécute ailleurs.
pub fn key_of(action: Action) -> Key {
    BINDINGS.iter().find(|b| b.action == action).and_then(|b| b.keys.first()).map_or(Key::Escape, |k| k.logical_key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_sans_doublon_et_ordonnee() {
        let all: Vec<(usize, &KeyboardShortcut)> = BINDINGS.iter().enumerate().flat_map(|(i, b)| b.keys.iter().map(move |k| (i, k))).collect();
        for (n, (i, a)) in all.iter().enumerate() {
            for (j, b) in &all[n + 1..] {
                assert!(a != b, "raccourci en double : {a:?}");
                // Même touche : la combinaison la plus précise (avec Maj) d'abord.
                if a.logical_key == b.logical_key && i != j {
                    assert!(a.modifiers.contains(b.modifiers), "{a:?} doit suivre {b:?}");
                }
            }
        }
        // Aucune touche simple n'est aussi le raccourci d'un outil.
        for b in BINDINGS.iter().filter(|b| b.plain) {
            for k in b.keys {
                assert!(meteroscope_panels::TOOLS.iter().all(|t| meteroscope_panels::tool_shortcut(*t) != Some(k.logical_key)), "{k:?}");
            }
        }
    }
}
