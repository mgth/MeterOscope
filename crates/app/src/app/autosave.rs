//! Sauvegarde automatique de la session, côté coquille : ce qui est écrit
//! (toute la série, ses mesures, les images qu'aucun fichier ne contient),
//! quand (à la fermeture, et toutes les quelques secondes si le travail a
//! changé), et la reprise au lancement. Le format et les emplacements sont
//! dans [`crate::session`].
//!
//! La série (`series.rs`) n'est lue et pilotée ici que par ses fonctions
//! publiques. Deux conséquences :
//!
//! - les pixels des images sans fichier fidèle (captures, collages, images
//!   pivotées) sont relevés au moment où l'image est affichée, seule
//!   occasion où la coquille les a en main ([`MeterOscopeApp::session_observe`]) ;
//! - une image reprise d'une session a pour fichier sa copie dans le dossier
//!   de la session ; elle est recopiée à côté du projet au premier
//!   enregistrement ([`MeterOscopeApp::adopt_session_images`]).

use super::series::Incoming;
use super::{MeterOscopeApp, Mode};
use crate::history::doc_key;
use crate::session::{self, Saved, Saver, Shot, ShotImage, Source};
use egui::Ui;
use image::RgbaImage;
use meteroscope_core::series::Entry;
use meteroscope_core::{Document, Orientation, Series, Tool};
use meteroscope_i18n::tr;
use meteroscope_io as io;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Délai entre deux sauvegardes quand le travail change.
const INTERVAL: Duration = Duration::from_secs(5);
/// Délai entre deux relectures de la liste des sessions, menu ouvert.
const LIST_INTERVAL: Duration = Duration::from_secs(1);
/// Nombre de sessions précédentes proposées dans le menu.
const MAX_LISTED: usize = 5;

/// Ce qui distingue les pixels gardés d'une image : s'ils changent (quart de
/// tour, miroir), une nouvelle copie est écrite.
enum Ident {
    /// Image sans fichier : ces pixels-là (ils restent en mémoire dans la série).
    Pixels(Arc<RgbaImage>),
    /// Image d'un fichier, dans une autre orientation. Les pixels ne sont
    /// retenus que le temps d'être écrits.
    Oriented(PathBuf, Orientation, Option<Arc<RgbaImage>>),
}

/// Copie de session d'une image sans fichier fidèle.
struct Kept {
    ident: Ident,
    /// Nom du fichier dans le dossier d'images de la session.
    name: String,
}

/// Ce que la sauvegarde de session sait d'un travail ; suit le travail
/// quand il est remplacé puis rétabli (`history::Workspace`).
#[derive(Default)]
pub(crate) struct WorkMarks {
    /// Copies de session, par identifiant d'entrée de la série.
    kept: HashMap<u64, Kept>,
    /// Travail repris d'une session où il n'était pas enregistré.
    pub(super) unsaved: bool,
    /// Ce travail, remplacé sans être enregistré, est gardé de côté sur le
    /// disque tant qu'il n'est plus à l'écran (emplacement connu du fil d'écriture).
    parked: Option<session::Parked>,
}

#[derive(Default)]
pub(super) struct Autosave {
    /// Fil d'écriture et emplacement de cette instance (`None` : pas de
    /// sauvegarde, comme dans les tests).
    saver: Option<Saver>,
    /// Dossier de toutes les sessions.
    pub(super) root: Option<PathBuf>,
    /// Empreinte du travail à la dernière sauvegarde demandée.
    pub(super) key: Option<String>,
    pub(super) checked: Option<Instant>,
    /// Compteur des noms d'images de session.
    seq: u64,
    /// La dernière sauvegarde a échoué (déjà signalé) : elle est retentée.
    pub(super) failing: bool,
    /// Sessions d'autres emplacements, proposées dans le menu « Ouvrir »,
    /// et moment où la liste a été relue.
    pub(super) others: Vec<session::Other>,
    pub(super) listed: Option<Instant>,
}

impl MeterOscopeApp {
    /// Au lancement : prend un emplacement de session et, si `restore`,
    /// reprend le travail qui s'y trouve.
    pub(super) fn autosave_start(&mut self, ctx: &egui::Context, root: Option<PathBuf>, restore: bool) {
        let Some(root) = root else { return };
        let Some((slot, saved)) = session::open(&root, restore) else { return };
        self.autosave.saver = Some(Saver::new(&root, slot));
        self.autosave.root = Some(root);
        self.session_refresh_others();
        if let Some(saved) = saved {
            self.restore_session(ctx, saved);
        }
    }

    /// Document de l'image fixe (pendant le flux caméra, il est mis de côté).
    fn session_doc(&self) -> &Document {
        if self.mode == Mode::Camera { &self.camera.other_doc } else { &self.doc }
    }

    /// Relève les pixels de l'image affichée si aucun fichier ne les contient
    /// tels quels : c'est la copie que la session écrira.
    pub(super) fn session_observe(&mut self) {
        // Pixels et document doivent être dans la même orientation.
        if self.mode != Mode::Image || self.applied != self.doc.orientation {
            return;
        }
        let (Some(img), Some(id)) = (&self.image, self.series.model.active_entry().map(|e| e.id())) else { return };
        let kept = &mut self.marks.kept;
        let same = match (&self.image_path, kept.get(&id).map(|k| &k.ident)) {
            (None, Some(Ident::Pixels(px))) => Arc::ptr_eq(px, img),
            (Some(p), Some(Ident::Oriented(path, o, _))) if self.applied != self.file_orientation => p == path && *o == self.applied,
            (Some(_), None) => self.applied == self.file_orientation,
            _ => false,
        };
        if same {
            return;
        }
        let ident = match &self.image_path {
            None => Ident::Pixels(Arc::clone(img)),
            Some(p) if self.applied != self.file_orientation => Ident::Oriented(p.clone(), self.applied, Some(Arc::clone(img))),
            // Le fichier est fidèle : plus de copie à tenir.
            Some(_) => {
                kept.remove(&id);
                return;
            }
        };
        self.autosave.seq += 1;
        let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let name = format!("image-{millis}-{}-{}.png", std::process::id(), self.autosave.seq);
        kept.insert(id, Kept { ident, name });
    }

    /// État du travail, tel que la session l'écrit.
    pub(super) fn session_shot(&self) -> Shot {
        let m = &self.series.model;
        let images: Vec<ShotImage> = m
            .docs(self.session_doc())
            .map(|(e, d)| {
                let source = match self.marks.kept.get(&e.id()) {
                    Some(Kept { ident: Ident::Pixels(px), name }) => Source::Kept { name: name.clone(), pixels: Some(Arc::clone(px)) },
                    Some(Kept { ident: Ident::Oriented(_, _, px), name }) => Source::Kept { name: name.clone(), pixels: px.clone() },
                    None => Source::File(e.path.clone()),
                };
                ShotImage { source, size: e.size, own_scale: !e.linked, document: d.clone() }
            })
            .collect();
        let named = self.project_path.as_ref().or(m.entries().first().and_then(|e| e.path.as_ref()));
        let title = named.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Shot { images, active: m.active(), shared_scale: m.shared_scale(), project: self.project_path.clone(), dirty: self.work_to_keep(), title, parked: false }
    }

    /// Le travail en cours contient quelque chose qu'aucun fichier de
    /// l'utilisateur ne contient : des modifications non enregistrées, ou une
    /// image sans fichier d'origine (collage, capture, image reprise d'une
    /// session), même sans mesure.
    pub(super) fn work_to_keep(&self) -> bool {
        let root = self.autosave.root.as_deref();
        let homeless = |p: &Option<PathBuf>| p.as_deref().is_none_or(|p| root.is_some_and(|r| p.starts_with(r)));
        self.is_dirty() || !self.marks.kept.is_empty() || self.series.model.entries().iter().any(|e| homeless(&e.path))
    }

    /// Empreinte du travail : une sauvegarde n'est écrite que si elle change.
    fn session_key(&self) -> String {
        let m = &self.series.model;
        let paths: Vec<_> = m.entries().iter().map(|e| (e.id(), e.path.as_deref(), self.marks.kept.get(&e.id()).map(|k| k.name.as_str()))).collect();
        format!("{}|{}|{}|{:?}|{}|{paths:?}", self.series_revision(), doc_key(self.session_doc()), m.active(), self.project_path, self.work_to_keep())
    }

    /// À chaque image d'interface : relève l'image affichée et, si le
    /// travail a changé depuis la dernière fois, demande une sauvegarde.
    pub(super) fn autosave_frame(&mut self, ctx: &egui::Context) {
        self.session_observe();
        if self.autosave.saver.is_none() {
            return;
        }
        self.session_events();
        // Un changement suivi d'aucun geste est quand même sauvegardé.
        ctx.request_repaint_after(INTERVAL);
        if self.autosave.checked.is_some_and(|t| t.elapsed() < INTERVAL) {
            return;
        }
        self.autosave.checked = Some(Instant::now());
        let key = self.session_key();
        if self.autosave.key.as_ref() != Some(&key) {
            self.session_send();
            self.autosave.key = Some(key);
        }
    }

    /// Résultats des écritures : un échec est signalé dans la barre d'état
    /// (une fois, pas à chaque essai) et la sauvegarde est retentée au
    /// prochain passage, que le travail ait changé ou non.
    pub(super) fn session_events(&mut self) {
        let Some(saver) = &self.autosave.saver else { return };
        for e in saver.events() {
            match e {
                session::Event::Saved => self.autosave.failing = false,
                session::Event::Failed(detail) => {
                    self.autosave.key = None;
                    if !std::mem::replace(&mut self.autosave.failing, true) {
                        self.error(tr!("msg.session_save_failed", detail = detail));
                    }
                }
            }
        }
    }

    fn session_send(&mut self) {
        let Some(dir) = self.autosave.saver.as_ref().and_then(Saver::images_dir) else {
            // Aucun emplacement pour l'instant : le fil d'écriture en reprend un.
            if let Some(s) = &self.autosave.saver {
                s.send(self.session_shot());
            }
            return;
        };
        // Une image pivotée déjà écrite n'a plus à rester en mémoire.
        for k in self.marks.kept.values_mut() {
            if let Ident::Oriented(_, _, px) = &mut k.ident
                && px.is_some()
                && dir.join(&k.name).is_file()
            {
                *px = None;
            }
        }
        let shot = self.session_shot();
        if let Some(s) = &self.autosave.saver {
            s.send(shot);
        }
    }

    /// Pour les tests : attend le fil d'écriture, puis relit ses résultats
    /// et la liste des sessions précédentes.
    #[cfg(test)]
    pub(super) fn session_settle(&mut self) {
        if let Some(s) = &self.autosave.saver {
            s.sync();
        }
        self.session_events();
        self.session_refresh_others();
    }

    /// Relit la liste des sessions précédentes.
    fn session_refresh_others(&mut self) {
        if let Some(root) = &self.autosave.root {
            self.autosave.others = session::others(root);
            self.autosave.others.truncate(MAX_LISTED);
            self.autosave.listed = Some(Instant::now());
        }
    }

    /// Le travail en cours va quitter l'écran (nouveau travail, projet
    /// ouvert, annulation) : s'il contient quelque chose à garder, il est
    /// mis de côté sur le disque, où il reste proposé parmi les sessions
    /// précédentes même si l'application se ferme avant qu'un Ctrl+Z le
    /// ramène. Rien n'est copié ni attendu ici : le fil d'écriture lui laisse
    /// l'emplacement et en prend un autre pour la suite.
    pub(super) fn session_park(&mut self) {
        if self.autosave.saver.is_none() || self.series.model.is_empty() || !self.work_to_keep() {
            return;
        }
        self.session_observe();
        let shot = self.session_shot();
        if let Some(saver) = &self.autosave.saver {
            self.marks.parked = Some(saver.park(shot));
        }
        self.autosave.key = None;
    }

    /// Un travail revient à l'écran : son emplacement redevient celui de
    /// l'instance, et la sauvegarde ordinaire le reprend (tout de suite).
    pub(super) fn session_unpark(&mut self) {
        if let (Some(parked), Some(saver)) = (self.marks.parked.take(), &self.autosave.saver) {
            saver.unpark(parked);
            self.autosave.checked = None;
            self.autosave.key = None;
        }
    }

    /// À la fermeture : dernière sauvegarde, écrite avant de quitter.
    pub(super) fn autosave_finish(&mut self) {
        if let Some(mut saver) = self.autosave.saver.take() {
            saver.finish(self.session_shot());
        }
    }

    /// Reprend une session dans une application vide. Le travail revient tel
    /// qu'il était : série, image affichée, mesures, échelles, projet
    /// d'origine ; s'il n'était pas enregistré, il reste marqué modifié.
    pub(super) fn restore_session(&mut self, ctx: &egui::Context, saved: Saved) {
        let Saved { series, project, dirty, at } = saved;
        let n = series.images.len();
        if n == 0 {
            return;
        }
        // Un projet enregistré et non modifié depuis : le projet lui-même.
        if !dirty && let Some(p) = project.as_deref().filter(|p| io::load_series(p).is_ok()) {
            self.series_open_project(ctx, p);
            self.info(tr!("msg.session_restored"));
            return;
        }
        // Le projet a été enregistré depuis ailleurs après cette sauvegarde :
        // « Enregistrer » le remplacerait par ce travail-ci. On le dit, sans
        // rien demander.
        let modified = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let newer = project.as_ref().filter(|p| modified(p).zip(at).is_some_and(|(file, session)| file > session));
        let notice = match newer {
            Some(p) => tr!("msg.session_project_newer", file = p.file_name().unwrap_or_default().to_string_lossy()),
            None => tr!("msg.session_restored").to_owned(),
        };
        // L'échelle gardée d'un travail précédent ne concerne pas celui-ci.
        self.kept_scale = Default::default();
        let (active, shared_scale) = (series.active.min(n - 1), series.shared_scale);
        if n == 1 {
            // Une seule image : par le chemin d'ouverture ordinaire, avec son document.
            let Some(i) = series.images.into_iter().next() else { return };
            let size = i.size.or_else(|| i.image_path.as_deref().and_then(io::image_dimensions)).unwrap_or((1600, 1200));
            // Image ouverte sans rien y faire : ce n'est pas un travail modifié.
            let untouched = !dirty && doc_key(&i.document) == doc_key(&Document::new());
            let doc = (!untouched).then_some(i.document);
            self.series_add(ctx, vec![Incoming { path: i.image_path, size, pixels: None, doc }]);
            if let Some(e) = self.series.model.entry_mut(0).filter(|_| i.own_scale) {
                e.linked = false;
            }
            if !shared_scale {
                self.series.model.set_shared_scale(false, &mut self.doc);
            }
        } else {
            // La série est montée d'un bloc, une image voisine active, puis
            // un pas vers l'image voulue la fait afficher par la série.
            let start = if active == 0 { 1 } else { active - 1 };
            let entries = series.images.into_iter().map(|i| Entry::new(i.image_path, i.size, !i.own_scale, i.document)).collect();
            self.series.model = Series::from_entries(entries, start, shared_scale, &mut self.doc);
            self.series_step(ctx, if active == 0 { -1 } else { 1 });
            self.canvas.set_tool(Tool::Select);
            self.canvas.fit();
        }
        self.project_path = project;
        self.marks.unsaved = dirty;
        self.info(notice);
    }

    /// Sessions précédentes, dans le menu du bouton « Ouvrir » : celles que
    /// cette instance n'a pas reprises au lancement (lancement avec un
    /// fichier, autre instance fermée depuis, travail remplacé). La liste
    /// est relue tant que le menu est ouvert.
    pub(super) fn session_menu(&mut self, ui: &mut Ui) {
        if self.autosave.listed.is_none_or(|t| t.elapsed() >= LIST_INTERVAL) {
            self.session_refresh_others();
            ui.ctx().request_repaint_after(LIST_INTERVAL);
        }
        if self.autosave.others.is_empty() {
            return;
        }
        ui.separator();
        ui.weak(tr!("session.previous"));
        let mut picked = None;
        for o in &self.autosave.others {
            // Montrée à l'utilisateur : son délai de suppression court de là.
            session::mark_seen(&o.dir);
            let name = if o.title.is_empty() { tr!("session.untitled") } else { o.title.as_str() };
            if ui.button(format!("🕘  {}", tr!("session.item", name = name, n = o.images))).on_hover_text(tr!("session.resume_tip")).clicked() {
                picked = Some(o.dir.clone());
            }
        }
        if let Some(dir) = picked {
            let ctx = ui.ctx().clone();
            self.resume_session(&ctx, &dir);
            ui.close();
        }
    }

    /// Reprend la session d'un autre emplacement à la place du travail en
    /// cours, qui reste récupérable par Ctrl+Z comme à l'ouverture d'un projet.
    pub(super) fn resume_session(&mut self, ctx: &egui::Context, dir: &Path) {
        if self.autosave.saver.is_none() {
            return;
        }
        // Le travail en cours cède la place (mis de côté s'il y a lieu).
        self.clear_workspace(ctx);
        let saved = self.autosave.saver.as_ref().and_then(|s| s.adopt(dir));
        self.session_refresh_others();
        match saved {
            Some(saved) => self.restore_session(ctx, saved),
            None => self.error(tr!("msg.session_unavailable")),
        }
    }

    /// Avant d'enregistrer le projet `project` : les images dont le seul
    /// fichier est dans le dossier des sessions (travail repris) sont
    /// recopiées à côté du projet, qui ne doit rien citer de ce dossier.
    /// Renvoie `false` en cas d'échec (déjà signalé).
    pub(super) fn adopt_session_images(&mut self, project: &Path) -> bool {
        let Some(root) = self.autosave.root.clone() else { return true };
        self.series_sync();
        let (n, active) = (self.series.model.len(), self.series.model.active());
        let stem = project.file_stem().map_or_else(|| "projet".to_owned(), |s| s.to_string_lossy().into_owned());
        for i in 0..n {
            let entry = &self.series.model.entries()[i];
            let Some(from) = entry.path.clone().filter(|p| p.starts_with(&root)) else { continue };
            // Pivotée depuis la reprise : la série en écrit elle-même une copie fidèle.
            let rotated = if i == active {
                self.applied != self.file_orientation
            } else {
                matches!(self.marks.kept.get(&entry.id()), Some(Kept { ident: Ident::Oriented(..), .. }))
            };
            if rotated {
                continue;
            }
            let base = if n == 1 { stem.clone() } else { format!("{stem}-{:02}", i + 1) };
            let free = |k: u32| project.with_file_name(if k == 1 { format!("{base}.png") } else { format!("{base}-{k}.png") });
            let Some(to) = (1..10_000).map(free).find(|p| !p.exists()) else { continue };
            if let Err(e) = std::fs::copy(&from, &to) {
                self.error(tr!("msg.session_image_failed", detail = e));
                return false;
            }
            if i == active {
                self.image_path = Some(to.clone());
            }
            if let Some(e) = self.series.model.entry_mut(i) {
                e.path = Some(to);
            }
        }
        true
    }
}
