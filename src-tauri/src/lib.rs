mod analysis;
mod appshare;
mod arrival;
mod backup;
mod audio;
mod calibration;
mod config;
mod cuts;
mod decoder;
mod devwatch;
mod elevated;
mod denoise;
mod dynamics;
mod effects;
mod giphy;
mod journal;
mod mixer;
mod ready;
mod resample;
mod sound_fx;
mod online;
mod phone;
mod youtube;
mod spotify;
mod extras;
mod replay;
mod room;
mod share;
mod tts;
mod clip;
mod keyhook;
mod listen;
mod magic;
mod magic_watch;
mod winpos;
mod vbcable;
mod discord;
mod display;

use audio::{AudioEvent, AudioHandle, DeviceList, PlayOutcome, PlayRequest};
use config::{Config, Scheduled, Settings, Sound};
use online::{OnlineSound, UpdateInfo};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "wav", "ogg", "flac", "m4a", "aac"];
const COLORS: &[&str] = &[
    "#5865f2", "#57f287", "#fee75c", "#eb459e", "#ed4245", "#3ba55c", "#faa61a", "#9b59b6",
];
pub const VB_CABLE_URL: &str = "https://vb-audio.com/Cable/";
const FREESOUND_KEY_URL: &str = "https://freesound.org/apiv2/apply";

#[derive(Clone)]
enum HotkeyAction {
    Play(String),
    StopAll,
    ToggleMute,
    Random,
    Replay,
    /// Bip de censure, tant que cette touche (code Windows) est tenue.
    Bleep(Option<u32>),
    /// Coupe tout de suite le partage d'une appli.
    StopShare,
}

struct AppState {
    config: Mutex<Config>,
    config_path: PathBuf,
    sounds_dir: PathBuf,
    audio: AudioHandle,
    hotkeys: Mutex<HashMap<u32, HotkeyAction>>,
    /// Problèmes à montrer dans l'interface (raccourci déjà pris, sortie absente…).
    warnings: Mutex<Vec<String>>,
    mic_muted: AtomicBool,
    /// Liste des périphériques audio. Les énumérer prend du temps sous
    /// Windows : on la garde et on ne la relit qu'à la demande.
    devices: Mutex<DeviceList>,
    /// Formes d'onde déjà calculées (décoder un long son prend du temps).
    waveforms: Mutex<HashMap<String, Vec<f32>>>,
    /// Serveur de la page du téléphone, quand il est activé.
    phone: Mutex<Option<phone::PhoneServer>>,
    /// Sons en cours (pour la page du téléphone).
    playing_ids: Mutex<Vec<String>>,
    /// Les mêmes, avec leur avancée (temps restant affiché sur le téléphone).
    playing_now: Mutex<Vec<audio::PlayingStatus>>,
    /// Un seul téléchargement YouTube à la fois.
    youtube_busy: AtomicBool,
    /// Ajouts par lien en cours : ✕ les arrête (voir `LinkImport`).
    imports: Mutex<Vec<Arc<AtomicBool>>>,
    /// Dernier son tiré au hasard, pour ne pas retomber dessus deux fois de suite.
    last_random: Mutex<Option<String>>,
    /// Derniers sons supprimés ensemble et leur position, pour « Annuler ».
    trash: Mutex<Vec<(Sound, usize)>>,
    /// Mode Surprise en marche (jamais au lancement de l'app).
    surprise_on: AtomicBool,
    /// « Partager une appli » en cours (jamais au lancement de l'app) : son
    /// raccourci « Couper » n'est pris que pendant ce temps.
    share_active: AtomicBool,
    /// Change à chaque marche / arrêt : l'ancienne attente s'arrête d'elle-même.
    surprise_gen: AtomicU64,
    /// Salon entre potes et ce qui va avec (voir `extras`).
    extras: extras::Extras,
    /// Extraits reçus des potes (voir `clip`).
    clips: clip::Clips,
    /// Numéro de la config, +1 à chaque enregistrement : l'interface ignore
    /// une photo plus ancienne que celle qu'elle affiche déjà.
    rev: AtomicU64,
    /// Écritures du fichier des réglages, une à la fois et dans l'ordre.
    config_file: config::ConfigFile,
    /// Compteurs de lecture changés mais pas encore écrits sur le disque.
    plays_dirty: AtomicBool,
    /// Jeux vus en administrateur depuis le lancement (raccourcis bloqués).
    elevated_games: Mutex<Vec<String>>,
}

#[derive(Clone, Serialize)]
struct Snapshot {
    config: Config,
    devices: DeviceList,
    warnings: Vec<String>,
    vb_cable_url: &'static str,
    mic_muted: bool,
    version: &'static str,
    /// Sons dont le fichier a disparu (antivirus, nettoyage…).
    missing: Vec<String>,
    surprise_on: bool,
    /// La voix de tes potes est captée dans Discord (rejouer, baisse auto).
    discord_heard: bool,
    rev: u64,
}

impl AppState {
    /// Dossier de données de l'app, celui qui contient `sounds`.
    fn data_dir(&self) -> PathBuf {
        self.sounds_dir.parent().map_or_else(|| self.sounds_dir.clone(), Path::to_path_buf)
    }

    /// À appeler en tenant le verrou de la config.
    fn save(&self, config: &Config) -> Result<(), String> {
        let rev = self.rev.fetch_add(1, Ordering::AcqRel) + 1;
        // Tout est écrit d'un coup, compteurs de lecture compris.
        self.plays_dirty.store(false, Ordering::Release);
        self.config_file.write(&self.config_path, rev, config)
    }

    /// Écrit les compteurs de lecture en attente (toutes les quelques
    /// secondes, et en quittant l'appli).
    fn flush_plays(&self) {
        // Le disque (et l'antivirus) peut prendre du temps : on n'écrit pas en
        // gardant les réglages pour soi, un raccourci les attendait.
        let (config, rev) = {
            let config = self.config.lock_ok();
            if !self.plays_dirty.swap(false, Ordering::AcqRel) {
                return;
            }
            (config.clone(), self.rev.fetch_add(1, Ordering::AcqRel) + 1)
        };
        if self.config_file.write(&self.config_path, rev, &config).is_err() {
            self.plays_dirty.store(true, Ordering::Release);
        }
    }

    fn snapshot(&self) -> Snapshot {
        let (config, rev) = {
            let c = self.config.lock_ok();
            (c.clone(), self.rev.load(Ordering::Acquire))
        };
        let mut snap = Snapshot {
            missing: Vec::new(),
            rev,
            config,
            devices: self.devices.lock_ok().clone(),
            warnings: self.warnings.lock_ok().clone(),
            vb_cable_url: VB_CABLE_URL,
            mic_muted: self.mic_muted.load(Ordering::Relaxed),
            version: env!("CARGO_PKG_VERSION"),
            surprise_on: self.surprise_on.load(Ordering::Relaxed),
            discord_heard: replay::DISCORD_HEARD.load(Ordering::Relaxed),
        };
        snap.missing = snap.config.sounds.iter().filter(|x| !x.path.exists()).map(|x| x.id.clone()).collect();
        snap
    }

    fn set_warnings(&self, kind: &str, items: Vec<String>) {
        let mut w = self.warnings.lock_ok();
        let fresh: Vec<String> = items.into_iter().map(|m| format!("{kind}{m}")).collect();
        for m in fresh.iter().filter(|m| !w.contains(m)) {
            journal::write(m);
        }
        w.retain(|m| !m.starts_with(kind));
        w.extend(fresh);
    }
}

const WARN_AUDIO: &str = "Audio : ";
const WARN_HOTKEY: &str = "Raccourci : ";
const WARN_STARTUP: &str = "Démarrage : ";
const WARN_PHONE: &str = "Téléphone : ";
const WARN_CONFIG: &str = "Réglages : ";
const WARN_GAME: &str = "Jeu : ";
const WARN_SOUNDS: &str = "Sons : ";
/// Démarre, redémarre ou arrête la page du téléphone selon les réglages.
fn apply_phone(app: &AppHandle) {
    let state = app.state::<AppState>();
    // Arrête l'ancien serveur avant d'en relancer un sur le même port.
    *state.phone.lock_ok() = None;
    let settings = state.config.lock_ok().settings.clone();
    if !settings.phone_enabled {
        state.set_warnings(WARN_PHONE, vec![]);
        return;
    }
    let handle = app.clone();
    let handler: phone::Handler = std::sync::Arc::new(move |req| match req {
        phone::Request::Sound(id) => phone_sound(&handle, &id),
        phone::Request::Image(id) => phone_image(&handle, &id),
        phone::Request::SoundPreview(id, set) => phone_preview(&handle, &id, set),
        phone::Request::ClipMedia(media, sound) => clip::phone_media(&handle, &media, sound).map(phone::Reply::File),
        phone::Request::Clip(id) => clip::phone_file(&handle, &id, false).map(phone::Reply::File),
        phone::Request::ClipImage(id) => clip::phone_file(&handle, &id, true).map(phone::Reply::File),
        req => phone_request(&handle, req).map(phone::Reply::Json),
    });
    // Port déjà pris (vieille copie de l'appli restée ouverte, autre
    // programme…) : on essaie les suivants et on garde celui qui marche.
    let first = settings.phone_port;
    let mut res = phone::PhoneServer::start(first, settings.phone_token.clone(), handler.clone());
    let mut port = first;
    while res.is_err() && port < first.saturating_add(20) && port < u16::MAX {
        port += 1;
        if let Ok(server) = phone::PhoneServer::start(port, settings.phone_token.clone(), handler.clone()) {
            journal::write(&format!("Téléphone : port {first} pris, page servie sur le port {port}"));
            let mut config = state.config.lock_ok();
            config.settings.phone_port = port;
            let _ = state.save(&config);
            res = Ok(server);
        }
    }
    match res {
        Ok(server) => {
            *state.phone.lock_ok() = Some(server);
            state.set_warnings(WARN_PHONE, vec![]);
        }
        Err(e) => state.set_warnings(WARN_PHONE, vec![e]),
    }
}

/// Volume visé sur le haut-parleur du téléphone, en LUFS. Celui des réglages
/// est fait pour passer sous une voix dans Discord : bien trop bas ici.
const PHONE_LUFS: f32 = -16.0;

/// Son à jouer sur le téléphone : le fichier d'origine, ou un WAV quand il y a
/// une découpe ou des effets, pour entendre la même chose que sur le PC.
fn phone_sound(app: &AppHandle, id: &str) -> Result<phone::Reply, String> {
    let sound = find_sound(&app.state::<AppState>(), id)?;
    if sound.segment_key().is_none() {
        let file = fs::File::open(&sound.path).map_err(|e| format!("fichier du son introuvable ({e})"))?;
        return Ok(phone::Reply::File(file));
    }
    Ok(phone::Reply::Wav(cuts::phone_wav(&sound)?))
}

/// Durée au plus d'une écoute dans l'éditeur du téléphone : au-delà, le WAV
/// met trop longtemps à arriver. Toucher plus loin dans l'onde écoute la suite.
const PHONE_PREVIEW_MS: u64 = 30_000;

/// Éditeur du téléphone : le son avec des réglages pas encore enregistrés,
/// joué une fois (pas de boucle). Le volume est réglé par le téléphone.
fn phone_preview(app: &AppHandle, id: &str, set: phone::SoundSet) -> Result<phone::Reply, String> {
    let mut sound = find_sound(&app.state::<AppState>(), id)?;
    let total = sound.analysis.map_or(u64::MAX, |a| a.duration_ms);
    let end = set.end_ms.unwrap_or(total).min(total).min(set.start_ms.saturating_add(PHONE_PREVIEW_MS));
    set_passage(&mut sound, set.start_ms, Some(end), set.cuts, set.fx);
    sound.looping = false;
    sound.background = false;
    Ok(phone::Reply::Wav(cuts::phone_wav(&sound)?))
}

fn phone_image(app: &AppHandle, id: &str) -> Result<phone::Reply, String> {
    let path = find_sound(&app.state::<AppState>(), id)?.image_still.ok_or("ce son n'a pas d'image")?;
    let file = fs::File::open(&path).map_err(|e| format!("image introuvable ({e})"))?;
    Ok(phone::Reply::File(file))
}

/// Change dès que ce que `phone_sound` renvoie change : le téléphone sait
/// alors qu'il doit reprendre le son.
fn phone_sound_version(sound: &Sound) -> String {
    let key = serde_json::json!([sound.path, sound.segment_key(), sound.looping || sound.background]);
    share::key_of(key.to_string().as_bytes())
}

fn phone_request(app: &AppHandle, req: phone::Request) -> Result<serde_json::Value, String> {
    let state = app.state::<AppState>();
    match req {
        phone::Request::State => {
            let config = state.config.lock_ok();
            let sounds: Vec<_> = config
                .sounds
                .iter()
                .map(|s| {
                    // Lecture sur le téléphone : mêmes réglages que sur le PC.
                    let gain = if config.settings.normalize { s.normalize_gain(PHONE_LUFS) } else { 1.0 };
                    let level = if s.background { mixer::BACKGROUND_LEVEL } else { 1.0 };
                    serde_json::json!({
                        "id": s.id, "name": s.name, "emoji": s.emoji, "color": s.color,
                        "category": s.category, "favorite": s.favorite,
                        // Le nom du fichier change avec l'image.
                        "img": s.image_still.as_ref().and_then(|p| p.file_stem()).map(|n| n.to_string_lossy()),
                        "v": phone_sound_version(s), "gain": gain * s.volume * level,
                        "loop": s.looping || s.background, "keep": s.keep_playing || s.background,
                        "ms": s.play_duration_ms(),
                    })
                })
                .collect();
            let stop_previous = config.settings.stop_previous;
            let tabs = config.categories.clone();
            let tab_styles = config.tab_styles.clone();
            let playing = state.playing_ids.lock_ok().clone();
            let now: Vec<_> = state
                .playing_now
                .lock_ok()
                .iter()
                .map(|p| serde_json::json!({ "id": p.id, "at": p.elapsed_ms, "ms": p.duration_ms, "loop": p.looping }))
                .collect();
            let in_room = !config.settings.room_code.trim().is_empty();
            let giphy = config.settings.giphy_key.as_deref().is_some_and(|k| !k.trim().is_empty());
            drop(config);
            let room = state.extras.room.status();
            let clips: Vec<_> = clip::phone_clips(&state)
                .into_iter()
                .map(|v| {
                    serde_json::json!({
                        "id": v.id, "v": v.version, "title": v.clip.title, "style": v.clip.style,
                        "kept": v.kept, "from": v.clip.from, "photo": v.clip.kind == "image",
                    })
                })
                .collect();
            Ok(serde_json::json!({
                "version": app.package_info().version.to_string(),
                "sounds": sounds, "tabs": tabs, "tab_styles": tab_styles, "playing": playing, "now": now, "stop_previous": stop_previous,
                "clips": clips, "in_room": in_room, "giphy": giphy, "room": room,
            }))
        }
        phone::Request::Play(id) => {
            let sound = find_sound(&state, &id)?;
            // Comme sur le PC : chez le pote choisi dans le salon, sinon ici.
            extras::play_or_send(app, sound);
            Ok(serde_json::json!({ "ok": true }))
        }
        phone::Request::Target(target) => {
            state.extras.room.set_target(target);
            let status = state.extras.room.status();
            let _ = app.emit("room", &status);
            Ok(serde_json::json!({ "room": status }))
        }
        phone::Request::Gifs(q) => {
            let key = giphy_key(&state).ok_or("ajoute ta clé GIPHY dans les réglages de la soundboard (sur le PC)")?;
            let res = tauri::async_runtime::block_on(giphy::search(q.trim(), &key, 18))?;
            Ok(serde_json::json!({ "gifs": res }))
        }
        phone::Request::Videos(mut q, start) => {
            // Lien Spotify : on cherche le morceau par son titre et son artiste.
            if spotify::is_spotify(&q) {
                q = tauri::async_runtime::block_on(spotify::track_query(&q))?;
            }
            let res = tauri::async_runtime::block_on(clip::clip_search_videos(app.clone(), q, Some(start)))?;
            Ok(serde_json::json!({ "videos": res }))
        }
        phone::Request::ClipGif(url) => {
            let pick = tauri::async_runtime::block_on(clip::clip_from_gif(app.clone(), url))?;
            Ok(serde_json::to_value(pick).map_err(|e| e.to_string())?)
        }
        phone::Request::ClipLink(url, start) => {
            let pick = tauri::async_runtime::block_on(clip::clip_from_link(app.clone(), url, start, None))?;
            Ok(serde_json::to_value(pick).map_err(|e| e.to_string())?)
        }
        phone::Request::ClipUpload { ext, file } => {
            let pick = clip::from_upload(app, &ext, &file);
            let _ = fs::remove_file(&file);
            let pick = pick?;
            Ok(serde_json::to_value(pick).map_err(|e| e.to_string())?)
        }
        phone::Request::ClipSend { media, title, to, start, end, sound } => {
            tauri::async_runtime::block_on(clip::send_clip(app.clone(), media, sound, title, to, start, end, None, None, None))?;
            Ok(serde_json::json!({ "ok": true }))
        }
        phone::Request::ClipResend { id, title, to } => {
            let r = clip::phone_clip(&state, &id)?.clip;
            let send = clip::send_clip(app.clone(), r.path, r.sound_id, title, to, r.start_s, r.end_s, r.volume, Some(r.style), Some(r.cuts));
            tauri::async_runtime::block_on(send)?;
            Ok(serde_json::json!({ "ok": true }))
        }
        phone::Request::SoundAdd { uid, ext, name, emoji, category, file } => {
            let res = phone_add_sound(app, &uid, &ext, name, emoji, category, &file);
            let _ = fs::remove_file(&file);
            res
        }
        phone::Request::SoundLink { uid, url, name, category } => phone_add_link(app, &uid, &url, name, category),
        phone::Request::SoundEdit { id, name, emoji, category, set } => {
            {
                let mut config = state.config.lock_ok();
                let sound = config.sounds.iter_mut().find(|s| s.id == id).ok_or("son introuvable")?;
                if let Some(name) = name.map(|n| n.trim().chars().take(80).collect::<String>()).filter(|n| !n.is_empty()) {
                    sound.name = name;
                }
                if emoji.is_some() {
                    sound.emoji = clean_emoji(emoji);
                }
                if category.is_some() {
                    sound.category = clean_category(category);
                }
                if let Some(set) = set {
                    if set.volume.is_finite() {
                        sound.volume = set.volume.clamp(0.0, 2.0);
                    }
                    set_passage(sound, set.start_ms, set.end_ms, set.cuts, set.fx);
                }
                state.save(&config)?;
            }
            measure_segments(app.clone());
            let _ = app.emit("snapshot", state.snapshot());
            Ok(serde_json::json!({ "ok": true }))
        }
        phone::Request::SoundInfo(id) => {
            let peaks = tauri::async_runtime::block_on(get_waveform(app.clone(), id.clone()))?;
            let s = find_sound(&state, &id)?;
            let gain = if state.config.lock_ok().settings.normalize { s.normalize_gain(PHONE_LUFS) } else { 1.0 };
            // Deux décimales suffisent à dessiner, et la réponse est deux fois plus courte.
            let peaks: Vec<f64> = peaks.iter().map(|p| (*p as f64 * 100.0).round() / 100.0).collect();
            Ok(serde_json::json!({
                "duration_ms": s.analysis.map(|a| a.duration_ms), "start_ms": s.start_ms, "end_ms": s.end_ms,
                "cuts": s.cuts, "volume": s.volume, "fx": s.fx, "gain": gain, "peaks": peaks,
            }))
        }
        phone::Request::SoundRemove(id) => {
            // Seulement un son venu du téléphone : l'appli ne peut pas vider la soundboard.
            let from_phone = state.config.lock_ok().sounds.iter().any(|s| s.id == id && s.phone_uid.is_some());
            if from_phone {
                let snapshot = remove_sounds_now(app, &[id])?;
                let _ = app.emit("snapshot", snapshot);
            }
            Ok(serde_json::json!({ "ok": true }))
        }
        phone::Request::FreesoundKey => {
            let key = state.config.lock_ok().settings.freesound_key.clone().map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
            Ok(serde_json::json!({ "key": key }))
        }
        // Traités avant d'arriver ici (phone.rs, `apply_phone`).
        phone::Request::Icon
        | phone::Request::Font
        | phone::Request::Manifest
        | phone::Request::Sound(_)
        | phone::Request::SoundPreview(..)
        | phone::Request::ClipMedia(..)
        | phone::Request::Image(_)
        | phone::Request::Clip(_)
        | phone::Request::ClipImage(_) => Err("introuvable".into()),
        phone::Request::Stop => {
            state.audio.stop_all();
            clip::close(app);
            extras::stop_sent(app);
            Ok(serde_json::json!({ "ok": true }))
        }
        phone::Request::Random(category) => {
            let sound = pick_random(&state, category.as_deref()).ok_or("aucun son")?;
            let id = sound.id.clone();
            // Comme « Jouer » : chez le pote choisi dans le salon, sinon ici.
            extras::play_or_send(app, sound);
            Ok(serde_json::json!({ "id": id }))
        }
    }
}
/// Son déjà sur le PC pour cet ajout du téléphone : le même envoi (numéro
/// `uid`), ou le même fichier (empreinte `key`). Vrai en second : un doublon.
fn phone_match(sounds: &[Sound], uid: &str, key: Option<&str>) -> Option<(String, bool)> {
    if let Some(s) = sounds.iter().find(|s| s.phone_uid.as_deref() == Some(uid)) {
        return Some((s.id.clone(), false));
    }
    let key = key?;
    sounds.iter().find(|s| s.pack_key.as_deref() == Some(key)).map(|s| (s.id.clone(), true))
}

fn phone_added(id: String, duplicate: bool) -> serde_json::Value {
    serde_json::json!({ "id": id, "duplicate": duplicate })
}

/// Son ajouté dans l'appli du téléphone, envoyé dès que le PC répond.
fn phone_add_sound(
    app: &AppHandle,
    uid: &str,
    ext: &str,
    name: String,
    emoji: Option<String>,
    category: Option<String>,
    file: &Path,
) -> Result<serde_json::Value, String> {
    let state = app.state::<AppState>();
    if let Some((id, dup)) = phone_match(&state.config.lock_ok().sounds, uid, None) {
        return Ok(phone_added(id, dup));
    }
    let data = fs::read(file).map_err(|e| format!("fichier mal reçu ({e})"))?;
    if data.is_empty() {
        return Err("fichier vide".into());
    }
    let key = share::key_of(&data);
    if let Some((id, dup)) = phone_match(&state.config.lock_ok().sounds, uid, Some(&key)) {
        return Ok(phone_added(id, dup));
    }
    let name = Some(name.trim().chars().take(80).collect::<String>()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Son".into());
    let index = state.config.lock_ok().sounds.len();
    let mut sound = store_sound(&data, ext, name, &state.sounds_dir, index)
        .map_err(|_| "le PC n'arrive pas à lire ce son (format non pris en charge)".to_string())?;
    sound.emoji = clean_emoji(emoji);
    sound.category = clean_category(category);
    sound.phone_uid = Some(uid.to_string());
    let id = {
        let mut config = state.config.lock_ok();
        // Le même envoi, reçu deux fois en même temps : un seul son.
        if let Some((id, dup)) = phone_match(&config.sounds, uid, Some(&key)) {
            drop(config);
            let _ = fs::remove_file(&sound.path);
            return Ok(phone_added(id, dup));
        }
        let id = sound.id.clone();
        config.sounds.push(sound);
        state.save(&config)?;
        id
    };
    measure_segments(app.clone());
    let _ = app.emit("snapshot", state.snapshot());
    Ok(phone_added(id, false))
}

/// Lien collé ou partagé sur le téléphone : le PC en tire le son (yt-dlp).
fn phone_add_link(
    app: &AppHandle,
    uid: &str,
    url: &str,
    name: Option<String>,
    category: Option<String>,
) -> Result<serde_json::Value, String> {
    let state = app.state::<AppState>();
    if let Some((id, dup)) = phone_match(&state.config.lock_ok().sounds, uid, None) {
        return Ok(phone_added(id, dup));
    }
    let added = tauri::async_runtime::block_on(add_from_youtube(app.clone(), url.to_string()))?;
    {
        let mut config = state.config.lock_ok();
        if let Some(sound) = config.sounds.iter_mut().find(|s| s.id == added.id) {
            sound.phone_uid = Some(uid.to_string());
            sound.category = clean_category(category);
            if let Some(name) = name.map(|n| n.trim().chars().take(80).collect::<String>()).filter(|n| !n.is_empty()) {
                sound.name = name;
            }
        }
        state.save(&config)?;
    }
    let _ = app.emit("snapshot", state.snapshot());
    Ok(phone_added(added.id, false))
}

const MINIMIZED_ARG: &str = "--minimized";

/// Verrou qui survit à un plantage. Si un fil plante en tenant un verrou,
/// Rust le marque « empoisonné » et tous les `lock().unwrap()` suivants
/// plantaient à leur tour : une seule erreur pouvait bloquer les sons, les
/// raccourcis et les réglages jusqu'au redémarrage. On reprend la donnée
/// telle qu'elle est et l'appli continue.
/// Lance `f` en attrapant un plantage (`None` s'il a planté) : un fil de
/// fond qui plante une fois continue son travail au lieu de s'arrêter pour
/// toute la session.
pub(crate) fn survive<T>(f: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

pub(crate) trait LockExt<T: ?Sized> {
    fn lock_ok(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T: ?Sized> LockExt<T> for Mutex<T> {
    fn lock_ok(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn find_sound(state: &AppState, id: &str) -> Result<Sound, String> {
    state
        .config
        .lock_ok()
        .sounds
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .ok_or_else(|| "son introuvable".into())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Compte une lecture pour les statistiques (pas quand le clic arrête le son).
fn note_play(state: &AppState, sound: &Sound) {
    if state.playing_ids.lock_ok().contains(&sound.id) {
        return;
    }
    let mut config = state.config.lock_ok();
    if let Some(s) = config.sounds.iter_mut().find(|s| s.id == sound.id) {
        s.plays += 1;
        s.played_ms += sound.play_duration_ms().unwrap_or(0);
        s.last_played = now_secs();
        // Pas d'écriture du fichier ici : elle retarderait le son. Le
        // compteur part sur le disque quelques secondes plus tard.
        state.plays_dirty.store(true, Ordering::Release);
    }
}

fn play_request(state: &AppState, sound: &Sound) -> PlayRequest {
    let (normalize, target) = {
        let config = state.config.lock_ok();
        (config.settings.normalize, config.settings.loudness_target)
    };
    let gain = if normalize { sound.normalize_gain(target) } else { 1.0 };
    PlayRequest {
        id: sound.id.clone(),
        path: sound.path.clone(),
        gain,
        volume: sound.volume,
        target_lufs: target,
        start_ms: sound.start_ms,
        end_ms: sound.end_ms,
        cuts: sound.cuts.clone(),
        duration_ms: sound.play_duration_ms(),
        // Une musique de fond tourne en boucle et n'est jamais coupée.
        looping: sound.looping || sound.background,
        keep_playing: sound.keep_playing || sound.background,
        fx: sound.fx,
        end_fade_ms: 0,
        background: sound.background,
    }
}

/// Fenêtre cachée (barre des tâches) : on demande à WebView2 de rendre le
/// plus de mémoire possible ; elle reprend son niveau normal à l'affichage.
/// Réglage officiel de Microsoft (`MemoryUsageTargetLevel`), sans effet sur
/// les sons, les raccourcis ni le micro, qui tournent hors de la page.
#[cfg(windows)]
fn webview_low_memory(window: &tauri::WebviewWindow, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows::core::Interface;
    let _ = window.with_webview(move |wv| unsafe {
        let controller = wv.controller();
        // Cacher la fenêtre ne prévient pas WebView2 : la page continuait de
        // se dessiner (animations, barre de lecture) derrière une fenêtre
        // invisible. Page « cachée » = plus de dessin, minuteries ralenties.
        let _ = controller.SetIsVisible(!low);
        let Ok(core) = controller.CoreWebView2() else { return };
        let Ok(core) = core.cast::<ICoreWebView2_19>() else { return };
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        let _ = core.SetMemoryUsageTargetLevel(level);
    });
}
#[cfg(not(windows))]
fn webview_low_memory(_window: &tauri::WebviewWindow, _low: bool) {}

/// Pas de boîte d'erreur de Windows (« Image incorrecte », DLL manquante…)
/// quand un outil lancé par l'appli (ffmpeg, yt-dlp) ne démarre pas : l'appli
/// voit l'échec et fait sans. Les programmes lancés héritent de ce réglage.
#[cfg(windows)]
fn quiet_error_boxes() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetErrorMode(mode: u32) -> u32;
    }
    const SEM_FAILCRITICALERRORS: u32 = 0x0001;
    const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;
    // SAFETY: simple réglage du processus courant.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
}
#[cfg(not(windows))]
fn quiet_error_boxes() {}

/// « Une seule à la fois » : levé tant que la valeur vit. Redescend aussi si le
/// travail plante, sinon « déjà en cours » resterait jusqu'au redémarrage.
pub(crate) struct Busy<'a>(&'a AtomicBool);

impl<'a> Busy<'a> {
    pub(crate) fn take(flag: &'a AtomicBool) -> Option<Self> {
        (!flag.swap(true, Ordering::SeqCst)).then_some(Self(flag))
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        reveal(&window);
        return;
    }
    // Lancé avec Windows, la fenêtre n'a pas encore été créée : on la crée
    // maintenant. Sur un fil à part : WebView2 se bloque si on la crée
    // depuis un clic sur l'icône ou un menu (fil principal).
    static CREATING: AtomicBool = AtomicBool::new(false);
    if CREATING.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        match create_main_window(&app) {
            Ok(window) => reveal(&window),
            Err(e) => journal::write(&format!("Fenêtre : {e}")),
        }
        CREATING.store(false, Ordering::Release);
    });
}

fn reveal(window: &tauri::WebviewWindow) {
    SHOWN.fetch_add(1, Ordering::SeqCst);
    webview_low_memory(window, false);
    let _ = window.show();
    let _ = window.unminimize();
    winpos::after_show(window);
    let _ = window.set_focus();
}

const MAIN_WINDOW: &str = "main";

/// Fenêtre cachée près de l'horloge depuis 30 min : on la ferme pour de bon,
/// et WebView2 rend toute sa mémoire (cachée, elle en gardait encore
/// plusieurs dizaines de Mo). Elle se recrée au prochain clic, comme après
/// un lancement avec Windows ; l'onglet, le tri et l'affichage sont gardés.
const RELEASE_HIDDEN_AFTER: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// Augmente à chaque affichage : une fenêtre rouverte entre-temps reste.
static SHOWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn release_window_later(app: &AppHandle) {
    let shown = SHOWN.load(Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(RELEASE_HIDDEN_AFTER);
        if SHOWN.load(Ordering::SeqCst) != shown {
            return;
        }
        if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
            if !w.is_visible().unwrap_or(true) {
                let _ = w.destroy();
            }
        }
    });
}

/// La fenêtre principale (décrite dans tauri.conf.json, qui ne la crée pas
/// d'office). Lancée avec Windows, l'app reste près de l'horloge sans
/// charger la page : WebView2 (plusieurs processus, 100 Mo et plus) ne
/// démarre qu'à la première ouverture. Les sons, raccourcis, le micro et le
/// salon tournent sans elle.
fn create_main_window(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == MAIN_WINDOW)
        .cloned()
        .ok_or_else(|| tauri::Error::WindowNotFound)?;
    let window = tauri::WebviewWindowBuilder::from_config(app, &config)?.build()?;
    winpos::restore(&window);
    Ok(window)
}

fn apply_autostart(app: &AppHandle, enabled: bool) {
    let autolaunch = app.autolaunch();
    let res = if enabled {
        autolaunch.enable()
    } else if autolaunch.is_enabled().unwrap_or(false) {
        autolaunch.disable()
    } else {
        Ok(())
    };
    let warnings = res.err().map(|e| vec![e.to_string()]).unwrap_or_default();
    app.state::<AppState>().set_warnings(WARN_STARTUP, warnings);
    if let Some(item) = app.try_state::<TrayAutostart>() {
        let _ = item.0.set_checked(enabled);
    }
}

/// Au lancement. Coupée par toi dans le Gestionnaire des tâches (onglet
/// « Applications de démarrage ») : l'app suit ce choix. Avant, elle se
/// réactivait en douce au lancement suivant.
fn sync_autostart(app: &AppHandle, enabled: bool) {
    if enabled && startup_turned_off_in_windows(app) {
        let state = app.state::<AppState>();
        let mut config = state.config.lock_ok();
        config.settings.launch_at_startup = false;
        let _ = state.save(&config);
        drop(config);
        if let Some(item) = app.try_state::<TrayAutostart>() {
            let _ = item.0.set_checked(false);
        }
        return;
    }
    apply_autostart(app, enabled);
}

#[cfg(windows)]
fn startup_turned_off_in_windows(app: &AppHandle) -> bool {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    windows_registry::CURRENT_USER
        .open(KEY)
        .and_then(|k| k.get_value(&app.package_info().name))
        .is_ok_and(|v| approval_says_off(&v))
}
#[cfg(not(windows))]
fn startup_turned_off_in_windows(_app: &AppHandle) -> bool {
    false
}

/// Valeur de Windows pour une app de démarrage : 12 octets, les 8 derniers
/// sont la date à laquelle tu l'as désactivée (zéro si elle est active).
#[cfg_attr(not(windows), allow(dead_code))]
fn approval_says_off(value: &[u8]) -> bool {
    value.len() >= 8 && value[value.len() - 8..].iter().any(|&b| b != 0)
}

/// Lancer avec Windows, depuis le menu de l'icône près de l'horloge.
fn toggle_autostart(app: &AppHandle) {
    let state = app.state::<AppState>();
    let enabled = {
        let mut config = state.config.lock_ok();
        config.settings.launch_at_startup = !config.settings.launch_at_startup;
        let _ = state.save(&config);
        config.settings.launch_at_startup
    };
    apply_autostart(app, enabled);
    let _ = app.emit("snapshot", state.snapshot());
}

/// Case « Lancer avec Windows » du menu de l'icône.
struct TrayAutostart(CheckMenuItem<tauri::Wry>);

/// Mesure en arrière-plan le volume des passages découpés ou avec effets,
/// pour que l'égalisation porte sur ce qui est vraiment joué.
fn measure_segments(app: AppHandle) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::AcqRel) {
        // Une mesure tourne déjà : elle reprendra la liste en finissant.
        PENDING.store(true, Ordering::Release);
        return;
    }
    static PENDING: AtomicBool = AtomicBool::new(false);
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        loop {
            PENDING.store(false, Ordering::Release);
            let todo: Vec<(String, PathBuf, config::SegmentKey, Vec<cuts::Cut>)> = state
                .config
                
                .lock_ok()
                .sounds
                .iter()
                .filter(|s| s.needs_segment())
                .filter_map(|s| Some((s.id.clone(), s.path.clone(), s.segment_key()?, s.cuts.clone())))
                .collect();
            for (id, path, key, cuts) in todo {
                let Ok(analysis) = analysis::analyze_segment(&path, &key, &cuts) else { continue };
                let mut config = state.config.lock_ok();
                // La découpe a pu changer pendant la mesure.
                if let Some(s) = config.sounds.iter_mut().find(|s| s.id == id && s.segment_key() == Some(key)) {
                    s.segment = Some(config::SegmentLevel { key, analysis });
                    let _ = state.save(&config);
                }
            }
            if !PENDING.load(Ordering::Acquire) {
                break;
            }
        }
        RUNNING.store(false, Ordering::Release);
        // Une demande arrivée juste entre la dernière vérification et la
        // ligne du dessus aurait été perdue : on la reprend.
        if PENDING.swap(false, Ordering::AcqRel) {
            measure_segments(app.clone());
        }
    });
}

/// Tourne au lancement, une fois l'audio ouvert, sur le fil de démarrage :
/// un seul son décodé à la fois, et chaque mesure est enregistrée tout de
/// suite. Fermer l'appli en cours de route ne fait donc pas tout recommencer
/// au lancement suivant, et un fichier illisible n'est plus relu à chaque
/// démarrage.
fn analyze_missing(app: &AppHandle) {
    let state = app.state::<AppState>();
    let todo: Vec<(String, PathBuf)> = state
        .config
        .lock_ok()
        .sounds
        .iter()
        .filter(|s| s.analysis.is_none_or(|a| a.loudness <= 0.0 || a.lufs >= 0.0 || !a.mono_fold))
        .map(|s| (s.id.clone(), s.path.clone()))
        .collect();
    if todo.is_empty() {
        return;
    }
    for (id, path) in todo {
        let result = analysis::analyze(&path);
        let mut config = state.config.lock_ok();
        // Fichier remplacé pendant la mesure : celle-ci ne vaut plus.
        let Some(s) = config.sounds.iter_mut().find(|s| s.id == id && s.path == path) else { continue };
        match result {
            Ok(a) => s.analysis = Some(a),
            // Fichier présent mais illisible : on garde l'ancienne mesure
            // sans la redemander à chaque lancement.
            Err(_) if path.exists() => match s.analysis.as_mut() {
                Some(a) => a.mono_fold = true,
                None => continue,
            },
            Err(_) => continue,
        }
        let _ = state.save(&config);
    }
    let _ = app.emit("state-changed", ());
}

fn apply_audio(state: &AppState, settings: Settings) {
    let warnings = match state.audio.configure(settings) {
        Ok(()) => vec![],
        Err(e) => e.lines().map(String::from).collect(),
    };
    state.set_warnings(WARN_AUDIO, warnings);
}

/// Ce qui compte pour l'audio : le périphérique réellement utilisé pour le
/// casque, le câble et le micro, et s'il est branché.
fn audio_route(settings: &Settings, d: &DeviceList) -> [Option<String>; 3] {
    let pick = |chosen: &Option<String>, default: &Option<String>, list: &[String]| {
        match chosen {
            Some(name) => list.contains(name).then(|| name.clone()),
            None => default.clone(),
        }
    };
    [
        pick(&settings.monitor_device, &d.default_output, &d.outputs),
        settings.virtual_device.as_ref().filter(|n| d.outputs.contains(n)).cloned(),
        pick(&settings.mic_device, &d.default_input, &d.inputs),
    ]
}

/// Surveille les casques et micros : quand l'un est débranché, rebranché ou
/// que Windows change le périphérique par défaut, l'audio se reconnecte seul.
fn watch_devices(app: AppHandle) {
    let app2 = app.clone();
    let check = move || {
        let state = app.state::<AppState>();
        // Au passage : les compteurs de lecture en attente partent sur le disque.
        state.flush_plays();
        let devices = audio::list_devices();
        let before = state.devices.lock_ok().clone();
        if devices == before {
            return;
        }
        let settings = state.config.lock_ok().settings.clone();
        let changed = audio_route(&settings, &devices) != audio_route(&settings, &before);
        *state.devices.lock_ok() = devices;
        if changed {
            apply_audio(&state, settings);
        }
        let _ = app.emit("snapshot", state.snapshot());
    };
    devwatch::start();
    std::thread::spawn(move || loop {
        // Windows prévient tout de suite d'un branchement ; sinon, une
        // vérification toutes les 3 s.
        if devwatch::wait(std::time::Duration::from_secs(3)) {
            // Plusieurs avis arrivent d'un coup, et le pilote a besoin d'un
            // instant avant de pouvoir s'ouvrir.
            std::thread::sleep(std::time::Duration::from_millis(400));
            devwatch::wait(std::time::Duration::ZERO);
        }
        // Un plantage une fois (pilote audio capricieux…) n'arrête pas la
        // surveillance pour de bon : le casque rebranché revenait plus.
        let _ = survive(&check);
        let _ = survive(|| watch_elevated_game(&app2));
    });
}

/// Option « Dans un jeu, laisser les touches au jeu » : retire les
/// raccourcis Windows quand un jeu passe devant, et les remet quand il s'en
/// va. Ne regarde que si l'option est allumée.
fn watch_game_keys(app: AppHandle) {
    std::thread::spawn(move || {
        let mut was = false;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let now = keyhook::silenced_by_game();
            if now != was {
                was = now;
                let _ = survive(|| register_hotkeys(&app));
            }
        }
    });
}

/// Un jeu en administrateur au premier plan : Windows y bloque les
/// raccourcis de la soundboard (voir `elevated`). Signalé une fois par jeu.
fn watch_elevated_game(app: &AppHandle) {
    let state = app.state::<AppState>();
    // Avec « laisser les touches au jeu », les raccourcis s'y taisent exprès.
    if state.hotkeys.lock_ok().is_empty() || elevated::self_elevated() || state.config.lock_ok().settings.keys_free_in_games {
        return;
    }
    let Some(game) = elevated::foreground_elevated_game() else { return };
    let names = {
        let mut seen = state.elevated_games.lock_ok();
        if seen.contains(&game) {
            return;
        }
        seen.push(game);
        seen.iter().map(|g| format!("« {g} »")).collect::<Vec<_>>().join(", ")
    };
    let verb = if names.contains(", ") { "tournent" } else { "tourne" };
    state.set_warnings(
        WARN_GAME,
        vec![format!("{names} {verb} en administrateur : Windows y bloque tes raccourcis. Relance la soundboard en administrateur pour qu'ils y marchent.")],
    );
    let _ = app.emit("snapshot", state.snapshot());
}

/// Relance la soundboard en administrateur, puis ferme celle-ci.
#[tauri::command]
fn relaunch_as_admin(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.flush_plays();
    elevated::relaunch_as_admin()?;
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        winpos::save(&w);
    }
    app.exit(0);
    Ok(())
}

/// Sons à garder prêts en mémoire : ceux qui ont un raccourci, puis les
/// favoris les plus joués. Leur premier lancement part aussi vite que les
/// suivants, effets compris (voir `ready`).
fn prepare_sounds(state: &AppState, config: &Config) {
    const MAX: usize = 48;
    let mut picked: Vec<&Sound> = config.sounds.iter().filter(|s| s.hotkey.is_some() || s.favorite).collect();
    picked.sort_by_key(|s| (s.hotkey.is_none(), std::cmp::Reverse(s.plays)));
    let requests = picked.into_iter().take(MAX).map(|s| play_request(state, s)).collect();
    state.audio.prepare(requests);
}

fn register_hotkeys(app: &AppHandle) {
    // Appelé de plusieurs fils (réglages, surveillance des jeux…) : un à la fois.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock_ok();
    let state = app.state::<AppState>();
    let config = state.config.lock_ok().clone();
    prepare_sounds(&state, &config);
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    let mut entries: Vec<(String, HotkeyAction, String)> = config
        .sounds
        .iter()
        .filter_map(|s| {
            s.hotkey
                .clone()
                .map(|h| (h, HotkeyAction::Play(s.id.clone()), s.name.clone()))
        })
        .collect();
    for (hotkey, action, label) in [
        (&config.settings.stop_hotkey, HotkeyAction::StopAll, "Tout arrêter"),
        (&config.settings.mute_hotkey, HotkeyAction::ToggleMute, "Couper le micro"),
        (&config.settings.random_hotkey, HotkeyAction::Random, "Son au hasard"),
        (&config.settings.replay_hotkey, HotkeyAction::Replay, "Rejouer 30 s"),
        (&config.settings.bleep_hotkey, HotkeyAction::Bleep(None), "Bip de censure"),
    ] {
        if let Some(h) = hotkey.clone().filter(|h| !h.is_empty()) {
            entries.push((h, action, label.into()));
        }
    }
    if state.share_active.load(Ordering::Relaxed) {
        if let Some(h) = config.settings.app_share_hotkey.clone().filter(|h| !h.is_empty()) {
            entries.push((h, HotkeyAction::StopShare, "Couper le partage".into()));
        }
    }

    // Un jeu devant et l'option allumée : pas de raccourci Windows, qui
    // garderait la touche pour lui. `watch_game_keys` les remet après le jeu.
    keyhook::set_free_in_games(config.settings.keys_free_in_games);
    let in_game = keyhook::silenced_by_game();
    let mut map = HashMap::new();
    let mut bindings = Vec::new();
    let mut errors = Vec::new();
    for (hotkey, action, label) in entries {
        let shortcut = match Shortcut::from_str(&hotkey) {
            Ok(s) => s,
            Err(_) => {
                errors.push(format!("« {hotkey} » ({label}) n'est pas reconnu"));
                continue;
            }
        };
        if map.contains_key(&shortcut.id()) {
            errors.push(format!("« {hotkey} » ({label}) est utilisé deux fois"));
            continue;
        }
        let registered = if in_game { Ok(()) } else { gs.register(shortcut) };
        match registered {
            Ok(()) => {
                let binding = keyhook::binding(&shortcut);
                let action = match action {
                    HotkeyAction::Bleep(_) => HotkeyAction::Bleep(binding.map(|b| b.vk)),
                    other => other,
                };
                map.insert(shortcut.id(), action);
                bindings.extend(binding);
            }
            Err(e) => errors.push(format!("« {hotkey} » ({label}) indisponible : {e}")),
        }
    }
    *state.hotkeys.lock_ok() = map;
    keyhook::set_bindings(bindings);
    state.set_warnings(WARN_HOTKEY, errors);
}

/// Appelé par les deux voies (raccourci Windows et crochet clavier en jeu).
fn on_hotkey(app: &AppHandle, id: u32) {
    let state = app.state::<AppState>();
    let action = state.hotkeys.lock_ok().get(&id).cloned();
    match action {
        Some(HotkeyAction::Play(id)) => {
            let sound = state
                .config
                
                .lock_ok()
                .sounds
                .iter()
                .find(|s| s.id == id)
                .cloned();
            if let Some(sound) = sound {
                extras::play_or_send(app, sound);
            }
        }
        Some(HotkeyAction::StopAll) => {
            state.audio.stop_all();
            clip::close(app);
            extras::stop_sent(app);
            let _ = app.emit("stopped", ());
        }
        Some(HotkeyAction::ToggleMute) => {
            let muted = !state.mic_muted.load(Ordering::Relaxed);
            set_muted(app, muted);
        }
        Some(HotkeyAction::Random) => {
            if let Some(sound) = pick_random(&state, None) {
                extras::play_or_send(app, sound);
            }
        }
        Some(HotkeyAction::Replay) => extras::replay_from_hotkey(app),
        Some(HotkeyAction::Bleep(vk)) => bleep_while_held(app, vk),
        Some(HotkeyAction::StopShare) => share_stop_now(app),
        None => {}
    }
}

/// Bip de censure tant que la touche est tenue (15 s au plus). Sans
/// moyen de savoir quand elle est relâchée, un bip court.
fn bleep_while_held(app: &AppHandle, vk: Option<u32>) {
    static HELD: AtomicBool = AtomicBool::new(false);
    if HELD.swap(true, Ordering::SeqCst) {
        return;
    }
    let state = app.state::<AppState>();
    state.audio.bleep(true);
    let audio = state.audio.clone();
    std::thread::spawn(move || {
        use std::time::{Duration, Instant};
        let started = Instant::now();
        match vk.filter(|_| cfg!(windows)) {
            // Windows note la touche enfoncée juste après le crochet clavier
            // qui nous a prévenus : on ne regarde pas avant 200 ms (sinon un
            // bip de 15 ms au lieu de « tant que la touche est tenue »).
            Some(vk) => loop {
                std::thread::sleep(Duration::from_millis(15));
                let held_for = started.elapsed();
                if held_for >= Duration::from_secs(15) || (held_for >= Duration::from_millis(200) && !keyhook::is_down(vk)) {
                    break;
                }
            },
            None => std::thread::sleep(Duration::from_millis(700)),
        }
        // Ta voix met un peu de temps à traverser l'antibruit : le bip
        // couvre aussi la fin du mot dit juste avant de lâcher la touche.
        std::thread::sleep(Duration::from_millis(150));
        audio.bleep(false);
        HELD.store(false, Ordering::SeqCst);
    });
}

fn set_muted(app: &AppHandle, muted: bool) {
    let state = app.state::<AppState>();
    state.mic_muted.store(muted, Ordering::Relaxed);
    state.audio.set_mic_muted(muted);
    let _ = app.emit("mic-muted", muted);
    // Le menu de l'icône près de l'horloge suit, d'où que vienne le changement.
    if let Some(item) = app.try_state::<TrayMic>() {
        let _ = item.0.set_checked(muted);
    }
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(if muted { "Soundboard · micro coupé" } else { "Soundboard" }));
    }
}

/// Case « Micro coupé » du menu de l'icône, cochée selon l'état du micro.
struct TrayMic(CheckMenuItem<tauri::Wry>);

/// Tire un son au hasard (dans une catégorie si on en donne une).
fn pick_random(state: &AppState, category: Option<&str>) -> Option<Sound> {
    pick_random_where(state, |s| category.is_none() || s.category.as_deref() == category)
}

fn pick_random_where(state: &AppState, keep: impl Fn(&Sound) -> bool) -> Option<Sound> {
    let config = state.config.lock_ok();
    let mut last = state.last_random.lock_ok();
    let pool: Vec<&Sound> = config.sounds.iter().filter(|s| keep(s)).collect();
    let candidates: Vec<&Sound> = if pool.len() > 1 {
        pool.iter().copied().filter(|s| Some(&s.id) != last.as_ref()).collect()
    } else {
        pool
    };
    if candidates.is_empty() {
        return None;
    }
    let index = (random_u64() % candidates.len() as u64) as usize;
    let sound = candidates[index].clone();
    *last = Some(sound.id.clone());
    Some(sound)
}

fn random_u64() -> u64 {
    uuid::Uuid::new_v4().as_u64_pair().0
}

/// Attente avant le prochain son surprise, tirée entre le minimum et le maximum.
fn surprise_delay(min_minutes: u32, max_minutes: u32) -> std::time::Duration {
    let min = u64::from(min_minutes.max(1)) * 60;
    let max = (u64::from(max_minutes) * 60).max(min);
    std::time::Duration::from_secs(min + random_u64() % (max - min + 1))
}

/// Mode Surprise : de temps en temps, un son de la liste part tout seul
/// (vers Discord, comme un son cliqué).
fn start_surprise(app: &AppHandle) {
    let state = app.state::<AppState>();
    let gen = state.surprise_gen.fetch_add(1, Ordering::SeqCst) + 1;
    if !state.surprise_on.load(Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || loop {
        let state = app.state::<AppState>();
        let delay = {
            let s = &state.config.lock_ok().settings;
            surprise_delay(s.surprise_min_minutes, s.surprise_max_minutes)
        };
        let deadline = std::time::Instant::now() + delay;
        while std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if state.surprise_gen.load(Ordering::SeqCst) != gen {
                return;
            }
        }
        let list = state.config.lock_ok().settings.surprise_sounds.clone();
        let playing = state.playing_ids.lock_ok().clone();
        let sound = pick_random_where(&state, |s| {
            (list.is_empty() || list.contains(&s.id)) && !playing.contains(&s.id) && s.path.exists()
        });
        if let Some(sound) = sound {
            note_play(&state, &sound);
            state.audio.toggle_detached(play_request(&state, &sound));
            let _ = app.emit("sound-triggered", &sound.id);
        }
    });
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Au-delà de ce retard (PC en veille, appli fermée), un son programmé ne
/// part plus : il tomberait n'importe quand.
const SCHEDULE_LATE_MS: u64 = 2 * 60 * 1000;

/// Retire de la liste les sons programmés arrivés à l'heure. Rend ceux qui
/// doivent partir maintenant ; ceux trop en retard sont juste oubliés.
fn take_due(list: &mut Vec<Scheduled>, now: u64) -> (Vec<Scheduled>, bool) {
    let before = list.len();
    let mut due = Vec::new();
    list.retain(|s| {
        if s.at_ms > now {
            return true;
        }
        if now - s.at_ms <= SCHEDULE_LATE_MS {
            due.push(s.clone());
        }
        false
    });
    (due, list.len() != before)
}

/// Sons programmés : on regarde l'heure quatre fois par seconde, pour
/// partir pile à l'heure (minuit au Nouvel An), même fenêtre fermée.
fn watch_schedule(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let state = app.state::<AppState>();
        let due = {
            let mut config = state.config.lock_ok();
            if config.settings.scheduled.is_empty() {
                continue;
            }
            let (due, changed) = take_due(&mut config.settings.scheduled, now_ms());
            if !changed {
                continue;
            }
            let _ = state.save(&config);
            due.into_iter()
                .filter_map(|d| config.sounds.iter().find(|s| s.id == d.sound_id).cloned())
                .collect::<Vec<_>>()
        };
        for sound in due {
            if !sound.path.exists() {
                continue;
            }
            // Déjà en train de jouer : on le relance au début, sinon le
            // clic « bascule » l'arrêterait.
            if state.playing_ids.lock_ok().contains(&sound.id) {
                state.audio.stop(&sound.id);
            }
            note_play(&state, &sound);
            state.audio.toggle_detached(play_request(&state, &sound));
            let _ = app.emit("sound-triggered", &sound.id);
            let _ = app.emit("scheduled-played", &sound.name);
        }
        let _ = app.emit("snapshot", state.snapshot());
    });
}

const MAX_SOUND_FILE: u64 = 200 * 1024 * 1024;

fn import_file(src: &Path, sounds_dir: &Path, color_index: usize) -> Result<Sound, String> {
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default();
    if !AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("{} : format non pris en charge", src.display()));
    }
    let name = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Son")
        .replace(['_', '-'], " ");
    // Un énorme fichier (enregistrement de plusieurs heures) serait chargé
    // en entier en mémoire, puis analysé : on refuse avant.
    let size = fs::metadata(src).map_err(|e| format!("{} : {e}", src.display()))?.len();
    if size > MAX_SOUND_FILE {
        return Err(format!("{} : fichier trop gros (200 Mo au plus)", src.display()));
    }
    let data = fs::read(src).map_err(|e| format!("{} : {e}", src.display()))?;
    store_sound(&data, &ext, name, sounds_dir, color_index)
        .map_err(|e| format!("{} : {e}", src.display()))
}

/// Range les données d'un son dans le dossier de l'app et l'analyse.
fn store_sound(
    data: &[u8],
    ext: &str,
    name: String,
    sounds_dir: &Path,
    color_index: usize,
) -> Result<Sound, String> {
    let id = uuid::Uuid::new_v4().to_string();
    fs::create_dir_all(sounds_dir).map_err(|e| e.to_string())?;
    let dest = sounds_dir.join(format!("{id}.{ext}"));
    fs::write(&dest, data).map_err(|e| e.to_string())?;
    let analysis = match analysis::analyze(&dest) {
        Ok(a) => a,
        Err(e) => {
            let _ = fs::remove_file(&dest);
            return Err(e);
        }
    };
    Ok(Sound {
        color: COLORS[color_index % COLORS.len()].into(),
        added_at: now_secs(),
        pack_key: Some(share::key_of(data)),
        ..Sound::new(id, name, dest, analysis)
    })
}

fn clean_category(category: Option<String>) -> Option<String> {
    category
        .map(|c| c.trim().chars().take(30).collect::<String>())
        .filter(|c| !c.is_empty())
}

/// Couleur « #rrggbb » (ou plus courte), rien d'autre : elle finit dans le style de la page.
fn clean_color(color: String) -> Option<String> {
    let hex = color.strip_prefix('#')?;
    (matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(color)
}

/// Un emoji peut faire plusieurs caractères (drapeaux, couleurs de peau…).
fn clean_emoji(emoji: Option<String>) -> Option<String> {
    emoji
        .map(|e| e.trim().chars().take(8).collect::<String>())
        .filter(|e| !e.is_empty())
}

#[tauri::command]
fn get_state(state: State<AppState>) -> Snapshot {
    state.snapshot()
}

/// Relit la liste des périphériques (réglages, assistant, nouveau casque…).
#[tauri::command]
async fn refresh_devices(app: AppHandle) -> Result<Snapshot, String> {
    let devices = tauri::async_runtime::spawn_blocking(audio::list_devices)
        .await
        .map_err(|e| e.to_string())?;
    let state = app.state::<AppState>();
    *state.devices.lock_ok() = devices;
    Ok(state.snapshot())
}

/// Importe des fichiers du PC. L'analyse (décodage complet de chaque son)
/// se fait hors du fil de l'interface et sans bloquer la config : les
/// raccourcis et les clics continuent de jouer pendant ce temps.
#[tauri::command]
async fn add_sounds(app: AppHandle, paths: Vec<String>) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    let first_index = state.config.lock_ok().sounds.len();
    let sounds_dir = state.sounds_dir.clone();
    let results = tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .enumerate()
            .map(|(i, p)| import_file(Path::new(p), &sounds_dir, first_index + i))
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut errors = Vec::new();
    {
        let mut config = state.config.lock_ok();
        for res in results {
            match res {
                Ok(sound) => config.sounds.push(sound),
                Err(e) => errors.push(e),
            }
        }
        state.save(&config)?;
    }
    register_hotkeys(&app);
    if errors.is_empty() {
        Ok(state.snapshot())
    } else {
        Err(errors.join("\n"))
    }
}

#[tauri::command]
async fn pick_sounds(app: AppHandle) -> Result<Snapshot, String> {
    let files = app
        .dialog()
        .file()
        .set_title("Ajouter des sons")
        .add_filter("Audio", AUDIO_EXTENSIONS)
        .blocking_pick_files();
    let paths: Vec<String> = files
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| f.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    add_sounds(app, paths).await
}

/// Remplace le fichier d'un son (introuvable ou à changer) en gardant son
/// nom, son raccourci, son image et ses effets.
#[tauri::command]
async fn replace_sound_file(app: AppHandle, id: String) -> Result<Option<Snapshot>, String> {
    let Some(src) = app
        .dialog()
        .file()
        .set_title("Choisir le nouveau fichier du son")
        .add_filter("Audio", AUDIO_EXTENSIONS)
        .blocking_pick_file()
        .and_then(|f| f.into_path().ok())
    else {
        return Ok(None);
    };
    let state = app.state::<AppState>();
    let sounds_dir = state.sounds_dir.clone();
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .ok_or("fichier sans extension")?;
    if fs::metadata(&src).map(|m| m.len()).unwrap_or(0) > MAX_SOUND_FILE {
        return Err("fichier trop gros (200 Mo au plus)".into());
    }
    let file_id = id.clone();
    let (dest, analysis, key) = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        fs::create_dir_all(&sounds_dir).map_err(|e| e.to_string())?;
        // Nom nouveau : l'ancien fichier peut encore être ouvert par le moteur audio.
        let dest = sounds_dir.join(format!("{file_id}-{}.{ext}", now_secs()));
        let data = fs::read(&src).map_err(|e| format!("{} : {e}", src.display()))?;
        fs::write(&dest, &data).map_err(|e| format!("{} : {e}", dest.display()))?;
        match analysis::analyze(&dest) {
            Ok(a) => Ok((dest, a, share::key_of(&data))),
            Err(e) => {
                let _ = fs::remove_file(&dest);
                Err(e)
            }
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    state.audio.stop(&id);
    let old = {
        let mut config = state.config.lock_ok();
        let sound = config.sounds.iter_mut().find(|s| s.id == id).ok_or("son introuvable")?;
        let old = std::mem::replace(&mut sound.path, dest);
        // L'empreinte suit le nouveau fichier : sinon un pote recevait
        // l'empreinte de l'ancien son (« fichier abîmé », ou l'ancien son
        // rejoué chez lui). Le son n'est plus celui du pack d'un pote.
        sound.pack_key = Some(key);
        sound.pack_link = None;
        sound.analysis = Some(analysis);
        sound.segment = None;
        sound.start_ms = 0;
        sound.end_ms = None;
        sound.cuts.clear();
        state.save(&config)?;
        old
    };
    // Le moteur audio peut lâcher l'ancien fichier un peu après l'arrêt :
    // resté là, il revenait au lancement suivant comme « son retrouvé ».
    if old.starts_with(&state.sounds_dir) {
        std::thread::spawn(move || {
            let _ = config::patiently(&[30, 100, 250, 500], || fs::remove_file(&old).or_else(|e| if old.exists() { Err(e) } else { Ok(()) }));
        });
    }
    state.waveforms.lock_ok().remove(&id);
    measure_segments(app.clone());
    Ok(Some(state.snapshot()))
}

/// Découpe, passages enlevés et effets venus d'un éditeur (PC ou téléphone),
/// ramenés dans les bornes du son.
fn set_passage(sound: &mut Sound, start_ms: u64, end_ms: Option<u64>, cuts: Vec<cuts::Cut>, fx: sound_fx::SoundFx) {
    sound.fx = fx.sanitized();
    let total = sound.analysis.map_or(u64::MAX, |a| a.duration_ms);
    sound.start_ms = start_ms.min(total);
    // Une fin au bout du fichier revient à « pas de découpe ».
    sound.end_ms = end_ms.filter(|&e| e < total).map(|e| e.max(sound.start_ms + 50));
    sound.cuts = cuts::clean(cuts, sound.start_ms, sound.end_ms.unwrap_or(total));
}

#[tauri::command]
fn update_sound(app: AppHandle, state: State<AppState>, sound: Sound, take_hotkey: Option<bool>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        // « Le donner à ce son » : celui (ou l'action) qui avait ce raccourci le perd.
        if let Some(hk) = sound.hotkey.as_deref().filter(|h| take_hotkey == Some(true) && !h.is_empty()) {
            config.free_sound_hotkey(hk, Some(&sound.id));
            config.free_setting_hotkey(hk);
        }
        let existing = config
            .sounds
            .iter_mut()
            .find(|s| s.id == sound.id)
            .ok_or("son introuvable")?;
        // Le chemin n'est jamais modifié depuis l'interface.
        existing.name = sound.name;
        existing.hotkey = sound.hotkey.filter(|h| !h.is_empty());
        existing.volume = sound.volume.clamp(0.0, 2.0);
        existing.color = sound.color;
        existing.category = clean_category(sound.category);
        existing.looping = sound.looping;
        existing.emoji = clean_emoji(sound.emoji);
        existing.favorite = sound.favorite;
        existing.keep_playing = sound.keep_playing;
        existing.background = sound.background;
        existing.magic_word = sound
            .magic_word
            .map(|w| w.trim().chars().take(40).collect::<String>())
            .filter(|w| !w.is_empty());
        set_passage(existing, sound.start_ms, sound.end_ms, sound.cuts, sound.fx);
        state.save(&config)?;
    }
    register_hotkeys(&app);
    measure_segments(app);
    Ok(state.snapshot())
}

/// Changement d'un son : seuls les champs présents bougent. Un emoji ou un
/// onglet vide l'enlève.
#[derive(Default, Deserialize)]
#[serde(default)]
struct SoundPatch {
    id: String,
    name: Option<String>,
    emoji: Option<String>,
    category: Option<String>,
    color: Option<String>,
    volume: Option<f32>,
    favorite: Option<bool>,
}

impl SoundPatch {
    fn apply(self, s: &mut Sound) {
        if let Some(name) = self.name.map(|n| n.trim().chars().take(80).collect::<String>()).filter(|n| !n.is_empty()) {
            s.name = name;
        }
        if let Some(e) = self.emoji {
            s.emoji = clean_emoji(Some(e));
        }
        if let Some(c) = self.category {
            s.category = clean_category(Some(c));
        }
        if let Some(c) = self.color.and_then(clean_color) {
            s.color = c;
        }
        if let Some(v) = self.volume.filter(|v| v.is_finite()) {
            s.volume = v.clamp(0.0, 2.0);
        }
        if let Some(f) = self.favorite {
            s.favorite = f;
        }
    }
}

/// Change plusieurs sons d'un coup (sélection, sons tout juste ajoutés,
/// volume du menu « ⋯ »). Un nouveau volume s'entend tout de suite si le son joue.
#[tauri::command]
fn edit_sounds(state: State<AppState>, patches: Vec<SoundPatch>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        for patch in patches {
            let Some(sound) = config.sounds.iter_mut().find(|s| s.id == patch.id) else { continue };
            let volume = patch.volume.is_some();
            patch.apply(sound);
            if volume {
                state.audio.sound_volume(&sound.id, sound.volume);
            }
        }
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Arrête un seul son (✕ de la barre « En cours »), même si les sons partent
/// en ce moment chez un pote.
#[tauri::command]
fn stop_sound(state: State<AppState>, id: String) {
    state.audio.fade_stop(&id);
}

/// Fichiers son rangés par l'app mais absents de la soundboard : un
/// enregistrement de la config raté (fichier bloqué par un antivirus…) ou
/// l'appli fermée au mauvais moment faisait disparaître le son de la liste.
///
/// Un fichier écrit il y a moins de `min_age` est ignoré : c'est un son en
/// train d'être ajouté (téléchargement, pack), pas encore dans la liste.
fn orphan_files(sounds_dir: &Path, config: &Config, min_age: std::time::Duration) -> Vec<PathBuf> {
    let used: std::collections::HashSet<std::ffi::OsString> =
        config.sounds.iter().filter_map(|s| s.path.file_name().map(std::ffi::OsStr::to_ascii_lowercase)).collect();
    let Ok(dir) = fs::read_dir(sounds_dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| p.extension().is_some_and(|e| e != "tmp"))
        .filter(|p| p.file_name().is_some_and(|n| !used.contains(&n.to_ascii_lowercase())))
        .filter(|p| {
            fs::metadata(p)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().map_or(true, |age| age >= min_age))
        })
        .collect();
    // Les plus anciens d'abord : l'ordre dans lequel tu les avais ajoutés.
    files.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
    files
}

const ORPHAN_MIN_AGE: std::time::Duration = std::time::Duration::from_secs(120);

/// Prévient quand des sons sont dans le dossier de l'app mais plus dans la liste.
fn check_orphans(state: &AppState) {
    let n = {
        let config = state.config.lock_ok();
        orphan_files(&state.sounds_dir, &config, ORPHAN_MIN_AGE).len()
    };
    let msg = match n {
        0 => vec![],
        1 => vec!["1 son est dans le dossier de l'appli mais n'apparaît plus dans ta soundboard.".into()],
        n => vec![format!("{n} sons sont dans le dossier de l'appli mais n'apparaissent plus dans ta soundboard.")],
    };
    state.set_warnings(WARN_SOUNDS, msg);
}

/// Réglages d'un son tels qu'ils étaient dans une ancienne config
/// (sauvegarde de secours ou fichier abîmé mis de côté), par nom de fichier.
fn old_sound_entries(config_path: &Path) -> HashMap<std::ffi::OsString, Sound> {
    let mut found = HashMap::new();
    for p in [config_path.with_extension("json.bak"), config_path.with_extension("corrupt.json")] {
        let Some(old) = fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Config>(&t).ok()) else { continue };
        for s in old.sounds {
            if let Some(name) = s.path.file_name().map(std::ffi::OsStr::to_ascii_lowercase) {
                found.entry(name).or_insert(s);
            }
        }
    }
    found
}

/// Remet dans la soundboard les sons retrouvés dans le dossier de l'app
/// (`keep`), ou supprime ces fichiers pour de bon.
#[tauri::command]
async fn recover_sounds(app: AppHandle, keep: bool) -> Result<(usize, Snapshot), String> {
    let state = app.state::<AppState>();
    let files = {
        let config = state.config.lock_ok();
        orphan_files(&state.sounds_dir, &config, ORPHAN_MIN_AGE)
    };
    if !keep {
        for f in &files {
            let _ = fs::remove_file(f);
        }
        check_orphans(&state);
        return Ok((0, state.snapshot()));
    }
    let old = old_sound_entries(&state.config_path);
    let first_index = state.config.lock_ok().sounds.len();
    let found: Vec<Sound> = tauri::async_runtime::spawn_blocking(move || {
        let mut n = 0;
        files
            .into_iter()
            .filter_map(|path| {
                let analysis = analysis::analyze(&path).ok()?;
                let key = path.file_name().map(std::ffi::OsStr::to_ascii_lowercase);
                let sound = match key.and_then(|k| old.get(&k)) {
                    // Retrouvé avec son nom, son onglet, sa couleur…
                    Some(s) => Sound { path, analysis: Some(analysis), segment: None, ..s.clone() },
                    None => {
                        n += 1;
                        let mut s: Sound = serde_json::from_value(serde_json::json!({
                            "id": uuid::Uuid::new_v4().to_string(),
                            "name": format!("Son retrouvé {n}"),
                            "path": path,
                            "hotkey": null,
                            "volume": 1.0,
                            "color": COLORS[(first_index + n) % COLORS.len()],
                        }))
                        .ok()?;
                        s.analysis = Some(analysis);
                        s.category = Some("Retrouvés".into());
                        s.added_at = now_secs();
                        s
                    }
                };
                Some(sound)
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())?;
    let count;
    {
        let mut config = state.config.lock_ok();
        let mut ids: std::collections::HashSet<String> = config.sounds.iter().map(|s| s.id.clone()).collect();
        let mut hotkeys: Vec<String> = config.sounds.iter().filter_map(|s| s.hotkey.clone()).collect();
        let before = config.sounds.len();
        for mut s in found {
            // Ajouté entre-temps par une autre action : rien à faire.
            if config.sounds.iter().any(|x| x.path == s.path) {
                continue;
            }
            if !ids.insert(s.id.clone()) {
                s.id = uuid::Uuid::new_v4().to_string();
                ids.insert(s.id.clone());
            }
            if let Some(hk) = &s.hotkey {
                if hotkeys.contains(hk) {
                    s.hotkey = None;
                } else {
                    hotkeys.push(hk.clone());
                }
            }
            // Une image disparue n'est pas réclamée.
            for img in [&mut s.image, &mut s.image_still] {
                if img.as_ref().is_some_and(|p| !p.exists()) {
                    *img = None;
                }
            }
            config.sounds.push(s);
        }
        count = config.sounds.len() - before;
        if count > 0 && !config.categories.iter().any(|c| c == "Retrouvés")
            && config.sounds.iter().any(|s| s.category.as_deref() == Some("Retrouvés"))
        {
            config.categories.push("Retrouvés".into());
        }
        state.save(&config)?;
    }
    journal::write(&format!("{count} son(s) retrouvé(s) remis dans la soundboard"));
    check_orphans(&state);
    register_hotkeys(&app);
    measure_segments(app.clone());
    Ok((count, state.snapshot()))
}

/// Hors du fil de la fenêtre : un son qui jouait garde son fichier ouvert un
/// instant, et l'attente de la corbeille (jusqu'à 0,4 s) figeait la fenêtre
/// et les raccourcis.
#[tauri::command]
async fn remove_sounds(app: AppHandle, ids: Vec<String>) -> Result<Snapshot, String> {
    tauri::async_runtime::spawn_blocking(move || remove_sounds_now(&app, &ids))
        .await
        .map_err(|e| e.to_string())?
}

fn remove_sounds_now(app: &AppHandle, ids: &[String]) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    {
        let mut config = state.config.lock_ok();
        let removed = take_sounds(&mut config.sounds, ids);
        if !removed.is_empty() {
            // Sous Windows, un fichier en cours de lecture ne peut pas être
            // déplacé ni supprimé : on les arrête d'abord.
            removed.iter().for_each(|(s, _)| state.audio.stop(&s.id));
            // Les sons précédents de la corbeille partent pour de bon.
            empty_trash(&state);
            let trashed = removed.into_iter().map(|(s, pos)| (move_to_trash(&state, s), pos)).collect();
            *state.trash.lock_ok() = trashed;
        }
        state.save(&config)?;
    }
    register_hotkeys(app);
    Ok(state.snapshot())
}

/// Sort ces sons de la liste, chacun avec la place qu'il avait. Les remettre
/// dans le même ordre, chacun à sa place, refait la liste d'avant.
fn take_sounds(sounds: &mut Vec<Sound>, ids: &[String]) -> Vec<(Sound, usize)> {
    let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(sounds).into_iter().enumerate().partition(|(_, s)| ids.contains(&s.id));
    *sounds = kept.into_iter().map(|(_, s)| s).collect();
    gone.into_iter().map(|(i, s)| (s, i)).collect()
}

/// Texte de NOUVEAUTES.md, pour la fenêtre « Quoi de neuf » après une mise à jour.
#[tauri::command]
fn whats_new() -> &'static str {
    include_str!("../../NOUVEAUTES.md")
}

/// Remet les derniers sons supprimés à leur place (bouton « Annuler »).
/// `id` : un des sons que ce bouton doit ramener.
#[tauri::command]
fn restore_sound(app: AppHandle, state: State<AppState>, id: Option<String>) -> Result<Snapshot, String> {
    let mut sounds = {
        let mut trash = state.trash.lock_ok();
        // Le bouton « Annuler » d'un son ne doit jamais en ramener un autre.
        if id.is_some_and(|id| !trash.iter().any(|(s, _)| s.id == id)) {
            return Err("Ce son ne peut plus être restauré : seule la dernière suppression s'annule".into());
        }
        if trash.is_empty() {
            return Err("Rien à restaurer".into());
        }
        std::mem::take(&mut *trash)
    };
    let trash = trash_dir(&state);
    let back = |path: &mut PathBuf, home: PathBuf| {
        if path.starts_with(&trash) {
            if let Some(name) = path.file_name() {
                let dest = home.join(name);
                if fs::rename(&*path, &dest).is_ok() {
                    *path = dest;
                }
            }
        }
    };
    for (sound, _) in &mut sounds {
        back(&mut sound.path, state.sounds_dir.clone());
        for img in [&mut sound.image, &mut sound.image_still].into_iter().flatten() {
            back(img, images_dir(&state));
        }
    }
    {
        let mut config = state.config.lock_ok();
        for (mut sound, pos) in sounds {
            // Un raccourci repris entre-temps par un autre son reste à celui-ci.
            if let Some(hk) = &sound.hotkey {
                if config.sounds.iter().any(|s| s.hotkey.as_ref() == Some(hk)) {
                    sound.hotkey = None;
                }
            }
            let pos = pos.min(config.sounds.len());
            config.sounds.insert(pos, sound);
        }
        state.save(&config)?;
    }
    register_hotkeys(&app);
    Ok(state.snapshot())
}

fn trash_dir(state: &AppState) -> PathBuf {
    state.sounds_dir.with_file_name("corbeille")
}

/// Déplace les fichiers du son (rangés par l'app) dans la corbeille.
fn move_to_trash(state: &AppState, mut sound: Sound) -> Sound {
    let trash = trash_dir(state);
    let _ = fs::create_dir_all(&trash);
    let images = images_dir(state);
    let stash = |path: &mut PathBuf, home: &Path| {
        if !path.starts_with(home) {
            return;
        }
        if let Some(name) = path.file_name() {
            let dest = trash.join(name);
            // Le moteur audio peut lâcher le fichier un peu après l'arrêt.
            if config::patiently(&[30, 100, 250], || fs::rename(&*path, &dest)).is_ok() {
                *path = dest;
            } else {
                let _ = fs::remove_file(&*path);
            }
        }
    };
    let sounds_dir = state.sounds_dir.clone();
    stash(&mut sound.path, &sounds_dir);
    for img in [&mut sound.image, &mut sound.image_still].into_iter().flatten() {
        stash(img, &images);
    }
    sound
}

/// Vide la corbeille (au lancement et à chaque nouvelle suppression).
fn empty_trash(state: &AppState) {
    state.trash.lock_ok().clear();
    let _ = fs::remove_dir_all(trash_dir(state));
}

fn images_dir(state: &AppState) -> PathBuf {
    state.sounds_dir.with_file_name("images")
}

/// Supprime les fichiers d'image d'un son (seulement ceux rangés par l'app).
fn remove_image_files(state: &AppState, sound: &Sound) {
    let dir = images_dir(state);
    for path in [&sound.image, &sound.image_still].into_iter().flatten() {
        if path.starts_with(&dir) {
            let _ = fs::remove_file(path);
        }
    }
}

fn giphy_key(state: &AppState) -> Option<String> {
    state
        .config
        .lock_ok()
        .settings
        .giphy_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(String::from)
}

/// Range les images d'un son et remplace les anciennes.
fn store_image(
    state: &AppState,
    id: &str,
    anim: (Vec<u8>, &str),
    still: Option<(Vec<u8>, &str)>,
    origin: &str,
) -> Result<(), String> {
    let dir = images_dir(state);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Nom unique à chaque fois : l'interface ne garde pas l'ancienne en cache.
    let stamp = uuid::Uuid::new_v4().simple().to_string();
    let anim_path = dir.join(format!("{id}-{stamp}.{}", anim.1));
    fs::write(&anim_path, &anim.0).map_err(|e| e.to_string())?;
    let still_path = match still {
        Some((data, ext)) => {
            let p = dir.join(format!("{id}-{stamp}-still.{ext}"));
            fs::write(&p, data).map_err(|e| e.to_string())?;
            p
        }
        None => anim_path.clone(),
    };
    let mut config = state.config.lock_ok();
    let Some(sound) = config.sounds.iter_mut().find(|s| s.id == id) else {
        let _ = fs::remove_file(&anim_path);
        let _ = fs::remove_file(&still_path);
        return Err("son introuvable".into());
    };
    let old = sound.clone();
    sound.image = Some(anim_path);
    sound.image_still = Some(still_path);
    sound.image_origin = Some(origin.to_string());
    state.save(&config)?;
    drop(config);
    remove_image_files(state, &old);
    Ok(())
}

#[tauri::command]
async fn search_images(app: AppHandle, query: String) -> Result<Vec<giphy::GifResult>, String> {
    let key = giphy_key(&app.state::<AppState>())
        .ok_or("Ajoute ta clé GIPHY dans les réglages (⚙ → Général) pour chercher des images.")?;
    giphy::search(query.trim(), &key, 18).await
}

#[tauri::command]
async fn set_sound_image(app: AppHandle, id: String, still: String, anim: String) -> Result<Snapshot, String> {
    let anim_file = giphy::download(&anim).await?;
    let still_file = if still != anim { Some(giphy::download(&still).await?) } else { None };
    let state = app.state::<AppState>();
    store_image(&state, &id, anim_file, still_file, "chosen")?;
    Ok(state.snapshot())
}

/// Image choisie sur le PC (PNG, JPG, GIF ou WebP).
#[tauri::command]
async fn pick_sound_image(app: AppHandle, id: String) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    let file = app
        .dialog()
        .file()
        .set_title("Choisir une image")
        .add_filter("Images", &["png", "jpg", "jpeg", "gif", "webp"])
        .blocking_pick_file();
    let Some(path) = file.and_then(|f| f.into_path().ok()) else {
        return Ok(state.snapshot());
    };
    let size = fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if size > 8 * 1024 * 1024 {
        return Err("image trop grosse (8 Mo au plus)".into());
    }
    let data = fs::read(&path).map_err(|e| e.to_string())?;
    let ext = giphy::image_ext(&data).ok_or("ce fichier n'est pas une image")?;
    store_image(&state, &id, (data, ext), None, "chosen")?;
    Ok(state.snapshot())
}

#[tauri::command]
fn clear_sound_image(state: State<AppState>, id: String) -> Result<Snapshot, String> {
    drop_image(&state, &id)?;
    Ok(state.snapshot())
}

/// Enlève l'image d'un son : son emoji revient.
fn drop_image(state: &AppState, id: &str) -> Result<(), String> {
    let old = {
        let mut config = state.config.lock_ok();
        let sound = config.sounds.iter_mut().find(|s| s.id == id).ok_or("son introuvable")?;
        let old = sound.clone();
        sound.image = None;
        sound.image_still = None;
        sound.image_origin = None;
        state.save(&config)?;
        old
    };
    remove_image_files(state, &old);
    Ok(())
}

/// Donne une image GIPHY (d'après le nom, puis les paroles) aux sons
/// demandés (ou à tous) qui n'en ont pas. Renvoie le nombre de sons illustrés.
#[tauri::command]
async fn auto_images(app: AppHandle, ids: Option<Vec<String>>) -> Result<usize, String> {
    let todo: Vec<String> = app
        .state::<AppState>()
        .config
        .lock_ok()
        .sounds
        .iter()
        .filter(|s| s.image.is_none() && ids.as_ref().is_none_or(|ids| ids.contains(&s.id)))
        .map(|s| s.id.clone())
        .collect();
    illustrate(&app, todo, false).await.map(|r| r.done)
}

/// Image d'avant la 4.2 qui a pu être trouvée toute seule : un GIF de GIPHY
/// (gardé en deux fichiers, animé et fixe). Une image du PC ou d'un extrait
/// n'a qu'un fichier.
fn maybe_auto_image(s: &Sound) -> bool {
    s.image_origin.is_none() && s.image.is_some() && s.image != s.image_still
}

/// Sons dont l'image serait refaite : trouvée toute seule, et celles d'avant
/// la 4.2 dont on ne sait pas d'où elles viennent.
#[derive(Serialize)]
struct RedoCount {
    auto: usize,
    unknown: usize,
}

#[tauri::command]
fn redo_images_count(state: State<AppState>) -> RedoCount {
    let config = state.config.lock_ok();
    RedoCount {
        auto: config.sounds.iter().filter(|s| s.image.is_some() && s.image_origin.as_deref() == Some("auto")).count(),
        unknown: config.sounds.iter().filter(|s| maybe_auto_image(s)).count(),
    }
}

/// Ce qu'une recherche d'images a changé.
#[derive(Default, Serialize)]
struct Illustrated {
    /// Sons qui ont reçu une image.
    done: usize,
    /// Sons dont l'image ne ressemblait à rien : leur emoji revient.
    cleared: usize,
}

/// Sons déjà refaits, quand le quota de GIPHY (100 recherches par heure) a
/// tout arrêté en route : la fois suivante reprend après eux.
static REDONE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Refait les images trouvées toutes seules (et celles d'avant la 4.2 si
/// `unknown`). Celles choisies à la main ne bougent pas ; un son pour lequel
/// aucun GIF ne ressemble reprend son emoji.
#[tauri::command]
async fn redo_auto_images(app: AppHandle, unknown: bool) -> Result<Illustrated, String> {
    let todo: Vec<String> = {
        let state = app.state::<AppState>();
        let config = state.config.lock_ok();
        let redone = REDONE.lock_ok();
        config
            .sounds
            .iter()
            .filter(|s| {
                s.image.is_some() && (s.image_origin.as_deref() == Some("auto") || (unknown && maybe_auto_image(s)))
            })
            .filter(|s| !redone.contains(&s.id))
            .map(|s| s.id.clone())
            .collect()
    };
    let res = illustrate(&app, todo, true).await;
    if res.is_ok() {
        REDONE.lock_ok().clear();
    }
    res
}

/// Les paroles du son : déjà entendues, sinon écoutées maintenant (si le
/// réglage est allumé). `None` : réglage éteint ou écoute impossible.
async fn hear(app: &AppHandle, id: &str) -> Option<String> {
    let state = app.state::<AppState>();
    let sound = {
        let config = state.config.lock_ok();
        if !config.settings.listen_for_images {
            return None;
        }
        config.sounds.iter().find(|s| s.id == id)?.clone()
    };
    if let Some(h) = sound.heard.filter(|h| h.start_ms == sound.start_ms) {
        return Some(h.text);
    }
    let tools = state.data_dir().join("tools");
    let app2 = app.clone();
    let (path, start_ms, end_ms) = (sound.path, sound.start_ms, sound.end_ms);
    let heard = tauri::async_runtime::spawn_blocking(move || {
        listen::words(&tools, &path, start_ms, end_ms, |msg| {
            let _ = app2.emit("images-status", msg);
        })
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match heard {
        Ok(text) => {
            let mut config = state.config.lock_ok();
            if let Some(s) = config.sounds.iter_mut().find(|s| s.id == id) {
                s.heard = Some(config::Heard { start_ms, text: text.clone() });
                let _ = state.save(&config);
            }
            Some(text)
        }
        Err(e) => {
            journal::write(&format!("Paroles non écoutées ({e})"));
            None
        }
    }
}

/// Le GIF d'un son : d'après son nom, sinon d'après ses paroles. `None` si
/// rien ne lui ressemble vraiment.
async fn find_image(app: &AppHandle, id: &str, name: &str, key: &str) -> Result<Option<giphy::GifResult>, String> {
    if let Some(r) = giphy::pick_by_name(name, key).await? {
        return Ok(Some(r));
    }
    match hear(app, id).await {
        Some(heard) => giphy::pick_by_speech(&heard, key).await,
        None => Ok(None),
    }
}

/// Cherche et garde une image pour chaque son. `redo` : les sons ont déjà une
/// image, enlevée si rien ne leur ressemble.
async fn illustrate(app: &AppHandle, todo: Vec<String>, redo: bool) -> Result<Illustrated, String> {
    let state = app.state::<AppState>();
    let mut res = Illustrated::default();
    let Some(key) = giphy_key(&state) else {
        return Ok(res);
    };
    let mut searched = false;
    let mut failed = None;
    let total = todo.len();
    for (i, id) in todo.into_iter().enumerate() {
        // Supprimé, ou image posée à la main, pendant la recherche : on passe.
        let current = {
            let config = state.config.lock_ok();
            config.sounds.iter().find(|s| s.id == id).map(|s| (s.name.clone(), s.image.clone()))
        };
        let Some((name, before)) = current.filter(|(_, image)| image.is_some() == redo) else {
            continue;
        };
        let _ = app.emit("images-status", format!("{} sur {total}…", i + 1));
        // Une recherche ratée pour un son ne doit pas bloquer les autres ; seuls
        // les soucis de clé ou de quota valent la peine d'être signalés.
        let picked = match find_image(app, &id, &name, &key).await {
            Ok(r) => {
                searched = true;
                r
            }
            Err(e) if e.contains("clé GIPHY") || e.contains("trop de recherches") => {
                // Ce qui est déjà fait reste fait : on le dit avec l'erreur.
                return if i > 0 { Err(format!("{i} son(s) sur {total} vu(s), puis : {e}")) } else { Err(e) };
            }
            Err(e) => {
                failed.get_or_insert(e);
                continue;
            }
        };
        let unchanged = || state.config.lock_ok().sounds.iter().any(|s| s.id == id && s.image == before);
        match picked {
            Some(gif) => {
                let Ok(anim) = giphy::download(&gif.anim).await else {
                    continue;
                };
                let still = if gif.still != gif.anim { giphy::download(&gif.still).await.ok() } else { None };
                if unchanged() && store_image(&state, &id, anim, still, "auto").is_ok() {
                    res.done += 1;
                    let _ = app.emit("snapshot", state.snapshot());
                }
            }
            None => {
                if redo && unchanged() && drop_image(&state, &id).is_ok() {
                    res.cleared += 1;
                    let _ = app.emit("snapshot", state.snapshot());
                }
            }
        }
        if redo {
            REDONE.lock_ok().push(id);
        }
    }
    // Aucune recherche n'a abouti (pas d'Internet…) : on le dit au lieu
    // d'annoncer « aucune image trouvée ».
    match failed {
        Some(e) if !searched => Err(e),
        _ => Ok(res),
    }
}

/// Quelques images pour un son, les plus proches de son nom et de ses
/// paroles d'abord.
#[tauri::command]
async fn suggest_images(app: AppHandle, id: String, name: String) -> Result<Vec<giphy::GifResult>, String> {
    let key = giphy_key(&app.state::<AppState>())
        .ok_or("Ajoute ta clé GIPHY dans les réglages (⚙ → Général) pour chercher des images.")?;
    // Écouter un son court prend quelques secondes ; déjà entendu, c'est immédiat.
    let heard = hear(&app, &id).await;
    giphy::suggest(&name, heard.as_deref(), &key, 12).await
}

#[tauri::command]
fn open_giphy_key_page(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url("https://developers.giphy.com/dashboard/?create=true", None::<&str>)
        .map_err(|e| e.to_string())
}

/// Reprend les compteurs de lectures gardés par l'interface avant la 0.12.
#[tauri::command]
fn import_play_counts(state: State<AppState>, counts: HashMap<String, u32>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        for s in config.sounds.iter_mut() {
            if let Some(&n) = counts.get(&s.id) {
                if s.plays == 0 {
                    s.plays = n;
                    s.played_ms = s.play_duration_ms().unwrap_or(0) * n as u64;
                }
            }
        }
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

#[tauri::command]
fn reset_stats(state: State<AppState>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        for s in config.sounds.iter_mut() {
            s.plays = 0;
            s.played_ms = 0;
            s.last_played = 0;
        }
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Volume des sons dans Discord, depuis la barre de lecture : gardé dans les
/// réglages et appliqué tout de suite, sans couper les sons en cours.
#[tauri::command]
fn set_discord_volume(state: State<AppState>, volume: f32) -> Result<(), String> {
    let volume = if volume.is_finite() { volume.clamp(0.0, 1.5) } else { 1.0 };
    {
        let mut config = state.config.lock_ok();
        config.settings.master_volume = volume;
        state.save(&config)?;
    }
    state.audio.discord_volume(volume);
    Ok(())
}

/// Bip test de l'assistant (dans Discord et le casque).
#[tauri::command]
fn test_chime(state: State<AppState>) -> Result<(), String> {
    state.audio.test_chime()
}

// `async` : ouvrir un périphérique peut prendre du temps, la fenêtre ne doit
// pas se figer en attendant.
#[tauri::command]
async fn listen_cable(state: State<'_, AppState>, on: bool) -> Result<(), String> {
    state.audio.listen_cable(on)
}

#[tauri::command]
async fn hear_myself(state: State<'_, AppState>, on: bool) -> Result<(), String> {
    state.audio.hear_myself(on)
}

fn recordings_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("enregistrements");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Délai mesuré entre un son lancé et son arrivée dans le câble.
#[derive(Serialize)]
struct DelayReport {
    median_ms: u32,
    min_ms: u32,
    max_ms: u32,
    verdict: &'static str,
}

/// « Mesurer le délai » du diagnostic : quelques bips dans le câble,
/// chronométrés à leur retour par CABLE Output.
#[tauri::command]
async fn measure_delay(app: AppHandle) -> Result<DelayReport, String> {
    let audio = app.state::<AppState>().audio.clone();
    let mut delays = tauri::async_runtime::spawn_blocking(move || audio.measure_delay())
        .await
        .map_err(|e| e.to_string())??;
    delays.sort_by(f32::total_cmp);
    let median = delays[delays.len() / 2];
    let report = DelayReport {
        median_ms: median.round() as u32,
        min_ms: delays[0].round() as u32,
        max_ms: delays[delays.len() - 1].round() as u32,
        verdict: delay_verdict(median),
    };
    journal::write(&format!("Délai mesuré jusqu'au câble : {} ms ({} à {} ms)", report.median_ms, report.min_ms, report.max_ms));
    Ok(report)
}

fn delay_verdict(median_ms: f32) -> &'static str {
    if median_ms <= 60.0 {
        "Très rapide : le son arrive dans Discord presque aussitôt."
    } else if median_ms <= 120.0 {
        "Correct : à peine perceptible."
    } else {
        "Plus lent que d'habitude : le PC est peut-être très occupé, ou le câble n'est pas en 48000 Hz (voir plus haut)."
    }
}

/// Test de voix : 5 s de silence puis 5 s de parole. Enregistre ta voix
/// brute et traitée, mesure ta pièce et ton micro, puis règle le micro
/// (calibrage et égaliseur conseillé).
#[tauri::command]
async fn calibrate_voice(app: AppHandle) -> Result<calibration::VoiceReport, String> {
    let audio = app.state::<AppState>().audio.clone();
    let seconds = calibration::PHASE_SECONDS * 2;
    let recording = tauri::async_runtime::spawn_blocking(move || audio.record_voice(seconds))
        .await
        .map_err(|e| e.to_string())??;
    let dir = recordings_dir(&app)?;
    calibration::write_wav(&dir.join("1-voix-brute.wav"), &recording.raw)?;
    calibration::write_wav(&dir.join("2-voix-traitee.wav"), &recording.processed)?;
    let (cal, mut report) = calibration::analyze(&recording.raw)?;
    report.folder = dir.to_string_lossy().into_owned();

    let state = app.state::<AppState>();
    let settings = {
        let mut config = state.config.lock_ok();
        config.settings.mic_calibration = Some(cal);
        config.settings.voice_eq = report.eq;
        state.save(&config)?;
        config.settings.clone()
    };
    apply_audio(&state, settings);
    Ok(report)
}

#[tauri::command]
fn open_recordings(app: AppHandle) -> Result<(), String> {
    let dir = recordings_dir(&app)?;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct Check {
    /// "ok", "warn", "error" ou "info".
    status: &'static str,
    title: String,
    detail: String,
    /// Bouton proposé : "vbcable", "cable48", "settings:<onglet>", "wizard",
    /// "listen", "admin" ou "measure".
    action: Option<&'static str>,
}

fn check(status: &'static str, title: impl Into<String>, detail: impl Into<String>, action: Option<&'static str>) -> Check {
    Check { status, title: title.into(), detail: detail.into(), action }
}

/// Est-ce que Discord tourne ? (Windows seulement.)
fn discord_running() -> Option<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let list = String::from_utf8_lossy(&out.stdout).to_lowercase();
        Some(["\"discord.exe\"", "\"discordptb.exe\"", "\"discordcanary.exe\""].iter().any(|n| list.contains(n)))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Vérifie tout ce qui peut empêcher les sons ou la voix d'arriver dans
/// Discord, et dit quoi faire.
#[tauri::command]
async fn run_diagnostics(app: AppHandle) -> Result<Vec<Check>, String> {
    let state = app.state::<AppState>();
    *state.devices.lock_ok() = audio::list_devices();
    let devices = state.devices.lock_ok().clone();
    let config = state.config.lock_ok().clone();
    let settings = &config.settings;
    let warnings = state.warnings.lock_ok().clone();
    let warned = |kind: &str| -> Vec<String> {
        warnings.iter().filter_map(|w| w.strip_prefix(kind).map(String::from)).collect()
    };
    let mut checks = Vec::new();

    // Câble virtuel.
    match &devices.vb_cable {
        Some(_) => checks.push(check("ok", "VB-Cable est installé", "Le câble virtuel qui envoie les sons dans Discord est bien là.", None)),
        None => checks.push(check(
            "error",
            "VB-Cable n'est pas installé",
            "Sans lui, les sons ne peuvent pas arriver dans Discord. Installe-le puis redémarre le PC.",
            Some("vbcable"),
        )),
    }
    let audio_errors = warned(WARN_AUDIO);
    match &settings.virtual_device {
        None => checks.push(check(
            "error",
            "Aucune sortie vers Discord",
            "Choisis « CABLE Input » comme sortie vers Discord dans les réglages.",
            Some("settings:sound"),
        )),
        Some(name) if audio_errors.is_empty() => {
            checks.push(check("ok", "Sortie vers Discord", format!("Les sons partent dans « {name} »."), None))
        }
        Some(_) => checks.push(check("error", "Problème de sortie audio", audio_errors.join(" ; "), Some("settings:sound"))),
    }

    // Formats des deux côtés du câble : s'ils diffèrent, Windows convertit
    // en continu et ça peut grésiller.
    let cable_in = settings.virtual_device.as_deref().and_then(|n| audio::output_format(Some(n)));
    let cable_out = audio::cable_capture_format();
    if let (Some(a), Some(b)) = (cable_in, cable_out) {
        if a.rate != b.rate {
            checks.push(check(
                "warn",
                "Les deux côtés du câble n'ont pas la même fréquence",
                format!(
                    "CABLE Input est à {} Hz et CABLE Output à {} Hz : ça peut grésiller. « Régler » met les deux en 48000 Hz.",
                    a.rate, b.rate
                ),
                Some("cable48"),
            ));
        } else if a.rate != 48_000 {
            checks.push(check(
                "info",
                format!("Le câble tourne à {} Hz", a.rate),
                "Discord travaille en 48000 Hz : « Régler » met CABLE Input et CABLE Output en 48000 Hz, une conversion de moins.",
                Some("cable48"),
            ));
        } else {
            checks.push(check("ok", "Format du câble", "48000 Hz des deux côtés, comme Discord.", None));
        }
    }
    match audio::output_format(settings.monitor_device.as_deref()) {
        Some(f) => checks.push(check("ok", "Casque", format!("{} Hz, {} canaux.", f.rate, f.channels), None)),
        None => checks.push(check("error", "Casque introuvable", "Choisis ton casque dans les réglages.", Some("settings:sound"))),
    }

    // Micro.
    if !settings.mic_enabled {
        checks.push(check(
            "info",
            "Ta voix n'est pas envoyée par la soundboard",
            "Si Discord utilise ton vrai micro, il n'entend pas les sons. Pour parler et jouer des sons en même temps, active « Envoyer ma voix » et choisis « CABLE Output » comme micro dans Discord.",
            Some("settings:mic"),
        ));
    } else {
        let mic_errors = warned(WARN_AUDIO).into_iter().filter(|w| w.contains("micro")).collect::<Vec<_>>();
        match audio::input_format(settings.mic_device.as_deref()) {
            Some(_) if mic_errors.is_empty() => checks.push(check("ok", "Micro", "Ta voix part dans le câble avec les sons.", None)),
            Some(_) => checks.push(check("error", "Problème de micro", mic_errors.join(" ; "), Some("settings:mic"))),
            None => checks.push(check("error", "Micro introuvable", "Branche ton micro ou choisis-en un autre dans les réglages.", Some("settings:mic"))),
        }
        let under = audio::CAPTURE_UNDERRUNS.load(Ordering::Relaxed);
        let over = audio::CAPTURE_OVERFLOWS.load(Ordering::Relaxed);
        if under + over > 20 {
            checks.push(check(
                "warn",
                "Ta voix a eu des micro-coupures",
                format!(
                    "{} coupures depuis le lancement : le micro et le câble ne vont pas tout à fait à la même vitesse. Mets le micro et le câble sur la même fréquence (48000 Hz) dans Windows.",
                    under + over
                ),
                None,
            ));
        }
        if settings.strong_denoise && settings.noise_suppression && std::thread::available_parallelism().map_or(4, std::num::NonZero::get) < 4 {
            checks.push(check(
                "info",
                "Processeur modeste",
                "Si ta voix hache, passe la réduction de bruit sur « Légère ».",
                Some("settings:mic"),
            ));
        }
    }
    // Délai jusqu'à Discord, mesuré à la demande.
    if devices.vb_cable.is_some() && settings.virtual_device.is_some() {
        checks.push(check(
            "info",
            "Délai jusqu'à Discord",
            "Mesure le temps entre un son lancé et son arrivée dans le câble, là où Discord le prend. Discord ajoute ensuite son propre délai (réseau).",
            Some("measure"),
        ));
    }

    // Raccourcis et jeux en administrateur.
    if elevated::self_elevated() {
        checks.push(check(
            "info",
            "La soundboard tourne en administrateur",
            "Tes raccourcis marchent aussi dans les jeux lancés en administrateur. Glisser des fichiers depuis l'Explorateur ne marche pas dans ce mode : utilise « Ajouter ».",
            None,
        ));
    } else {
        let games = state.elevated_games.lock_ok().clone();
        if !games.is_empty() {
            checks.push(check(
                "warn",
                "Raccourcis bloqués dans un jeu",
                format!(
                    "{} tourne en administrateur : Windows n'y laisse pas passer les raccourcis d'une appli normale. Relance la soundboard en administrateur.",
                    games.iter().map(|g| format!("« {g} »")).collect::<Vec<_>>().join(", ")
                ),
                Some("admin"),
            ));
        }
    }
    let late = ready::LATE.load(Ordering::Relaxed);
    if late > 0 {
        checks.push(check(
            "warn",
            "Un son a eu un petit blanc",
            format!("{late} fois depuis le lancement, un son n'était pas encore prêt en mémoire : le PC était très occupé (jeu qui charge, antivirus…)."),
            None,
        ));
    }

    // Discord.
    match discord_running() {
        Some(true) => checks.push(check("ok", "Discord est lancé", "", None)),
        Some(false) => checks.push(check("warn", "Discord n'est pas lancé", "Lance Discord pour tester.", None)),
        None => {}
    }
    checks.push(check(
        "info",
        "Dans Discord (Paramètres → Voix et vidéo)",
        "Périphérique d'entrée : « CABLE Output ». Suppression du bruit : aucune (la soundboard s'en charge, Krisp couperait les sons). Annulation d'écho et contrôle automatique du gain : désactivés. Mode de saisie : détection de la voix, sensibilité réglée à la main assez bas.",
        None,
    ));

    // Volume.
    if !settings.normalize {
        checks.push(check(
            "warn",
            "Égalisation désactivée",
            "Certains sons risquent d'être beaucoup plus forts que d'autres.",
            Some("settings:sound"),
        ));
    }
    if settings.master_volume > 1.0 {
        checks.push(check(
            "warn",
            "Volume vers Discord au-dessus de 100 %",
            "Les sons risquent de couvrir les voix ; garde-le à 100 % ou moins.",
            Some("settings:sound"),
        ));
    }

    // Raccourcis.
    let hotkey_errors = warned(WARN_HOTKEY);
    if hotkey_errors.is_empty() {
        checks.push(check("ok", "Raccourcis", "Tous les raccourcis sont actifs.", None));
    } else {
        checks.push(check("warn", "Raccourcis indisponibles", hotkey_errors.join(" ; "), None));
    }

    // Fichiers des sons.
    let missing: Vec<&str> = config.sounds.iter().filter(|s| !s.path.exists()).map(|s| s.name.as_str()).collect();
    if missing.is_empty() {
        checks.push(check("ok", "Fichiers des sons", format!("{} sons, tous présents.", config.sounds.len()), None));
    } else {
        checks.push(check(
            "error",
            format!("{} son(s) introuvable(s)", missing.len()),
            format!("Fichier supprimé ou déplacé : {}. Supprime-les et ajoute-les à nouveau.", missing.join(", ")),
            None,
        ));
    }

    if settings.phone_enabled {
        let phone_errors = warned(WARN_PHONE);
        if phone_errors.is_empty() {
            checks.push(check("ok", "Page du téléphone", "Le serveur du téléphone tourne.", None));
        } else {
            checks.push(check("warn", "Page du téléphone", phone_errors.join(" ; "), Some("settings:remote")));
        }
    }

    checks.push(check(
        "info",
        "Tester comme tes potes l'entendent",
        "« Écouter le câble » te fait entendre exactement ce qui part dans Discord (sons et voix), le temps de jouer un son.",
        Some("listen"),
    ));
    Ok(checks)
}

#[tauri::command]
fn move_sound(state: State<AppState>, id: String, to: usize) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        if let Some(from) = config.sounds.iter().position(|s| s.id == id) {
            let sound = config.sounds.remove(from);
            let to = to.min(config.sounds.len());
            config.sounds.insert(to, sound);
        }
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Hors du fil de la fenêtre : rouvrir le casque, le câble et le micro (et
/// charger le débruiteur) prend jusqu'à quelques secondes, pendant lesquelles
/// la fenêtre et les raccourcis étaient figés.
#[tauri::command]
async fn update_settings(app: AppHandle, settings: Settings, take_hotkeys: Option<Vec<String>>) -> Result<Snapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        // Deux enregistrements à la suite passent l'un après l'autre.
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _one = ONE_AT_A_TIME.lock_ok();
        update_settings_now(&app, settings, &take_hotkeys.unwrap_or_default())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `take_hotkeys` : raccourcis repris à des sons (« Le prendre quand même »).
fn update_settings_now(app: &AppHandle, mut settings: Settings, take_hotkeys: &[String]) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    let phone_changed;
    let audio_changed;
    let room_changed;
    {
        let mut config = state.config.lock_ok();
        // Le code du téléphone ne se change que par « Nouveau code ».
        settings.phone_token = config.settings.phone_token.clone();
        // Tenus à jour par l'app elle-même (abonnements, partages, salon).
        settings.subscriptions = config.settings.subscriptions.clone();
        settings.published = config.settings.published.clone();
        settings.room_id = config.settings.room_id.clone();
        settings.mic_learned = config.settings.mic_learned.clone();
        // Bloqués par « Bloquer » (aussi depuis la fenêtre de l'extrait) :
        // la copie de l'interface peut être en retard et les débloquait.
        settings.room_blocked = config.settings.room_blocked.clone();
        settings.friend_volumes = config.settings.friend_volumes.clone();
        // Les sons programmés changent par leurs propres commandes (et
        // disparaissent quand ils sont partis) : la copie de l'interface
        // les ferait revenir.
        settings.scheduled = config.settings.scheduled.clone();
        settings.discord_undo = config.settings.discord_undo.clone();
        settings.setup_resume = config.settings.setup_resume.clone();
        // Volume et baisse du partage d'une appli : changés à chaud par
        // `app_share_tune` (la copie de l'interface peut être en retard).
        settings.app_share_volume = config.settings.app_share_volume;
        settings.app_share_auto_level = config.settings.app_share_auto_level;
        settings.app_share_duck_voice = config.settings.app_share_duck_voice;
        settings.app_share_duck_sound = config.settings.app_share_duck_sound;
        settings.app_share_duck_db = config.settings.app_share_duck_db;
        settings.app_share_attack_ms = config.settings.app_share_attack_ms;
        settings.app_share_release_ms = config.settings.app_share_release_ms;
        settings.app_share_notice_seen = config.settings.app_share_notice_seen;
        // Le câble est le micro par défaut de Windows (« Régler Discord pour
        // moi ») : « Par défaut » ferait écouter le câble à l'app, on garde
        // le vrai micro.
        if settings.mic_device.is_none() && settings.discord_undo.is_some() {
            settings.mic_device = config.settings.mic_device.clone();
        }
        settings.duck_level = settings.duck_level.clamp(0.1, 0.8);
        room_changed = (&config.settings.room_code, &config.settings.room_name)
            != (&settings.room_code, &settings.room_name);
        if settings.phone_enabled && settings.phone_token.is_empty() {
            settings.phone_token = phone::new_token();
        }
        settings.phone_port = settings.phone_port.max(1024);
        let old = &config.settings;
        phone_changed = (old.phone_enabled, old.phone_port, &old.phone_token)
            != (settings.phone_enabled, settings.phone_port, &settings.phone_token);
        audio_changed = audio_settings(old) != audio_settings(&settings);
        config.settings = settings.clone();
        for hk in take_hotkeys {
            config.free_sound_hotkey(hk, None);
        }
        state.save(&config)?;
    }
    if phone_changed {
        apply_phone(app);
    }
    replay::configure(settings.replay_enabled, settings.duck_enabled, settings.duck_level);
    if room_changed {
        extras::start_room(app);
    }
    let autostart = settings.launch_at_startup;
    // Relancer l'audio coupe les sons et le micro une seconde : seulement
    // si un réglage du son a changé (pas pour un raccourci ou une clé).
    // (ou pour réessayer quand un périphérique manquait).
    let audio_failed = state.warnings.lock_ok().iter().any(|w| w.starts_with(WARN_AUDIO));
    if audio_changed || audio_failed {
        apply_audio(&state, settings);
    }
    apply_autostart(app, autostart);
    register_hotkeys(app);
    Ok(state.snapshot())
}

/// Ce que le moteur audio lit dans les réglages.
fn audio_settings(s: &Settings) -> serde_json::Value {
    serde_json::json!([
        s.monitor_device, s.virtual_device, s.mic_device, s.mic_enabled, s.mic_volume,
        s.master_volume, s.monitor_volume, s.stop_previous, s.noise_suppression,
        s.strong_denoise, s.voice_gate, s.gate_auto, s.gate_threshold, s.voice_effect,
        s.voice_leveler, s.voice_eq, s.mic_calibration, s.far_voices,
    ])
}

/// Joue le son, ou l'arrête s'il est déjà en cours.
/// Hors du fil principal : calculer les effets d'un long son prend du temps
/// et gelait toute la fenêtre pendant ce temps.
#[tauri::command]
async fn play_sound(app: AppHandle, id: String) -> Result<PlayOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let sound = find_sound(&state, &id)?;
        if state.extras.room.target().is_some() {
            return extras::send_to_friend(&app, sound);
        }
        note_play(&state, &sound);
        state
            .audio
            .toggle(play_request(&state, &sound))
            .inspect_err(|e| journal::write(&format!("Lecture de « {} » : {e}", sound.name)))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Taille de l'interface (Réglages > Général, ou Ctrl + / Ctrl −).
#[tauri::command]
fn set_zoom(window: tauri::WebviewWindow, scale: f64) -> Result<(), String> {
    window.set_zoom(scale.clamp(0.5, 2.0)).map_err(|e| e.to_string())
}

/// Erreurs de l'interface (JavaScript), notées dans le journal.
#[tauri::command]
fn log_ui(message: String) {
    journal::write(&format!("Interface : {}", message.chars().take(500).collect::<String>()));
}

/// Rapport à copier-coller quand quelque chose ne marche pas.
#[tauri::command]
fn diagnostic_report(state: State<AppState>) -> String {
    let config = state.config.lock_ok().clone();
    let devices = state.devices.lock_ok().clone();
    let warnings = state.warnings.lock_ok().clone();
    let s = &config.settings;
    let missing = config.sounds.iter().filter(|x| !x.path.exists()).count();
    let opt = |o: &Option<String>| o.clone().unwrap_or_else(|| "par défaut".into());
    format!(
        "Soundboard v{}\n\
         Sons : {} (fichiers manquants : {missing})\n\
         Casque : {} | Câble : {} | Micro : {} (voix envoyée : {})\n\
         Par défaut : sortie {} / entrée {}\n\
         VB-Cable : {}\n\
         Débruitage : {} | Porte : {} | Effet : {:?}\n\
         Problèmes affichés :\n{}\n\n\
         Journal :\n{}",
        env!("CARGO_PKG_VERSION"),
        config.sounds.len(),
        opt(&s.monitor_device),
        opt(&s.virtual_device),
        opt(&s.mic_device),
        if s.mic_enabled { "oui" } else { "non" },
        opt(&devices.default_output),
        opt(&devices.default_input),
        devices.vb_cable.as_deref().unwrap_or("absent"),
        if !s.noise_suppression { "non" } else if s.strong_denoise { "fort" } else { "léger" },
        if s.voice_gate { "oui" } else { "non" },
        s.voice_effect,
        if warnings.is_empty() { "  aucun".to_string() } else { warnings.iter().map(|w| format!("  - {w}")).collect::<Vec<_>>().join("\n") },
        journal::tail(150),
    )
}

/// Pré-écoute dans le casque seulement, avec une découpe pas encore enregistrée.
#[tauri::command]
async fn preview_sound(
    app: AppHandle,
    id: String,
    start_ms: u64,
    end_ms: Option<u64>,
    cuts: Option<Vec<cuts::Cut>>,
    volume: f32,
    fx: Option<sound_fx::SoundFx>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut sound = find_sound(&state, &id)?;
        sound.start_ms = start_ms;
        sound.end_ms = end_ms;
        if let Some(c) = cuts {
            let total = sound.analysis.map_or(u64::MAX, |a| a.duration_ms);
            sound.cuts = cuts::clean(c, start_ms, end_ms.unwrap_or(total));
        }
        sound.volume = volume;
        // Pré-écoute jouée une seule fois : pas de boucle dans la durée.
        sound.looping = false;
        if let Some(fx) = fx {
            sound.fx = fx.sanitized();
        }
        let mut req = play_request(&state, &sound);
        req.id = audio::PREVIEW_ID.into();
        // Une seule lecture pour suivre le curseur, même pour un son en boucle,
        // et à son vrai volume (pas celui d'une musique de fond).
        req.looping = false;
        req.background = false;
        state.audio.preview(req)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn stop_preview(state: State<AppState>) {
    state.audio.stop_preview();
}

#[tauri::command]
async fn get_waveform(app: AppHandle, id: String) -> Result<Vec<f32>, String> {
    let state = app.state::<AppState>();
    if let Some(peaks) = state.waveforms.lock_ok().get(&id) {
        return Ok(peaks.clone());
    }
    let sound = find_sound(&state, &id)?;
    let peaks = tauri::async_runtime::spawn_blocking(move || analysis::waveform(&sound.path, 2400))
        .await
        .map_err(|e| e.to_string())??;
    state.waveforms.lock_ok().insert(id, peaks.clone());
    Ok(peaks)
}

#[tauri::command]
async fn search_online(
    app: AppHandle,
    source: Option<String>,
    query: String,
    page: Option<u32>,
) -> Result<Vec<OnlineSound>, String> {
    let page = page.unwrap_or(1);
    match source.as_deref() {
        Some("freesound") => {
            let key = app
                .state::<AppState>()
                .config
                
                .lock_ok()
                .settings
                .freesound_key
                .clone()
                .filter(|k| !k.trim().is_empty())
                .ok_or("Ajoute ta clé Freesound dans les réglages (⚙) pour chercher ici.")?;
            online::search_freesound(query.trim(), page, key.trim()).await
        }
        _ => online::search(query.trim(), page).await,
    }
}

#[tauri::command]
async fn add_online(app: AppHandle, name: String, url: String) -> Result<Snapshot, String> {
    let data = online::download(&url).await?;
    let state = app.state::<AppState>();
    let index = state.config.lock_ok().sounds.len();
    let sounds_dir = state.sounds_dir.clone();
    let sound = tauri::async_runtime::spawn_blocking(move || {
        store_sound(&data, "mp3", name, &sounds_dir, index)
    })
    .await
    .map_err(|e| e.to_string())??;
    {
        let mut config = state.config.lock_ok();
        config.sounds.push(sound);
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

#[tauri::command]
fn toggle_favorite(state: State<AppState>, id: String) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        let sound = config.sounds.iter_mut().find(|s| s.id == id).ok_or("son introuvable")?;
        sound.favorite = !sound.favorite;
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Range plusieurs sons d'un coup dans un onglet (aucun : « Sans onglet »).
#[tauri::command]
fn set_category(state: State<AppState>, ids: Vec<String>, category: Option<String>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        let category = clean_category(category);
        for sound in config.sounds.iter_mut().filter(|s| ids.contains(&s.id)) {
            sound.category = category.clone();
        }
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Enregistre la liste des onglets dans l'ordre voulu (création, réordonnancement).
#[tauri::command]
fn set_tabs(state: State<AppState>, names: Vec<String>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        let mut tabs: Vec<String> = Vec::new();
        for name in names.into_iter().filter_map(|n| clean_category(Some(n))) {
            if !tabs.contains(&name) {
                tabs.push(name);
            }
        }
        config.categories = tabs;
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Renomme un onglet (ses sons suivent) ; sans nouveau nom, le supprime :
/// ses sons passent « Sans onglet ».
#[tauri::command]
fn rename_tab(state: State<AppState>, old: String, new: Option<String>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        let new = clean_category(new);
        for sound in config.sounds.iter_mut().filter(|s| s.category.as_deref() == Some(old.as_str())) {
            sound.category = new.clone();
        }
        let mut tabs = std::mem::take(&mut config.categories);
        match &new {
            Some(name) => {
                // Fusion si le nouveau nom existe déjà.
                let exists = tabs.iter().any(|t| t == name && *t != old);
                if exists {
                    tabs.retain(|t| *t != old);
                } else if let Some(t) = tabs.iter_mut().find(|t| **t == old) {
                    *t = name.clone();
                } else {
                    tabs.push(name.clone());
                }
            }
            None => tabs.retain(|t| *t != old),
        }
        config.categories = tabs;
        config.move_tab_style(&old, new.as_deref());
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Emoji et couleur d'un onglet (vides : l'icône de dossier d'origine).
#[tauri::command]
fn set_tab_style(state: State<AppState>, name: String, emoji: Option<String>, color: Option<String>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        let style = config::TabStyle { emoji: clean_emoji(emoji), color: color.and_then(clean_color) };
        if let Some(name) = clean_category(Some(name)) {
            if style == config::TabStyle::default() {
                config.tab_styles.remove(&name);
            } else {
                config.tab_styles.insert(name, style);
            }
        }
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Un ajout par lien en cours. ✕ (`cancel_link_import`) lève son drapeau :
/// le téléchargement s'arrête et rien n'est ajouté.
struct LinkImport {
    app: AppHandle,
    cancel: Arc<AtomicBool>,
}

impl LinkImport {
    fn start(app: &AppHandle) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        app.state::<AppState>().imports.lock_ok().push(cancel.clone());
        LinkImport { app: app.clone(), cancel }
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
    fn check(&self) -> Result<(), String> {
        if self.cancelled() { Err(youtube::CANCELLED.into()) } else { Ok(()) }
    }
    /// Avancement (0 à 100) pour la barre de l'interface.
    fn progress(&self) -> impl Fn(f32) + Send + 'static {
        let app = self.app.clone();
        move |p: f32| {
            let _ = app.emit("link-progress", p.round().clamp(0.0, 100.0) as u32);
        }
    }
    /// Ajoute le son, sauf si l'ajout vient d'être annulé : son fichier est
    /// alors effacé. Vérifié sous le verrou de la config, pour qu'un ✕ ne
    /// tombe jamais entre la vérification et l'ajout.
    fn commit(&self, sound: Sound) -> Result<(), String> {
        let state = self.app.state::<AppState>();
        let mut config = state.config.lock_ok();
        if self.cancelled() {
            drop(config);
            let _ = fs::remove_file(&sound.path);
            return Err(youtube::CANCELLED.into());
        }
        config.sounds.push(sound);
        state.save(&config)
    }
}

impl Drop for LinkImport {
    fn drop(&mut self) {
        self.app.state::<AppState>().imports.lock_ok().retain(|f| !Arc::ptr_eq(f, &self.cancel));
    }
}

/// ✕ sur la barre d'ajout : arrête les ajouts par lien en cours.
#[tauri::command]
fn cancel_link_import(state: State<AppState>) {
    for flag in state.imports.lock_ok().iter() {
        flag.store(true, Ordering::SeqCst);
    }
}

/// Ajoute un son à partir d'un lien direct vers un fichier audio.
#[tauri::command]
async fn add_from_url(app: AppHandle, url: String) -> Result<Snapshot, String> {
    let import = LinkImport::start(&app);
    let (data, ext, name) = online::download_link(url.trim(), &import.cancel, import.progress()).await?;
    import.check()?;
    let state = app.state::<AppState>();
    let index = state.config.lock_ok().sounds.len();
    let sounds_dir = state.sounds_dir.clone();
    let sound = tauri::async_runtime::spawn_blocking(move || store_sound(&data, &ext, name, &sounds_dir, index))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|_| "ce lien ne mène pas à un fichier audio (il faut un lien direct vers un .mp3, .wav…)".to_string())?;
    import.commit(sound)?;
    Ok(state.snapshot())
}

#[derive(Serialize)]
struct AddedSound {
    id: String,
    snapshot: Snapshot,
}

/// Mots à chercher sur YouTube pour un morceau Spotify (titre + artiste).
#[tauri::command]
async fn spotify_query(url: String) -> Result<String, String> {
    spotify::track_query(&url).await
}

/// Ajoute l'audio d'une vidéo YouTube (yt-dlp est installé au premier usage).
#[tauri::command]
async fn add_from_youtube(app: AppHandle, url: String) -> Result<AddedSound, String> {
    let state = app.state::<AppState>();
    let _busy = Busy::take(&state.youtube_busy).ok_or("un son est déjà en train d'être récupéré : attends qu'il arrive")?;
    let import = LinkImport::start(&app);
    youtube_import(&app, url.trim().to_string(), &import).await
}

async fn youtube_import(app: &AppHandle, url: String, import: &LinkImport) -> Result<AddedSound, String> {
    let Some(site) = youtube::sound_site(&url) else {
        return Err("ce lien n'est pas une vidéo YouTube, Instagram, TikTok ou X".into());
    };
    let state = app.state::<AppState>();
    let data_dir = state.data_dir();
    let tools_dir = data_dir.join("tools");
    let status = |msg: &str| {
        let _ = app.emit("youtube-status", msg);
    };
    let exe = youtube::ensure(&tools_dir, status).await?;
    import.check()?;
    status(&format!("Récupération du son sur {site}…"));
    let work_dir = data_dir.join("youtube-tmp");
    let attempt = |ffmpeg: Option<PathBuf>| {
        let (exe, url, work_dir) = (exe.clone(), url.clone(), work_dir.clone());
        let (cancel, progress) = (import.cancel.clone(), import.progress());
        tauri::async_runtime::spawn_blocking(move || {
            youtube::update_if_stale(&exe);
            if cancel.load(Ordering::SeqCst) {
                return Err(youtube::CANCELLED.to_string());
            }
            youtube::download_audio(&exe, &url, &work_dir, ffmpeg.as_deref(), &cancel, progress)
        })
    };
    let first = attempt(None).await.map_err(|e| e.to_string())?;
    let youtube::WebSound { data, title, thumbnail } = match first {
        Err(e) if youtube::worth_retry(&e) && !import.cancelled() => {
            // Refus inattendu : yt-dlp à jour tout de suite (sans attendre le
            // jour suivant) et toute piste audio acceptée, convertie par ffmpeg.
            status("Nouvel essai : mise à jour de yt-dlp…");
            if let Err(err) = youtube::refresh(&tools_dir).await {
                crate::journal::write(&format!("yt-dlp non mis à jour ({err})"));
            }
            let ffmpeg = youtube::ensure_ffmpeg(&tools_dir, status).await.ok();
            import.check()?;
            status(&format!("Récupération du son sur {site}…"));
            attempt(ffmpeg).await.map_err(|e| e.to_string())??
        }
        other => other?,
    };
    import.check()?;
    let index = state.config.lock_ok().sounds.len();
    let sounds_dir = state.sounds_dir.clone();
    let sound = tauri::async_runtime::spawn_blocking(move || store_sound(&data, "m4a", title, &sounds_dir, index))
        .await
        .map_err(|e| e.to_string())??;
    let id = sound.id.clone();
    // La miniature de la vidéo illustre le son : bien plus sûr qu'un GIF
    // cherché d'après le titre, et sans clé GIPHY.
    let image = match &thumbnail {
        Some(url) => youtube::fetch_thumbnail(url).await,
        None => None,
    };
    import.commit(sound)?;
    if let Some(image) = image {
        if let Err(e) = store_image(&state, &id, image, None, "video") {
            journal::write(&format!("Miniature de la vidéo non gardée ({e})"));
        }
    }
    Ok(AddedSound {
        id,
        snapshot: state.snapshot(),
    })
}

#[derive(Serialize)]
struct ClipSound {
    id: String,
    /// Un son existait déjà pour ce passage : rien n'a été ajouté.
    existed: bool,
    snapshot: Snapshot,
}

/// Vidéo et passage (au dixième de seconde) d'un son tiré d'un extrait.
fn clip_origin(media: &str, start_s: f64, end_s: f64) -> String {
    format!("{media}#{:.1}-{:.1}", start_s.max(0.0), end_s.max(0.0))
}

/// Onglet « Envoyer » : le son du passage choisi d'une vidéo devient un son
/// de la soundboard (ffmpeg, installé la première fois si besoin), avec une
/// image du passage sur sa tuile. Sans `force`, un son déjà tiré du même
/// passage est renvoyé tel quel (`existed`).
#[tauri::command]
async fn clip_to_sound(
    app: AppHandle,
    media: String,
    start_s: f64,
    end_s: f64,
    name: String,
    category: Option<String>,
    force: bool,
    cuts: Option<Vec<cuts::Cut>>,
) -> Result<ClipSound, String> {
    let src = PathBuf::from(&media);
    if !src.is_file() {
        return Err("vidéo introuvable : choisis-la à nouveau".into());
    }
    let state = app.state::<AppState>();
    let start = start_s.max(0.0);
    let dur = if end_s > start { end_s - start } else { 30.0 };
    // Passages enlevés de la vidéo : le son les garde en réglage, donc on
    // peut encore les remettre dans sa fiche.
    let start_ms = (start * 1000.0) as u64;
    let cuts: Vec<cuts::Cut> = cuts::clean(cuts.unwrap_or_default(), start_ms, start_ms + (dur * 1000.0) as u64)
        .into_iter()
        .map(|c| cuts::Cut { from_ms: c.from_ms - start_ms, to_ms: c.to_ms - start_ms })
        .collect();
    let mut origin = clip_origin(&media, start_s, end_s);
    if !cuts.is_empty() {
        origin.push_str(&format!("-c{:x}", cuts::fingerprint(&cuts)));
    }
    if !force {
        let found = state.config.lock_ok().sounds.iter().find(|s| s.clip_origin.as_deref() == Some(origin.as_str())).map(|s| s.id.clone());
        if let Some(id) = found {
            return Ok(ClipSound { id, existed: true, snapshot: state.snapshot() });
        }
    }
    let data_dir = state.data_dir();
    let status = |msg: &str| {
        let _ = app.emit("youtube-status", msg);
    };
    let ff = youtube::ensure_ffmpeg(&data_dir.join("tools"), status).await?;
    let work_dir = data_dir.join("youtube-tmp");
    fs::create_dir_all(&work_dir).map_err(|e| e.to_string())?;
    let stamp = uuid::Uuid::new_v4().simple().to_string();
    let (out, frame) = (work_dir.join(format!("{stamp}.m4a")), work_dir.join(format!("{stamp}.jpg")));
    let index = state.config.lock_ok().sounds.len();
    let sounds_dir = state.sounds_dir.clone();
    let name = match name.trim() {
        "" => "Son de vidéo".to_string(),
        n => n.chars().take(60).collect(),
    };
    // Les vidéos du web gardent souvent leur son à part (« <nom>-son.m4a »).
    let audio = clip::video_sound(src.parent().unwrap_or(Path::new("")), &src);
    let (sound, image) = tauri::async_runtime::spawn_blocking(move || {
        let res = youtube::run_ffmpeg(&ff, youtube::cut_sound_args(&audio, start, dur, &out), &out)
            .and_then(|()| fs::read(&out).map_err(|e| e.to_string()))
            .and_then(|data| store_sound(&data, "m4a", name, &sounds_dir, index));
        let _ = fs::remove_file(&out);
        // L'image de la tuile : une image du début du passage (facultatif).
        let image = res.is_ok().then(|| {
            let at = start + (dur / 2.0).min(1.0);
            youtube::run_ffmpeg(&ff, youtube::frame_args(&src, at, &frame), &frame).ok().and_then(|()| fs::read(&frame).ok())
        });
        let _ = fs::remove_file(&frame);
        res.map(|s| (s, image.flatten()))
    })
    .await
    .map_err(|e| e.to_string())??;
    let id = sound.id.clone();
    {
        let mut config = state.config.lock_ok();
        config.sounds.push(Sound {
            category: clean_category(category),
            clip_origin: Some(origin),
            cuts,
            ..sound
        });
        state.save(&config)?;
    }
    if let Some(jpg) = image {
        if let Err(e) = store_image(&state, &id, (jpg, "jpg"), None, "chosen") {
            journal::write(&format!("Son tiré d'un extrait : image non gardée ({e})"));
        }
    }
    register_hotkeys(&app);
    Ok(ClipSound { id, existed: false, snapshot: state.snapshot() })
}

#[derive(Serialize)]
struct PhoneInfo {
    url: String,
    qr_svg: String,
    /// Réseau « public » pour Windows : à déconseiller (voir `phone`).
    public_network: bool,
}

#[tauri::command]
fn get_phone_info(state: State<AppState>) -> Result<Option<PhoneInfo>, String> {
    let settings = state.config.lock_ok().settings.clone();
    if !settings.phone_enabled || settings.phone_token.is_empty() {
        return Ok(None);
    }
    let url = phone::page_url(settings.phone_port, &settings.phone_token)
        .ok_or("adresse du PC sur le réseau introuvable (es-tu connecté en Wi-Fi ou en câble ?)")?;
    let qr_svg = phone::qr_svg(&url)?;
    Ok(Some(PhoneInfo { url, qr_svg, public_network: phone::on_public_network() }))
}

/// Change le code secret : les anciens liens du téléphone ne marchent plus.
#[tauri::command]
fn regenerate_phone_token(app: AppHandle, state: State<AppState>) -> Result<Snapshot, String> {
    {
        let mut config = state.config.lock_ok();
        config.settings.phone_token = phone::new_token();
        state.save(&config)?;
    }
    apply_phone(&app);
    Ok(state.snapshot())
}

#[tauri::command]
fn stop_all(app: AppHandle, state: State<AppState>) {
    state.audio.stop_all();
    clip::close(&app);
    extras::stop_sent(&app);
}

#[tauri::command]
fn open_freesound_key_page(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(FREESOUND_KEY_URL, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_mic_muted(app: AppHandle, muted: bool) {
    set_muted(&app, muted);
}

/// Joue un son au hasard de l'onglet affiché et renvoie son id.
#[tauri::command]
async fn play_random(app: AppHandle, category: Option<String>) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let Some(sound) = pick_random(&state, category.as_deref()) else {
            return Ok(None);
        };
        // Comme un son lancé à la main : chez le pote choisi dans le salon.
        if state.extras.room.target().is_some() {
            extras::send_to_friend(&app, sound.clone())?;
            return Ok(Some(sound.id));
        }
        note_play(&state, &sound);
        state.audio.toggle(play_request(&state, &sound))?;
        Ok(Some(sound.id))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Programme un son pour qu'il parte tout seul à `at_ms` (une seule fois).
#[tauri::command]
fn schedule_sound(app: AppHandle, sound_id: String, at_ms: u64) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    if at_ms <= now_ms() {
        return Err("Cette heure est déjà passée.".into());
    }
    {
        let mut config = state.config.lock_ok();
        if !config.sounds.iter().any(|s| s.id == sound_id) {
            return Err("son introuvable".into());
        }
        let list = &mut config.settings.scheduled;
        list.push(Scheduled { id: uuid::Uuid::new_v4().to_string(), sound_id, at_ms });
        list.sort_by_key(|s| s.at_ms);
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Annule un son programmé.
#[tauri::command]
fn unschedule_sound(app: AppHandle, id: String) -> Result<Snapshot, String> {
    let state = app.state::<AppState>();
    {
        let mut config = state.config.lock_ok();
        config.settings.scheduled.retain(|s| s.id != id);
        state.save(&config)?;
    }
    Ok(state.snapshot())
}

/// Allume ou éteint le mode Surprise.
#[tauri::command]
fn set_surprise(app: AppHandle, on: bool) -> Snapshot {
    let state = app.state::<AppState>();
    state.surprise_on.store(on, Ordering::SeqCst);
    start_surprise(&app);
    let _ = app.emit("surprise", on);
    state.snapshot()
}

#[tauri::command]
fn set_meter(state: State<AppState>, on: bool) {
    state.audio.set_meter(on);
}

/// « Partager une appli » : les applis qui ont du son (sans Discord ni la
/// soundboard). Une erreur claire si Windows est trop ancien.
#[tauri::command]
async fn app_share_apps() -> Result<Vec<appshare::AppEntry>, String> {
    tauri::async_runtime::spawn_blocking(appshare::list).await.map_err(|e| e.to_string())?
}

/// Lance le partage du son de l'appli `exe` dans le câble (donc Discord).
#[tauri::command]
async fn app_share_start(app: AppHandle, exe: String, pid: Option<u32>) -> Result<audio::ShareStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let status = match state.audio.share_start(exe, pid) {
            Ok(status) => status,
            Err(e) => {
                // L'ancien partage (s'il y en avait un) est coupé aussi.
                if state.share_active.swap(false, Ordering::Relaxed) {
                    register_hotkeys(&app);
                }
                return Err(e);
            }
        };
        journal::write(&format!("Partage d'une appli : {} en direct", status.app.as_deref().unwrap_or("?")));
        state.share_active.store(true, Ordering::Relaxed);
        {
            let mut config = state.config.lock_ok();
            if !config.settings.app_share_notice_seen {
                config.settings.app_share_notice_seen = true;
                let _ = state.save(&config);
            }
        }
        register_hotkeys(&app);
        Ok(status)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Coupe le partage tout de suite : la voie « Musique » se tait au bloc
/// suivant (5 ms), avant même que le raccourci ne soit rendu.
fn share_stop_now(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.audio.share_stop();
    if state.share_active.swap(false, Ordering::Relaxed) {
        journal::write("Partage d'une appli : coupé");
        let app = app.clone();
        std::thread::spawn(move || register_hotkeys(&app));
    }
}

#[tauri::command]
fn app_share_stop(app: AppHandle) {
    share_stop_now(&app);
}

#[tauri::command]
fn app_share_status(state: State<AppState>) -> audio::ShareStatus {
    state.audio.share_status()
}

/// Niveau du partage envoyé toutes les 100 ms (« app-share ») tant que la
/// fenêtre qui l'affiche est ouverte.
#[tauri::command]
fn app_share_meter(state: State<AppState>, on: bool) {
    state.audio.set_share_meter(on);
}

/// Volume et baisse automatique du partage, changés à chaud (sans rouvrir
/// l'audio) et gardés pour la prochaine fois.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ShareTune {
    volume: Option<f32>,
    auto_level: Option<bool>,
    duck_voice: Option<bool>,
    duck_sound: Option<bool>,
    duck_db: Option<f32>,
    attack_ms: Option<u32>,
    release_ms: Option<u32>,
}

#[tauri::command]
fn app_share_tune(state: State<AppState>, tune: ShareTune) -> Result<(), String> {
    let mut config = state.config.lock_ok();
    let s = &mut config.settings;
    if let Some(v) = tune.volume {
        s.app_share_volume = v.clamp(0.0, 2.0);
        state.audio.share_volume(s.app_share_volume);
    }
    if let Some(v) = tune.auto_level {
        s.app_share_auto_level = v;
    }
    if let Some(v) = tune.duck_voice {
        s.app_share_duck_voice = v;
    }
    if let Some(v) = tune.duck_sound {
        s.app_share_duck_sound = v;
    }
    if let Some(v) = tune.duck_db {
        s.app_share_duck_db = v.clamp(3.0, 24.0);
    }
    if let Some(v) = tune.attack_ms {
        s.app_share_attack_ms = v.clamp(20, 1000);
    }
    if let Some(v) = tune.release_ms {
        s.app_share_release_ms = v.clamp(100, 3000);
    }
    state.audio.share_tune(audio::share_params(s));
    state.save(&config)
}

#[tauri::command]
async fn check_update() -> Result<Option<UpdateInfo>, String> {
    online::check_update().await
}

/// Télécharge la nouvelle version, l'installe par-dessus et relance l'app.
/// La mise à jour est vérifiée avec la clé publique de `tauri.conf.json` :
/// seule une version signée par le projet est acceptée.
#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| format!("vérification impossible : {e}"))?
        .ok_or("cette version ne peut pas s'installer toute seule, télécharge-la depuis la page")?;
    let state = app.state::<AppState>();
    state.audio.stop_all();
    // L'installeur ferme l'appli sans passer par la sortie normale.
    state.flush_plays();
    // Avancement affiché dans l'appli (un message par pour cent).
    let progress = app.clone();
    let mut done = 0u64;
    let mut shown = None;
    let bytes = update
        .download(
            move |chunk, total| {
                done += chunk as u64;
                let percent = total.filter(|t| *t > 0).map(|t| (done * 100 / t).min(100));
                if percent != shown {
                    shown = percent;
                    let _ = progress.emit("update-progress", serde_json::json!({ "percent": percent, "done": done }));
                }
            },
            || {},
        )
        .await
        .map_err(|e| format!("mise à jour impossible : {e}"))?;
    // Windows peut refuser de lancer l'installeur tout juste téléchargé
    // (« os error 5 ») tant que l'antivirus l'analyse : on réessaie un peu.
    // En cas de succès, `install` ferme l'appli et l'installeur la relance.
    for wait_ms in [0, 2000, 4000] {
        std::thread::sleep(std::time::Duration::from_millis(wait_ms));
        match update.install(&bytes) {
            Ok(()) => app.restart(),
            Err(e) if access_denied(&e) => continue,
            Err(e) => return Err(format!("mise à jour impossible : {e}")),
        }
    }
    // Toujours bloqué : on pose l'installeur dans Téléchargements pour que
    // la personne le lance elle-même.
    Err(match save_installer(&app, &update.version, &bytes) {
        Some(path) => {
            let _ = app.opener().reveal_item_in_dir(&path);
            "Windows (sans doute l'antivirus) a bloqué l'installation. L'installeur est dans tes Téléchargements : \
             quitte Soundboard (clic droit sur l'icône près de l'horloge, Quitter) puis double-clique dessus."
                .to_string()
        }
        None => "Windows (sans doute l'antivirus) a bloqué l'installation. Clique sur « Télécharger » pour l'installer à la main.".to_string(),
    })
}

/// « Accès refusé » (os error 5) au lancement de l'installeur.
fn access_denied(e: &tauri_plugin_updater::Error) -> bool {
    matches!(e, tauri_plugin_updater::Error::Io(io) if io.raw_os_error() == Some(5))
}

/// Écrit l'installeur téléchargé dans le dossier Téléchargements.
fn save_installer(app: &AppHandle, version: &str, bytes: &[u8]) -> Option<PathBuf> {
    // Seul un installeur .exe (commence par « MZ ») se lance d'un double-clic.
    if !bytes.starts_with(b"MZ") {
        return None;
    }
    let path = app.path().download_dir().ok()?.join(format!("Soundboard_{version}_x64-setup.exe"));
    fs::write(&path, bytes).ok()?;
    Some(path)
}

#[tauri::command]
fn open_release_page(app: AppHandle, url: String) -> Result<(), String> {
    // On n'ouvre que les pages de versions du projet.
    let url = if url.starts_with(online::RELEASES_PAGE) {
        url
    } else {
        online::RELEASES_PAGE.to_string()
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Description d'un son dans un pack (`pack.json`).
#[derive(Serialize, Deserialize)]
struct PackSound {
    name: String,
    file: String,
    #[serde(default)]
    hotkey: Option<String>,
    #[serde(default = "one")]
    volume: f32,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    start_ms: u64,
    #[serde(default)]
    end_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cuts: Vec<cuts::Cut>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    looping: bool,
    #[serde(default)]
    emoji: Option<String>,
    #[serde(default)]
    favorite: bool,
    #[serde(default)]
    keep_playing: bool,
    #[serde(default)]
    fx: sound_fx::SoundFx,
}

fn one() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize)]
struct Pack {
    sounds: Vec<PackSound>,
}

const PACK_MAX_FILE: u64 = 20 * 1024 * 1024;
const PACK_MAX_TOTAL: u64 = 500 * 1024 * 1024;

fn write_pack(dest: &Path, sounds: &[Sound]) -> Result<usize, String> {
    config::write_whole(dest, |file| write_pack_to(file, sounds))
}

fn write_pack_to(file: fs::File, sounds: &[Sound]) -> Result<usize, String> {
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    let mut pack = Pack { sounds: vec![] };
    for (i, s) in sounds.iter().enumerate() {
        let Ok(data) = fs::read(&s.path) else { continue };
        let ext = s.path.extension().and_then(|e| e.to_str()).unwrap_or("mp3");
        let name = format!("sounds/{i}.{ext}");
        zip.start_file(name.as_str(), options).map_err(|e| e.to_string())?;
        zip.write_all(&data).map_err(|e| e.to_string())?;
        pack.sounds.push(PackSound {
            name: s.name.clone(),
            file: name,
            hotkey: s.hotkey.clone(),
            volume: s.volume,
            color: Some(s.color.clone()),
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            cuts: s.cuts.clone(),
            category: s.category.clone(),
            looping: s.looping,
            emoji: s.emoji.clone(),
            favorite: s.favorite,
            keep_playing: s.keep_playing,
            fx: s.fx,
        });
    }
    zip.start_file("pack.json", options).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(&pack).map_err(|e| e.to_string())?;
    zip.write_all(&json).map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;
    Ok(pack.sounds.len())
}

/// Lit un pack et range ses sons. Les raccourcis déjà pris sont ignorés.
/// Sons ajoutés, erreurs, empreintes de tous les sons du pack, nombre de sons
/// pas remis en double.
type PackRead = (Vec<Sound>, Vec<String>, Vec<String>, usize);

/// `skip` : sons déjà présents (empreintes), pas réimportés. Renvoie aussi
/// les empreintes de tous les sons du pack.
fn read_pack(
    src: &Path,
    config: &Config,
    sounds_dir: &Path,
    skip: &std::collections::HashSet<String>,
) -> Result<PackRead, String> {
    let file = fs::File::open(src).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| "ce fichier n'est pas un pack de sons".to_string())?;
    let pack: Pack = {
        let mut entry = zip
            .by_name("pack.json")
            .map_err(|_| "pack.json absent : ce n'est pas un pack de sons".to_string())?;
        let mut json = String::new();
        entry
            .by_ref()
            .take(1024 * 1024)
            .read_to_string(&mut json)
            .map_err(|e| e.to_string())?;
        serde_json::from_str(&json).map_err(|e| format!("pack.json illisible : {e}"))?
    };

    let mut used: Vec<String> = config.sounds.iter().filter_map(|s| s.hotkey.clone()).collect();
    used.extend(
        [
            &config.settings.stop_hotkey,
            &config.settings.mute_hotkey,
            &config.settings.random_hotkey,
            &config.settings.replay_hotkey,
            &config.settings.bleep_hotkey,
            &config.settings.app_share_hotkey,
        ]
            .into_iter()
            .flatten()
            .cloned(),
    );
    let mut added = Vec::new();
    let mut errors = Vec::new();
    let mut keys = Vec::new();
    let mut skipped = 0;
    let mut seen = std::collections::HashSet::new();
    let mut total = 0u64;
    for (i, p) in pack.sounds.into_iter().enumerate() {
        let ext = Path::new(&p.file)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            .unwrap_or_default();
        if !AUDIO_EXTENSIONS.contains(&ext.as_str()) {
            errors.push(format!("{} : format non pris en charge", p.name));
            continue;
        }
        let data = match zip.by_name(&p.file) {
            Ok(entry) => {
                let mut data = Vec::new();
                let read = entry.take(PACK_MAX_FILE + 1).read_to_end(&mut data);
                if read.is_err() || data.len() as u64 > PACK_MAX_FILE {
                    errors.push(format!("{} : fichier illisible ou trop gros", p.name));
                    continue;
                }
                data
            }
            Err(_) => {
                errors.push(format!("{} : fichier absent du pack", p.name));
                continue;
            }
        };
        let key = share::key_of(&data);
        // Déjà sur le PC, ou deux fois dans ce pack : pas de son en double.
        // Le même fichier sous un autre nom ou avec une autre découpe est un
        // autre son : il reste.
        let same = serde_json::json!([key, p.name, p.start_ms, p.end_ms, p.cuts, p.fx]).to_string();
        keys.push(key.clone());
        if skip.contains(&key) || !seen.insert(same) {
            skipped += 1;
            continue;
        }
        total += data.len() as u64;
        if total > PACK_MAX_TOTAL {
            errors.push("pack trop gros : la suite n'a pas été importée".into());
            break;
        }
        let name: String = p.name.chars().take(80).collect();
        match store_sound(&data, &ext, name, sounds_dir, config.sounds.len() + i) {
            Ok(mut sound) => {
                sound.hotkey = p.hotkey.filter(|h| !h.is_empty() && !used.contains(h) && !blocks_typing(h));
                if let Some(h) = &sound.hotkey {
                    used.push(h.clone());
                }
                sound.volume = p.volume.clamp(0.0, 2.0);
                if let Some(c) = p.color.filter(|c| c.starts_with('#') && c.len() <= 9) {
                    sound.color = c;
                }
                let total_ms = sound.analysis.map(|a| a.duration_ms).unwrap_or(u64::MAX);
                sound.start_ms = p.start_ms.min(total_ms);
                sound.end_ms = p.end_ms.filter(|&e| e < total_ms && e > sound.start_ms);
                sound.cuts = cuts::clean(p.cuts, sound.start_ms, sound.end_ms.unwrap_or(total_ms));
                sound.category = clean_category(p.category);
                sound.looping = p.looping;
                sound.emoji = clean_emoji(p.emoji);
                sound.favorite = p.favorite;
                sound.keep_playing = p.keep_playing;
                sound.fx = p.fx.sanitized();
                added.push(sound);
            }
            Err(e) => errors.push(format!("{} : {e}", p.name)),
        }
    }
    Ok((added, errors, keys, skipped))
}

/// Raccourci sans Ctrl, Alt ni Win sur une touche d'écriture : il bloquerait
/// cette touche dans toutes les applis (même règle que l'interface).
fn blocks_typing(hotkey: &str) -> bool {
    let parts: Vec<&str> = hotkey.split('+').collect();
    if parts.iter().any(|p| matches!(*p, "Ctrl" | "Control" | "Alt" | "Super" | "Meta" | "Cmd")) {
        return false;
    }
    let key = parts.last().copied().unwrap_or("");
    key.starts_with("Key")
        || key.starts_with("Digit")
        || matches!(
            key,
            "Space" | "Enter" | "Backspace" | "Backquote" | "Minus" | "Equal" | "BracketLeft" | "BracketRight"
                | "Backslash" | "Semicolon" | "Quote" | "Comma" | "Period" | "Slash" | "IntlBackslash"
        )
}

/// Enregistre les sons (d'un onglet, tous, un seul avec `id`, ou une
/// sélection avec `ids`) dans un .zip à partager.
#[tauri::command]
async fn export_pack(
    app: AppHandle,
    category: Option<String>,
    id: Option<String>,
    ids: Option<Vec<String>>,
) -> Result<Option<usize>, String> {
    let state = app.state::<AppState>();
    let mut sounds: Vec<Sound> = state
        .config
        .lock_ok()
        .sounds
        .iter()
        .filter(|s| match (&id, &ids) {
            (Some(id), _) => &s.id == id,
            (None, Some(ids)) => ids.contains(&s.id),
            (None, None) => category.is_none() || s.category == category,
        })
        .cloned()
        .collect();
    if sounds.is_empty() {
        return Err("aucun son à exporter".into());
    }
    // Un son partagé seul arrive chez le pote dans « Tous », sans le
    // raccourci ni l'étoile de celui qui partage.
    let single = id.is_some().then(|| sounds[0].name.clone());
    if single.is_some() {
        let s = &mut sounds[0];
        (s.category, s.hotkey, s.favorite) = (None, None, false);
    }
    let file_name = format!(
        "{}.zip",
        single.as_deref().or(category.as_deref()).unwrap_or("Soundboard").replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_")
    );
    let Some(dest) = app
        .dialog()
        .file()
        .set_title("Exporter un pack de sons")
        .set_file_name(file_name)
        .add_filter("Pack de sons", &["zip"])
        .blocking_save_file()
        .and_then(|f| f.into_path().ok())
    else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || write_pack(&dest, &sounds))
        .await
        .map_err(|e| e.to_string())?
        .map(Some)
}

#[derive(Serialize)]
struct ImportResult {
    added: usize,
    /// Sons du pack déjà dans la soundboard (pack ouvert deux fois) : pas remis.
    skipped: usize,
    errors: Vec<String>,
    snapshot: Snapshot,
}

#[tauri::command]
async fn import_pack(app: AppHandle, path: Option<String>) -> Result<Option<ImportResult>, String> {
    // `path` : fichier glissé sur la fenêtre ; sinon on demande lequel.
    let Some(src) = path.map(PathBuf::from).or_else(|| app
        .dialog()
        .file()
        .set_title("Importer un pack de sons")
        .add_filter("Pack de sons", &["zip"])
        .blocking_pick_file()
        .and_then(|f| f.into_path().ok()))
    else {
        return Ok(None);
    };
    let state = app.state::<AppState>();
    let config = state.config.lock_ok().clone();
    let sounds_dir = state.sounds_dir.clone();
    // Le même pack ouvert deux fois ne met pas tous ses sons en double.
    // Un son dont le fichier a disparu ne compte pas : le pack le ramène.
    let have: std::collections::HashSet<String> =
        config.sounds.iter().filter(|s| s.path.exists()).filter_map(|s| s.pack_key.clone()).collect();
    let known: std::collections::HashSet<String> = config.sounds.iter().map(|s| s.id.clone()).collect();
    let (added, errors, _, mut skipped) =
        tauri::async_runtime::spawn_blocking(move || read_pack(&src, &config, &sounds_dir, &have))
            .await
            .map_err(|e| e.to_string())??;
    let count = {
        let mut config = state.config.lock_ok();
        // Deux imports du même pack en même temps (double-clic) : le second
        // n'ajoute rien.
        let (added, late): (Vec<Sound>, Vec<Sound>) = added
            .into_iter()
            .partition(|s| !config.sounds.iter().any(|c| !known.contains(&c.id) && c.pack_key.is_some() && c.pack_key == s.pack_key));
        for s in &late {
            let _ = fs::remove_file(&s.path);
        }
        skipped += late.len();
        let count = added.len();
        config.sounds.extend(added);
        state.save(&config)?;
        count
    };
    register_hotkeys(&app);
    Ok(Some(ImportResult {
        added: count,
        skipped,
        errors,
        snapshot: state.snapshot(),
    }))
}

/// Sauvegarde complète (sons, images, réglages) dans un seul fichier.
#[tauri::command]
async fn export_backup(app: AppHandle) -> Result<Option<usize>, String> {
    let Some(dest) = app
        .dialog()
        .file()
        .set_title("Sauvegarder toute ma soundboard")
        .set_file_name("Soundboard-sauvegarde.zip")
        .add_filter("Sauvegarde", &["zip"])
        .blocking_save_file()
        .and_then(|f| f.into_path().ok())
    else {
        return Ok(None);
    };
    let config = app.state::<AppState>().config.lock_ok().clone();
    let extra = app.path().app_config_dir().map(|d| display::backup_files(&d)).unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || backup::write(&dest, &config, &extra))
        .await
        .map_err(|e| e.to_string())?
        .map(Some)
}

/// Remplace la soundboard actuelle par une sauvegarde.
#[tauri::command]
async fn import_backup(app: AppHandle, path: Option<String>) -> Result<Option<Snapshot>, String> {
    let Some(src) = path.map(PathBuf::from).or_else(|| app
        .dialog()
        .file()
        .set_title("Restaurer une sauvegarde")
        .add_filter("Sauvegarde", &["zip"])
        .blocking_pick_file()
        .and_then(|f| f.into_path().ok()))
    else {
        return Ok(None);
    };
    let state = app.state::<AppState>();
    let (sounds_dir, images) = (state.sounds_dir.clone(), images_dir(&state));
    // Avant d'écrire : sous Windows, un son en cours de lecture est verrouillé
    // et ne pourrait pas être remplacé (il disparaîtrait de la restauration).
    state.audio.stop_all();
    let (restored, look) = tauri::async_runtime::spawn_blocking(move || {
        backup::read(&src, &sounds_dir, &images).map(|config| (config, backup::read_display(&src)))
    })
    .await
    .map_err(|e| e.to_string())??;
    empty_trash(&state);
    let settings = restored.settings.clone();
    {
        let mut config = state.config.lock_ok();
        // L'identité de ce PC dans le salon reste la sienne (une sauvegarde
        // venue d'un autre PC donnerait sinon deux membres au même nom
        // interne, qui se volent les sons).
        let room_id = std::mem::take(&mut config.settings.room_id);
        // La soundboard d'avant reste sur le disque, au cas où.
        let _ = fs::copy(&state.config_path, state.config_path.with_extension("avant-restauration.json"));
        *config = restored;
        if !room_id.is_empty() {
            config.settings.room_id = room_id;
        }
        state.save(&config)?;
    }
    if let (Some((text, images)), Ok(dir)) = (look, app.path().app_config_dir()) {
        display::restore(&dir, &text, images);
    }
    state.waveforms.lock_ok().clear();
    journal::write("Sauvegarde restaurée");
    replay::configure(settings.replay_enabled, settings.duck_enabled, settings.duck_level);
    // « Lancer avec Windows » de la sauvegarde : appliqué à Windows aussi
    // (la case était cochée sans que l'appli démarre, ou l'inverse).
    apply_autostart(&app, settings.launch_at_startup);
    apply_audio(&state, settings);
    register_hotkeys(&app);
    apply_phone(&app);
    // Le salon de la sauvegarde (code, nom) est rejoint tout de suite.
    extras::start_room(&app);
    measure_segments(app.clone());
    Ok(Some(state.snapshot()))
}

/// Nature d'un .zip glissé sur la fenêtre : « pack », « backup » ou rien.
#[tauri::command]
fn zip_kind(path: String) -> Option<&'static str> {
    let file = fs::File::open(path).ok()?;
    let zip = zip::ZipArchive::new(file).ok()?;
    let has = |name: &str| zip.file_names().any(|n| n == name);
    if has(backup::CONFIG_ENTRY) {
        Some("backup")
    } else if has("pack.json") {
        Some("pack")
    } else {
        None
    }
}

#[tauri::command]
fn open_vb_cable_page(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(VB_CABLE_URL, None::<&str>)
        .map_err(|e| e.to_string())
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Ouvrir la soundboard", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "Tout arrêter", true, None::<&str>)?;
    let muted = app.state::<AppState>().mic_muted.load(Ordering::Relaxed);
    let mic = CheckMenuItem::with_id(app, "mic", "Micro coupé", true, muted, None::<&str>)?;
    let launch = app.state::<AppState>().config.lock_ok().settings.launch_at_startup;
    let autostart = CheckMenuItem::with_id(app, "autostart", "Lancer avec Windows", true, launch, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &stop, &mic, &autostart, &quit])?;
    app.manage(TrayMic(mic));
    app.manage(TrayAutostart(autostart));
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("Soundboard")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_window(app),
            "stop" => {
                app.state::<AppState>().audio.stop_all();
                clip::close(app);
                extras::stop_sent(app);
            }
            "mic" => {
                let muted = !app.state::<AppState>().mic_muted.load(Ordering::Relaxed);
                set_muted(app, muted);
            }
            "autostart" => toggle_autostart(app),
            "quit" => {
                if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
                    winpos::save(&w);
                }
                app.exit(0)
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Relancée en administrateur : l'ancienne doit être fermée d'abord.
    elevated::wait_for_previous();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // Une seule instance, sinon les raccourcis globaux se marchent dessus.
            show_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![MINIMIZED_ARG]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    // Déjà vu par le crochet clavier : c'est la même pression.
                    if event.state() == ShortcutState::Pressed && !keyhook::seen_by_hook(shortcut.id()) {
                        on_hotkey(app, shortcut.id());
                    }
                })
                .build(),
        )
        .setup(|app| {
            quiet_error_boxes();
            journal::init(app.path().app_data_dir()?);
            let config_path = app.path().app_config_dir()?.join("config.json");
            let sounds_dir = app.path().app_data_dir()?.join("sounds");
            let (mut config, config_note) = Config::load(&config_path);
            let devices = audio::list_devices();

            // Premier lancement : si VB-Cable est déjà installé, on le choisit d'office.
            if config.settings.virtual_device.is_none() {
                config.settings.virtual_device = devices.vb_cable.clone();
            }

            let handle = app.handle().clone();
            let audio = AudioHandle::spawn(move |event| match event {
                AudioEvent::Playing(status) => {
                    if let Some(state) = handle.try_state::<AppState>() {
                        *state.playing_ids.lock_ok() = status
                            .iter()
                            .filter(|s| s.id != audio::PREVIEW_ID)
                            .map(|s| s.id.clone())
                            .collect();
                        *state.playing_now.lock_ok() = status.iter().filter(|s| s.id != audio::PREVIEW_ID).cloned().collect();
                    }
                    let _ = handle.emit("playing", status);
                }
                AudioEvent::Mic(level) => {
                    let _ = handle.emit("mic-level", level);
                }
                AudioEvent::Share(status) => {
                    let _ = handle.emit("app-share", status);
                }
                AudioEvent::Reopened(stream, result) => {
                    journal::write(&format!("Audio : le {stream} ne répondait plus (veille ou pilote), audio rouvert"));
                    let handle = handle.clone();
                    std::thread::spawn(move || {
                        let Some(state) = handle.try_state::<AppState>() else { return };
                        let ok = result.is_ok();
                        state.set_warnings(WARN_AUDIO, result.err().map_or_else(Vec::new, |e| e.lines().map(String::from).collect()));
                        if ok {
                            let _ = handle.emit("audio-restarted", stream);
                        }
                        let _ = handle.emit("snapshot", state.snapshot());
                    });
                }
                AudioEvent::Learned(device, speech_db) => {
                    // Hors du fil audio : il ne doit attendre ni les
                    // réglages ni le disque.
                    let handle = handle.clone();
                    std::thread::spawn(move || {
                        if let Some(state) = handle.try_state::<AppState>() {
                            let mut config = state.config.lock_ok();
                            config.settings.mic_learned = Some(config::MicLearned { device, speech_db });
                            let _ = state.save(&config);
                        }
                    });
                }
            });

            let state = AppState {
                config: Mutex::new(config),
                config_path,
                sounds_dir,
                audio,
                hotkeys: Mutex::new(HashMap::new()),
                warnings: Mutex::new(Vec::new()),
                mic_muted: AtomicBool::new(false),
                youtube_busy: AtomicBool::new(false),
                imports: Mutex::new(Vec::new()),
                phone: Mutex::new(None),
                devices: Mutex::new(devices),
                waveforms: Mutex::new(HashMap::new()),
                playing_ids: Mutex::new(Vec::new()),
                playing_now: Mutex::new(Vec::new()),
                last_random: Mutex::new(None),
                trash: Mutex::new(Vec::new()),
                surprise_on: AtomicBool::new(false),
                share_active: AtomicBool::new(false),
                surprise_gen: AtomicU64::new(0),
                extras: Default::default(),
                clips: Default::default(),
                rev: AtomicU64::new(0),
                config_file: Default::default(),
                plays_dirty: AtomicBool::new(false),
                elevated_games: Mutex::new(Vec::new()),
            };
            empty_trash(&state);
            if let Some(note) = config_note {
                state.set_warnings(WARN_CONFIG, vec![note]);
            }
            app.manage(state);
            let handle = app.handle().clone();
            keyhook::start(move |id| on_hotkey(&handle, id));
            watch_schedule(app.handle().clone());
            watch_game_keys(app.handle().clone());
            register_hotkeys(app.handle());
            // Ouvrir le casque, le câble et le micro (et charger le
            // débruiteur) prend du temps : la fenêtre s'affiche sans attendre.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let state = handle.state::<AppState>();
                // Réglages du moment : ils ont pu changer entre-temps.
                let settings = state.config.lock_ok().settings.clone();
                apply_audio(&state, settings);
                // Avant la mise à jour des packs, qui range de nouveaux fichiers.
                check_orphans(&state);
                let _ = handle.emit("snapshot", state.snapshot());
                watch_devices(handle.clone());
                // Les mesures de volume en retard passent après l'audio, une
                // à la fois, pour ne pas ralentir l'ouverture.
                extras::start(&handle);
                analyze_missing(&handle);
                measure_segments(handle.clone());
            });
            // Avant l'icône, dont le menu montre ce réglage (lecture du
            // registre : instantané).
            let launch = app.state::<AppState>().config.lock_ok().settings.launch_at_startup;
            sync_autostart(app.handle(), launch);
            build_tray(app.handle())?;
            apply_phone(app.handle());

            // Lancé avec Windows : on reste discret près de l'horloge, sans
            // même charger la fenêtre (voir `create_main_window`).
            // Sauf pour finir « Tout préparer » après le redémarrage.
            if !std::env::args().any(|a| a == MINIMIZED_ARG) || vbcable::resume_pending(app.handle()) {
                reveal(&create_main_window(app.handle())?);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // L'extrait ne doit jamais prendre la main : on la rend au jeu.
            if let WindowEvent::Focused(true) = event {
                if clip::is_clip_window(window.label()) {
                    clip::give_focus_back();
                }
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                // La fenêtre des extraits se ferme simplement (sans quitter l'app).
                if clip::is_clip_window(window.label()) {
                    return;
                }
                if let Some(w) = window.app_handle().get_webview_window(window.label()) {
                    winpos::save(&w);
                }
                let state = window.state::<AppState>();
                let to_tray = state.config.lock_ok().settings.close_to_tray;
                if to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                    if let Some(w) = window.app_handle().get_webview_window(window.label()) {
                        webview_low_memory(&w, true);
                    }
                    release_window_later(window.app_handle());
                } else {
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            set_discord_volume,
            app_share_apps,
            app_share_start,
            app_share_stop,
            app_share_status,
            app_share_meter,
            app_share_tune,
            whats_new,
            magic_watch::magic_status,
            refresh_devices,
            add_sounds,
            pick_sounds,
            update_sound,
            edit_sounds,
            stop_sound,
            remove_sounds,
            recover_sounds,
            restore_sound,
            export_backup,
            import_backup,
            zip_kind,
            replace_sound_file,
            log_ui,
            set_zoom,
            display::load_display,
            display::save_display,
            display::load_background,
            display::save_background,
            display::export_display,
            display::import_display,
            diagnostic_report,
            move_sound,
            update_settings,
            play_sound,
            preview_sound,
            stop_preview,
            get_waveform,
            search_online,
            add_online,
            stop_all,
            open_vb_cable_page,
            relaunch_as_admin,
            measure_delay,
            vbcable::install_vb_cable,
            vbcable::restart_windows,
            vbcable::take_setup_resume,
            discord::setup_discord,
            discord::undo_discord,
            discord::open_discord_voice,
            discord::set_cable_48k,
            test_chime,
            open_freesound_key_page,
            open_giphy_key_page,
            search_images,
            set_sound_image,
            pick_sound_image,
            clear_sound_image,
            auto_images,
            redo_images_count,
            redo_auto_images,
            suggest_images,
            import_play_counts,
            reset_stats,
            listen_cable,
            hear_myself,
            calibrate_voice,
            open_recordings,
            run_diagnostics,
            get_phone_info,
            regenerate_phone_token,
            set_mic_muted,
            toggle_favorite,
            set_category,
            set_tabs,
            rename_tab,
            set_tab_style,
            add_from_url,
            cancel_link_import,
            add_from_youtube,
            clip_to_sound,
            spotify_query,
            play_random,
            set_surprise,
            schedule_sound,
            unschedule_sound,
            set_meter,
            check_update,
            install_update,
            open_release_page,
            export_pack,
            import_pack,
            extras::save_replay,
            extras::mic_record_start,
            extras::mic_record_stop,
            extras::tts_voices,
            extras::tts_say,
            extras::tts_create,
            extras::subscribe_pack,
            extras::unsubscribe_pack,
            extras::sync_packs,
            extras::pending_gifts,
            extras::cloud_folders,
            extras::publish_tab,
            extras::unpublish_tab,
            extras::reveal_published,
            extras::room_status,
            extras::set_friend_volume,
            extras::room_history,
            extras::add_played,
            extras::set_room_target,
            extras::new_room_code,
            clip::pick_clip_media,
            clip::clip_from_file,
            clip::clip_from_paste,
            clip::clip_from_gif,
            clip::clip_from_link,
            clip::clip_search_videos,
            clip::clip_audio,
            clip::clip_mute,
            clip::clip_dnd,
            clip::clip_favorites,
            clip::clip_favorite,
            clip::clip_waveform,
            clip::clip_listen,
            clip::clip_recents,
            clip::clip_history,
            clip::clip_preview,
            clip::clip_keep,
            extras::set_friend_blocked,
            extras::share_sound,
            extras::accept_gift,
            clip::send_clip,
            clip::clip_pending,
            clip::clip_fit,
            clip::clip_try,
            clip::clip_close,
        ])
        .build(tauri::generate_context!())
        .expect("erreur au lancement de l'application")
        .run(|app, event| match event {
            // Dernière fenêtre fermée (un extrait, la fenêtre principale pas
            // encore ouverte) : l'app reste près de l'horloge. « Quitter » et
            // la fermeture sans icône passent par `exit`, avec un code.
            tauri::RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
            // Les derniers compteurs de lecture ne sont pas perdus en quittant.
            tauri::RunEvent::Exit => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.flush_plays();
                }
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_crash_does_not_leave_the_work_marked_as_running() {
        use crate::Busy;
        let flag = std::sync::atomic::AtomicBool::new(false);
        let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _busy = Busy::take(&flag).unwrap();
            assert!(Busy::take(&flag).is_none(), "une seule à la fois");
            panic!("panne voulue par le test");
        }));
        assert!(crashed.is_err());
        assert!(Busy::take(&flag).is_some());
    }

    #[test]
    fn edited_passage_stays_inside_the_sound() {
        use crate::{config, cuts, set_passage, sound_fx};
        use std::path::PathBuf;
        let analysis: config::Analysis = serde_json::from_str(r#"{"duration_ms":2000,"peak":0.5,"rms":0.1}"#).unwrap();
        let mut s = Sound::new("a".into(), "a".into(), PathBuf::from("a.wav"), analysis);
        let cut = |from_ms, to_ms| cuts::Cut { from_ms, to_ms };
        set_passage(&mut s, 500, Some(1500), vec![cut(0, 700), cut(900, 1000)], sound_fx::SoundFx { speed: 9.0, ..Default::default() });
        assert_eq!((s.start_ms, s.end_ms, s.fx.speed), (500, Some(1500), 2.0));
        assert_eq!(s.cuts, vec![cut(500, 700), cut(900, 1000)]);
        // Jusqu'au bout : pas de découpe de fin.
        set_passage(&mut s, 0, Some(5000), vec![], Default::default());
        assert!(s.segment_key().is_none());
    }

    /// Un son envoyé deux fois par le téléphone (réponse perdue), ou déjà sur
    /// le PC, n'est pas ajouté une deuxième fois. Les anciens réglages se lisent.
    #[test]
    fn phone_sounds_are_not_doubled() {
        let mut a: Sound = serde_json::from_value(serde_json::json!({"id": "a", "name": "a", "path": "a.mp3", "hotkey": null, "volume": 1.0, "color": "#fff", "pack_key": "k1"})).unwrap();
        assert_eq!(a.phone_uid, None);
        assert!(!serde_json::to_string(&a).unwrap().contains("phone_uid"));
        let mut b = a.clone();
        b.id = "b".into();
        b.pack_key = Some("k2".into());
        b.phone_uid = Some("u-123456789".into());
        a.pack_key = Some("k1".into());
        let sounds = [a, b];
        assert_eq!(phone_match(&sounds, "u-123456789", None), Some(("b".into(), false)));
        assert_eq!(phone_match(&sounds, "u-123456789", Some("k1")), Some(("b".into(), false)));
        assert_eq!(phone_match(&sounds, "u-new000000", Some("k1")), Some(("a".into(), true)));
        assert_eq!(phone_match(&sounds, "u-new000000", Some("k9")), None);
        assert_eq!(phone_match(&sounds, "u-new000000", None), None);
    }

    /// Un pack ouvert deux fois (ou qui contient deux fois le même fichier)
    /// ne met pas ses sons en double.
    #[test]
    fn same_pack_twice_adds_nothing() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("sb-pack-twice-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // WAV mono 16 bits, 0,1 s de silence.
        let samples = 4410u32;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + samples * 2).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(44100u32.to_le_bytes());
        wav.extend(88200u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend((samples * 2).to_le_bytes());
        wav.extend(vec![0u8; samples as usize * 2]);
        let zip_path = dir.join("pack.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("sounds/0.wav", opts).unwrap();
        zip.write_all(&wav).unwrap();
        zip.start_file("sounds/1.wav", opts).unwrap();
        zip.write_all(&wav).unwrap();
        zip.start_file("pack.json", opts).unwrap();
        let json = r#"{"sounds":[{"name":"A","file":"sounds/0.wav"},{"name":"A","file":"sounds/1.wav"},{"name":"A, la fin","file":"sounds/1.wav","start_ms":50}]}"#;
        zip.write_all(json.as_bytes()).unwrap();
        zip.finish().unwrap();

        let sounds_dir = dir.join("sounds");
        let config = Config::default();
        let (added, errors, keys, skipped) = super::read_pack(&zip_path, &config, &sounds_dir, &Default::default()).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!((added.len(), keys.len(), skipped), (2, 3, 1));
        let have = added.iter().filter_map(|s| s.pack_key.clone()).collect();
        let (again, _, _, skipped) = super::read_pack(&zip_path, &config, &sounds_dir, &have).unwrap();
        assert_eq!((again.len(), skipped), (0, 3));
        let _ = fs::remove_dir_all(&dir);
    }

    use super::{old_sound_entries, orphan_files, surprise_delay, phone_match, take_due, take_sounds, Scheduled, Sound, SoundPatch};
    use crate::config::Config;
    use std::fs;

    #[test]
    fn orphan_sound_files_are_found_with_their_old_settings() {
        let dir = std::env::temp_dir().join(format!("sb-orphans-{}", std::process::id()));
        let sounds = dir.join("sounds");
        fs::create_dir_all(&sounds).unwrap();
        fs::write(sounds.join("a.mp3"), b"a").unwrap();
        fs::write(sounds.join("b.wav"), b"b").unwrap();
        fs::write(sounds.join("c.json.tmp"), b"c").unwrap();
        let mut config: Config = serde_json::from_value(serde_json::json!({
            "sounds": [{ "id": "1", "name": "A", "path": sounds.join("A.MP3"), "hotkey": null, "volume": 1.0, "color": "#fff" }]
        }))
        .unwrap();
        // a.mp3 est dans la liste (casse différente sous Windows), b.wav non.
        let orphans = orphan_files(&sounds, &config, std::time::Duration::ZERO);
        assert!(orphan_files(&sounds, &config, std::time::Duration::from_secs(120)).is_empty());
        assert_eq!(orphans, vec![sounds.join("b.wav")]);
        // L'ancienne config se souvient du nom et de l'onglet de b.wav.
        config.sounds[0].path = sounds.join("b.wav");
        config.sounds[0].name = "Mon son".into();
        config.sounds[0].category = Some("Jeux".into());
        let path = dir.join("config.json");
        fs::write(path.with_extension("json.bak"), serde_json::to_string(&config).unwrap()).unwrap();
        let old = old_sound_entries(&path);
        let b = old.get(std::ffi::OsStr::new("b.wav")).unwrap();
        assert_eq!(b.name, "Mon son");
        assert_eq!(b.category.as_deref(), Some("Jeux"));
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_crash_while_holding_a_lock_does_not_block_the_app() {
        use super::LockExt;
        use std::sync::{Arc, Mutex};
        let m = Arc::new(Mutex::new(vec![1]));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let _guard = m2.lock().unwrap();
            panic!("plantage pour le test");
        })
        .join();
        assert!(m.is_poisoned());
        m.lock_ok().push(2);
        assert_eq!(*m.lock_ok(), vec![1, 2]);
    }

    #[test]
    fn pack_hotkeys_cannot_steal_typing_keys() {
        assert!(super::blocks_typing("KeyA"));
        assert!(super::blocks_typing("Shift+Digit1"));
        assert!(!super::blocks_typing("Ctrl+KeyA"));
        assert!(!super::blocks_typing("F5"));
        assert!(!super::blocks_typing("Numpad1"));
    }

    #[test]
    fn windows_startup_switch_is_read_like_the_task_manager() {
        let on = [2u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let off = [3u8, 0, 0, 0, 0x5a, 0x1c, 0x7e, 0x3b, 0x41, 0x5d, 0xdb, 0x01];
        assert!(!super::approval_says_off(&on));
        assert!(super::approval_says_off(&off));
        assert!(!super::approval_says_off(&[3u8]), "valeur abîmée : on ne touche à rien");
    }

    #[test]
    fn removed_sounds_come_back_at_their_place() {
        let sound = |id: &str| -> Sound {
            serde_json::from_value(serde_json::json!({"id": id, "name": id, "path": "x.mp3", "hotkey": null, "volume": 1.0, "color": "#fff"})).unwrap()
        };
        let mut sounds: Vec<Sound> = ["a", "b", "c", "d", "e"].map(sound).into();
        let order = |s: &[Sound]| s.iter().map(|x| x.id.as_str()).collect::<String>();
        let removed = take_sounds(&mut sounds, &["d".into(), "a".into(), "b".into(), "zzz".into()]);
        assert_eq!(order(&sounds), "ce");
        for (s, pos) in removed {
            sounds.insert(pos.min(sounds.len()), s);
        }
        assert_eq!(order(&sounds), "abcde");
    }

    #[test]
    fn a_patch_only_changes_what_it_names() {
        let mut s: Sound = serde_json::from_str(
            r##"{"id":"a","name":"Pouet","path":"x.mp3","hotkey":"F5","volume":1.0,"color":"#ffffff","emoji":"🎺","category":"Memes"}"##,
        )
        .unwrap();
        let patch = |json: &str| serde_json::from_str::<SoundPatch>(json).unwrap();
        patch(r#"{"id":"a","volume":9,"color":"red;}","name":"  "}"#).apply(&mut s);
        assert_eq!((s.volume, s.color.as_str(), s.name.as_str()), (2.0, "#ffffff", "Pouet"));
        assert_eq!((s.emoji.as_deref(), s.category.as_deref()), (Some("🎺"), Some("Memes")));
        patch(r##"{"id":"a","emoji":"","category":"","color":"#4dabf7","favorite":true}"##).apply(&mut s);
        assert_eq!((s.emoji, s.category, s.color.as_str(), s.favorite), (None, None, "#4dabf7", true));
        assert_eq!(s.hotkey.as_deref(), Some("F5"));
    }

    #[test]
    fn take_due_plays_on_time_and_forgets_late_ones() {
        let at = |id: &str, at_ms| Scheduled { id: id.into(), sound_id: "s".into(), at_ms };
        let mut list = vec![at("late", 1_000), at("now", 500_000), at("later", 900_000)];
        let (due, changed) = take_due(&mut list, 500_100);
        assert!(changed);
        assert_eq!(due.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["now"]);
        assert_eq!(list.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["later"]);
        let (due, changed) = take_due(&mut list, 600_000);
        assert!(due.is_empty() && !changed);
    }

    #[test]
    fn surprise_delay_stays_between_min_and_max() {
        for _ in 0..200 {
            let d = surprise_delay(10, 60).as_secs();
            assert!((600..=3600).contains(&d));
        }
        // Minimum au-dessus du maximum, ou zéro : on reste raisonnable.
        assert_eq!(surprise_delay(30, 5).as_secs(), 1800);
        assert_eq!(surprise_delay(0, 0).as_secs(), 60);
    }
}
