//! Coquille : reprise d'une session sauvegardée, raccourcis de la table et
//! fenêtres d'aide, réglages voisins retenus.

use super::{MeterOscopeApp, Mode};
use crate::session::Slot;
use image::RgbaImage;
use meteroscope_core::{Pt, Shape, Tool};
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

    fn png(&self, name: &str, w: u32, h: u32) -> PathBuf {
        let p = self.0.join(name);
        io::save_image(&RgbaImage::new(w, h), &p).unwrap();
        p
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start() -> (egui::Context, MeterOscopeApp) {
    meteroscope_i18n::set_language("fr");
    (egui::Context::default(), MeterOscopeApp::blank())
}

fn marker(app: &mut MeterOscopeApp, x: f64) {
    app.doc.add(Shape::Marker { p: Pt::new(x, 1.0) });
}

/// Ce que fait la sauvegarde périodique, puis un nouveau lancement : écrit
/// la session de `app` dans `slot` et la reprend dans une application neuve.
fn relaunch(app: &mut MeterOscopeApp, slot: &Slot) -> (egui::Context, MeterOscopeApp) {
    app.session_observe();
    slot.write(&app.session_shot()).unwrap();
    let (ctx, mut next) = start();
    next.autosave.root = app.autosave.root.clone();
    next.restore_session(&ctx, slot.read().unwrap());
    (ctx, next)
}

fn press(ctx: &egui::Context, app: &mut MeterOscopeApp, modifiers: egui::Modifiers, key: egui::Key) {
    let mut raw = egui::RawInput::default();
    raw.events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
    let mut out = ctx.run_pass(raw, |ctx| app.shortcuts(ctx));
    out.textures_delta.clear();
}

/// Travailler, fermer, relancer : la série complète revient, avec ses
/// mesures, l'échelle, l'image affichée, la capture sans fichier et l'image
/// pivotée ; rien n'étant enregistré, le travail reste marqué modifié.
#[test]
fn session_reprise_au_lancement() {
    let dir = TestDir::new("shell-session");
    let slot = Slot::lock(&dir.0.join("sessions").join("1")).unwrap();
    let (ctx, mut app) = start();
    // Une photo avec deux mesures et une échelle.
    app.open_paths(&ctx, vec![dir.png("a.png", 40, 30)]);
    assert!(app.doc.calibration.set_from_reference(100.0, 1.0, "mm"));
    marker(&mut app, 1.0);
    marker(&mut app, 2.0);
    app.session_observe();
    // Une capture (pixels sans fichier), avec une mesure.
    app.add_image(&ctx, RgbaImage::from_pixel(40, 30, image::Rgba([9, 8, 7, 255])), None);
    marker(&mut app, 3.0);
    app.session_observe();
    // Une photo pivotée d'un quart de tour : son fichier n'est plus fidèle.
    app.open_paths(&ctx, vec![dir.png("c.png", 20, 10)]);
    app.transform(io::Transform::RotateRight);
    app.session_observe();
    // On ferme sur la capture.
    app.series_step(&ctx, -1);
    assert_eq!((app.series.model.len(), app.series.model.active()), (3, 1));
    assert!(app.is_dirty());

    let (_ctx, back) = relaunch(&mut app, &slot);
    assert_eq!((back.series.model.len(), back.series.model.active()), (3, 1));
    let docs: Vec<usize> = back.series.model.docs(&back.doc).map(|(_, d)| d.measurements.len()).collect();
    assert_eq!(docs, [2, 1, 0]);
    assert!(back.series.model.docs(&back.doc).next().unwrap().1.calibration.is_calibrated());
    // La capture est affichée, avec ses pixels.
    assert_eq!(back.image.as_ref().map(|i| (i.dimensions(), i.get_pixel(0, 0).0)), Some(((40, 30), [9, 8, 7, 255])));
    // L'image pivotée revient pivotée (10 × 20), la photo intacte garde son fichier.
    let paths: Vec<PathBuf> = back.series.model.entries().iter().map(|e| e.path.clone().unwrap()).collect();
    assert_eq!(paths[0], dir.0.join("a.png"));
    assert!(paths[1].starts_with(slot.images_dir()) && paths[2].starts_with(slot.images_dir()));
    assert_eq!(io::image_dimensions(&paths[2]), Some((10, 20)));
    assert!(back.is_dirty(), "travail non enregistré : toujours marqué modifié");
    assert!(back.project_path.is_none());
    assert!(back.mode == Mode::Image);
}

/// Enregistrer un travail repris : le projet ne cite aucun fichier du dossier
/// des sessions (les images y sont recopiées à côté de lui), et il n'est plus
/// marqué modifié.
#[test]
fn enregistrer_un_travail_repris() {
    let dir = TestDir::new("shell-session-enregistrer");
    let root = dir.0.join("sessions");
    let slot = Slot::lock(&root.join("1")).unwrap();
    let (ctx, mut app) = start();
    app.autosave.root = Some(root.clone());
    app.add_image(&ctx, RgbaImage::from_pixel(8, 6, image::Rgba([1, 2, 3, 255])), None);
    marker(&mut app, 1.0);
    app.session_observe();
    app.add_image(&ctx, RgbaImage::new(8, 6), None);
    let (_ctx, mut back) = relaunch(&mut app, &slot);
    assert!(back.is_dirty());
    let project = dir.0.join("travail").join("piece.meteroscope");
    std::fs::create_dir_all(project.parent().unwrap()).unwrap();
    back.project_path = Some(project.clone());
    back.save_project(false);
    assert!(!back.is_dirty(), "{:?}", back.toast.as_ref().map(|t| &t.0));
    let saved = io::load_series(&project).unwrap();
    assert_eq!(saved.images.len(), 2);
    for i in &saved.images {
        let p = i.image_path.as_ref().unwrap();
        assert!(p.starts_with(project.parent().unwrap()) && !p.starts_with(&root) && !i.missing, "{p:?}");
    }
    assert_eq!(io::load_image(saved.images[0].image_path.as_ref().unwrap()).unwrap().get_pixel(0, 0).0, [1, 2, 3, 255]);
    assert_eq!(saved.images[0].document.measurements.len(), 1);
    // La session suivante est celle d'un projet enregistré : reprise sans marque.
    let (_ctx, again) = relaunch(&mut back, &slot);
    assert!(!again.is_dirty());
    assert_eq!((again.project_path.as_deref(), again.series.model.len()), (Some(project.as_path()), 2));
}

/// Une seule image : reprise modifiée si l'on y a travaillé, intacte sinon.
#[test]
fn session_d_une_seule_image() {
    let dir = TestDir::new("shell-session-une");
    let slot = Slot::lock(&dir.0.join("sessions").join("1")).unwrap();
    let (ctx, mut app) = start();
    app.open_paths(&ctx, vec![dir.png("a.png", 40, 30)]);
    let (_ctx, back) = relaunch(&mut app, &slot);
    assert_eq!(back.series.model.len(), 1);
    assert!(!back.is_dirty() && !back.can_undo(), "image ouverte sans rien y faire");
    marker(&mut app, 1.0);
    let (ctx2, mut back) = relaunch(&mut app, &slot);
    assert_eq!(back.doc.measurements.len(), 1);
    assert!(back.is_dirty());
    assert_eq!(back.image.as_ref().map(|i| i.dimensions()), Some((40, 30)));
    // La reprise n'est pas une étape à annuler.
    back.undo(&ctx2);
    assert_eq!((back.series.model.len(), back.doc.measurements.len()), (1, 1));
}

/// Session précédente reprise depuis le menu : elle remplace le travail en
/// cours, que Ctrl+Z rétablit, comme à l'ouverture d'un projet.
#[test]
fn reprise_a_la_demande_puis_annulation() {
    let dir = TestDir::new("shell-session-menu");
    let slot = Slot::lock(&dir.0.join("sessions").join("1")).unwrap();
    let (ctx, mut old) = start();
    old.open_paths(&ctx, vec![dir.png("a.png", 40, 30), dir.png("b.png", 40, 30)]);
    marker(&mut old, 1.0);
    old.session_observe();
    slot.write(&old.session_shot()).unwrap();

    let (ctx, mut app) = start();
    app.open_paths(&ctx, vec![dir.png("c.png", 20, 10)]);
    marker(&mut app, 5.0);
    marker(&mut app, 6.0);
    app.clear_workspace(&ctx);
    app.restore_session(&ctx, slot.read().unwrap());
    assert_eq!((app.series.model.len(), app.doc.measurements.len()), (2, 1));
    assert!(app.is_dirty());
    assert!(!app.series_can_undo(), "la reprise n'est pas une étape de la série");
    app.undo(&ctx);
    assert_eq!((app.series.model.len(), app.doc.measurements.len()), (1, 2), "le travail remplacé revient");
    assert_eq!(app.image.as_ref().map(|i| i.dimensions()), Some((20, 10)));
}

/// F1 ouvre l'aide des raccourcis, Échap la referme avant tout autre effet.
#[test]
fn f1_et_echap() {
    let (ctx, mut app) = start();
    app.add_image(&ctx, RgbaImage::new(8, 6), None);
    app.canvas.set_tool(Tool::Calibrate);
    press(&ctx, &mut app, egui::Modifiers::NONE, egui::Key::F1);
    assert!(app.help.shortcuts_open);
    press(&ctx, &mut app, egui::Modifiers::NONE, egui::Key::Escape);
    assert!(!app.help.shortcuts_open);
    assert_eq!(app.canvas.tool(), Tool::Calibrate, "Échap n'a fermé que l'aide");
    press(&ctx, &mut app, egui::Modifiers::NONE, egui::Key::Escape);
    assert_eq!(app.canvas.tool(), Tool::Select);
}

/// Chaque raccourci de la table agit : ceux de la coquille par `run`, ceux
/// que l'aide annonce comme exécutés ailleurs par leur propre chemin.
#[test]
fn les_raccourcis_de_la_table_agissent() {
    use crate::shortcuts::{Action, BINDINGS};
    let dir = TestDir::new("shell-raccourcis");
    let (ctx, mut app) = start();
    app.open_paths(&ctx, vec![dir.png("a.png", 40, 30), dir.png("b.png", 40, 30)]);
    let keys = |a: Action| BINDINGS.iter().find(|b| b.action == a).unwrap().keys;
    // Changement d'image : touches exécutées par la série.
    assert_eq!(app.series.model.active(), 0);
    press(&ctx, &mut app, keys(Action::NextImage)[0].modifiers, keys(Action::NextImage)[0].logical_key);
    assert_eq!(app.series.model.active(), 1);
    press(&ctx, &mut app, keys(Action::PreviousImage)[0].modifiers, keys(Action::PreviousImage)[0].logical_key);
    assert_eq!(app.series.model.active(), 0);
    // Annuler / rétablir, y compris la seconde combinaison de Rétablir.
    marker(&mut app, 1.0);
    let ctrl = egui::Modifiers::COMMAND;
    for redo in keys(Action::Redo) {
        press(&ctx, &mut app, keys(Action::Undo)[0].modifiers, keys(Action::Undo)[0].logical_key);
        assert_eq!(app.doc.measurements.len(), 0, "{redo:?}");
        press(&ctx, &mut app, redo.modifiers, redo.logical_key);
        assert_eq!(app.doc.measurements.len(), 1, "{redo:?}");
    }
    // Supprimer la sélection, par chacune des deux touches.
    for k in keys(Action::Delete) {
        app.doc.selected = app.doc.measurements.first().map(|m| m.id);
        press(&ctx, &mut app, k.modifiers, k.logical_key);
        assert!(app.doc.measurements.is_empty(), "{k:?}");
        app.undo(&ctx);
    }
    // Un outil par sa lettre (lue dans la palette, comme le fait l'aide).
    let length = Tool::Draw(meteroscope_core::ShapeKind::Length);
    press(&ctx, &mut app, egui::Modifiers::NONE, meteroscope_panels::tool_shortcut(length).unwrap());
    assert_eq!(app.canvas.tool(), length);
    // Nouveau travail.
    press(&ctx, &mut app, ctrl, keys(Action::New)[0].logical_key);
    assert!(app.image.is_none());
    // Le collage est lu par `clipboard::paste_requested` sur la même touche.
    assert_eq!(keys(Action::Paste), [egui::KeyboardShortcut::new(ctrl, egui::Key::V)]);
}

/// Les réglages voisins sont retenus : filtre, réglages du profil, outils
/// des groupes, préréglages d'échelle partent des réglages fournis.
#[test]
fn l_application_part_des_reglages() {
    use meteroscope_core::profile::ProfileParams;
    meteroscope_i18n::set_language("fr");
    let mut s = crate::settings::Settings::default();
    s.set_filter(None);
    s.set_profile(&ProfileParams { band: 7.0, ..Default::default() }, true);
    let mut groups = meteroscope_panels::GroupTools::default();
    groups.remember(Tool::Draw(meteroscope_core::ShapeKind::Arc));
    s.set_group_tools(&groups);
    let app = MeterOscopeApp::with_settings(s);
    assert_eq!(app.filter, None);
    assert_eq!(app.profiles.defaults().band, 7.0);
    assert_eq!(app.group_tools, groups);
    // Sans réglage : les valeurs par défaut, et aucune sauvegarde de session en test.
    let app = MeterOscopeApp::blank();
    assert_eq!(app.filter, Some(io::RotationFilter::default()));
    assert!(app.autosave.root.is_none());
}

/// Un travail non enregistré que l'on remplace reste sur le disque, proposé
/// parmi les sessions précédentes, même si l'application se ferme ensuite ;
/// s'il revient par Ctrl+Z, il n'y est plus proposé.
#[test]
fn travail_remplace_garde_sur_le_disque() {
    let dir = TestDir::new("shell-session-remplace");
    let root = dir.0.join("sessions");
    let (ctx, mut app) = start();
    app.autosave_start(&ctx, Some(root.clone()), true);
    app.add_image(&ctx, RgbaImage::from_pixel(8, 6, image::Rgba([4, 5, 6, 255])), None);
    marker(&mut app, 1.0);
    app.series_frame(&ctx);
    app.autosave_frame(&ctx);
    app.session_settle();
    assert!(app.autosave.others.is_empty());
    // Ctrl+N par mégarde.
    app.new_work(&ctx);
    app.session_settle();
    assert_eq!(app.autosave.others.len(), 1, "le travail remplacé est proposé");
    // Ctrl+Z : il revient à l'écran, plus rien de côté.
    app.undo(&ctx);
    app.session_settle();
    assert_eq!(app.doc.measurements.len(), 1);
    assert!(app.autosave.others.is_empty());
    // De nouveau remplacé, puis fermeture sans y revenir.
    app.new_work(&ctx);
    app.autosave_finish();
    drop(app);
    let (ctx, mut next) = start();
    next.autosave_start(&ctx, Some(root), true);
    assert!(next.image.is_none(), "fermé sans rien d'ouvert : rien n'est repris d'office");
    assert_eq!(next.autosave.others.len(), 1);
    let parked = next.autosave.others[0].dir.clone();
    next.resume_session(&ctx, &parked);
    assert_eq!(next.doc.measurements.len(), 1);
    assert_eq!(next.image.as_ref().map(|i| i.get_pixel(0, 0).0), Some([4, 5, 6, 255]));
    assert!(next.is_dirty() && next.autosave.others.is_empty());
    next.autosave_finish();
}

/// Un travail enregistré et non modifié n'a pas à être gardé de côté.
#[test]
fn travail_enregistre_non_mis_de_cote() {
    let dir = TestDir::new("shell-session-propre");
    let (ctx, mut app) = start();
    app.autosave_start(&ctx, Some(dir.0.join("sessions")), true);
    app.open_paths(&ctx, vec![dir.png("a.png", 40, 30)]);
    app.series_frame(&ctx);
    assert!(!app.work_to_keep());
    app.new_work(&ctx);
    app.session_settle();
    assert!(app.autosave.others.is_empty());
    app.autosave_finish();
}

/// Un collage sans aucune mesure est du travail à garder : aucun fichier ne
/// contient cette image. Remplacé puis l'application fermée, il reste
/// proposé avec ses pixels.
#[test]
fn collage_sans_mesure_garde() {
    let dir = TestDir::new("shell-session-collage");
    let root = dir.0.join("sessions");
    let (ctx, mut app) = start();
    app.autosave_start(&ctx, Some(root.clone()), true);
    app.add_image(&ctx, RgbaImage::from_pixel(8, 6, image::Rgba([7, 7, 7, 255])), None);
    app.series_frame(&ctx);
    app.autosave_frame(&ctx);
    assert!(!app.is_dirty(), "coller n'est pas modifier…");
    assert!(app.work_to_keep(), "… mais l'image n'existe nulle part ailleurs");
    app.new_work(&ctx);
    app.autosave_finish();
    drop(app);
    let (ctx, mut next) = start();
    next.autosave_start(&ctx, Some(root), true);
    assert_eq!(next.autosave.others.len(), 1);
    let parked = next.autosave.others[0].dir.clone();
    next.resume_session(&ctx, &parked);
    assert_eq!(next.image.as_ref().map(|i| i.get_pixel(0, 0).0), Some([7, 7, 7, 255]), "{:?}", next.toast.as_ref().map(|t| &t.0));
    // Repris, il est marqué non enregistré, et reste à garder.
    assert!(next.is_dirty() && next.work_to_keep());
    next.autosave_finish();
}

/// Une sauvegarde qui échoue est dite dans la barre d'état, une seule fois,
/// et retentée ; elle réussit dès que la cause disparaît.
#[test]
fn echec_de_sauvegarde_signale_et_retente() {
    let dir = TestDir::new("shell-session-echec");
    let root = dir.0.join("sessions");
    let (ctx, mut app) = start();
    app.autosave_start(&ctx, Some(root.clone()), true);
    app.add_image(&ctx, RgbaImage::new(8, 6), None);
    app.series_frame(&ctx);
    // Le dossier d'images de l'emplacement est remplacé par un fichier : écriture impossible.
    let images = root.join("1").join("images");
    let _ = std::fs::remove_dir_all(&images);
    std::fs::write(&images, "").unwrap();
    app.autosave_frame(&ctx);
    app.session_settle();
    assert!(app.toast.as_ref().is_some_and(|t| t.1), "échec signalé");
    assert!(app.autosave.key.is_none(), "à retenter même si le travail ne change pas");
    app.toast = None;
    app.autosave.checked = None;
    app.autosave_frame(&ctx);
    app.session_settle();
    assert!(app.toast.is_none(), "pas de message à chaque essai");
    // La cause disparaît : la sauvegarde suivante passe.
    std::fs::remove_file(&images).unwrap();
    app.autosave.checked = None;
    app.autosave_frame(&ctx);
    app.session_settle();
    assert!(app.autosave.key.is_some() && !app.autosave.failing);
    assert!(root.join("1").join("session.meteroscope").is_file());
    app.autosave_finish();
}

/// Session modifiée reprise alors que son projet a été enregistré depuis
/// ailleurs : c'est dit à la reprise, puisque « Enregistrer » le remplacerait.
#[test]
fn projet_enregistre_ailleurs_depuis_la_session() {
    let dir = TestDir::new("shell-session-projet");
    let slot = Slot::lock(&dir.0.join("sessions").join("1")).unwrap();
    let (ctx, mut app) = start();
    app.open_paths(&ctx, vec![dir.png("a.png", 40, 30), dir.png("b.png", 40, 30)]);
    let project = dir.0.join("piece.meteroscope");
    app.project_path = Some(project.clone());
    app.save_project(false);
    marker(&mut app, 1.0);
    // Session plus récente que le projet : reprise ordinaire.
    let (_ctx, back) = relaunch(&mut app, &slot);
    assert!(back.is_dirty());
    assert_eq!(back.toast.as_ref().map(|t| t.0.as_str()), Some(meteroscope_i18n::tr!("msg.session_restored")));
    // Le projet est réenregistré ailleurs après la sauvegarde de la session.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    std::fs::File::options().write(true).open(&project).unwrap().set_modified(later).unwrap();
    let (_ctx, back) = relaunch(&mut app, &slot);
    assert!(back.is_dirty() && back.project_path.as_deref() == Some(project.as_path()));
    let said = back.toast.as_ref().map(|t| t.0.clone()).unwrap();
    assert!(said.contains("piece.meteroscope") && said != meteroscope_i18n::tr!("msg.session_restored"), "{said}");
}

/// La liste des sessions précédentes est relue à l'ouverture du menu : une
/// autre instance fermée entre-temps y apparaît, et une session montrée est
/// notée comme vue (son délai de suppression ne court que de là).
#[test]
fn menu_des_sessions_relu_a_l_ouverture() {
    let dir = TestDir::new("shell-session-menu-relu");
    let root = dir.0.join("sessions");
    // Une autre instance, avec un travail non enregistré.
    let (ctx, mut other) = start();
    other.autosave_start(&ctx, Some(root.clone()), true);
    other.add_image(&ctx, RgbaImage::new(8, 6), None);
    other.series_frame(&ctx);
    other.autosave_frame(&ctx);
    other.session_settle();
    let (ctx, mut app) = start();
    app.autosave_start(&ctx, Some(root.clone()), true);
    assert!(app.autosave.others.is_empty(), "tenue par l'autre instance");
    other.autosave_finish();
    drop(other);
    // Le menu s'ouvre plus tard.
    app.autosave.listed = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(2));
    let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
        egui::Area::new(egui::Id::unique("menu")).show(ctx, |ui| app.session_menu(ui));
    });
    out.textures_delta.clear();
    assert_eq!(app.autosave.others.len(), 1);
    assert!(app.autosave.others[0].dir.join("seen").is_file());
    app.autosave_finish();
}

/// Les touches d'édition que l'aide annonce à la main (lues par la liste et
/// par la vue image, hors de la table de la coquille) agissent comme annoncé.
#[test]
fn les_touches_d_edition_de_l_aide_agissent() {
    use crate::help::{ARROWS, DUPLICATE, SELECT_ALL};
    let (ctx, mut app) = start();
    app.add_image(&ctx, RgbaImage::new(200, 100), None);
    marker(&mut app, 10.0);
    marker(&mut app, 20.0);
    // Une passe d'interface avec la liste des mesures et la vue image.
    // La vue ne lit le clavier que devant une image.
    let tex = ctx.load_texture("essai", egui::ColorImage::filled([200, 100], egui::Color32::GRAY), Default::default());
    let pass = |app: &mut MeterOscopeApp, modifiers: egui::Modifiers, key: egui::Key| {
        let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), ..Default::default() };
        raw.events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
        let mut out = ctx.run_pass(raw, |ctx| {
            egui::Area::new(egui::Id::unique("liste")).show(ctx, |ui| {
                meteroscope_panels::measurements_panel(ui, &mut app.doc);
            });
            egui::Area::new(egui::Id::unique("vue")).show(ctx, |ui| {
                ui.set_min_size(egui::vec2(400.0, 300.0));
                app.canvas.show(ui, &mut app.doc, Some((&tex, [200, 100])));
            });
        });
        out.textures_delta.clear();
    };
    let none = egui::Modifiers::NONE;
    // Tout sélectionner, puis dupliquer : deux copies.
    app.doc.selected = app.doc.measurements.first().map(|m| m.id);
    pass(&mut app, none, egui::Key::F13);
    pass(&mut app, SELECT_ALL.modifiers, SELECT_ALL.logical_key);
    assert_eq!(meteroscope_panels::selection(&ctx, &app.doc).len(), 2);
    pass(&mut app, DUPLICATE.modifiers, DUPLICATE.logical_key);
    assert_eq!(app.doc.measurements.len(), 4);
    // Flèches : la mesure sélectionnée avance d'un pixel, de dix avec Maj.
    let id = app.doc.add(Shape::Marker { p: Pt::new(50.0, 50.0) });
    app.doc.selected = Some(id);
    let at = |app: &MeterOscopeApp| app.doc.get(id).map(|m| m.shape.points()[0]).unwrap();
    pass(&mut app, none, egui::Key::F13);
    assert!(ARROWS.contains(&egui::Key::ArrowRight) && ARROWS.contains(&egui::Key::ArrowDown));
    pass(&mut app, none, egui::Key::ArrowRight);
    assert_eq!(at(&app), Pt::new(51.0, 50.0));
    pass(&mut app, egui::Modifiers::SHIFT, egui::Key::ArrowDown);
    assert_eq!(at(&app), Pt::new(51.0, 60.0));
}
