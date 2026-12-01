//! Réglages retenus d'un lancement à l'autre, tous dans un seul fichier
//! `settings.json` du dossier de configuration : fichiers récents, dernier
//! dossier, unité d'échelle, décimales, épaisseur des traits, langue, filtre
//! de redressement, préréglages d'échelle, outils des groupes de la palette,
//! réticule, caméra, réglages de chaque caméra (exposition, gain…),
//! réglages par défaut du profil d'intensité.
//!
//! Lecture tolérante (fichier absent ou abîmé : valeurs par défaut, champ par
//! champ). Seul ce module lit et écrit le dossier de configuration (la
//! fenêtre exceptée, tenue par eframe). Les réglages savent dans quel fichier
//! ils s'enregistrent : ceux que construisent les tests (`Settings::default`)
//! n'en ont pas et n'écrivent donc jamais chez l'utilisateur.
//!
//! Avant ce module, chaque réglage avait son fichier : `language` et `camera`
//! depuis la version 1.1.0 publiée, `rotation_filter`, `scale_presets.json`,
//! `tool_groups.json` et `reticle` seulement dans des versions de
//! développement de la 1.2.0. Tous sont repris au premier lancement puis
//! supprimés ([`Settings::load_dir`]).

use egui::{ComboBox, Ui};
use meteroscope_canvas::{DEFAULT_LINE_WIDTH, MAX_LINE_WIDTH, MIN_LINE_WIDTH};
use crate::reticle::Reticle;
use meteroscope_core::measure::{MAX_DECIMALS, format_number_with};
use meteroscope_core::profile::ProfileParams;
use meteroscope_core::{ScalePresets, Tool};
use meteroscope_i18n::tr;
use meteroscope_io::RotationFilter;
use meteroscope_panels::GroupTools;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Nombre de fichiers récents retenus.
pub const MAX_RECENT: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Settings {
    /// Images et projets ouverts, les plus récents d'abord, sans doublon.
    pub recent: Vec<PathBuf>,
    /// Dernier dossier où un fichier a été ouvert ou enregistré.
    pub last_dir: Option<PathBuf>,
    /// Dernière unité saisie dans le dialogue d'échelle.
    pub calibration_unit: Option<String>,
    /// Décimales des valeurs affichées (`None` : automatique).
    pub decimals: Option<u8>,
    /// Épaisseur de base des traits dessinés sur l'image, en pixels écran
    /// (`None` : épaisseur par défaut). Voir [`Settings::line_width`].
    pub line_width: Option<f32>,
    /// Langue imposée (`None` : celle du système).
    pub language: Option<String>,
    /// Filtre de redressement : identifiant d'un filtre, ou [`GPU`] pour la
    /// rotation par la carte graphique (`None` : filtre par défaut).
    rotation_filter: Option<String>,
    /// Préréglages d'échelle et option « garder l'échelle ».
    scale_presets: Option<ScalePresets>,
    /// Dernier outil choisi dans chaque groupe de la palette (identifiant de
    /// groupe → outil).
    tool_groups: Option<BTreeMap<String, Tool>>,
    /// Réticule du flux caméra (identifiant).
    reticle: Option<String>,
    /// Dernière caméra qui a servi à capturer.
    pub camera: Option<String>,
    /// Réglages de chaque caméra (identifiant stable de la caméra →
    /// identifiant du réglage → valeur) : seulement ceux que l'utilisateur a changés, réappliqués à
    /// l'ouverture du flux.
    camera_controls: Option<BTreeMap<String, BTreeMap<String, i64>>>,
    /// Réglages donnés aux nouveaux profils d'intensité : les derniers choisis.
    pub profile: Option<ProfileParams>,
    /// Fichier où ces réglages s'enregistrent (`None` : nulle part).
    #[serde(skip)]
    file: Option<PathBuf>,
    /// Un réglage a changé sans être encore écrit (geste en cours).
    #[serde(skip)]
    pending: bool,
}

/// Valeur enregistrée pour « sans filtre » (rotation par la carte graphique).
const GPU: &str = "gpu";
const FILE_NAME: &str = "settings.json";

/// Dossier de configuration de l'application.
fn config_dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("meteroscope"))
}

/// Fichier de la taille et de la position de la fenêtre (tenu par eframe).
pub fn window_file() -> Option<PathBuf> {
    Some(config_dir()?.join("window.ron"))
}

/// Anciens fichiers de préférences (un réglage chacun), repris dans
/// `settings.json` puis supprimés. Renvoie ceux qui existaient.
fn migrate_legacy(dir: &Path, s: &mut Settings) -> Vec<PathBuf> {
    let mut found = vec![];
    let mut read = |name: &str| {
        let file = dir.join(name);
        let text = std::fs::read_to_string(&file).ok()?;
        found.push(file);
        Some(text)
    };
    // Un réglage déjà présent dans `settings.json` est plus récent : il gagne.
    let language = read("language");
    let filter = read("rotation_filter");
    let presets = read("scale_presets.json");
    let groups = read("tool_groups.json");
    let reticle = read("reticle");
    let camera = read("camera");
    let word = |t: Option<String>| t.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    s.language = s.language.take().or(word(language).and_then(|t| known_language(&t)));
    s.rotation_filter = s.rotation_filter.take().or(word(filter).and_then(|t| known_filter(&t)));
    s.scale_presets = s.scale_presets.take().or(presets.map(|t| meteroscope_io::scale_presets_from_json(&t)));
    s.tool_groups = s.tool_groups.take().or(groups.map(|t| tool_groups(&serde_json::from_str(&t).unwrap_or(Value::Null))));
    s.reticle = s.reticle.take().or(word(reticle).filter(|t| Reticle::from_id(t).is_some()));
    s.camera = s.camera.take().or(word(camera));
    found
}

fn known_language(tag: &str) -> Option<String> {
    meteroscope_i18n::LANGUAGES.iter().find(|l| l.tag == tag).map(|l| l.tag.to_owned())
}

/// Identifiant de filtre reconnu (un filtre inconnu d'une autre version
/// revient au filtre par défaut).
fn known_filter(id: &str) -> Option<String> {
    (id == GPU || RotationFilter::from_id(id).is_some()).then(|| id.to_owned())
}

/// Outils des groupes : une entrée illisible (outil inconnu d'une autre
/// version) est ignorée sans perdre les autres.
fn tool_groups(v: &Value) -> BTreeMap<String, Tool> {
    let Some(map) = v.as_object() else { return BTreeMap::new() };
    map.iter().filter_map(|(id, t)| Some((id.clone(), serde_json::from_value(t.clone()).ok()?))).collect()
}

/// Réglages des caméras : une entrée illisible est ignorée sans perdre les autres.
fn camera_controls(v: &Value) -> BTreeMap<String, BTreeMap<String, i64>> {
    let Some(cams) = v.as_object() else { return BTreeMap::new() };
    cams.iter()
        .filter_map(|(cam, ctrls)| {
            let ctrls: BTreeMap<String, i64> =
                ctrls.as_object()?.iter().filter_map(|(id, v)| Some((id.clone(), v.as_i64()?))).collect();
            (!ctrls.is_empty()).then(|| (cam.clone(), ctrls))
        })
        .collect()
}

/// Lit un champ, ou `None` s'il manque ou n'a pas le bon type.
fn field<T: serde::de::DeserializeOwned>(obj: &Value, key: &str) -> Option<T> {
    serde_json::from_value(obj.get(key)?.clone()).ok()
}

impl Settings {
    /// Analyse le contenu du fichier ; ce qui est illisible prend la valeur par défaut.
    pub fn parse(text: &str) -> Self {
        let obj: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let mut s = Self::default();
        for p in field::<Vec<PathBuf>>(&obj, "recent").unwrap_or_default().into_iter().rev() {
            push_recent(&mut s.recent, p);
        }
        s.last_dir = field(&obj, "last_dir");
        s.calibration_unit = field::<String>(&obj, "calibration_unit").map(|u| u.trim().to_owned()).filter(|u| !u.is_empty());
        s.decimals = field::<u8>(&obj, "decimals").filter(|&d| d <= MAX_DECIMALS);
        s.line_width = field::<f32>(&obj, "line_width").filter(|w| (MIN_LINE_WIDTH..=MAX_LINE_WIDTH).contains(w));
        s.language = field::<String>(&obj, "language").and_then(|t| known_language(&t));
        s.rotation_filter = field::<String>(&obj, "rotation_filter").and_then(|t| known_filter(&t));
        // Chaque préréglage est lu à part : un seul abîmé ne fait pas perdre les autres.
        s.scale_presets = obj.get("scale_presets").filter(|v| v.is_object()).map(|v| meteroscope_io::scale_presets_from_json(&v.to_string()));
        s.tool_groups = obj.get("tool_groups").filter(|v| v.is_object()).map(tool_groups);
        s.reticle = field::<String>(&obj, "reticle").filter(|t| Reticle::from_id(t).is_some());
        s.camera = field::<String>(&obj, "camera").map(|c| c.trim().to_owned()).filter(|c| !c.is_empty());
        s.camera_controls = obj.get("camera_controls").map(camera_controls).filter(|m| !m.is_empty());
        s.profile = field::<ProfileParams>(&obj, "profile").map(|p| ProfileParams { pick: None, ..p });
        s
    }

    // ---------- réglages repris des anciens fichiers ----------

    /// Filtre de redressement choisi (`None` : rotation par la carte
    /// graphique). Sans préférence enregistrée : le filtre par défaut.
    pub fn filter(&self) -> Option<RotationFilter> {
        match self.rotation_filter.as_deref() {
            Some(GPU) => None,
            Some(id) => Some(RotationFilter::from_id(id).unwrap_or_default()),
            None => Some(RotationFilter::default()),
        }
    }

    pub fn set_filter(&mut self, filter: Option<RotationFilter>) {
        if filter == self.filter() {
            return;
        }
        self.set(|s| &mut s.rotation_filter, Some(filter.map_or(GPU, RotationFilter::id).to_owned()));
    }

    pub fn scale_presets(&self) -> ScalePresets {
        self.scale_presets.clone().unwrap_or_default()
    }

    pub fn set_scale_presets(&mut self, presets: &ScalePresets) {
        self.set(|s| &mut s.scale_presets, Some(presets.clone()));
    }

    pub fn group_tools(&self) -> GroupTools {
        self.tool_groups.iter().flatten().map(|(id, t)| (id.clone(), *t)).collect()
    }

    pub fn set_group_tools(&mut self, memory: &GroupTools) {
        self.set(|s| &mut s.tool_groups, Some(memory.entries().map(|(id, t)| (id.to_owned(), t)).collect()));
    }

    pub fn reticle(&self) -> Reticle {
        self.reticle.as_deref().and_then(Reticle::from_id).unwrap_or_default()
    }

    pub fn set_reticle(&mut self, r: Reticle) {
        if r == self.reticle() {
            return;
        }
        self.set(|s| &mut s.reticle, Some(r.id().to_owned()));
    }

    /// Retient la caméra qui vient de servir à capturer.
    pub fn set_camera(&mut self, name: &str) {
        self.set(|s| &mut s.camera, Some(name.to_owned()));
    }

    /// Réglages retenus pour la caméra d'identifiant stable `uid` (réglage
    /// → valeur). Des réglages rangés sous son nom `name` (versions de
    /// développement d'avant l'identifiant stable) sont repris sous `uid`.
    pub fn camera_controls(&mut self, uid: &str, name: &str) -> Vec<(String, i64)> {
        if let Some(map) = &mut self.camera_controls
            && uid != name
            && !map.contains_key(uid)
            && let Some(old) = map.remove(name)
        {
            map.insert(uid.to_owned(), old);
            self.save();
        }
        let saved = self.camera_controls.as_ref().and_then(|m| m.get(uid));
        saved.into_iter().flatten().map(|(id, v)| (id.clone(), *v)).collect()
    }

    /// Retient un réglage de caméra. `commit` : faux pendant le glissement
    /// d'un curseur ; le fichier n'est écrit qu'une fois le geste terminé.
    pub fn set_camera_control(&mut self, camera: &str, id: &str, value: i64, commit: bool) {
        let map = self.camera_controls.get_or_insert_default().entry(camera.to_owned()).or_default();
        if map.insert(id.to_owned(), value) != Some(value) {
            self.pending = true;
        }
        if commit && std::mem::take(&mut self.pending) {
            self.save();
        }
    }

    /// Oublie les réglages de la caméra (retour aux valeurs par défaut).
    pub fn clear_camera_controls(&mut self, camera: &str) {
        let Some(map) = &mut self.camera_controls else { return };
        if map.remove(camera).is_some() {
            if map.is_empty() {
                self.camera_controls = None;
            }
            self.pending = false;
            self.save();
        }
    }

    /// Langue imposée (`None` : celle du système).
    pub fn set_language(&mut self, tag: Option<&str>) {
        self.set(|s| &mut s.language, tag.map(str::to_owned));
    }

    /// Réglages donnés aux nouveaux profils d'intensité.
    pub fn profile(&self) -> ProfileParams {
        self.profile.clone().unwrap_or_default()
    }

    /// Retient les réglages du profil. `commit` : faux pendant le glissement
    /// d'un curseur, où la valeur change à chaque image ; le fichier n'est
    /// écrit qu'une fois le geste terminé.
    pub fn set_profile(&mut self, params: &ProfileParams, commit: bool) {
        // Le choix manuel des bords est propre à une mesure.
        let params = ProfileParams { pick: None, ..params.clone() };
        if params != self.profile() {
            self.profile = Some(params);
            self.pending = true;
        }
        if commit && std::mem::take(&mut self.pending) {
            self.save();
        }
    }

    /// Change un réglage et enregistre, seulement s'il a changé.
    fn set<T: PartialEq>(&mut self, field: impl Fn(&mut Self) -> &mut T, value: T) {
        if *field(self) != value {
            *field(self) = value;
            self.save();
        }
    }

    /// Épaisseur de base des traits à appliquer au canevas.
    pub fn line_width(&self) -> f32 {
        self.line_width.unwrap_or(DEFAULT_LINE_WIDTH)
    }

    /// Échoue si un chemin n'est pas représentable en JSON (non UTF-8).
    pub fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }

    /// Lit `file`, où les réglages s'enregistreront ensuite.
    pub fn load_from(file: &Path) -> Self {
        let mut s = std::fs::read_to_string(file).map(|t| Self::parse(&t)).unwrap_or_default();
        s.file = Some(file.to_owned());
        s
    }

    /// Réglages du dossier `dir`. Les anciens fichiers de préférences qui
    /// s'y trouvent sont repris dans `settings.json`, puis supprimés une fois
    /// celui-ci écrit (s'il ne peut pas l'être, ils restent pour la fois suivante).
    pub fn load_dir(dir: &Path) -> Self {
        let mut s = Self::load_from(&dir.join(FILE_NAME));
        let legacy = migrate_legacy(dir, &mut s);
        if !legacy.is_empty() && s.file.as_deref().is_some_and(|f| s.save_to(f).is_ok()) {
            for f in legacy {
                let _ = std::fs::remove_file(f);
            }
        }
        s
    }

    /// Écrit dans un fichier voisin puis le renomme : une coupure ne laisse pas un fichier tronqué.
    /// Si les réglages ne peuvent pas être mis en JSON, le fichier existant reste intact.
    pub fn save_to(&self, file: &Path) -> std::io::Result<()> {
        let json = self.to_json()?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, file)
    }

    /// Réglages du dossier de configuration de l'utilisateur. Appelé une
    /// seule fois, au lancement (`main`) : rien d'autre n'y donne accès.
    pub fn load() -> Self {
        config_dir().map(|d| Self::load_dir(&d)).unwrap_or_default()
    }

    /// Enregistre dans le fichier d'où viennent ces réglages (les erreurs
    /// sont ignorées : un réglage perdu n'empêche pas de travailler).
    pub fn save(&self) {
        if let Some(f) = &self.file {
            let _ = self.save_to(f);
        }
    }

    /// Retient un fichier ouvert ou enregistré (récents et dernier dossier), puis enregistre.
    pub fn add_recent(&mut self, path: &Path) {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        self.remember(path);
        self.save();
    }

    /// Met `path` en tête des récents et retient son dossier.
    fn remember(&mut self, path: PathBuf) {
        self.remember_dir_of(&path);
        push_recent(&mut self.recent, path);
    }

    /// Retient le dossier d'un fichier enregistré (export), puis enregistre.
    pub fn set_last_dir_of(&mut self, path: &Path) {
        if self.remember_dir_of(path) {
            self.save();
        }
    }

    /// Retient le dossier de `path` ; renvoie `true` s'il a changé. Un dossier
    /// vide ou non UTF-8 (non enregistrable en JSON) est ignoré.
    fn remember_dir_of(&mut self, path: &Path) -> bool {
        let dir = path.parent().filter(|d| d.to_str().is_some_and(|s| !s.is_empty())).map(Path::to_owned);
        let changed = dir.is_some() && dir != self.last_dir;
        if changed {
            self.last_dir = dir;
        }
        changed
    }

    /// Dossier proposé par les dialogues, s'il existe encore.
    pub fn dialog_dir(&self) -> Option<&Path> {
        self.last_dir.as_deref().filter(|d| d.is_dir())
    }

    /// Retient l'unité d'échelle si elle a changé.
    pub fn set_calibration_unit(&mut self, unit: &str) {
        let unit = Some(unit.trim().to_owned()).filter(|u| !u.is_empty());
        if unit.is_some() && unit != self.calibration_unit {
            self.calibration_unit = unit;
            self.save();
        }
    }
}

/// Place `path` en tête de la liste, sans doublon, au plus [`MAX_RECENT`].
/// Les chemins non UTF-8 (non enregistrables en JSON) sont ignorés.
pub fn push_recent(list: &mut Vec<PathBuf>, path: PathBuf) {
    if path.to_str().is_none_or(str::is_empty) {
        return;
    }
    list.retain(|p| *p != path);
    list.insert(0, path);
    list.truncate(MAX_RECENT);
}

/// Récents encore présents sur le disque (`exists` : test d'existence).
pub fn existing_recent(list: &[PathBuf], exists: impl Fn(&Path) -> bool) -> Vec<&Path> {
    list.iter().map(PathBuf::as_path).filter(|p| exists(p)).collect()
}

/// Libellé d'un récent : icône selon le type, puis nom du fichier.
fn recent_label(p: &Path) -> String {
    let is_project = p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(meteroscope_io::PROJECT_EXTENSION));
    let icon = if is_project { "📏" } else { "🖼" };
    format!("{icon}  {}", p.file_name().map_or_else(|| p.to_string_lossy(), |n| n.to_string_lossy()))
}

/// Boutons des fichiers récents ; renvoie celui qui a été cliqué.
fn recent_buttons(ui: &mut Ui, settings: &Settings) -> Option<PathBuf> {
    let mut picked = None;
    for p in existing_recent(&settings.recent, Path::exists) {
        if ui.button(recent_label(p)).on_hover_text(p.to_string_lossy()).clicked() {
            picked = Some(p.to_owned());
        }
    }
    picked
}

/// Fichiers récents (liste et « effacer »), dans le menu du bouton
/// « Ouvrir » ; renvoie le fichier choisi.
pub fn recent_items(ui: &mut Ui, settings: &mut Settings) -> Option<PathBuf> {
    if existing_recent(&settings.recent, Path::exists).is_empty() {
        ui.weak(tr!("recent.none"));
        return None;
    }
    let picked = recent_buttons(ui, settings);
    ui.separator();
    if ui.button(tr!("recent.clear")).clicked() {
        settings.recent.clear();
        settings.save();
    }
    picked
}

/// Liste des récents de l'écran d'accueil ; renvoie le fichier choisi.
pub fn welcome_recent(ui: &mut Ui, settings: &Settings) -> Option<PathBuf> {
    if existing_recent(&settings.recent, Path::exists).is_empty() {
        return None;
    }
    ui.add_space(24.0);
    ui.label(egui::RichText::new(tr!("recent.title")).strong());
    ui.add_space(4.0);
    recent_buttons(ui, settings)
}

/// Libellé d'un choix de décimales, p. ex. « 0,00 » ou « Automatique ».
fn decimals_text(d: Option<u8>) -> String {
    match d {
        None => tr!("decimals.auto").to_owned(),
        Some(d) => format_number_with(0.0, Some(d)),
    }
}

/// Liste déroulante du nombre de décimales (barre d'état). Applique et enregistre le choix.
pub fn decimals_selector(ui: &mut Ui, settings: &mut Settings) {
    let current = settings.decimals;
    let mut wanted = current;
    ComboBox::from_id_salt("meteroscope_decimals")
        .selected_text(tr!("decimals.label", value = decimals_text(current)))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut wanted, None, decimals_text(None));
            ui.separator();
            for d in 0..=MAX_DECIMALS {
                ui.selectable_value(&mut wanted, Some(d), decimals_text(Some(d)));
            }
        })
        .response
        .on_hover_text(tr!("decimals.tip"));
    if wanted != current {
        settings.decimals = wanted;
        meteroscope_core::measure::set_decimals(wanted);
        settings.save();
    }
}

/// Réglage de l'épaisseur des traits (barre d'état) : un curseur dans une
/// liste déroulante. Enregistre le choix au relâchement du curseur ; renvoie
/// l'épaisseur courante, à appliquer au canevas.
pub fn line_width_selector(ui: &mut Ui, settings: &mut Settings) -> f32 {
    let mut width = settings.line_width();
    let mut commit = false;
    ComboBox::from_id_salt("meteroscope_line_width")
        .selected_text(tr!("line_width.label", value = format_number_with(f64::from(width), Some(1))))
        .show_ui(ui, |ui| {
            let slider = egui::Slider::new(&mut width, MIN_LINE_WIDTH..=MAX_LINE_WIDTH).step_by(0.5).suffix(" px");
            let resp = ui.add(slider);
            commit |= resp.drag_stopped() || (resp.changed() && !resp.dragged());
            if ui.add_enabled(width != DEFAULT_LINE_WIDTH, egui::Button::new(tr!("line_width.reset"))).clicked() {
                width = DEFAULT_LINE_WIDTH;
                commit = true;
            }
        })
        .response
        .on_hover_text(tr!("line_width.tip"));
    let wanted = Some(width).filter(|&w| w != DEFAULT_LINE_WIDTH);
    // Aperçu immédiat pendant le glissement ; l'écriture se fait au
    // relâchement, même si la valeur finale a déjà été copiée.
    settings.line_width = wanted;
    if commit {
        settings.save();
    }
    width
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn liste_des_recents() {
        let mut l = Vec::new();
        for i in 0..12 {
            push_recent(&mut l, p(&format!("/img/{i}.jpg")));
        }
        assert_eq!(l.len(), MAX_RECENT);
        assert_eq!(l[0], p("/img/11.jpg"));
        assert_eq!(l[9], p("/img/2.jpg"));
        // Un fichier rouvert remonte en tête sans doublon.
        push_recent(&mut l, p("/img/5.jpg"));
        assert_eq!((l.len(), l[0].as_path(), l[1].as_path()), (MAX_RECENT, Path::new("/img/5.jpg"), Path::new("/img/11.jpg")));
        assert_eq!(l.iter().filter(|x| **x == p("/img/5.jpg")).count(), 1);
        push_recent(&mut l, p(""));
        assert_eq!(l[0], p("/img/5.jpg"), "chemin vide ignoré");
        // Les fichiers disparus ne sont pas affichés.
        let shown = existing_recent(&l, |x| x != Path::new("/img/11.jpg"));
        assert_eq!(shown.len(), MAX_RECENT - 1);
        assert!(!shown.contains(&Path::new("/img/11.jpg")));
    }

    #[test]
    fn lecture_tolerante() {
        assert_eq!(Settings::parse(""), Settings::default());
        assert_eq!(Settings::parse("{ pas du json"), Settings::default());
        assert_eq!(Settings::parse("[1, 2]"), Settings::default());
        // Un champ abîmé n'empêche pas de lire les autres.
        let s = Settings::parse(r#"{"recent": 3, "decimals": 2, "calibration_unit": "cm", "inconnu": true}"#);
        assert_eq!((s.recent.len(), s.decimals, s.calibration_unit.as_deref()), (0, Some(2), Some("cm")));
        // Valeurs hors limites ou vides écartées, doublons et excédent retirés.
        let s = Settings::parse(r#"{"decimals": 9, "calibration_unit": "  ", "recent": ["/a", "/b", "/a", "", 5]}"#);
        assert_eq!((s.decimals, s.calibration_unit), (None, None));
        // Épaisseur des traits : bornée, défaut quand elle manque ou sort des bornes.
        assert_eq!(Settings::parse(r#"{"line_width": 4.5}"#).line_width(), 4.5);
        for bad in [r#"{"line_width": 0.2}"#, r#"{"line_width": 40}"#, r#"{"line_width": "épais"}"#, "{}"] {
            assert_eq!(Settings::parse(bad).line_width(), DEFAULT_LINE_WIDTH, "{bad}");
        }
        assert_eq!(s.recent, Vec::<PathBuf>::new(), "liste au mauvais type (nombre) ignorée");
        let s = Settings::parse(r#"{"recent": ["/a", "/b", "/a", ""]}"#);
        assert_eq!(s.recent, vec![p("/a"), p("/b")]);
        let many: Vec<String> = (0..15).map(|i| format!("/f{i}")).collect();
        let s = Settings::parse(&serde_json::json!({ "recent": many }).to_string());
        assert_eq!((s.recent.len(), s.recent[0].as_path()), (MAX_RECENT, Path::new("/f0")));
    }

    /// Réglages attendus après lecture de `file` (ils retiennent d'où ils viennent).
    fn at(file: &Path, s: Settings) -> Settings {
        Settings { file: Some(file.to_owned()), ..s }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("target-tests").join(name)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn aller_retour_fichier() {
        // Dossier de test propre, jamais le vrai dossier de configuration.
        let dir = scratch("settings-aller-retour");
        let file = dir.join("sous-dossier").join("settings.json");
        assert_eq!(Settings::load_from(&file), at(&file, Settings::default()), "fichier absent");
        let mut groups = GroupTools::default();
        groups.remember(Tool::Draw(meteroscope_core::ShapeKind::Arc));
        let mut presets = ScalePresets { keep_scale: true, ..Default::default() };
        let mut cal = meteroscope_core::Calibration::default();
        assert!(cal.set_from_reference(100.0, 1.0, "mm"));
        presets.save("objectif ×10", cal.scale.as_ref().unwrap()).unwrap();
        let mut s = Settings {
            recent: vec![p("/photos/été.jpg"), p("/photos/pièce.meteroscope")],
            last_dir: Some(p("/photos")),
            calibration_unit: Some("µm".to_owned()),
            decimals: Some(0),
            line_width: Some(3.5),
            camera: Some("Microscope USB".to_owned()),
            ..Default::default()
        };
        s.set_language(Some("ja"));
        s.set_filter(None);
        s.set_reticle(Reticle::Grid);
        s.set_group_tools(&groups);
        s.set_scale_presets(&presets);
        s.set_profile(&ProfileParams { band: 9.0, linear: false, pick: Some([1.0, 2.0]), ..Default::default() }, true);
        s.save_to(&file).unwrap();
        let back = Settings::load_from(&file);
        assert_eq!(back, at(&file, s));
        assert_eq!((back.filter(), back.reticle(), back.language.as_deref()), (None, Reticle::Grid, Some("ja")));
        assert_eq!((back.group_tools(), back.scale_presets()), (groups, presets));
        // Le choix manuel des bords d'un profil n'est pas un réglage par défaut.
        assert_eq!(back.profile(), ProfileParams { band: 9.0, linear: false, ..Default::default() });
        assert!(!file.with_extension("json.tmp").exists());
        std::fs::write(&file, "\0\0 abîmé").unwrap();
        assert_eq!(Settings::load_from(&file), at(&file, Settings::default()), "fichier corrompu");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Des réglages sans fichier (ceux des tests) n'écrivent nulle part ;
    /// ceux d'un fichier s'y enregistrent à chaque changement, pas autrement.
    #[test]
    fn enregistrement_seulement_dans_son_fichier() {
        let mut s = Settings::default();
        s.set_reticle(Reticle::Cross);
        s.add_recent(Path::new("/nulle/part.png"));
        assert!(s.file.is_none());
        let dir = scratch("settings-fichier");
        let file = dir.join("settings.json");
        let mut s = Settings::load_from(&file);
        s.set_reticle(Reticle::Off);
        assert!(!file.exists(), "réglage inchangé (valeur par défaut déjà retenue ?) : écrit quand même");
        s.set_reticle(Reticle::Circles);
        assert_eq!(Settings::load_from(&file).reticle(), Reticle::Circles);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn valeurs_par_defaut_et_valeurs_inconnues() {
        let s = Settings::default();
        assert_eq!((s.filter(), s.reticle()), (Some(RotationFilter::default()), Reticle::Off));
        assert_eq!((s.scale_presets(), s.group_tools(), s.profile()), (ScalePresets::default(), GroupTools::default(), ProfileParams::default()));
        // Valeurs d'une autre version : écartées une à une.
        let s = Settings::parse(
            r#"{"language": "tlh", "rotation_filter": "inconnu", "reticle": "?", "camera": "  ", "profile": 3,
                "tool_groups": {"lines": {"Draw": "Parallel"}, "circles": {"Draw": "Inconnu"}}, "scale_presets": []}"#,
        );
        assert_eq!((s.language.clone(), s.filter(), s.reticle(), s.camera.clone()), (None, Some(RotationFilter::default()), Reticle::Off, None));
        assert_eq!(s.group_tools().entries().collect::<Vec<_>>(), [("lines", Tool::Draw(meteroscope_core::ShapeKind::Parallel))]);
        assert_eq!((s.scale_presets(), s.profile()), (ScalePresets::default(), ProfileParams::default()));
        assert_eq!(Settings::parse(r#"{"rotation_filter": "gpu"}"#).filter(), None);
    }

    /// Les six anciens fichiers sont repris dans `settings.json`, puis supprimés.
    #[test]
    fn migration_des_anciens_fichiers() {
        let dir = scratch("settings-migration");
        std::fs::write(dir.join("settings.json"), r#"{"decimals": 2, "recent": ["/a.png"]}"#).unwrap();
        std::fs::write(dir.join("language"), "ja\n").unwrap();
        std::fs::write(dir.join("rotation_filter"), "gpu").unwrap();
        std::fs::write(dir.join("reticle"), "circles").unwrap();
        std::fs::write(dir.join("camera"), "Microscope USB\n").unwrap();
        std::fs::write(dir.join("tool_groups.json"), r#"{"lines": {"Draw": "Parallel"}}"#).unwrap();
        let mut presets = ScalePresets { keep_scale: true, ..Default::default() };
        let mut cal = meteroscope_core::Calibration::default();
        assert!(cal.set_from_reference(100.0, 1.0, "mm"));
        presets.save("objectif ×10", cal.scale.as_ref().unwrap()).unwrap();
        std::fs::write(dir.join("scale_presets.json"), meteroscope_io::scale_presets_to_json(&presets)).unwrap();
        // La fenêtre, tenue par eframe, n'est pas concernée.
        std::fs::write(dir.join("window.ron"), "()").unwrap();

        let s = Settings::load_dir(&dir);
        assert_eq!((s.decimals, s.recent.clone()), (Some(2), vec![p("/a.png")]), "réglages existants gardés");
        assert_eq!((s.language.as_deref(), s.filter(), s.reticle(), s.camera.as_deref()), (Some("ja"), None, Reticle::Circles, Some("Microscope USB")));
        assert_eq!(s.scale_presets(), presets);
        assert_eq!(s.group_tools().entries().collect::<Vec<_>>(), [("lines", Tool::Draw(meteroscope_core::ShapeKind::Parallel))]);
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["settings.json", "window.ron"], "anciens fichiers supprimés");
        // Tout est dans le seul fichier : une relecture donne la même chose.
        assert_eq!(Settings::load_dir(&dir), s);

        // Un réglage déjà dans `settings.json` l'emporte sur un ancien fichier
        // réapparu (ancienne version relancée entre-temps), qui est supprimé.
        std::fs::write(dir.join("language"), "de").unwrap();
        std::fs::write(dir.join("reticle"), "n'importe quoi").unwrap();
        let again = Settings::load_dir(&dir);
        assert_eq!((again.language.as_deref(), again.reticle()), (Some("ja"), Reticle::Circles));
        assert!(!dir.join("language").exists() && !dir.join("reticle").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Pendant le glissement d'un curseur du profil, la valeur suit mais le
    /// fichier n'est écrit qu'au relâchement.
    #[test]
    fn profil_ecrit_au_relachement() {
        let dir = scratch("settings-profil");
        let file = dir.join("settings.json");
        let mut s = Settings::load_from(&file);
        for band in [4.0, 5.0, 6.0] {
            s.set_profile(&ProfileParams { band, ..Default::default() }, false);
            assert_eq!(s.profile().band, band);
        }
        assert!(!file.exists(), "rien d'écrit pendant le geste");
        s.set_profile(&ProfileParams { band: 6.0, ..Default::default() }, true);
        assert_eq!(Settings::load_from(&file).profile().band, 6.0);
        // Sans changement, pas de réécriture.
        std::fs::remove_file(&file).unwrap();
        s.set_profile(&ProfileParams { band: 6.0, ..Default::default() }, true);
        assert!(!file.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Réglages de caméra : retenus par caméra (identifiant stable : deux
    /// caméras du même nom ne se mélangent pas), écrits au relâchement du
    /// curseur, oubliés par « valeurs par défaut », lus avec tolérance ; ceux
    /// rangés sous le nom de la caméra sont repris sous son identifiant.
    #[test]
    fn reglages_par_camera() {
        let dir = scratch("settings-camera");
        let file = dir.join("settings.json");
        let mut s = Settings::load_from(&file);
        let (a, b) = ("usb-046d:0892-AAAA-0-0", "usb-046d:0892-BBBB-0-0");
        s.set_camera_control(a, "exposure_auto", 0, true);
        for v in [100, 150, 200] {
            s.set_camera_control(a, "exposure", v, false);
        }
        let saved = |uid: &str| Settings::load_from(&file).camera_controls(uid, "C920");
        assert_eq!(saved(a), [("exposure_auto".to_owned(), 0)], "rien d'écrit pendant le geste");
        s.set_camera_control(a, "exposure", 200, true);
        s.set_camera_control(b, "gain", 3, true);
        assert_eq!(saved(a), [("exposure".to_owned(), 200), ("exposure_auto".to_owned(), 0)]);
        assert_eq!(saved(b), [("gain".to_owned(), 3)], "même modèle, autre caméra");
        assert!(saved("autre").is_empty());
        s.clear_camera_controls(a);
        assert!(saved(a).is_empty());
        s.clear_camera_controls(b);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("\"gain\""));
        let mut t = Settings::parse(r#"{"camera_controls": {"a": {"gain": 2, "x": "?"}, "b": 3, "c": {}, "C920": {"focus": 40}}}"#);
        assert_eq!((t.camera_controls("a", "a"), t.camera_controls("b", "b")), (vec![("gain".to_owned(), 2)], vec![]));
        // Entrée rangée sous le nom : reprise une fois sous l'identifiant.
        assert_eq!(t.camera_controls(a, "C920"), [("focus".to_owned(), 40)]);
        assert!(t.camera_controls(b, "C920").is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Dossier neuf : rien n'est créé tant qu'aucun réglage ne change.
    #[test]
    fn dossier_neuf() {
        let dir = scratch("settings-neuf");
        let s = Settings::load_dir(&dir.join("absent"));
        assert_eq!(s.language, None);
        assert!(!dir.join("absent").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn chemin_non_utf8() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let bad_dir = Path::new("/photos").join(OsStr::from_bytes(b"caf\xe9"));
        let mut s = Settings::default();
        s.remember(p("/photos/a.jpg"));
        // Ni le fichier ni son dossier ne sont retenus ; les réglages restent enregistrables.
        s.remember(bad_dir.join("b.jpg"));
        assert!(!s.remember_dir_of(&bad_dir.join("c.png")));
        assert_eq!((s.recent.clone(), s.last_dir.clone()), (vec![p("/photos/a.jpg")], Some(p("/photos"))));
        assert!(s.to_json().is_ok());

        // Des réglages non enregistrables ne remplacent pas le fichier existant.
        let dir = scratch("settings-utf8");
        let file = dir.join("settings.json");
        s.save_to(&file).unwrap();
        let bad = Settings { last_dir: Some(bad_dir), ..s.clone() };
        assert!(bad.save_to(&file).is_err());
        assert_eq!(Settings::load_from(&file), at(&file, s));
        assert!(!file.with_extension("json.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
