//! « Régler Discord pour moi » : Discord ne laisse changer ses réglages de
//! voix qu'aux applis qu'il a validées. Mais il prend, au départ, le micro
//! par défaut de Windows. L'app garde donc ton vrai micro pour elle, met
//! « CABLE Output » comme micro par défaut de Windows (Discord suit tout
//! seul), dit à Windows de ne plus baisser le son pendant les appels, puis
//! ouvre la page Voix et vidéo de Discord pour le reste. Tout se remet comme
//! avant avec `undo_discord`.

use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::config::DiscordUndo;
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
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

    /// Interface de Windows (non documentée, la même depuis Windows 7) qu'utilisent
    /// le Panneau de configuration et les outils comme SoundSwitch pour
    /// changer le périphérique par défaut. Seul l'ordre des méthodes compte.
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: IUnknown {
        fn get_mix_format(&self) -> HRESULT;
        fn get_device_format(&self) -> HRESULT;
        fn reset_device_format(&self) -> HRESULT;
        fn set_device_format(&self) -> HRESULT;
        fn get_processing_period(&self) -> HRESULT;
        fn set_processing_period(&self) -> HRESULT;
        fn get_share_mode(&self) -> HRESULT;
        fn set_share_mode(&self) -> HRESULT;
        fn get_property_value(&self) -> HRESULT;
        fn set_property_value(&self) -> HRESULT;
        fn set_default_endpoint(&self, device_id: PCWSTR, role: i32) -> HRESULT;
    }

    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    /// Le micro `id` devient celui par défaut pour toutes les applis
    /// (console, multimédia et communications).
    pub fn set_default_capture(id: &str) -> Result<(), String> {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let policy: IPolicyConfig = unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) }
            .map_err(|e| format!("Windows refuse de changer le micro par défaut ({e})"))?;
        let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
        for role in 0..3 {
            unsafe { policy.set_default_endpoint(PCWSTR(wide.as_ptr()), role) }
                .ok()
                .map_err(|e| format!("Windows refuse de changer le micro par défaut ({e})"))?;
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

    pub fn find_capture(wanted: impl Fn(&str) -> bool) -> Option<Mic> {
        let _ = wasapi::initialize_mta();
        let list = wasapi::DeviceEnumerator::new().ok()?.get_device_collection(&wasapi::Direction::Capture).ok()?;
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

/// Le micro gardé par l'app : celui choisi, sinon le micro par défaut
/// actuel (jamais le câble, sinon l'app s'écouterait elle-même).
pub fn mic_to_keep(chosen: Option<&str>, default: Option<&str>) -> Option<String> {
    chosen.or(default).filter(|n| !n.contains(crate::audio::VB_CABLE_CAPTURE)).map(String::from)
}

#[cfg(windows)]
fn setup_now(app: &AppHandle) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    let cable = win::find_capture(|n| n.contains(crate::audio::VB_CABLE_CAPTURE)).ok_or("« CABLE Output » introuvable : installe d'abord VB-Cable")?;
    let before = win::default_capture();
    // 1. Ton vrai micro est noté dans l'app avant que le défaut change.
    let mut settings = state.config.lock_ok().settings.clone();
    if settings.mic_device.as_deref().is_none_or(|n| n.contains(crate::audio::VB_CABLE_CAPTURE)) {
        let keep = mic_to_keep(None, before.as_ref().map(|m| m.name.as_str()));
        if keep.is_none() {
            return Err("choisis d'abord ton vrai micro à l'étape 2".into());
        }
        settings.mic_device = keep;
    }
    settings.mic_enabled = true;
    // Déjà réglé une fois : on garde ce qu'il y avait au tout début.
    let undo = settings.discord_undo.clone().unwrap_or_else(|| DiscordUndo {
        default_capture: before.as_ref().filter(|m| m.id != cable.id).map(|m| m.id.clone()),
        ducking: win::ducking(),
    });
    crate::update_settings_now(app, settings, &[])?;
    // 2. CABLE Output devient le micro par défaut, et Windows ne baisse plus le son.
    win::set_default_capture(&cable.id)?;
    let _ = win::set_ducking(Some(DUCKING_NOTHING));
    {
        let mut config = state.config.lock_ok();
        config.settings.discord_undo = Some(undo);
        state.save(&config)?;
    }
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
        win::set_default_capture(&id)?;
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
    fn keeps_the_real_mic_never_the_cable() {
        assert_eq!(mic_to_keep(None, Some("Micro (USB)")).as_deref(), Some("Micro (USB)"));
        assert_eq!(mic_to_keep(Some("Casque"), Some("Micro (USB)")).as_deref(), Some("Casque"));
        assert_eq!(mic_to_keep(None, Some("CABLE Output (VB-Audio Virtual Cable)")), None);
        assert_eq!(mic_to_keep(None, None), None);
    }
}
