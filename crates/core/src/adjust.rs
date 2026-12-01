//! Réglages d'affichage d'une image : luminosité, contraste, niveaux de gris,
//! inversion. Non destructifs : la photo n'est pas modifiée, le réglage est
//! enregistré dans le document de chaque image et appliqué à l'écran et aux
//! exports. Les mesures qui lisent les pixels (profil d'intensité, détection)
//! travaillent sur l'image non réglée.

use serde::{Deserialize, Serialize};

/// Réglage d'affichage d'une image (neutre par défaut).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageAdjust {
    /// Luminosité dans [-1, 1], 0 = neutre.
    #[serde(skip_serializing_if = "is_zero")]
    pub brightness: f32,
    /// Contraste dans [-1, 1], 0 = neutre.
    #[serde(skip_serializing_if = "is_zero")]
    pub contrast: f32,
    /// Affichage en niveaux de gris (luminance).
    #[serde(skip_serializing_if = "is_false")]
    pub grayscale: bool,
    /// Négatif (après luminosité et contraste).
    #[serde(skip_serializing_if = "is_false")]
    pub invert: bool,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn is_false(v: &bool) -> bool {
    !*v
}

impl ImageAdjust {
    /// Aucun réglage : l'image s'affiche telle quelle.
    pub fn is_neutral(&self) -> bool {
        *self == Self::default()
    }

    /// Valeurs ramenées dans leurs bornes (projet modifié à la main).
    pub fn clamped(self) -> Self {
        let c = |v: f32| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
        Self { brightness: c(self.brightness), contrast: c(self.contrast), ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutre_et_bornes() {
        assert!(ImageAdjust::default().is_neutral());
        assert!(!ImageAdjust { invert: true, ..Default::default() }.is_neutral());
        let a = ImageAdjust { brightness: 3.0, contrast: f32::NAN, ..Default::default() }.clamped();
        assert_eq!((a.brightness, a.contrast), (1.0, 0.0));
    }

    /// Seuls les réglages actifs sont écrits ; un champ absent vaut neutre.
    #[test]
    fn serialisation_compacte() {
        let a = ImageAdjust { contrast: 0.25, grayscale: true, ..Default::default() };
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(json, r#"{"contrast":0.25,"grayscale":true}"#);
        assert_eq!(serde_json::from_str::<ImageAdjust>(&json).unwrap(), a);
        assert_eq!(serde_json::from_str::<ImageAdjust>("{}").unwrap(), ImageAdjust::default());
    }
}
