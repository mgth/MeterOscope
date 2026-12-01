//! Réglages d'affichage par image et recadrage, au niveau de l'application :
//! série, annulation, enregistrement et réouverture, session, mode caméra.

use super::{MeterOscopeApp, Mode};
use crate::session::Slot;
use image::{Rgba, RgbaImage};
use meteroscope_core::{Crop, ImageAdjust, Pt, Shape, Tool};
use meteroscope_io as io;
use std::path::{Path, PathBuf};

/// Dossier de test, supprimé à la fin.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        let d = std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("target-tests").join(name)).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }

    /// Photo `w` × `h` sans symétrie.
    fn png(&self, name: &str, w: u32, h: u32) -> PathBuf {
        let p = self.0.join(name);
        io::save_image(&photo(w, h), &p).unwrap();
        p
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn photo(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 5) as u8, (y * 9) as u8, ((x * y) % 251) as u8, 255]))
}

fn start() -> (egui::Context, MeterOscopeApp) {
    meteroscope_i18n::set_language("fr");
    (egui::Context::default(), MeterOscopeApp::blank())
}

fn adjust(brightness: f32, grayscale: bool, invert: bool) -> ImageAdjust {
    ImageAdjust { brightness, contrast: 0.0, grayscale, invert }
}

/// Affiche l'image `i` de la série (Page préc. / Page suiv.).
fn go(ctx: &egui::Context, app: &mut MeterOscopeApp, i: usize) {
    while app.series.model.active() < i {
        app.series_step(ctx, 1);
    }
    while app.series.model.active() > i {
        app.series_step(ctx, -1);
    }
}

/// Ce que montre l'application après une frame : image de travail à jour.
fn work(app: &mut MeterOscopeApp) -> RgbaImage {
    app.sync_orientation();
    app.sync_flat();
    app.work_image().unwrap().clone()
}

/// Trois images, un réglage différent sur chacune : chaque image garde le
/// sien en passant de l'une à l'autre, la texture suit le document affiché,
/// rien n'est remis à zéro par l'ajout d'une image.
#[test]
fn reglages_propres_a_chaque_image() {
    let (ctx, mut app) = start();
    let dir = TestDir::new("image-reglages");
    let paths = vec![dir.png("a.png", 40, 30), dir.png("b.png", 30, 30), dir.png("c.png", 20, 40)];
    app.open_paths(&ctx, paths);
    let wanted = [adjust(0.3, false, false), adjust(0.0, true, false), adjust(-0.2, false, true)];
    for (i, a) in wanted.iter().enumerate() {
        go(&ctx, &mut app, i);
        assert!(app.doc.adjust.is_neutral(), "image {i} : neutre au départ");
        assert!(app.doc.set_adjust(*a, false));
        assert_eq!(app.target_state().2, *a, "la texture suit le réglage de l'image affichée");
    }
    // Une image de plus n'efface aucun réglage.
    app.add_image(&ctx, photo(10, 10), None);
    assert!(app.doc.adjust.is_neutral());
    for (i, a) in wanted.iter().enumerate() {
        go(&ctx, &mut app, i);
        assert_eq!(app.doc.adjust, *a, "image {i}");
    }
    // Annuler dans le document de l'image affichée ne touche que son réglage.
    assert!(app.doc.undo());
    assert!(app.doc.adjust.is_neutral());
    go(&ctx, &mut app, 0);
    assert_eq!(app.doc.adjust, wanted[0]);
}

/// Recadrer dans l'application : un pas d'annulation, pixels copiés tels
/// quels sous les mesures, mesure hors cadre gardée, échelle inchangée.
#[test]
fn recadrage_dans_l_application() {
    let (ctx, mut app) = start();
    app.add_image(&ctx, photo(60, 40), None);
    app.doc.calibration.scale = Some(meteroscope_core::Scale { units_per_px: 0.2, unit: "mm".into() });
    app.doc.add(Shape::Marker { p: Pt::new(30.5, 20.5) });
    app.doc.add(Shape::Marker { p: Pt::new(2.5, 2.5) });
    let full = work(&mut app);
    app.canvas.set_tool(Tool::Crop);
    app.crop_to(Pt::new(10.0, 5.0), Pt::new(50.0, 35.0), 0.0);
    assert_eq!(app.canvas.tool(), Tool::Select, "l'outil rend la main après le recadrage");
    assert_eq!(app.doc.crop, Some(Crop { origin: Pt::new(10.0, 5.0), angle: 0.0, size: (40, 30) }));
    let cropped = work(&mut app);
    assert_eq!(cropped.dimensions(), (40, 30));
    let Shape::Marker { p } = app.doc.measurements[0].shape else { panic!() };
    assert_eq!(cropped.get_pixel(p.x as u32, p.y as u32), full.get_pixel(30, 20));
    assert_eq!(app.doc.measurements[1].shape, Shape::Marker { p: Pt::new(-7.5, -2.5) }, "mesure hors cadre gardée");
    assert_eq!(app.doc.calibration.scale.as_ref().unwrap().units_per_px, 0.2);
    // Un cadre vide est refusé, avec un message, sans pas d'annulation.
    let rev = app.doc.revision();
    app.crop_to(Pt::new(3.0, 3.0), Pt::new(3.2, 9.0), 0.0);
    assert!(app.toast.as_ref().is_some_and(|t| t.1) && app.doc.revision() == rev);
    // Ctrl+Z : l'image entière revient.
    app.undo(&ctx);
    assert_eq!(work(&mut app), full);
    assert_eq!(app.doc.measurements[0].shape, Shape::Marker { p: Pt::new(30.5, 20.5) });
    // Rectangle sélectionné comme cadre.
    let id = app.doc.add(Shape::Rect { a: Pt::new(5.0, 5.0), b: Pt::new(25.0, 15.0), angle: 0.0 });
    app.doc.selected = Some(id);
    let (a, b, angle) = app.selected_rect().unwrap();
    app.crop_to(a, b, angle);
    assert_eq!(work(&mut app).dimensions(), (20, 10));
}

/// Recadrer une image pivotée et redressée, l'enregistrer, la rouvrir : la
/// photo d'origine n'est jamais réécrite, le recadrage est rejoué.
#[test]
fn recadrage_d_une_image_redressee_enregistre_et_rouvert() {
    let (ctx, mut app) = start();
    let dir = TestDir::new("image-recadrage-projet");
    let (a, b, c) = (dir.png("a.png", 40, 30), dir.png("b.png", 80, 60), dir.png("c.png", 20, 40));
    app.open_paths(&ctx, vec![a, b.clone(), c]);
    go(&ctx, &mut app, 1);
    app.transform(io::Transform::RotateRight);
    app.doc.set_rotation(8.0);
    app.doc.add(Shape::Length { a: Pt::new(20.0, 30.0), b: Pt::new(40.0, 30.0) });
    app.doc.set_adjust(adjust(0.1, true, false), false);
    // Cadre tracé sur la vue redressée.
    app.crop_to(Pt::new(10.0, 15.0), Pt::new(50.0, 65.0), -8.0);
    assert_eq!(app.doc.rotation, 0.0, "l'image recadrée est droite");
    let crop = app.doc.crop.clone().unwrap();
    let shown = work(&mut app);
    assert_eq!(shown.dimensions(), crop.size);
    let measurements = app.doc.measurements.clone();

    let project = dir.0.join("lot.meteroscope");
    assert!(app.series_write(&project));
    assert_eq!(io::load_image(&b).unwrap(), photo(80, 60), "la photo d'origine n'est pas modifiée");

    let (ctx, mut back) = start();
    back.open_paths(&ctx, vec![project]);
    go(&ctx, &mut back, 1);
    assert_eq!(back.doc.crop.as_ref(), Some(&crop));
    assert_eq!(back.doc.adjust, adjust(0.1, true, false));
    assert_eq!(back.doc.measurements, measurements);
    assert_eq!(work(&mut back), shown, "le recadrage est rejoué à l'identique");
    // Les autres images n'ont ni recadrage ni réglage.
    go(&ctx, &mut back, 0);
    assert!(back.doc.crop.is_none() && back.doc.adjust.is_neutral());
}

/// La session (sauvegarde automatique) garde recadrage et réglage.
#[test]
fn session_garde_recadrage_et_reglage() {
    let dir = TestDir::new("image-session");
    let slot = Slot::lock(&dir.0.join("sessions").join("1")).unwrap();
    let (ctx, mut app) = start();
    app.open_paths(&ctx, vec![dir.png("a.png", 40, 30)]);
    app.crop_to(Pt::new(4.0, 4.0), Pt::new(24.0, 20.0), 0.0);
    app.doc.set_adjust(adjust(0.0, false, true), false);
    app.session_observe();
    slot.write(&app.session_shot()).unwrap();
    let (ctx, mut next) = start();
    next.autosave.root = app.autosave.root.clone();
    next.restore_session(&ctx, slot.read().unwrap());
    assert_eq!(next.doc.crop, app.doc.crop);
    assert_eq!(next.doc.adjust, adjust(0.0, false, true));
    assert_eq!(work(&mut next).dimensions(), (20, 16));
}

/// Un projet ou une session dont le cadre est démesuré (fichier abîmé ou
/// modifié à la main) s'ouvre sans rien allouer : on travaille sur la photo.
#[test]
fn cadre_demesure_relu_sans_allocation() {
    let (ctx, mut app) = start();
    app.add_image(&ctx, photo(40, 30), None);
    app.doc.crop = Some(Crop { origin: Pt::new(-5.0, -5.0), angle: 2.0, size: (150_000, 80_000) });
    assert_eq!(work(&mut app).dimensions(), (40, 30));
}

/// Retirer la perspective retire le recadrage pris dans l'image corrigée,
/// et le dit ; Ctrl+Z rend les deux.
#[test]
fn retirer_la_perspective_annonce_la_fin_du_recadrage() {
    let (ctx, mut app) = start();
    app.add_image(&ctx, photo(60, 40), None);
    let quad = [Pt::new(8.0, 6.0), Pt::new(50.0, 9.0), Pt::new(54.0, 33.0), Pt::new(5.0, 30.0)];
    let p = meteroscope_core::Perspective::from_quad(quad, (60, 40), None).unwrap();
    assert!(app.doc.set_perspective(Some(p), None));
    app.crop_to(Pt::new(2.0, 2.0), Pt::new(20.0, 20.0), 0.0);
    assert!(app.doc.crop.is_some());
    app.toast = None;
    app.remove_perspective();
    assert!(app.doc.crop.is_none() && app.doc.perspective.is_none());
    let (msg, err, _) = app.toast.clone().expect("message");
    assert!(!err && msg == meteroscope_i18n::tr!("msg.crop_removed_by_perspective"));
    assert!(app.doc.undo());
    assert!(app.doc.crop.is_some() && app.doc.perspective.is_some());
}

/// Sur le flux, le recadrage est refusé dès qu'on choisit l'outil.
#[test]
fn recadrage_refuse_sur_le_flux() {
    let (ctx, mut app) = start();
    app.add_image(&ctx, photo(20, 20), None);
    // Mode caméra sans vraie caméra : `doc` devient celui du flux.
    std::mem::swap(&mut app.doc, &mut app.camera.other_doc);
    app.mode = Mode::Camera;
    app.canvas.set_tool(Tool::Crop);
    app.refuse_crop_on_stream();
    assert_eq!(app.canvas.tool(), Tool::Select);
    assert!(app.toast.as_ref().is_some_and(|t| t.1), "refus expliqué");
    // Et un cadre arrivé quand même n'y touche pas.
    app.crop_to(Pt::new(1.0, 1.0), Pt::new(5.0, 5.0), 0.0);
    assert!(app.doc.crop.is_none());
}
