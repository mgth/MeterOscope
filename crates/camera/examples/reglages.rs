//! Essai des réglages sur une vraie caméra : ouvre le flux, applique les
//! réglages donnés, puis affiche ceux que la caméra propose.
//!
//! `cargo run -p meteroscope-camera --example reglages -- "<nom>" [id=valeur…] [defaut]`
//! (sans nom : la première caméra ; `defaut` : remet les valeurs par défaut).

use meteroscope_camera::{CameraStream, ControlKind, list_devices};
use std::time::Duration;

fn main() {
    meteroscope_i18n::set_language("fr");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let devices = list_devices();
    let dev = match args.first().filter(|a| !a.contains('=') && *a != "defaut") {
        Some(name) => devices.iter().find(|d| d.name == *name),
        None => devices.first(),
    };
    let Some(dev) = dev else {
        eprintln!("caméra introuvable ; présentes : {:?}", devices.iter().map(|d| &d.name).collect::<Vec<_>>());
        return;
    };
    println!("{} (/dev/video{})", dev.name, dev.index);
    let stream = CameraStream::open(dev, || {}).expect("ouverture");
    std::thread::sleep(Duration::from_millis(500));
    if args.iter().any(|a| a == "defaut") {
        stream.reset_controls();
    }
    stream.set_controls(args.iter().filter_map(|a| {
        let (id, v) = a.split_once('=')?;
        Some((id.to_owned(), v.parse().ok()?))
    }));
    std::thread::sleep(Duration::from_millis(1500));
    for c in stream.controls() {
        let kind = match &c.kind {
            ControlKind::Range { min, max, step } => format!("{min}..={max} /{step}"),
            ControlKind::Bool => "case".to_owned(),
            ControlKind::Menu(items) => format!("menu {items:?}"),
        };
        let grey = if c.inactive { " (grisé)" } else { "" };
        let auto = if c.governs.is_empty() { String::new() } else { format!(" auto de {:?}", c.governs) };
        println!("  {:28} {:32} = {:6} (défaut {}) {kind}{grey}{auto}", c.id, c.name, c.value, c.default);
    }
    if let Some(e) = stream.control_error() {
        println!("erreur : {e}");
    }
    println!("{:?} images/s", stream.measured_fps());
}
