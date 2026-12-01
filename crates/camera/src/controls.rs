//! Réglages de la caméra (exposition, gain, mise au point, balance des
//! blancs…), communs aux deux pilotes.
//!
//! Les lectures et écritures se font dans le fil de capture, entre deux
//! images : l'interface dépose ses demandes, le fil les applique puis publie
//! la nouvelle liste. Une erreur de réglage est retenue pour être affichée
//! mais n'arrête jamais le flux.

use meteroscope_i18n::tr;
use std::time::{Duration, Instant};

/// Nature d'un réglage et valeurs qu'il accepte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlKind {
    /// Entier de `min` à `max`, par pas de `step` (≥ 1) à partir de `min`.
    Range { min: i64, max: i64, step: i64 },
    /// Case à cocher : 0 ou 1.
    Bool,
    /// Choix parmi des valeurs nommées.
    Menu(Vec<(i64, String)>),
}

/// Un réglage proposé par la caméra ouverte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraControl {
    /// Identifiant stable d'un lancement à l'autre (« exposure », « gain »…
    /// pour les réglages connus, un identifiant du pilote sinon).
    pub id: String,
    /// Nom affiché : traduit pour les réglages connus, celui du pilote sinon.
    pub name: String,
    pub kind: ControlKind,
    pub value: i64,
    pub default: i64,
    /// Sans effet pour l'instant (réglé automatiquement par la caméra) :
    /// affiché grisé.
    pub inactive: bool,
    /// Pour une case « automatique » : les réglages manuels qu'elle rend
    /// inopérants quand elle est cochée (vide pour les autres réglages).
    pub governs: Vec<String>,
}

impl CameraControl {
    /// La valeur est-elle acceptée par ce réglage (dans la plage et sur le
    /// pas, parmi les choix du menu) ?
    pub fn accepts(&self, v: i64) -> bool {
        match &self.kind {
            ControlKind::Range { min, max, step } => (*min..=*max).contains(&v) && (v - min) % (*step).max(1) == 0,
            ControlKind::Bool => v == 0 || v == 1,
            ControlKind::Menu(items) => items.iter().any(|(k, _)| *k == v),
        }
    }

    /// Case « automatique » cochée.
    pub fn is_auto_on(&self) -> bool {
        !self.governs.is_empty() && self.value != 0
    }
}

/// Réglages connus : identifiant stable et nom traduit, dans l'ordre
/// d'affichage (les plus utiles à la mesure d'abord).
type Name = fn() -> &'static str;
const KNOWN: &[(&str, Name)] = &[
    ("exposure_auto", || tr!("camctl.exposure_auto")),
    ("exposure", || tr!("camctl.exposure")),
    ("exposure_basic", || tr!("camctl.exposure")),
    ("exposure_mode", || tr!("camctl.exposure_mode")),
    ("exposure_dynamic_framerate", || tr!("camctl.exposure_dynamic_framerate")),
    ("gain_auto", || tr!("camctl.gain_auto")),
    ("gain", || tr!("camctl.gain")),
    ("focus_auto", || tr!("camctl.focus_auto")),
    ("focus", || tr!("camctl.focus")),
    ("white_balance_auto", || tr!("camctl.white_balance_auto")),
    ("white_balance", || tr!("camctl.white_balance")),
    ("red_balance", || tr!("camctl.red_balance")),
    ("blue_balance", || tr!("camctl.blue_balance")),
    ("sharpness", || tr!("camctl.sharpness")),
    ("brightness", || tr!("camctl.brightness")),
    ("contrast", || tr!("camctl.contrast")),
    ("saturation", || tr!("camctl.saturation")),
    ("gamma", || tr!("camctl.gamma")),
    ("hue_auto", || tr!("camctl.hue_auto")),
    ("hue", || tr!("camctl.hue")),
    ("backlight", || tr!("camctl.backlight")),
    ("power_line", || tr!("camctl.power_line")),
    ("zoom", || tr!("camctl.zoom")),
    ("pan", || tr!("camctl.pan")),
    ("tilt", || tr!("camctl.tilt")),
    ("iris", || tr!("camctl.iris")),
];

/// Cases « automatique » et réglages manuels qu'elles commandent.
const AUTO: &[(&str, &[&str])] = &[
    // Pas l'iris : en priorité d'ouverture, l'exposition automatique le
    // laisse manuel (le pilote le signale inactif quand il ne l'est pas).
    ("exposure_auto", &["exposure", "exposure_basic"]),
    ("gain_auto", &["gain", "exposure_basic"]),
    ("focus_auto", &["focus"]),
    ("white_balance_auto", &["white_balance", "red_balance", "blue_balance"]),
    ("hue_auto", &["hue"]),
];

/// Nom traduit d'un réglage connu.
pub(crate) fn known_name(id: &str) -> Option<&'static str> {
    KNOWN.iter().find(|(k, _)| *k == id).map(|(_, name)| name())
}

/// Complète une liste brute du pilote : noms traduits, cases
/// « automatique » reliées à leurs réglages, réglages grisés quand leur
/// automatique est actif, ordre d'affichage.
pub(crate) fn finish(mut list: Vec<CameraControl>) -> Vec<CameraControl> {
    // Un même identifiant ne doit apparaître qu'une fois.
    let mut seen = std::collections::HashSet::new();
    list.retain(|c| seen.insert(c.id.clone()));
    for c in &mut list {
        if let Some(name) = known_name(&c.id) {
            c.name = name.to_owned();
        }
        if let Some((_, governs)) = AUTO.iter().find(|(id, _)| *id == c.id) {
            c.governs = governs.iter().map(|s| (*s).to_owned()).collect();
        }
    }
    // Un réglage commandé par une case « automatique » suit l'état de la
    // case (qui peut venir d'être changée, avant toute relecture) ; les
    // autres gardent l'état donné par le pilote.
    let autos: Vec<(Vec<String>, bool)> =
        list.iter().filter(|c| !c.governs.is_empty()).map(|c| (c.governs.clone(), c.is_auto_on())).collect();
    for c in &mut list {
        let mut governing = autos.iter().filter(|(g, _)| g.contains(&c.id)).peekable();
        if governing.peek().is_some() {
            c.inactive = governing.any(|(_, on)| *on);
        }
    }
    let rank = |c: &CameraControl| KNOWN.iter().position(|(k, _)| *k == c.id).unwrap_or(KNOWN.len());
    list.sort_by_key(rank);
    list
}

/// Demande de l'interface au fil de capture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Request {
    Set(String, i64),
    Reset,
}

/// Accès du fil de capture aux réglages de son périphérique.
pub(crate) trait Driver {
    /// Liste brute (noms du pilote) ; vide si la caméra n'en propose pas.
    fn query(&mut self) -> Vec<CameraControl>;
    fn write(&mut self, control: &CameraControl, value: i64) -> Result<(), String>;
}

/// Relecture périodique : les valeurs réglées par la caméra elle-même
/// (exposition automatique…) et l'état grisé suivent.
const REFRESH: Duration = Duration::from_secs(1);

/// Relecture après des écritures, une fois le geste fini (pas de transferts
/// USB à chaque image pendant le glissement d'un curseur).
const SETTLE: Duration = Duration::from_millis(300);

/// Écritures à faire, dans l'ordre.
///
/// Réglages demandés : les cases « automatique » d'abord (un réglage manuel
/// n'est accepté qu'une fois son automatique coupé), chaque réglage une
/// seule fois (la dernière demande gagne).
///
/// Valeurs par défaut (annulent les demandes précédentes) : automatiques
/// coupés, réglages manuels à leur défaut, puis automatiques à leur défaut ;
/// sans cela un réglage manuel commandé par un automatique actif garderait
/// sa valeur.
pub(crate) fn plan(requests: Vec<Request>, list: &[CameraControl]) -> Vec<(String, i64)> {
    let mut ops: Vec<(String, i64)> = Vec::new();
    let mut sets: Vec<(String, i64)> = Vec::new();
    for r in requests {
        match r {
            Request::Set(id, v) => {
                sets.retain(|(i, _)| *i != id);
                sets.push((id, v));
            }
            Request::Reset => {
                sets.clear();
                ops.clear();
                let autos = || list.iter().filter(|c| !c.governs.is_empty());
                ops.extend(autos().filter(|a| a.is_auto_on()).map(|a| (a.id.clone(), 0)));
                ops.extend(list.iter().filter(|c| c.governs.is_empty()).map(|c| (c.id.clone(), c.default)));
                ops.extend(autos().map(|a| (a.id.clone(), a.default)));
            }
        }
    }
    let is_auto = |id: &str| list.iter().any(|c| c.id == id && !c.governs.is_empty());
    sets.sort_by_key(|(id, _)| !is_auto(id));
    ops.extend(sets);
    ops
}

/// État des réglages tenu par le fil de capture.
#[derive(Default)]
pub(crate) struct Service {
    /// Dernière relecture complète (tentée, même si le pilote a échoué).
    last: Option<Instant>,
    /// Dernières écritures pas encore suivies d'une relecture.
    written: Option<Instant>,
}

impl Service {
    /// Applique les demandes en attente, ou relit les réglages si c'est le
    /// moment. Renvoie la nouvelle liste à publier, et l'erreur d'écriture
    /// éventuelle (`Some(None)` : écritures réussies, l'erreur précédente
    /// s'efface).
    pub(crate) fn run(
        &mut self,
        driver: &mut dyn Driver,
        requests: Vec<Request>,
        current: &[CameraControl],
    ) -> Option<(Vec<CameraControl>, Option<Option<String>>)> {
        let now = Instant::now();
        if !requests.is_empty() {
            let mut list = if current.is_empty() {
                self.last = Some(now);
                finish(driver.query())
            } else {
                current.to_vec()
            };
            let mut failed = None;
            for (id, v) in plan(requests, &list) {
                let Some(i) = list.iter().position(|c| c.id == id) else { continue };
                // Réglage disparu, hors plage, ou commandé par un automatique
                // actif : ignoré sans erreur.
                let governed = list.iter().any(|a| a.is_auto_on() && a.governs.contains(&id));
                if !list[i].accepts(v) || governed {
                    continue;
                }
                match driver.write(&list[i], v) {
                    Ok(()) => list[i].value = v,
                    Err(e) => failed = Some(format!("{} : {e}", list[i].name)),
                }
            }
            self.written = Some(Instant::now());
            // Les valeurs écrites, sans relire la caméra : la relecture
            // attend la fin du geste.
            return Some((finish(list), Some(failed)));
        }
        let due = self.last.is_none_or(|t| now.duration_since(t) >= REFRESH);
        let settled = self.written.is_some_and(|t| now.duration_since(t) >= SETTLE);
        if !due && !settled {
            return None;
        }
        // Horodaté avant d'interroger le pilote : s'il échoue (panique
        // rattrapée plus haut), la relecture n'est pas retentée à chaque image.
        self.last = Some(now);
        self.written = None;
        Some((finish(driver.query()), None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(id: &str, value: i64) -> CameraControl {
        CameraControl {
            id: id.into(),
            name: id.into(),
            kind: ControlKind::Range { min: 0, max: 100, step: 5 },
            value,
            default: 50,
            inactive: false,
            governs: vec![],
        }
    }

    fn switch(id: &str, on: bool) -> CameraControl {
        CameraControl { kind: ControlKind::Bool, value: on as i64, default: 1, ..range(id, 0) }
    }

    /// Caméra factice : retient les écritures, refuse un réglage manuel
    /// tant que son automatique est actif (comme UVC).
    struct Fake {
        list: Vec<CameraControl>,
        writes: Vec<(String, i64)>,
    }

    impl Driver for Fake {
        fn query(&mut self) -> Vec<CameraControl> {
            self.list.clone()
        }
        fn write(&mut self, c: &CameraControl, v: i64) -> Result<(), String> {
            if c.id == "broken" {
                return Err("refus".into());
            }
            self.writes.push((c.id.clone(), v));
            self.list.iter_mut().find(|x| x.id == c.id).unwrap().value = v;
            Ok(())
        }
    }

    #[test]
    fn valeurs_acceptees() {
        let c = range("gain", 0);
        assert!(c.accepts(0) && c.accepts(55) && c.accepts(100));
        assert!(!c.accepts(-5) && !c.accepts(101) && !c.accepts(52));
        let m = CameraControl { kind: ControlKind::Menu(vec![(0, "a".into()), (2, "b".into())]), ..c };
        assert!(m.accepts(2) && !m.accepts(1));
    }

    #[test]
    fn automatique_grise_et_ordonne() {
        meteroscope_i18n::set_language("fr");
        let l = finish(vec![range("v4l2-0x1234", 0), range("exposure", 10), switch("exposure_auto", true), range("gain", 0)]);
        let ids: Vec<&str> = l.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["exposure_auto", "exposure", "gain", "v4l2-0x1234"]);
        assert!(l[1].inactive && !l[2].inactive);
        assert_eq!(l[0].governs, ["exposure", "exposure_basic"]);
        assert_eq!(l[1].name, "Exposition");
        // Un nom inconnu reste celui du pilote.
        assert_eq!(l[3].name, "v4l2-0x1234");
    }

    /// Les réglages retenus : l'automatique est coupé avant d'écrire le
    /// manuel, un réglage disparu ou hors plage est ignoré, une erreur ne
    /// bloque pas les suivants.
    #[test]
    fn application_des_reglages() {
        meteroscope_i18n::set_language("fr");
        let mut cam = Fake {
            list: vec![range("exposure", 10), switch("exposure_auto", true), range("gain", 0), range("broken", 0)],
            writes: vec![],
        };
        let mut s = Service::default();
        let req = vec![
            Request::Set("exposure".into(), 35),
            Request::Set("gain".into(), 999),
            Request::Set("absent".into(), 1),
            Request::Set("broken".into(), 5),
            Request::Set("exposure_auto".into(), 0),
            Request::Set("exposure".into(), 40),
        ];
        let (list, err) = s.run(&mut cam, req, &[]).unwrap();
        assert_eq!(cam.writes, [("exposure_auto".to_owned(), 0), ("exposure".to_owned(), 40)]);
        assert!(err.unwrap().unwrap().contains("broken"));
        // Dégrisé tout de suite, sans attendre la relecture.
        assert!(!list.iter().find(|c| c.id == "exposure").unwrap().inactive);
        // Rien de demandé, geste pas encore fini : pas de relecture.
        assert!(s.run(&mut cam, vec![], &list).is_none());
    }

    /// Valeurs par défaut : un réglage manuel commandé par un automatique
    /// actif revient aussi à son défaut (automatique coupé le temps de
    /// l'écrire), puis l'automatique revient au sien.
    #[test]
    fn valeurs_par_defaut() {
        meteroscope_i18n::set_language("fr");
        let mut cam = Fake {
            list: vec![range("exposure", 10), switch("exposure_auto", true), range("gain", 0), range("broken", 0)],
            writes: vec![],
        };
        let mut s = Service::default();
        let list = finish(cam.query());
        assert!(list.iter().find(|c| c.id == "exposure").unwrap().inactive);
        let req = vec![Request::Set("gain".into(), 20), Request::Reset];
        let (list, err) = s.run(&mut cam, req, &list).unwrap();
        assert_eq!(err, Some(Some("broken : refus".to_owned())));
        let w = |id: &str, v| (id.to_owned(), v);
        assert_eq!(cam.writes, [w("exposure_auto", 0), w("exposure", 50), w("gain", 50), w("exposure_auto", 1)]);
        assert!(list.iter().find(|c| c.id == "exposure").unwrap().inactive);
        assert_eq!(list.iter().find(|c| c.id == "exposure").unwrap().value, 50);
    }

    /// Un pilote qui panique à la relecture n'est pas réinterrogé à chaque
    /// image.
    #[test]
    fn pilote_en_faute_pas_relu_a_chaque_image() {
        struct Panique(u32);
        impl Driver for Panique {
            fn query(&mut self) -> Vec<CameraControl> {
                self.0 += 1;
                panic!("pilote");
            }
            fn write(&mut self, _: &CameraControl, _: i64) -> Result<(), String> {
                Ok(())
            }
        }
        let mut d = Panique(0);
        let mut s = Service::default();
        for _ in 0..5 {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.run(&mut d, vec![], &[])));
        }
        assert_eq!(d.0, 1);
    }
}
