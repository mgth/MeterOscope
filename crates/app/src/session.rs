//! Sauvegarde automatique de la session : le filet de sécurité de la
//! fermeture. Aucune boîte de confirmation ne demande s'il faut enregistrer ;
//! à la place, le travail en cours est écrit dans le dossier de données de
//! l'application, à la fermeture et régulièrement pendant le travail, et
//! repris au lancement suivant.
//!
//! Une session est un projet ordinaire ([`meteroscope_io::save_series`], le
//! même fichier que « Enregistrer ») accompagné des images qu'aucun fichier
//! ne contient fidèlement (captures, collages, images pivotées) et d'une
//! petite fiche (`meta.json` : projet d'origine, travail modifié ou non).
//!
//! Plusieurs instances : chaque instance prend pour elle un *emplacement*
//! (`sessions/1`, `sessions/2`…) qu'elle verrouille tant qu'elle tourne. Deux
//! instances n'écrivent donc jamais au même endroit, et une session laissée
//! par une instance n'est jamais écrasée par une autre : elle reste dans son
//! emplacement jusqu'à ce qu'une instance la reprenne.
//!
//! Travail remplacé : un travail non enregistré qui quitte l'écran (nouveau
//! travail, projet ouvert, annulation) est *mis de côté* dans un emplacement
//! à lui ([`park`]). Il n'est pas repris d'office au lancement suivant, mais
//! reste proposé parmi les sessions précédentes.
//!
//! Plantage : chaque fichier est écrit à côté puis renommé. La fiche porte
//! l'empreinte du projet auquel elle se rapporte ; si elle ne correspond pas
//! (arrêt entre les deux écritures), le travail repris est tenu pour modifié
//! et sans projet d'origine, ce qui ne fait rien perdre.

use image::RgbaImage;
use meteroscope_core::Document;
use meteroscope_io as io;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, SystemTime};

const SESSION_FILE: &str = "session.meteroscope";
const META_FILE: &str = "meta.json";
const LOCK_FILE: &str = "lock";
const IMAGES_DIR: &str = "images";
/// Témoin d'un emplacement dont l'instance s'est fermée sans rien d'ouvert :
/// le lancement suivant ne reprend alors pas une session plus ancienne.
const EMPTY_FILE: &str = "empty";
/// Une session que personne n'a reprise au bout de ce délai est supprimée.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

/// Dossier des sessions de l'utilisateur.
pub fn root() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("meteroscope").join("sessions"))
}

/// D'où viennent les pixels d'une image de la session.
pub enum Source {
    /// Un fichier de l'utilisateur, fidèle à ce qui est mesuré (`None` :
    /// aucune image disponible).
    File(Option<PathBuf>),
    /// Une copie tenue par la session, sous ce nom : les pixels sont écrits
    /// si le fichier n'existe pas encore.
    Kept { name: String, pixels: Option<Arc<RgbaImage>> },
}

pub struct ShotImage {
    pub source: Source,
    pub size: Option<(u32, u32)>,
    pub own_scale: bool,
    pub document: Document,
}

/// État du travail à un instant : ce qu'écrit une sauvegarde.
#[derive(Default)]
pub struct Shot {
    pub images: Vec<ShotImage>,
    pub active: usize,
    pub shared_scale: bool,
    /// Projet de l'utilisateur dont vient ce travail.
    pub project: Option<PathBuf>,
    /// Le travail a des modifications non enregistrées.
    pub dirty: bool,
    /// Nom montré dans la liste des sessions précédentes.
    pub title: String,
    /// Travail mis de côté : proposé à la reprise, jamais repris d'office.
    pub parked: bool,
}

/// Fiche d'une session.
#[derive(Serialize, Deserialize, Default)]
struct Meta {
    #[serde(default)]
    project: Option<PathBuf>,
    #[serde(default)]
    dirty: bool,
    #[serde(default)]
    title: String,
    #[serde(default)]
    images: usize,
    #[serde(default)]
    parked: bool,
    /// Empreinte du fichier de session auquel cette fiche se rapporte.
    #[serde(default)]
    checksum: u64,
}

/// Session relue.
pub struct Saved {
    pub series: io::SeriesProject,
    pub project: Option<PathBuf>,
    pub dirty: bool,
}

/// Session d'un autre emplacement, proposée à la reprise.
#[derive(Clone, Debug, PartialEq)]
pub struct Other {
    pub dir: PathBuf,
    pub title: String,
    pub images: usize,
}

/// Empreinte FNV-1a (64 bits) : sert seulement à apparier fiche et projet.
fn checksum(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Écrit `data` à côté puis renomme : jamais de fichier tronqué.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

/// Emplacement de session, verrouillé tant que cette valeur existe.
pub struct Slot {
    dir: PathBuf,
    /// Le verrou tient au fichier ouvert : le système le rend si l'instance
    /// s'arrête, même brutalement.
    _lock: File,
}

impl Slot {
    /// Prend l'emplacement `dir` s'il est libre (créé au besoin).
    pub fn lock(dir: &Path) -> Option<Slot> {
        std::fs::create_dir_all(dir).ok()?;
        let lock = File::options().create(true).truncate(false).write(true).open(dir.join(LOCK_FILE)).ok()?;
        lock.try_lock().ok()?;
        Some(Slot { dir: dir.to_owned(), _lock: lock })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn session_file(&self) -> PathBuf {
        self.dir.join(SESSION_FILE)
    }

    pub fn images_dir(&self) -> PathBuf {
        self.dir.join(IMAGES_DIR)
    }

    pub fn has_session(&self) -> bool {
        self.session_file().is_file()
    }

    /// Date de la dernière sauvegarde.
    fn saved_at(&self) -> Option<SystemTime> {
        std::fs::metadata(self.session_file()).and_then(|m| m.modified()).ok()
    }

    /// Date du dernier état écrit par une instance : session, ou fermeture à vide.
    fn active_at(&self) -> Option<SystemTime> {
        let empty = std::fs::metadata(self.dir.join(EMPTY_FILE)).and_then(|m| m.modified()).ok();
        self.saved_at().max(empty)
    }

    /// Session mise de côté (travail remplacé).
    fn is_parked(&self) -> bool {
        self.meta().is_some_and(|m| m.parked)
    }

    fn meta(&self) -> Option<Meta> {
        let meta: Meta = serde_json::from_str(&std::fs::read_to_string(self.dir.join(META_FILE)).ok()?).ok()?;
        let session = std::fs::read(self.session_file()).ok()?;
        (meta.checksum == checksum(&session)).then_some(meta)
    }

    /// Écrit la session. Un travail vide efface la session : il n'y a rien à
    /// reprendre.
    pub fn write(&self, shot: &Shot) -> anyhow::Result<()> {
        if shot.images.is_empty() {
            let _ = std::fs::remove_file(self.session_file());
            let _ = std::fs::remove_file(self.dir.join(META_FILE));
            std::fs::write(self.dir.join(EMPTY_FILE), "")?;
            return Ok(());
        }
        let images_dir = self.images_dir();
        std::fs::create_dir_all(&images_dir)?;
        let mut images = Vec::with_capacity(shot.images.len());
        for i in &shot.images {
            let image_path = match &i.source {
                Source::File(p) => p.clone(),
                Source::Kept { name, pixels } => {
                    let file = images_dir.join(name);
                    if !file.exists()
                        && let Some(px) = pixels
                    {
                        // Même extension : le format d'image s'en déduit.
                        let part = images_dir.join(format!("part-{name}"));
                        io::save_image(px, &part)?;
                        std::fs::rename(&part, &file)?;
                    }
                    file.exists().then_some(file)
                }
            };
            images.push(io::SeriesImage { image_path, size: i.size, own_scale: i.own_scale, missing: false, document: i.document.clone() });
        }
        let n = images.len();
        let project = io::SeriesProject { images, active: shot.active, shared_scale: shot.shared_scale };
        io::save_series(&project, &self.session_file())?;
        let written = std::fs::read(self.session_file())?;
        let meta = Meta { project: shot.project.clone(), dirty: shot.dirty, title: shot.title.clone(), images: n, parked: shot.parked, checksum: checksum(&written) };
        write_atomic(&self.dir.join(META_FILE), serde_json::to_string_pretty(&meta)?.as_bytes())?;
        let _ = std::fs::remove_file(self.dir.join(EMPTY_FILE));
        Ok(())
    }

    /// Relit la session de cet emplacement.
    pub fn read(&self) -> Option<Saved> {
        let series = io::load_series(&self.session_file()).ok()?;
        if series.images.is_empty() {
            return None;
        }
        // Fiche absente ou d'une autre écriture : modifié, sans projet d'origine.
        let (project, dirty) = self.meta().map_or((None, true), |m| (m.project, m.dirty));
        Some(Saved { series, project, dirty })
    }

    /// Vide l'emplacement (le dossier et son verrou restent, pour resservir).
    pub fn clear(&self) {
        let _ = std::fs::remove_file(self.session_file());
        let _ = std::fs::remove_file(self.dir.join(META_FILE));
        let _ = std::fs::remove_file(self.dir.join(EMPTY_FILE));
        let _ = std::fs::remove_dir_all(self.images_dir());
    }

    /// Supprime les images de session que la session enregistrée ne cite
    /// plus. Seulement au lancement et à la fermeture : pendant le travail,
    /// un Ctrl+Z peut encore ramener une image écartée.
    pub fn prune_images(&self) {
        let cited: HashSet<PathBuf> = match io::load_series(&self.session_file()) {
            Ok(s) => s.images.into_iter().filter_map(|i| i.image_path).collect(),
            Err(_) if self.has_session() => return,
            Err(_) => HashSet::new(),
        };
        for entry in std::fs::read_dir(self.images_dir()).into_iter().flatten().flatten() {
            if !cited.contains(&entry.path()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// Reprend ici la session d'un autre emplacement, qui est vidé. La
    /// session de cet emplacement-ci est remplacée. `None`, sans rien
    /// changer, si l'autre est tenu par une instance ou n'a pas de session.
    pub fn absorb(&self, other: &Path) -> Option<Saved> {
        let other = Slot::lock(other)?;
        other.read()?;
        std::fs::create_dir_all(self.images_dir()).ok()?;
        // Les images d'abord (leurs noms sont uniques), puis le projet, qui
        // les cite par chemin relatif : une copie interrompue laisse l'autre
        // emplacement intact.
        for entry in std::fs::read_dir(other.images_dir()).into_iter().flatten().flatten() {
            std::fs::copy(entry.path(), self.images_dir().join(entry.file_name())).ok()?;
        }
        write_atomic(&self.session_file(), &std::fs::read(other.session_file()).ok()?).ok()?;
        // La fiche suit ; reprise, la session n'est plus « de côté ».
        match other.meta() {
            Some(meta) => write_atomic(&self.dir.join(META_FILE), serde_json::to_string_pretty(&Meta { parked: false, ..meta }).ok()?.as_bytes()).ok()?,
            None => drop(std::fs::remove_file(self.dir.join(META_FILE))),
        }
        let _ = std::fs::remove_file(self.dir.join(EMPTY_FILE));
        let saved = self.read()?;
        other.clear();
        Some(saved)
    }
}

/// Emplacements existants (numérotés), dans l'ordre.
fn slot_dirs(root: &Path) -> Vec<(u32, PathBuf)> {
    let mut dirs: Vec<(u32, PathBuf)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path())))
        .filter(|(_, p)| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// Un emplacement libre et sans session (créé au besoin), parmi `free`.
fn empty_slot(root: &Path, mut free: Vec<Slot>) -> Option<Slot> {
    if let Some(i) = free.iter().position(|s| !s.has_session()) {
        return Some(free.swap_remove(i));
    }
    // Tous pris ou occupés : un nouvel emplacement (une autre instance peut
    // viser le même numéro au même moment, d'où les essais suivants).
    let first = slot_dirs(root).last().map_or(1, |(n, _)| n + 1);
    (first..first + 64).find_map(|n| Slot::lock(&root.join(n.to_string())).filter(|s| !s.has_session()))
}

/// Prend un emplacement pour cette instance.
///
/// `restore` (lancement sans fichier) : l'emplacement libre où une instance
/// a écrit en dernier, avec sa session ; si elle s'était fermée sans rien
/// d'ouvert, rien n'est repris. Sinon (lancement avec un fichier), ou s'il
/// n'y a rien à reprendre : un emplacement libre *sans* session, pour ne
/// rien écraser ; les sessions existantes restent dans le leur, proposées
/// par [`others`].
pub fn open(root: &Path, restore: bool) -> Option<(Slot, Option<Saved>)> {
    let mut free: Vec<Slot> = slot_dirs(root).iter().filter_map(|(_, d)| Slot::lock(d)).collect();
    for s in &free {
        let expired = s.saved_at().is_some_and(|t| t.elapsed().is_ok_and(|age| age > MAX_AGE));
        if expired {
            s.clear();
        }
    }
    if restore {
        // Du plus récent au plus ancien ; les travaux mis de côté ne sont pas
        // repris d'office, et une session illisible est sautée.
        let mut order: Vec<(SystemTime, usize)> = free.iter().enumerate().filter(|(_, s)| !s.is_parked()).filter_map(|(i, s)| Some((s.active_at()?, i))).collect();
        order.sort();
        for (_, i) in order.into_iter().rev() {
            if !free[i].has_session() {
                // Dernière instance fermée sans rien d'ouvert.
                break;
            }
            if let Some(saved) = free[i].read() {
                let slot = free.swap_remove(i);
                slot.prune_images();
                return Some((slot, Some(saved)));
            }
        }
    }
    let slot = empty_slot(root, free)?;
    slot.prune_images();
    Some((slot, None))
}

/// Met de côté le travail `shot` dans un emplacement à lui, que l'instance
/// ne garde pas : il y reste proposé à la reprise quoi qu'il arrive ensuite
/// à l'emplacement `own`. Les images tenues par `own` y sont recopiées.
/// Renvoie le dossier de l'emplacement.
pub fn park(root: &Path, own: &Slot, mut shot: Shot) -> Option<PathBuf> {
    let free: Vec<Slot> = slot_dirs(root).iter().filter(|(_, d)| d != own.dir()).filter_map(|(_, d)| Slot::lock(d)).collect();
    let slot = empty_slot(root, free)?;
    slot.clear();
    std::fs::create_dir_all(slot.images_dir()).ok()?;
    for i in &mut shot.images {
        // Une image de `own` citée comme fichier (travail repris) devient une copie d'ici.
        if let Source::File(Some(p)) = &i.source
            && p.starts_with(own.images_dir())
            && let Some(name) = p.file_name().and_then(|n| n.to_str())
        {
            i.source = Source::Kept { name: name.to_owned(), pixels: None };
        }
        if let Source::Kept { name, .. } = &i.source {
            let from = own.images_dir().join(name);
            if from.is_file() {
                std::fs::copy(from, slot.images_dir().join(name)).ok()?;
            }
        }
    }
    shot.parked = true;
    slot.write(&shot).ok()?;
    Some(slot.dir().to_owned())
}

/// Retire un travail mis de côté par [`park`] (il est revenu à l'écran).
pub fn unpark(dir: &Path) {
    if let Some(slot) = Slot::lock(dir).filter(Slot::is_parked) {
        slot.clear();
    }
}

/// Sessions des autres emplacements libres (aucune instance ne les tient),
/// de la plus récente à la plus ancienne.
pub fn others(root: &Path, own: &Slot) -> Vec<Other> {
    let mut found: Vec<(SystemTime, Other)> = slot_dirs(root)
        .into_iter()
        .filter(|(_, d)| d != own.dir())
        .filter_map(|(_, d)| {
            let slot = Slot::lock(&d)?;
            let at = slot.saved_at()?;
            let meta = slot.meta().unwrap_or_default();
            let images = if meta.images > 0 { meta.images } else { slot.read()?.series.images.len() };
            Some((at, Other { dir: d, title: meta.title, images }))
        })
        .collect();
    found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    found.into_iter().map(|(_, o)| o).collect()
}

enum Msg {
    Shot(Box<Shot>),
    /// Répond quand tout ce qui précède est écrit.
    Sync(Sender<()>),
}

/// Fil qui écrit les sauvegardes : l'encodage des images ne bloque pas
/// l'interface. Seule la dernière sauvegarde en attente est écrite.
pub struct Saver {
    slot: Arc<Slot>,
    tx: Option<Sender<Msg>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Saver {
    pub fn new(slot: Slot) -> Self {
        let slot = Arc::new(slot);
        let (tx, rx) = channel::<Msg>();
        let worker = Arc::clone(&slot);
        let thread = std::thread::Builder::new()
            .name("session".to_owned())
            .spawn(move || {
                while let Ok(mut msg) = rx.recv() {
                    // Une sauvegarde plus récente attend déjà : celle-ci est périmée.
                    let mut waiting = vec![];
                    loop {
                        match (msg, rx.try_recv()) {
                            (Msg::Sync(ack), next) => {
                                waiting.push(ack);
                                match next {
                                    Ok(n) => msg = n,
                                    Err(_) => break,
                                }
                            }
                            (Msg::Shot(_), Ok(n @ Msg::Shot(_))) => msg = n,
                            (Msg::Shot(shot), next) => {
                                if let Err(e) = worker.write(&shot) {
                                    eprintln!("meteroscope: sauvegarde de session impossible: {e:#}");
                                }
                                match next {
                                    Ok(n) => msg = n,
                                    Err(_) => break,
                                }
                            }
                        }
                    }
                    for ack in waiting {
                        let _ = ack.send(());
                    }
                }
            })
            .ok();
        Self { slot, tx: Some(tx), thread }
    }

    pub fn slot(&self) -> &Slot {
        &self.slot
    }

    /// Demande l'écriture de `shot` (sans attendre).
    pub fn send(&self, shot: Shot) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Msg::Shot(Box::new(shot)));
        }
    }

    /// Attend que les sauvegardes demandées soient écrites.
    pub fn sync(&self) {
        let (ack, done) = channel();
        if self.tx.as_ref().is_some_and(|tx| tx.send(Msg::Sync(ack)).is_ok()) {
            let _ = done.recv();
        }
    }

    /// Dernière sauvegarde, à la fermeture : écrite avant de rendre la main,
    /// puis les images que plus rien ne cite sont supprimées.
    pub fn finish(&mut self, last: Shot) {
        self.send(last);
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.slot.prune_images();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meteroscope_core::{Pt, Shape};

    /// Dossier de test, supprimé à la fin.
    pub struct TestDir(pub PathBuf);

    impl TestDir {
        pub fn new(name: &str) -> Self {
            let d = std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("target-tests").join(name)).unwrap();
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn doc(markers: usize) -> Document {
        let mut d = Document::new();
        for k in 0..markers {
            d.add(Shape::Marker { p: Pt::new(k as f64, 1.0) });
        }
        d
    }

    /// Une capture (pixels sans fichier) et ses mesures.
    fn shot(name: &str, markers: usize) -> Shot {
        let pixels = Some(Arc::new(RgbaImage::from_pixel(6, 4, image::Rgba([10, 20, 30, 255]))));
        let image = ShotImage { source: Source::Kept { name: name.to_owned(), pixels }, size: Some((6, 4)), own_scale: false, document: doc(markers) };
        Shot { images: vec![image], active: 0, shared_scale: true, project: Some(PathBuf::from("/travail/piece.meteroscope")), dirty: true, title: "piece".to_owned(), parked: false }
    }

    #[test]
    fn aller_retour_avec_image_sans_fichier() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-aller-retour");
        let slot = Slot::lock(&dir.0.join("1")).unwrap();
        assert!(slot.read().is_none(), "rien à reprendre dans un emplacement neuf");
        slot.write(&shot("a.png", 3)).unwrap();
        let saved = slot.read().unwrap();
        assert_eq!(saved.series.images.len(), 1);
        assert_eq!(saved.series.images[0].document.measurements.len(), 3);
        assert_eq!((saved.dirty, saved.project.as_deref()), (true, Some(Path::new("/travail/piece.meteroscope"))));
        // Les pixels de la capture sont dans la session.
        let path = saved.series.images[0].image_path.clone().unwrap();
        assert!(path.starts_with(slot.images_dir()) && !saved.series.images[0].missing);
        assert_eq!(io::load_image(&path).unwrap().get_pixel(0, 0).0, [10, 20, 30, 255]);
        // Aucun fichier temporaire ne reste.
        let leftovers: Vec<_> = std::fs::read_dir(slot.images_dir()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(leftovers, ["a.png"]);
        assert!(!slot.dir().join("session.tmp").exists() && !slot.dir().join("meta.tmp").exists());
        // Un travail vide efface la session.
        slot.write(&Shot::default()).unwrap();
        assert!(!slot.has_session() && slot.read().is_none());
    }

    /// Arrêt entre l'écriture du projet et celle de la fiche : le travail est
    /// repris, tenu pour modifié, sans projet d'origine.
    #[test]
    fn fiche_d_une_autre_ecriture() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-fiche");
        let slot = Slot::lock(&dir.0.join("1")).unwrap();
        let mut clean = shot("a.png", 1);
        clean.dirty = false;
        slot.write(&clean).unwrap();
        assert!(!slot.read().unwrap().dirty);
        let old_meta = std::fs::read(slot.dir().join(META_FILE)).unwrap();
        slot.write(&shot("a.png", 2)).unwrap();
        std::fs::write(slot.dir().join(META_FILE), old_meta).unwrap();
        let saved = slot.read().unwrap();
        assert_eq!(saved.series.images[0].document.measurements.len(), 2);
        assert!(saved.dirty && saved.project.is_none());
        // Fiche abîmée ou absente : pareil.
        std::fs::write(slot.dir().join(META_FILE), "{ abîmé").unwrap();
        assert!(slot.read().unwrap().dirty);
        // Fichier temporaire d'une écriture interrompue : la session précédente reste lisible.
        std::fs::write(slot.dir().join("session.meteroscope.tmp"), "{ tronqu").unwrap();
        assert_eq!(slot.read().unwrap().series.images[0].document.measurements.len(), 2);
    }

    /// Deux instances : la seconde ne prend ni n'écrase la session de la première.
    #[test]
    fn deux_instances() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-instances");
        let root = &dir.0;
        let (first, restored) = open(root, true).unwrap();
        assert!(restored.is_none());
        first.write(&shot("a.png", 1)).unwrap();
        // Seconde instance pendant que la première tourne.
        let (second, restored) = open(root, true).unwrap();
        assert!(restored.is_none(), "la session tenue par une autre instance n'est pas reprise");
        assert_ne!(second.dir(), first.dir());
        assert!(others(root, &second).is_empty(), "ni proposée");
        assert!(second.absorb(first.dir()).is_none(), "ni absorbée");
        second.write(&shot("b.png", 2)).unwrap();
        assert_eq!(first.read().unwrap().series.images[0].document.measurements.len(), 1);
        // Les deux fermées : la plus récente est reprise, l'autre reste proposée.
        drop((first, second));
        let (slot, restored) = open(root, true).unwrap();
        assert_eq!(restored.unwrap().series.images[0].document.measurements.len(), 2);
        let rest = others(root, &slot);
        assert_eq!(rest.len(), 1);
        assert_eq!((rest[0].title.as_str(), rest[0].images), ("piece", 1));
    }

    /// Lancement avec un fichier : un emplacement vide, la session reste où
    /// elle est et se reprend ensuite.
    #[test]
    fn lancement_avec_fichier_garde_la_session() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-argument");
        let root = &dir.0;
        let (first, _) = open(root, true).unwrap();
        first.write(&shot("a.png", 4)).unwrap();
        drop(first);
        let (with_file, restored) = open(root, false).unwrap();
        assert!(restored.is_none() && !with_file.has_session());
        let rest = others(root, &with_file);
        assert_eq!(rest.len(), 1);
        // Reprise à la demande : la session passe dans l'emplacement courant.
        let saved = with_file.absorb(&rest[0].dir).unwrap();
        assert_eq!(saved.series.images[0].document.measurements.len(), 4);
        let path = saved.series.images[0].image_path.clone().unwrap();
        assert!(path.starts_with(with_file.images_dir()) && path.is_file());
        assert!(others(root, &with_file).is_empty(), "l'autre emplacement est vidé");
        drop(with_file);
        // Sans fichier ensuite : elle revient d'elle-même.
        let (_, restored) = open(root, true).unwrap();
        assert_eq!(restored.unwrap().series.images[0].document.measurements.len(), 4);
    }

    /// Fermer sans rien d'ouvert : le lancement suivant ne ressort pas une
    /// session plus ancienne restée dans un autre emplacement.
    #[test]
    fn fermeture_a_vide() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-vide");
        let root = &dir.0;
        let (old, _) = open(root, true).unwrap();
        old.write(&shot("a.png", 1)).unwrap();
        drop(old);
        let (with_file, _) = open(root, false).unwrap();
        with_file.write(&shot("b.png", 2)).unwrap();
        // « Nouveau travail », puis fermeture.
        std::thread::sleep(Duration::from_millis(20));
        with_file.write(&Shot::default()).unwrap();
        drop(with_file);
        let (slot, restored) = open(root, true).unwrap();
        assert!(restored.is_none());
        // La session plus ancienne n'a pas bougé : elle reste proposée.
        assert_eq!(others(root, &slot).len(), 1);
    }

    /// Travail mis de côté : gardé sur disque avec ses images, proposé à la
    /// reprise, jamais repris d'office ; retiré s'il revient à l'écran.
    #[test]
    fn travail_mis_de_cote() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-de-cote");
        let root = &dir.0;
        let (own, _) = open(root, true).unwrap();
        own.write(&shot("a.png", 3)).unwrap();
        // Le même travail, images déjà écrites : citées par leur fichier ou par leur nom.
        let mut replaced = shot("a.png", 3);
        replaced.images[0].source = Source::File(Some(own.images_dir().join("a.png")));
        let parked = park(root, &own, replaced).unwrap();
        assert_ne!(parked, own.dir());
        // L'emplacement de l'instance passe à autre chose, puis elle se ferme.
        own.write(&Shot::default()).unwrap();
        own.prune_images();
        let rest = others(root, &own);
        assert_eq!(rest.iter().map(|o| &o.dir).collect::<Vec<_>>(), [&parked]);
        drop(own);
        let (slot, restored) = open(root, true).unwrap();
        assert!(restored.is_none(), "un travail mis de côté n'est pas repris d'office");
        // Repris à la demande, avec son image (copiée, pas citée chez l'autre).
        let saved = slot.absorb(&parked).unwrap();
        assert_eq!(saved.series.images[0].document.measurements.len(), 3);
        assert!(saved.series.images[0].image_path.as_ref().unwrap().is_file());
        drop(slot);
        // Reprise, c'est la session courante : elle revient au lancement suivant.
        let (slot, restored) = open(root, true).unwrap();
        assert!(restored.is_some());
        // Mis de côté puis revenu à l'écran : l'emplacement est vidé.
        let again = park(root, &slot, shot("c.png", 1)).unwrap();
        assert_eq!(others(root, &slot).len(), 1);
        unpark(&again);
        assert!(others(root, &slot).is_empty());
    }

    /// Le fil d'écriture : la dernière sauvegarde demandée est sur le disque
    /// à la fermeture, et les images qu'elle ne cite plus sont supprimées.
    #[test]
    fn fil_d_ecriture_et_menage() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-fil");
        let mut saver = Saver::new(Slot::lock(&dir.0.join("1")).unwrap());
        saver.send(shot("a.png", 1));
        saver.sync();
        assert!(saver.slot().images_dir().join("a.png").is_file());
        for k in 2..6 {
            saver.send(shot("b.png", k));
        }
        saver.finish(shot("c.png", 9));
        let saved = saver.slot().read().unwrap();
        assert_eq!(saved.series.images[0].document.measurements.len(), 9);
        let mut left: Vec<_> = std::fs::read_dir(saver.slot().images_dir()).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["c.png"]);
    }
}
