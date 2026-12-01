//! Rotations / miroirs (image + mesures) et réglage d'affichage (luminosité,
//! contraste, niveaux de gris, inversion).

use crate::Transform;
use image::{RgbaImage, imageops};
use meteroscope_core::{Crop, Document, ImageAdjust, Orientation, Pt, Shape};

/// Image du point `p` (coordonnées continues : le pixel (i, j) couvre
/// [i, i+1] × [j, j+1]) pour une image de taille `w`×`h` *avant* transformation.
pub fn transform_point(p: Pt, w: f64, h: f64, t: Transform) -> Pt {
    match t {
        // Sens horaire : le bord gauche devient le haut.
        Transform::RotateRight => Pt::new(h - p.y, p.x),
        Transform::RotateLeft => Pt::new(p.y, w - p.x),
        Transform::FlipHorizontal => Pt::new(w - p.x, p.y),
        Transform::FlipVertical => Pt::new(p.x, h - p.y),
    }
}

/// Pas d'orientation correspondant à une transformation.
fn step(t: Transform) -> Orientation {
    match t {
        Transform::RotateRight => Orientation::ROTATE_RIGHT,
        Transform::RotateLeft => Orientation::ROTATE_LEFT,
        Transform::FlipHorizontal => Orientation::FLIP_HORIZONTAL,
        Transform::FlipVertical => Orientation::FLIP_VERTICAL,
    }
}

/// Transformations qui amènent une image dans l'orientation `o`, dans
/// l'ordre où les appliquer (pour rejouer une orientation sur un fichier relu).
pub fn orientation_transforms(o: Orientation) -> Vec<Transform> {
    let mut steps = Vec::new();
    if o.mirrored() {
        steps.push(Transform::FlipHorizontal);
    }
    match o.quarters() {
        1 => steps.push(Transform::RotateRight),
        2 => steps.extend([Transform::RotateRight, Transform::RotateRight]),
        3 => steps.push(Transform::RotateLeft),
        _ => {}
    }
    steps
}

/// Image amenée dans l'orientation `o` (miroir horizontal, puis quarts de tour).
pub fn orient_image(image: &RgbaImage, o: Orientation) -> RgbaImage {
    let flipped;
    let base = if o.mirrored() {
        flipped = imageops::flip_horizontal(image);
        &flipped
    } else {
        image
    };
    match o.quarters() {
        1 => imageops::rotate90(base),
        2 => imageops::rotate180(base),
        3 => imageops::rotate270(base),
        _ => base.clone(),
    }
}

/// Remet les pixels en accord avec le document après une annulation ou un
/// rétablissement : `applied` est l'orientation dans laquelle se trouve
/// `image`. Renvoie l'image réorientée, ou `None` si elle l'est déjà.
pub fn sync_orientation(image: &RgbaImage, applied: &mut Orientation, doc: &Document) -> Option<RgbaImage> {
    if *applied == doc.orientation {
        return None;
    }
    let out = orient_image(image, applied.to(doc.orientation));
    *applied = doc.orientation;
    Some(out)
}

pub fn apply_transform(image: &RgbaImage, doc: &mut Document, t: Transform) -> RgbaImage {
    let out = orient_image(image, step(t));
    let (mut w, mut h) = (image.width() as f64, image.height() as f64);
    // Un miroir inverse le sens du redressement (l'image redressée reste droite) ;
    // un quart de tour le conserve.
    let flip = matches!(t, Transform::FlipHorizontal | Transform::FlipVertical);
    // Toujours une étape d'historique, même sans mesure : l'orientation des
    // pixels en fait partie, et elle doit s'annuler avec le reste.
    doc.checkpoint();
    // Perspective corrigée : `image` est la photo d'origine, les mesures
    // sont dans l'image corrigée. Celle-ci subit la même transformation
    // si les coins suivent, chacun dans son image.
    if let Some(p) = &mut doc.perspective {
        let (cw, ch) = (p.size.0 as f64, p.size.1 as f64);
        p.src = p.src.map(|q| transform_point(q, w, h, t));
        p.dst = p.dst.map(|q| transform_point(q, cw, ch, t));
        if matches!(t, Transform::RotateLeft | Transform::RotateRight) {
            p.size = (p.size.1, p.size.0);
        }
        (w, h) = (cw, ch);
    }
    // Recadrage : le cadre suit l'image d'avant recadrage, les mesures sont
    // dans l'image recadrée, qui subit la même transformation.
    if let Some(c) = &mut doc.crop {
        let (cw, ch) = (c.size.0 as f64, c.size.1 as f64);
        *c = transform_crop(c, w, h, t);
        (w, h) = (cw, ch);
    }
    for m in &mut doc.measurements {
        m.shape.map_points(|p| transform_point(p, w, h, t));
        // Le miroir inverse aussi l'orientation d'un rectangle.
        if let (true, Shape::Rect { angle, .. }) = (flip, &mut m.shape) {
            *angle = -*angle;
        }
    }
    if flip {
        doc.rotation = -doc.rotation;
    }
    doc.orientation = doc.orientation.then(step(t));
    out
}

/// Cadre `c` (pris dans une image `w`×`h`) après la transformation `t` de
/// cette image et de l'image recadrée : le coin qui devient le haut-gauche de
/// l'image recadrée transformée, et la direction de son bord haut.
fn transform_crop(c: &Crop, w: f64, h: f64, t: Transform) -> Crop {
    let (cw, ch) = (c.size.0 as f64, c.size.1 as f64);
    let size = match t {
        Transform::RotateLeft | Transform::RotateRight => (c.size.1, c.size.0),
        _ => c.size,
    };
    let corners = [Pt::new(0.0, 0.0), Pt::new(cw, 0.0), Pt::new(cw, ch), Pt::new(0.0, ch)];
    // Coin de l'image recadrée qui arrive en `target` après la transformation.
    let corner = |target: Pt| {
        let k = corners.iter().min_by(|a, b| transform_point(**a, cw, ch, t).dist(target).total_cmp(&transform_point(**b, cw, ch, t).dist(target)));
        transform_point(c.unmap(*k.unwrap()), w, h, t)
    };
    let (o, x) = (corner(Pt::new(0.0, 0.0)), corner(Pt::new(size.0 as f64, 0.0)));
    let angle = meteroscope_core::geometry::direction_deg(o, x);
    let r = angle.round();
    let angle = if (angle - r).abs() < 1e-9 { r } else { angle };
    let snap = |v: f64| if (v - v.round()).abs() < 1e-6 { v.round() } else { v };
    Crop { origin: Pt::new(snap(o.x), snap(o.y)), angle: if angle == -180.0 { 180.0 } else { angle }, size }
}

/// Table de correspondance luminosité/contraste.
fn lut(brightness: f32, contrast: f32) -> [u8; 256] {
    let b = brightness.clamp(-1.0, 1.0) * 0.5;
    // Pente : 0 (gris uniforme) à -1, 1 à 0, très forte vers +1.
    let c = contrast.clamp(-1.0, 0.98);
    let slope = ((c + 1.0) * std::f32::consts::FRAC_PI_4).tan();
    let mut t = [0u8; 256];
    for (i, v) in t.iter_mut().enumerate() {
        let x = i as f32 / 255.0;
        let y = (x - 0.5) * slope + 0.5 + b;
        *v = (y * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    t
}

pub fn adjust(image: &RgbaImage, brightness: f32, contrast: f32) -> RgbaImage {
    adjust_image(image, &ImageAdjust { brightness, contrast, ..Default::default() })
}

/// Image réglée par `a` : niveaux de gris (luminance), puis luminosité et
/// contraste, puis négatif ; l'alpha est conservé.
pub fn adjust_image(image: &RgbaImage, a: &ImageAdjust) -> RgbaImage {
    let mut out = image.clone();
    if a.is_neutral() {
        return out;
    }
    let mut t = lut(a.brightness, a.contrast);
    if a.invert {
        for v in &mut t {
            *v = 255 - *v;
        }
    }
    let gray = a.grayscale;
    let apply = |chunk: &mut [u8]| {
        for px in chunk.as_chunks_mut::<4>().0 {
            if gray {
                // Luminance Rec. 709 (coefficients sur 256).
                let y = (54 * px[0] as u32 + 183 * px[1] as u32 + 19 * px[2] as u32 + 128) >> 8;
                let v = t[y.min(255) as usize];
                (px[0], px[1], px[2]) = (v, v, v);
            } else {
                px[0] = t[px[0] as usize];
                px[1] = t[px[1] as usize];
                px[2] = t[px[2] as usize];
            }
        }
    };
    let buf: &mut [u8] = &mut out;
    // Découpage en quelques fils pour les grandes photos (curseur fluide).
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4);
    if threads > 1 && buf.len() > 1 << 20 {
        let per = buf.len().div_ceil(threads * 4) * 4;
        std::thread::scope(|s| {
            for chunk in buf.chunks_mut(per) {
                s.spawn(move || apply(chunk));
            }
        });
    } else {
        apply(buf);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn test_image(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 7) as u8, (y * 13) as u8, ((x * y) % 251) as u8, 200]))
    }

    #[test]
    fn transforms_follow_pixels() {
        meteroscope_i18n::set_language("fr");
        let (w, h) = (7u32, 4u32);
        let img = test_image(w, h);
        // Repère : centre du pixel (5, 1), marqué d'une couleur unique.
        let mut img2 = img.clone();
        img2.put_pixel(5, 1, Rgba([1, 2, 3, 4]));
        for t in [Transform::RotateLeft, Transform::RotateRight, Transform::FlipHorizontal, Transform::FlipVertical] {
            let mut doc = Document::new();
            doc.add(Shape::Marker { p: Pt::new(5.5, 1.5) });
            let undo_before = doc.can_undo();
            let out = apply_transform(&img2, &mut doc, t);
            assert!(undo_before && doc.can_undo());
            let Shape::Marker { p } = doc.measurements[0].shape else { panic!() };
            assert_eq!(*out.get_pixel(p.x.floor() as u32, p.y.floor() as u32), Rgba([1, 2, 3, 4]), "{t:?}");
            // Dimensions échangées pour une rotation.
            let rot = matches!(t, Transform::RotateLeft | Transform::RotateRight);
            assert_eq!(out.dimensions(), if rot { (h, w) } else { (w, h) });
            assert!(doc.undo());
            assert_eq!(doc.measurements[0].shape, Shape::Marker { p: Pt::new(5.5, 1.5) });
        }
    }

    #[test]
    fn four_rotations_identity_and_values_kept() {
        meteroscope_i18n::set_language("fr");
        let img = test_image(9, 5);
        let mut doc = Document::new();
        doc.add(Shape::Length { a: Pt::new(1.0, 2.0), b: Pt::new(8.0, 4.5) });
        doc.add(Shape::Angle { a: Pt::new(1.0, 1.0), vertex: Pt::new(4.0, 2.0), b: Pt::new(2.0, 4.0) });
        doc.add(Shape::Rect { a: Pt::new(1.0, 1.0), b: Pt::new(6.0, 3.0), angle: 0.0 });
        doc.add(Shape::Rect { a: Pt::new(1.0, 1.0), b: Pt::new(6.0, 3.0), angle: 20.0 });
        doc.add(Shape::Circle3 { a: Pt::new(1.0, 1.0), b: Pt::new(4.0, 0.5), c: Pt::new(3.0, 4.0) });
        let before: Vec<_> = doc.measurements.iter().map(|m| m.shape.values(&doc.calibration)).collect();
        let shapes0: Vec<_> = doc.measurements.iter().map(|m| m.shape.clone()).collect();
        for t in [Transform::RotateRight, Transform::RotateLeft] {
            let mut im = img.clone();
            for _ in 0..4 {
                im = apply_transform(&im, &mut doc, t);
                for (m, v) in doc.measurements.iter().zip(&before) {
                    // Valeurs triées : un quart de tour échange largeur et hauteur d'un rectangle.
                    let sorted = |vals: &[meteroscope_core::Value]| {
                        let mut x: Vec<f64> = vals.iter().map(|v| v.value).collect();
                        x.sort_by(f64::total_cmp);
                        x
                    };
                    let (a, b) = (sorted(&m.shape.values(&doc.calibration)), sorted(v));
                    assert_eq!(a.len(), b.len());
                    assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9), "{:?}", m.shape);
                }
            }
            assert_eq!(im, img);
            for (m, s) in doc.measurements.iter().zip(&shapes0) {
                for (p, q) in m.shape.points().iter().zip(s.points()) {
                    assert!(p.dist(q) < 1e-12);
                }
            }
        }
        let mut im = img.clone();
        for t in [Transform::FlipHorizontal, Transform::FlipHorizontal, Transform::FlipVertical, Transform::FlipVertical] {
            im = apply_transform(&im, &mut doc, t);
            // Un miroir ne change pas les mesures (rectangle orienté compris).
            for (m, v) in doc.measurements.iter().zip(&before) {
                let a = m.shape.values(&doc.calibration);
                assert!(a.iter().zip(v).all(|(x, y)| (x.value - y.value).abs() < 1e-9), "{t:?} {:?}", m.shape);
            }
        }
        assert_eq!(im, img);
        // Gauche puis droite = identité.
        let im = apply_transform(&apply_transform(&img, &mut doc, Transform::RotateLeft), &mut doc, Transform::RotateRight);
        assert_eq!(im, img);
    }

    #[test]
    fn straightening_survives_transforms() {
        meteroscope_i18n::set_language("fr");
        let img = test_image(9, 5);
        let mut doc = Document::new();
        doc.set_rotation(4.0);
        let im = apply_transform(&img, &mut doc, Transform::RotateRight);
        assert_eq!(doc.rotation, 4.0);
        apply_transform(&im, &mut doc, Transform::FlipHorizontal);
        assert_eq!(doc.rotation, -4.0);
        // Le miroir s'annule comme le reste.
        assert!(doc.undo());
        assert_eq!(doc.rotation, 4.0);
    }

    /// Ce que fait l'application autour d'une transformation : les pixels
    /// suivent le document à chaque annulation et rétablissement.
    #[test]
    fn undo_and_redo_bring_pixels_measurements_and_angle_back_together() {
        meteroscope_i18n::set_language("fr");
        // Photo sans symétrie, redressée de 6°, avec un repère sur un pixel unique.
        let mut img0 = test_image(9, 5);
        img0.put_pixel(7, 1, Rgba([1, 2, 3, 4]));
        let marker = |doc: &Document| {
            let Shape::Marker { p } = doc.measurements[0].shape else { panic!() };
            (p.x.floor() as u32, p.y.floor() as u32)
        };
        for with_marker in [true, false] {
            for t in [Transform::FlipHorizontal, Transform::FlipVertical, Transform::RotateLeft, Transform::RotateRight] {
                let mut doc = Document::new();
                doc.set_rotation(6.0);
                if with_marker {
                    doc.add(Shape::Marker { p: Pt::new(7.5, 1.5) });
                }
                let before = doc.clone();

                let mut img = apply_transform(&img0, &mut doc, t);
                let mut applied = doc.orientation;
                let after = (img.clone(), doc.measurements.clone(), doc.rotation);
                assert_ne!(img, img0, "{t:?}");
                let flip = matches!(t, Transform::FlipHorizontal | Transform::FlipVertical);
                assert_eq!(doc.rotation, if flip { -6.0 } else { 6.0 });

                // Annuler : une seule étape ramène tout, pixels compris.
                assert!(doc.undo(), "{t:?}");
                img = sync_orientation(&img, &mut applied, &doc).expect("pixels à remettre");
                assert_eq!(img, img0, "{t:?}");
                assert_eq!((doc.rotation, &doc.measurements), (6.0, &before.measurements));
                if with_marker {
                    let (x, y) = marker(&doc);
                    assert_eq!(*img.get_pixel(x, y), Rgba([1, 2, 3, 4]));
                }
                assert!(sync_orientation(&img, &mut applied, &doc).is_none());

                // Rétablir : retour exact à l'état transformé.
                assert!(doc.redo());
                img = sync_orientation(&img, &mut applied, &doc).expect("pixels à remettre");
                assert_eq!((img.clone(), doc.measurements.clone(), doc.rotation), after, "{t:?}");
                if with_marker {
                    let (x, y) = marker(&doc);
                    assert_eq!(*img.get_pixel(x, y), Rgba([1, 2, 3, 4]));
                }
            }
        }
    }

    #[test]
    fn orientations_compose_like_the_pixels() {
        let img = test_image(7, 4);
        let steps = [Transform::RotateLeft, Transform::RotateRight, Transform::FlipHorizontal, Transform::FlipVertical];
        for a in steps {
            for b in steps {
                for c in steps {
                    let mut doc = Document::new();
                    let mut im = img.clone();
                    for t in [a, b, c] {
                        im = apply_transform(&im, &mut doc, t);
                    }
                    assert_eq!(orient_image(&img, doc.orientation), im, "{a:?} {b:?} {c:?}");
                    // La même orientation rejouée pas à pas, comme à la relecture d'un fichier.
                    let replayed = orientation_transforms(doc.orientation).into_iter().fold(img.clone(), |i, t| apply_transform(&i, &mut Document::new(), t));
                    assert_eq!(replayed, im, "{a:?} {b:?} {c:?}");
                    // Trois annulations d'un coup : un seul passage sur les pixels.
                    let mut applied = doc.orientation;
                    assert!(doc.undo() && doc.undo() && doc.undo());
                    let back = sync_orientation(&im, &mut applied, &doc).unwrap_or(im);
                    assert_eq!(back, img, "{a:?} {b:?} {c:?}");
                }
            }
        }
    }

    #[test]
    fn adjust_identity_and_alpha() {
        meteroscope_i18n::set_language("fr");
        let img = test_image(64, 64);
        assert_eq!(adjust(&img, 0.0, 0.0), img);
        assert_eq!(lut(0.0, 0.0).to_vec(), (0..=255u8).collect::<Vec<_>>());
        let brighter = adjust(&img, 0.5, 0.0);
        let darker = adjust(&img, -0.5, 0.3);
        for ((a, b), c) in img.pixels().zip(brighter.pixels()).zip(darker.pixels()) {
            assert_eq!((a[3], b[3], c[3]), (a[3], a[3], a[3]));
            assert!(b[0] >= a[0]);
        }
        // Contraste minimal : gris uniforme.
        assert!(lut(0.0, -1.0).iter().all(|&v| v == 128));
        // Grande image (chemin multi-fil) identique au chemin simple.
        let big = test_image(800, 600);
        let small_path: Vec<u8> = big.as_raw().iter().enumerate().map(|(i, &v)| if i % 4 == 3 { v } else { lut(0.2, 0.4)[v as usize] }).collect();
        assert_eq!(adjust(&big, 0.2, 0.4).into_raw(), small_path);
    }

    /// Niveaux de gris et négatif : gris = luminance, négatif après le
    /// contraste, alpha conservé.
    #[test]
    fn gris_et_negatif() {
        let img = RgbaImage::from_fn(4, 1, |x, _| [Rgba([255, 0, 0, 77]), Rgba([0, 255, 0, 255]), Rgba([10, 20, 30, 255]), Rgba([255, 255, 255, 0])][x as usize]);
        let gray = adjust_image(&img, &ImageAdjust { grayscale: true, ..Default::default() });
        let g: Vec<[u8; 4]> = gray.pixels().map(|p| p.0).collect();
        assert_eq!(g[0], [54, 54, 54, 77]);
        assert_eq!(g[1], [182, 182, 182, 255]);
        assert_eq!(g[3], [255, 255, 255, 0]);
        let inv = adjust_image(&img, &ImageAdjust { invert: true, ..Default::default() });
        assert_eq!(inv.get_pixel(2, 0).0, [245, 235, 225, 255]);
        let both = adjust_image(&img, &ImageAdjust { invert: true, grayscale: true, brightness: 0.0, contrast: 0.0 });
        assert_eq!(both.get_pixel(0, 0).0, [201, 201, 201, 77]);
        assert_eq!(adjust_image(&img, &ImageAdjust::default()), img);
    }

    /// Quart de tour ou miroir d'une image recadrée (cadre droit ou incliné) :
    /// le cadre suit, et chaque point garde sa place dans l'image recadrée.
    #[test]
    fn le_recadrage_suit_les_transformations() {
        meteroscope_i18n::set_language("fr");
        let img = test_image(60, 40);
        for angle in [0.0, 17.0] {
            for t in [Transform::RotateLeft, Transform::RotateRight, Transform::FlipHorizontal, Transform::FlipVertical] {
                let mut doc = Document::new();
                assert!(doc.crop_to(Pt::new(8.0, 5.0), Pt::new(50.0, 33.0), angle, (60, 40)));
                let before = doc.crop.clone().unwrap();
                let p = Pt::new(23.0, 17.0);
                let id = doc.add(Shape::Marker { p: before.map(p) });
                let out = apply_transform(&img, &mut doc, t);
                let after = doc.crop.clone().unwrap();
                let Shape::Marker { p: m } = doc.get(id).unwrap().shape else { panic!() };
                let moved = transform_point(p, 60.0, 40.0, t);
                assert!(after.map(moved).dist(m) < 1e-9, "{angle} {t:?}");
                if angle == 0.0 {
                    assert!(after.is_exact(), "{t:?} : un cadre droit le reste");
                    let pixels = |i: &RgbaImage, c: &Crop| crate::crop::crop_image(i, c, crate::RotationFilter::Bicubic).unwrap();
                    let (a, b) = (pixels(&img, &before), pixels(&out, &after));
                    let q0 = before.map(Pt::new(23.5, 17.5));
                    let q1 = transform_point(q0, before.size.0 as f64, before.size.1 as f64, t);
                    assert_eq!(a.get_pixel(q0.x as u32, q0.y as u32), b.get_pixel(q1.x as u32, q1.y as u32), "{t:?}");
                }
            }
        }
    }
}
