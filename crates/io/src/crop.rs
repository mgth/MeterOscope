//! Image de travail : la photo (dans son orientation) reprojetée par la
//! correction de perspective, puis recadrée (voir `meteroscope_core::crop`).

use crate::rotate::{Mapping, RotationFilter, remap};
use image::{Rgba, RgbaImage};
use meteroscope_core::{Crop, Document, Pt};

/// Chaque pixel de l'image recadrée va chercher sa couleur dans l'image
/// d'avant recadrage (cadre incliné).
struct Frame<'a> {
    src: (usize, usize),
    crop: &'a Crop,
}

impl Mapping for Frame<'_> {
    fn src(&self) -> (usize, usize) {
        self.src
    }
    fn out(&self) -> (usize, usize) {
        (self.crop.size.0 as usize, self.crop.size.1 as usize)
    }
    fn source(&self, i: usize, j: usize) -> (f64, f64) {
        let p = self.crop.unmap(Pt::new(i as f64 + 0.5, j as f64 + 0.5));
        (p.x, p.y)
    }
}

/// Image recadrée par `crop` ; hors de l'image d'origine, les pixels sont
/// transparents. Un cadre droit à coins entiers copie les pixels ; un cadre
/// incliné est rééchantillonné avec `filter` (`Shear` : Lanczos). `None` si
/// le cadre est inutilisable, ou démesuré pour cette image ([`Crop::fits`] :
/// projet ou session abîmés) : rien n'est alloué, on travaille sur l'image
/// entière.
pub fn crop_image(image: &RgbaImage, crop: &Crop, filter: RotationFilter) -> Option<RgbaImage> {
    if !crop.fits(image.dimensions()) || image.width() == 0 || image.height() == 0 {
        return None;
    }
    if !crop.is_exact() {
        let frame = Frame { src: (image.width() as usize, image.height() as usize), crop };
        return Some(remap(image, filter, &frame));
    }
    let (ox, oy) = (crop.origin.x as i64, crop.origin.y as i64);
    Some(RgbaImage::from_fn(crop.size.0, crop.size.1, |i, j| {
        let (x, y) = (ox + i as i64, oy + j as i64);
        if x >= 0 && y >= 0 && x < image.width() as i64 && y < image.height() as i64 {
            *image.get_pixel(x as u32, y as u32)
        } else {
            Rgba([0, 0, 0, 0])
        }
    }))
}

/// Image de travail du document `doc` à partir de sa photo `photo` (déjà dans
/// l'orientation du document) : corrigée de la perspective, puis recadrée.
/// `None` si le document n'a ni correction ni recadrage (la photo est alors
/// l'image de travail) ou s'ils sont inapplicables (projet abîmé) : on
/// travaille alors sur la photo.
pub fn work_image(photo: &RgbaImage, doc: &Document, filter: RotationFilter) -> Option<RgbaImage> {
    let flat = doc.perspective.as_ref().and_then(|p| crate::warp_perspective(photo, p, filter));
    let base = flat.as_ref().unwrap_or(photo);
    match doc.crop.as_ref().and_then(|c| crop_image(base, c, filter)) {
        Some(cropped) => Some(cropped),
        None => flat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_image(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 7) as u8, (y * 13) as u8, ((x * y) % 251) as u8, 255]))
    }

    /// Un cadre droit copie exactement les pixels ; ce qui dépasse est transparent.
    #[test]
    fn cadre_droit_exact() {
        let img = test_image(40, 30);
        let c = Crop { origin: Pt::new(5.0, 7.0), angle: 0.0, size: (10, 8) };
        let out = crop_image(&img, &c, RotationFilter::Bicubic).unwrap();
        assert_eq!(out.dimensions(), (10, 8));
        assert_eq!(out.get_pixel(0, 0), img.get_pixel(5, 7));
        assert_eq!(out.get_pixel(9, 7), img.get_pixel(14, 14));
        let over = Crop { origin: Pt::new(35.0, -2.0), angle: 0.0, size: (10, 5) };
        let out = crop_image(&img, &over, RotationFilter::Bicubic).unwrap();
        assert_eq!(out.get_pixel(0, 2), img.get_pixel(35, 0));
        assert_eq!(out.get_pixel(0, 0)[3], 0);
        assert_eq!(out.get_pixel(9, 4)[3], 0);
    }

    /// Un cadre démesuré (fichier abîmé) est ignoré sans rien allouer : on
    /// travaille sur la photo.
    #[test]
    fn cadre_demesure_ignore() {
        let img = test_image(40, 30);
        let huge = Crop { origin: Pt::new(-10.0, -10.0), angle: 2.0, size: (150_000, 80_000) };
        assert!(crop_image(&img, &huge, RotationFilter::Bicubic).is_none());
        let straight = Crop { angle: 0.0, origin: Pt::new(0.0, 0.0), ..huge.clone() };
        assert!(crop_image(&img, &straight, RotationFilter::Bicubic).is_none());
        let mut doc = Document::new();
        doc.crop = Some(huge);
        assert!(work_image(&img, &doc, RotationFilter::Bicubic).is_none());
    }

    /// Un cadre incliné rééchantillonne : un repère de la photo se retrouve
    /// là où `Crop::map` l'envoie.
    #[test]
    fn cadre_incline_suit_la_similitude() {
        let mut img = RgbaImage::from_pixel(120, 120, Rgba([255, 255, 255, 255]));
        for y in 58..63 {
            for x in 78..83 {
                img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
        let c = Crop::from_rect(Pt::new(30.0, 20.0), Pt::new(100.0, 100.0), 25.0, (120, 120)).unwrap();
        let out = crop_image(&img, &c, RotationFilter::Lanczos3).unwrap();
        assert_eq!(out.dimensions(), c.size);
        let q = c.map(Pt::new(80.5, 60.5));
        assert!(out.get_pixel(q.x as u32, q.y as u32)[0] < 60, "repère au bon endroit");
    }
}
