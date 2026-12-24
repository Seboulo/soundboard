//! Mot magique côté appli : installe la reconnaissance vocale (une seule
//! fois), démarre ou arrête l'écoute selon les réglages et joue le son
//! appelé. Rien n'écoute tant que le réglage est éteint (par défaut).

use crate::magic::{self, Event, Model, Msg};
use crate::{AppState, LockExt};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// libvosk 0.3.45 pour Windows, dans le paquet officiel publié sur PyPI.
const LIB_URL: &str = "https://files.pythonhosted.org/packages/c0/4c/deb0861f7da9696f8a255f1731bb73e9412cca29c4b3888a3fcb2a930a59/vosk-0.3.45-py3-none-win_amd64.whl";
const LIB_SHA256: &str = "6994ddc68556c7e5730c3b6f6bad13320e3519b13ce3ed2aa25a86724e7c10ac";
/// Petit modèle français officiel (le md5 publié par alphacephei correspond).
const MODEL_URL: &str = "https://alphacephei.com/vosk/models/vosk-model-small-fr-0.22.zip";
const MODEL_SHA256: &str = "cabf6180e177eb9b3a9a9d43a437bd5e549f3a7d09525e5d69a3fed787be12ad";
/// Après un échec (pas d'internet…), on réessaie plus tard, pas en boucle.
const RETRY: Duration = Duration::from_secs(600);

/// Écoute en cours : de quoi lui passer de nouveaux mots, et ces mots.
type Running = (SyncSender<Msg>, Vec<(String, String)>);

#[derive(Clone, Default, Serialize, PartialEq)]
pub struct Status {
    /// "off", "busy", "on" ou "error".
    pub state: &'static str,
    pub text: String,
    /// Mots que la reconnaissance ne connaît pas (leurs sons ne partent pas).
    pub unknown: Vec<String>,
}

static STATUS: Mutex<Status> = Mutex::new(Status { state: "off", text: String::new(), unknown: Vec::new() });

fn set_status(app: &AppHandle, state: &'static str, text: impl Into<String>, unknown: Option<Vec<String>>) {
    let mut s = STATUS.lock_ok();
    let next = Status { state, text: text.into(), unknown: unknown.unwrap_or_else(|| s.unknown.clone()) };
    if *s != next {
        *s = next.clone();
        drop(s);
        let _ = app.emit("magic-status", next);
    }
}

#[tauri::command]
pub fn magic_status() -> Status {
    STATUS.lock_ok().clone()
}

fn dir(app: &AppHandle) -> PathBuf {
    app.state::<AppState>().data_dir().join("tools").join("vosk")
}

fn lib_path(dir: &Path) -> PathBuf {
    dir.join(if cfg!(windows) { "libvosk.dll" } else { "libvosk.so" })
}

fn installed(dir: &Path) -> bool {
    lib_path(dir).exists() && dir.join("model").join("am").exists()
}

/// Mots voulus, ou pourquoi on n'écoute pas.
fn wanted(app: &AppHandle) -> Result<Vec<(String, String)>, &'static str> {
    let state = app.state::<AppState>();
    let config = state.config.lock_ok();
    if !config.settings.magic_words {
        return Err("");
    }
    if !config.settings.mic_enabled {
        return Err("Allume « Envoyer ma voix dans Discord » (onglet Micro) : c'est ce micro que j'écoute.");
    }
    let mut words: Vec<(String, String)> = config
        .sounds
        .iter()
        .filter_map(|s| Some((s.id.clone(), s.magic_word.clone().filter(|w| !w.trim().is_empty())?)))
        .collect();
    words.sort();
    if words.is_empty() {
        return Err("Donne un mot magique à un son : crayon du son, puis « Mot magique ».");
    }
    Ok(words)
}

/// Lancé une fois au démarrage ; ne fait rien tant que le réglage est éteint.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("mot-magique".into())
        .spawn(move || {
            let mut running: Option<Running> = None;
            let mut failed_at: Option<Instant> = None;
            loop {
                match wanted(&app) {
                    Err(why) => {
                        if running.take().is_some() {
                            magic::set_tap(None);
                        }
                        failed_at = None;
                        set_status(&app, "off", why, Some(Vec::new()));
                    }
                    Ok(words) => {
                        if let Some((tx, current)) = running.as_mut() {
                            if *current != words && tx.send(Msg::Words(words.clone())).is_ok() {
                                *current = words.clone();
                            }
                            // L'écoute s'est arrêtée toute seule (plantage de
                            // Vosk) : on réessaie plus tard, pas en boucle.
                            if tx.try_send(Msg::Audio(Vec::new())).is_err_and(|e| matches!(e, mpsc::TrySendError::Disconnected(_))) {
                                running = None;
                                magic::set_tap(None);
                                failed_at = Some(Instant::now());
                                set_status(&app, "error", "La reconnaissance vocale s'est arrêtée. Nouvel essai dans 10 min.", None);
                            }
                        }
                        if running.is_none() && failed_at.is_none_or(|t| t.elapsed() >= RETRY) {
                            match crate::survive(|| begin(&app, &words)).unwrap_or_else(|| Err("erreur inattendue".into())) {
                                Ok(tx) => {
                                    running = Some((tx, words));
                                    failed_at = None;
                                }
                                Err(e) => {
                                    crate::journal::write(&format!("Mot magique indisponible ({e})"));
                                    set_status(&app, "error", format!("Reconnaissance vocale indisponible : {e}. Nouvel essai dans 10 min."), None);
                                    failed_at = Some(Instant::now());
                                }
                            }
                        }
                    }
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .ok();
}

/// Installe si besoin, charge le modèle et branche l'écoute sur le micro.
fn begin(app: &AppHandle, words: &[(String, String)]) -> Result<SyncSender<Msg>, String> {
    let dir = dir(app);
    if !installed(&dir) {
        if !cfg!(windows) {
            return Err("installation automatique seulement sous Windows".into());
        }
        set_status(app, "busy", "Première fois : téléchargement de la reconnaissance vocale (environ 55 Mo)…", None);
        tauri::async_runtime::block_on(install(&dir))?;
        crate::journal::write("Reconnaissance vocale installée pour le mot magique");
    }
    set_status(app, "busy", "Démarrage de l'écoute…", None);
    let model = Model::load(&lib_path(&dir), &dir.join("model"))?;
    // Une seconde de voix d'avance au plus (100 morceaux de 10 ms).
    let (tx, rx) = mpsc::sync_channel::<Msg>(100);
    tx.send(Msg::Words(words.to_vec())).map_err(|e| e.to_string())?;
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("ecoute-mot-magique".into())
        .spawn(move || {
            crate::survive(|| {
                magic::listen(&model, rx, |event| match event {
                    Event::Words { known: n, unknown } => {
                        let text = format!("J'écoute ton micro : {n} mot{} magique{}.", if n > 1 { "s" } else { "" }, if n > 1 { "s" } else { "" });
                        set_status(&app2, "on", text, Some(unknown));
                    }
                    Event::Heard(id) => play(&app2, id),
                })
            });
        })
        .map_err(|e| e.to_string())?;
    magic::set_tap(Some(tx.clone()));
    Ok(tx)
}

fn play(app: &AppHandle, id: &str) {
    let state = app.state::<AppState>();
    let sound = state.config.lock_ok().sounds.iter().find(|s| s.id == id).cloned();
    let Some(sound) = sound else { return };
    let word = sound.magic_word.clone().unwrap_or_default();
    let name = sound.name.clone();
    crate::extras::play_or_send(app, sound);
    let _ = app.emit("magic-heard", serde_json::json!({ "word": word, "name": name }));
}

async fn install(dir: &Path) -> Result<(), String> {
    let wheel = crate::youtube::fetch(LIB_URL, 30 << 20).await?;
    let model = crate::youtube::fetch(MODEL_URL, 80 << 20).await?;
    let dir = dir.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || unpack(&wheel, &model, &dir))
        .await
        .map_err(|e| e.to_string())?
}

/// Vérifie les deux archives puis pose les DLL et le modèle d'un coup
/// (jamais à moitié installé).
fn unpack(wheel: &[u8], model: &[u8], dir: &Path) -> Result<(), String> {
    if crate::youtube::hex(&Sha256::digest(wheel)) != LIB_SHA256 {
        return Err("empreinte de libvosk différente".into());
    }
    if crate::youtube::hex(&Sha256::digest(model)) != MODEL_SHA256 {
        return Err("empreinte du modèle français différente".into());
    }
    let tmp = dir.with_extension("download");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("model")).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(wheel)).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        let Some(file) = name.strip_prefix("vosk/").filter(|f| f.ends_with(".dll") && !f.contains(['/', '\\'])) else {
            continue;
        };
        let mut out = fs::File::create(tmp.join(file)).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(model)).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        // « vosk-model-small-fr-0.22/am/final.mdl » → « model/am/final.mdl ».
        let Some(path) = entry.enclosed_name() else { continue };
        let rel: PathBuf = path.components().skip(1).collect();
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = tmp.join("model").join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut f = fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
    }
    let conf = tmp.join("model").join("conf").join("model.conf");
    if let Ok(text) = fs::read_to_string(&conf) {
        fs::write(&conf, magic::faster_endpoint(&text)).map_err(|e| e.to_string())?;
    }
    if !installed(&tmp) {
        let _ = fs::remove_dir_all(&tmp);
        return Err("archives incomplètes".into());
    }
    let _ = fs::remove_dir_all(dir);
    fs::rename(&tmp, dir).map_err(|e| e.to_string())
}
