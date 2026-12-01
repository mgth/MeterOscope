//! Recadrage de l'image de travail.
//!
//! Comme la correction de perspective, le recadrage ne modifie pas la photo :
//! [`Crop`] (enregistré dans le document) décrit l'image recadrée, reconstruite
//! à la demande à partir de l'image d'avant recadrage — la photo dans son
//! orientation, ou sa version corrigée de la perspective. Les coordonnées des
//! mesures sont alors en pixels de l'image recadrée.
//!
//! Le cadre peut être incliné : tracé sur une vue redressée, il suit
//! l'horizontale de l'écran, et l'image recadrée est la vue redressée (le
//! redressement passe dans le recadrage). C'est une similitude sans changement
//! d'échelle : l'échelle (unités par pixel) ne change pas. Un cadre droit à
//! coins entiers copie les pixels sans rééchantillonner.

use crate::geometry::{Pt, from_frame, normalize_deg, to_frame};
use serde::{Deserialize, Serialize};

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// Cadre de recadrage, dans l'image d'avant recadrage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Crop {
    /// Coin haut-gauche de l'image recadrée.
    pub origin: Pt,
    /// Orientation des bords de l'image recadrée, en degrés (0 : bords de l'image).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: f64,
    /// Taille de l'image recadrée, en pixels.
    pub size: (u32, u32),
}

/// Angle arrondi : pas de −0,000 000 1° après un aller-retour.
fn round_angle(a: f64) -> f64 {
    let a = normalize_deg(a);
    let r = a.round();
    if (a - r).abs() < 1e-9 { r } else { a }
}

/// Coordonnée arrondie à l'entier quand elle en est à un cheveu.
fn snap(v: f64) -> f64 {
    let r = v.round();
    if (v - r).abs() < 1e-6 { r } else { v }
}

impl Crop {
    /// Point de l'image d'avant recadrage → image recadrée.
    pub fn map(&self, p: Pt) -> Pt {
        to_frame(Pt::new(p.x - self.origin.x, p.y - self.origin.y), self.angle)
    }

    /// Point de l'image recadrée → image d'avant recadrage.
    pub fn unmap(&self, q: Pt) -> Pt {
        let p = from_frame(q, self.angle);
        Pt::new(p.x + self.origin.x, p.y + self.origin.y)
    }

    /// Le cadre est droit à coins entiers : l'image recadrée est une simple
    /// copie de pixels.
    pub fn is_exact(&self) -> bool {
        self.angle == 0.0 && self.origin.x.fract() == 0.0 && self.origin.y.fract() == 0.0
    }

    /// Cadre de coins opposés `a`, `b` et de bords orientés à `angle` degrés
    /// (comme un rectangle de mesure), dans une image de taille `img`. Un
    /// cadre droit est arrondi aux pixels entiers et limité à l'image ; un
    /// cadre incliné est gardé tel quel (ce qui dépasse de l'image est
    /// transparent). `None` si le cadre fait moins d'un pixel de côté, ou
    /// s'il couvre toute l'image (rien à recadrer).
    pub fn from_rect(a: Pt, b: Pt, angle: f64, img: (u32, u32)) -> Option<Self> {
        let angle = round_angle(angle);
        let (la, lb) = (to_frame(a, angle), to_frame(b, angle));
        let (mut x0, mut y0, mut x1, mut y1) = (la.x.min(lb.x), la.y.min(lb.y), la.x.max(lb.x), la.y.max(lb.y));
        if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
            return None;
        }
        let (iw, ih) = (img.0 as f64, img.1 as f64);
        if angle == 0.0 {
            (x0, y0) = (x0.round().clamp(0.0, iw), y0.round().clamp(0.0, ih));
            (x1, y1) = (x1.round().clamp(0.0, iw), y1.round().clamp(0.0, ih));
            if x0 == 0.0 && y0 == 0.0 && x1 == iw && y1 == ih {
                return None;
            }
        }
        let (w, h) = ((x1 - x0).round(), (y1 - y0).round());
        if !(w >= 1.0 && h >= 1.0) || w > u32::MAX as f64 || h > u32::MAX as f64 {
            return None;
        }
        let o = from_frame(Pt::new(x0, y0), angle);
        Some(Self { origin: Pt::new(snap(o.x), snap(o.y)), angle, size: (w as u32, h as u32) })
    }

    /// `self`, puis `next` (cadre pris dans l'image recadrée par `self`) :
    /// un seul cadre dans l'image d'avant recadrage.
    pub fn then(&self, next: &Crop) -> Crop {
        let o = self.unmap(next.origin);
        Crop { origin: Pt::new(snap(o.x), snap(o.y)), angle: round_angle(self.angle + next.angle), size: next.size }
    }

    /// Cadre utilisable (fini, non vide).
    pub fn is_valid(&self) -> bool {
        self.origin.x.is_finite() && self.origin.y.is_finite() && self.angle.is_finite() && self.size.0 > 0 && self.size.1 > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Pt, b: Pt) -> bool {
        a.dist(b) < 1e-9
    }

    #[test]
    fn cadre_droit_arrondi_et_limite_a_l_image() {
        let c = Crop::from_rect(Pt::new(10.4, 120.0), Pt::new(-5.0, 20.6), 0.0, (100, 80)).unwrap();
        assert_eq!(c, Crop { origin: Pt::new(0.0, 21.0), angle: 0.0, size: (10, 59) });
        assert!(c.is_exact());
        assert!(close(c.map(Pt::new(5.0, 30.0)), Pt::new(5.0, 9.0)));
        // Toute l'image, ou moins d'un pixel : rien à recadrer.
        assert!(Crop::from_rect(Pt::new(-3.0, -3.0), Pt::new(200.0, 200.0), 0.0, (100, 80)).is_none());
        assert!(Crop::from_rect(Pt::new(10.0, 10.0), Pt::new(10.2, 50.0), 0.0, (100, 80)).is_none());
    }

    #[test]
    fn cadre_incline_aller_retour() {
        let c = Crop::from_rect(Pt::new(30.0, 10.0), Pt::new(60.0, 70.0), -20.0, (100, 100)).unwrap();
        assert_eq!(c.angle, -20.0);
        assert!(!c.is_exact());
        let p = Pt::new(42.0, 37.5);
        assert!(close(c.unmap(c.map(p)), p));
        // Les coins du rectangle tombent sur les bords du cadre.
        for q in crate::geometry::rect_corners(Pt::new(30.0, 10.0), Pt::new(60.0, 70.0), -20.0).map(|p| c.map(p)) {
            assert!(q.x > -1e-6 && q.y > -1e-6 && q.x < c.size.0 as f64 + 1.0 && q.y < c.size.1 as f64 + 1.0, "{q:?}");
        }
    }

    /// Deux recadrages successifs valent un seul cadre.
    #[test]
    fn composition() {
        let first = Crop { origin: Pt::new(12.0, 7.0), angle: 15.0, size: (300, 200) };
        let second = Crop { origin: Pt::new(20.0, 30.0), angle: -5.0, size: (100, 50) };
        let both = first.then(&second);
        assert_eq!(both.size, (100, 50));
        assert!((both.angle - 10.0).abs() < 1e-12);
        for p in [Pt::new(0.0, 0.0), Pt::new(55.5, -3.0), Pt::new(400.0, 90.0)] {
            assert!(close(both.map(p), second.map(first.map(p))), "{p:?}");
        }
        // Deux cadres droits restent exacts.
        let a = Crop { origin: Pt::new(10.0, 5.0), angle: 0.0, size: (50, 50) };
        let b = Crop { origin: Pt::new(3.0, 4.0), angle: 0.0, size: (20, 20) };
        assert_eq!(a.then(&b), Crop { origin: Pt::new(13.0, 9.0), angle: 0.0, size: (20, 20) });
    }
}
