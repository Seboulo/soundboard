//! « Régler Discord pour moi » : Discord ne laisse changer ses réglages de
//! voix qu'aux applis qu'il a validées. Mais il prend, au départ, le micro
//! par défaut de Windows. L'app garde donc ton vrai micro pour elle, met
//! « CABLE Output » comme micro par défaut de Windows (Discord suit tout
//! seul), dit à Windows de ne plus baisser le son pendant les appels, puis
//! ouvre la page Voix et vidéo de Discord pour le reste. Tout se remet comme
//! avant avec `undo_discord`.

use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::config::{DiscordUndo, SetupResume};
use crate::{AppState, LockExt, Snapshot};

/// Page Voix et vidéo de Discord.
const DISCORD_VOICE: &str = "discord://-/settings/voice";
/// « Quand Windows détecte une communication » (Panneau de configuration →
/// Son → Communications).
#[cfg_attr(not(windows), allow(dead_code))]
const DUCKING_KEY: &str = r"Software\Microsoft\Multimedia\Audio";
#[cfg_attr(not(windows), allow(dead_code))]
const DUCKING_VALUE: &str = "UserDuckingPreference";
/// 3 = « Ne rien faire ».
#[cfg_attr(not(windows), allow(dead_code))]
const DUCKING_NOTHING: u32 = 3;

#[cfg(windows)]
mod win {
    use windows::core::{interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};

    /// Interface de Windows (non documentée, la même depuis Windows 7) qu'utilisent
    /// le Panneau de configuration et les outils comme SoundSwitch pour
    /// changer le périphérique par défaut. Seul l'ordre des méthodes compte.
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: IUnknown {
        fn get_mix_format(&self) -> HRESULT;
        fn get_device_format(&self, device_id: PCWSTR, default: i32, format: *mut *mut u8) -> HRESULT;
        fn reset_device_format(&self) -> HRESULT;
        fn set_device_format(&self, device_id: PCWSTR, endpoint: *const u8, mix: *const u8) -> HRESULT;
        fn get_processing_period(&self) -> HRESULT;
        fn set_processing_period(&self) -> HRESULT;
        fn get_share_mode(&self) -> HRESULT;
        fn set_share_mode(&self) -> HRESULT;
        fn get_property_value(&self) -> HRESULT;
        fn set_property_value(&self) -> HRESULT;
        fn set_default_endpoint(&self, device_id: PCWSTR, role: i32) -> HRESULT;
    }

    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    fn policy() -> Result<IPolicyConfig, String> {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) }.map_err(|e| format!("Windows refuse le changement ({e})"))
    }

    fn wide(id: &str) -> Vec<u16> {
        id.encode_utf16().chain([0]).collect()
    }

    /// Fréquence du périphérique `id` (onglet Avancé de Windows) ; vrai si
    /// elle a changé. Canaux et bits restent ceux choisis.
    pub fn set_rate(id: &str, rate: u32) -> Result<bool, String> {
        let policy = policy()?;
        let id = wide(id);
        let mut raw: *mut u8 = std::ptr::null_mut();
        unsafe { policy.get_device_format(PCWSTR(id.as_ptr()), 0, &mut raw) }
            .ok()
            .map_err(|e| format!("format du câble illisible ({e})"))?;
        if raw.is_null() {
            return Err("format du câble illisible".into());
        }
        // WAVEFORMATEX (18 octets) puis son extension (cbSize octets).
        let header = unsafe { std::slice::from_raw_parts(raw, 18) }.to_vec();
        let extra = if u16::from_le_bytes([header[0], header[1]]) == 1 { 0 } else { u16::from_le_bytes([header[16], header[17]]).min(64) as usize };
        let mut format = unsafe { std::slice::from_raw_parts(raw, 18 + extra) }.to_vec();
        unsafe { CoTaskMemFree(Some(raw as *const _)) };
        let changed = super::with_rate(&mut format, rate);
        if changed {
            unsafe { policy.set_device_format(PCWSTR(id.as_ptr()), format.as_ptr(), format.as_ptr()) }
                .ok()
                .map_err(|e| format!("Windows refuse de changer la fréquence du câble ({e})"))?;
        }
        Ok(changed)
    }

    /// Le périphérique `id` (micro ou casque) devient celui par défaut pour
    /// toutes les applis (console, multimédia et communications).
    pub fn set_default(id: &str) -> Result<(), String> {
        let policy = policy().map_err(|e| format!("impossible de changer le périphérique par défaut : {e}"))?;
        let wide = wide(id);
        for role in 0..3 {
            unsafe { policy.set_default_endpoint(PCWSTR(wide.as_ptr()), role) }
                .ok()
                .map_err(|e| format!("Windows refuse de changer le périphérique par défaut ({e})"))?;
        }
        Ok(())
    }

    pub struct Mic {
        pub id: String,
        pub name: String,
    }

    pub fn default_capture() -> Option<Mic> {
        let _ = wasapi::initialize_mta();
        let d = wasapi::DeviceEnumerator::new().ok()?.get_default_device(&wasapi::Direction::Capture).ok()?;
        Some(Mic { id: d.get_id().ok()?, name: d.get_friendlyname().ok()? })
    }

    pub fn default_output() -> Option<Mic> {
        let _ = wasapi::initialize_mta();
        let d = wasapi::DeviceEnumerator::new().ok()?.get_default_device(&wasapi::Direction::Render).ok()?;
        Some(Mic { id: d.get_id().ok()?, name: d.get_friendlyname().ok()? })
    }

    pub fn find_capture(wanted: impl Fn(&str) -> bool) -> Option<Mic> {
        find(wasapi::Direction::Capture, wanted)
    }

    pub fn find(direction: wasapi::Direction, wanted: impl Fn(&str) -> bool) -> Option<Mic> {
        let _ = wasapi::initialize_mta();
        let list = wasapi::DeviceEnumerator::new().ok()?.get_device_collection(&direction).ok()?;
        (&list).into_iter().flatten().find_map(|d| {
            let name = d.get_friendlyname().ok()?;
            if !wanted(&name) {
                return None;
            }
            Some(Mic { id: d.get_id().ok()?, name })
        })
    }

    pub fn ducking() -> Option<u32> {
        windows_registry::CURRENT_USER.open(super::DUCKING_KEY).ok()?.get_u32(super::DUCKING_VALUE).ok()
    }

    pub fn set_ducking(value: Option<u32>) -> Result<(), String> {
        let key = windows_registry::CURRENT_USER.create(super::DUCKING_KEY).map_err(|e| e.to_string())?;
        match value {
            Some(v) => key.set_u32(super::DUCKING_VALUE, v).map_err(|e| e.to_string()),
            None => {
                let _ = key.remove_value(super::DUCKING_VALUE);
                Ok(())
            }
        }
    }
}

/// Met `rate` dans un WAVEFORMATEX (débit moyen compris) ; faux s'il y était déjà.
pub fn with_rate(format: &mut [u8], rate: u32) -> bool {
    if format.len() < 18 || u32::from_le_bytes([format[4], format[5], format[6], format[7]]) == rate {
        return false;
    }
    let block = u16::from_le_bytes([format[12], format[13]]) as u32;
    format[4..8].copy_from_slice(&rate.to_le_bytes());
    format[8..12].copy_from_slice(&(rate * block).to_le_bytes());
    true
}

/// Les deux côtés du câble en 48000 Hz, comme Discord (moins de conversions,
/// pas de grésillement entre deux fréquences). Vrai si quelque chose a changé.
#[cfg(windows)]
pub fn cable_to_48k() -> Result<bool, String> {
    let input = win::find(wasapi::Direction::Render, |n| n.contains(crate::audio::VB_CABLE_OUTPUT));
    let output = win::find(wasapi::Direction::Capture, |n| n.contains(crate::audio::VB_CABLE_CAPTURE));
    if input.is_none() && output.is_none() {
        return Err("VB-Cable introuvable".into());
    }
    let mut changed = false;
    for dev in [input, output].into_iter().flatten() {
        changed |= win::set_rate(&dev.id, 48_000)?;
    }
    Ok(changed)
}

#[cfg(not(windows))]
pub fn cable_to_48k() -> Result<bool, String> {
    Err("ne marche que sous Windows".into())
}

/// Bouton « Régler » du Diagnostic : le câble en 48000 Hz, puis l'audio est
/// rouvert sur le nouveau format.
#[tauri::command]
pub(crate) async fn set_cable_48k(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if cable_to_48k()? {
            reopen_audio(&app);
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn reopen_audio(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.config.lock_ok().settings.clone();
    crate::apply_audio(&state, settings);
}

/// Le micro gardé par l'app : celui choisi, sinon le micro par défaut
/// actuel (jamais le câble, sinon l'app s'écouterait elle-même).
pub fn mic_to_keep(chosen: Option<&str>, default: Option<&str>) -> Option<String> {
    chosen.or(default).filter(|n| !n.contains(crate::audio::VB_CABLE_CAPTURE)).map(String::from)
}

/// Casque et micro par défaut avant l'installation de VB-Cable. Le câble
/// lui-même n'est jamais noté.
#[cfg(windows)]
pub fn defaults_before_cable() -> SetupResume {
    let mic = win::default_capture().filter(|m| !m.name.contains(crate::audio::VB_CABLE_CAPTURE));
    let output = win::default_output().filter(|m| !m.name.contains(crate::audio::VB_CABLE_OUTPUT));
    SetupResume {
        mic_id: mic.as_ref().map(|m| m.id.clone()),
        mic_name: mic.map(|m| m.name),
        output_id: output.map(|m| m.id),
        reopen: false,
    }
}

#[cfg(not(windows))]
pub fn defaults_before_cable() -> SetupResume {
    SetupResume::default()
}

#[cfg(windows)]
fn setup_now(app: &AppHandle) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    let cable = win::find_capture(|n| n.contains(crate::audio::VB_CABLE_CAPTURE)).ok_or("« CABLE Output » introuvable : installe d'abord VB-Cable")?;
    let before = win::default_capture();
    // Noté par « Tout préparer » : l'installeur de VB-Cable a pu prendre la
    // place du vrai micro et du casque.
    let noted = state.config.lock_ok().settings.setup_resume.clone().unwrap_or_default();
    // 1. Ton vrai micro est noté dans l'app avant que le défaut change.
    let mut settings = state.config.lock_ok().settings.clone();
    if settings.mic_device.as_deref().is_none_or(|n| n.contains(crate::audio::VB_CABLE_CAPTURE)) {
        let keep = mic_to_keep(None, before.as_ref().map(|m| m.name.as_str())).or_else(|| noted.mic_name.clone());
        if keep.is_none() {
            return Err("choisis d'abord ton vrai micro à l'étape 2".into());
        }
        settings.mic_device = keep;
    }
    settings.mic_enabled = true;
    // Sans câble choisi, les sons n'iraient que dans le casque.
    if settings.virtual_device.is_none() {
        settings.virtual_device = crate::audio::list_devices().vb_cable;
    }
    // Déjà réglé une fois : on garde ce qu'il y avait au tout début.
    let undo = settings.discord_undo.clone().unwrap_or_else(|| DiscordUndo {
        default_capture: before.as_ref().filter(|m| m.id != cable.id).map(|m| m.id.clone()).or_else(|| noted.mic_id.clone()),
        ducking: win::ducking(),
    });
    crate::update_settings_now(app, settings, &[])?;
    // 2. CABLE Output devient le micro par défaut, et Windows ne baisse plus le son.
    win::set_default(&cable.id)?;
    // Le casque revient par défaut si VB-Cable lui a pris la place (sinon
    // plus aucun son du PC dans le casque).
    if let Some(id) = &noted.output_id {
        if win::default_output().is_some_and(|d| d.name.contains(crate::audio::VB_CABLE_OUTPUT)) {
            let _ = win::set_default(id);
        }
    }
    let _ = win::set_ducking(Some(DUCKING_NOTHING));
    // 3. Le câble en 48000 Hz comme Discord (pas grave si Windows refuse).
    if cable_to_48k().unwrap_or(false) {
        reopen_audio(app);
    }
    {
        let mut config = state.config.lock_ok();
        config.settings.discord_undo = Some(undo);
        config.settings.setup_resume = None;
        state.save(&config)?;
    }
    crate::vbcable::cancel_reopen();
    Ok(state.snapshot())
}

#[cfg(windows)]
fn undo_now(app: &AppHandle) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    let undo = state.config.lock_ok().settings.discord_undo.clone().unwrap_or_default();
    // Ancien micro par défaut, ou à défaut celui que l'app utilise.
    let back = undo.default_capture.clone().or_else(|| {
        let mic = state.config.lock_ok().settings.mic_device.clone()?;
        win::find_capture(|n| n == mic).map(|m| m.id)
    });
    if let Some(id) = back {
        win::set_default(&id)?;
    }
    let _ = win::set_ducking(undo.ducking);
    let mut config = state.config.lock_ok();
    config.settings.discord_undo = None;
    state.save(&config)?;
    drop(config);
    Ok(state.snapshot())
}

#[cfg(not(windows))]
fn setup_now(_app: &AppHandle) -> Result<Snapshot, String> {
    Err("ne marche que sous Windows".into())
}

#[cfg(not(windows))]
fn undo_now(_app: &AppHandle) -> Result<Snapshot, String> {
    Err("ne marche que sous Windows".into())
}

#[tauri::command]
pub(crate) async fn setup_discord(app: AppHandle) -> Result<Snapshot, String> {
    tauri::async_runtime::spawn_blocking(move || setup_now(&app)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn undo_discord(app: AppHandle) -> Result<Snapshot, String> {
    tauri::async_runtime::spawn_blocking(move || undo_now(&app)).await.map_err(|e| e.to_string())?
}

/// Ouvre Discord sur Voix et vidéo (ou Discord tout court s'il ne connaît pas la page).
#[tauri::command]
pub fn open_discord_voice(app: AppHandle) -> Result<(), String> {
    // Sans Discord, Windows proposerait de chercher une appli dans le Store.
    #[cfg(windows)]
    if windows_registry::CLASSES_ROOT.open("discord").is_err() {
        return Err("Discord n'est pas installé sur ce PC".into());
    }
    app.opener()
        .open_url(DISCORD_VOICE, None::<&str>)
        .map_err(|_| "Discord n'a pas pu s'ouvrir : est-il installé ?".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_rate_and_byte_rate() {
        // WAVEFORMATEXTENSIBLE : 2 canaux, 44100 Hz, 32 bits flottants.
        let mut f = vec![0u8; 40];
        f[0..2].copy_from_slice(&0xFFFEu16.to_le_bytes());
        f[2..4].copy_from_slice(&2u16.to_le_bytes());
        f[4..8].copy_from_slice(&44_100u32.to_le_bytes());
        f[8..12].copy_from_slice(&(44_100u32 * 8).to_le_bytes());
        f[12..14].copy_from_slice(&8u16.to_le_bytes());
        f[14..16].copy_from_slice(&32u16.to_le_bytes());
        f[16..18].copy_from_slice(&22u16.to_le_bytes());
        f[30] = 0xAA;
        assert!(with_rate(&mut f, 48_000));
        assert_eq!(u32::from_le_bytes(f[4..8].try_into().unwrap()), 48_000);
        assert_eq!(u32::from_le_bytes(f[8..12].try_into().unwrap()), 384_000);
        assert_eq!(f[30], 0xAA, "extension intacte");
        assert!(!with_rate(&mut f, 48_000), "déjà à 48000 Hz");
    }

    #[test]
    fn keeps_the_real_mic_never_the_cable() {
        assert_eq!(mic_to_keep(None, Some("Micro (USB)")).as_deref(), Some("Micro (USB)"));
        assert_eq!(mic_to_keep(Some("Casque"), Some("Micro (USB)")).as_deref(), Some("Casque"));
        assert_eq!(mic_to_keep(None, Some("CABLE Output (VB-Audio Virtual Cable)")), None);
        assert_eq!(mic_to_keep(None, None), None);
    }
}
