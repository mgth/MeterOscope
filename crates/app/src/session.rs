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
//! reste proposé parmi les sessions précédentes. Rien n'est copié : son
//! emplacement lui est laissé, et l'instance en prend un autre.
//!
//! Suppression : jamais la session qui va être reprise, quel que soit son
//! âge. Une autre session n'est supprimée que 30 jours après avoir été
//! *montrée* dans la liste des sessions précédentes ([`mark_seen`]) : aucun
//! travail ne disparaît sans que l'utilisateur l'ait eu sous les yeux.
//!
//! Plantage : chaque fichier est écrit à côté puis renommé. La fiche porte
//! l'empreinte du projet auquel elle se rapporte ; si elle ne correspond pas
//! (arrêt entre les deux écritures), le travail repris est tenu pour modifié
//! et sans projet d'origine, ce qui ne fait rien perdre.

use image::RgbaImage;
use meteroscope_core::Document;
use meteroscope_io as io;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const SESSION_FILE: &str = "session.meteroscope";
const META_FILE: &str = "meta.json";
const LOCK_FILE: &str = "lock";
const IMAGES_DIR: &str = "images";
/// Témoin d'un emplacement dont l'instance s'est fermée sans rien d'ouvert :
/// le lancement suivant ne reprend alors pas une session plus ancienne.
const EMPTY_FILE: &str = "empty";
/// Témoin d'une session déjà montrée à l'utilisateur dans la liste des
/// sessions précédentes ; sa date fait courir [`MAX_AGE`].
const SEEN_FILE: &str = "seen";
/// Une session proposée à l'utilisateur et qu'il n'a pas reprise au bout de
/// ce délai est supprimée. Une session qu'il n'a jamais vue ne l'est jamais.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);

/// Dossier des sessions de l'utilisateur.
pub fn root() -> Option<PathBuf> {
    // Données propres à la machine (chemins de fichiers locaux) : pas le profil itinérant de Windows.
    Some(dirs::data_local_dir()?.join("meteroscope").join("sessions"))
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
    /// Date de la sauvegarde.
    pub at: Option<SystemTime>,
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
        // Nouvel état : il n'a pas encore été montré.
        let _ = std::fs::remove_file(self.dir.join(SEEN_FILE));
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
        Some(Saved { series, project, dirty, at: self.saved_at() })
    }

    /// Vide l'emplacement (le dossier et son verrou restent, pour resservir).
    pub fn clear(&self) {
        let _ = std::fs::remove_file(self.session_file());
        let _ = std::fs::remove_file(self.dir.join(META_FILE));
        let _ = std::fs::remove_file(self.dir.join(EMPTY_FILE));
        let _ = std::fs::remove_file(self.dir.join(SEEN_FILE));
        let _ = std::fs::remove_dir_all(self.images_dir());
    }

    /// Proposée à l'utilisateur depuis plus de [`MAX_AGE`] sans être reprise.
    fn expired(&self) -> bool {
        let seen = std::fs::metadata(self.dir.join(SEEN_FILE)).and_then(|m| m.modified()).ok();
        seen.is_some_and(|t| t.elapsed().is_ok_and(|age| age > MAX_AGE))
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
/// a écrit en dernier, avec sa session, quel que soit son âge ; si elle
/// s'était fermée sans rien d'ouvert, rien n'est repris. Sinon (lancement
/// avec un fichier), ou s'il n'y a rien à reprendre : un emplacement libre
/// *sans* session, pour ne rien écraser ; les sessions existantes restent
/// dans le leur, proposées par [`others`].
pub fn open(root: &Path, restore: bool) -> Option<(Slot, Option<Saved>)> {
    let mut free: Vec<Slot> = slot_dirs(root).iter().filter_map(|(_, d)| Slot::lock(d)).collect();
    let mut chosen = None;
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
                chosen = Some((free.swap_remove(i), saved));
                break;
            }
        }
    }
    // Seulement maintenant, et jamais la session reprise : celles que
    // l'utilisateur a vues proposées il y a longtemps sans les reprendre.
    for s in free.iter().filter(|s| s.expired()) {
        s.clear();
    }
    if let Some((slot, saved)) = chosen {
        slot.prune_images();
        return Some((slot, Some(saved)));
    }
    let slot = empty_slot(root, free)?;
    slot.prune_images();
    Some((slot, None))
}

/// Note que ces sessions viennent d'être montrées à l'utilisateur (liste des
/// sessions précédentes) : c'est de là que court leur délai de suppression.
pub fn mark_seen(dir: &Path) {
    let seen = dir.join(SEEN_FILE);
    if dir.join(SESSION_FILE).is_file() && !seen.exists() {
        let _ = std::fs::write(seen, "");
    }
}

/// Sessions des emplacements libres (aucune instance ne les tient, celle-ci
/// comprise), de la plus récente à la plus ancienne.
pub fn others(root: &Path) -> Vec<Other> {
    let mut found: Vec<(SystemTime, Other)> = slot_dirs(root)
        .into_iter()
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

/// Emplacement d'un travail mis de côté, connu une fois l'écriture faite
/// (`None` avant, ou si elle a échoué).
pub type Parked = Arc<Mutex<Option<PathBuf>>>;

enum Msg {
    Shot(Box<Shot>),
    /// Met de côté ce travail, qui quitte l'écran.
    Park(Box<Shot>, Parked),
    /// Ce travail mis de côté revient à l'écran.
    Unpark(Parked),
    /// Reprend la session de cet emplacement.
    Adopt(PathBuf, Sender<Option<Saved>>),
    /// Répond quand tout ce qui précède est écrit.
    #[cfg_attr(not(test), allow(dead_code))]
    Sync(Sender<()>),
}

/// Ce que le fil d'écriture rapporte à l'interface.
#[derive(Debug, PartialEq)]
pub enum Event {
    Saved,
    /// Sauvegarde impossible (message à montrer) ; à retenter.
    Failed(String),
}

/// État du fil d'écriture : l'emplacement tenu par l'instance.
struct Worker {
    root: PathBuf,
    /// `None` : aucun emplacement n'a pu être pris ; on réessaie à chaque écriture.
    slot: Option<Slot>,
    images_dir: Arc<Mutex<Option<PathBuf>>>,
    events: Sender<Event>,
}

impl Worker {
    fn set_slot(&mut self, slot: Option<Slot>) {
        *self.images_dir.lock().unwrap_or_else(|e| e.into_inner()) = slot.as_ref().map(Slot::images_dir);
        self.slot = slot;
    }

    /// Écrit dans l'emplacement tenu (pris au besoin) et rapporte le résultat.
    fn write(&mut self, shot: &Shot) -> bool {
        if self.slot.is_none() {
            let free = slot_dirs(&self.root).iter().filter_map(|(_, d)| Slot::lock(d)).collect();
            let slot = empty_slot(&self.root, free);
            self.set_slot(slot);
        }
        let result = match &self.slot {
            Some(slot) => slot.write(shot).map_err(|e| format!("{e:#}")),
            None => Err(self.root.to_string_lossy().into_owned()),
        };
        let ok = result.is_ok();
        let _ = self.events.send(result.map_or_else(Event::Failed, |()| Event::Saved));
        ok
    }

    /// Passe à l'emplacement `dir` s'il est libre et tient une session ;
    /// celui que l'on quitte, qui ne tient plus rien à garder, est vidé.
    fn switch_to(&mut self, dir: &Path) -> Option<Saved> {
        if self.slot.as_ref().is_some_and(|s| s.dir() == dir) {
            return self.slot.as_ref()?.read();
        }
        let new = Slot::lock(dir)?;
        let saved = new.read()?;
        if let Some(old) = &self.slot {
            old.clear();
        }
        self.set_slot(Some(new));
        Some(saved)
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Shot(shot) => {
                self.write(&shot);
            }
            Msg::Park(mut shot, parked) => {
                shot.parked = true;
                let dir = self.write(&shot).then(|| self.slot.as_ref().map(|s| s.dir().to_owned())).flatten();
                *parked.lock().unwrap_or_else(|e| e.into_inner()) = dir;
                // L'emplacement est laissé à ce travail, tel qu'il y est écrit
                // (même si cette dernière écriture a échoué : la sauvegarde
                // précédente y reste) ; la suite s'écrit dans un autre.
                if self.slot.as_ref().is_some_and(Slot::has_session) {
                    self.set_slot(None);
                }
            }
            Msg::Unpark(parked) => {
                let dir = parked.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(dir) = dir {
                    self.switch_to(&dir);
                }
            }
            Msg::Adopt(dir, reply) => {
                let _ = reply.send(self.switch_to(&dir));
            }
            Msg::Sync(ack) => {
                let _ = ack.send(());
            }
        }
    }
}

/// Fil qui écrit les sauvegardes : l'encodage des images ne bloque pas
/// l'interface. D'une suite de sauvegardes en attente, seule la dernière
/// est écrite.
pub struct Saver {
    tx: Option<Sender<Msg>>,
    thread: Option<std::thread::JoinHandle<Option<Slot>>>,
    events: Receiver<Event>,
    images_dir: Arc<Mutex<Option<PathBuf>>>,
}

impl Saver {
    /// `root` : dossier de tous les emplacements ; `slot` : celui de l'instance.
    pub fn new(root: &Path, slot: Slot) -> Self {
        let (tx, rx) = channel::<Msg>();
        let (events_tx, events) = channel();
        let images_dir = Arc::new(Mutex::new(Some(slot.images_dir())));
        let mut worker = Worker { root: root.to_owned(), slot: Some(slot), images_dir: Arc::clone(&images_dir), events: events_tx };
        let thread = std::thread::Builder::new()
            .name("session".to_owned())
            .spawn(move || {
                let mut queue = VecDeque::new();
                loop {
                    let Some(msg) = queue.pop_front().or_else(|| rx.recv().ok()) else { break };
                    queue.extend(rx.try_iter());
                    // Une sauvegarde plus récente suit immédiatement : celle-ci est périmée.
                    if matches!(msg, Msg::Shot(_)) && matches!(queue.front(), Some(Msg::Shot(_))) {
                        continue;
                    }
                    worker.handle(msg);
                }
                worker.slot
            })
            .ok();
        Self { tx: Some(tx), thread, events, images_dir }
    }

    fn post(&self, msg: Msg) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(msg).is_ok())
    }

    /// Dossier d'images de l'emplacement tenu en ce moment.
    pub fn images_dir(&self) -> Option<PathBuf> {
        self.images_dir.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Résultats des écritures faites depuis le dernier appel.
    pub fn events(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Demande l'écriture de `shot` (sans attendre).
    pub fn send(&self, shot: Shot) {
        self.post(Msg::Shot(Box::new(shot)));
    }

    /// Met de côté le travail `shot`, qui quitte l'écran (sans attendre) :
    /// il garde l'emplacement, la suite s'écrit dans un autre.
    pub fn park(&self, shot: Shot) -> Parked {
        let parked = Parked::default();
        self.post(Msg::Park(Box::new(shot), Arc::clone(&parked)));
        parked
    }

    /// Le travail mis de côté revient à l'écran : son emplacement redevient
    /// celui de l'instance (sans attendre).
    pub fn unpark(&self, parked: Parked) {
        self.post(Msg::Unpark(parked));
    }

    /// Reprend la session de l'emplacement `dir`, qui devient celui de
    /// l'instance. `None`, sans rien changer, s'il est tenu par une autre
    /// instance ou n'a pas de session lisible.
    pub fn adopt(&self, dir: &Path) -> Option<Saved> {
        let (reply, answer) = channel();
        self.post(Msg::Adopt(dir.to_owned(), reply)).then(|| answer.recv().ok()).flatten().flatten()
    }

    /// Attend que tout ce qui a été demandé soit écrit.
    #[cfg(test)]
    pub fn sync(&self) {
        let (ack, done) = channel();
        if self.post(Msg::Sync(ack)) {
            let _ = done.recv();
        }
    }

    /// Dernière sauvegarde, à la fermeture : écrite avant de rendre la main,
    /// puis les images que plus rien ne cite sont supprimées.
    pub fn finish(&mut self, last: Shot) {
        self.send(last);
        self.tx = None;
        if let Some(slot) = self.thread.take().and_then(|t| t.join().ok()).flatten() {
            slot.prune_images();
        }
    }
}

/// L'emplacement n'est rendu qu'une fois le fil d'écriture arrêté : on
/// l'attend, pour qu'il soit libre dès que le `Saver` n'existe plus.
impl Drop for Saver {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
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
        assert!(others(root).is_empty(), "ni proposée");
        let second = Saver::new(root, second);
        assert!(second.adopt(first.dir()).is_none(), "ni reprise à la demande");
        second.send(shot("b.png", 2));
        second.sync();
        assert_eq!(first.read().unwrap().series.images[0].document.measurements.len(), 1);
        // Les deux fermées : la plus récente est reprise, l'autre reste proposée.
        drop((first, second));
        let (_slot, restored) = open(root, true).unwrap();
        assert_eq!(restored.unwrap().series.images[0].document.measurements.len(), 2);
        let rest = others(root);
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
        let rest = others(root);
        assert_eq!(rest.len(), 1);
        // Reprise à la demande : son emplacement devient celui de l'instance.
        let saver = Saver::new(root, with_file);
        let saved = saver.adopt(&rest[0].dir).unwrap();
        assert_eq!(saved.series.images[0].document.measurements.len(), 4);
        let path = saved.series.images[0].image_path.clone().unwrap();
        assert!(path.starts_with(saver.images_dir().unwrap()) && path.is_file());
        assert!(others(root).is_empty(), "elle n'est plus proposée : c'est la session en cours");
        drop(saver);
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
        let (_slot, restored) = open(root, true).unwrap();
        assert!(restored.is_none());
        // La session plus ancienne n'a pas bougé : elle reste proposée.
        assert_eq!(others(root).len(), 1);
    }

    /// Recule la date d'un fichier de `days` jours.
    fn age(file: &Path, days: u64) {
        let then = SystemTime::now() - Duration::from_secs(days * 24 * 3600);
        File::options().write(true).open(file).unwrap().set_modified(then).unwrap();
    }

    /// Une session n'est jamais supprimée pour son âge quand elle va être
    /// reprise, ni tant que l'utilisateur ne l'a pas vue proposée.
    #[test]
    fn age_des_sessions() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-age");
        let root = &dir.0;
        // Travail non enregistré, fermé, relancé cinq semaines plus tard.
        let (slot, _) = open(root, true).unwrap();
        slot.write(&shot("a.png", 3)).unwrap();
        age(&slot.session_file(), 35);
        drop(slot);
        let (slot, restored) = open(root, true).unwrap();
        assert_eq!(restored.unwrap().series.images[0].document.measurements.len(), 3);
        assert!(slot.images_dir().join("a.png").is_file());
        drop(slot);
        // Non reprise (lancement avec un fichier), jamais montrée : elle reste, même très vieille.
        let (with_file, _) = open(root, false).unwrap();
        assert_eq!(others(root).len(), 1);
        let old = others(root)[0].dir.clone();
        age(&old.join(SESSION_FILE), 400);
        drop(with_file);
        let (with_file, _) = open(root, false).unwrap();
        assert_eq!(others(root).len(), 1);
        // Montrée dans la liste : le délai court de là, pas de la sauvegarde.
        mark_seen(&old);
        drop(with_file);
        let (with_file, _) = open(root, false).unwrap();
        assert_eq!(others(root).len(), 1, "vue à l'instant : gardée");
        age(&old.join(SEEN_FILE), 31);
        // Même vue il y a longtemps, la session qui va être reprise n'est pas supprimée.
        drop(with_file);
        let (slot, restored) = open(root, true).unwrap();
        assert!(restored.is_some());
        // Elle vient d'être réécrite : de nouveau jamais vue.
        slot.write(&shot("a.png", 3)).unwrap();
        assert!(!slot.dir().join(SEEN_FILE).exists());
        drop(slot);
        // Proposée il y a plus de 30 jours et laissée là : supprimée.
        mark_seen(&old);
        age(&old.join(SEEN_FILE), 31);
        let (_with_file, _) = open(root, false).unwrap();
        assert!(others(root).is_empty());
        assert!(!old.join(SESSION_FILE).exists() && !old.join(IMAGES_DIR).exists());
    }

    /// Travail mis de côté : il garde son emplacement et ses images, sans
    /// copie ; proposé à la reprise, jamais repris d'office ; s'il revient à
    /// l'écran, son emplacement redevient celui de l'instance.
    #[test]
    fn travail_mis_de_cote() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-de-cote");
        let root = &dir.0;
        let (own, _) = open(root, true).unwrap();
        let first = own.dir().to_owned();
        let mut saver = Saver::new(root, own);
        saver.send(shot("a.png", 3));
        // « Nouveau travail » : le travail quitte l'écran.
        let parked = saver.park(shot("a.png", 3));
        saver.send(Shot::default());
        saver.sync();
        assert_eq!(parked.lock().unwrap().as_deref(), Some(first.as_path()));
        assert_ne!(saver.images_dir().unwrap(), first.join(IMAGES_DIR), "l'instance écrit ailleurs");
        assert_eq!(others(root).iter().map(|o| &o.dir).collect::<Vec<_>>(), [&first]);
        // Fermeture sans y revenir.
        saver.finish(Shot::default());
        assert!(first.join(IMAGES_DIR).join("a.png").is_file(), "ses images ne sont pas nettoyées");
        let (slot, restored) = open(root, true).unwrap();
        assert!(restored.is_none(), "un travail mis de côté n'est pas repris d'office");
        // Repris à la demande.
        let mut saver = Saver::new(root, slot);
        let saved = saver.adopt(&first).unwrap();
        assert_eq!(saved.series.images[0].document.measurements.len(), 3);
        assert!(saved.series.images[0].image_path.as_ref().unwrap().is_file());
        // Reprise, c'est la session courante : elle revient au lancement suivant.
        saver.finish(shot("a.png", 3));
        let (slot, restored) = open(root, true).unwrap();
        assert!(restored.is_some());
        // Mis de côté puis revenu à l'écran (Ctrl+Z) : plus rien de proposé,
        // et l'instance écrit de nouveau dans son emplacement.
        let saver = Saver::new(root, slot);
        let again = saver.park(shot("a.png", 3));
        saver.send(shot("c.png", 1));
        saver.sync();
        assert_eq!(others(root).len(), 1);
        saver.unpark(again);
        saver.sync();
        assert!(others(root).is_empty());
        assert_eq!(saver.images_dir().unwrap(), first.join(IMAGES_DIR));
    }

    /// Une écriture qui échoue est rapportée, et la suivante retentée ; une
    /// mise de côté qui échoue n'écrase pas ce que l'emplacement tenait.
    #[test]
    fn echecs_d_ecriture() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-echecs");
        let root = &dir.0;
        let (own, _) = open(root, true).unwrap();
        let first = own.dir().to_owned();
        let saver = Saver::new(root, own);
        // Image impossible à écrire (sous-dossier inexistant).
        let bad = || shot("absent/a.png", 7);
        saver.send(bad());
        saver.sync();
        assert!(matches!(saver.events().as_slice(), [Event::Failed(m)] if !m.is_empty()));
        saver.send(shot("a.png", 1));
        saver.sync();
        assert_eq!(saver.events(), [Event::Saved]);
        // Mise de côté en échec : pas d'emplacement annoncé, et la suite
        // s'écrit ailleurs sans toucher à la dernière sauvegarde réussie.
        let parked = saver.park(bad());
        saver.send(shot("b.png", 2));
        saver.sync();
        assert!(parked.lock().unwrap().is_none());
        assert!(matches!(saver.events().as_slice(), [Event::Failed(_), Event::Saved]));
        assert_ne!(saver.images_dir().unwrap(), first.join(IMAGES_DIR));
        assert_eq!(others(root).iter().map(|o| (&o.dir, o.images)).collect::<Vec<_>>(), [(&first, 1)]);
    }

    /// Le fil d'écriture : la dernière sauvegarde demandée est sur le disque
    /// à la fermeture, et les images qu'elle ne cite plus sont supprimées.
    #[test]
    fn fil_d_ecriture_et_menage() {
        meteroscope_i18n::set_language("fr");
        let dir = TestDir::new("session-fil");
        let slot_dir = dir.0.join("1");
        let mut saver = Saver::new(&dir.0, Slot::lock(&slot_dir).unwrap());
        saver.send(shot("a.png", 1));
        saver.sync();
        assert!(slot_dir.join(IMAGES_DIR).join("a.png").is_file());
        for k in 2..6 {
            saver.send(shot("b.png", k));
        }
        saver.finish(shot("c.png", 9));
        let slot = Slot::lock(&slot_dir).expect("emplacement rendu à la fermeture");
        assert_eq!(slot.read().unwrap().series.images[0].document.measurements.len(), 9);
        let mut left: Vec<_> = std::fs::read_dir(slot.images_dir()).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["c.png"]);
    }
}
