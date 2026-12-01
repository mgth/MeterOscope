//! Capture sous Linux, directement par V4L2.

use meteroscope_i18n::tr;
use std::io;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use v4l::buffer::Type;
use v4l::control::{Control as V4lControl, Flags as CtrlFlags, Value as CtrlValue};
use v4l::frameinterval::FrameIntervalEnum;
use v4l::framesize::FrameSizeEnum;
use v4l::io::mmap::Stream as MmapStream;
use v4l::io::traits::CaptureStream;
use v4l::prelude::Device;
use v4l::video::Capture;
use v4l::video::capture::Parameters;
use v4l::{Format, FourCC, Fraction};

use crate::controls::{CameraControl, ControlKind, Driver};
use crate::{CameraError, DeviceInfo, PixelFormat, Publisher, VideoMode, rank_modes, spawn_capture};

/// Délai d'attente d'une image : borne le temps de réaction à l'arrêt.
const POLL: Duration = Duration::from_millis(100);
/// Sans image pendant ce temps, la caméra est considérée comme perdue.
const STALL: Duration = Duration::from_secs(5);
/// Nombre de tampons noyau (latence faible, mémoire bornée).
const BUFFERS: u32 = 3;

fn fourcc_to_format(f: FourCC) -> Option<PixelFormat> {
    Some(match &f.repr {
        b"MJPG" | b"JPEG" => PixelFormat::Mjpeg,
        b"YUYV" => PixelFormat::Yuyv,
        b"UYVY" => PixelFormat::Uyvy,
        b"NV12" => PixelFormat::Nv12,
        b"GREY" => PixelFormat::Gray,
        b"RGB3" => PixelFormat::Rgb,
        b"BGR3" => PixelFormat::Bgr,
        _ => return None,
    })
}

fn path(index: u32) -> PathBuf {
    PathBuf::from(format!("/dev/video{index}"))
}

/// Nom lisible depuis sysfs (« HD Pro Webcam C920 »). Les pilotes UVC
/// répètent souvent le nom : « Modèle: Modèle Xyz » devient « Modèle Xyz ».
fn device_name(index: u32) -> String {
    let raw = std::fs::read_to_string(format!("/sys/class/video4linux/video{index}/name")).unwrap_or_default();
    let raw = raw.trim();
    let name = match raw.split_once(": ") {
        Some((a, b)) if b.starts_with(a) => b,
        _ => raw,
    };
    if name.is_empty() { tr!("camera.default_name", n = index) } else { name.to_string() }
}

pub(crate) fn list_devices() -> Vec<DeviceInfo> {
    let Ok(dir) = std::fs::read_dir("/dev") else { return Vec::new() };
    let mut indices: Vec<u32> = dir
        .filter_map(|e| e.ok()?.file_name().to_str()?.strip_prefix("video")?.parse().ok())
        .collect();
    indices.sort_unstable();
    // Les nœuds de métadonnées n'ont aucun format de capture vidéo.
    let mut found: Vec<(u32, u8)> = indices
        .into_iter()
        .filter_map(|i| {
            let modes = std::panic::catch_unwind(|| probe(i)).unwrap_or_default();
            // Un format couleur non compressé signe un vrai capteur couleur ;
            // les capteurs de profondeur annoncent parfois un « MJPEG » maison.
            let rank = modes.iter().map(|(m, _)| match m.format {
                PixelFormat::Gray => 0,
                PixelFormat::Mjpeg => 1,
                _ => 2,
            });
            (!modes.is_empty()).then(|| (i, rank.max().unwrap_or(0)))
        })
        .collect();
    // Caméras couleur d'abord (l'application ouvre la première par défaut),
    // puis les autres flux (infrarouge, profondeur…).
    found.sort_by_key(|&(i, rank)| (std::cmp::Reverse(rank), i));
    found
        .into_iter()
        .map(|(index, _)| {
            let name = device_name(index);
            let uid = device_uid(index).unwrap_or_else(|| name.clone());
            DeviceInfo { index, name, uid }
        })
        .collect()
}

/// Identifiant stable d'un nœud vidéo : fabricant, produit, numéro de série
/// et interface USB (une caméra 3D expose plusieurs capteurs sous un même
/// numéro de série), sinon l'emplacement sur le bus. `/dev/v4l/by-id` ne
/// suffit pas : ses liens se recouvrent entre les interfaces d'un même
/// appareil.
fn device_uid(index: u32) -> Option<String> {
    let class = PathBuf::from(format!("/sys/class/video4linux/video{index}"));
    let node = std::fs::read_to_string(class.join("index")).map(|t| t.trim().to_owned()).unwrap_or_else(|_| "0".into());
    let iface = std::fs::canonicalize(class.join("device")).ok()?;
    let iface_name = iface.file_name()?.to_str()?.to_owned();
    let read = |f: &str| {
        let t = std::fs::read_to_string(iface.parent()?.join(f)).ok()?;
        Some(t.trim().to_owned()).filter(|t| !t.is_empty())
    };
    let interface = iface_name.rsplit(':').next().unwrap_or("");
    Some(match (read("idVendor"), read("idProduct"), read("serial")) {
        (Some(v), Some(p), Some(serial)) => format!("usb-{v}:{p}-{serial}-{interface}-{node}"),
        _ => format!("bus-{iface_name}-{node}"),
    })
}

pub(crate) fn list_modes(device: &DeviceInfo) -> Vec<VideoMode> {
    probe(device.index).into_iter().map(|(m, _)| m).collect()
}

/// Modes de capture pris en charge, avec l'intervalle d'image minimal de
/// chacun. Ouvre le nœud sans bloquer et sans démarrer de flux.
fn probe(index: u32) -> Vec<(VideoMode, Fraction)> {
    let Ok(dev) = Device::with_path(path(index)) else { return Vec::new() };
    let Ok(formats) = dev.enum_formats() else { return Vec::new() };
    let mut modes = Vec::new();
    for desc in formats {
        let Some(format) = fourcc_to_format(desc.fourcc) else { continue };
        let Ok(sizes) = dev.enum_framesizes(desc.fourcc) else { continue };
        let mut dims = Vec::new();
        for s in sizes {
            match s.size {
                FrameSizeEnum::Discrete(d) => dims.push((d.width, d.height)),
                // Tailles continues : on ne retient que les extrêmes.
                FrameSizeEnum::Stepwise(s) => {
                    dims.push((s.max_width, s.max_height));
                    dims.push((s.min_width, s.min_height));
                }
            }
        }
        dims.dedup();
        for (w, h) in dims {
            if w == 0 || h == 0 {
                continue;
            }
            let best = dev
                .enum_frameintervals(desc.fourcc, w, h)
                .unwrap_or_default()
                .into_iter()
                .map(|i| match i.interval {
                    FrameIntervalEnum::Discrete(f) => f,
                    FrameIntervalEnum::Stepwise(s) => s.min,
                })
                .filter(|f| f.numerator > 0 && f.denominator > 0)
                .max_by(|a, b| fps(*a).total_cmp(&fps(*b)));
            // Sans intervalle annoncé, on suppose 30 i/s (cas de pilotes simples).
            let interval = best.unwrap_or(Fraction::new(1, 30));
            modes.push((VideoMode { width: w, height: h, fps: fps(interval), format }, interval));
        }
    }
    modes
}

fn fps(f: Fraction) -> f32 {
    f.denominator as f32 / f.numerator.max(1) as f32
}

/// Message français pour une erreur système V4L2.
fn explain(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(libc_errno::EBUSY) => tr!("camera.busy").into(),
        Some(libc_errno::EACCES | libc_errno::EPERM) => {
            tr!("camera.denied_linux").into()
        }
        Some(libc_errno::ENOENT | libc_errno::ENODEV | libc_errno::ENXIO) => tr!("camera.not_found").into(),
        Some(libc_errno::ENOSPC) => {
            tr!("camera.usb_bandwidth").into()
        }
        _ => tr!("camera.driver_error", error = e),
    }
}

/// Codes d'erreur Linux utiles (évite une dépendance à `libc`).
mod libc_errno {
    pub const EPERM: i32 = 1;
    pub const ENOENT: i32 = 2;
    pub const EINTR: i32 = 4;
    pub const ENXIO: i32 = 6;
    pub const EAGAIN: i32 = 11;
    pub const EACCES: i32 = 13;
    pub const EBUSY: i32 = 16;
    pub const ENODEV: i32 = 19;
    pub const ENOSPC: i32 = 28;
}

/// Flux configuré, prêt à démarrer.
struct Configured {
    stream: MmapStream<'static>,
    format: PixelFormat,
    actual: Format,
    mode: VideoMode,
}

/// Applique un mode : format, cadence, puis allocation des tampons.
fn configure(dev: &Device, mode: VideoMode, interval: Fraction) -> io::Result<Configured> {
    let fourcc = FourCC::new(match mode.format {
        PixelFormat::Mjpeg => b"MJPG",
        PixelFormat::Yuyv => b"YUYV",
        PixelFormat::Uyvy => b"UYVY",
        PixelFormat::Nv12 => b"NV12",
        PixelFormat::Gray => b"GREY",
        PixelFormat::Rgb => b"RGB3",
        PixelFormat::Bgr => b"BGR3",
    });
    let actual = dev.set_format(&Format::new(mode.width, mode.height, fourcc))?;
    let Some(format) = fourcc_to_format(actual.fourcc) else {
        return Err(io::Error::other(tr!("camera.format_refused")));
    };
    // La cadence n'est qu'une préférence : on ignore un refus.
    let rate = dev.set_params(&Parameters::new(interval)).map(|p| fps(p.interval)).unwrap_or(mode.fps);
    let mut stream = MmapStream::with_buffers(dev, Type::VideoCapture, BUFFERS)?;
    stream.set_timeout(POLL);
    let mode = VideoMode { width: actual.width, height: actual.height, fps: rate, format };
    Ok(Configured { stream, format, actual, mode })
}

pub(crate) fn start(
    device: &DeviceInfo,
    wanted: Option<(u32, u32)>,
    publisher: Publisher,
) -> Result<JoinHandle<()>, CameraError> {
    let dev = Device::with_path(path(device.index)).map_err(|e| CameraError::Open(explain(&e)))?;
    let mut candidates = rank_modes(probe(device.index), wanted);
    if candidates.is_empty() {
        return Err(CameraError::Open(match wanted {
            Some((w, h)) => tr!("camera.bad_resolution", w = w, h = h),
            None => tr!("camera.no_format").into(),
        }));
    }
    // Configuration synchrone du meilleur mode : les erreurs d'ouverture
    // (appareil occupé, permission…) remontent directement à l'appelant.
    let mut last_err = None;
    let mut configured = None;
    while !candidates.is_empty() {
        let (mode, interval) = candidates.remove(0);
        match configure(&dev, mode, interval) {
            Ok(c) => {
                configured = Some(c);
                break;
            }
            // Occupée ou interdite : inutile d'essayer d'autres modes.
            Err(e) if matches!(e.raw_os_error(), Some(libc_errno::EBUSY | libc_errno::EACCES | libc_errno::ENODEV)) => {
                return Err(CameraError::Open(explain(&e)));
            }
            Err(e) => last_err = Some(e),
        }
    }
    let Some(configured) = configured else {
        return Err(CameraError::Open(last_err.map_or_else(|| tr!("camera.no_mode").into(), |e| explain(&e))));
    };
    publisher.set_mode(configured.mode);
    spawn_capture(publisher, move |p| capture(p, dev, configured, candidates))
}

/// Issue d'une session de capture.
enum Outcome {
    Finished,
    /// Bande passante USB insuffisante au démarrage : essayer un autre mode.
    NoBandwidth(io::Error),
    /// Images de ce format jamais décodables (p. ex. « MJPEG » propriétaire
    /// d'un capteur de profondeur) : essayer un autre format.
    Undecodable(PixelFormat, String),
}

/// Fil de capture : enchaîne les modes de repli si le premier ne démarre pas.
fn capture(p: &mut Publisher, dev: Device, first: Configured, mut fallback: Vec<(VideoMode, Fraction)>) {
    let mut cur = first;
    let mut controls = V4lControls { dev: &dev, conv: Vec::new() };
    loop {
        // `run` consomme le flux : ses tampons sont libérés avant tout repli.
        let mut err = match run(p, cur, &mut controls) {
            Outcome::Finished => return,
            Outcome::NoBandwidth(e) => explain(&e),
            Outcome::Undecodable(format, e) => {
                fallback.retain(|(m, _)| m.format != format);
                tr!("camera.unreadable", error = e)
            }
        };
        loop {
            if p.should_stop() {
                return;
            }
            if fallback.is_empty() {
                p.fail(tr!("camera.capture_failed", error = err));
                return;
            }
            let (mode, interval) = fallback.remove(0);
            match configure(&dev, mode, interval) {
                Ok(c) => {
                    p.set_mode(c.mode);
                    cur = c;
                    break;
                }
                Err(e) => err = explain(&e),
            }
        }
    }
}

fn run(p: &mut Publisher, mut cur: Configured, controls: &mut V4lControls) -> Outcome {
    let mut got_frame = false;
    let mut last_frame = Instant::now();
    let mut decode_errors = 0u32;
    // Après un délai dépassé, le tampon courant est déjà rendu au pilote :
    // il faut seulement en récupérer un (sans le ré-enfiler).
    let mut dequeue_only = false;
    let (w, h, stride) = (cur.actual.width, cur.actual.height, cur.actual.stride as usize);
    loop {
        if p.should_stop() {
            return Outcome::Finished;
        }
        p.service_controls(controls);
        let res = if dequeue_only {
            CaptureStream::dequeue(&mut cur.stream).map(|_| None)
        } else {
            cur.stream.next().map(|(buf, meta)| Some((buf, meta.bytesused as usize)))
        };
        match res {
            Ok(None) => dequeue_only = false,
            Ok(Some((buf, used))) => {
                last_frame = Instant::now();
                // bytesused vaut parfois 0 avec certains pilotes : tampon entier.
                let data = if used == 0 || used > buf.len() { buf } else { &buf[..used] };
                match p.decode_and_publish(cur.format, w, h, stride, data) {
                    Ok(()) => {
                        got_frame = true;
                        decode_errors = 0;
                    }
                    // Images corrompues isolées : fréquentes en MJPEG, ignorées.
                    Err(e) => {
                        decode_errors += 1;
                        if !got_frame && decode_errors >= 10 {
                            return Outcome::Undecodable(cur.format, e);
                        }
                        if decode_errors >= 60 {
                            p.fail(tr!("camera.unreadable_received", error = e));
                            return Outcome::Finished;
                        }
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                dequeue_only = true;
                if last_frame.elapsed() > STALL {
                    p.fail(if got_frame {
                        tr!("camera.no_more_images")
                    } else {
                        tr!("camera.no_images")
                    });
                    return Outcome::Finished;
                }
            }
            Err(e) if matches!(e.raw_os_error(), Some(libc_errno::EINTR | libc_errno::EAGAIN)) => {}
            Err(e) if !got_frame && e.raw_os_error() == Some(libc_errno::ENOSPC) => return Outcome::NoBandwidth(e),
            Err(e) => {
                let msg = match e.raw_os_error() {
                    Some(libc_errno::ENODEV | libc_errno::ENXIO) => tr!("camera.unplugged").to_string(),
                    _ => tr!("camera.interrupted", error = explain(&e)),
                };
                p.fail(msg);
                return Outcome::Finished;
            }
        }
    }
}

// ---------- réglages ----------

/// Identifiants V4L2 des réglages connus (videodev2.h / v4l2-controls.h).
const CIDS: &[(u32, &str)] = &[
    (0x0098_0900, "brightness"),
    (0x0098_0901, "contrast"),
    (0x0098_0902, "saturation"),
    (0x0098_0903, "hue"),
    (0x0098_090c, "white_balance_auto"),
    (0x0098_090e, "red_balance"),
    (0x0098_090f, "blue_balance"),
    (0x0098_0910, "gamma"),
    (0x0098_0911, "exposure_basic"),
    (0x0098_0912, "gain_auto"),
    (0x0098_0913, "gain"),
    (0x0098_0918, "power_line"),
    (0x0098_0919, "hue_auto"),
    (0x0098_091a, "white_balance"),
    (0x0098_091b, "sharpness"),
    (0x0098_091c, "backlight"),
    (EXPOSURE_AUTO, "exposure_auto"),
    (0x009a_0902, "exposure"),
    (0x009a_0903, "exposure_dynamic_framerate"),
    (0x009a_0908, "pan"),
    (0x009a_0909, "tilt"),
    (0x009a_090a, "focus"),
    (0x009a_090c, "focus_auto"),
    (0x009a_090d, "zoom"),
    (0x009a_0911, "iris"),
];

/// V4L2_CID_EXPOSURE_AUTO : un menu (manuel, automatique, priorité
/// d'ouverture, priorité d'obturation), présenté comme une case à cocher.
const EXPOSURE_AUTO: u32 = 0x009a_0901;
const EXPOSURE_MANUAL: i64 = 1;

/// Comment une valeur de l'interface s'écrit vers le pilote.
#[derive(Clone, Copy)]
enum Conv {
    Integer,
    Boolean,
    /// Case « exposition auto » : cochée = cette valeur du menu, décochée = manuel.
    ExposureAuto { on: i64 },
}

/// Réglages d'un périphérique V4L2 ouvert (le même descripteur que le flux).
struct V4lControls<'a> {
    dev: &'a Device,
    /// Identifiant affiché → (identifiant V4L2, conversion), de la dernière lecture.
    conv: Vec<(String, u32, Conv)>,
}

fn control_id(cid: u32) -> String {
    CIDS.iter().find(|(c, _)| *c == cid).map_or_else(|| format!("v4l2-{cid:#010x}"), |(_, id)| (*id).to_owned())
}

impl Driver for V4lControls<'_> {
    fn query(&mut self) -> Vec<CameraControl> {
        self.conv.clear();
        let mut out = Vec::new();
        for d in query_descriptions(self.dev) {
            if d.flags.intersects(CtrlFlags::DISABLED | CtrlFlags::READ_ONLY | CtrlFlags::WRITE_ONLY) {
                continue;
            }
            // Types pris en charge seulement : `control` relit la description
            // par le crate `v4l`, qui panique sur un type inconnu.
            if !matches!(d.typ, TYPE_INTEGER | TYPE_BOOLEAN | TYPE_MENU | TYPE_INTEGER64) {
                continue;
            }
            let Ok(cur) = self.dev.control(d.id) else { continue };
            let value = match cur.value {
                CtrlValue::Integer(v) => v,
                CtrlValue::Boolean(b) => b as i64,
                _ => continue,
            };
            let items = || d.items.clone();
            let (kind, value, default, conv) = match d.typ {
                TYPE_INTEGER | TYPE_INTEGER64 if d.maximum > d.minimum => (
                    ControlKind::Range { min: d.minimum, max: d.maximum, step: (d.step as i64).max(1) },
                    value,
                    d.default,
                    Conv::Integer,
                ),
                TYPE_BOOLEAN => (ControlKind::Bool, value, d.default, Conv::Boolean),
                // Sans mode manuel, ce n'est pas une case « automatique » : un
                // menu ordinaire (traité plus bas) sous un autre identifiant.
                TYPE_MENU if d.id == EXPOSURE_AUTO && items().iter().any(|(k, _)| *k == EXPOSURE_MANUAL) => {
                    let Some(on) = exposure_auto_mode(&items(), d.default) else { continue };
                    let auto = |v: i64| (v != EXPOSURE_MANUAL) as i64;
                    (ControlKind::Bool, auto(value), auto(d.default), Conv::ExposureAuto { on })
                }
                TYPE_MENU => {
                    let items = items();
                    if items.len() < 2 {
                        continue;
                    }
                    (ControlKind::Menu(items), value, d.default, Conv::Integer)
                }
                // Boutons, chaînes, menus d'entiers, réglages composés : non proposés.
                _ => continue,
            };
            let id = match conv {
                Conv::Integer if d.id == EXPOSURE_AUTO => "exposure_mode".to_owned(),
                _ => control_id(d.id),
            };
            self.conv.push((id.clone(), d.id, conv));
            out.push(CameraControl {
                id,
                name: d.name.clone(),
                kind,
                value,
                default,
                inactive: d.flags.contains(CtrlFlags::INACTIVE),
                governs: Vec::new(),
            });
        }
        out
    }

    fn write(&mut self, control: &CameraControl, value: i64) -> Result<(), String> {
        let Some(&(_, cid, conv)) = self.conv.iter().find(|(id, _, _)| *id == control.id) else {
            return Ok(());
        };
        let value = match conv {
            Conv::Integer => CtrlValue::Integer(value),
            Conv::Boolean => CtrlValue::Boolean(value != 0),
            Conv::ExposureAuto { on } => CtrlValue::Integer(if value != 0 { on } else { EXPOSURE_MANUAL }),
        };
        self.dev.set_control(V4lControl { id: cid, value }).map_err(|e| explain(&e))
    }
}

/// Mode du menu d'exposition que remet la case « Exposition automatique » :
/// le mode d'usine s'il est automatique, sinon la priorité d'ouverture
/// (cadence fixe), sinon le premier mode automatique proposé.
fn exposure_auto_mode(items: &[(i64, String)], default: i64) -> Option<i64> {
    let offered = |v: i64| items.iter().any(|(k, _)| *k == v);
    [default, 3, 0, 2].into_iter().find(|&v| v != EXPOSURE_MANUAL && offered(v))
}

// Types de réglage V4L2 (videodev2.h).
const TYPE_INTEGER: u32 = 1;
const TYPE_BOOLEAN: u32 = 2;
const TYPE_MENU: u32 = 3;
const TYPE_INTEGER64: u32 = 5;
const TYPE_INTEGER_MENU: u32 = 9;

/// Description d'un réglage telle que la donne le pilote.
struct Description {
    id: u32,
    typ: u32,
    name: String,
    minimum: i64,
    maximum: i64,
    step: u64,
    default: i64,
    flags: CtrlFlags,
    items: Vec<(i64, String)>,
}

/// Réglages du périphérique (`VIDIOC_QUERY_EXT_CTRL`). Interrogés ici
/// plutôt que par `Device::query_controls`, qui panique sur un type qu'il ne
/// connaît pas (p. ex. le rectangle d'une région d'intérêt UVC 1.5) : ces
/// réglages sont simplement sautés.
fn query_descriptions(dev: &Device) -> Vec<Description> {
    use v4l::v4l_sys::{V4L2_CTRL_FLAG_NEXT_COMPOUND, V4L2_CTRL_FLAG_NEXT_CTRL, v4l2_query_ext_ctrl, v4l2_querymenu};
    use v4l::v4l2::{ioctl, vidioc};
    let fd = dev.handle().fd();
    let mut out = Vec::new();
    let mut id = 0u32;
    // Borne de sécurité contre un pilote qui bouclerait.
    for _ in 0..1024 {
        // SAFETY : structure C initialisée à zéro, remplie par le noyau.
        let mut q: v4l2_query_ext_ctrl = unsafe { std::mem::zeroed() };
        q.id = id | V4L2_CTRL_FLAG_NEXT_CTRL | V4L2_CTRL_FLAG_NEXT_COMPOUND;
        // SAFETY : `q` est du type attendu par cet ioctl et vit pendant l'appel.
        if unsafe { ioctl(fd, vidioc::VIDIOC_QUERY_EXT_CTRL, &mut q as *mut _ as *mut std::os::raw::c_void) }.is_err() {
            break;
        }
        id = q.id;
        // SAFETY : le noyau termine le nom par un zéro (tableau de taille fixe).
        let name = unsafe { std::ffi::CStr::from_ptr(q.name.as_ptr()) }.to_string_lossy().into_owned();
        let mut items = Vec::new();
        if q.type_ == TYPE_MENU || q.type_ == TYPE_INTEGER_MENU {
            let mut i = q.minimum;
            while i <= q.maximum && items.len() < 64 {
                // SAFETY : comme plus haut.
                let mut m: v4l2_querymenu = unsafe { std::mem::zeroed() };
                m.id = q.id;
                m.index = i as u32;
                // Des index peuvent manquer entre min et max (C920) : sautés.
                if unsafe { ioctl(fd, vidioc::VIDIOC_QUERYMENU, &mut m as *mut _ as *mut std::os::raw::c_void) }.is_ok() {
                    // SAFETY : l'union porte un nom (menu) ou une valeur (menu d'entiers) selon le type.
                    // (Copie de l'union : la structure est « packed ».)
                    let u = m.__bindgen_anon_1;
                    let label = if q.type_ == TYPE_MENU {
                        let raw = unsafe { u.name };
                        let len = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                        String::from_utf8_lossy(&raw[..len]).into_owned()
                    } else {
                        let v = unsafe { u.value };
                        v.to_string()
                    };
                    items.push((i, label));
                }
                i += (q.step as i64).max(1);
            }
        }
        out.push(Description {
            id: q.id,
            typ: q.type_,
            name,
            minimum: q.minimum,
            maximum: q.maximum,
            step: q.step,
            default: q.default_value,
            flags: CtrlFlags::from(q.flags),
            items,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_d_exposition_automatique() {
        let items = |v: &[i64]| v.iter().map(|&k| (k, String::new())).collect::<Vec<_>>();
        // Mode d'usine automatique (AUTO) : c'est lui qui revient.
        assert_eq!(exposure_auto_mode(&items(&[0, 1, 3]), 0), Some(0));
        // Mode d'usine en priorité d'ouverture (C920).
        assert_eq!(exposure_auto_mode(&items(&[1, 3]), 3), Some(3));
        // Mode d'usine manuel : la priorité d'ouverture, sinon un autre mode automatique.
        assert_eq!(exposure_auto_mode(&items(&[0, 1, 3]), 1), Some(3));
        assert_eq!(exposure_auto_mode(&items(&[1, 2]), 1), Some(2));
        assert_eq!(exposure_auto_mode(&items(&[1]), 1), None);
    }
}
