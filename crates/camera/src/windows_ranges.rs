//! Windows : plages de l'exposition, de la mise au point et du diaphragme.
//!
//! nokhwa (nokhwa-bindings-windows 0.4.6) lit ces trois réglages par
//! `IAMCameraControl::GetRange` mais n'en rend que la valeur, le défaut et le
//! pas, sans minimum ni maximum : on relit la plage ici, sur une source Media
//! Foundation ouverte brièvement **avant** que nokhwa n'ouvre la sienne (pas
//! deux accès simultanés à la caméra), puis refermée. Toute erreur donne
//! simplement une liste vide : ces réglages ne sont alors pas proposés.
//!
//! Non vérifié sur une vraie caméra (la machine de test Windows n'en a pas) :
//! seulement compilé.

use nokhwa::utils::KnownCameraControl;
use windows::Win32::Media::DirectShow::{
    CameraControl_Exposure, CameraControl_Focus, CameraControl_Iris, IAMCameraControl,
};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaSource, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
    MF_VERSION, MFCreateAttributes, MFEnumDeviceSources, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::core::{Interface, PWSTR};

/// Réglage, minimum, maximum.
pub(crate) type Range = (KnownCameraControl, i64, i64);

/// Plages des réglages que nokhwa rend sans bornes, pour la caméra de lien
/// symbolique `symlink` (à défaut, la `index`-ième de l'énumération, comme
/// nokhwa).
pub(crate) fn query(symlink: &str, index: u32) -> Vec<Range> {
    std::panic::catch_unwind(|| {
        // SAFETY : appels COM / Media Foundation appariés (initialisation et
        // fermeture) dans ce fil ; voir chaque bloc.
        unsafe {
            // Même mode que nokhwa ; si le fil est déjà initialisé autrement,
            // on s'en sert sans le désinitialiser.
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
            let mut out = Vec::new();
            if MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok() {
                out = ranges(symlink, index).unwrap_or_default();
                let _ = MFShutdown();
            }
            if com {
                CoUninitialize();
            }
            out
        }
    })
    .unwrap_or_default()
}

unsafe fn ranges(symlink: &str, index: u32) -> windows::core::Result<Vec<Range>> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(windows::core::Error::empty)?;
        attrs.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let mut raw: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attrs, &mut raw, &mut count)?;
        if raw.is_null() {
            return Ok(Vec::new());
        }
        // Prise de possession de chaque élément, puis libération du tableau.
        let list: Vec<Option<IMFActivate>> = (0..count as usize).map(|i| std::ptr::read(raw.add(i))).collect();
        CoTaskMemFree(Some(raw as *const _));
        let by_link = list.iter().flatten().find(|a| link(a).is_some_and(|l| l == symlink));
        let Some(activate) = by_link.or_else(|| list.get(index as usize).and_then(Option::as_ref)) else {
            return Ok(Vec::new());
        };
        let source: IMFMediaSource = activate.ActivateObject()?;
        let mut out = Vec::new();
        if let Ok(cc) = source.cast::<IAMCameraControl>() {
            for (known, prop) in [
                (KnownCameraControl::Exposure, CameraControl_Exposure),
                (KnownCameraControl::Focus, CameraControl_Focus),
                (KnownCameraControl::Iris, CameraControl_Iris),
            ] {
                let (mut min, mut max, mut step, mut default, mut caps) = (0, 0, 0, 0, 0);
                if cc.GetRange(prop.0, &mut min, &mut max, &mut step, &mut default, &mut caps).is_ok() && max > min {
                    out.push((known, i64::from(min), i64::from(max)));
                }
            }
        }
        // La caméra est rendue avant que nokhwa ne l'ouvre.
        let _ = source.Shutdown();
        let _ = activate.ShutdownObject();
        Ok(out)
    }
}

/// Lien symbolique d'une source (identifiant stable du périphérique).
unsafe fn link(a: &IMFActivate) -> Option<String> {
    unsafe {
        let mut s = PWSTR::null();
        let mut len = 0u32;
        a.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, &mut s, &mut len).ok()?;
        let text = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as *const _));
        text
    }
}
