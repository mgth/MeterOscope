//! Capture hors Linux (Windows, macOS) par nokhwa. Le décodage reste
//! celui de ce crate (pas de mozjpeg).

use meteroscope_i18n::tr;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use nokhwa::Camera;
use nokhwa::utils::{
    ApiBackend, CameraFormat, CameraIndex, ControlValueDescription, ControlValueSetter, FrameFormat, KnownCameraControl,
    KnownCameraControlFlag, RequestedFormat, RequestedFormatType,
};

use crate::controls::{CameraControl, ControlKind, Driver};
use crate::{CameraError, DeviceInfo, PixelFormat, Publisher, VideoMode, rank_modes, spawn_capture};

const ALL_FORMATS: &[FrameFormat] = &[
    FrameFormat::MJPEG,
    FrameFormat::YUYV,
    FrameFormat::NV12,
    FrameFormat::GRAY,
    FrameFormat::RAWRGB,
    FrameFormat::RAWBGR,
];

/// Sans image pendant ce temps, la caméra est considérée comme perdue.
const STALL: Duration = Duration::from_secs(5);

fn to_pixel(f: FrameFormat) -> PixelFormat {
    match f {
        FrameFormat::MJPEG => PixelFormat::Mjpeg,
        FrameFormat::YUYV => PixelFormat::Yuyv,
        FrameFormat::NV12 => PixelFormat::Nv12,
        FrameFormat::GRAY => PixelFormat::Gray,
        FrameFormat::RAWRGB => PixelFormat::Rgb,
        FrameFormat::RAWBGR => PixelFormat::Bgr,
    }
}

fn to_frame(f: PixelFormat) -> Option<FrameFormat> {
    Some(match f {
        PixelFormat::Mjpeg => FrameFormat::MJPEG,
        PixelFormat::Yuyv => FrameFormat::YUYV,
        PixelFormat::Nv12 => FrameFormat::NV12,
        PixelFormat::Gray => FrameFormat::GRAY,
        PixelFormat::Rgb => FrameFormat::RAWRGB,
        PixelFormat::Bgr => FrameFormat::RAWBGR,
        PixelFormat::Uyvy => return None,
    })
}

/// macOS : demande l'autorisation d'accès à la caméra (une seule fois).
fn init() {
    #[cfg(target_os = "macos")]
    if !nokhwa::nokhwa_check() {
        nokhwa::nokhwa_initialize(|_| {});
    }
}

pub(crate) fn list_devices() -> Vec<DeviceInfo> {
    init();
    let Ok(infos) = nokhwa::query(ApiBackend::Auto) else { return Vec::new() };
    infos
        .iter()
        .enumerate()
        .map(|(pos, info)| {
            let index = match info.index() {
                CameraIndex::Index(i) => *i,
                CameraIndex::String(_) => pos as u32,
            };
            let name = info.human_name().trim().to_string();
            let name = if name.is_empty() { tr!("camera.default_name", n = index) } else { name };
            // Windows : lien symbolique du périphérique (stable, propre à
            // chaque caméra) ; ailleurs l'identifiant donné par nokhwa.
            let uid = Some(info.misc().trim().to_owned()).filter(|m| !m.is_empty()).unwrap_or_else(|| name.clone());
            DeviceInfo { index, name, uid }
        })
        .collect()
}

pub(crate) fn list_modes(device: &DeviceInfo) -> Vec<VideoMode> {
    let request = RequestedFormat::with_formats(RequestedFormatType::AbsoluteHighestFrameRate, ALL_FORMATS);
    let Ok(mut cam) = Camera::new(CameraIndex::Index(device.index), request) else { return Vec::new() };
    let formats = cam.compatible_camera_formats().unwrap_or_default();
    formats.into_iter().map(to_mode).collect()
}

fn to_mode(f: CameraFormat) -> VideoMode {
    VideoMode { width: f.width(), height: f.height(), fps: f.frame_rate() as f32, format: to_pixel(f.format()) }
}

fn explain(e: &nokhwa::NokhwaError) -> String {
    let s = e.to_string();
    let low = s.to_lowercase();
    if low.contains("denied") || low.contains("permission") || low.contains("authoriz") {
        tr!("camera.denied_system").into()
    } else if low.contains("busy") || low.contains("in use") {
        tr!("camera.busy").into()
    } else {
        tr!("camera.driver_error", error = s)
    }
}

pub(crate) fn start(
    device: &DeviceInfo,
    wanted: Option<(u32, u32)>,
    publisher: Publisher,
) -> Result<JoinHandle<()>, CameraError> {
    init();
    let index = device.index;
    let uid = device.uid.clone();
    let shared = publisher.shared.clone();
    // La caméra est créée dans le fil de capture (COM sous Windows) ;
    // le résultat de l'ouverture nous revient par ce canal.
    let (tx, rx) = sync_channel::<Result<(), String>>(1);
    let handle = spawn_capture(publisher, move |p| {
        // Plages que nokhwa ne donne pas, lues avant qu'il n'ouvre la caméra.
        #[cfg(windows)]
        let ranges = if crate::controls_supported() { crate::windows_ranges::query(&uid, index) } else { Vec::new() };
        #[cfg(not(windows))]
        let ranges: Vec<(KnownCameraControl, i64, i64)> = {
            let _ = &uid;
            Vec::new()
        };
        let request = RequestedFormat::with_formats(RequestedFormatType::AbsoluteHighestFrameRate, ALL_FORMATS);
        let opened = Camera::new(CameraIndex::Index(index), request).and_then(|mut cam| {
            let modes = cam.compatible_camera_formats()?.into_iter().map(|f| (to_mode(f), f)).collect();
            let Some((mode, fmt)) = rank_modes(modes, wanted).into_iter().find(|(m, _)| to_frame(m.format).is_some())
            else {
                return Ok(None);
            };
            cam.set_camera_requset(RequestedFormat::with_formats(RequestedFormatType::Exact(fmt), ALL_FORMATS))?;
            cam.open_stream()?;
            Ok(Some((cam, mode)))
        });
        let (mut cam, _) = match opened {
            Ok(Some((cam, mode))) => {
                p.set_mode(VideoMode { format: to_pixel(cam.frame_format()), ..mode });
                let _ = tx.send(Ok(()));
                (cam, mode)
            }
            Ok(None) => {
                let _ = tx.send(Err(match wanted {
                    Some((w, h)) => tr!("camera.bad_resolution", w = w, h = h),
                    None => tr!("camera.no_format").into(),
                }));
                return;
            }
            Err(e) => {
                let _ = tx.send(Err(explain(&e)));
                return;
            }
        };
        let mut last_frame = Instant::now();
        let mut errors = 0u32;
        while !p.should_stop() {
            if crate::controls_supported() {
                p.service_controls(&mut NokhwaControls { cam: &mut cam, ranges: &ranges });
            }
            match cam.frame() {
                Ok(buf) => {
                    last_frame = Instant::now();
                    let res = buf.resolution();
                    let fmt = to_pixel(buf.source_frame_format());
                    if p.decode_and_publish(fmt, res.width(), res.height(), 0, buf.buffer()).is_err() {
                        errors += 1;
                    } else {
                        errors = 0;
                    }
                }
                Err(_) => {
                    errors += 1;
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            if errors >= 60 || last_frame.elapsed() > STALL {
                p.fail(tr!("camera.no_more_images"));
                break;
            }
        }
        let _ = cam.stop_stream();
    })?;
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(msg)) => {
            let _ = handle.join();
            Err(CameraError::Open(msg))
        }
        Err(RecvTimeoutError::Disconnected) => {
            let _ = handle.join();
            Err(CameraError::Open(tr!("camera.driver_internal").into()))
        }
        // Le fil reste détaché ; il s'arrêtera seul quand le pilote rendra la main.
        Err(RecvTimeoutError::Timeout) => {
            shared.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            Err(CameraError::Open(tr!("camera.not_responding").into()))
        }
    }
}

// ---------- réglages ----------

/// Réglages connus de nokhwa et leur identifiant stable.
const KNOWN: &[(KnownCameraControl, &str)] = &[
    (KnownCameraControl::Brightness, "brightness"),
    (KnownCameraControl::Contrast, "contrast"),
    (KnownCameraControl::Hue, "hue"),
    (KnownCameraControl::Saturation, "saturation"),
    (KnownCameraControl::Sharpness, "sharpness"),
    (KnownCameraControl::Gamma, "gamma"),
    (KnownCameraControl::WhiteBalance, "white_balance"),
    (KnownCameraControl::BacklightComp, "backlight"),
    (KnownCameraControl::Gain, "gain"),
    (KnownCameraControl::Pan, "pan"),
    (KnownCameraControl::Tilt, "tilt"),
    (KnownCameraControl::Zoom, "zoom"),
    (KnownCameraControl::Exposure, "exposure"),
    (KnownCameraControl::Iris, "iris"),
    (KnownCameraControl::Focus, "focus"),
];

fn control_id(c: KnownCameraControl) -> String {
    match c {
        KnownCameraControl::Other(n) => format!("other-{n:x}"),
        c => KNOWN.iter().find(|(k, _)| *k == c).map_or_else(|| format!("{c:?}"), |(_, id)| (*id).to_owned()),
    }
}

fn known_control(id: &str) -> Option<KnownCameraControl> {
    if let Some(hex) = id.strip_prefix("other-") {
        return u128::from_str_radix(hex, 16).ok().map(KnownCameraControl::Other);
    }
    KNOWN.iter().find(|(_, k)| *k == id).map(|(c, _)| *c)
}

/// Réglages par nokhwa. Media Foundation ne permet pas, par nokhwa, de
/// basculer un réglage entre automatique et manuel : un réglage que la
/// caméra tient en automatique est montré grisé.
struct NokhwaControls<'a> {
    cam: &'a mut Camera,
    /// Bornes des réglages que nokhwa rend sans minimum ni maximum
    /// (exposition, mise au point, diaphragme sous Windows).
    ranges: &'a [(KnownCameraControl, i64, i64)],
}

impl Driver for NokhwaControls<'_> {
    fn query(&mut self) -> Vec<CameraControl> {
        let Ok(list) = self.cam.camera_controls() else { return Vec::new() };
        list.into_iter()
            .filter_map(|c| {
                let flags = c.flag();
                if flags.iter().any(|f| matches!(f, KnownCameraControlFlag::ReadOnly | KnownCameraControlFlag::WriteOnly)) {
                    return None;
                }
                let (kind, value, default) = match *c.description() {
                    ControlValueDescription::IntegerRange { min, max, value, step, default } if max > min => {
                        (ControlKind::Range { min, max, step: step.max(1) }, value, default)
                    }
                    // Sans bornes : seulement si on a pu les lire à part.
                    ControlValueDescription::Integer { value, default, step } => {
                        let &(_, min, max) = self.ranges.iter().find(|(k, _, _)| *k == c.control())?;
                        (ControlKind::Range { min, max, step: step.max(1) }, value, default)
                    }
                    ControlValueDescription::Boolean { value, default } => (ControlKind::Bool, value as i64, default as i64),
                    _ => return None,
                };
                let inactive = !c.active()
                    || flags.iter().any(|f| matches!(f, KnownCameraControlFlag::Automatic | KnownCameraControlFlag::Disabled));
                Some(CameraControl {
                    id: control_id(c.control()),
                    name: c.name().to_owned(),
                    kind,
                    value,
                    default,
                    inactive,
                    governs: Vec::new(),
                })
            })
            .collect()
    }

    fn write(&mut self, control: &CameraControl, value: i64) -> Result<(), String> {
        let Some(id) = known_control(&control.id) else { return Ok(()) };
        let setter = match control.kind {
            ControlKind::Bool => ControlValueSetter::Boolean(value != 0),
            _ => ControlValueSetter::Integer(value),
        };
        self.cam.set_camera_control(id, setter).map_err(|e| explain(&e))
    }
}
