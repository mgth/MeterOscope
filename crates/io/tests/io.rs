//! Tests sur fichiers (dossier temporaire sous `crates/io/target-tests/`).

use image::{ImageEncoder, Rgba, RgbaImage};
use meteroscope_core::{Document, Pt, Shape};
use meteroscope_io::*;
use std::path::{Path, PathBuf};

/// Dossier de test propre à chaque test, supprimé à la fin.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> TestDir {
        // `absolute` : sous Wine, CARGO_MANIFEST_DIR reste un chemin Unix
        // alors que l'application voit `Z:\…`.
        let d = std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("target-tests").join(name)).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TestDir(d)
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        // Supprime le dossier parent s'il est vide.
        if let Some(p) = self.0.parent() {
            let _ = std::fs::remove_dir(p);
        }
    }
}

fn sample_doc() -> Document {
    let mut d = Document::new();
    d.add(Shape::Length { a: Pt::new(1.0, 2.0), b: Pt::new(30.5, 40.25) });
    d.add(Shape::Area { pts: vec![Pt::new(0., 0.), Pt::new(10., 0.), Pt::new(5., 8.)] });
    d.add(Shape::Marker { p: Pt::new(3.0, 4.0) });
    d.calibration.set_from_reference(100.0, 2.5, "mm");
    d
}

#[test]
fn project_keeps_perspective_correction() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("projet-perspective");
    let img = dir.path("photo.png");
    std::fs::write(&img, b"x").unwrap();
    let proj = dir.path("essai.meteroscope");

    // Projet sans correction : le champ n'est pas écrit.
    let plain = sample_doc();
    save_project(&Project { image_path: Some(img.clone()), document: plain.clone() }, &proj).unwrap();
    let old = std::fs::read_to_string(&proj).unwrap();
    assert!(!old.contains("\"perspective\""), "{old}");
    // … et le projet reste en version 1, lisible par les versions antérieures.
    assert!(old.contains("\"version\": 1"), "{old}");

    // Avec correction : elle est enregistrée et relue telle quelle, le
    // projet référence toujours la photo d'origine.
    let mut doc = plain.clone();
    let quad = [Pt::new(150., 120.), Pt::new(620., 180.), Pt::new(560., 470.), Pt::new(90., 380.)];
    assert!(doc.correct_perspective(quad, (800, 600), Some((297.0, 210.0, "mm"))));
    save_project(&Project { image_path: Some(img.clone()), document: doc.clone() }, &proj).unwrap();
    // Version 2 : un lecteur qui ne connaît pas la correction refuse le projet
    // au lieu de poser les mesures de l'image corrigée sur la photo brute.
    // Même forme qu'une série d'une image : un tableau `images`, pas de
    // `document` à la racine.
    let text = std::fs::read_to_string(&proj).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["version"], 2, "{text}");
    assert!(json.get("document").is_none(), "{text}");
    assert_eq!(json["images"].as_array().map(Vec::len), Some(1), "{text}");
    assert_eq!(json["images"][0]["image"], "photo.png");
    assert!(json["images"][0]["document"]["perspective"].is_object(), "{text}");
    let p = load_project(&proj).unwrap();
    assert_eq!(p.image_path.as_deref(), Some(img.as_path()));
    assert_eq!(p.document.perspective, doc.perspective);
    assert!(p.document.perspective.is_some());
    assert_eq!(p.document.measurements, doc.measurements);
    assert_eq!(p.document.calibration, doc.calibration);

    // Un projet d'avant cette fonction (sans le champ) reste lisible.
    std::fs::write(&proj, old).unwrap();
    let p = load_project(&proj).unwrap();
    assert!(p.document.perspective.is_none());
    assert_eq!(p.document.measurements, plain.measurements);
}

/// Recadrage et réglage d'affichage : écrits seulement s'ils existent (le
/// projet passe alors en version 2, que la 1.1.0 refuse au lieu de poser les
/// mesures de l'image recadrée sur la photo entière), relus tels quels ; un
/// projet 1.1.0 se relit sans recadrage ni réglage.
#[test]
fn project_keeps_crop_and_adjust() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("projet-recadrage");
    let img = dir.path("photo.png");
    std::fs::write(&img, b"x").unwrap();
    let proj = dir.path("essai.meteroscope");
    let plain = sample_doc();
    save_project(&Project { image_path: Some(img.clone()), document: plain.clone() }, &proj).unwrap();
    let old = std::fs::read_to_string(&proj).unwrap();
    assert!(!old.contains("\"crop\"") && !old.contains("\"adjust\"") && old.contains("\"version\": 1"), "{old}");

    for change in [0, 1] {
        let mut doc = plain.clone();
        if change == 0 {
            assert!(doc.crop_to(Pt::new(2.0, 3.0), Pt::new(50.0, 40.0), 0.0, (100, 80)));
        } else {
            assert!(doc.set_adjust(meteroscope_core::ImageAdjust { brightness: -0.25, invert: true, ..Default::default() }, false));
        }
        save_project(&Project { image_path: Some(img.clone()), document: doc.clone() }, &proj).unwrap();
        let text = std::fs::read_to_string(&proj).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["version"], 2, "{text}");
        let p = load_project(&proj).unwrap();
        assert_eq!((&p.document.crop, p.document.adjust), (&doc.crop, doc.adjust));
        assert_eq!(p.document.measurements, doc.measurements);
        assert_eq!(p.image_path.as_deref(), Some(img.as_path()), "la photo d'origine reste référencée");
    }

    // Projet 1.1.0 : ni recadrage ni réglage.
    std::fs::write(&proj, old).unwrap();
    let p = load_project(&proj).unwrap();
    assert!(p.document.crop.is_none() && p.document.adjust.is_neutral());
    assert_eq!(p.document.measurements, plain.measurements);
}

/// Les fichiers version 2 des deux origines : tableau `images` (séries
/// d'images, et projets à perspective) ou `document` à la racine.
#[test]
fn project_version_2_shapes() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("projet-v2");
    let proj = dir.path("essai.meteroscope");
    let doc = serde_json::to_string(&sample_doc()).unwrap();
    let load = |text: String| {
        std::fs::write(&proj, text).unwrap();
        load_project(&proj)
    };

    // Série d'une seule image, avec les champs propres aux séries.
    let one = format!(
        r#"{{"format":"meteroscope","version":2,"shared_scale":false,"active":0,
            "images":[{{"image":"a.png","width":800,"height":600,"own_scale":true,"document":{doc}}}]}}"#
    );
    let p = load(one).unwrap();
    assert_eq!(p.image_path.as_deref(), Some(dir.path("a.png").as_path()));
    assert_eq!(p.document.measurements, sample_doc().measurements);

    // Série de plusieurs images : refusée clairement, pas ouverte à moitié.
    let two = format!(
        r#"{{"format":"meteroscope","version":2,"active":1,
            "images":[{{"image":"a.png","document":{doc}}},{{"image":"b.png","document":{doc}}}]}}"#
    );
    let e = format!("{:#}", load(two).err().unwrap());
    assert!(e.contains("série d'images") && e.contains("essai.meteroscope"), "{e}");
    let none = r#"{"format":"meteroscope","version":2,"images":[]}"#.to_owned();
    assert!(load(none).is_err());

    // `document` à la racine en version 2 : lu comme un projet version 1.
    let root = format!(r#"{{"format":"meteroscope","version":2,"image":"a.png","document":{doc}}}"#);
    let p = load(root).unwrap();
    assert_eq!(p.image_path.as_deref(), Some(dir.path("a.png").as_path()));
    assert_eq!(p.document.measurements, sample_doc().measurements);
}

#[test]
fn project_round_trip_relative() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("projet");
    std::fs::create_dir_all(dir.path("a/images")).unwrap();
    let img = dir.path("a/images/photo.png");
    std::fs::write(&img, b"x").unwrap();
    let proj = dir.path("a/essai.meteroscope");
    let doc = sample_doc();
    save_project(&Project { image_path: Some(img.clone()), document: doc.clone() }, &proj).unwrap();

    let text = std::fs::read_to_string(&proj).unwrap();
    assert!(text.contains("\"version\": 1"));
    assert!(text.contains("\"image\": \"images/photo.png\""), "{text}");

    let p = load_project(&proj).unwrap();
    assert_eq!(p.image_path.as_deref(), Some(img.as_path()));
    assert!(p.image_path.unwrap().is_absolute());
    assert_eq!(p.document.measurements, doc.measurements);
    assert_eq!(p.document.calibration, doc.calibration);
    // Les compteurs de noms sont conservés.
    let mut d2 = p.document;
    let id = d2.add(Shape::Marker { p: Pt::default() });
    assert_eq!(d2.get(id).unwrap().name, "Marqueur 2");

    // On déplace projet + image ensemble : le chemin suit.
    std::fs::rename(dir.path("a"), dir.path("b")).unwrap();
    let p = load_project(&dir.path("b/essai.meteroscope")).unwrap();
    assert_eq!(p.image_path.as_deref(), Some(dir.path("b/images/photo.png").as_path()));

    // Image à côté, dossier parent.
    std::fs::create_dir_all(dir.path("b/sous")).unwrap();
    let proj2 = dir.path("b/sous/p.meteroscope");
    save_project(&Project { image_path: Some(dir.path("b/images/photo.png")), document: Document::new() }, &proj2).unwrap();
    assert!(std::fs::read_to_string(&proj2).unwrap().contains("\"image\": \"../images/photo.png\""));
    assert_eq!(load_project(&proj2).unwrap().image_path, Some(dir.path("b/images/photo.png")));

    // Sans image.
    save_project(&Project { image_path: None, document: Document::new() }, &proj2).unwrap();
    assert_eq!(load_project(&proj2).unwrap().image_path, None);
    // Pas de fichier temporaire résiduel.
    assert!(!dir.path("b/sous/p.meteroscope.tmp").exists());
}

#[test]
fn project_moved_alone_falls_back_to_absolute() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("projet-seul");
    let img = dir.path("photo.png");
    std::fs::write(&img, b"x").unwrap();
    save_project(&Project { image_path: Some(img.clone()), document: Document::new() }, &dir.path("p.meteroscope")).unwrap();
    std::fs::create_dir_all(dir.path("ailleurs")).unwrap();
    std::fs::rename(dir.path("p.meteroscope"), dir.path("ailleurs/p.meteroscope")).unwrap();
    assert_eq!(load_project(&dir.path("ailleurs/p.meteroscope")).unwrap().image_path, Some(img));
}

#[test]
fn project_errors() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("projet-erreurs");
    let err = |content: &str| {
        let p = dir.path("x.meteroscope");
        std::fs::write(&p, content).unwrap();
        format!("{:#}", load_project(&p).unwrap_err())
    };
    let e = err("{\"format\":\"meteroscope\",\"version\":99,\"document\":{}}");
    assert!(e.contains("version 99 inconnu") && e.contains("x.meteroscope"), "{e}");
    assert!(err("pas du json").contains("JSON invalide"));
    assert!(err("{\"a\":1}").contains("pas un projet MeterOscope"));
    let e = err("{\"format\":\"meteroscope\",\"version\":1,\"document\":{\"measurements\":12}}");
    assert!(e.contains("contenu du projet invalide"), "{e}");
    let e = format!("{:#}", load_project(&dir.path("absent.meteroscope")).unwrap_err());
    assert!(e.contains("introuvable"), "{e}");
}

fn quadrants(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| match (x < w / 2, y < h / 2) {
        (true, true) => Rgba([255, 0, 0, 255]),
        (false, true) => Rgba([0, 255, 0, 255]),
        (true, false) => Rgba([0, 0, 255, 255]),
        (false, false) => Rgba([255, 255, 255, 255]),
    })
}

#[test]
fn save_and_load_images() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("images");
    let mut img = quadrants(32, 16);
    img.put_pixel(0, 0, Rgba([1, 2, 3, 128]));
    for ext in ["png", "tif", "webp", "bmp", "gif"] {
        let p = dir.path(&format!("i.{ext}"));
        save_image(&img, &p).unwrap();
        let back = load_image(&p).unwrap();
        assert_eq!(back.dimensions(), (32, 16), "{ext}");
        if ext == "png" || ext == "tif" || ext == "webp" {
            assert_eq!(back, img, "{ext}");
        }
    }
    let p = dir.path("i.JPG");
    save_image(&img, &p).unwrap();
    let back = load_image(&p).unwrap();
    assert_eq!(back.dimensions(), (32, 16));
    let px = back.get_pixel(24, 12);
    assert!(px.0.iter().all(|&c| c > 240));
    // Extension trompeuse : le contenu prime.
    std::fs::copy(dir.path("i.png"), dir.path("vraiment-png.jpg")).unwrap();
    assert_eq!(load_image(&dir.path("vraiment-png.jpg")).unwrap(), img);

    let e = format!("{:#}", save_image(&img, &dir.path("sans-extension")).unwrap_err());
    assert!(e.contains("extension manquante"), "{e}");
    let e = format!("{:#}", save_image(&img, &dir.path("x.xyz")).unwrap_err());
    assert!(e.contains("non pris en charge"), "{e}");
    let e = format!("{:#}", load_image(&dir.path("absent.png")).unwrap_err());
    assert!(e.contains("absent.png") && e.contains("introuvable"), "{e}");
    std::fs::write(dir.path("faux.png"), b"ceci n'est pas une image").unwrap();
    let e = format!("{:#}", load_image(&dir.path("faux.png")).unwrap_err());
    assert!(e.contains("faux.png"), "{e}");
    std::fs::write(dir.path("tronque.png"), &std::fs::read(dir.path("i.png")).unwrap()[..60]).unwrap();
    assert!(load_image(&dir.path("tronque.png")).is_err());
}

/// Bloc EXIF minimal (TIFF petit-boutiste) avec la seule balise Orientation.
fn exif_orientation(value: u16) -> Vec<u8> {
    let mut v = b"II*\0".to_vec();
    v.extend(8u32.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(0x0112u16.to_le_bytes());
    v.extend(3u16.to_le_bytes());
    v.extend(1u32.to_le_bytes());
    v.extend(value.to_le_bytes());
    v.extend([0, 0]);
    v.extend(0u32.to_le_bytes());
    v
}

#[test]
fn exif_orientation_is_applied() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("exif");
    let (w, h) = (6u32, 4u32);
    let mut img = RgbaImage::from_pixel(w, h, Rgba([50, 50, 50, 255]));
    img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    // PNG (sans perte) : orientation 6 = rotation de 90° horaire.
    let p = dir.path("o6.png");
    let mut f = std::fs::File::create(&p).unwrap();
    let mut enc = image::codecs::png::PngEncoder::new(&mut f);
    enc.set_exif_metadata(exif_orientation(6)).unwrap();
    enc.write_image(&img, w, h, image::ExtendedColorType::Rgba8).unwrap();
    drop(f);
    let back = load_image(&p).unwrap();
    assert_eq!(back.dimensions(), (h, w));
    assert_eq!(*back.get_pixel(h - 1, 0), Rgba([255, 0, 0, 255]));

    // JPEG (cas réel des appareils photo) : orientation 8 = 90° anti-horaire.
    let q = quadrants(64, 32);
    let p = dir.path("o8.jpg");
    let mut f = std::fs::File::create(&p).unwrap();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 95);
    enc.set_exif_metadata(exif_orientation(8)).unwrap();
    let rgb = image::DynamicImage::ImageRgba8(q).to_rgb8();
    enc.write_image(&rgb, 64, 32, image::ExtendedColorType::Rgb8).unwrap();
    drop(f);
    let back = load_image(&p).unwrap();
    assert_eq!(back.dimensions(), (32, 64));
    // Le quadrant rouge (haut gauche) se retrouve en bas à gauche.
    let px = back.get_pixel(8, 56);
    assert!(px[0] > 200 && px[1] < 60 && px[2] < 60, "{px:?}");
}

#[test]
fn export_csv_file_has_bom() {
    meteroscope_i18n::set_language("fr");
    let dir = TestDir::new("csv");
    let p = dir.path("m.csv");
    export_csv(&sample_doc(), &p).unwrap();
    let bytes = std::fs::read(&p).unwrap();
    assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert!(export_csv(&sample_doc(), &dir.path("absent/m.csv")).is_err());
}

/// Rendu de démonstration à regarder à l'œil : `METEROSCOPE_RENDER_DEMO=<dossier> cargo test`.
#[test]
fn render_demo() {
    meteroscope_i18n::set_language("fr");
    let Ok(out_dir) = std::env::var("METEROSCOPE_RENDER_DEMO") else { return };
    for (w, h) in [(640u32, 480u32), (4000, 3000)] {
        let k = w as f64 / 640.0;
        let img = RgbaImage::from_fn(w, h, |x, y| {
            let v = (60.0 + 80.0 * (x as f64 / w as f64) + 40.0 * (y as f64 / h as f64)) as u8;
            Rgba([v, v.saturating_add(10), v.saturating_add(25), 255])
        });
        let mut d = Document::new();
        let s = |x: f64, y: f64| Pt::new(x * k, y * k);
        d.add(Shape::Length { a: s(40., 60.), b: s(260., 110.) });
        d.add(Shape::Length { a: s(600., 40.), b: s(600., 300.) });
        d.add(Shape::Angle { a: s(80., 300.), vertex: s(40., 420.), b: s(220., 420.) });
        d.add(Shape::Area { pts: vec![s(300., 300.), s(420., 280.), s(460., 400.), s(330., 430.)] });
        d.add(Shape::Rect { a: s(300., 150.), b: s(450., 240.), angle: 0.0 });
        d.add(Shape::Circle { center: s(150., 200.), edge: s(200., 200.) });
        d.add(Shape::Circle3 { a: s(480., 100.), b: s(540., 120.), c: s(500., 180.) });
        d.add(Shape::Path { pts: vec![s(480., 300.), s(520., 340.), s(500., 380.), s(560., 400.)] });
        for i in 0..4 {
            d.add(Shape::Marker { p: s(250. + 30. * i as f64, 20. + 8. * i as f64) });
        }
        d.calibration.set_from_reference(100.0 * k, 1.0, "µm");
        let out = render_annotated(&img, &d);
        save_image(&out, &Path::new(&out_dir).join(format!("demo-{w}.png"))).unwrap();
    }
}

#[test]
fn exported_image_follows_the_straightened_view() {
    meteroscope_i18n::set_language("fr");
    let img = RgbaImage::from_pixel(200, 100, Rgba([90, 90, 90, 255]));
    let mut doc = Document::new();
    // Segment penché de 30° dans la photo, que le redressement met à l'horizontale.
    let (s, c) = 30f64.to_radians().sin_cos();
    let (a, b) = (Pt::new(100.0 - 60.0 * c, 50.0 + 60.0 * s), Pt::new(100.0 + 60.0 * c, 50.0 - 60.0 * s));
    doc.add(Shape::Length { a, b });
    doc.set_rotation(30.0);
    let filter = RotationFilter::Lanczos3;
    let plain = rotate_image(&img, 30.0, filter);
    let out = render_view(&img, &doc, filter);
    assert_eq!(out.dimensions(), rotated_dimensions(200, 100, 30.0));
    // Le trait suit la rangée centrale de l'image exportée, d'un bout à l'autre.
    let changed = |x: u32, y: u32| out.get_pixel(x, y) != plain.get_pixel(x, y);
    let (cx, cy) = (out.width() / 2, out.height() / 2);
    for dx in [-55i32, -30, 30, 55] {
        let x = (cx as i32 + dx) as u32;
        assert!(changed(x, cy) || changed(x, cy - 1), "trait absent en x = {x}");
        // Rien à l'emplacement que le trait aurait dans la photo non redressée
        // (vers les extrémités, loin de l'étiquette posée au milieu).
        let (ox, oy) = (cx as f64 + dx as f64 * c, cy as f64 - dx as f64 * s);
        assert!(dx.abs() < 50 || !changed(ox as u32, oy as u32), "trait non redressé en ({ox:.0}, {oy:.0})");
    }
    // Sans redressement : l'export habituel.
    let mut flat = Document::new();
    flat.add(Shape::Length { a, b });
    assert_eq!(render_view(&img, &flat, filter), render_annotated(&img, &flat));
}

/// Plus long segment horizontal de pixels blancs purs dans la zone donnée.
fn longest_white_run(img: &RgbaImage, xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> u32 {
    let mut best = 0;
    for y in ys {
        let mut run = 0;
        for x in xs.clone() {
            run = if img.get_pixel(x, y).0 == [255, 255, 255, 255] { run + 1 } else { 0 };
            best = best.max(run);
        }
    }
    best
}

#[test]
fn export_scale_bar_corner_length_and_settings() {
    use meteroscope_core::{Corner, ScaleBarSettings};
    meteroscope_i18n::set_language("fr");
    let (w, h) = (1000u32, 800u32);
    let img = RgbaImage::from_pixel(w, h, Rgba([120, 120, 120, 255]));
    let mut d = Document::new();
    // Sans échelle : rien n'est dessiné, même si la barre est activée.
    assert!(d.scale_bar.visible);
    assert_eq!(render_annotated(&img, &d), img);
    // 0,01 mm/px : 17,5 % de 1000 px = 1,75 mm → barre de 2 mm = 200 px.
    d.calibration.set_from_reference(100.0, 1.0, "mm");
    let (hw, hh) = (w / 2, h / 2);
    for corner in Corner::ALL {
        assert!(d.set_scale_bar(ScaleBarSettings { visible: true, corner }) || corner == Corner::BottomRight);
        let out = render_annotated(&img, &d);
        let xs = if corner.is_left() { 0..hw } else { hw..w };
        let ys = if corner.is_top() { 0..hh } else { hh..h };
        let run = longest_white_run(&out, xs, ys);
        assert!((198..=201).contains(&run), "{corner:?} : barre de {run} px");
        // Les trois autres coins restent intacts.
        for other in Corner::ALL.into_iter().filter(|c| *c != corner) {
            let xs = if other.is_left() { 0..hw } else { hw..w };
            let ys = if other.is_top() { 0..hh } else { hh..h };
            assert_eq!(longest_white_run(&out, xs, ys), 0, "{other:?} touché");
        }
    }
    // Plus grande image, même échelle : la barre grandit (6000 px → 10,5 mm → 10 mm).
    let big = RgbaImage::from_pixel(6000, 400, Rgba([120, 120, 120, 255]));
    let run = longest_white_run(&render_annotated(&big, &d), 0..6000, 0..400);
    assert!((998..=1001).contains(&run), "barre de {run} px");
    // Masquée : image inchangée ; annulable.
    assert!(d.set_scale_bar(ScaleBarSettings { visible: false, ..d.scale_bar }));
    assert_eq!(render_annotated(&img, &d), img);
    assert!(d.undo());
    assert_ne!(render_annotated(&img, &d), img);

    // Réglages enregistrés dans le projet ; un ancien projet garde les valeurs par défaut.
    let dir = TestDir::new("scale_bar");
    let settings = ScaleBarSettings { visible: false, corner: Corner::TopLeft };
    d.set_scale_bar(settings);
    let path = dir.path("p.meteroscope");
    save_project(&Project { image_path: None, document: d.clone() }, &path).unwrap();
    assert_eq!(load_project(&path).unwrap().document.scale_bar, settings);
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    // Réglages hors défaut : version 2, que la 1.1.0 refuse au lieu de les perdre.
    assert_eq!(json["version"], 2);
    json["images"][0]["document"].as_object_mut().unwrap().remove("scale_bar");
    std::fs::write(&path, json.to_string()).unwrap();
    assert_eq!(load_project(&path).unwrap().document.scale_bar, ScaleBarSettings::default());
}

#[test]
fn export_scale_bar_flat_image_stays_inside() {
    use meteroscope_core::{Corner, ScaleBarSettings};
    meteroscope_i18n::set_language("fr");
    // Image très plate : le cartouche tient en hauteur, pas la marge.
    let (w, h) = (1000u32, 45u32);
    let img = RgbaImage::from_pixel(w, h, Rgba([120, 120, 120, 255]));
    let mut d = Document::new();
    d.calibration.set_from_reference(100.0, 1.0, "mm");
    for corner in Corner::ALL {
        d.set_scale_bar(ScaleBarSettings { visible: true, corner });
        let out = render_annotated(&img, &d);
        // Le trait de 2 mm (200 px) est entièrement visible.
        let run = longest_white_run(&out, 0..w, 0..h);
        assert!((198..=201).contains(&run), "{corner:?} : barre de {run} px");
    }
}
