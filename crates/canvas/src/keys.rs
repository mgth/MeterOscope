//! Édition au clavier dans la vue : les flèches déplacent la sélection d'un
//! pixel image (Maj : dix), ou seulement la poignée active s'il y en a une.
//! Une rafale de flèches ne fait qu'un pas d'annulation.
//!
//! La vue échange deux valeurs avec le panneau des mesures par la mémoire
//! temporaire d'egui (les deux crates ne dépendent pas l'une de l'autre) :
//! - elle lit la sélection multiple que la liste publie à chaque frame
//!   (clé [`SELECTION_KEY`], voir `meteroscope_panels::list`) ;
//! - elle publie le décalage en pixels image d'une copie (Ctrl+D), qui doit
//!   paraître décalée de quelques pixels écran quel que soit le zoom
//!   (clé [`DUPLICATE_OFFSET_KEY`]) ;
//! - après avoir déplacé des mesures entières, elle signale à la liste le
//!   tableau de mesures touché (clé [`NUDGED_KEY`]) : la liste reconnaît
//!   son document à des mesures restées identiques, et une sélection
//!   multiple déplacée en bloc n'en a plus aucune.

use crate::{Canvas, GestureKind, ROTATE_GAP, edit};
use egui::{Event, Key, Ui};
use meteroscope_core::{Document, Pt};
use crate::view::Xf;

/// Clé de la sélection multiple publiée par la liste : `(n° de passe, ids)`.
pub const SELECTION_KEY: &str = "meteroscope_selection_publiee";
/// Clé du décalage d'une copie en pixels image : `(dx, dy)`.
pub const DUPLICATE_OFFSET_KEY: &str = "meteroscope_decalage_copie";
/// Clé du déplacement au clavier : `(n° de passe, adresse du tableau des mesures)`.
pub const NUDGED_KEY: &str = "meteroscope_deplacement_clavier";
/// Décalage d'une copie à l'écran (pixels écran, vers le bas et la droite).
pub const DUPLICATE_SCREEN_OFFSET: f32 = 12.0;
/// Deux appuis de flèche plus espacés que ce délai (secondes) font deux pas
/// d'annulation ; en deçà, et tant que rien d'autre n'a modifié le document,
/// ils prolongent le même déplacement.
const BURST_DELAY: f64 = 1.0;

/// Ce que déplacent les flèches.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NudgeTarget {
    /// Poignée `i` de la mesure `id`.
    Handle(u64, usize),
    /// Mesures entières.
    Bodies(Vec<u64>),
}

/// Rafale de flèches en cours (un seul point d'annulation).
#[derive(Clone, Debug)]
pub(crate) struct Burst {
    target: NudgeTarget,
    /// Révision du document après le dernier déplacement, et son tableau de
    /// mesures (un autre document peut avoir la même révision).
    revision: u64,
    buf: usize,
    time: f64,
}

/// Déplacement demandé par les flèches pressées pendant la frame
/// (répétitions comprises), en pixels image. Les flèches avec Ctrl, Alt ou
/// Cmd ne déplacent rien.
pub(crate) fn arrow_delta(events: &[Event]) -> Option<(f64, f64)> {
    let mut d = (0.0, 0.0);
    let mut any = false;
    for ev in events {
        let Event::Key { key, pressed: true, modifiers, .. } = ev else { continue };
        if modifiers.ctrl || modifiers.alt || modifiers.command || modifiers.mac_cmd {
            continue;
        }
        let step = if modifiers.shift { 10.0 } else { 1.0 };
        let (x, y) = match key {
            Key::ArrowLeft => (-step, 0.0),
            Key::ArrowRight => (step, 0.0),
            Key::ArrowUp => (0.0, -step),
            Key::ArrowDown => (0.0, step),
            _ => continue,
        };
        d = (d.0 + x, d.1 + y);
        any = true;
    }
    any.then_some(d)
}

/// Adresse du tableau des mesures de `doc` : distingue les documents d'une
/// série (mêmes ids) tant qu'il n'est pas réalloué.
pub(crate) fn buf_of(doc: &Document) -> usize {
    doc.measurements.as_ptr() as usize
}

/// Sélection de la liste si elle a été publiée à cette frame et contient la
/// mesure sélectionnée du document, sinon celle-ci seule.
pub(crate) fn selection(ui: &Ui, doc: &Document) -> Vec<u64> {
    let Some(sel) = doc.selected.filter(|id| doc.get(*id).is_some()) else { return vec![] };
    let pass = ui.ctx().cumulative_pass_nr();
    let published: Option<(u64, Vec<u64>)> = ui.data(|d| d.get_temp(egui::Id::unique(SELECTION_KEY)));
    match published {
        Some((p, ids)) if p == pass && ids.contains(&sel) => ids.into_iter().filter(|id| doc.get(*id).is_some()).collect(),
        _ => vec![sel],
    }
}

/// Les touches simples peuvent agir sur la vue : aucun champ de texte n'a
/// le focus et aucun dialogue modal n'est ouvert.
pub(crate) fn keys_free(ui: &Ui) -> bool {
    let ctx = ui.ctx();
    !ctx.egui_wants_keyboard_input() && ctx.memory(|m| m.top_modal_layer().is_none())
}

impl Canvas {
    /// Oublie la poignée active si sa mesure n'est plus la sélection.
    pub(crate) fn sync_active_handle(&mut self, doc: &Document, xf: Xf) {
        let keep = self.active_handle.is_some_and(|(id, i)| {
            self.active_buf == buf_of(doc)
                && doc.selected == Some(id)
                && doc.get(id).is_some_and(|m| m.visible && i < edit::handles(&m.shape, xf.img_len(ROTATE_GAP)).len())
        });
        if !keep {
            self.active_handle = None;
        }
    }

    /// Publie le décalage image d'une copie pour le panneau des mesures.
    pub(crate) fn publish_duplicate_offset(&self, ui: &Ui, xf: Xf) {
        let c = self.last_rect.center();
        let (a, b) = (xf.to_image(c), xf.to_image(c + egui::Vec2::splat(DUPLICATE_SCREEN_OFFSET)));
        let d = (b.x - a.x, b.y - a.y);
        if d.0.is_finite() && d.1.is_finite() {
            ui.data_mut(|m| m.insert_temp(egui::Id::unique(DUPLICATE_OFFSET_KEY), d));
        }
    }

    /// Flèches : déplace la poignée active, sinon les mesures sélectionnées.
    pub(crate) fn keyboard_nudge(&mut self, ui: &Ui, doc: &mut Document, events: &[Event], time: f64, xf: Xf) {
        let busy = self.gesture.as_ref().is_some_and(|g| !matches!(g.kind, GestureKind::Void | GestureKind::Secondary));
        if self.tool != meteroscope_core::Tool::Select || busy || self.annot.editing.is_some() || !keys_free(ui) {
            return;
        }
        let Some((dx, dy)) = arrow_delta(events) else { return };
        let target = match self.active_handle {
            Some((id, i)) => NudgeTarget::Handle(id, i),
            None => {
                let ids = selection(ui, doc);
                if ids.is_empty() {
                    return;
                }
                NudgeTarget::Bodies(ids)
            }
        };
        if (dx, dy) == (0.0, 0.0) {
            return;
        }
        let same = self
            .burst
            .as_ref()
            .is_some_and(|b| {
                b.target == target && b.revision == doc.revision() && b.buf == buf_of(doc) && time - b.time <= BURST_DELAY
            });
        if !same {
            doc.checkpoint();
        }
        match &target {
            NudgeTarget::Handle(id, i) => {
                let gap = xf.img_len(ROTATE_GAP);
                if let Some(m) = doc.get_mut(*id) {
                    let h = edit::handles(&m.shape, gap)[*i];
                    edit::set_handle(&mut m.shape, *i, Pt::new(h.x + dx, h.y + dy));
                }
            }
            NudgeTarget::Bodies(ids) => {
                for id in ids {
                    if let Some(m) = doc.get_mut(*id) {
                        m.shape.translate(dx, dy);
                    }
                }
                let mark = (ui.ctx().cumulative_pass_nr(), buf_of(doc));
                ui.data_mut(|d| d.insert_temp(egui::Id::unique(NUDGED_KEY), mark));
            }
        }
        self.burst = Some(Burst { target, revision: doc.revision(), buf: buf_of(doc), time });
    }
}
