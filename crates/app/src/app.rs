//! Coquille de l'application : barre d'outils, panneaux, raccourcis, fichiers.

use meteroscope_i18n::tr;
use crate::camera_view::CameraView;
use crate::detect_view::DetectView;
use egui::{Align, Color32, ColorImage, Layout, RichText, TextureHandle, TextureOptions, Ui};
use image::RgbaImage;
use meteroscope_canvas::Canvas;
use meteroscope_core::{Document, ImageAdjust, Orientation, Tool};
use meteroscope_io as io;
use meteroscope_panels::{CalibrationDialog, PerspectiveDialog};
use crate::clipboard::Pasted;
use crate::history::{ImageHistory, Workspace};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

mod autosave;
mod live;
mod export;
mod series;
pub(crate) use autosave::WorkMarks;
pub(crate) use series::SeriesState;
#[cfg(test)]
mod shell_tests;
#[cfg(test)]
mod undo_tests;
#[cfg(test)]
mod open_tests;
#[cfg(test)]
mod image_tests;

#[derive(PartialEq)]
enum Mode {
    Image,
    Camera,
}

pub struct MeterOscopeApp {
    doc: Document,
    /// Image d'origine (pleine résolution, non réglée). Partagée avec le fil
    /// qui calcule le redressement.
    image: Option<Arc<RgbaImage>>,
    /// Incrémenté chaque fois que l'image de travail change (pixels de
    /// `image`, ou image corrigée de la perspective).
    image_gen: u64,
    /// Orientation (quarts de tour, miroirs) dans laquelle se trouvent les
    /// pixels de `image` ; celle du document fait foi après une annulation.
    applied: Orientation,
    /// Orientation de l'image telle qu'elle est dans le fichier `image_path`.
    file_orientation: Orientation,
    /// Image corrigée de la perspective (`Document::perspective`) et
    /// recadrée (`Document::crop`), sur laquelle on travaille alors ;
    /// reconstruite à partir de `image`.
    flat: Option<Flat>,
    /// `flat` vient de changer : texture à refaire, vue à réajuster.
    flat_changed: bool,
    texture: Option<TextureHandle>,
    /// Filtre de redressement (`None` : rotation par la carte graphique).
    filter: Option<io::RotationFilter>,
    /// Ce que contient `texture` : génération de l'image, rotation et
    /// filtre si elle est redressée (`NO_KEY` : droite, pivotée à
    /// l'affichage), et réglage d'affichage du document.
    texture_state: TexState,
    /// Image redressée (avant réglage d'affichage), gardée tant que l'image,
    /// l'angle et le filtre ne changent pas.
    straight: Option<Straight>,
    /// Redressement en cours de calcul hors du fil d'interface.
    job: Option<Job>,
    /// Calcul qui a échoué : on ne le relance pas, l'aperçu GPU reste.
    failed: Option<(u64, TexKey)>,
    image_path: Option<PathBuf>,
    project_path: Option<PathBuf>,
    /// Série d'images du projet ; `doc` et `image` sont ceux de l'image affichée.
    series: series::SeriesState,
    /// Un glisser de curseur de réglage (luminosité, contraste) a déjà posé
    /// son pas d'annulation : les valeurs suivantes le prolongent.
    adjust_drag: bool,
    canvas: Canvas,
    calibration: CalibrationDialog,
    perspective: PerspectiveDialog,
    /// Préréglages d'échelle et option « garder l'échelle pour l'image suivante ».
    scale_presets: meteroscope_core::ScalePresets,
    /// Outil montré par chaque groupe de la palette (préférence enregistrée).
    group_tools: meteroscope_panels::GroupTools,
    mode: Mode,
    camera: CameraView,
    detect: DetectView,
    /// Profils d'intensité : résultats calculés sur l'image, panneau de la courbe.
    profiles: crate::profile_view::ProfileView,
    toast: Option<(String, bool, Instant)>,
    /// Travaux remplacés (projet ouvert, nouveau travail), rétablis par Ctrl+Z.
    history: ImageHistory<Workspace, String>,
    /// Échelle du travail précédent : celle de la première image du suivant
    /// si « garder l'échelle pour l'image suivante » est cochée.
    kept_scale: meteroscope_core::Calibration,
    /// Réglages retenus d'un lancement à l'autre (récents, unité, décimales…).
    settings: crate::settings::Settings,
    /// Sauvegarde automatique de la session (filet de sécurité de la fermeture).
    autosave: autosave::Autosave,
    /// Ce que la sauvegarde de session sait du travail en cours.
    marks: WorkMarks,
    /// Fenêtres d'aide (raccourcis, À propos).
    help: crate::help::Help,
}

/// Rotation et filtre d'une texture redressée.
type TexKey = (f64, Option<io::RotationFilter>);
/// Texture non redressée.
const NO_KEY: TexKey = (0.0, None);
/// Génération de l'image, redressement et réglage d'affichage d'une texture.
type TexState = (u64, TexKey, ImageAdjust);

struct Straight {
    key: TexKey,
    generation: u64,
    image: RgbaImage,
    /// Taille de l'image redressée, en pixels de l'image d'origine.
    size: egui::Vec2,
}

struct Job {
    key: TexKey,
    generation: u64,
    rx: mpsc::Receiver<io::Straightened>,
}

struct Flat {
    /// Correction, recadrage et filtre pour lesquels `image` a été construite.
    key: (Option<meteroscope_core::Perspective>, Option<meteroscope_core::Crop>, io::RotationFilter),
    /// `None` : correction et recadrage inapplicables (projet abîmé), on montre la photo.
    image: Option<Arc<RgbaImage>>,
}

/// Image de travail : la photo, ou sa version corrigée de la perspective
/// et recadrée.
/// Fonction libre pour n'emprunter que ces deux champs.
fn work<'a>(flat: &'a Option<Flat>, image: &'a Option<Arc<RgbaImage>>) -> Option<&'a Arc<RgbaImage>> {
    flat.as_ref().and_then(|f| f.image.as_ref()).or(image.as_ref())
}

impl MeterOscopeApp {
    /// Lancement : sans fichier, la session sauvegardée est reprise ; avec
    /// un fichier, celui-ci s'ouvre et la session reste dans son emplacement
    /// (menu « Ouvrir », « Session précédente »).
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Option<PathBuf>, settings: crate::settings::Settings) -> Self {
        let mut app = Self::with_settings(settings);
        meteroscope_core::measure::set_decimals(app.settings.decimals);
        app.canvas.set_line_width(app.settings.line_width());
        if let Some(u) = &app.settings.calibration_unit {
            app.calibration.set_unit(u);
        }
        app.autosave_start(&cc.egui_ctx, crate::session::root(), initial.is_none());
        if let Some(p) = initial {
            app.open_paths(&cc.egui_ctx, vec![p]);
        }
        app
    }

    /// Application sans image, en mode Image, avec les réglages par défaut :
    /// celle des tests, qui ne lit ni n'écrit rien chez l'utilisateur.
    #[cfg(test)]
    fn blank() -> Self {
        Self::with_settings(Default::default())
    }

    /// Application sans image, en mode Image.
    fn with_settings(settings: crate::settings::Settings) -> Self {
        Self {
            doc: Document::new(),
            image: None,
            image_gen: 0,
            applied: Orientation::IDENTITY,
            file_orientation: Orientation::IDENTITY,
            flat: None,
            flat_changed: false,
            texture: None,
            filter: settings.filter(),
            texture_state: (0, NO_KEY, ImageAdjust::default()),
            straight: None,
            job: None,
            failed: None,
            image_path: None,
            project_path: None,
            series: series::SeriesState::default(),
            adjust_drag: false,
            canvas: Canvas::default(),
            calibration: CalibrationDialog::default(),
            perspective: PerspectiveDialog::default(),
            scale_presets: settings.scale_presets(),
            group_tools: settings.group_tools(),
            mode: Mode::Image,
            camera: CameraView::default(),
            detect: DetectView::default(),
            profiles: crate::profile_view::ProfileView::with_defaults(settings.profile()),
            toast: None,
            history: ImageHistory::default(),
            kept_scale: Default::default(),
            settings,
            autosave: Default::default(),
            marks: Default::default(),
            help: Default::default(),
        }
    }

    // ---------- messages ----------

    fn info(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), false, Instant::now()));
    }
    fn error(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), true, Instant::now()));
    }
    fn report<T>(&mut self, r: anyhow::Result<T>, ok: &str) -> Option<T> {
        match r {
            Ok(v) => {
                if !ok.is_empty() {
                    self.info(ok);
                }
                Some(v)
            }
            Err(e) => {
                self.error(format!("{e:#}"));
                None
            }
        }
    }

    // ---------- image ----------

    /// Image de travail : la photo, ou sa version corrigée de la perspective
    /// et recadrée. C'est elle que l'on affiche, mesure et exporte (réglée
    /// pour l'affichage et les exports, telle quelle pour les profils et la
    /// détection).
    fn work_image(&self) -> Option<&RgbaImage> {
        work(&self.flat, &self.image).map(|img| &**img)
    }

    /// Met l'image de travail en accord avec `Document::perspective` et
    /// `Document::crop` (outil, annulation, projet ouvert, changement de filtre…).
    fn sync_flat(&mut self) {
        // Sans filtre choisi (rotation par la carte graphique) : Lanczos.
        let filter = self.filter.unwrap_or_default();
        let (p, c) = (self.doc.perspective.as_ref(), self.doc.crop.as_ref());
        let wanted = self.image.as_ref().filter(|_| p.is_some() || c.is_some()).map(|_| (p, c, filter));
        if self.flat.as_ref().map(|f| (f.key.0.as_ref(), f.key.1.as_ref(), f.key.2)) == wanted {
            return;
        }
        self.flat = match (wanted, &self.image) {
            (Some((p, c, filter)), Some(img)) => {
                Some(Flat { key: (p.cloned(), c.cloned(), filter), image: io::work_image(img, &self.doc, filter).map(Arc::new) })
            }
            _ => None,
        };
        self.flat_changed = true;
        // L'image de travail a changé : redressement, profils et détection sont à refaire.
        self.image_gen += 1;
        self.straight = None;
        self.profiles.invalidate();
        self.detect.invalidate();
    }

    /// Rotation et filtre dont dépend la texture : sans filtre, la texture
    /// reste droite et c'est l'affichage qui la fait pivoter.
    fn wanted_key(&self) -> TexKey {
        match self.filter {
            Some(f) if self.doc.rotation != 0.0 => (self.doc.rotation, Some(f)),
            _ => NO_KEY,
        }
    }

    /// L'image redressée demandée est prête.
    fn have_straight(&self) -> bool {
        let key = self.wanted_key();
        self.straight.as_ref().is_some_and(|s| s.key == key && s.generation == self.image_gen)
    }

    /// Ce que la texture devrait contenir avec ce qui est disponible.
    fn target_state(&self) -> TexState {
        (self.image_gen, if self.have_straight() { self.wanted_key() } else { NO_KEY }, self.doc.adjust)
    }

    /// Un redressement est à calculer et aucun calcul n'occupe le fil de travail.
    fn should_start_job(&self) -> bool {
        let key = self.wanted_key();
        self.image.is_some() && key.1.is_some() && !self.have_straight() && self.job.is_none() && self.failed != Some((self.image_gen, key))
    }

    /// La texture n'est pas (encore) celle qu'il faut.
    fn texture_pending(&self) -> bool {
        self.target_state() != self.texture_state || self.should_start_job()
    }

    /// Les pixels de `image` viennent de changer.
    fn pixels_changed(&mut self) {
        self.image_gen += 1;
        self.straight = None;
        // L'image corrigée de la perspective en dérive : à reconstruire.
        self.flat = None;
        // La vignette de la série suit.
        self.series_pixels_changed();
        // Les profils d'intensité se lisent dans ces pixels.
        self.profiles.invalidate();
        // Une détection en cours appartient aux anciens pixels.
        self.detect.invalidate();
    }

    /// Remet les pixels dans l'orientation du document : un quart de tour ou
    /// un miroir annulé (ou rétabli) revient avec les mesures et l'angle.
    fn sync_orientation(&mut self) {
        // En mode caméra, `self.doc` est le document du flux, pas celui de l'image.
        if self.mode == Mode::Camera {
            return;
        }
        let Some(img) = &self.image else { return };
        if let Some(out) = io::sync_orientation(img, &mut self.applied, &self.doc) {
            self.image = Some(Arc::new(out));
            self.pixels_changed();
            self.canvas.fit();
        }
    }

    /// L'image en mémoire diffère du fichier `image_path` (pivotée, retournée).
    fn image_modified(&self) -> bool {
        self.applied != self.file_orientation
    }

    /// Lance le calcul de l'image redressée hors du fil d'interface.
    fn start_job(&mut self, ctx: &egui::Context) {
        let key = self.wanted_key();
        // On redresse l'image de travail : la photo, ou sa version corrigée de la perspective.
        let (Some(img), (deg, Some(filter))) = (work(&self.flat, &self.image), key) else { return };
        let max = ctx.input(|i| i.max_texture_side).max(1024) as u32;
        let (tx, rx) = mpsc::channel();
        let (img, ctx) = (Arc::clone(img), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(io::straighten(&img, deg, filter, max, io::WORK_BUDGET));
            ctx.request_repaint();
        });
        self.job = Some(Job { key, generation: self.image_gen, rx });
    }

    /// Tient la texture à jour sans bloquer l'interface : le redressement
    /// filtré se calcule en arrière-plan, et en attendant c'est la carte
    /// graphique qui fait pivoter la photo. Le résultat n'est retenu que si
    /// l'image, l'angle et le filtre sont toujours ceux de la demande.
    fn update_texture(&mut self, ctx: &egui::Context) {
        if let Some(job) = &self.job {
            match job.rx.try_recv() {
                Ok(s) => {
                    let job = self.job.take().unwrap();
                    if job.generation == self.image_gen && job.key == self.wanted_key() {
                        let size = egui::vec2(s.image.width() as f32, s.image.height() as f32) / s.frame.scale as f32;
                        self.straight = Some(Straight { key: job.key, generation: job.generation, image: s.image, size });
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    let job = self.job.take().unwrap();
                    self.failed = Some((job.generation, job.key));
                }
            }
        }
        // Un seul calcul à la fois : une demande périmée se termine d'abord.
        if self.should_start_job() {
            self.start_job(ctx);
        }
        if self.target_state() != self.texture_state {
            self.refresh_texture(ctx);
        }
    }

    /// (Re)construit la texture affichée à partir de l'image, du redressement
    /// disponible et des réglages.
    fn refresh_texture(&mut self, ctx: &egui::Context) {
        self.texture_state = self.target_state();
        let Some(img) = work(&self.flat, &self.image) else {
            self.texture = None;
            self.straight = None;
            self.canvas.set_baked(None);
            return;
        };
        let img: &RgbaImage = img;
        let reduced;
        let base = match &self.straight {
            Some(s) if self.texture_state.1 != NO_KEY => {
                self.canvas.set_baked(Some(s.size));
                &s.image
            }
            _ => {
                self.canvas.set_baked(None);
                // Les très grandes photos dépassent la taille de texture du GPU :
                // on affiche une version réduite, les mesures restent en pixels réels.
                let max = ctx.input(|i| i.max_texture_side).max(1024) as f64;
                let (w, h, k) = io::reduced_size(img.width(), img.height(), max / img.width().max(img.height()) as f64);
                if k < 1.0 {
                    reduced = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
                    &reduced
                } else {
                    img
                }
            }
        };
        let adjusted;
        let shown = if self.doc.adjust.is_neutral() {
            base
        } else {
            adjusted = io::adjust_image(base, &self.doc.adjust);
            &adjusted
        };
        let ci = ColorImage::from_rgba_unmultiplied([shown.width() as usize, shown.height() as usize], shown.as_raw());
        let opts = TextureOptions { magnification: egui::TextureFilter::Nearest, ..TextureOptions::LINEAR };
        self.texture = Some(ctx.load_texture("image", ci, opts));
    }

    fn set_filter(&mut self, filter: Option<io::RotationFilter>) {
        if filter != self.filter {
            self.filter = filter;
            self.settings.set_filter(filter);
        }
    }

    /// Ouvre une image déjà en mémoire (collage, tests) : comme tout ce qui
    /// s'ouvre, elle s'ajoute à ce qui est ouvert et forme une série à partir
    /// de la deuxième. Ctrl+Z la retire.
    fn add_image(&mut self, ctx: &egui::Context, img: RgbaImage, path: Option<PathBuf>) {
        self.series_add(ctx, vec![series::Incoming { path, size: img.dimensions(), pixels: Some(img), doc: None }]);
    }

    /// Met de côté tout ce qui est ouvert, récupérable par Ctrl+Z, et laisse
    /// l'application vide : seul endroit où un travail en remplace un autre
    /// (projet ouvert, nouveau travail).
    fn clear_workspace(&mut self, ctx: &egui::Context) {
        // D'abord rendre à l'image son document : en mode caméra, `doc` est celui du flux.
        self.mode_image();
        if self.image.is_some() {
            self.series_sync();
            self.kept_scale = self.series.model.carried(&self.doc);
            let old = self.take_workspace();
            self.history.replaced(old);
        }
        self.marks = WorkMarks::default();
        self.image = None;
        self.pixels_changed();
        self.image_path = None;
        self.project_path = None;
        self.doc = Document::new();
        self.applied = Orientation::IDENTITY;
        self.file_orientation = Orientation::IDENTITY;
        self.series_reset();
        self.close_dialogs();
        self.canvas.cancel();
        self.canvas.set_tool(Tool::Select);
        self.canvas.fit();
        self.refresh_texture(ctx);
    }

    /// Nouveau travail : retire toutes les images ouvertes. Pas de
    /// confirmation : Ctrl+Z les rétablit avec leurs mesures.
    fn new_work(&mut self, ctx: &egui::Context) {
        self.mode_image();
        if self.image.is_some() {
            self.clear_workspace(ctx);
            self.info(tr!("msg.new_work"));
        }
    }

    /// Un dialogue (échelle, perspective) attend une réponse : il se rapporte
    /// à l'image affichée, que les raccourcis ne doivent pas changer dessous.
    fn dialog_open(&self) -> bool {
        self.calibration.is_open() || self.perspective.is_open()
    }

    /// Ferme les dialogues sans rien appliquer : l'image à laquelle ils se
    /// rapportaient n'est plus celle affichée.
    fn close_dialogs(&mut self) {
        self.calibration.cancel();
        self.perspective.cancel();
        self.canvas.clear_perspective_quad();
    }

    /// Retire l'espace de travail courant (l'application reste sans image
    /// jusqu'à `put_workspace`).
    fn take_workspace(&mut self) -> Workspace {
        // Non enregistré, il reste aussi sur le disque (sessions précédentes).
        self.session_park();
        Workspace {
            image: self.image.take(),
            image_path: self.image_path.take(),
            applied: self.applied,
            file_orientation: self.file_orientation,
            project_path: self.project_path.take(),
            doc: std::mem::take(&mut self.doc),
            series: self.series_take(),
            marks: std::mem::take(&mut self.marks),
        }
    }

    fn put_workspace(&mut self, ctx: &egui::Context, w: Workspace) {
        self.image = w.image;
        self.pixels_changed();
        self.image_path = w.image_path;
        self.applied = w.applied;
        self.file_orientation = w.file_orientation;
        self.project_path = w.project_path;
        self.doc = w.doc;
        self.series_put(w.series);
        self.marks = w.marks;
        self.session_unpark();
        self.mode_image();
        self.close_dialogs();
        // L'image corrigée de la perspective suit l'image rétablie.
        self.sync_flat();
        self.flat_changed = false;
        self.canvas.set_tool(Tool::Select);
        self.canvas.fit();
        self.refresh_texture(ctx);
    }

    /// L'historique des travaux ne sert qu'en mode image (même sans image :
    /// après « Nouveau travail », Ctrl+Z rend le précédent) ; en mode caméra,
    /// `doc` est celui du flux.
    fn images_undoable(&self) -> bool {
        self.mode == Mode::Image
    }

    fn can_undo(&self) -> bool {
        self.series_can_undo() || (self.images_undoable() && self.history.can_undo())
    }
    fn can_redo(&self) -> bool {
        self.series_can_redo()
            || (self.images_undoable() && self.history.can_redo_with(self.series_revision(), || Self::series_key(&self.series, &self.doc)))
    }

    /// Annule dans le document ou la série, puis, leur historique épuisé, le
    /// remplacement du travail (projet ouvert, nouveau travail).
    fn undo(&mut self, ctx: &egui::Context) {
        if self.series_undo(ctx) || !self.images_undoable() || !self.history.can_undo() {
            return;
        }
        let current = self.take_workspace();
        match self.history.undo(current, |w| Self::series_key(&w.series, &w.doc)) {
            Ok(previous) => {
                self.put_workspace(ctx, previous);
                self.info(tr!("msg.image_restored"));
            }
            Err(current) => self.put_workspace(ctx, current),
        }
    }

    fn redo(&mut self, ctx: &egui::Context) {
        if self.series_redo(ctx) || !self.images_undoable() {
            return;
        }
        // Empreinte recalculée : un glisser modifie le document sans changer sa révision.
        let key = Self::series_key(&self.series, &self.doc);
        if !self.history.can_redo(&key) {
            return;
        }
        let current = self.take_workspace();
        match self.history.redo(current, &key) {
            Ok(next) | Err(next) => self.put_workspace(ctx, next),
        }
    }

    fn mode_image(&mut self) {
        if self.mode == Mode::Camera {
            self.leave_camera();
        }
    }

    /// L'image fixe a des modifications non enregistrées (en mode caméra, son
    /// document est mis de côté : les mesures du flux ne comptent pas).
    fn is_dirty(&self) -> bool {
        // Un travail repris d'une session sans avoir été enregistré reste modifié.
        self.series_dirty() || self.marks.unsaved
    }

    // ---------- fichiers ----------

    /// Dossier proposé par tous les dialogues de fichiers : le dernier
    /// utilisé, sinon celui du projet ou de l'image affichée.
    fn dialog_dir(&self) -> Option<&Path> {
        self.settings.dialog_dir().or_else(|| self.project_path.as_ref().or(self.image_path.as_ref()).and_then(|p| p.parent()))
    }

    /// Dialogue de fichiers placé dans ce dossier.
    fn file_dialog(&self, title: &str) -> rfd::FileDialog {
        let d = rfd::FileDialog::new().set_title(title);
        match self.dialog_dir() {
            Some(dir) => d.set_directory(dir),
            None => d,
        }
    }

    /// Ouvrir : une ou plusieurs images s'ajoutent à ce qui est ouvert, un
    /// projet le remplace (voir [`Self::open_paths`]).
    fn open_dialog(&mut self, ctx: &egui::Context) {
        let mut all: Vec<&str> = io::IMAGE_EXTENSIONS.to_vec();
        all.push(io::PROJECT_EXTENSION);
        let picked = self
            .file_dialog(tr!("dialog.open_title"))
            .add_filter(tr!("dialog.filter_images"), &all)
            .add_filter(tr!("dialog.filter_all"), &["*"])
            .pick_files();
        if let Some(paths) = picked {
            self.open_paths(ctx, paths);
        }
    }

    fn default_stem(&self) -> String {
        self.image_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| "capture".to_owned(), |s| s.to_string_lossy().into_owned())
    }

    /// Demande où enregistrer, dans le dernier dossier utilisé (sinon celui de l'image).
    fn save_dialog(&mut self, title: &str, suffix: &str, ext: &str) -> Option<PathBuf> {
        let name = format!("{}{suffix}.{ext}", self.default_stem());
        self.save_dialog_named(title, &name, ext)
    }

    /// Comme `save_dialog`, avec le nom de fichier proposé ; le dossier choisi
    /// est retenu pour les dialogues suivants.
    fn save_dialog_named(&mut self, title: &str, name: &str, ext: &str) -> Option<PathBuf> {
        let picked = self.file_dialog(title).set_file_name(name).add_filter(ext.to_uppercase(), &[ext]).save_file();
        if let Some(p) = &picked {
            self.settings.set_last_dir_of(p);
        }
        picked
    }

    /// Enregistre le projet (mesures). Une capture caméra sans fichier est
    /// d'abord enregistrée en PNG à côté du projet.
    fn save_project(&mut self, save_as: bool) {
        self.sync_orientation();
        if self.image.is_none() || self.mode == Mode::Camera {
            return;
        }
        let path = match (&self.project_path, save_as) {
            (Some(p), false) => p.clone(),
            _ => match self.save_dialog(tr!("dialog.save_project"), "", io::PROJECT_EXTENSION) {
                Some(p) => p,
                None => return,
            },
        };
        // Les images tenues par la sauvegarde de session rejoignent d'abord le projet.
        if !self.adopt_session_images(&path) {
            return;
        }
        // Les images sans fichier fidèle (captures, images pivotées) sont
        // écrites en PNG à côté du projet par la série.
        self.toast = None;
        self.series_save(&path);
        // Un échec est signalé par un message d'erreur ; sinon tout est
        // désormais dans des fichiers de l'utilisateur.
        if !self.toast.as_ref().is_some_and(|t| t.1) {
            self.marks = WorkMarks::default();
        }
    }

    fn export_csv(&mut self) {
        if let Some(p) = self.save_dialog(tr!("dialog.export_csv"), tr!("file.measurements_suffix"), "csv") {
            let r = io::export_csv(&self.doc, &p);
            self.report(r, tr!("msg.csv_exported"));
        }
    }

    /// Exporte la courbe du profil d'intensité sélectionné.
    fn export_profile(&mut self) {
        let Some((id, _)) = self.profiles.selected(&self.doc) else { return };
        let name = self.doc.get(id).map(|m| m.name.clone()).unwrap_or_default();
        // Le dialogue retient le dossier (emprunt exclusif) : l'analyse est reprise après.
        if let Some(p) = self.save_dialog(tr!("dialog.export_profile"), &format!("-{name}"), "csv")
            && let Some((_, analysis)) = self.profiles.selected(&self.doc)
        {
            let r = io::export_profile_csv(&name, analysis, &self.doc, &p);
            self.report(r, tr!("msg.profile_exported"));
        }
    }

    /// Exporte l'image annotée telle que la vue la montre, redressement compris
    /// (avec le filtre choisi, ou celui par défaut si l'affichage pivote par
    /// la carte graphique).
    fn export_image(&mut self) {
        self.sync_orientation();
        self.sync_flat();
        if self.work_image().is_none() {
            return;
        }
        if let Some(p) = self.save_dialog(tr!("dialog.export_image"), tr!("file.measurements_suffix"), "png") {
            let Some(img) = self.work_image() else { return };
            let base = io::adjust_image(img, &self.doc.adjust);
            let r = io::save_image(&io::render_view(&base, &self.doc, self.filter.unwrap_or_default()), &p);
            self.report(r, tr!("msg.image_exported"));
        }
    }

    /// Colle l'image du presse-papiers, traitée comme une capture caméra
    /// (sans fichier d'origine), ou ouvre le fichier copié. Comme toute
    /// ouverture, sans confirmation : Ctrl+Z retire l'image collée.
    fn paste(&mut self, ctx: &egui::Context, fallback: crate::clipboard::Fallback) {
        let pasted = crate::clipboard::read(fallback);
        self.apply_paste(ctx, pasted);
    }

    fn apply_paste(&mut self, ctx: &egui::Context, pasted: Pasted) {
        match pasted {
            Pasted::Image(img) => {
                self.add_image(ctx, img, None);
                self.info(tr!("msg.image_pasted"));
            }
            Pasted::File(p) => self.open_paths(ctx, vec![p]),
            Pasted::Nothing => self.info(tr!("msg.paste_nothing")),
        }
    }

    /// Copie l'image annotée telle que l'export l'écrit : image de travail
    /// (perspective corrigée comprise), redressement compris.
    fn copy_image(&mut self, ctx: &egui::Context) {
        self.sync_orientation();
        self.sync_flat();
        let Some(img) = self.work_image() else { return };
        let out = io::render_view(&io::adjust_image(img, &self.doc.adjust), &self.doc, self.filter.unwrap_or_default());
        ctx.copy_image(ColorImage::from_rgba_unmultiplied([out.width() as usize, out.height() as usize], out.as_raw()));
        self.info(tr!("msg.image_copied"));
    }

    /// Quart de tour ou miroir : pixels, mesures et redressement changent
    /// ensemble, en une seule étape d'historique.
    fn transform(&mut self, t: io::Transform) {
        self.sync_orientation();
        if let Some(img) = &self.image {
            self.image = Some(Arc::new(io::apply_transform(img, &mut self.doc, t)));
            self.applied = self.doc.orientation;
            self.pixels_changed();
            // L'image corrigée suit la photo.
            self.sync_flat();
            self.flat_changed = false;
            self.canvas.fit();
        }
    }

    /// Recadre l'image de travail au cadre de coins `a`, `b` orienté à
    /// `angle` degrés (outil Recadrer, rectangle sélectionné), en un pas
    /// d'annulation.
    fn crop_to(&mut self, a: meteroscope_core::Pt, b: meteroscope_core::Pt, angle: f64) {
        if self.mode != Mode::Image {
            return;
        }
        self.sync_orientation();
        self.sync_flat();
        let Some(size) = self.work_image().map(|i| i.dimensions()) else { return };
        // Image d'avant recadrage : corrigée de la perspective, ou la photo.
        let base = self.doc.perspective.as_ref().map(|p| p.size).or(self.image.as_ref().map(|i| i.dimensions()));
        if self.doc.crop_within(a, b, angle, size, base) {
            self.canvas.set_tool(Tool::Select);
            self.info(tr!("msg.cropped"));
        } else {
            self.error(tr!("msg.crop_invalid"));
        }
    }

    /// Retire la correction de perspective (menu Image, barre d'état).
    fn remove_perspective(&mut self) {
        let cropped = self.doc.crop.is_some();
        if self.doc.set_perspective(None, None) {
            self.tell_crop_removed(cropped);
        }
    }

    /// Corriger ou retirer la perspective retire le recadrage, pris dans
    /// l'ancienne image corrigée : on le dit (Ctrl+Z rend les deux).
    fn tell_crop_removed(&mut self, was_cropped: bool) {
        if was_cropped && self.doc.crop.is_none() {
            self.info(tr!("msg.crop_removed_by_perspective"));
        }
    }

    /// Cadre du rectangle sélectionné, s'il y en a un.
    fn selected_rect(&self) -> Option<(meteroscope_core::Pt, meteroscope_core::Pt, f64)> {
        match self.doc.selected().map(|m| &m.shape) {
            Some(meteroscope_core::Shape::Rect { a, b, angle }) => Some((*a, *b, *angle)),
            _ => None,
        }
    }

    /// Sur le flux, le recadrage est refusé comme la perspective : il
    /// transforme les pixels d'une image fixe.
    fn refuse_crop_on_stream(&mut self) {
        if self.mode == Mode::Camera && self.canvas.tool() == Tool::Crop {
            self.canvas.set_tool(Tool::Select);
            self.error(tr!("msg.crop_live"));
        }
    }

    fn toggle_camera(&mut self, ctx: &egui::Context) {
        if self.mode == Mode::Camera {
            self.mode_image();
        } else {
            self.enter_camera(ctx);
        }
    }

    // ---------- raccourcis ----------

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // Un dialogue ouvert garde le clavier : aucun raccourci ne change
        // l'image ou le document dessous (ni Ctrl+Z, qui sert à ses champs).
        if self.dialog_open() {
            return;
        }
        use crate::shortcuts::BINDINGS;
        for b in BINDINGS.iter().filter(|b| !b.plain && !b.elsewhere) {
            if b.keys.iter().any(|k| ctx.input_mut(|i| i.consume_shortcut(k))) {
                self.run(ctx, b.action);
            }
        }
        self.series_shortcuts(ctx);

        // Touches simples : seulement si aucun champ de texte n'a le focus.
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        for b in BINDINGS.iter().filter(|b| b.plain && !b.elsewhere) {
            if b.keys.iter().any(|k| ctx.input(|i| i.key_pressed(k.logical_key))) {
                self.run(ctx, b.action);
            }
        }
        if ctx.input(|i| i.modifiers.is_none()) {
            for t in meteroscope_panels::TOOLS {
                if meteroscope_panels::tool_shortcut(t).is_some_and(|k| ctx.input(|i| i.key_pressed(k))) {
                    self.canvas.set_tool(t);
                }
            }
        }
    }

    /// Exécute un raccourci de la table `shortcuts::BINDINGS`.
    fn run(&mut self, ctx: &egui::Context, action: crate::shortcuts::Action) {
        use crate::shortcuts::Action;
        match action {
            Action::Open => self.open_dialog(ctx),
            Action::New => self.new_work(ctx),
            Action::SaveAs => self.save_project(true),
            Action::Save => self.save_project(false),
            Action::ExportCsv => self.export_csv(),
            Action::Redo => self.redo(ctx),
            Action::Undo => self.undo(ctx),
            Action::Fit => self.canvas.fit(),
            Action::ActualSize => self.canvas.zoom_actual(),
            Action::Help => self.help.shortcuts_open = !self.help.shortcuts_open,
            Action::Cancel => {
                if self.help.close() {
                } else if self.canvas.is_drawing() {
                    self.canvas.cancel();
                } else if self.canvas.tool() != Tool::Select {
                    self.canvas.set_tool(Tool::Select);
                } else if self.doc.selected.is_some() || self.mode == Mode::Image {
                    self.doc.selected = None;
                } else {
                    self.mode_image();
                }
            }
            Action::Delete => {
                if !self.canvas.is_drawing() && self.doc.selected.is_some() {
                    // Toute la sélection multiple de la liste, en un seul pas d'annulation.
                    self.doc.remove_many(&meteroscope_panels::selection(ctx, &self.doc));
                }
            }
            // Exécutés ailleurs (voir `Binding::elsewhere`).
            Action::Paste | Action::PreviousImage | Action::NextImage | Action::Capture => {}
        }
    }

    // ---------- interface ----------

    fn toolbar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let has_image = self.image.is_some() && self.mode == Mode::Image;
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
            // Bouton partagé : « Ouvrir » ouvre un fichier, la flèche propose les autres sources.
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                if ui.button(format!("📂  {}", tr!("toolbar.open"))).on_hover_text(tr!("toolbar.open_tip")).clicked() {
                    self.open_dialog(&ctx);
                }
                ui.menu_button("⏷", |ui| {
                    if ui.button(format!("📂  {}", tr!("open.file"))).clicked() {
                        self.open_dialog(&ctx);
                    }
                    if ui.button(format!("📋  {}", tr!("open.paste"))).clicked() {
                        self.paste(&ctx, crate::clipboard::Fallback::default());
                    }
                    if ui.button(format!("📷  {}", tr!("toolbar.camera"))).clicked() {
                        if self.mode != Mode::Camera {
                            self.toggle_camera(&ctx);
                        }
                        ui.close();
                    }
                    // Repartir de zéro : tout ce qui s'ouvre s'ajoute, ceci retire tout.
                    ui.separator();
                    let new = ui.add_enabled(self.image.is_some(), egui::Button::new(format!("🗋  {}", tr!("open.new"))));
                    if new.on_hover_text(tr!("open.new_tip")).clicked() {
                        self.new_work(&ctx);
                        ui.close();
                    }
                    // Fichiers récents.
                    ui.separator();
                    if let Some(p) = crate::settings::recent_items(ui, &mut self.settings) {
                        self.open_paths(&ctx, vec![p]);
                    }
                    self.session_menu(ui);
                })
                .response
                .on_hover_text(tr!("toolbar.open_more_tip"));
            });
            if ui.selectable_label(self.mode == Mode::Camera, format!("📷  {}", tr!("toolbar.camera"))).on_hover_text(tr!("toolbar.camera_tip")).clicked() {
                self.toggle_camera(&ctx);
            }
            ui.separator();
            // En mode caméra : annuler et zoom servent sur le flux ; enregistrer,
            // exporter et le menu Image ne concernent que l'image fixe.
            // Sans image, annuler reste offert : il rend le travail retiré par « Nouveau travail ».
            ui.add_enabled_ui(has_image || self.mode == Mode::Camera || self.can_undo() || self.can_redo(), |ui| {
                ui.add_enabled_ui(has_image, |ui| {
                    let dirty = if self.is_dirty() { " •" } else { "" };
                    if ui.button(format!("💾  {}{dirty}", tr!("toolbar.save"))).on_hover_text(tr!("toolbar.save_tip")).clicked() {
                        self.save_project(false);
                    }
                    ui.menu_button(format!("⬇  {}", tr!("toolbar.export")), |ui| {
                        if ui.button(tr!("toolbar.export_csv")).clicked() {
                            self.export_csv();
                        }
                        if ui.button(tr!("toolbar.export_image")).clicked() {
                            self.export_image();
                        }
                        self.export_menu_items(ui);
                        if ui.button(tr!("toolbar.copy_image")).clicked() {
                            self.copy_image(&ctx);
                        }
                        if ui.button(tr!("toolbar.copy_table")).clicked() {
                            ui.ctx().copy_text(io::clipboard_table(&self.doc));
                            self.info(tr!("msg.table_copied"));
                        }
                        self.series_export_menu(ui);
                    });
                });
                ui.separator();
                if ui.add_enabled(self.can_undo(), egui::Button::new("↩")).on_hover_text(tr!("toolbar.undo_tip")).clicked() {
                    self.undo(&ctx);
                }
                if ui.add_enabled(self.can_redo(), egui::Button::new("↪")).on_hover_text(tr!("toolbar.redo_tip")).clicked() {
                    self.redo(&ctx);
                }
                ui.separator();
                ui.add_enabled_ui(has_image, |ui| {
                    ui.menu_button(format!("🖼  {}", tr!("toolbar.image")), |ui| {
                        for (label, t) in [
                            (format!("⟲  {}", tr!("image.rotate_left")), io::Transform::RotateLeft),
                            (format!("⟳  {}", tr!("image.rotate_right")), io::Transform::RotateRight),
                            (format!("⇆  {}", tr!("image.flip_h")), io::Transform::FlipHorizontal),
                            (format!("⇅  {}", tr!("image.flip_v")), io::Transform::FlipVertical),
                        ] {
                            if ui.button(label).clicked() {
                                self.transform(t);
                            }
                        }
                        ui.separator();
                        if ui.button(format!("📐  {}", tr!("image.straighten"))).on_hover_text(tr!("tool_help.straighten")).clicked() {
                            self.canvas.set_tool(Tool::Straighten);
                            ui.close();
                        }
                        let reset = ui.add_enabled(self.doc.rotation != 0.0, egui::Button::new(tr!("image.straighten_reset")));
                        if reset.clicked() {
                            self.doc.set_rotation(0.0);
                        }
                        if ui.button(format!("▱  {}", tr!("image.perspective"))).on_hover_text(tr!("tool_help.perspective")).clicked() {
                            self.canvas.set_tool(Tool::Perspective);
                            ui.close();
                        }
                        let reset = ui.add_enabled(self.doc.perspective.is_some(), egui::Button::new(tr!("image.perspective_reset")));
                        if reset.clicked() {
                            self.remove_perspective();
                        }
                        if ui.button(format!("✂  {}", tr!("image.crop"))).on_hover_text(tr!("tool_help.crop")).clicked() {
                            self.canvas.set_tool(Tool::Crop);
                            ui.close();
                        }
                        let rect = self.selected_rect();
                        let to_rect = ui
                            .add_enabled(rect.is_some(), egui::Button::new(tr!("image.crop_selection")))
                            .on_disabled_hover_text(tr!("image.crop_selection_off"));
                        if let (true, Some((a, b, angle))) = (to_rect.clicked(), rect) {
                            self.crop_to(a, b, angle);
                        }
                        let reset = ui.add_enabled(self.doc.crop.is_some(), egui::Button::new(tr!("image.crop_reset")));
                        if reset.clicked() {
                            self.doc.remove_crop();
                        }
                        ui.menu_button(tr!("image.filter"), |ui| {
                            let mut wanted = self.filter;
                            ui.radio_value(&mut wanted, None, tr!("filter.gpu")).on_hover_text(tr!("filter.gpu_tip"));
                            ui.separator();
                            for f in io::RotationFilter::ALL {
                                let (label, tip) = filter_texts(f);
                                ui.radio_value(&mut wanted, Some(f), label).on_hover_text(tip);
                            }
                            self.set_filter(wanted);
                        });
                        ui.separator();
                        self.adjust_menu(ui);
                        ui.separator();
                        meteroscope_panels::scale_bar_menu(ui, &mut self.doc);
                    });
                });
                self.series_menu(ui);
                // La détection lit les pixels d'une image fixe : pas sur le flux.
                ui.add_enabled_ui(has_image, |ui| {
                    let detect = ui.selectable_label(self.detect.is_open(), format!("🔍  {}", tr!("toolbar.detect")));
                    if detect.on_hover_text(tr!("toolbar.detect_tip")).on_disabled_hover_text(tr!("msg.detect_live")).clicked() {
                        self.detect.toggle();
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    crate::help::kofi_button(ui, "Ko-fi", 14.0);
                    ui.separator();
                    if ui.button("1:1").on_hover_text(tr!("zoom.actual_tip")).clicked() {
                        self.canvas.zoom_actual();
                    }
                    if ui.button(tr!("zoom.fit")).on_hover_text(tr!("zoom.fit_tip")).clicked() {
                        self.canvas.fit();
                    }
                    if ui.button("➕").on_hover_text(tr!("zoom.in_tip")).clicked() {
                        self.canvas.zoom_by(1.25);
                    }
                    ui.label(format!("{:.0} %", self.canvas.zoom() * 100.0));
                    if ui.button("➖").on_hover_text(tr!("zoom.out_tip")).clicked() {
                        self.canvas.zoom_by(0.8);
                    }
                });
            });
        });
    }

    /// Réglage d'affichage de l'image (menu Image) : un pas d'annulation par
    /// geste, pas un par valeur traversée en glissant.
    fn adjust_menu(&mut self, ui: &mut Ui) {
        let mut a = self.doc.adjust;
        let b = ui.add(egui::Slider::new(&mut a.brightness, -1.0..=1.0).text(tr!("image.brightness")));
        let c = ui.add(egui::Slider::new(&mut a.contrast, -1.0..=1.0).text(tr!("image.contrast")));
        ui.checkbox(&mut a.grayscale, tr!("image.grayscale")).on_hover_text(tr!("image.grayscale_tip"));
        ui.checkbox(&mut a.invert, tr!("image.invert")).on_hover_text(tr!("image.invert_tip"));
        if ui.add_enabled(!a.is_neutral(), egui::Button::new(tr!("image.reset"))).clicked() {
            a = ImageAdjust::default();
        }
        if b.drag_started() || c.drag_started() {
            self.adjust_drag = false;
        }
        let dragging = b.dragged() || c.dragged();
        if a != self.doc.adjust {
            self.doc.set_adjust(a, dragging && self.adjust_drag);
            self.adjust_drag = dragging;
        }
    }

    fn status_bar(&mut self, ui: &mut Ui, cursor: Option<meteroscope_core::Pt>) {
        ui.horizontal(|ui| {
            match &self.toast {
                Some((msg, is_err, t)) if t.elapsed() < Duration::from_secs(5) => {
                    let color = if *is_err { Color32::from_rgb(255, 120, 110) } else { ui.visuals().strong_text_color() };
                    ui.label(RichText::new(msg).color(color));
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                _ => {
                    ui.label(self.canvas.hint());
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.help.menu(ui);
                crate::language::selector(ui, &mut self.settings);
                crate::settings::decimals_selector(ui, &mut self.settings);
                let width = crate::settings::line_width_selector(ui, &mut self.settings);
                self.canvas.set_line_width(width);
                ui.separator();
                if let Some(img) = self.work_image().filter(|_| self.mode == Mode::Image) {
                    ui.label(format!("{} × {} px", img.width(), img.height()));
                    ui.separator();
                }
                if self.image.is_some() && self.doc.rotation != 0.0 {
                    let r = self.doc.rotation;
                    let text = tr!("status.rotation", angle = meteroscope_core::measure::format_number(r.abs()));
                    let resp = ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_text(tr!("status.rotation_tip"));
                    if resp.double_clicked() {
                        self.doc.set_rotation(0.0);
                    }
                    ui.separator();
                }
                if self.image.is_some() && self.doc.perspective.is_some() {
                    let resp = ui.add(egui::Label::new(tr!("status.perspective")).sense(egui::Sense::click())).on_hover_text(tr!("status.perspective_tip"));
                    if resp.double_clicked() {
                        self.remove_perspective();
                    }
                    ui.separator();
                }
                if self.image.is_some() && self.doc.crop.is_some() {
                    let resp = ui.add(egui::Label::new(tr!("status.cropped")).sense(egui::Sense::click())).on_hover_text(tr!("status.cropped_tip"));
                    if resp.double_clicked() {
                        self.doc.remove_crop();
                    }
                    ui.separator();
                }
                if let Some(p) = cursor {
                    ui.label(format!("x {:.0}  y {:.0}", p.x, p.y));
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.3).max(20.0));
            ui.label(RichText::new("MeterOscope").size(34.0).strong());
            ui.label(tr!("welcome.tagline"));
            ui.add_space(24.0);
            let big = |text: &str| egui::Button::new(RichText::new(text).size(18.0)).min_size(egui::vec2(260.0, 48.0));
            if ui.add(big(&format!("📂  {}", tr!("welcome.open")))).clicked() {
                self.open_dialog(&ctx);
            }
            ui.add_space(8.0);
            if ui.add(big(&format!("📷  {}", tr!("welcome.camera")))).clicked() {
                self.toggle_camera(&ctx);
            }
            ui.add_space(8.0);
            if ui.add(big(&format!("📋  {}", tr!("welcome.paste")))).on_hover_text(tr!("welcome.paste_tip")).clicked() {
                self.paste(&ctx, crate::clipboard::Fallback::default());
            }
            ui.add_space(16.0);
            ui.weak(tr!("welcome.drop"));
            if let Some(p) = crate::settings::welcome_recent(ui, &self.settings) {
                self.open_paths(&ctx, vec![p]);
            }
            ui.add_space(28.0);
            ui.label(tr!("about.support"));
            ui.add_space(6.0);
            crate::help::kofi_button(ui, tr!("about.kofi"), 17.0);
        });
    }
}

/// Nom et description d'un filtre de redressement.
fn filter_texts(f: io::RotationFilter) -> (&'static str, &'static str) {
    use io::RotationFilter as F;
    match f {
        F::Bicubic => (tr!("filter.bicubic"), tr!("filter.bicubic_tip")),
        F::Lanczos3 => (tr!("filter.lanczos3"), tr!("filter.lanczos3_tip")),
        F::BSpline => (tr!("filter.bspline"), tr!("filter.bspline_tip")),
        F::Shear => (tr!("filter.shear"), tr!("filter.shear_tip")),
    }
}

impl eframe::App for MeterOscopeApp {
    /// Seule la fenêtre est retenue par eframe, pas l'état des widgets.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Fichiers glissés-déposés (un projet s'ouvre, des images s'ajoutent à la série).
        self.series_dropped(&ctx);
        self.shortcuts(&ctx);
        self.series_frame(&ctx);
        if let Some(fallback) = crate::clipboard::paste_requested(&ctx, !self.dialog_open()) {
            self.paste(&ctx, fallback);
        }

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(4.0);
            self.toolbar(ui);
            ui.add_space(4.0);
        });

        let show_tools = self.image.is_some() || self.mode == Mode::Camera;
        let mut cursor = None;
        // La barre d'état est déclarée avant le centre mais affiche le curseur de la frame précédente.
        let cursor_id = egui::Id::unique("meteroscope_cursor");
        let last_cursor: Option<meteroscope_core::Pt> = ctx.data(|d| d.get_temp(cursor_id)).flatten();
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui, last_cursor));
        self.series_strip(ui);

        if show_tools {
            // Profils d'intensité : résultats recalculés sur l'image d'origine,
            // remise d'abord dans l'orientation du document (annulation d'un miroir),
            // ou sur l'image corrigée en perspective, repère des mesures
            // (pas en mode caméra : `self.doc` est alors celui du flux).
            self.sync_orientation();
            if self.mode == Mode::Image {
                self.sync_flat();
            }
            if let Some(img) = work(&self.flat, &self.image).filter(|_| self.mode == Mode::Image) {
                self.profiles.sync(&mut self.doc, img);
            }
            egui::Panel::left("tools").resizable(false).show(ui, |ui| {
                let mut tool = self.canvas.tool();
                if meteroscope_panels::tool_palette(ui, &mut tool, &mut self.group_tools) {
                    self.settings.set_group_tools(&self.group_tools);
                }
                if tool != self.canvas.tool() {
                    self.canvas.set_tool(tool);
                }
            });
            egui::Panel::right("measurements").default_size(300.0).show(ui, |ui| {
                self.series_stats(ui);
                let out = meteroscope_panels::measurements_panel_with_presets(ui, &mut self.doc, &mut self.scale_presets);
                if out.presets_changed {
                    self.settings.set_scale_presets(&self.scale_presets);
                }
                if out.start_calibration {
                    self.canvas.set_tool(Tool::Calibrate);
                }
                if out.copy_table {
                    ui.ctx().copy_text(io::clipboard_table(&self.doc));
                    self.info(tr!("msg.table_copied"));
                }
                if out.export_csv {
                    self.export_csv();
                }
            });
            // Courbe du profil sélectionné, sous l'image.
            if self.profiles.selected(&self.doc).is_some() {
                let export = egui::Panel::bottom("profile").resizable(true).default_size(210.0).show(ui, |ui| self.profiles.panel(ui, &mut self.doc));
                // Les derniers réglages choisis servent aux profils suivants, d'un lancement à l'autre.
                // (écrits une fois le curseur relâché, pas à chaque image du glissement).
                let released = !ctx.input(|i| i.pointer.any_down());
                self.settings.set_profile(self.profiles.defaults(), released);
                if export.inner {
                    self.export_profile();
                }
            }
        }

        // La détection travaille sur l'image de travail (corrigée de la
        // perspective s'il y a lieu) : à refaire quand celle-ci change.
        // `sync_flat` et la remise en orientation l'invalident alors.
        if self.mode == Mode::Image {
            self.sync_orientation();
            self.sync_flat();
        }
        let image = work(&self.flat, &self.image).map(|img| &**img).filter(|_| self.mode == Mode::Image);
        if let Some((msg, err)) = self.detect.frame(&ctx, image, &mut self.doc, &mut self.canvas) {
            if err { self.error(msg) } else { self.info(msg) }
        }

        self.refuse_crop_on_stream();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| match self.mode {
            Mode::Camera => cursor = self.live_view(ui),
            Mode::Image if self.image.is_none() => self.welcome(ui),
            Mode::Image => {
                // Quart de tour ou miroir annulé, perspective, redressement ou
                // filtre changés (outil, annulation, projet ouvert…).
                self.sync_orientation();
                self.sync_flat();
                if std::mem::take(&mut self.flat_changed) {
                    self.canvas.fit();
                }
                self.update_texture(&ctx);
                let size = self.work_image().map(|i| [i.width() as usize, i.height() as usize]).unwrap();
                let out = self.canvas.show(ui, &mut self.doc, self.texture.as_ref().map(|t| (t, size)));
                cursor = out.cursor;
                if self.texture_pending() {
                    ctx.request_repaint();
                }
                if let Some(id) = out.created {
                    self.profiles.created(&mut self.doc, id);
                }
                if let Some((a, b, angle)) = out.crop_rect {
                    self.crop_to(a, b, angle);
                }
                if let Some((a, b)) = out.calibration_segment {
                    self.calibration.open(a.dist(b));
                }
                // Coins retouchés sur l'image : la boîte ouverte corrigera ce
                // quadrilatère. S'il a disparu (autre outil choisi dans la
                // palette, restée accessible), la boîte se ferme sans rien appliquer.
                match self.canvas.perspective_quad() {
                    Some(q) => self.perspective.set_quad(q),
                    None if out.perspective_quad.is_none() => self.perspective.cancel(),
                    None => {}
                }
                if let (Some(quad), Some(img)) = (out.perspective_quad, &self.image) {
                    if meteroscope_core::perspective::order_quad(quad, self.doc.rotation).is_some() {
                        self.perspective.open(quad, img.dimensions());
                    } else {
                        self.canvas.clear_perspective_quad();
                        self.error(tr!("msg.perspective_invalid"));
                    }
                }
            }
        });
        ctx.data_mut(|d| d.insert_temp(cursor_id, cursor));

        if self.calibration.show(&ctx, &mut self.doc) {
            self.canvas.set_tool(Tool::Select);
            self.settings.set_calibration_unit(self.calibration.unit());
        }
        let (corrected, cropped) = (self.doc.perspective.clone(), self.doc.crop.is_some());
        if self.perspective.show(&ctx, &mut self.doc) {
            self.canvas.set_tool(Tool::Select);
            if self.doc.perspective != corrected && !self.doc.calibration.is_calibrated() {
                self.info(tr!("msg.perspective_no_scale"));
            }
            self.tell_crop_removed(cropped);
        }

        self.help.show(&ctx);
        self.autosave_frame(&ctx);

        // Titre de fenêtre.
        let name = self.project_path.as_ref().or(self.image_path.as_ref()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let title = match name {
            Some(n) => format!("{n}{} — MeterOscope", if self.is_dirty() { " •" } else { "" }),
            None => "MeterOscope".to_owned(),
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
    }

    /// Fermeture de la fenêtre : rien n'est demandé, le travail est écrit
    /// dans la session et sera repris au lancement suivant.
    fn on_exit(&mut self) {
        self.autosave_finish();
    }
}
