//! Palette d'outils verticale et raccourcis clavier.

use meteroscope_i18n::tr;
use crate::icons::paint_tool_icon;
use egui::{
    Align2, FontId, Key, Popup, PopupCloseBehavior, PopupKind, Rect, RectAlign, RichText, ScrollArea, Sense,
    SetOpenCommand, Shape, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use meteroscope_core::{ShapeKind, Tool};
use std::collections::BTreeMap;

/// Tous les outils, dans l'ordre de la palette.
pub const TOOLS: [Tool; 22] = [
    Tool::Select,
    Tool::Calibrate,
    Tool::Straighten,
    Tool::Perspective,
    Tool::Crop,
    Tool::Draw(ShapeKind::Length),
    Tool::Draw(ShapeKind::Path),
    Tool::Draw(ShapeKind::PointLine),
    Tool::Draw(ShapeKind::Parallel),
    Tool::Draw(ShapeKind::Profile),
    Tool::Draw(ShapeKind::Angle),
    Tool::Draw(ShapeKind::LineAngle),
    Tool::Draw(ShapeKind::Rect),
    Tool::Draw(ShapeKind::Rect3),
    Tool::Draw(ShapeKind::Area),
    Tool::Draw(ShapeKind::Circle),
    Tool::Draw(ShapeKind::Circle3),
    Tool::Draw(ShapeKind::Arc),
    Tool::Draw(ShapeKind::Ellipse),
    Tool::Draw(ShapeKind::Marker),
    Tool::Draw(ShapeKind::Text),
    Tool::Draw(ShapeKind::Arrow),
];

/// Groupe d'outils semblables : un seul bouton dans la palette, qui montre
/// le dernier outil utilisé du groupe ; les autres s'ouvrent à côté.
#[derive(Clone, Copy, Debug)]
pub struct ToolGroup {
    /// Identifiant stable (préférences enregistrées) : ne dépend ni de la
    /// position du groupe ni de ses outils, ne pas le renommer.
    pub id: &'static str,
    /// Nom traduit du groupe (`None` pour un outil seul).
    label: Option<fn() -> &'static str>,
    pub tools: &'static [Tool],
}

impl ToolGroup {
    /// Nom du groupe, ou celui de son outil s'il est seul.
    pub fn name(&self) -> &'static str {
        match self.label {
            Some(label) => label(),
            None => tool_name(self.tools[0]),
        }
    }
}

/// Groupes de la palette, dans l'ordre ; ensemble, ils reprennent
/// exactement [`TOOLS`].
pub const GROUPS: [ToolGroup; 8] = [
    ToolGroup { id: "select", label: None, tools: &[Tool::Select] },
    ToolGroup { id: "reference", label: Some(|| tr!("tool_group.reference")), tools: &[Tool::Calibrate, Tool::Straighten, Tool::Perspective, Tool::Crop] },
    ToolGroup {
        id: "lines",
        label: Some(|| tr!("tool_group.lines")),
        tools: &[
            Tool::Draw(ShapeKind::Length),
            Tool::Draw(ShapeKind::Path),
            Tool::Draw(ShapeKind::PointLine),
            Tool::Draw(ShapeKind::Parallel),
            Tool::Draw(ShapeKind::Profile),
        ],
    },
    ToolGroup {
        id: "angles",
        label: Some(|| tr!("tool_group.angles")),
        tools: &[Tool::Draw(ShapeKind::Angle), Tool::Draw(ShapeKind::LineAngle)],
    },
    ToolGroup {
        id: "surfaces",
        label: Some(|| tr!("tool_group.surfaces")),
        tools: &[
            Tool::Draw(ShapeKind::Rect),
            Tool::Draw(ShapeKind::Rect3),
            Tool::Draw(ShapeKind::Area),
        ],
    },
    ToolGroup {
        id: "circles",
        label: Some(|| tr!("tool_group.circles")),
        tools: &[
            Tool::Draw(ShapeKind::Circle),
            Tool::Draw(ShapeKind::Circle3),
            Tool::Draw(ShapeKind::Arc),
            Tool::Draw(ShapeKind::Ellipse),
        ],
    },
    ToolGroup { id: "marker", label: None, tools: &[Tool::Draw(ShapeKind::Marker)] },
    ToolGroup {
        id: "annotations",
        label: Some(|| tr!("tool_group.annotations")),
        tools: &[Tool::Draw(ShapeKind::Text), Tool::Draw(ShapeKind::Arrow)],
    },
];

/// Groupe qui contient `tool`.
pub fn tool_group(tool: Tool) -> &'static ToolGroup {
    GROUPS.iter().find(|g| g.tools.contains(&tool)).expect("chaque outil a un groupe")
}

/// Dernier outil choisi dans chaque groupe, rangé par [`ToolGroup::id`] :
/// c'est lui que montre le bouton du groupe. L'appli l'enregistre dans ses
/// préférences pour le retrouver au lancement suivant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupTools(BTreeMap<String, Tool>);

impl GroupTools {
    /// Outil montré par le bouton de `group` : le dernier choisi, ou le
    /// premier du groupe si aucun n'est retenu ou si l'outil retenu n'en
    /// fait plus partie (groupes réorganisés depuis).
    pub fn shown(&self, group: &ToolGroup) -> Tool {
        self.0.get(group.id).copied().filter(|t| group.tools.contains(t)).unwrap_or(group.tools[0])
    }

    /// Retient `tool` pour son groupe. Renvoie `true` si cela change quelque chose.
    pub fn remember(&mut self, tool: Tool) -> bool {
        let id = tool_group(tool).id;
        self.0.insert(id.to_owned(), tool) != Some(tool)
    }

    /// Couples (identifiant de groupe, outil retenu), pour l'enregistrement.
    pub fn entries(&self) -> impl Iterator<Item = (&str, Tool)> {
        self.0.iter().map(|(id, &t)| (id.as_str(), t))
    }
}

impl FromIterator<(String, Tool)> for GroupTools {
    fn from_iter<I: IntoIterator<Item = (String, Tool)>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

/// Largeur fixe des boutons (et donc du panneau).
const BUTTON_W: f32 = 76.0;
const BUTTON_H: f32 = 50.0;
const ICON: f32 = 22.0;

/// Nom complet de l'outil.
pub fn tool_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => tr!("tool.select"),
        Tool::Calibrate => tr!("tool.scale"),
        Tool::Straighten => tr!("tool.straighten"),
        Tool::Perspective => tr!("tool.perspective"),
        Tool::Crop => tr!("tool.crop"),
        Tool::Draw(k) => k.label(),
    }
}

/// Nom court affiché sous l'icône (tient dans la largeur du bouton).
fn short_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Draw(ShapeKind::Circle3) => tr!("tool.circle3_short"),
        Tool::Draw(ShapeKind::Rect3) => tr!("tool.rect3_short"),
        Tool::Draw(ShapeKind::PointLine) => tr!("tool.point_line_short"),
        Tool::Draw(ShapeKind::Parallel) => tr!("tool.parallel_short"),
        t => tool_name(t),
    }
}

/// Description d'une ligne (infobulle).
pub fn tool_description(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => tr!("tool_help.select"),
        Tool::Calibrate => tr!("tool_help.scale"),
        Tool::Straighten => tr!("tool_help.straighten"),
        Tool::Perspective => tr!("tool_help.perspective"),
        Tool::Crop => tr!("tool_help.crop"),
        Tool::Draw(k) => match k {
            ShapeKind::Length => tr!("tool_help.length"),
            ShapeKind::Path => tr!("tool_help.path"),
            ShapeKind::Angle => tr!("tool_help.angle"),
            ShapeKind::Area => tr!("tool_help.area"),
            ShapeKind::Rect => tr!("tool_help.rect"),
            ShapeKind::Circle => tr!("tool_help.circle"),
            ShapeKind::Circle3 => tr!("tool_help.circle3"),
            ShapeKind::Marker => tr!("tool_help.marker"),
            ShapeKind::LineAngle => tr!("tool_help.line_angle"),
            ShapeKind::Rect3 => tr!("tool_help.rect3"),
            ShapeKind::PointLine => tr!("tool_help.point_line"),
            ShapeKind::Parallel => tr!("tool_help.parallel"),
            ShapeKind::Ellipse => tr!("tool_help.ellipse"),
            ShapeKind::Arc => tr!("tool_help.arc"),
            ShapeKind::Profile => tr!("tool_help.profile"),
            ShapeKind::Text => tr!("tool_help.text"),
            ShapeKind::Arrow => tr!("tool_help.arrow"),
        },
    }
}

/// Raccourci clavier (une lettre, sans modificateur) associé à un outil.
///
/// S Sélection · E Échelle · H Horizon (redresser) · Q Quadrilatère
/// (perspective) · K recadrer (« crop ») · L Longueur · B ligne
/// Brisée (chemin) · A Angle · I Inclinaison · P Polygone (surface) ·
/// R Rectangle · O rectangle Orienté (trois points) · C Cercle · T cercle Trois points · M Marqueur ·
/// D Distance point-droite · G écart (« Gap ») entre parallèles · V ellipse (oVale) · U arc (en U).
/// W profil d'intensité (« Width », largeur d'un trait).
/// X teXte · F Flèche.
pub fn tool_shortcut(tool: Tool) -> Option<Key> {
    Some(match tool {
        Tool::Select => Key::S,
        Tool::Calibrate => Key::E,
        Tool::Straighten => Key::H,
        Tool::Perspective => Key::Q,
        Tool::Crop => Key::K,
        Tool::Draw(k) => match k {
            ShapeKind::Length => Key::L,
            ShapeKind::Path => Key::B,
            ShapeKind::Angle => Key::A,
            ShapeKind::Area => Key::P,
            ShapeKind::Rect => Key::R,
            ShapeKind::Circle => Key::C,
            ShapeKind::Circle3 => Key::T,
            ShapeKind::Marker => Key::M,
            ShapeKind::LineAngle => Key::I,
            ShapeKind::Rect3 => Key::O,
            ShapeKind::PointLine => Key::D,
            ShapeKind::Parallel => Key::G,
            ShapeKind::Ellipse => Key::V,
            ShapeKind::Arc => Key::U,
            ShapeKind::Profile => Key::W,
            ShapeKind::Text => Key::X,
            ShapeKind::Arrow => Key::F,
        },
    })
}

/// Texte d'infobulle complet : description + raccourci.
pub fn tool_tooltip(tool: Tool) -> String {
    match tool_shortcut(tool) {
        Some(k) => format!("{}\n{}", tool_description(tool), tr!("tool.shortcut", key = k.name())),
        None => tool_description(tool).to_owned(),
    }
}

/// Palette d'outils verticale (gros boutons avec icône dessinée + nom,
/// raccourci en infobulle). Modifie `tool` au clic.
///
/// Les outils semblables sont regroupés ([`GROUPS`]) : le bouton montre
/// l'outil actif du groupe, ou le dernier utilisé ; un clic droit, un appui
/// long ou un nouveau clic sur le bouton déjà actif ouvre les autres outils
/// du groupe à côté. Les raccourcis clavier gardent un outil chacun. Si la
/// hauteur ne suffit pas pour une seule colonne, les boutons se rangent deux
/// par deux.
///
/// `memory` retient l'outil montré par chaque groupe ; renvoie `true` quand
/// elle a changé (à enregistrer).
pub fn tool_palette(ui: &mut Ui, tool: &mut Tool, memory: &mut GroupTools) -> bool {
    // L'outil actif (choisi aussi au clavier) devient celui de son groupe.
    let mut changed = memory.remember(*tool);
    let columns = palette_columns(ui.available_height());
    let gap = ui.spacing().item_spacing.x;
    ui.set_width(BUTTON_W * columns as f32 + gap * (columns - 1) as f32);
    ScrollArea::vertical()
        .id_salt("meteroscope_palette_outils")
        .auto_shrink([true, true])
        .content_margin(0.0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = ROW_GAP;
            ui.add_space(4.0);
            for (s, section) in sections().iter().enumerate() {
                if s > 0 {
                    ui.add_space(2.0);
                    ui.separator();
                    ui.add_space(2.0);
                }
                for row in section.chunks(columns) {
                    ui.horizontal(|ui| {
                        for (_, group) in row {
                            group_button(ui, group, tool, memory);
                        }
                    });
                }
            }
            ui.add_space(4.0);
        });
    changed |= memory.remember(*tool);
    changed
}

/// Bouton d'un groupe et son volet d'outils.
fn group_button(ui: &mut Ui, group: &ToolGroup, tool: &mut Tool, memory: &GroupTools) {
    let active = group.tools.contains(tool);
    let shown = if active { *tool } else { memory.shown(group) };
    let multiple = group.tools.len() > 1;

    let response = tool_button(ui, shown, active, multiple.then_some(group));
    if !multiple {
        if response.clicked() {
            *tool = shown;
        }
        return;
    }

    // Appui long : le volet s'ouvre bouton encore enfoncé. On choisit alors
    // l'outil en glissant jusqu'à lui et en relâchant dessus, ou on relâche
    // sur place (le volet reste ouvert) et on clique l'outil voulu.
    let armed_id = response.id.with("appui_long");
    let was_armed = ui.data(|d| d.get_temp::<bool>(armed_id)).unwrap_or(false);
    let (pointer, down, released, release_pos, cancelled) = ui.input(|i| {
        let release_pos = i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => Some(*pos),
            _ => None,
        });
        // Contact tactile annulé par le système, ou pointeur sorti de la fenêtre :
        // il n'y aura pas de relâchement, l'appui long s'arrête là.
        let cancelled = i.events.iter().any(|e| {
            matches!(e, egui::Event::PointerGone | egui::Event::Touch { phase: egui::TouchPhase::Cancel, .. })
        });
        (i.pointer.interact_pos(), i.pointer.primary_down(), i.pointer.primary_released(), release_pos, cancelled)
    });
    // Seul le bouton principal arme l'appui long (le clic droit ouvre déjà le volet).
    let long_press = !was_armed && down && !cancelled && response.is_pointer_button_down_on() && held_long_enough(ui);
    let armed = was_armed || long_press;

    // Le relâchement d'un appui long n'est pas un clic sur le bouton.
    let clicked = response.clicked() && !armed;
    let open_flyout = response.secondary_clicked() || response.long_touched() || long_press || (clicked && active);
    if clicked && !active {
        *tool = shown;
    }
    Popup::from_response(&response)
        .kind(PopupKind::Menu)
        .align(RectAlign::RIGHT_START)
        .gap(4.0)
        .open_memory(open_flyout.then_some(SetOpenCommand::Bool(true)))
        // Pendant un appui long, son relâchement ne ferme pas le volet (même
        // volet déjà ouvert) : seul le choix d'un outil le ferme.
        .close_behavior(if armed { PopupCloseBehavior::IgnoreClicks } else { PopupCloseBehavior::CloseOnClick })
        .show(|ui| {
            ui.label(RichText::new(group.name()).small().weak());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &t in group.tools {
                    let r = tool_button(ui, t, *tool == t, None);
                    let under = armed && pointer.is_some_and(|p| r.rect.contains(p));
                    if under && down {
                        // Glisser en cours : l'outil sous le pointeur est mis en évidence.
                        ui.painter().rect_stroke(r.rect, 6.0, ui.visuals().selection.stroke, egui::StrokeKind::Inside);
                    }
                    // L'outil choisi est celui sous le point de relâchement, pas
                    // sous la dernière position (le pointeur a pu repartir).
                    let released_here = armed && released && release_pos.or(pointer).is_some_and(|p| r.rect.contains(p));
                    if r.clicked() || released_here {
                        *tool = t;
                        ui.close();
                    }
                }
            });
        });
    // L'appui long se termine au relâchement, où qu'il ait lieu.
    let still_armed = armed && !released && !cancelled && (down || response.is_pointer_button_down_on());
    if still_armed != was_armed {
        ui.data_mut(|d| d.insert_temp(armed_id, still_armed));
    }
}

/// Durée d'un appui long sur un bouton de groupe (secondes).
const LONG_PRESS: f64 = 0.35;

/// L'appui en cours dure depuis au moins [`LONG_PRESS`] sans que le pointeur
/// se soit éloigné ; sinon, demande à être réveillé quand il l'aura atteinte.
fn held_long_enough(ui: &Ui) -> bool {
    let (held, moved) = ui.input(|i| (i.pointer.press_start_time().map(|t| i.time - t), i.pointer.is_decidedly_dragging()));
    match held {
        Some(_) if moved => false,
        Some(h) if h >= LONG_PRESS => true,
        Some(h) => {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(LONG_PRESS - h));
            false
        }
        None => false,
    }
}

/// Espace vertical entre deux boutons.
const ROW_GAP: f32 = 3.0;
/// Hauteur prise par un séparateur de familles (marges comprises).
const SEPARATOR_H: f32 = 12.0;

/// Boutons de la palette par section (séparées d'un trait) : réglages de
/// l'image, puis les mesures. Chaque bouton garde l'indice de son groupe.
fn sections() -> [Vec<(usize, &'static ToolGroup)>; 2] {
    let first_measure = GROUPS.iter().position(|g| matches!(g.tools[0], Tool::Draw(_))).unwrap_or(GROUPS.len());
    let all: Vec<_> = GROUPS.iter().enumerate().collect();
    [all[..first_measure].to_vec(), all[first_measure..].to_vec()]
}

/// Hauteur de la palette sur `columns` colonnes.
fn palette_height(columns: usize) -> f32 {
    let sections = sections();
    let rows: usize = sections.iter().map(|g| g.len().div_ceil(columns)).sum();
    8.0 + rows as f32 * (BUTTON_H + ROW_GAP) + (sections.len() - 1) as f32 * SEPARATOR_H
}

/// Une colonne si tout tient dans la hauteur `available`, sinon deux.
fn palette_columns(available: f32) -> usize {
    if palette_height(1) <= available { 1 } else { 2 }
}

/// Un bouton de la palette : icône au-dessus, nom dessous, lettre du
/// raccourci discrète dans le coin.
/// `group` : groupe à plusieurs outils dont ce bouton est le représentant
/// dans la palette (petit triangle dans le coin, aide en infobulle).
fn tool_button(ui: &mut Ui, tool: Tool, selected: bool, group: Option<&ToolGroup>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(BUTTON_W, BUTTON_H), Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, tool_name(tool)));

    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&response, selected);
        let painter = ui.painter();
        if selected || response.hovered() || response.has_focus() {
            painter.rect_filled(rect, 6.0, visuals.weak_bg_fill);
        }
        if selected {
            painter.rect_stroke(rect, 6.0, ui.visuals().selection.stroke, egui::StrokeKind::Inside);
        }
        let color = if selected { ui.visuals().selection.stroke.color } else { visuals.fg_stroke.color };

        let icon_rect = Rect::from_center_size(pos2(rect.center().x, rect.top() + 6.0 + ICON / 2.0), vec2(ICON, ICON));
        paint_tool_icon(painter, icon_rect, tool, color);

        painter.text(
            pos2(rect.center().x, rect.bottom() - 6.0),
            Align2::CENTER_BOTTOM,
            short_name(tool),
            FontId::proportional(11.5),
            color,
        );
        if let Some(k) = tool_shortcut(tool) {
            painter.text(
                rect.right_top() + vec2(-5.0, 3.0),
                Align2::RIGHT_TOP,
                k.name(),
                FontId::proportional(9.5),
                ui.visuals().weak_text_color(),
            );
        }
        if group.is_some() {
            // Petit triangle en bas à droite : d'autres outils sont rangés ici.
            let c = rect.right_bottom() + vec2(-4.0, -4.0);
            painter.add(Shape::convex_polygon(
                vec![c, c + vec2(0.0, -6.0), c + vec2(-6.0, 0.0)],
                ui.visuals().weak_text_color(),
                Stroke::NONE,
            ));
        }
    }

    response.on_hover_ui(|ui| {
        ui.label(RichText::new(tool_name(tool)).strong());
        ui.label(tool_description(tool));
        if let Some(k) = tool_shortcut(tool) {
            ui.label(RichText::new(tr!("tool.shortcut", key = k.name())).weak());
        }
        if let Some(g) = group {
            let others: Vec<&str> = g.tools.iter().filter(|&&t| t != tool).map(|&t| tool_name(t)).collect();
            ui.separator();
            ui.label(RichText::new(tr!("tool_group.hint", tools = others.join(", "))).weak());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn raccourcis_sans_collision() {
        meteroscope_i18n::set_language("fr");
        let mut seen = HashSet::new();
        for t in TOOLS {
            let k = tool_shortcut(t).expect("chaque outil a un raccourci");
            assert!(seen.insert(k), "raccourci {k:?} en double");
            // Une lettre simple, sans conflit avec Échap / Suppr / Retour arrière.
            assert_eq!(k.name().len(), 1, "{k:?} n'est pas une lettre");
            assert!(k.name().chars().all(|c| c.is_ascii_uppercase()));
        }
        assert_eq!(seen.len(), 22);
    }

    #[test]
    fn tous_les_types_sont_dans_la_palette() {
        meteroscope_i18n::set_language("fr");
        for k in ShapeKind::ALL {
            assert!(TOOLS.contains(&Tool::Draw(k)));
        }
        assert!(tool_tooltip(Tool::Draw(ShapeKind::Length)).ends_with("Raccourci : L"));
    }

    #[test]
    fn les_groupes_reprennent_tous_les_outils_dans_l_ordre() {
        meteroscope_i18n::set_language("fr");
        let flat: Vec<Tool> = GROUPS.iter().flat_map(|g| g.tools.iter().copied()).collect();
        assert_eq!(flat, TOOLS);
        for g in &GROUPS {
            assert!(!g.tools.is_empty());
            assert_eq!(g.label.is_some(), g.tools.len() > 1, "{}", g.name());
        }
        assert_eq!(tool_group(Tool::Draw(ShapeKind::Rect3)).name(), "Surfaces");
        assert_eq!(tool_group(Tool::Draw(ShapeKind::Arc)).name(), "Cercles, arcs et ellipses");
        assert_eq!(tool_group(Tool::Draw(ShapeKind::Ellipse)).name(), "Cercles, arcs et ellipses");
        // Outil montré par défaut sur le bouton de chaque groupe.
        assert_eq!(tool_group(Tool::Draw(ShapeKind::Area)).tools[0], Tool::Draw(ShapeKind::Rect));
        assert_eq!(tool_group(Tool::Draw(ShapeKind::Ellipse)).tools[0], Tool::Draw(ShapeKind::Circle));
        assert_eq!(tool_group(Tool::Draw(ShapeKind::Parallel)).name(), "Lignes et distances");
        // Deux colonnes quand la hauteur manque : bien moins haut, mêmes outils.
        assert_eq!(palette_columns(2000.0), 1);
        assert_eq!(palette_columns(300.0), 2);
        assert!(palette_height(2) < 0.7 * palette_height(1));
    }

    #[test]
    fn memoire_des_groupes() {
        let ids: HashSet<_> = GROUPS.iter().map(|g| g.id).collect();
        assert_eq!(ids.len(), GROUPS.len(), "identifiants de groupe en double");

        let circles = tool_group(Tool::Draw(ShapeKind::Arc));
        let mut memory = GroupTools::default();
        assert_eq!(memory.shown(circles), circles.tools[0]);
        assert!(memory.remember(Tool::Draw(ShapeKind::Arc)));
        assert!(!memory.remember(Tool::Draw(ShapeKind::Arc)));
        assert_eq!(memory.shown(circles), Tool::Draw(ShapeKind::Arc));
        // Retenu par identifiant, pas par position : un outil qui n'est plus
        // dans le groupe (palette réorganisée) laisse place au premier.
        let stale: GroupTools = [(circles.id.to_owned(), Tool::Draw(ShapeKind::Length))].into_iter().collect();
        assert_eq!(stale.shown(circles), circles.tools[0]);
    }
}
