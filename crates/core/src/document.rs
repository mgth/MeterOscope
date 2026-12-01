use crate::adjust::ImageAdjust;
use crate::calibration::{Calibration, Scale};
use crate::crop::Crop;
use crate::geometry::Pt;
use crate::measure::{Measurement, Quantity, Shape, ShapeKind, PALETTE};
use crate::orientation::Orientation;
use crate::scale_bar::ScaleBarSettings;
use crate::perspective::{Homography, Perspective, order_quad};
use crate::stats::Stats;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const UNDO_LIMIT: usize = 200;

/// Rotation d'affichage normalisée, sans −0,000 000 1° après un calcul.
fn round_rotation(deg: f64) -> f64 {
    let d = crate::geometry::normalize_deg(deg);
    if d.abs() < 1e-9 { 0.0 } else { d }
}

/// Identité d'un document en mémoire, voir [`Document::uid`]. Chaque
/// document créé, lu ou copié en reçoit une nouvelle ; elle le suit quand on
/// le déplace ou l'échange (`mem::swap`) et survit à annuler/rétablir.
#[derive(Debug, PartialEq, Eq)]
struct DocUid(u64);

impl Default for DocUid {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl Clone for DocUid {
    /// Une copie est un autre document.
    fn clone(&self) -> Self {
        Self::default()
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_default_bar(v: &ScaleBarSettings) -> bool {
    *v == ScaleBarSettings::default()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Snapshot {
    measurements: Vec<Measurement>,
    calibration: Calibration,
    rotation: f64,
    orientation: Orientation,
    scale_bar: ScaleBarSettings,
    perspective: Option<Perspective>,
    crop: Option<Crop>,
    adjust: ImageAdjust,
}

/// L'ensemble des mesures posées sur une image, avec étalonnage,
/// sélection et historique annuler/rétablir.
///
/// Règle d'édition : appeler [`Document::checkpoint`] **une fois avant**
/// toute modification directe (`get_mut`, `calibration`, `measurements`),
/// p. ex. au début d'un glisser. `add`, `remove` et `clear` le font eux-mêmes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Document {
    pub measurements: Vec<Measurement>,
    pub calibration: Calibration,
    /// Rotation d'affichage de la photo (redressement), en degrés, positif =
    /// sens horaire à l'écran. L'image et les coordonnées des mesures ne
    /// changent pas : seule la vue pivote.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f64,
    /// Quarts de tour et miroirs appliqués à l'image depuis son chargement.
    /// Annulable comme le reste : l'application remet ses pixels dans cette
    /// orientation après une annulation. Non enregistrée, puisque le projet
    /// référence un fichier image déjà dans l'orientation mesurée.
    #[serde(skip)]
    pub orientation: Orientation,
    /// Barre d'échelle (affichage et coin) ; dessinée seulement si l'échelle est définie.
    /// Les réglages par défaut ne sont pas écrits : un document sans rien de
    /// nouveau garde la forme que lit la version 1.1.0.
    #[serde(default, skip_serializing_if = "is_default_bar")]
    pub scale_bar: ScaleBarSettings,
    /// Correction de perspective. Quand elle est présente, l'image de travail
    /// est la photo reprojetée (reconstruite à partir du fichier d'origine,
    /// qui n'est pas modifié) et les coordonnées des mesures sont en pixels
    /// de cette image corrigée.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perspective: Option<Perspective>,
    /// Recadrage de l'image de travail (après l'orientation et la correction
    /// de perspective). La photo n'est pas modifiée : l'image recadrée est
    /// reconstruite à la demande, et les coordonnées des mesures sont en
    /// pixels de cette image recadrée.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<Crop>,
    /// Réglage d'affichage (luminosité, contraste, niveaux de gris,
    /// inversion), propre à chaque image ; appliqué à l'écran et aux exports.
    #[serde(default, skip_serializing_if = "ImageAdjust::is_neutral")]
    pub adjust: ImageAdjust,
    /// Identifiant de la mesure sélectionnée.
    #[serde(skip)]
    pub selected: Option<u64>,
    next_id: u64,
    counters: BTreeMap<ShapeKind, u32>,
    #[serde(skip)]
    undo: Vec<Snapshot>,
    #[serde(skip)]
    redo: Vec<Snapshot>,
    /// Incrémenté à chaque modification enregistrée (pour « modifié non sauvegardé »).
    #[serde(skip)]
    revision: u64,
    /// Nombre d'étapes d'annulation posées ([`Document::checkpoint`]) :
    /// contrairement à la révision, une modification qui prolonge l'étape
    /// en cours ([`Document::touch`]) ne le fait pas avancer.
    #[serde(skip)]
    steps: u64,
    #[serde(skip)]
    uid: DocUid,
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            measurements: self.measurements.clone(),
            calibration: self.calibration.clone(),
            rotation: self.rotation,
            orientation: self.orientation,
            scale_bar: self.scale_bar,
            perspective: self.perspective.clone(),
            crop: self.crop.clone(),
            adjust: self.adjust,
        }
    }

    /// Enregistre l'état courant dans l'historique. À appeler avant une modification.
    pub fn checkpoint(&mut self) {
        self.undo.push(self.snapshot());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.revision += 1;
        self.steps += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Nombre d'étapes d'annulation posées depuis la création du document
    /// (ni annuler, ni rétablir, ni [`Document::touch`] ne le changent) :
    /// ce que la série date, une marque par étape.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Signale une modification directe qui prolonge le dernier pas
    /// d'annulation (rafale de flèches, réglage continu d'une couleur) : le
    /// document est modifié, sans nouveau point d'annulation.
    pub fn touch(&mut self) {
        self.revision += 1;
    }

    /// Identité de ce document en mémoire : deux documents distincts (images
    /// d'une série, flux caméra, copie) n'ont jamais la même, alors que leurs
    /// ids de mesures et leurs révisions se recoupent. Elle suit le document
    /// déplacé ou échangé, survit à annuler/rétablir, et change pour une copie
    /// (`clone`, [`Document::detached`]) ou un document relu.
    pub fn uid(&self) -> u64 {
        self.uid.0
    }

    fn restore(&mut self, s: Snapshot) {
        self.measurements = s.measurements;
        self.calibration = s.calibration;
        self.rotation = s.rotation;
        self.orientation = s.orientation;
        self.scale_bar = s.scale_bar;
        self.perspective = s.perspective;
        self.crop = s.crop;
        self.adjust = s.adjust;
        if self.selected.is_some_and(|id| self.get(id).is_none()) {
            self.selected = None;
        }
        self.revision += 1;
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else { return false };
        self.redo.push(self.snapshot());
        self.restore(s);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else { return false };
        self.undo.push(self.snapshot());
        self.restore(s);
        true
    }

    /// Copie du document sans son historique, comme s'il venait d'être
    /// ouvert : une capture reprend les mesures du flux caméra, pas les
    /// étapes qui y ont mené (Ctrl+Z doit défaire la capture, pas le flux).
    pub fn detached(&self) -> Self {
        Self { undo: vec![], redo: vec![], revision: 0, steps: 0, ..self.clone() }
    }

    /// L'image du document vient de changer de résolution d'un facteur `s`
    /// (même rapport d'aspect) et ses mesures ont suivi (voir
    /// [`crate::rescale`]) : l'historique suit aussi, pour qu'aucune
    /// annulation ne ramène des coordonnées de l'ancienne résolution.
    /// `absorb` : le changement a posé une étape annulable, qui est retirée
    /// (ce n'est pas une modification de l'utilisateur).
    pub fn rescale_history(&mut self, s: f64, absorb: bool) {
        if absorb {
            self.undo.pop();
            self.steps = self.steps.saturating_sub(1);
        }
        if !(s.is_finite() && s > 0.0) {
            return;
        }
        for snapshot in self.undo.iter_mut().chain(&mut self.redo) {
            for m in &mut snapshot.measurements {
                m.shape.map_points(|p| Pt::new(p.x * s, p.y * s));
            }
            if let Some(scale) = &mut snapshot.calibration.scale {
                scale.units_per_px /= s;
            }
        }
    }

    /// Change la rotation d'affichage (annulable). Renvoie `false` si rien ne change.
    pub fn set_rotation(&mut self, deg: f64) -> bool {
        let deg = crate::geometry::normalize_deg(deg);
        // Valeurs « rondes » : évite d'afficher −0,00° après un aller-retour.
        let deg = if deg.abs() < 1e-9 { 0.0 } else { deg };
        if !deg.is_finite() || deg == self.rotation {
            return false;
        }
        self.checkpoint();
        self.rotation = deg;
        true
    }

    /// Change les réglages de la barre d'échelle (annulable). Renvoie `false` si rien ne change.
    pub fn set_scale_bar(&mut self, settings: ScaleBarSettings) -> bool {
        if settings == self.scale_bar {
            return false;
        }
        self.checkpoint();
        self.scale_bar = settings;
        true
    }

    /// Remplace l'échelle (annulable), p. ex. par un préréglage. Renvoie
    /// `false` si elle ne change pas.
    pub fn set_scale(&mut self, scale: Option<crate::calibration::Scale>) -> bool {
        let same = match (&self.calibration.scale, &scale) {
            (Some(a), Some(b)) => crate::presets::same_scale(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        self.checkpoint();
        self.calibration.scale = scale;
        true
    }

    /// Remplace la correction de perspective (annulable, un seul point
    /// d'historique). Les mesures suivent : leurs points sont reportés de
    /// l'ancienne image de travail vers la nouvelle (voir [`Shape::reproject`]).
    /// Le redressement, relatif à l'ancienne image, est remis à zéro, et
    /// l'échelle, qui valait pour les anciens pixels, est remplacée par `scale`.
    /// Si la correction est la même et que seule l'échelle diffère (dimensions
    /// réelles ressaisies sur les mêmes coins), seule l'échelle est remplacée.
    /// Renvoie `false` si rien ne change.
    pub fn set_perspective(&mut self, perspective: Option<Perspective>, scale: Option<Scale>) -> bool {
        if perspective == self.perspective {
            // Sans correction ni avant ni après, l'étalonnage n'est pas concerné.
            if perspective.is_none() || scale == self.calibration.scale {
                return false;
            }
            self.checkpoint();
            self.calibration.scale = scale;
            return true;
        }
        let homography = |p: &Option<Perspective>| p.as_ref().map_or(Some(Homography::IDENTITY), Perspective::homography);
        let (Some(new), Some(back)) = (homography(&perspective), homography(&self.perspective).and_then(|h| h.inverse())) else {
            return false;
        };
        let map = new.after(&back);
        self.checkpoint();
        // Le recadrage était pris dans l'ancienne image corrigée : il est
        // retiré, les mesures repassent d'abord dans l'image d'avant recadrage.
        let crop = self.crop.take();
        let uncrop = |p: Pt| crop.as_ref().map_or(p, |c| c.unmap(p));
        for m in &mut self.measurements {
            m.shape.reproject(|p| {
                // Un point passé derrière la ligne de fuite n'a pas d'image : il reste en place.
                let p = uncrop(p);
                let q = map.apply(p);
                if q.x.is_finite() && q.y.is_finite() { q } else { p }
            });
        }
        self.perspective = perspective;
        self.rotation = 0.0;
        self.calibration.scale = scale;
        true
    }

    /// Corrige la perspective à partir des quatre coins `quad` d'un objet
    /// rectangulaire, cliqués dans un ordre quelconque sur l'image de travail
    /// (déjà corrigée ou non). `img` : taille de la photo d'origine. `real` :
    /// largeur et hauteur réelles de l'objet et leur unité, si elles sont
    /// connues ; elles fixent alors le rapport d'aspect et l'échelle, sinon le
    /// rapport est estimé et l'échelle reste à définir.
    /// Renvoie `false` (sans rien changer) si le quadrilatère est inutilisable.
    pub fn correct_perspective(&mut self, quad: [Pt; 4], img: (u32, u32), real: Option<(f64, f64, &str)>) -> bool {
        let Some(quad) = order_quad(quad, self.rotation) else { return false };
        // Coins dans l'image d'avant recadrage.
        let quad = match &self.crop {
            Some(c) => quad.map(|p| c.unmap(p)),
            None => quad,
        };
        // Coins dans la photo d'origine.
        let quad = match &self.perspective {
            Some(old) => match old.homography().and_then(|h| h.inverse()) {
                Some(back) => quad.map(|p| back.apply(p)),
                None => return false,
            },
            None => quad,
        };
        let positive = |v: f64| v.is_finite() && v > 0.0;
        let real = real.filter(|(w, h, unit)| positive(*w) && positive(*h) && !unit.trim().is_empty());
        let Some(p) = Perspective::from_quad(quad, img, real.map(|(w, h, _)| w / h)) else { return false };
        let scale = real.map(|(w, _, unit)| Scale { units_per_px: w / p.rect_size().0, unit: unit.trim().to_owned() });
        self.set_perspective(Some(p), scale)
    }

    /// Change le réglage d'affichage. `continuing` : le réglage prolonge le
    /// geste en cours (glisser d'un curseur), qui ne fait qu'un pas
    /// d'annulation ; sinon un nouveau pas est posé. Renvoie `false` si rien
    /// ne change.
    pub fn set_adjust(&mut self, adjust: ImageAdjust, continuing: bool) -> bool {
        let adjust = adjust.clamped();
        if adjust == self.adjust {
            return false;
        }
        if continuing && self.can_undo() {
            self.touch();
        } else {
            self.checkpoint();
        }
        self.adjust = adjust;
        true
    }

    /// Recadre l'image de travail (de taille `img`) au rectangle de coins
    /// opposés `a`, `b`, de bords orientés à `angle` degrés (voir
    /// [`Crop::from_rect`]), en un seul pas d'annulation. Les mesures suivent,
    /// y compris celles qui sortent du cadre (coordonnées hors de l'image) ;
    /// l'échelle ne change pas ; le redressement absorbe l'inclinaison du
    /// cadre (un cadre tracé sur la vue redressée donne une image droite).
    /// Renvoie `false` (sans rien changer) si le cadre est inutilisable ou
    /// couvre toute l'image.
    pub fn crop_to(&mut self, a: Pt, b: Pt, angle: f64, img: (u32, u32)) -> bool {
        self.crop_within(a, b, angle, img, None)
    }

    /// Comme [`Document::crop_to`], en refusant aussi un cadre qui, composé
    /// avec le recadrage existant, ne conviendrait pas à l'image d'avant
    /// recadrage de taille `base` ([`Crop::fits`]) : des recadrages inclinés
    /// successifs ne peuvent pas faire grossir l'image sans fin.
    pub fn crop_within(&mut self, a: Pt, b: Pt, angle: f64, img: (u32, u32), base: Option<(u32, u32)>) -> bool {
        let Some(c) = Crop::from_rect(a, b, angle, img) else { return false };
        let total = match &self.crop {
            Some(old) => old.then(&c),
            None => c.clone(),
        };
        if base.is_some_and(|base| !total.fits(base)) {
            return false;
        }
        self.checkpoint();
        for m in &mut self.measurements {
            m.shape.map_similar(|p| c.map(p), -c.angle, 1.0);
        }
        self.rotation = round_rotation(self.rotation + c.angle);
        self.crop = Some(total);
        true
    }

    /// Retire le recadrage (annulable) : l'image de travail redevient entière,
    /// les mesures et le redressement suivent. Renvoie `false` sans recadrage.
    pub fn remove_crop(&mut self) -> bool {
        let Some(c) = self.crop.clone() else { return false };
        self.checkpoint();
        for m in &mut self.measurements {
            m.shape.map_similar(|p| c.unmap(p), c.angle, 1.0);
        }
        self.rotation = round_rotation(self.rotation - c.angle);
        self.crop = None;
        true
    }

    /// Nouvel identifiant et nom suivant le compteur du type `kind` (« Longueur 3 »).
    fn next_name(&mut self, kind: ShapeKind) -> (u64, String) {
        self.next_id += 1;
        let n = self.counters.entry(kind).or_insert(0);
        *n += 1;
        (self.next_id, format!("{} {}", kind.label(), n))
    }

    /// Couleur attribuée d'office aux mesures du type `kind`.
    fn kind_color(kind: ShapeKind) -> [u8; 3] {
        PALETTE[ShapeKind::ALL.iter().position(|k| *k == kind).unwrap_or(0) % PALETTE.len()]
    }

    /// Ajoute une mesure (nom et couleur automatiques), la sélectionne et renvoie son id.
    pub fn add(&mut self, shape: Shape) -> u64 {
        self.checkpoint();
        let kind = shape.kind();
        let (id, name) = self.next_name(kind);
        let color = Self::kind_color(kind);
        self.measurements.push(Measurement { id, name, shape, color, visible: true, group: String::new() });
        self.selected = Some(id);
        id
    }

    /// Ajoute plusieurs mesures d'un coup (noms en série, couleur du type),
    /// annulables ensemble par un seul Ctrl+Z ; la sélection ne change pas.
    /// Renvoie leurs ids.
    pub fn add_many(&mut self, shapes: impl IntoIterator<Item = Shape>) -> Vec<u64> {
        let mut shapes = shapes.into_iter().peekable();
        if shapes.peek().is_none() {
            return vec![];
        }
        self.checkpoint();
        let mut ids = vec![];
        for shape in shapes {
            let kind = shape.kind();
            let (id, name) = self.next_name(kind);
            let color = Self::kind_color(kind);
            self.measurements.push(Measurement { id, name, shape, color, visible: true, group: String::new() });
            ids.push(id);
        }
        ids
    }

    /// Duplique les mesures `ids` en un seul pas d'annulation : chaque copie
    /// est décalée de `(dx, dy)` pixels image, garde la couleur, le groupe et
    /// la visibilité de l'original, et prend le nom suivant du compteur de
    /// son type. Les copies sont ajoutées en fin de liste, dans l'ordre du
    /// document ; la sélection passe à la copie de la mesure sélectionnée
    /// (sinon à la dernière copie). Renvoie les ids des copies.
    pub fn duplicate(&mut self, ids: &[u64], dx: f64, dy: f64) -> Vec<u64> {
        let originals: Vec<Measurement> = self.measurements.iter().filter(|m| ids.contains(&m.id)).cloned().collect();
        if originals.is_empty() {
            return vec![];
        }
        self.checkpoint();
        let mut copies = vec![];
        let mut selected = None;
        for m in originals {
            let (id, name) = self.next_name(m.shape.kind());
            let mut shape = m.shape;
            shape.translate(dx, dy);
            if self.selected == Some(m.id) {
                selected = Some(id);
            }
            self.measurements.push(Measurement { id, name, shape, ..m });
            copies.push(id);
        }
        self.selected = selected.or(copies.last().copied());
        copies
    }

    pub fn remove(&mut self, id: u64) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.checkpoint();
        self.measurements.retain(|m| m.id != id);
        if self.selected == Some(id) {
            self.selected = None;
        }
        true
    }

    /// Supprime toutes les mesures (l'étalonnage est conservé).
    pub fn clear(&mut self) {
        if self.measurements.is_empty() {
            return;
        }
        self.checkpoint();
        self.measurements.clear();
        self.selected = None;
    }

    pub fn get(&self, id: u64) -> Option<&Measurement> {
        self.measurements.iter().find(|m| m.id == id)
    }

    /// Accès mutable ; penser à [`Document::checkpoint`] avant de modifier.
    pub fn get_mut(&mut self, id: u64) -> Option<&mut Measurement> {
        self.measurements.iter_mut().find(|m| m.id == id)
    }

    pub fn selected(&self) -> Option<&Measurement> {
        self.selected.and_then(|id| self.get(id))
    }

    /// Nombre de marqueurs (comptage).
    pub fn marker_count(&self) -> usize {
        self.measurements.iter().filter(|m| m.shape.kind() == ShapeKind::Marker).count()
    }

    /// Statistiques par grandeur sur la valeur *principale* des mesures
    /// d'un même type : (type, grandeur, unité, stats).
    pub fn summary(&self) -> Vec<(ShapeKind, Quantity, String, Stats)> {
        let mut groups: BTreeMap<ShapeKind, (Quantity, String, Vec<f64>)> = BTreeMap::new();
        for m in &self.measurements {
            if let Some(v) = m.shape.values(&self.calibration).into_iter().next() {
                groups.entry(m.shape.kind()).or_insert_with(|| (v.quantity, v.unit.clone(), vec![])).2.push(v.value);
            }
        }
        groups
            .into_iter()
            .filter_map(|(k, (q, u, vals))| Stats::of(&vals).map(|s| (k, q, u, s)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Pt;

    #[test]
    fn add_undo_redo() {
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        let a = d.add(Shape::Length { a: Pt::new(0., 0.), b: Pt::new(3., 4.) });
        let b = d.add(Shape::Length { a: Pt::new(0., 0.), b: Pt::new(6., 8.) });
        assert_eq!(d.get(b).unwrap().name, "Longueur 2");
        assert_eq!(d.selected, Some(b));
        let s = d.summary();
        assert_eq!((s[0].3.n, s[0].3.mean), (2, 7.5));
        assert!(d.remove(a));
        assert_eq!(d.measurements.len(), 1);
        assert!(d.undo());
        assert_eq!(d.measurements.len(), 2);
        assert!(d.undo() && d.undo() && !d.undo());
        assert!(d.measurements.is_empty() && d.selected.is_none());
        assert!(d.redo() && d.redo());
        assert_eq!(d.measurements.len(), 2);
        assert!(d.set_rotation(-3.5) && !d.set_rotation(-3.5));
        assert!(d.undo());
        assert_eq!((d.rotation, d.measurements.len()), (0.0, 2));
        assert!(d.redo());
        assert_eq!(d.rotation, -3.5);
        assert!(d.set_rotation(363.5));
        assert_eq!(d.rotation, 3.5);
    }

    #[test]
    fn add_many_un_seul_annuler() {
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        let first = d.add(Shape::Area { pts: vec![Pt::new(0., 0.), Pt::new(1., 0.), Pt::new(0., 1.)] });
        let tri = |x: f64| Shape::Area { pts: vec![Pt::new(x, 0.), Pt::new(x + 2., 0.), Pt::new(x, 2.)] };
        assert!(d.add_many(std::iter::empty()).is_empty());
        let ids = d.add_many((0..300).map(|i| tri(i as f64)));
        assert_eq!((ids.len(), d.measurements.len(), d.selected), (300, 301, Some(first)));
        assert_eq!(d.get(ids[0]).unwrap().name, "Surface 2");
        assert_eq!(d.get(ids[299]).unwrap().name, "Surface 301");
        assert_eq!(d.get(ids[0]).unwrap().color, d.get(first).unwrap().color);
        assert_eq!(d.summary()[0].3.n, 301);
        assert!(d.undo());
        assert_eq!(d.measurements.len(), 1);
        assert!(d.redo());
        assert_eq!(d.measurements.len(), 301);
        // La numérotation continue après la série.
        let next = d.add(tri(0.));
        assert_eq!(d.get(next).unwrap().name, "Surface 302");
    }

    #[test]
    fn duplication_un_seul_annuler() {
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        let a = d.add(Shape::Length { a: Pt::new(0., 0.), b: Pt::new(3., 4.) });
        let c = d.add(Shape::Circle { center: Pt::new(10., 10.), edge: Pt::new(12., 10.) });
        let b = d.add(Shape::Length { a: Pt::new(5., 5.), b: Pt::new(6., 6.) });
        d.set_color(&[a], [1, 2, 3]);
        d.set_group(&[a, b], "pièce");
        d.set_visible(&[b], false);
        d.selected = Some(a);
        let before = d.measurements.clone();
        assert!(d.duplicate(&[], 1., 1.).is_empty() && d.duplicate(&[999], 1., 1.).is_empty());
        let copies = d.duplicate(&[b, a], 2., 3.);
        assert_eq!(copies.len(), 2);
        let (ca, cb) = (d.get(copies[0]).unwrap().clone(), d.get(copies[1]).unwrap().clone());
        // Ordre du document, noms au compteur, couleur, groupe et visibilité gardés.
        assert_eq!((ca.name.as_str(), cb.name.as_str()), ("Longueur 3", "Longueur 4"));
        assert_eq!((ca.color, ca.group.as_str(), ca.visible), ([1, 2, 3], "pièce", true));
        assert_eq!((cb.color, cb.group.as_str(), cb.visible), (d.get(b).unwrap().color, "pièce", false));
        assert_eq!(ca.shape, Shape::Length { a: Pt::new(2., 3.), b: Pt::new(5., 7.) });
        assert_eq!(d.selected, Some(copies[0]));
        assert!(d.get(c).is_some() && d.measurements.len() == 5);
        // Un seul Ctrl+Z défait la duplication ; Ctrl+Y la refait.
        assert!(d.undo());
        assert_eq!(d.measurements, before);
        // La copie sélectionnée a disparu : plus de sélection (comme après l'annulation d'un ajout).
        assert_eq!(d.selected, None);
        assert!(d.redo());
        assert_eq!(d.measurements.len(), 5);
        // Une couleur hors palette passe telle quelle dans le projet (JSON).
        let back: Document = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back.get(copies[0]).unwrap().color, [1, 2, 3]);
        // Le compteur continue après les copies.
        let next = d.add(Shape::Length { a: Pt::new(0., 0.), b: Pt::new(1., 0.) });
        assert_eq!(d.get(next).unwrap().name, "Longueur 5");
    }

    #[test]
    fn identite_stable_et_distincte() {
        meteroscope_i18n::set_language("fr");
        let mut a = Document::new();
        let mut b = Document::new();
        assert_ne!(a.uid(), b.uid());
        let ua = a.uid();
        a.add(Shape::Marker { p: Pt::new(1., 1.) });
        assert!(a.undo() && a.redo());
        assert_eq!(a.uid(), ua, "annuler/rétablir garde l'identité");
        std::mem::swap(&mut a, &mut b);
        assert_eq!(b.uid(), ua, "l'identité suit le document échangé");
        assert_ne!(b.clone().uid(), ua);
        assert_ne!(b.detached().uid(), ua);
        let back: Document = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_ne!(back.uid(), ua);
        let r = b.revision();
        b.touch();
        assert_eq!((b.revision(), b.can_undo()), (r + 1, true));
    }

    #[test]
    fn same_corners_new_dimensions_change_the_scale() {
        meteroscope_i18n::set_language("fr");
        // Rectangle vu de face, 200 × 100 px.
        let quad = [Pt::new(100., 100.), Pt::new(300., 100.), Pt::new(300., 200.), Pt::new(100., 200.)];
        let mut d = Document::new();
        let side = d.add(Shape::Length { a: quad[0], b: quad[1] });
        let value = |d: &Document| d.get(side).unwrap().shape.values(&d.calibration)[0].clone();
        assert!(d.correct_perspective(quad, (400, 300), Some((20.0, 10.0, "mm"))));
        assert!((value(&d).value - 20.0).abs() < 1e-9 && value(&d).unit == "mm");
        let dst = d.perspective.clone().unwrap().dst;
        d.set_rotation(3.0);

        // Mêmes coins, autre unité : la géométrie ne bouge pas, l'échelle si.
        let corrected = d.perspective.clone();
        assert!(d.correct_perspective(dst, (400, 300), Some((2.0, 1.0, "cm"))));
        assert_eq!(d.perspective, corrected);
        assert!((value(&d).value - 2.0).abs() < 1e-9 && value(&d).unit == "cm");
        assert_eq!(d.rotation, 3.0, "le redressement n'a pas de raison de changer");
        // Dimension deux fois trop petite, même rapport : on peut la corriger.
        assert!(d.correct_perspective(dst, (400, 300), Some((4.0, 2.0, "cm"))));
        assert!((value(&d).value - 4.0).abs() < 1e-9);
        // Rien de nouveau : rien à annuler.
        assert!(!d.correct_perspective(dst, (400, 300), Some((4.0, 2.0, "cm"))));

        // Chaque changement d'étalonnage s'annule seul.
        assert!(d.undo());
        assert!((value(&d).value - 2.0).abs() < 1e-9 && value(&d).unit == "cm");
        assert!(d.undo());
        assert!((value(&d).value - 20.0).abs() < 1e-9 && value(&d).unit == "mm");
        assert_eq!(d.perspective, corrected);

        // Retirer une correction absente ne touche pas à l'étalonnage.
        let mut plain = Document::new();
        plain.calibration.set_from_reference(10.0, 1.0, "mm");
        assert!(!plain.set_perspective(None, None));
        assert!(plain.calibration.is_calibrated());
    }

    #[test]
    fn perspective_correction_is_undoable() {
        meteroscope_i18n::set_language("fr");
        // Plaque de 200 × 100 mm photographiée de biais.
        let quad = [Pt::new(150., 120.), Pt::new(620., 180.), Pt::new(560., 470.), Pt::new(90., 380.)];
        let mut d = Document::new();
        d.calibration.set_from_reference(10.0, 1.0, "mm");
        d.set_rotation(4.0);
        // Diagonale de la plaque, et une mesure sur son grand côté.
        let diag = d.add(Shape::Length { a: quad[0], b: quad[2] });
        let side = d.add(Shape::Length { a: quad[0], b: quad[1] });
        let before = d.clone();

        // Quadrilatère inutilisable : rien ne change.
        assert!(!d.correct_perspective([quad[0]; 4], (800, 600), None));
        assert!(d.perspective.is_none() && d.measurements == before.measurements);

        // Coins cliqués dans le désordre, dimensions réelles connues.
        assert!(d.correct_perspective([quad[2], quad[0], quad[3], quad[1]], (800, 600), Some((200.0, 100.0, " mm "))));
        assert_eq!(d.rotation, 0.0);
        let value = |d: &Document, id| d.get(id).unwrap().shape.values(&d.calibration)[0].clone();
        assert!((value(&d, side).value - 200.0).abs() < 1e-6 && value(&d, side).unit == "mm");
        assert!((value(&d, diag).value - 200f64.hypot(100.0)).abs() < 1e-6);

        // Deuxième correction sur l'image déjà corrigée, sans dimensions :
        // la plaque reste un rectangle, l'échelle est à redéfinir.
        let dst = d.perspective.clone().unwrap().dst;
        assert!(d.correct_perspective(dst, (800, 600), None));
        assert!(!d.calibration.is_calibrated());
        let (s, g) = (value(&d, side).value, value(&d, diag).value);
        let p = d.perspective.clone().unwrap();
        let (w, h) = p.rect_size();
        assert!((s - w).abs() < 1e-6 && (g - w.hypot(h)).abs() < 1e-6);
        assert!(p.src.iter().zip(&quad).all(|(a, b)| a.dist(*b) < 1e-6), "coins ramenés dans la photo d'origine");

        // Retrait : les mesures reviennent à leur place dans la photo.
        assert!(d.set_perspective(None, None) && !d.set_perspective(None, None));
        let Shape::Length { a, b } = d.get(diag).unwrap().shape else { panic!() };
        assert!(a.dist(quad[0]) < 1e-6 && b.dist(quad[2]) < 1e-6);

        // Trois annulations ramènent l'état d'avant, redressement et échelle compris.
        assert!(d.undo() && d.undo() && d.undo());
        assert_eq!((d.measurements.clone(), d.rotation, d.perspective.clone()), (before.measurements.clone(), 4.0, None));
        assert_eq!(d.calibration, before.calibration);
        assert!(d.redo());
        assert!(d.perspective.is_some());
    }

    #[test]
    fn rectangle_follows_the_correction() {
        meteroscope_i18n::set_language("fr");
        // Un rectangle penché, déplacé par une similitude (quart de tour +
        // échelle 2) : il garde ses proportions et suit la rotation.
        let mut shape = Shape::Rect { a: Pt::new(10., 10.), b: Pt::new(50., 40.), angle: 20.0 };
        let (w, h) = crate::geometry::rect_size(Pt::new(10., 10.), Pt::new(50., 40.), 20.0);
        shape.reproject(|p| Pt::new(-2.0 * p.y, 2.0 * p.x));
        let Shape::Rect { a, b, angle } = shape else { panic!() };
        let (w2, h2) = crate::geometry::rect_size(a, b, angle);
        assert!((w2 - 2.0 * w).abs() < 1e-9 && (h2 - 2.0 * h).abs() < 1e-9, "{w} × {h} → {w2} × {h2}");
        let Shape::Rect { angle, .. } = shape else { panic!() };
        assert!((angle - 110.0).abs() < 1e-9, "{angle}");
    }

    #[test]
    fn scale_bar_settings_undo_and_old_files() {
        use crate::scale_bar::Corner;
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        assert_eq!(d.scale_bar, ScaleBarSettings { visible: true, corner: Corner::BottomRight });
        let hidden = ScaleBarSettings { visible: false, ..d.scale_bar };
        assert!(d.set_scale_bar(hidden) && !d.set_scale_bar(hidden));
        assert!(d.set_scale_bar(ScaleBarSettings { corner: Corner::TopLeft, ..hidden }));
        assert!(d.undo());
        assert_eq!(d.scale_bar, hidden);
        assert!(d.undo() && !d.can_undo());
        assert!(d.scale_bar.visible);
        assert!(d.redo() && d.redo());
        assert_eq!(d.scale_bar.corner, Corner::TopLeft);
        // Aller-retour JSON, et ancien document sans le champ : valeurs par défaut.
        let back: Document = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back.scale_bar, d.scale_bar);
        let old: Document =
            serde_json::from_str(r#"{"measurements":[],"calibration":{"scale":null},"next_id":0,"counters":{}}"#).unwrap();
        assert_eq!(old.scale_bar, ScaleBarSettings::default());
        let partial: Document = serde_json::from_str(
            r#"{"measurements":[],"calibration":{"scale":null},"scale_bar":{"corner":"TopRight"},"next_id":0,"counters":{}}"#,
        )
        .unwrap();
        assert_eq!(partial.scale_bar, ScaleBarSettings { visible: true, corner: Corner::TopRight });
    }

    fn length_of(d: &Document, id: u64) -> f64 {
        d.get(id).unwrap().shape.values(&d.calibration)[0].value
    }

    /// Recadrer : un seul pas d'annulation, les mesures suivent (y compris
    /// hors du cadre), l'échelle et les valeurs ne changent pas.
    #[test]
    fn recadrage_annulable_mesures_et_echelle_suivent() {
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        d.calibration.scale = Some(Scale { units_per_px: 0.5, unit: "mm".into() });
        let inside = d.add(Shape::Length { a: Pt::new(20., 30.), b: Pt::new(50., 70.) });
        let outside = d.add(Shape::Marker { p: Pt::new(5., 5.) });
        let rect = d.add(Shape::Rect { a: Pt::new(12., 22.), b: Pt::new(40., 60.), angle: 0.0 });
        let before = (length_of(&d, inside), d.revision());
        assert!(d.crop_to(Pt::new(10., 20.), Pt::new(90., 80.), 0.0, (100, 100)));
        assert_eq!(d.crop, Some(Crop { origin: Pt::new(10., 20.), angle: 0.0, size: (80, 60) }));
        assert!((length_of(&d, inside) - before.0).abs() < 1e-12, "même longueur en mm");
        assert_eq!(d.calibration.scale.as_ref().unwrap().units_per_px, 0.5);
        // La mesure hors du cadre est gardée, en coordonnées négatives.
        assert_eq!(d.get(outside).unwrap().shape, Shape::Marker { p: Pt::new(-5., -15.) });
        assert_eq!(d.get(rect).unwrap().shape, Shape::Rect { a: Pt::new(2., 2.), b: Pt::new(30., 40.), angle: 0.0 });
        assert!(d.revision() > before.1);
        // Un second recadrage se compose avec le premier.
        assert!(d.crop_to(Pt::new(5., 5.), Pt::new(25., 15.), 0.0, (80, 60)));
        assert_eq!(d.crop, Some(Crop { origin: Pt::new(15., 25.), angle: 0.0, size: (20, 10) }));
        assert_eq!(d.get(outside).unwrap().shape, Shape::Marker { p: Pt::new(-10., -20.) });
        assert!(d.undo());
        assert_eq!(d.crop.as_ref().unwrap().size, (80, 60));
        assert!(d.undo());
        assert_eq!(d.crop, None);
        assert_eq!(d.get(outside).unwrap().shape, Shape::Marker { p: Pt::new(5., 5.) });
        // Cadre vide ou couvrant toute l'image : refusé, sans pas d'annulation.
        let rev = d.revision();
        assert!(!d.crop_to(Pt::new(5., 5.), Pt::new(5.3, 50.), 0.0, (100, 100)));
        assert!(!d.crop_to(Pt::new(-1., -1.), Pt::new(101., 101.), 0.0, (100, 100)));
        assert_eq!(d.revision(), rev);
        // Retirer le recadrage remet tout en place.
        assert!(d.redo());
        assert!(d.remove_crop() && !d.remove_crop());
        assert_eq!(d.get(outside).unwrap().shape, Shape::Marker { p: Pt::new(5., 5.) });
        assert_eq!(d.get(inside).unwrap().shape, Shape::Length { a: Pt::new(20., 30.), b: Pt::new(50., 70.) });
    }

    /// Cadre tracé sur une vue redressée : l'image recadrée est droite, le
    /// redressement passe dans le recadrage, et revient en le retirant.
    #[test]
    fn recadrage_d_une_vue_redressee() {
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        d.set_rotation(12.0);
        let id = d.add(Shape::Length { a: Pt::new(40., 40.), b: Pt::new(70., 40.) });
        let rect = d.add(Shape::Rect { a: Pt::new(45., 45.), b: Pt::new(60., 70.), angle: -12.0 });
        let len = length_of(&d, id);
        // Rectangle tracé à l'écran : orienté à −rotation dans l'image.
        assert!(d.crop_to(Pt::new(30., 30.), Pt::new(80., 90.), -12.0, (100, 100)));
        assert_eq!(d.rotation, 0.0);
        assert_eq!(d.crop.as_ref().unwrap().angle, -12.0);
        assert!((length_of(&d, id) - len).abs() < 1e-9);
        // Un rectangle aligné sur la vue redressée l'est sur l'image recadrée.
        let Shape::Rect { angle, .. } = d.get(rect).unwrap().shape else { panic!() };
        assert!(angle.abs() < 1e-9);
        assert!(d.remove_crop());
        assert_eq!(d.rotation, 12.0);
        let Shape::Length { a, b } = d.get(id).unwrap().shape else { panic!() };
        assert!(a.dist(Pt::new(40., 40.)) < 1e-9 && b.dist(Pt::new(70., 40.)) < 1e-9);
    }

    /// Des cadres inclinés successifs ne font pas grossir l'image sans fin :
    /// un cadre dont la composition dépasserait l'emprise permise par l'image
    /// d'avant recadrage est refusé.
    #[test]
    fn recadrages_inclines_successifs_bornes() {
        let base = (100, 100);
        let mut d = Document::new();
        // Image déjà recadrée à 45°, presque à la limite permise.
        d.crop = Some(Crop { origin: Pt::new(50.0, -84.0), angle: 45.0, size: (190, 190) });
        assert!(d.crop.as_ref().unwrap().fits(base));
        // Nouveau cadre à 45° sur presque toute l'image recadrée : ~268 px de côté.
        let corner = |x, y| crate::geometry::from_frame(Pt::new(x, y), 45.0);
        let (a, b) = (corner(1.0, -133.0), corner(267.0, 133.0));
        let mut e = d.clone();
        assert!(!d.crop_within(a, b, 45.0, (190, 190), Some(base)));
        assert_eq!(d.crop.as_ref().unwrap().size, (190, 190), "rien n'a changé");
        // Sans borne connue (appel direct), il passerait.
        assert!(e.crop_to(a, b, 45.0, (190, 190)));
        assert!(!e.crop.as_ref().unwrap().fits(base));
    }

    /// Corriger la perspective d'une image recadrée : le recadrage (pris dans
    /// l'ancienne image) est retiré et les mesures repassent par la photo.
    #[test]
    fn perspective_apres_recadrage() {
        meteroscope_i18n::set_language("fr");
        let mut d = Document::new();
        let id = d.add(Shape::Marker { p: Pt::new(50., 50.) });
        assert!(d.crop_to(Pt::new(20., 20.), Pt::new(80., 80.), 0.0, (100, 100)));
        // Coins d'un carré dans l'image recadrée : la correction est l'identité
        // (à une translation près) dans la photo.
        let quad = [Pt::new(10., 10.), Pt::new(50., 10.), Pt::new(50., 50.), Pt::new(10., 50.)];
        assert!(d.correct_perspective(quad, (100, 100), Some((40.0, 40.0, "mm"))));
        assert_eq!(d.crop, None);
        let p = d.perspective.as_ref().unwrap();
        assert!(p.src[0].dist(Pt::new(30., 30.)) < 1e-9, "coins reportés dans la photo : {:?}", p.src);
        let Shape::Marker { p: m } = d.get(id).unwrap().shape else { panic!() };
        let expected = p.homography().unwrap().apply(Pt::new(50., 50.));
        assert!(m.dist(expected) < 1e-6);
        assert!(d.undo());
        assert!(d.crop.is_some() && d.perspective.is_none());
    }

    /// Réglage d'affichage : un geste (glisser) ne fait qu'un pas d'annulation.
    #[test]
    fn reglage_d_affichage_un_pas_par_geste() {
        let mut d = Document::new();
        let a = |b: f32| ImageAdjust { brightness: b, ..Default::default() };
        assert!(d.set_adjust(a(0.1), false));
        assert!(d.set_adjust(a(0.2), true));
        assert!(d.set_adjust(a(0.3), true));
        assert!(!d.set_adjust(a(0.3), true));
        assert!(d.set_adjust(ImageAdjust { invert: true, ..a(0.3) }, false));
        assert!(d.undo());
        assert_eq!(d.adjust, a(0.3));
        assert!(d.undo());
        assert!(d.adjust.is_neutral() && !d.can_undo());
        assert!(d.redo());
        assert_eq!(d.adjust, a(0.3));
    }

    /// Recadrage et réglage sont écrits seulement s'ils existent, et relus.
    #[test]
    fn recadrage_et_reglage_serialises() {
        let mut d = Document::new();
        let json = serde_json::to_value(&d).unwrap();
        assert!(json.get("crop").is_none() && json.get("adjust").is_none());
        d.crop_to(Pt::new(1., 2.), Pt::new(30., 40.), 0.0, (100, 100));
        d.set_adjust(ImageAdjust { contrast: 0.5, grayscale: true, ..Default::default() }, false);
        let back: Document = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!((back.crop, back.adjust), (d.crop.clone(), d.adjust));
    }
}
