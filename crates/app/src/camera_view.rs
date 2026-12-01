//! Vue caméra en direct : choix de l'appareil, flux affiché dans la vue de
//! mesure (`Canvas`), pause, réticule, capture, réglages de la caméra.

use crate::reticle::{self, Reticle};
use crate::settings::Settings;
use meteroscope_i18n::tr;
use egui::{Color32, ColorImage, Rect, TextureHandle, TextureOptions, Ui};
use image::RgbaImage;
use meteroscope_camera::{CameraControl, CameraStream, ControlKind, DeviceInfo, Frame, VideoMode, list_devices, list_modes};
use meteroscope_canvas::Canvas;
use meteroscope_core::Document;
use meteroscope_core::rescale::Reference;
use std::sync::Arc;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Une valeur tout juste choisie est affichée telle quelle le temps que le
/// fil de capture l'applique et la relise.
const ECHO: Duration = Duration::from_millis(800);

/// Pixels nets au fort zoom, comme pour les images fixes.
const TEXTURE_OPTIONS: TextureOptions = TextureOptions { magnification: egui::TextureFilter::Nearest, ..TextureOptions::LINEAR };

#[derive(Default)]
pub struct CameraView {
    devices: Vec<DeviceInfo>,
    current: Option<DeviceInfo>,
    stream: Option<CameraStream>,
    texture: Option<TextureHandle>,
    /// Image actuellement dans la texture (celle que fige la capture).
    shown: Option<Arc<Frame>>,
    error: Option<String>,
    modes: Vec<VideoMode>,
    /// Le flux courant a déjà fourni au moins une image.
    got_frame: bool,
    /// Flux tout juste ouvert : sa première image est signalée par `poll`.
    fresh: bool,
    /// Appareils déjà essayés sans succès lors de la recherche automatique.
    failed: Vec<DeviceInfo>,
    /// Vrai tant que l'utilisateur n'a pas choisi lui-même une caméra.
    auto: bool,
    /// Flux gelé : la texture ne suit plus la caméra (partagé avec le fil de
    /// capture pour ne plus demander de rafraîchissement).
    paused: Arc<AtomicBool>,
    /// L'autre document : celui du flux hors du mode caméra, celui de l'image
    /// fixe pendant le mode caméra (l'application les échange).
    pub other_doc: Document,
    /// Vue (zoom, outil, tracé) de l'autre mode, échangée de même.
    pub other_canvas: Canvas,
    /// Taille d'image et caméra auxquelles se rapportent les coordonnées des
    /// mesures du flux.
    pub reference: Reference,
    pub doc_device: Option<String>,
    /// Panneau des réglages de la caméra ouvert.
    settings_open: bool,
    /// Réglages retenus à réappliquer au flux qui vient de s'ouvrir.
    apply_saved: bool,
    /// Valeurs tout juste choisies (identifiant → valeur, instant).
    edits: HashMap<String, (i64, Instant)>,
}

/// Une ligne du panneau des réglages. Une case « automatique » s'affiche
/// sur la ligne du premier réglage manuel qu'elle commande (« Exposition
/// ☐ auto »), et seule si la caméra n'a pas ce réglage manuel. Ajoute à
/// `changes` (identifiant, valeur, geste terminé) ce que l'utilisateur change.
fn control_row(ui: &mut Ui, c: &CameraControl, list: &[CameraControl], changes: &mut Vec<(String, i64, bool)>) {
    let shown = |id: &String| list.iter().any(|m| m.id == *id);
    if !c.governs.is_empty() && c.governs.iter().any(shown) {
        return;
    }
    let auto = list.iter().find(|a| !a.governs.is_empty() && a.governs.iter().find(|id| shown(id)) == Some(&c.id));
    match &c.kind {
        ControlKind::Bool => {
            let mut on = c.value != 0;
            if ui.add_enabled(!c.inactive, egui::Checkbox::new(&mut on, &c.name)).changed() {
                changes.push((c.id.clone(), on as i64, true));
            }
        }
        ControlKind::Menu(items) => {
            ui.add_enabled_ui(!c.inactive, |ui| {
                ui.label(&c.name);
                let current = items.iter().find(|(v, _)| *v == c.value).map_or_else(|| c.value.to_string(), |(_, n)| n.clone());
                egui::ComboBox::from_id_salt(("camera_ctl", &c.id)).selected_text(current).show_ui(ui, |ui| {
                    for (v, n) in items {
                        if ui.selectable_label(*v == c.value, n).clicked() && *v != c.value {
                            changes.push((c.id.clone(), *v, true));
                        }
                    }
                });
            });
        }
        ControlKind::Range { min, max, step } => {
            ui.horizontal(|ui| {
                ui.add_enabled(!c.inactive, egui::Label::new(&c.name));
                if let Some(a) = auto {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut on = a.value != 0;
                        if ui.checkbox(&mut on, tr!("camera.settings_auto")).on_hover_text(&a.name).changed() {
                            changes.push((a.id.clone(), on as i64, true));
                        }
                    });
                }
            });
            let mut v = c.value;
            let slider = egui::Slider::new(&mut v, *min..=*max).step_by(*step as f64);
            let r = ui.add_enabled(!c.inactive, slider);
            if c.inactive {
                r.on_disabled_hover_text(tr!("camera.settings_auto_tip"));
            } else if r.changed() || r.drag_stopped() {
                // Pendant le glissement la caméra suit ; le fichier attend le relâchement.
                changes.push((c.id.clone(), v, !r.dragged()));
            }
        }
    }
    ui.add_space(4.0);
}

/// Première image d'un flux ouvert, ou image de taille différente de la
/// précédente : la résolution ou la caméra a pu changer.
pub struct Resized {
    pub size: (u32, u32),
    pub device: String,
}

impl CameraView {
    /// Appelé à l'entrée dans le mode caméra. `remembered` : la dernière
    /// caméra qui a servi à capturer (réglages), préférée aux autres.
    pub fn start(&mut self, ctx: &egui::Context, remembered: Option<&str>) {
        self.devices = list_devices();
        self.error = None;
        self.failed.clear();
        self.auto = true;
        self.set_paused(false);
        let dev = self
            .current
            .clone()
            .filter(|d| self.devices.contains(d))
            .or_else(|| self.devices.iter().find(|d| Some(d.name.as_str()) == remembered).cloned())
            .or_else(|| self.devices.first().cloned());
        match dev {
            Some(d) => self.open(ctx, d),
            None => self.error = Some(tr!("camera.none").into()),
        }
    }

    /// Appelé à la sortie du mode caméra : libère l'appareil.
    pub fn stop(&mut self) {
        self.stream = None;
        self.texture = None;
        self.shown = None;
    }

    fn open(&mut self, ctx: &egui::Context, dev: DeviceInfo) {
        self.modes = list_modes(&dev);
        self.open_at(ctx, dev, None);
    }

    fn open_at(&mut self, ctx: &egui::Context, dev: DeviceInfo, size: Option<(u32, u32)>) {
        self.stream = None;
        self.got_frame = false;
        self.fresh = true;
        self.set_paused(false);
        let repaint = ctx.clone();
        let paused = self.paused.clone();
        // Redessin seulement à l'arrivée d'une image, et pas pendant la pause.
        let on_frame = move || {
            if !paused.load(Ordering::Relaxed) {
                repaint.request_repaint();
            }
        };
        let opened = match size {
            Some((w, h)) => CameraStream::open_with_resolution(&dev, w, h, on_frame),
            None => CameraStream::open(&dev, on_frame),
        };
        self.edits.clear();
        match opened {
            Ok(s) => {
                self.stream = Some(s);
                self.error = None;
                self.apply_saved = true;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        self.current = Some(dev);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    fn set_paused(&mut self, p: bool) {
        self.paused.store(p, Ordering::Relaxed);
    }

    /// Texture du flux et taille de l'image, pour `Canvas::show`.
    pub fn texture(&self) -> Option<(&TextureHandle, [usize; 2])> {
        let f = self.shown.as_ref()?;
        Some((self.texture.as_ref()?, [f.width as usize, f.height as usize]))
    }

    /// Barre du haut : caméra, résolution, pause, réticule (retenu dans les
    /// réglages), bouton du panneau des réglages de la caméra.
    pub fn controls(&mut self, ui: &mut Ui, settings: &mut Settings) {
        let ctx = ui.ctx().clone();
        // Les réglages retenus pour cette caméra suivent le flux qui s'ouvre.
        if std::mem::take(&mut self.apply_saved)
            && let (Some(s), Some(d)) = (&self.stream, &self.current)
        {
            s.set_controls(settings.camera_controls(&d.uid, &d.name));
        }
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(tr!("camera.label"));
            let mut pick = None;
            egui::ComboBox::from_id_salt("camera_device")
                .selected_text(self.current.as_ref().map_or("—", |d| d.name.as_str()))
                .show_ui(ui, |ui| {
                    for d in &self.devices {
                        if ui.selectable_label(self.current.as_ref() == Some(d), &d.name).clicked() {
                            pick = Some(d.clone());
                        }
                    }
                });
            if let Some(d) = pick {
                self.auto = false;
                self.open(&ctx, d);
            }
            let res = self.stream.as_ref().and_then(|s| s.resolution());
            if self.modes.len() > 1 {
                let mut pick = None;
                egui::ComboBox::from_id_salt("camera_mode")
                    .selected_text(res.map_or("—".to_owned(), |(w, h)| format!("{w} × {h}")))
                    .show_ui(ui, |ui| {
                        for m in &self.modes {
                            let label = format!("{} × {}  ({:.0} i/s)", m.width, m.height, m.fps);
                            if ui.selectable_label(res == Some((m.width, m.height)), label).clicked() {
                                pick = Some((m.width, m.height));
                            }
                        }
                    });
                if let (Some(size), Some(d)) = (pick, self.current.clone()) {
                    self.auto = false;
                    self.open_at(&ctx, d, Some(size));
                }
            } else if let Some((w, h)) = res {
                ui.weak(format!("{w} × {h}"));
            }
            if ui.button("⟳").on_hover_text(tr!("camera.rescan_tip")).clicked() {
                self.start(&ctx, settings.camera.as_deref());
            }
            ui.separator();
            let paused = self.is_paused();
            let text = if paused { format!("▶  {}", tr!("camera.resume")) } else { format!("⏸  {}", tr!("camera.pause")) };
            if ui.add_enabled(self.stream.is_some(), egui::Button::new(text).selected(paused)).on_hover_text(tr!("camera.pause_tip")).clicked() {
                self.set_paused(!paused);
                ctx.request_repaint();
            }
            ui.separator();
            let mut r = settings.reticle();
            ui.label(tr!("reticle.label"));
            egui::ComboBox::from_id_salt("camera_reticle").selected_text(r.label()).show_ui(ui, |ui| {
                for k in Reticle::ALL {
                    ui.selectable_value(&mut r, k, k.label());
                }
            });
            settings.set_reticle(r);
            ui.separator();
            // Pas de réglages sous macOS (voir `meteroscope_camera::controls_supported`).
            if meteroscope_camera::controls_supported() {
                let open = self.settings_open;
                let b = egui::Button::new(format!("🎛  {}", tr!("camera.settings"))).selected(open);
                if ui.add_enabled(self.stream.is_some(), b).on_hover_text(tr!("camera.settings_tip")).clicked() {
                    self.settings_open = !open;
                }
            }
            if let Some(fps) = self.stream.as_ref().and_then(|s| s.measured_fps()).filter(|_| !paused) {
                ui.weak(format!("{fps:.0} i/s"));
            }
        });
    }

    /// Réglages affichés : ceux relus de la caméra, avec les valeurs tout
    /// juste choisies, et le réglage manuel grisé quand son automatique est
    /// coché (sans attendre la relecture).
    fn shown_controls(&mut self) -> Vec<CameraControl> {
        let Some(s) = &self.stream else { return Vec::new() };
        let mut list = s.controls();
        self.edits.retain(|_, (_, t)| t.elapsed() < ECHO);
        for c in &mut list {
            if let Some((v, _)) = self.edits.get(&c.id) {
                c.value = *v;
            }
        }
        let autos: Vec<(Vec<String>, bool)> =
            list.iter().filter(|c| !c.governs.is_empty()).map(|c| (c.governs.clone(), c.is_auto_on())).collect();
        for c in &mut list {
            let mut governing = autos.iter().filter(|(g, _)| g.contains(&c.id)).peekable();
            if governing.peek().is_some() {
                c.inactive = governing.any(|(_, on)| *on);
            }
        }
        list
    }

    /// Panneau repliable des réglages de la caméra, à droite de la vue :
    /// seulement ce que la caméra propose, appliqué en direct et retenu pour
    /// cette caméra. Ce ne sont pas des modifications du document.
    pub fn settings_panel(&mut self, ui: &mut Ui, settings: &mut Settings) {
        if !self.settings_open || self.stream.is_none() || !meteroscope_camera::controls_supported() {
            return;
        }
        // Flux en erreur (caméra débranchée…) : panneau inactif, rien n'est
        // demandé ni retenu.
        let broken = self.error.is_some();
        let list = self.shown_controls();
        let mut changes: Vec<(String, i64, bool)> = Vec::new();
        let mut reset = false;
        egui::Panel::right("camera_settings").default_size(260.0).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.strong(tr!("camera.settings_title"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("✕").on_hover_text(tr!("camera.settings_close")).clicked() {
                        self.settings_open = false;
                    }
                });
            });
            ui.separator();
            if broken {
                ui.disable();
            }
            if list.is_empty() {
                ui.weak(tr!("camera.settings_none"));
                return;
            }
            // En haut, pour rester visible quand la liste défile.
            reset = ui.button(tr!("camera.settings_defaults")).on_hover_text(tr!("camera.settings_defaults_tip")).clicked();
            if let Some(e) = self.stream.as_ref().and_then(|s| s.control_error()) {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                // Curseurs sur toute la largeur, la valeur à droite.
                ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(80.0);
                for c in &list {
                    control_row(ui, c, &list, &mut changes);
                }
            });
        });
        if broken {
            return;
        }
        if reset {
            self.reset_controls(settings);
        }
        for (id, v, commit) in changes {
            self.set_control(settings, &id, v, commit);
        }
    }

    /// Applique un réglage en direct et le retient pour cette caméra.
    /// `commit` : geste terminé (le fichier des réglages est alors écrit).
    fn set_control(&mut self, settings: &mut Settings, id: &str, value: i64, commit: bool) {
        let (Some(s), Some(d)) = (&self.stream, &self.current) else { return };
        if s.error().is_some() {
            return;
        }
        s.set_control(id, value);
        self.edits.insert(id.to_owned(), (value, Instant::now()));
        settings.set_camera_control(&d.uid, id, value, commit);
    }

    /// « Valeurs par défaut » : la caméra revient à ses valeurs d'usine et
    /// ses réglages retenus sont oubliés.
    fn reset_controls(&mut self, settings: &mut Settings) {
        let (Some(s), Some(d)) = (&self.stream, &self.current) else { return };
        if s.error().is_some() {
            return;
        }
        s.reset_controls();
        self.edits.clear();
        settings.clear_camera_controls(&d.uid);
    }

    /// Prend en compte la dernière image du flux (sauf en pause) et met la
    /// texture à jour sans la réallouer tant que la taille ne change pas.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Resized> {
        let mut resized = None;
        if let Some(s) = &self.stream {
            self.error = s.error();
            if !self.is_paused()
                && let Some(f) = s.take_frame()
            {
                self.got_frame = true;
                let size = [f.width as usize, f.height as usize];
                // Images opaques : prémultipliée = non prémultipliée, simple copie.
                let img = ColorImage::from_rgba_premultiplied(size, &f.rgba);
                match &mut self.texture {
                    Some(t) if t.size() == size => t.set_partial([0, 0], img, TEXTURE_OPTIONS),
                    Some(t) => t.set(img, TEXTURE_OPTIONS),
                    None => self.texture = Some(ctx.load_texture("camera", img, TEXTURE_OPTIONS)),
                }
                let prev = self.shown.as_ref().map(|p| (p.width, p.height));
                if self.fresh || prev != Some((f.width, f.height)) {
                    self.fresh = false;
                    let device = self.current.as_ref().map(|d| d.name.clone()).unwrap_or_default();
                    resized = Some(Resized { size: (f.width, f.height), device });
                }
                self.shown = Some(f);
            }
        }

        // Recherche automatique : une caméra qui échoue sans avoir donné
        // d'image (scanner 3D, flux inactif…) cède la place à la suivante.
        if self.auto && self.error.is_some() && !self.got_frame {
            if let Some(cur) = self.current.clone()
                && !self.failed.contains(&cur)
            {
                self.failed.push(cur);
            }
            if let Some(next) = self.devices.iter().find(|d| !self.failed.contains(d)).cloned() {
                self.open(ctx, next);
            } else {
                self.auto = false;
            }
        }
        resized
    }

    /// Barre du bas : bouton de capture. Renvoie vrai s'il est cliqué.
    pub fn capture_bar(&mut self, ui: &mut Ui) -> bool {
        let ready = self.shown.is_some();
        let mut clicked = false;
        egui::Panel::bottom("camera_capture").show(ui, |ui| {
            ui.add_space(6.0);
            ui.vertical_centered(|ui| {
                let b = egui::Button::new(egui::RichText::new(format!("⏺  {}", tr!("camera.capture"))).size(18.0)).min_size(egui::vec2(220.0, 38.0));
                clicked = ui.add_enabled(ready, b).on_hover_text(tr!("camera.capture_tip")).clicked();
            });
            ui.add_space(6.0);
        });
        clicked
    }

    /// Réticule, mention de pause et messages (erreur, démarrage) par-dessus
    /// la vue `rect`.
    pub fn overlay(&mut self, ui: &Ui, rect: Rect, canvas: &Canvas, cal: &meteroscope_core::Calibration, kind: Reticle) {
        let p = ui.painter_at(rect);
        if let Some((_, size)) = self.texture() {
            reticle::paint(&p, canvas, size, cal, kind);
        }
        if self.is_paused() {
            let pos = rect.center_top() + egui::vec2(0.0, 12.0);
            let galley = p.layout_no_wrap(format!("⏸  {}", tr!("camera.paused")), egui::FontId::proportional(15.0), Color32::WHITE);
            let r = egui::Align2::CENTER_TOP.anchor_size(pos, galley.size()).expand2(egui::vec2(10.0, 4.0));
            p.rect_filled(r, 4.0, Color32::from_black_alpha(170));
            p.galley(r.min + egui::vec2(10.0, 4.0), galley, Color32::WHITE);
        }
        if let Some(e) = &self.error {
            p.text(rect.center(), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(18.0), Color32::from_rgb(255, 120, 110));
        } else if self.shown.is_none() {
            p.text(rect.center(), egui::Align2::CENTER_CENTER, tr!("camera.starting"), egui::FontId::proportional(18.0), Color32::GRAY);
        }
    }

    /// Copie de l'image affichée (figée par la capture).
    pub fn snapshot(&self) -> Option<RgbaImage> {
        let f = self.shown.as_ref()?;
        RgbaImage::from_raw(f.width, f.height, f.rgba.clone())
    }

    /// Nom de la caméra ouverte (celle que la capture retient).
    pub fn device_name(&self) -> Option<&str> {
        self.current.as_ref().map(|d| d.name.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Fait tourner l'interface du mode caméra quelques images, sans fenêtre.
    fn frames(ctx: &egui::Context, view: &mut CameraView, settings: &mut Settings, n: usize) {
        for _ in 0..n {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                view.controls(ui, settings);
                view.poll(ui.ctx());
                view.settings_panel(ui, settings);
            });
            out.textures_delta.clear();
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn value(view: &CameraView, id: &str) -> Option<i64> {
        view.stream.as_ref()?.controls().into_iter().find(|c| c.id == id).map(|c| c.value)
    }

    /// Essai sur une vraie caméra, qui garde ensuite les réglages essayés :
    /// `METEROSCOPE_CAMERA="HD Pro Webcam C920" cargo test -p meteroscope essai_reel -- --ignored --nocapture`.
    /// Réglage en direct, réglages retenus réappliqués à la réouverture,
    /// puis valeurs par défaut.
    #[test]
    #[ignore = "demande une vraie caméra"]
    fn essai_reel_reglages_camera() {
        meteroscope_i18n::set_language("fr");
        let name = std::env::var("METEROSCOPE_CAMERA").expect("METEROSCOPE_CAMERA : nom de la caméra");
        let dir = std::path::absolute(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target-tests/camera-reel")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("settings.json");
        let ctx = egui::Context::default();

        // Première ouverture : rien de retenu.
        let mut settings = Settings::load_from(&file);
        let mut view = CameraView { settings_open: true, ..Default::default() };
        view.start(&ctx, Some(&name));
        assert_eq!(view.device_name(), Some(name.as_str()));
        frames(&ctx, &mut view, &mut settings, 40);
        let list = view.stream.as_ref().unwrap().controls();
        println!("{} réglages : {:?}", list.len(), list.iter().map(|c| (&c.id, c.value)).collect::<Vec<_>>());
        assert!(!list.is_empty(), "la caméra propose des réglages");

        // Réglage en direct : chaque case « auto » décochée, puis un réglage
        // manuel par curseur (geste en deux temps : glissement, relâchement).
        let mut wanted: Vec<(String, i64)> = Vec::new();
        for a in list.iter().filter(|c| !c.governs.is_empty()) {
            view.set_control(&mut settings, &a.id, 0, true);
            wanted.push((a.id.clone(), 0));
        }
        frames(&ctx, &mut view, &mut settings, 20);
        let list = view.stream.as_ref().unwrap().controls();
        let manual: Vec<_> = list
            .iter()
            .filter(|c| matches!(c.kind, ControlKind::Range { .. }) && !c.inactive && !matches!(c.id.as_str(), "exposure" | "pan" | "tilt" | "zoom"))
            .take(2)
            .collect();
        assert!(!manual.is_empty(), "un réglage manuel est actif une fois l'automatique coupé");
        for c in manual {
            let ControlKind::Range { min, max, step } = c.kind else { unreachable!() };
            let v = min + ((max - min) / step / 3) * step;
            view.set_control(&mut settings, &c.id, v + step, false);
            view.set_control(&mut settings, &c.id, v, true);
            wanted.push((c.id.clone(), v));
        }
        frames(&ctx, &mut view, &mut settings, 20);
        for (id, v) in &wanted {
            assert_eq!(value(&view, id), Some(*v), "{id} appliqué en direct");
        }
        assert_eq!(view.stream.as_ref().unwrap().control_error(), None);
        println!("appliqué : {wanted:?}");

        // La caméra revient à ses valeurs d'usine hors de l'application,
        // puis « relance » : les réglages retenus sont relus et réappliqués.
        view.stream.as_ref().unwrap().reset_controls();
        frames(&ctx, &mut view, &mut settings, 20);
        assert_ne!(wanted.iter().map(|(id, _)| value(&view, id)).collect::<Vec<_>>(), wanted.iter().map(|(_, v)| Some(*v)).collect::<Vec<_>>());
        let uid = view.current.as_ref().unwrap().uid.clone();
        assert_ne!(uid, name, "identifiant stable distinct du nom");
        view.stop();
        drop(view);
        let mut settings = Settings::load_from(&file);
        let mut saved = settings.camera_controls(&uid, &name);
        saved.sort();
        wanted.sort();
        assert_eq!(saved, wanted, "réglages retenus dans settings.json");
        let mut view = CameraView { settings_open: true, ..Default::default() };
        view.start(&ctx, Some(&name));
        frames(&ctx, &mut view, &mut settings, 40);
        for (id, v) in &wanted {
            assert_eq!(value(&view, id), Some(*v), "{id} réappliqué à l'ouverture");
        }
        println!("réappliqué après relance");

        // « Valeurs par défaut » : la caméra et le fichier oublient tout.
        view.reset_controls(&mut settings);
        frames(&ctx, &mut view, &mut settings, 20);
        let list = view.stream.as_ref().unwrap().controls();
        for c in list.iter().filter(|c| !c.governs.is_empty()) {
            assert_eq!(c.value, c.default, "{}", c.id);
        }
        assert!(Settings::load_from(&file).camera_controls(&uid, &name).is_empty());
        view.stop();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
