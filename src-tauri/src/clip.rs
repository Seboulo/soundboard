//! Extraits sur l'écran d'un pote : une image, un GIF ou une petite vidéo
//! (avec un son si on veut) qui s'affiche dans un coin de son écran.
//!
//! L'extrait voyage par le salon (même relais que les sons) : un seul
//! fichier qui regroupe l'image ou la vidéo et le son. Chez le pote, une
//! petite fenêtre toujours au premier plan l'affiche sans prendre la main
//! sur le jeu, puis disparaît. Chacun choisit : refuser, demander ou
//! afficher direct.

use super::*;
use crate::cuts::Cut;
use crate::room::Msg;
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tauri::{LogicalSize, WebviewUrl, WebviewWindowBuilder};

/// Taille d'un extrait envoyé (image ou vidéo + son).
/// ntfy.sh refuse les pièces jointes de plus de 15 Mo : on garde de la marge.
pub const MAX_CLIP: u64 = 14 * 1024 * 1024 + 512 * 1024;
/// Taille de l'image ou de la vidéo choisie.
pub const MAX_MEDIA: u64 = 14 * 1024 * 1024;
const MAGIC: &[u8] = b"SBCLIP1\n";
const IMAGES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
const VIDEOS: &[&str] = &["mp4", "webm"];
/// Les fenêtres d'extrait s'appellent clip-1, clip-2… (une neuve par extrait).
const WINDOW_PREFIX: &str = "clip-";
/// Un extrait par pote toutes les 4 secondes au plus.
const SPAM_GAP: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Header {
    media_ext: String,
    media_len: u64,
    sound_ext: String,
    sound_len: u64,
    start_ms: u64,
    end_ms: Option<u64>,
    volume: f32,
}

/// Ce qu'il faut afficher (envoyé à la fenêtre de l'extrait).
#[derive(Debug, Clone, Serialize)]
pub struct ClipShow {
    pub from: String,
    pub title: String,
    pub kind: &'static str,
    pub media: String,
    pub sound: Option<String>,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub volume: f32,
    /// Volume choisi pour ce pote, à appliquer en plus (gardé à part : un
    /// extrait gardé en son ou renvoyé garde son volume d'origine).
    pub gain: f32,
    /// Texte en gros : « haut » et/ou « petit » (vide : en bas, en grand).
    pub style: String,
    /// Qui l'envoie (pour « Bloquer »).
    pub from_id: String,
    /// Demander avant d'afficher.
    pub ask: bool,
    /// Aperçu de son propre extrait (pas de « Bloquer » ni « Garder »).
    pub preview: bool,
    /// Envoyé à moi seul (pas à tout le salon) : son son part aussi dans
    /// Discord. Envoyé à tous, chacun l'entend chez soi : s'il partait dans
    /// Discord chez chacun, on l'entendrait plusieurs fois.
    pub direct: bool,
    /// « Essayer » dans les réglages : place et taille pas encore
    /// enregistrées, à utiliser à la place des réglages.
    #[serde(skip)]
    pub look: Option<(String, String)>,
}

/// Un extrait envoyé récemment (pour le renvoyer en un clic).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recent {
    pub path: String,
    pub kind: String,
    pub title: String,
    pub start_s: Option<f64>,
    pub end_s: Option<f64>,
    pub volume: Option<f32>,
    pub sound_id: Option<String>,
    /// Reçu : nom du pote, et son à part (image + son).
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub sound: Option<String>,
    /// Date (secondes depuis 1970).
    #[serde(default)]
    pub at: u64,
    /// Lien d'origine (vidéo d'un site) : renvoyée par lien, sans fichier.
    #[serde(default)]
    pub link: Option<String>,
    /// Passage seul d'une vidéo longue : où le fichier commence dans la
    /// vidéo du lien (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_ms: Option<u64>,
    /// Texte en gros : « haut » et/ou « petit ».
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub style: String,
    /// « Mes extraits » : l'extrait de l'historique dont il vient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Vidéo : passages enlevés au milieu (ms dans la vidéo).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<Cut>,
}

/// Vidéo reçue par son lien : l'appli la télécharge elle-même.
pub struct LinkClip {
    pub url: String,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub volume: f32,
    /// Vidéo longue : ne récupérer que le passage.
    pub cut: bool,
}

/// Extraits gardés dans l'historique (envoyés, et reçus).
const RECENTS: usize = 20;

fn received_file(state: &AppState) -> PathBuf {
    clips_dir(state).join("recus").join("index.json")
}

fn recents_file(state: &AppState) -> PathBuf {
    clips_dir(state).join("recents.json")
}

fn load_list(file: &Path) -> Vec<Recent> {
    load_some(file, RECENTS)
}

fn load_some(file: &Path, max: usize) -> Vec<Recent> {
    let list: Vec<Recent> = fs::read(file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    list.into_iter().filter(|r| Path::new(&r.path).exists()).take(max).collect()
}

/// Absent, ou lisible et en bon état ? Un fichier abîmé est mis de côté.
fn readable_list(file: &Path) -> bool {
    match crate::config::read_patiently(file) {
        Some(text) if serde_json::from_str::<Vec<Recent>>(&text).is_err() => {
            fs::rename(file, file.with_extension("corrupt.json")).is_ok()
        }
        Some(_) => true,
        None => !file.exists(),
    }
}

/// « Mes extraits » : les préférés, gardés à part (l'historique, lui, ne
/// garde que les derniers) pour les renvoyer en un clic.
const FAVORITES: usize = 30;

fn favorites_dir(state: &AppState) -> PathBuf {
    clips_dir(state).join("favoris")
}

fn load_favorites(state: &AppState) -> Vec<Recent> {
    load_some(&favorites_dir(state).join("index.json"), FAVORITES)
}

#[tauri::command]
pub fn clip_favorites(state: State<AppState>) -> Vec<Recent> {
    load_favorites(&state)
}

/// Étoile sur un extrait de l'historique : le garde dans « Mes extraits »
/// (copié avec son son, son passage et son texte), ou l'en retire.
#[tauri::command]
pub fn clip_favorite(state: State<AppState>, path: String, on: bool) -> Result<Vec<Recent>, String> {
    let dir = favorites_dir(&state);
    let index = dir.join("index.json");
    // Illisible : ne pas écraser la liste par une liste vide.
    if !readable_list(&index) {
        return Err("la liste de « Mes extraits » est illisible pour le moment, réessaie".into());
    }
    let mut list = load_favorites(&state);
    let is_it = |r: &Recent| r.path == path || r.origin.as_deref() == Some(path.as_str());
    if !on {
        for r in list.iter().filter(|r| is_it(r)) {
            let _ = fs::remove_file(&r.path);
            if let Some(s) = &r.sound {
                let _ = fs::remove_file(s);
            }
            let media = Path::new(&r.path);
            let side = video_sound(&dir, media);
            if side != media {
                let _ = fs::remove_file(side);
            }
        }
        list.retain(|r| !is_it(r));
    } else if !list.iter().any(is_it) {
        if list.len() >= FAVORITES {
            return Err(format!("déjà {FAVORITES} extraits gardés : retires-en un d'abord"));
        }
        let src = PathBuf::from(&path);
        let from = src.parent().map(Path::to_path_buf).unwrap_or_default();
        let clips = clips_dir(&state);
        if (from != clips.join("envoi") && from != clips.join("recus")) || !src.exists() {
            return Err("cet extrait n'est plus sur le disque".into());
        }
        let mut r = load_recents(&state)
            .into_iter()
            .chain(load_list(&received_file(&state)))
            .find(|r| r.path == path)
            .ok_or("cet extrait n'est plus dans l'historique")?;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let copy_in = |p: &Path| -> Option<PathBuf> {
            let to = dir.join(p.file_name()?);
            fs::copy(p, &to).ok()?;
            Some(to)
        };
        let copy = copy_in(&src).ok_or("impossible de garder cet extrait")?;
        // Son à part : celui d'une image reçue, ou la piste d'une vidéo.
        let side = video_sound(&from, &src);
        let side = (side != src).then(|| copy_in(&side)).flatten();
        r.sound = match r.sound.as_deref().map(Path::new) {
            Some(s) => copy_in(s).or(side),
            None => None,
        }
        .map(|p| p.to_string_lossy().into_owned());
        // Lien d'origine connu seulement cette session : gardé avec l'extrait.
        if r.link.is_none() {
            if let Some((link, cut)) = link_for(&state, &path) {
                r.link = Some(link);
                r.cut_ms = cut;
            }
        }
        r.origin = Some(path.clone());
        r.path = copy.to_string_lossy().into_owned();
        r.at = now_secs();
        list.insert(0, r);
    }
    let data = serde_json::to_string(&list).map_err(|e| e.to_string())?;
    crate::config::write_atomic(&index, &data)?;
    Ok(list)
}

/// Un extrait proposé au téléphone.
pub(crate) struct PhoneClip {
    pub id: String,
    /// Change avec le passage, le volume ou le son : le téléphone le reprend.
    pub version: String,
    /// De « Mes extraits » (sinon : de l'historique).
    pub kept: bool,
    pub clip: Recent,
}

/// « Mes extraits », puis l'historique, le plus récent d'abord. Un extrait
/// gardé ou renvoyé est une copie du même nom : il n'est proposé qu'une fois.
/// `settings` : les réglages qui changent ce que le téléphone entend.
fn clips_for_phone(kept: Vec<Recent>, mut history: Vec<Recent>, settings: impl Fn(&Recent) -> serde_json::Value) -> Vec<PhoneClip> {
    history.sort_by_key(|r| std::cmp::Reverse(r.at));
    let mut seen = HashSet::new();
    let kept = kept.into_iter().map(|r| (true, r));
    let history = history.into_iter().map(|r| (false, r));
    kept.chain(history)
        .filter_map(|(kept, clip)| {
            let name = Path::new(&clip.path).file_name()?.to_string_lossy().into_owned();
            let id = crate::share::key_of(name.as_bytes());
            let key = serde_json::json!([clip.start_s, clip.end_s, clip.volume, clip.cuts, settings(&clip)]);
            seen.insert(name).then(|| PhoneClip { id, version: crate::share::key_of(key.to_string().as_bytes()), kept, clip })
        })
        .collect()
}

pub(crate) fn phone_clips(state: &AppState) -> Vec<PhoneClip> {
    let mut history = load_recents(state);
    history.extend(load_list(&received_file(state)));
    let kept = load_favorites(state);
    let config = state.config.lock_ok();
    clips_for_phone(kept, history, |r| {
        let sound = r.sound_id.as_ref().and_then(|id| config.sounds.iter().find(|s| s.id == *id));
        serde_json::json!([config.settings.normalize, sound.map(|s| (phone_sound_version(s), s.volume))])
    })
}

pub(crate) fn phone_clip(state: &AppState, id: &str) -> Result<PhoneClip, String> {
    phone_clips(state).into_iter().find(|v| v.id == id).ok_or_else(|| "cet extrait n'est plus sur le PC".into())
}

/// Fichiers préparés pour le téléphone gardés sur le PC.
const PHONE_KEEP: usize = 40;

/// Un extrait pour le téléphone, toujours en vidéo, ou son image pour la tuile.
pub(crate) fn phone_file(app: &AppHandle, id: &str, image: bool) -> Result<fs::File, String> {
    // Une préparation à la fois : le PC est peut-être en pleine partie.
    static ONE: Mutex<()> = Mutex::new(());
    let state = app.state::<AppState>();
    let PhoneClip { version, clip, .. } = phone_clip(&state, id)?;
    let dir = clips_dir(&state).join("telephone");
    let ready = |ext: &str| dir.join(format!("{id}-{version}.{ext}"));
    let _one = ONE.lock_ok();
    let out = ready(if image { "jpg" } else { "mp4" });
    if !out.exists() {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let tools = state.data_dir().join("tools");
        let ff = tauri::async_runtime::block_on(youtube::ensure_ffmpeg(&tools, |_| {}))?;
        // Renommé une fois complet : une préparation coupée n'est jamais servie.
        let make = |args: Vec<std::ffi::OsString>, to: &Path| {
            youtube::run_ffmpeg(&ff, args, &dir.join("en-cours"))?;
            fs::rename(dir.join("en-cours"), to).map_err(|e| e.to_string())
        };
        let photo = clip.kind == "image";
        if (photo || !image) && !ready("mp4").exists() {
            make(phone_args(&state, &clip, &dir)?, &ready("mp4"))?;
        }
        if image {
            // Une photo est prise une fois en vidéo : elle y est à l'endroit.
            let (from, start) = if photo { (ready("mp4"), 0.0) } else { (PathBuf::from(&clip.path), clip.start_s.unwrap_or(0.0)) };
            let frame = |at: f64| make(youtube::frame_args(&from, at, &dir.join("en-cours")), &out);
            // Une demi-seconde après le début : la première image est souvent noire.
            frame(start + 0.5).or_else(|_| frame(start))?;
        }
        trim_dir(&dir, PHONE_KEEP);
    }
    fs::File::open(&out).map_err(|e| e.to_string())
}

/// La vidéo préparée pour un envoi, ou sa piste audio à part : le téléphone la
/// montre pour choisir le passage.
pub(crate) fn phone_media(app: &AppHandle, media: &str, sound: bool) -> Result<fs::File, String> {
    let state = app.state::<AppState>();
    let media = sendable(&state, media)?;
    let file = if sound { video_sound(media.parent().unwrap_or(Path::new("")), &media) } else { media };
    fs::File::open(&file).map_err(|_| "cette vidéo n'est plus sur le PC".into())
}

/// Réglages de ffmpeg pour préparer un extrait pour le téléphone (dans
/// `dir/en-cours`), avec le son que l'on entend sur le PC.
fn phone_args(state: &AppState, clip: &Recent, dir: &Path) -> Result<Vec<std::ffi::OsString>, String> {
    let media = Path::new(&clip.path);
    let start_ms = (clip.start_s.unwrap_or(0.0).clamp(0.0, 36_000.0) * 1000.0) as u64;
    let end_ms = video_end(start_ms, clip.end_s);
    let passage = (start_ms as f64 / 1000.0, end_ms.map_or(30_000, |e| e - start_ms) as f64 / 1000.0);
    let mut volume = clip.volume.unwrap_or(1.0).clamp(0.0, 2.0);
    let lufs = state.config.lock_ok().settings.normalize.then_some(crate::PHONE_LUFS);
    let out = dir.join("en-cours");
    if clip.kind != "image" {
        let side = video_sound(media.parent().unwrap_or(Path::new("")), media);
        let side = (side != media).then_some(side.as_path());
        let cuts = rel_cuts(&clip.cuts, start_ms, end_ms);
        return Ok(youtube::phone_args(media, side, passage, &cuts, lufs, volume, &out));
    }
    // Photo ou GIF : le son d'un pad, celui reçu avec, ou rien.
    let pad = clip.sound_id.as_deref().and_then(|id| find_sound(state, id).ok());
    let sound = match pad {
        Some(s) => {
            volume = s.volume;
            if s.segment_key().is_none() {
                Some((s.path, (0.0, 30.0)))
            } else {
                let wav = dir.join("son.wav");
                fs::write(&wav, crate::cuts::phone_wav(&s)?).map_err(|e| e.to_string())?;
                Some((wav, (0.0, 30.0)))
            }
        }
        None => clip.sound.as_ref().map(|s| (PathBuf::from(s), passage)),
    };
    let turn = fs::read(media).ok().and_then(|d| photo_turn(&d)).unwrap_or("");
    Ok(youtube::phone_photo_args(media, turn, sound.as_ref().map(|(p, at)| (p.as_path(), *at)), lufs, volume, &out))
}

fn add_to_list(file: &Path, recent: Recent) {
    let mut list = load_list(file);
    list.retain(|r| r.path != recent.path);
    list.insert(0, recent);
    list.truncate(RECENTS);
    if let Ok(data) = serde_json::to_string(&list) {
        let _ = crate::config::write_atomic(file, &data);
    }
}

fn load_recents(state: &AppState) -> Vec<Recent> {
    load_list(&recents_file(state))
}

/// Lien d'où vient une vidéo préparée (cette session, ou l'historique), et
/// pour un passage seul, où il commence dans la vidéo (ms).
fn link_for(state: &AppState, path: &str) -> Option<(String, Option<u64>)> {
    if let Some(l) = state.clips.links.lock_ok().get(path) {
        return Some((l.clone(), state.clips.cuts.lock_ok().get(path).copied()));
    }
    load_recents(state).into_iter().find(|r| r.path == path).and_then(|r| Some((r.link?, r.cut_ms)))
}

fn add_recent(state: &AppState, recent: Recent) {
    add_to_list(&recents_file(state), recent);
}

/// Les derniers extraits envoyés (encore sur le disque).
#[tauri::command]
pub fn clip_recents(state: State<AppState>) -> Vec<Recent> {
    load_recents(&state)
}

/// Historique : extraits envoyés et reçus (encore sur le disque).
#[tauri::command]
pub fn clip_history(state: State<AppState>) -> serde_json::Value {
    serde_json::json!({ "sent": load_recents(&state), "received": load_list(&received_file(&state)) })
}

/// Passage d'un fichier : chemin, début et fin (ms).
type LevelKey = (PathBuf, u64, u64);

#[derive(Default)]
pub struct Clips {
    pending: Mutex<Option<ClipShow>>,
    /// Extraits arrivés pendant qu'un autre s'affiche : ils attendent leur tour.
    queue: Mutex<std::collections::VecDeque<ClipShow>>,
    last_from: Mutex<HashMap<String, Instant>>,
    /// Fenêtre affichée en ce moment.
    window: Mutex<Option<String>>,
    counter: AtomicU64,
    /// Le son de l'extrait passe par le moteur audio (dans le casque).
    audio_on: AtomicBool,
    audio_discord: AtomicBool,
    /// Fichier préparé → lien d'où il vient.
    links: Mutex<HashMap<String, String>>,
    /// GIF préparé → son adresse GIPHY : il part par son adresse, sans
    /// remplir la place limitée du relais.
    gifs: Mutex<HashMap<String, String>>,
    /// Fichier préparé qui n'est qu'un passage → où il commence (ms).
    cuts: Mutex<HashMap<String, u64>>,
    /// Dernier « Tout arrêter » de chaque pote : un extrait encore en train
    /// d'arriver de sa part ne s'affiche plus.
    stopped: Mutex<HashMap<String, Instant>>,
    /// Niveau du passage écouté (fichier, début, fin) : « Écouter » et
    /// « Aperçu » relancés partent tout de suite.
    levels: Mutex<Vec<(LevelKey, crate::config::Analysis)>>,
    /// ffmpeg déjà demandé cette session (pour convertir les vidéos envoyées).
    ffmpeg_asked: AtomicBool,
    /// « Ne pas déranger » : rien ne s'affiche ni ne joue de la part des
    /// potes (jusqu'à ce qu'on le coupe ou qu'on relance l'appli).
    dnd: AtomicBool,
}

/// « Ne pas déranger » est-il en route ?
pub fn dnd(state: &AppState) -> bool {
    state.clips.dnd.load(Ordering::SeqCst)
}

/// Lit (`on` absent) ou règle « Ne pas déranger ». En route : l'extrait
/// affiché et ceux en attente sont fermés.
#[tauri::command]
pub fn clip_dnd(app: AppHandle, on: Option<bool>) -> bool {
    let state = app.state::<AppState>();
    if let Some(on) = on {
        state.clips.dnd.store(on, Ordering::SeqCst);
        journal::write(if on { "Ne pas déranger : activé" } else { "Ne pas déranger : coupé" });
        let preview = state.clips.pending.lock_ok().as_ref().is_some_and(|c| c.preview);
        if on && !preview {
            close(&app);
        }
    }
    dnd(&state)
}

/// Le fichier à envoyer, rangé dans le dossier d'envoi. Un extrait reçu
/// (onglet « Historique ») y est d'abord copié, avec son son à part et son
/// lien d'origine, pour pouvoir le renvoyer.
fn sendable(state: &AppState, media: &str) -> Result<PathBuf, String> {
    let media = PathBuf::from(media);
    let dir = clips_dir(state).join("envoi");
    let received = clips_dir(state).join("recus");
    let favorites = favorites_dir(state);
    let from = media.parent();
    if from == Some(dir.as_path()) {
        return Ok(media);
    }
    let kept = from == Some(favorites.as_path());
    if (from != Some(received.as_path()) && !kept) || !media.exists() {
        return Err("choisis d'abord une image ou une vidéo".into());
    }
    let received = if kept { favorites } else { received };
    let name = media.file_name().ok_or("fichier introuvable")?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let copy = dir.join(name);
    if !copy.exists() {
        fs::copy(&media, &copy).map_err(|e| e.to_string())?;
    }
    let side = video_sound(&received, &media);
    if side != media {
        if let Some(n) = side.file_name() {
            let _ = fs::copy(&side, dir.join(n));
        }
    }
    let key = media.to_string_lossy().into_owned();
    let known = if kept { load_favorites(state) } else { load_list(&received_file(state)) };
    if let Some(r) = known.into_iter().find(|r| r.path == key) {
        // Son d'une image gardée : rangé à côté, sous le nom attendu à l'envoi.
        if let Some(s) = r.sound.as_deref().map(Path::new).filter(|s| s.exists()) {
            if let Some(n) = s.file_name() {
                let _ = fs::copy(s, dir.join(n));
            }
        }
        let copy_key = copy.to_string_lossy().into_owned();
        if let Some(cut) = r.cut_ms {
            state.clips.cuts.lock_ok().insert(copy_key.clone(), cut);
        }
        if let Some(link) = r.link {
            state.clips.links.lock_ok().insert(copy_key, link);
        }
    }
    Ok(copy)
}

/// La vidéo de ce lien, si on l'a déjà (envoyée ou reçue) : pas besoin de
/// la retélécharger. Renvoie le fichier et son son à part.
fn already_have(state: &AppState, link: &str) -> Option<(PathBuf, Option<PathBuf>)> {
    // Seulement une vidéo entière (pas un passage seul).
    let cuts = state.clips.cuts.lock_ok().clone();
    let from_session: Vec<String> = state
        .clips
        .links
        
        .lock_ok()
        .iter()
        .filter(|(p, l)| *l == link && !cuts.contains_key(*p))
        .map(|(p, _)| p.clone())
        .collect();
    let from_lists = load_recents(state).into_iter().chain(load_list(&received_file(state)));
    let media = from_session
        .into_iter()
        .chain(from_lists.filter(|r| r.link.as_deref() == Some(link) && r.cut_ms.is_none()).map(|r| r.path))
        .map(PathBuf::from)
        .find(|p| p.exists())?;
    let side = video_sound(media.parent()?, &media);
    Some((media.clone(), (side != media).then_some(side)))
}

fn kind_of(ext: &str) -> Option<&'static str> {
    if IMAGES.contains(&ext) {
        Some("image")
    } else if VIDEOS.contains(&ext) {
        Some("video")
    } else {
        None
    }
}

fn pack(header: &Header, media: &[u8], sound: &[u8]) -> Vec<u8> {
    let h = serde_json::to_vec(header).unwrap_or_default();
    let mut out = Vec::with_capacity(MAGIC.len() + 4 + h.len() + media.len() + sound.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(h.len() as u32).to_le_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(media);
    out.extend_from_slice(sound);
    out
}

/// Sépare un extrait reçu ; refuse tout ce qui n'est pas attendu.
fn unpack(data: &[u8]) -> Result<(Header, &[u8], &[u8]), String> {
    let bad = || "extrait abîmé".to_string();
    let rest = data.strip_prefix(MAGIC).ok_or_else(bad)?;
    let len = u32::from_le_bytes(rest.get(..4).ok_or_else(bad)?.try_into().unwrap()) as usize;
    let h: Header = serde_json::from_slice(rest.get(4..4 + len).ok_or_else(bad)?).map_err(|_| bad())?;
    let body = &rest[4 + len..];
    if h.media_len.saturating_add(h.sound_len) != body.len() as u64 || kind_of(&h.media_ext).is_none() {
        return Err(bad());
    }
    if h.sound_len > 0 && !AUDIO_EXTENSIONS.contains(&h.sound_ext.as_str()) {
        return Err(bad());
    }
    let (media, sound) = body.split_at(h.media_len as usize);
    Ok((h, media, sound))
}

fn clips_dir(state: &AppState) -> PathBuf {
    state.sounds_dir.with_file_name("extraits")
}

/// Place maximale d'un dossier d'extraits (envoyés ou reçus).
const DIR_MAX_BYTES: u64 = 200 * 1024 * 1024;

/// Garde au plus `keep` fichiers dans un dossier, et pas plus de
/// `DIR_MAX_BYTES` en tout : les plus anciens partent d'abord.
fn trim_dir(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_none_or(|x| x != "json"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    let mut count = files.len();
    for (_, len, p) in &files {
        if count <= keep && total <= DIR_MAX_BYTES {
            break;
        }
        let _ = fs::remove_file(p);
        count -= 1;
        total -= len;
    }
}

#[derive(Serialize)]
pub struct ClipPick {
    path: String,
    kind: &'static str,
    size: u64,
    /// Titre de la vidéo (lien), pour proposer un texte.
    title: String,
    /// Piste audio à part (Shorts) : rangée à côté, « <nom>-son.<ext> ».
    has_audio: bool,
    /// Seul un passage a été récupéré (vidéo longue) : il commence à 0.
    cut: bool,
}

/// Image, GIF ou vidéo choisie sur le PC, copiée dans le dossier de l'app
/// (pour l'aperçu).
#[tauri::command]
pub async fn pick_clip_media(app: AppHandle) -> Result<Option<ClipPick>, String> {
    let file = app
        .dialog()
        .file()
        .set_title("Choisir une image, un GIF ou une vidéo")
        .add_filter("Images, GIF et vidéos", &["png", "jpg", "jpeg", "gif", "webp", "mp4", "webm"])
        .blocking_pick_file();
    let Some(path) = file.and_then(|f| f.into_path().ok()) else { return Ok(None) };
    from_file(&app, &path).map(Some)
}

/// Un fichier du PC (choisi ou glissé) devient l'extrait à envoyer.
fn from_file(app: &AppHandle, path: &Path) -> Result<ClipPick, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    kind_of(&ext).ok_or("choisis une image (PNG, JPG, GIF, WebP) ou une vidéo (MP4, WebM)")?;
    let size = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_MEDIA {
        return Err(too_heavy(size));
    }
    let data = fs::read(path).map_err(|e| e.to_string())?;
    keep_for_sending(app, &data, &ext, String::new(), None)
}

fn too_heavy(size: u64) -> String {
    format!("fichier trop lourd ({:.1} Mo) : 14 Mo au plus", size as f64 / 1048576.0)
}

/// Un fichier glissé sur la page « Envoyer ».
#[tauri::command]
pub async fn clip_from_file(app: AppHandle, path: String) -> Result<ClipPick, String> {
    from_file(&app, Path::new(&path))
}

/// Une image collée (Ctrl+V d'une capture d'écran) : l'interface donne ses
/// octets, on la range comme un fichier choisi. Les images seulement.
#[tauri::command]
pub async fn clip_from_paste(app: AppHandle, data: Vec<u8>, ext: String) -> Result<ClipPick, String> {
    let ext = pasted_ext(&ext, &data)?;
    if data.len() as u64 > MAX_MEDIA {
        return Err(too_heavy(data.len() as u64));
    }
    keep_for_sending(&app, &data, ext, String::new(), None)
}

/// Le format annoncé doit être une image, et les octets doivent commencer
/// comme ce format : on ne range pas n'importe quoi sous un nom d'image.
fn pasted_ext(ext: &str, data: &[u8]) -> Result<&'static str, String> {
    let ext = match ext.to_lowercase().as_str() {
        "png" => "png",
        "jpg" | "jpeg" => "jpg",
        "gif" => "gif",
        "webp" => "webp",
        _ => return Err("colle une image (capture d'écran, PNG, JPG, GIF ou WebP)".into()),
    };
    let ok = match ext {
        "png" => data.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" => data.starts_with(&[0xFF, 0xD8, 0xFF]),
        "gif" => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
        _ => data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP",
    };
    if ok {
        Ok(ext)
    } else {
        Err("l'image collée est illisible : refais la capture".into())
    }
}

/// Range l'image ou la vidéo choisie dans le dossier de l'app (pour l'aperçu
/// et l'envoi).
fn keep_for_sending(
    app: &AppHandle,
    data: &[u8],
    ext: &str,
    title: String,
    audio: Option<(Vec<u8>, String)>,
) -> Result<ClipPick, String> {
    let kind = kind_of(ext).ok_or("format non pris en charge")?;
    let audio_len = audio.as_ref().map_or(0, |(a, _)| a.len());
    let total = data.len() + audio_len;
    if total as u64 > MAX_MEDIA {
        return Err(format!("fichier trop lourd ({:.1} Mo) : 14 Mo au plus", total as f64 / 1048576.0));
    }
    let state = app.state::<AppState>();
    let dir = clips_dir(&state).join("envoi");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    trim_dir(&dir, 40);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let copy = dir.join(format!("{id}.{ext}"));
    fs::write(&copy, data).map_err(|e| e.to_string())?;
    let has_audio = audio.is_some();
    if let Some((a, aext)) = audio {
        fs::write(dir.join(format!("{id}-son.{aext}")), a).map_err(|e| e.to_string())?;
    }
    Ok(ClipPick { path: copy.to_string_lossy().into_owned(), kind, size: total as u64, title, has_audio, cut: false })
}

/// Fichier envoyé depuis la page du téléphone.
pub fn from_upload(app: &AppHandle, ext: &str, file: &Path) -> Result<ClipPick, String> {
    let ext = if ext == "jpeg" { "jpg" } else { ext };
    // MOV : vidéo d'iPhone, que l'appli du pote ne lit pas telle quelle.
    let mov = matches!(ext, "mov" | "m4v");
    let kind = if mov { "video" } else { kind_of(ext).ok_or("choisis une image (PNG, JPG, GIF, WebP) ou une vidéo (MP4, WebM, MOV)")? };
    let read = |p: &Path| fs::read(p).map_err(|e| e.to_string());
    let size = fs::metadata(file).map_err(|e| e.to_string())?.len();
    if size <= MAX_MEDIA && !mov {
        return keep_for_sending(app, &read(file)?, ext, String::new(), None);
    }
    // Trop lourd pour le salon : allégé d'abord.
    if ext == "gif" {
        return Err("GIF trop lourd (14 Mo au plus)".into());
    }
    let tools = app.state::<AppState>().data_dir().join("tools");
    let ff = tauri::async_runtime::block_on(youtube::ensure_ffmpeg(&tools, |_| {}))?;
    let ext = if kind == "video" { "mp4" } else { "jpg" };
    let small = file.with_extension(format!("leger.{ext}"));
    let args = if kind == "video" {
        youtube::shrink_video_args(file, &small)
    } else {
        youtube::shrink_image_args(file, photo_turn(&read(file)?).unwrap_or(""), &small)
    };
    let t = Instant::now();
    let pick = youtube::run_ffmpeg(&ff, args, &small).and_then(|()| read(&small)).and_then(|d| {
        journal::write(&format!("Téléphone : fichier allégé en {:.1} s ({} Mo → {:.1} Mo)", t.elapsed().as_secs_f32(), size >> 20, d.len() as f64 / 1_048_576.0));
        keep_for_sending(app, &d, ext, String::new(), None)
    });
    let _ = fs::remove_file(&small);
    pick
}

/// GIF choisi dans la recherche GIPHY.
#[tauri::command]
pub async fn clip_from_gif(app: AppHandle, url: String) -> Result<ClipPick, String> {
    let (data, ext) = giphy::download(&url).await?;
    let pick = keep_for_sending(&app, &data, ext, String::new(), None)?;
    let state = app.state::<AppState>();
    let mut gifs = state.clips.gifs.lock_ok();
    if gifs.len() >= 200 {
        gifs.clear();
    }
    gifs.insert(pick.path.clone(), url);
    Ok(pick)
}

/// Vidéos YouTube trouvées par mots-clés, pour l'onglet « Lien vidéo ».
#[tauri::command]
pub async fn clip_search_videos(app: AppHandle, query: String, start: Option<u32>) -> Result<Vec<youtube::Found>, String> {
    // Même recherche refaite (fenêtre rouverte, téléphone) : réponse tout de
    // suite plutôt que de relancer yt-dlp, pendant 10 minutes.
    /// (recherche, page, quand, résultats)
    type Cached = (String, u32, Instant, Vec<youtube::Found>);
    static CACHE: Mutex<Vec<Cached>> = Mutex::new(Vec::new());
    let key = query.trim().to_lowercase();
    let start = start.unwrap_or(1);
    {
        let mut cache = CACHE.lock_ok();
        cache.retain(|c| c.2.elapsed() < Duration::from_secs(600));
        if let Some(c) = cache.iter().find(|c| c.0 == key && c.1 == start) {
            return Ok(c.3.clone());
        }
    }
    let state = app.state::<AppState>();
    let data_dir = state.data_dir();
    let status = |msg: &str| {
        let _ = app.emit("youtube-status", msg);
    };
    let exe = youtube::ensure(&data_dir.join("tools"), status).await?;
    let found = tauri::async_runtime::spawn_blocking(move || youtube::search(&exe, &query, start, 12))
        .await
        .map_err(|e| e.to_string())??;
    if !found.is_empty() {
        let mut cache = CACHE.lock_ok();
        if cache.len() >= 30 {
            cache.remove(0);
        }
        cache.push((key, start, Instant::now(), found.clone()));
    }
    Ok(found)
}

/// Vidéo d'un lien (YouTube, TikTok, X, Reddit…), avec yt-dlp.
/// `start_s` : début du passage voulu. `cut` : vidéo longue, on ne récupère
/// que ce passage (avec ffmpeg). Sans `cut`, la vidéo entière est récupérée,
/// et si elle est trop lourde, seulement le passage qui commence à `start_s`.
#[tauri::command]
pub async fn clip_from_link(app: AppHandle, url: String, start_s: Option<f64>, cut: Option<bool>) -> Result<ClipPick, String> {
    let state = app.state::<AppState>();
    if !youtube::is_web_link(&url) {
        return Err("colle un lien qui commence par https://".into());
    }
    if state.youtube_busy.swap(true, Ordering::SeqCst) {
        return Err("un téléchargement de vidéo est déjà en cours".into());
    }
    let res = async {
        let data_dir = state.data_dir();
        let status = |msg: &str| {
            let _ = app.emit("youtube-status", msg);
        };
        let tools = data_dir.join("tools");
        let exe = youtube::ensure(&tools, status).await?;
        let work_dir = data_dir.join("extrait-tmp");
        let start = start_s.unwrap_or(0.0).clamp(0.0, 36_000.0);
        let fetch = |ffmpeg: Option<PathBuf>| {
            let (exe, url, wd, app2) = (exe.clone(), url.clone(), work_dir.clone(), app.clone());
            tauri::async_runtime::spawn_blocking(move || {
                youtube::download_video(&exe, &url, &wd, ffmpeg.as_deref().map(|f| (start, f)), |p| {
                    let _ = app2.emit("clip-progress", p.round() as u32);
                })
            })
        };
        let mut was_cut = cut.unwrap_or(false);
        let got = if was_cut {
            let ffmpeg = youtube::ensure_ffmpeg(&tools, status).await?;
            fetch(Some(ffmpeg)).await.map_err(|e| e.to_string())?
        } else {
            match fetch(None).await.map_err(|e| e.to_string())? {
                // Trop lourde entière : on ne prend que le passage.
                Err(e) if e == youtube::TOO_BIG => {
                    status("Vidéo longue : on ne récupère que le passage (40 s)…");
                    let ffmpeg = youtube::ensure_ffmpeg(&tools, status).await?;
                    was_cut = true;
                    fetch(Some(ffmpeg)).await.map_err(|e| e.to_string())?
                }
                other => other,
            }
        };
        youtube::update_in_background(&exe);
        // Publication Instagram avec seulement une photo : on envoie la photo
        // (avec un son à choisir, comme une image).
        if matches!(&got, Err(e) if e == youtube::NO_VIDEO) && youtube::is_instagram(&url) {
            status("Pas de vidéo dans cette publication : on prend la photo…");
            let (image, ext, title) = youtube::instagram_image(&exe, &url).await?;
            return keep_for_sending(&app, &image, ext, title, None);
        }
        let got = got?;
        let ext_of = |p: &Path| p.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_lowercase();
        let ext = ext_of(&got.video);
        // La vidéo, et la piste audio à part avec son extension s'il y en a une.
        type Media = (Vec<u8>, Option<(Vec<u8>, String)>);
        let read = || -> Result<Media, String> {
            let video = fs::read(&got.video).map_err(|e| e.to_string())?;
            let audio = match &got.audio {
                Some(a) => Some((fs::read(a).map_err(|e| e.to_string())?, ext_of(a))),
                None => None,
            };
            Ok((video, audio))
        };
        let files = read();
        let _ = fs::remove_dir_all(&work_dir);
        let (video, audio) = files?;
        let mut pick = keep_for_sending(&app, &video, &ext, got.title, audio)?;
        pick.cut = was_cut;
        // Un passage seul part aussi par lien : le pote récupère le même
        // passage (ffmpeg chez lui aussi), sans passer par le relais.
        state.clips.links.lock_ok().insert(pick.path.clone(), url.clone());
        if was_cut {
            state.clips.cuts.lock_ok().insert(pick.path.clone(), (start * 1000.0) as u64);
        }
        Ok(pick)
    }
    .await;
    state.youtube_busy.store(false, Ordering::SeqCst);
    res
}

/// Fin du passage choisi (30 s au plus après le début) ; `None` = jusqu'au bout.
fn video_end(start_ms: u64, end_s: Option<f64>) -> Option<u64> {
    let end_ms = (end_s?.clamp(0.0, 36_030.0) * 1000.0) as u64;
    (end_ms > start_ms).then(|| end_ms.min(start_ms + 30_000))
}

/// Passages enlevés d'une vidéo, rangés et gardés dans le passage envoyé.
fn video_cuts(cuts: Option<Vec<Cut>>, start_ms: u64, end_ms: Option<u64>) -> Vec<Cut> {
    crate::cuts::clean(cuts.unwrap_or_default(), start_ms, end_ms.unwrap_or(start_ms + 30_000))
}

/// Les mêmes passages, en secondes depuis le début du passage (pour ffmpeg).
fn rel_cuts(cuts: &[Cut], start_ms: u64, end_ms: Option<u64>) -> Vec<(f64, f64)> {
    video_cuts(Some(cuts.to_vec()), start_ms, end_ms)
        .iter()
        .map(|c| ((c.from_ms - start_ms) as f64 / 1000.0, (c.to_ms - start_ms) as f64 / 1000.0))
        .collect()
}

/// Message quand ffmpeg manque pour recoller une vidéo coupée.
const NEED_FFMPEG_FOR_CUTS: &str = "pour enlever un passage de la vidéo, l'appli installe son outil vidéo : réessaie dans une minute";

/// Le son d'une vidéo prête à l'envoi : à part (« <nom>-son.m4a ») ou dans la vidéo.
pub(crate) fn video_sound(dir: &Path, media: &Path) -> PathBuf {
    let stem = media.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
    ["m4a", "mp3", "aac"].iter().map(|e| dir.join(format!("{stem}-son.{e}"))).find(|p| p.exists()).unwrap_or_else(|| media.to_path_buf())
}

/// « Écouter » avant d'envoyer : joue chez soi (casque) le son tel que le pote
/// l'entendra (même passage, même volume, même réglage du niveau).
#[tauri::command]
pub async fn clip_listen(
    app: AppHandle,
    media: String,
    sound_id: Option<String>,
    start_s: Option<f64>,
    end_s: Option<f64>,
    volume: Option<f32>,
    at_s: Option<f64>,
    cuts: Option<Vec<Cut>>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let media = sendable(&state, &media)?;
    let dir = clips_dir(&state).join("envoi");
    let ext = media.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let (path, start_ms, end_ms, vol, cuts) = match sound_id.filter(|s| !s.is_empty()) {
        Some(id) => {
            let s = find_sound(&state, &id)?;
            (s.path.clone(), s.start_ms, s.end_ms, s.volume, s.cuts)
        }
        None if kind_of(&ext) == Some("video") => {
            let start_ms = (start_s.unwrap_or(0.0).clamp(0.0, 36_000.0) * 1000.0) as u64;
            let end_ms = video_end(start_ms, end_s);
            (video_sound(&dir, &media), start_ms, end_ms, volume.unwrap_or(1.0), video_cuts(cuts, start_ms, end_ms))
        }
        None => return Err("pas de son à écouter".into()),
    };
    let at_ms = at_s.map(|s| (s.clamp(0.0, 36_000.0) * 1000.0) as u64);
    play_audio(app.clone(), path, start_ms, end_ms, vol, false, false, at_ms, cuts).await
}

/// Extraits convertis gardés (un renvoi du même passage repart tout de suite).
const READY_KEEP: usize = 10;

/// Convertit la vidéo à envoyer en extrait « propre » (voir
/// `youtube::normalize_clip`). `None` : ffmpeg pas encore là (installé en
/// arrière-plan pour les prochains envois), conversion ratée ou trop
/// lourde : la vidéo part alors telle quelle, comme avant.
/// `cuts` : passages enlevés au milieu (ms dans la vidéo), recollés ici.
async fn prepare_video(app: &AppHandle, dir: &Path, media: &Path, start_s: Option<f64>, end_s: Option<f64>, with_sound: bool, cuts: &[Cut]) -> Option<PathBuf> {
    let state = app.state::<AppState>();
    let data_dir = state.data_dir();
    let tools = data_dir.join("tools");
    let Some(ff) = youtube::ffmpeg_ready(&tools) else {
        if cfg!(windows) && !state.clips.ffmpeg_asked.swap(true, Ordering::SeqCst) {
            journal::write("Extrait : installation de ffmpeg pour les prochaines vidéos envoyées");
            tauri::async_runtime::spawn(async move {
                let _ = youtube::ensure_ffmpeg(&tools, |_| {}).await;
            });
        }
        return None;
    };
    let start_ms = if with_sound { (start_s.unwrap_or(0.0).clamp(0.0, 36_000.0) * 1000.0) as u64 } else { 0 };
    let end_ms = if with_sound { video_end(start_ms, end_s) } else { None };
    let dur_ms = end_ms.map(|e| e - start_ms).unwrap_or(30_000);
    let rel = if with_sound { rel_cuts(cuts, start_ms, end_ms) } else { Vec::new() };
    let side = video_sound(dir, media);
    let side = (side != media).then_some(side);
    let ready_dir = clips_dir(&state).join("pret");
    fs::create_dir_all(&ready_dir).ok()?;
    let stem = media.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
    let cut_tag = if rel.is_empty() { String::new() } else { format!("-c{:x}", crate::cuts::fingerprint(&video_cuts(Some(cuts.to_vec()), start_ms, end_ms))) };
    let out = ready_dir.join(format!("{stem}-{start_ms}-{dur_ms}{cut_tag}{}.mp4", if with_sound { "" } else { "-muet" }));
    if !out.exists() {
        let (media, out2) = (media.to_path_buf(), out.clone());
        let t = Instant::now();
        let res = tauri::async_runtime::spawn_blocking(move || {
            youtube::normalize_clip(&ff, &media, side.as_deref(), start_ms as f64 / 1000.0, dur_ms as f64 / 1000.0, with_sound, &rel, &out2)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        match res {
            Ok(()) => journal::write(&format!("Extrait : vidéo préparée en {:.1} s", t.elapsed().as_secs_f32())),
            Err(e) => {
                journal::write(&format!("Extrait : vidéo envoyée telle quelle ({e})"));
                return None;
            }
        }
        trim_dir(&ready_dir, READY_KEEP);
    }
    let size = fs::metadata(&out).ok()?.len();
    (size <= MAX_MEDIA).then_some(out)
}

/// Photo de plus de 400 Ko allégée avant l'envoi (voir
/// `youtube::shrink_image_args`) : une photo de téléphone de 4 Mo en fait
/// quelques centaines de Ko. `None` : pas de ffmpeg, GIF animé, photo en
/// miroir, ou rien à gagner ; elle part alors telle quelle.
async fn prepare_image(app: &AppHandle, media: &Path, ext: &str) -> Option<PathBuf> {
    let state = app.state::<AppState>();
    let data_dir = state.data_dir();
    let ff = youtube::ffmpeg_ready(&data_dir.join("tools"))?;
    let size = fs::metadata(media).ok()?.len();
    if size < 400 * 1024 || !matches!(ext, "jpg" | "jpeg" | "png") {
        return None;
    }
    let data = fs::read(media).ok()?;
    let (turn, out_ext) = if ext == "png" {
        ("", if png_has_alpha(&data) { "png" } else { "jpg" })
    } else {
        (photo_turn(&data)?, "jpg")
    };
    let ready_dir = clips_dir(&state).join("pret");
    fs::create_dir_all(&ready_dir).ok()?;
    let stem = media.file_stem().and_then(|s| s.to_str()).unwrap_or("photo");
    let out = ready_dir.join(format!("{stem}-photo.{out_ext}"));
    if !out.exists() {
        let (src, out2, turn) = (media.to_path_buf(), out.clone(), turn.to_string());
        let res = tauri::async_runtime::spawn_blocking(move || youtube::run_ffmpeg(&ff, youtube::shrink_image_args(&src, &turn, &out2), &out2))
            .await
            .ok()?;
        if let Err(e) = res {
            journal::write(&format!("Extrait : photo envoyée telle quelle ({e})"));
            return None;
        }
        trim_dir(&ready_dir, READY_KEEP);
    }
    let small = fs::metadata(&out).ok()?.len();
    journal::write(&format!("Extrait : photo allégée ({} Ko → {} Ko)", size / 1024, small / 1024));
    (small < size * 9 / 10).then_some(out)
}

/// Le passage joué d'un son de pad joint à un extrait (30 s au plus), en
/// AAC : un son ajouté depuis YouTube est souvent le morceau entier (plusieurs
/// Mo) dont on ne joue que quelques secondes. `None` : son déjà léger, pas
/// de ffmpeg ou conversion ratée ; il part alors tel quel.
async fn prepare_sound(app: &AppHandle, sound: &Sound) -> Option<PathBuf> {
    if !sound.cuts.is_empty() {
        if let Some(p) = prepare_cut_sound(app, sound).await {
            return Some(p);
        }
    }
    let state = app.state::<AppState>();
    let size = fs::metadata(&sound.path).ok()?.len();
    if size < 512 * 1024 {
        return None;
    }
    let data_dir = state.data_dir();
    let ff = youtube::ffmpeg_ready(&data_dir.join("tools"))?;
    let start_ms = sound.start_ms;
    let end_ms = sound.end_ms.or(sound.analysis.map(|a| a.duration_ms)).unwrap_or(start_ms + 30_000);
    let dur_ms = end_ms.saturating_sub(start_ms).clamp(500, 30_000);
    let ready_dir = clips_dir(&state).join("pret");
    fs::create_dir_all(&ready_dir).ok()?;
    // Nommé d'après le fichier : un fichier remplacé donne un nouveau passage.
    let stem = sound.path.file_stem().and_then(|s| s.to_str()).unwrap_or("son");
    let out = ready_dir.join(format!("{stem}-{start_ms}-{dur_ms}-son.m4a"));
    if !out.exists() {
        let (src, out2) = (sound.path.clone(), out.clone());
        let args = youtube::cut_sound_args(&src, start_ms as f64 / 1000.0, dur_ms as f64 / 1000.0, &out2);
        let res = tauri::async_runtime::spawn_blocking(move || youtube::run_ffmpeg(&ff, args, &out2)).await.ok()?;
        if let Err(e) = res {
            journal::write(&format!("Extrait : son envoyé tel quel ({e})"));
            return None;
        }
        trim_dir(&ready_dir, READY_KEEP);
    }
    let small = fs::metadata(&out).ok()?.len();
    (small < size * 9 / 10).then_some(out)
}

/// Son avec des passages enlevés : le pote (même avec une ancienne version)
/// ne sait pas les sauter, il reçoit donc le passage tel qu'on l'entend, en
/// AAC (en WAV sans ffmpeg). `None` : rien d'enlevé dans le passage joué, ou
/// échec ; le son part alors comme avant.
async fn prepare_cut_sound(app: &AppHandle, sound: &Sound) -> Option<PathBuf> {
    let state = app.state::<AppState>();
    let ready_dir = clips_dir(&state).join("pret");
    fs::create_dir_all(&ready_dir).ok()?;
    let ff = youtube::ffmpeg_ready(&state.data_dir().join("tools"));
    let stem = sound.path.file_stem().and_then(|s| s.to_str()).unwrap_or("son");
    let name = format!("{stem}-{}-{}-{:x}-son", sound.start_ms, sound.end_ms.unwrap_or(0), crate::cuts::fingerprint(&sound.cuts));
    let (m4a, wav) = (ready_dir.join(format!("{name}.m4a")), ready_dir.join(format!("{name}.wav")));
    if ff.is_some() && m4a.exists() {
        return Some(m4a);
    }
    if ff.is_none() && wav.exists() {
        return Some(wav);
    }
    let s = sound.clone();
    let data = match tauri::async_runtime::spawn_blocking(move || crate::cuts::kept_wav(&s)).await.ok()?? {
        Ok(d) => d,
        Err(e) => {
            journal::write(&format!("Extrait : passages enlevés non appliqués ({e})"));
            return None;
        }
    };
    fs::write(&wav, &data).ok()?;
    trim_dir(&ready_dir, READY_KEEP);
    let Some(ff) = ff else { return Some(wav) };
    let (src, out) = (wav.clone(), m4a.clone());
    let res = tauri::async_runtime::spawn_blocking(move || youtube::run_ffmpeg(&ff, youtube::cut_sound_args(&src, 0.0, 30.0, &out), &out)).await.ok()?;
    match res {
        Ok(()) => {
            let _ = fs::remove_file(&wav);
            Some(m4a)
        }
        // Pas d'AAC : le WAV part quand même.
        Err(e) => {
            journal::write(&format!("Extrait : son envoyé en WAV ({e})"));
            Some(wav)
        }
    }
}

/// Filtre de ffmpeg qui remet une photo à l'endroit. `None` : photo en miroir.
fn photo_turn(data: &[u8]) -> Option<&'static str> {
    match jpeg_orientation(data) {
        1 => Some(""),
        3 => Some("transpose=1,transpose=1"),
        6 => Some("transpose=1"),
        8 => Some("transpose=2"),
        _ => None,
    }
}

/// Sens d'une photo JPEG d'après son étiquette EXIF (1 : à l'endroit).
fn jpeg_orientation(data: &[u8]) -> u16 {
    let get16 = |b: &[u8], le: bool| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) };
    let get32 = |b: &[u8], le: bool| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    let read = || -> Option<u16> {
        if data.get(..2)? != [0xFF, 0xD8] {
            return None;
        }
        let mut i = 2;
        while i + 4 <= data.len() && data[i] == 0xFF {
            let marker = data[i + 1];
            let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
            if marker == 0xDA || len < 2 {
                return None;
            }
            let seg = data.get(i + 4..i + 2 + len)?;
            if marker == 0xE1 && seg.starts_with(b"Exif\0\0") {
                let tiff = &seg[6..];
                let le = match tiff.get(..2)? {
                    b"II" => true,
                    b"MM" => false,
                    _ => return None,
                };
                let ifd = get32(tiff.get(4..8)?, le) as usize;
                let count = get16(tiff.get(ifd..ifd + 2)?, le) as usize;
                for k in 0..count.min(64) {
                    let e = tiff.get(ifd + 2 + k * 12..ifd + 14 + k * 12)?;
                    if get16(&e[0..2], le) == 0x0112 {
                        return Some(get16(&e[8..10], le));
                    }
                }
                return None;
            }
            i += 2 + len;
        }
        None
    };
    read().unwrap_or(1)
}

/// Une image PNG avec de la transparence (elle reste en PNG).
fn png_has_alpha(data: &[u8]) -> bool {
    let color = data.get(25).copied().unwrap_or(6);
    let head = &data[..data.len().min(64 * 1024)];
    matches!(color, 4 | 6) || head.windows(4).any(|w| w == b"tRNS")
}

/// « Envoyer à » : tout le salon, et soi-même aussi pour tester.
const ME_TOO: &str = "*moi";

/// Style du texte en gros, réduit aux mots connus.
fn text_style(style: &str) -> String {
    ["haut", "petit"].into_iter().filter(|w| style.split_whitespace().any(|s| s == *w)).collect::<Vec<_>>().join(" ")
}

/// Envoie l'extrait à un pote (ou à tout le salon si `to` est vide).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn send_clip(
    app: AppHandle,
    media: String,
    sound_id: Option<String>,
    title: String,
    to: Option<String>,
    start_s: Option<f64>,
    end_s: Option<f64>,
    volume: Option<f32>,
    style: Option<String>,
    cuts: Option<Vec<Cut>>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let style = text_style(style.as_deref().unwrap_or(""));
    let recent_style = style.clone();
    let media = sendable(&state, &media)?;
    let dir = clips_dir(&state).join("envoi");
    let media_ext = media.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    kind_of(&media_ext).ok_or("format non pris en charge")?;
    // Passages enlevés au milieu d'une vidéo : elle part recollée, en fichier.
    let cuts = if kind_of(&media_ext) == Some("video") {
        let start_ms = (start_s.unwrap_or(0.0).clamp(0.0, 36_000.0) * 1000.0) as u64;
        video_cuts(cuts, start_ms, video_end(start_ms, end_s))
    } else {
        Vec::new()
    };
    let path_key = media.to_string_lossy().into_owned();
    // Par lien seulement si tous ceux qui reçoivent ont une appli qui sait
    // le faire : une version d'avant ne recevrait rien (envoi muet).
    let receivers = to.as_deref().filter(|t| *t != ME_TOO).unwrap_or("");
    let link = (kind_of(&media_ext) == Some("video") && sound_id.as_deref().unwrap_or("").is_empty())
        .then(|| link_for(&state, &path_key))
        .flatten()
        .filter(|(l, _)| youtube::is_shareable_link(l))
        .filter(|_| cuts.is_empty())
        .filter(|(_, cut)| match cut {
            Some(_) => state.extras.room.cut_links_ok(receivers),
            None => state.extras.room.links_ok(receivers),
        });
    if let Some((link, cut_ms)) = link {
        // Vidéo d'un site : seul le lien et le passage partent.
        let room = &state.extras.room;
        let with_me = to.as_deref() == Some(ME_TOO);
        let to = to.filter(|t| !t.is_empty() && t != ME_TOO).unwrap_or_default();
        if !to.is_empty() && !room.status().members.iter().any(|m| m.id == to) {
            return Err("ce pote n'est plus en ligne".into());
        }
        let title: String = title.trim().chars().take(60).collect();
        let start_ms = (start_s.unwrap_or(0.0).clamp(0.0, 36_000.0) * 1000.0) as u64;
        // Passage seul : les temps sont donnés dans la vidéo du lien.
        let offset = cut_ms.unwrap_or(0);
        let msg = Msg::Clip {
            from: room.my_id(),
            name: room.my_name(),
            to,
            title: title.clone(),
            link: link.clone(),
            start_ms: start_ms + offset,
            end_ms: video_end(start_ms, end_s).map(|e| e + offset),
            volume: Some(volume.unwrap_or(1.0).clamp(0.0, 2.0)),
            cut: cut_ms.is_some(),
            style,
        };
        if with_me {
            room.expect_echo();
        }
        room.publish(&msg).await?;
        journal::write("Extrait : lien envoyé (le pote télécharge la vidéo)");
        *state.extras.last_sent.lock_ok() = Some(Instant::now());
        add_recent(&state, Recent {
            path: path_key,
            kind: "video".into(),
            title,
            start_s,
            end_s,
            volume,
            sound_id: None,
            from: None,
            sound: None,
            at: now_secs(),
            link: Some(link),
            cut_ms,
            style: recent_style,
            origin: None,
            cuts: Vec::new(),
        });
        return Ok(());
    }
    // GIF de GIPHY sans son : seule son adresse part, chaque pote le
    // télécharge chez GIPHY. Envoyé en fichier, il prenait jusqu'à 5 Mo de
    // la place du relais (environ 100 Mo toutes les 3 h), vite remplie.
    let pad_sound = sound_id.as_deref().is_some_and(|s| !s.is_empty());
    let gif = (kind_of(&media_ext) == Some("image") && !pad_sound)
        .then(|| state.clips.gifs.lock_ok().get(&path_key).cloned())
        .flatten()
        .filter(|u| giphy::allowed(u))
        .filter(|_| state.extras.room.gif_links_ok(receivers));
    if let Some(gif) = gif {
        let room = &state.extras.room;
        let with_me = to.as_deref() == Some(ME_TOO);
        let to = to.filter(|t| !t.is_empty() && t != ME_TOO).unwrap_or_default();
        if !to.is_empty() && !room.status().members.iter().any(|m| m.id == to) {
            return Err("ce pote n'est plus en ligne".into());
        }
        let title: String = title.trim().chars().take(60).collect();
        let msg = Msg::Clip {
            from: room.my_id(),
            name: room.my_name(),
            to,
            title: title.clone(),
            link: gif,
            start_ms: 0,
            end_ms: None,
            volume: None,
            cut: false,
            style,
        };
        if with_me {
            room.expect_echo();
        }
        room.publish(&msg).await?;
        journal::write("Extrait : GIF envoyé par son adresse (le pote le prend chez GIPHY)");
        *state.extras.last_sent.lock_ok() = Some(Instant::now());
        add_recent(&state, Recent {
            path: path_key,
            kind: "image".into(),
            title,
            start_s: None,
            end_s: None,
            volume: None,
            sound_id: None,
            from: None,
            sound: None,
            at: now_secs(),
            link: None,
            cut_ms: None,
            style: recent_style,
            origin: None,
            cuts: Vec::new(),
        });
        return Ok(());
    }
    // Vidéo convertie avant l'envoi (H.264 + AAC, passage coupé) : elle se
    // lit sans à-coup chez le pote et commence à 0. Sinon, telle quelle.
    // Une photo lourde est allégée de la même façon.
    let ready = match kind_of(&media_ext) {
        Some("video") => prepare_video(&app, &dir, &media, start_s, end_s, !pad_sound, &cuts).await,
        Some("image") => prepare_image(&app, &media, &media_ext).await,
        _ => None,
    };
    let video_ready = ready.is_some() && kind_of(&media_ext) == Some("video");
    if !cuts.is_empty() && !video_ready {
        return Err(NEED_FFMPEG_FOR_CUTS.into());
    }
    let media_data = fs::read(ready.as_deref().unwrap_or(&media)).map_err(|_| "image ou vidéo introuvable, choisis-la à nouveau".to_string())?;
    let media_ext = match &ready {
        Some(p) => p.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_lowercase(),
        None => media_ext,
    };
    let sound = match sound_id.filter(|s| !s.is_empty()) {
        Some(id) => Some(find_sound(&state, &id)?),
        None => None,
    };
    let (sound_data, header) = match &sound {
        Some(s) => {
            // Seul le passage joué part, s'il pèse lourd (déjà coupé : il
            // commence à 0 et finit au bout du fichier).
            let (path, ext, start_ms, end_ms) = match prepare_sound(&app, s).await {
                Some(p) => {
                    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("m4a").to_lowercase();
                    (p, ext, 0, None)
                }
                None => (s.path.clone(), s.path.extension().and_then(|e| e.to_str()).unwrap_or("mp3").to_lowercase(), s.start_ms, s.end_ms),
            };
            let data = fs::read(&path).map_err(|e| e.to_string())?;
            let h = Header {
                sound_ext: ext,
                sound_len: data.len() as u64,
                start_ms,
                end_ms,
                volume: s.volume,
                ..Default::default()
            };
            (data, h)
        }
        None => {
            // Vidéo : elle peut commencer plus loin que le début, et son son
            // peut être à part (« <nom>-son.m4a », Shorts YouTube).
            let start_ms = (start_s.unwrap_or(0.0).clamp(0.0, 36_000.0) * 1000.0) as u64;
            let video_volume = volume.unwrap_or(1.0).clamp(0.0, 2.0);
            let end_ms = video_end(start_ms, end_s);
            let stem = media.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            let side = ["m4a", "mp3", "aac"].iter().map(|e| dir.join(format!("{stem}-son.{e}"))).find(|p| p.exists());
            // Une image reçue avec son son (renvoyée depuis l'historique) le garde.
            match side.filter(|_| !video_ready) {
                // Vidéo convertie : déjà coupée, son compris.
                _ if video_ready => (Vec::new(), Header { volume: video_volume, ..Default::default() }),
                Some(p) => {
                    let data = fs::read(&p).map_err(|e| e.to_string())?;
                    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("m4a").to_string();
                    let h = Header { sound_ext: ext, sound_len: data.len() as u64, start_ms, volume: video_volume, end_ms, ..Default::default() };
                    (data, h)
                }
                None => (Vec::new(), Header { volume: video_volume, start_ms, end_ms, ..Default::default() }),
            }
        }
    };
    let header = Header { media_ext, media_len: media_data.len() as u64, ..header };
    let data = pack(&header, &media_data, &sound_data);
    if data.len() as u64 > MAX_CLIP {
        return Err("l'extrait et son son font plus de 14 Mo ensemble : prends plus court".into());
    }
    let room = &state.extras.room;
    let with_me = to.as_deref() == Some(ME_TOO);
    let to = to.filter(|t| !t.is_empty() && t != ME_TOO).unwrap_or_default();
    if !to.is_empty() && !room.status().members.iter().any(|m| m.id == to) {
        return Err("ce pote n'est plus en ligne".into());
    }
    let title: String = title.trim().chars().take(60).collect();
    let msg_title = title.clone();
    let to_all = to.is_empty();
    let msg = Msg::Clip { from: room.my_id(), name: room.my_name(), to, title, link: String::new(), start_ms: 0, end_ms: None, volume: None, cut: false, style };
    if with_me {
        room.expect_echo();
    }
    let mb = data.len() as f64 / 1_048_576.0;
    journal::write(&format!("Extrait : envoi de {mb:.1} Mo{}", if to_all { " au salon" } else { "" }));
    let sent = Instant::now();
    // Le même extrait renvoyé (à un autre pote, ou depuis l'historique)
    // ne repart pas : le relais l'a encore.
    let key = format!("clip-{}", crate::share::key_of(&data));
    if let Err(e) = room.send_file(&msg, &key, "extrait.sbclip", || Ok(data)).await {
        journal::write(&format!("Extrait : envoi raté après {} s ({e})", sent.elapsed().as_secs()));
        return Err(e);
    }
    journal::write(&format!("Extrait : envoyé en {} s", sent.elapsed().as_secs()));
    *state.extras.last_sent.lock_ok() = Some(Instant::now());
    let is_video = kind_of(&media.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase()) == Some("video");
    add_recent(&state, Recent {
        path: media.to_string_lossy().into_owned(),
        kind: if is_video { "video" } else { "image" }.into(),
        title: msg_title,
        start_s: start_s.filter(|_| is_video),
        end_s: end_s.filter(|_| is_video),
        volume: volume.filter(|_| is_video),
        sound_id: sound.map(|s| s.id),
        from: None,
        sound: None,
        at: now_secs(),
        link: None,
        cut_ms: None,
        style: recent_style,
        origin: None,
        cuts,
    });
    Ok(())
}

/// Télécharge la vidéo d'un extrait reçu par lien, rangée dans `dir` sous
/// `<id>.<ext>` (et `<id>-son.<ext>` quand le son est à part). Si la vidéo
/// entière est trop lourde ici (formats différents chez le pote) et que
/// ffmpeg est déjà là, seul le passage est pris : le dernier élément dit
/// alors où commence le fichier (ms) dans la vidéo d'origine.
async fn fetch_link(app: &AppHandle, url: &str, dir: &Path, id: &str, start_ms: u64, cut: bool) -> Result<(PathBuf, Option<PathBuf>, u64), String> {
    if !youtube::is_shareable_link(url) {
        return Err("lien non accepté".into());
    }
    let state = app.state::<AppState>();
    let data_dir = state.data_dir();
    let tools = data_dir.join("tools");
    let exe = youtube::ensure(&tools, |_| {}).await?;
    // Vidéo longue : ffmpeg (installé la première fois) pour n'en prendre
    // que le passage.
    let ffmpeg = if cut { Some(youtube::ensure_ffmpeg(&tools, |_| {}).await?) } else { None };
    let work = data_dir.join(format!("extrait-recu-{id}"));
    let (url, dir, id) = (url.to_string(), dir.to_path_buf(), id.to_string());
    let rt = tauri::async_runtime::handle();
    tauri::async_runtime::spawn_blocking(move || {
        let section = |ff: &Path| youtube::download_video(&exe, &url, &work, Some((start_ms as f64 / 1000.0, ff)), |_| {});
        let mut offset = 0;
        let mut res = match &ffmpeg {
            Some(ff) => {
                offset = start_ms;
                section(ff)
            }
            None => youtube::download_video(&exe, &url, &work, None, |_| {}),
        };
        if ffmpeg.is_none() && res.as_ref().err().is_some_and(|e| e == youtube::TOO_BIG) {
            // Trop lourde entière ici : le passage seul.
            if let Ok(ff) = rt.block_on(youtube::ensure_ffmpeg(&tools, |_| {})) {
                offset = start_ms;
                res = section(&ff);
            }
        }
        let res = res.and_then(|got| {
            let ext = |p: &Path| p.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_lowercase();
            let media = dir.join(format!("{id}.{}", ext(&got.video)));
            fs::copy(&got.video, &media).map_err(|e| e.to_string())?;
            let sound = match &got.audio {
                Some(a) => {
                    let p = dir.join(format!("{id}-son.{}", ext(a)));
                    fs::copy(a, &p).map_err(|e| e.to_string())?;
                    Some(p)
                }
                None => None,
            };
            Ok((media, sound, offset))
        });
        let _ = fs::remove_dir_all(&work);
        res
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Un extrait arrive d'un pote.
#[allow(clippy::too_many_arguments)]
pub async fn receive(
    app: &AppHandle,
    from: String,
    name: String,
    title: String,
    url: Option<String>,
    direct: bool,
    link: Option<LinkClip>,
    style: String,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mode = state.config.lock_ok().settings.clips_mode.clone();
    if mode == "off" {
        return Ok(());
    }
    if extras::is_blocked(&state, &from) {
        journal::write(&format!("Extrait de {name} ignoré (bloqué)"));
        return Ok(());
    }
    // « Ne pas déranger » : l'extrait est quand même récupéré et rangé dans
    // l'historique (« Reçus »), pour le regarder plus tard.
    let quiet = state.clips.dnd.load(Ordering::SeqCst);
    if url.is_none() && link.is_none() {
        return Ok(());
    }
    {
        let mut last = state.clips.last_from.lock_ok();
        if last.get(&from).is_some_and(|t| t.elapsed() < SPAM_GAP) {
            return Ok(());
        }
        last.insert(from.clone(), Instant::now());
    }
    let dir = clips_dir(&state).join("recus");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    trim_dir(&dir, 40);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let got = Instant::now();
    // Un GIF reçu par son adresse GIPHY n'est pas un lien de vidéo.
    let link_url = link.as_ref().map(|l| l.url.clone()).filter(|u| !giphy::allowed(u));
    let mut cut_ms = None;
    let (kind, media_path, sound_path, start_ms, end_ms, volume) = match (link, url) {
        (Some(l), _) if giphy::allowed(&l.url) => {
            let (data, ext) = match giphy::download(&l.url).await {
                Ok(x) => x,
                Err(e) => {
                    journal::write(&format!("Extrait de {name} : GIF pas récupéré chez GIPHY ({e})"));
                    return Err(e);
                }
            };
            let media = dir.join(format!("{id}.{ext}"));
            fs::write(&media, data).map_err(|e| e.to_string())?;
            journal::write(&format!("Extrait de {name} : GIF récupéré chez GIPHY en {} s", got.elapsed().as_secs()));
            ("image", media, None, 0, None, 1.0)
        }
        (Some(l), _) => {
            // Vidéo déjà là (son propre extrait « moi compris », ou déjà
            // reçue) : copiée tout de suite au lieu d'être retéléchargée.
            let have = already_have(&state, &l.url).and_then(|(media, sound)| {
                let ext = |p: &Path| p.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_lowercase();
                let m = dir.join(format!("{id}.{}", ext(&media)));
                fs::copy(&media, &m).ok()?;
                let s = match sound {
                    Some(s) => {
                        let p = dir.join(format!("{id}-son.{}", ext(&s)));
                        fs::copy(&s, &p).ok()?;
                        Some(p)
                    }
                    None => None,
                };
                Some((m, s))
            });
            let (media, sound, offset) = match have {
                Some((m, s)) => (m, s, 0),
                None => match fetch_link(app, &l.url, &dir, &id, l.start_ms, l.cut).await {
                    Ok(f) => {
                        journal::write(&format!("Extrait de {name} : vidéo téléchargée par lien en {} s", got.elapsed().as_secs()));
                        f
                    }
                    Err(e) => {
                        journal::write(&format!("Extrait de {name} : vidéo du lien pas récupérée ({e})"));
                        return Err(e);
                    }
                },
            };
            // Passage seul : il commence au début du fichier.
            cut_ms = (offset > 0).then_some(offset);
            ("video", media, sound, l.start_ms - offset, l.end_ms.map(|e| e.saturating_sub(offset)), l.volume)
        }
        (None, Some(url)) => {
            let data = match room::fetch(&url).await {
                Ok(d) => d,
                Err(e) => {
                    journal::write(&format!("Extrait de {name} : réception ratée après {} s ({e})", got.elapsed().as_secs()));
                    return Err(e);
                }
            };
            journal::write(&format!("Extrait de {name} reçu ({:.1} Mo en {} s)", data.len() as f64 / 1_048_576.0, got.elapsed().as_secs()));
            let (h, media, sound) = unpack(&data)?;
            let media_path = dir.join(format!("{id}.{}", h.media_ext));
            fs::write(&media_path, media).map_err(|e| e.to_string())?;
            let sound_path = if sound.is_empty() {
                None
            } else {
                let p = dir.join(format!("{id}-son.{}", h.sound_ext));
                fs::write(&p, sound).map_err(|e| e.to_string())?;
                Some(p)
            };
            (kind_of(&h.media_ext).unwrap_or("image"), media_path, sound_path, h.start_ms, h.end_ms, h.volume)
        }
        (None, None) => return Ok(()),
    };
    // Arrêté par le pote (« Tout arrêter ») pendant que ça arrivait.
    if state.clips.stopped.lock_ok().get(&from).is_some_and(|t| *t >= got) {
        journal::write(&format!("Extrait de {name} : arrêté par lui avant d'arriver"));
        return Ok(());
    }
    let name: String = name.chars().take(32).collect();
    let title: String = title.chars().take(60).collect();
    let show = ClipShow {
        from_id: from.clone(),
        from: name,
        title,
        style: text_style(&style),
        kind,
        media: media_path.to_string_lossy().into_owned(),
        sound: sound_path.map(|p| p.to_string_lossy().into_owned()),
        start_ms,
        end_ms,
        volume: volume.clamp(0.0, 2.0),
        gain: extras::friend_volume(&state, &from),
        ask: mode != "auto",
        preview: false,
        direct,
        look: None,
    };
    add_to_list(&received_file(&state), Recent {
        path: show.media.clone(),
        kind: show.kind.into(),
        title: show.title.clone(),
        start_s: (show.kind == "video").then(|| show.start_ms as f64 / 1000.0),
        end_s: show.end_ms.map(|e| e as f64 / 1000.0),
        volume: Some(show.volume),
        sound_id: None,
        from: Some(show.from.clone()),
        sound: show.sound.clone(),
        at: now_secs(),
        link: link_url,
        cut_ms,
        style: show.style.clone(),
        origin: None,
        cuts: Vec::new(),
    });
    if quiet {
        journal::write(&format!("Extrait de {} gardé dans l'historique (ne pas déranger)", show.from));
        let _ = app.emit("clip-quiet", (&show.from, &show.title));
        return Ok(());
    }
    let _ = app.emit("clip-received", (&show.from, &show.title));
    show_window(app, show)
}

/// Petite carte pour demander.
const ASK_SIZE: (f64, f64) = (380.0, 132.0);
/// Taille de départ de l'extrait, avant de connaître la forme de la vidéo.
const SHOW_SIZE: (f64, f64) = (500.0, 380.0);
/// Autour de l'image : marges, bord, en-tête et barre de temps.
const CHROME: (f64, f64) = (18.0, 70.0);

/// Taille de la fenêtre pour une image ou une vidéo de `w` × `h` : une carte
/// large pour une vidéo large, haute pour une vidéo verticale (Shorts).
fn fit_size(w: f64, h: f64) -> (f64, f64) {
    if !(w > 0.0 && h > 0.0) {
        return SHOW_SIZE;
    }
    let r = (w / h).clamp(0.5, 2.4);
    let (sw, sh) = if r >= 1.0 { (480.0, (480.0 / r).max(200.0)) } else { ((420.0 * r).max(282.0), 420.0) };
    ((sw + CHROME.0).round(), (sh + CHROME.1).round())
}

/// Écran où se trouve la fenêtre au premier plan (le jeu) ; à défaut,
/// l'écran principal.
fn target_monitor(app: &AppHandle) -> Option<tauri::Monitor> {
    #[cfg(windows)]
    if let Some((x, y)) = foreground::point() {
        if let Some(m) = app.monitor_from_point(x, y).ok().flatten() {
            return Some(m);
        }
    }
    app.primary_monitor().ok().flatten()
}

/// Agrandissement de l'extrait pour la taille choisie dans les réglages.
fn size_factor(size: &str) -> f64 {
    match size {
        "petite" => 0.75,
        "grande" => 1.35,
        "tres-grande" => 1.75,
        _ => 1.0,
    }
}

/// Place et taille choisies : celles de l'essai en cours, sinon les réglages.
fn look(app: &AppHandle) -> (String, String) {
    let state = app.state::<AppState>();
    if let Some(l) = state.clips.pending.lock_ok().as_ref().and_then(|c| c.look.clone()) {
        return l;
    }
    let s = &state.config.lock_ok().settings;
    (s.clips_place.clone(), s.clips_size.clone())
}

/// Écart entre la carte et le bord de l'écran.
const EDGE: f64 = 20.0;

/// Taille et position de la carte dans `area` (x, y, largeur, hauteur de la
/// zone utile de l'écran, en pixels logiques). La carte agrandie garde sa
/// forme et ne dépasse jamais de l'écran.
fn layout(area: (f64, f64, f64, f64), base: (f64, f64), place: &str, factor: f64) -> ((f64, f64), (f64, f64)) {
    let (ax, ay, aw, ah) = area;
    let (mut w, mut h) = (base.0 * factor, base.1 * factor);
    let room = ((aw - 2.0 * EDGE) / w).min((ah - 2.0 * EDGE) / h);
    if room < 1.0 && room > 0.0 {
        w *= room;
        h *= room;
    }
    let (w, h) = (w.round(), h.round());
    let (vert, horiz) = place.split_once('-').unwrap_or(("bas", "droite"));
    let x = match horiz {
        "gauche" => ax + EDGE,
        "milieu" => ax + (aw - w) / 2.0,
        _ => ax + aw - w - EDGE,
    };
    let y = if vert == "haut" { ay + EDGE } else { ay + ah - h - EDGE };
    ((w, h), (x.round(), y.round()))
}

/// Taille et place de la carte sur l'écran du jeu, au-dessus de la barre
/// des tâches (en pixels logiques). La petite carte « Afficher / Refuser »
/// garde sa taille : seule la place compte pour elle.
fn spot(app: &AppHandle, base: (f64, f64), ask: bool) -> ((f64, f64), Option<(f64, f64)>) {
    let (place, size) = look(app);
    let factor = if ask { 1.0 } else { size_factor(&size) };
    let Some(m) = target_monitor(app) else {
        return ((base.0 * factor, base.1 * factor), None);
    };
    let scale = m.scale_factor();
    let a = m.work_area();
    let area = (
        a.position.x as f64 / scale,
        a.position.y as f64 / scale,
        a.size.width as f64 / scale,
        a.size.height as f64 / scale,
    );
    let (size, pos) = layout(area, base, &place, factor);
    (size, Some(pos))
}

/// Taille et place de la fenêtre déjà ouverte. (Pas de show/hide après la
/// création : sous Windows, `show()` active la fenêtre et sortirait le
/// pote de son jeu ; on ferme la fenêtre à la fin et on la recrée.)
fn place(app: &AppHandle, w: &tauri::WebviewWindow, base: (f64, f64), ask: bool) {
    let ((width, height), pos) = spot(app, base, ask);
    let _ = w.set_size(LogicalSize::new(width, height));
    if let Some((x, y)) = pos {
        let _ = w.set_position(tauri::LogicalPosition::new(x, y));
    }
}

/// Fenêtre au premier plan (le jeu) quand l'extrait arrive, pour la lui
/// rendre si Windows ou WebView2 active quand même la fenêtre de l'extrait.
#[cfg(windows)]
mod foreground {
    use std::sync::atomic::{AtomicI64, AtomicIsize, AtomicU64, Ordering};

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn IsWindow(hwnd: isize) -> i32;
        fn GetWindowRect(hwnd: isize, rect: *mut [i32; 4]) -> i32;
    }

    /// Centre de la fenêtre au premier plan à l'arrivée de l'extrait (x et y
    /// en pixels, rangés dans un seul nombre) ; `i64::MIN` : inconnu.
    static POINT: AtomicI64 = AtomicI64::new(i64::MIN);

    /// Où afficher l'extrait : un point de l'écran du jeu.
    pub fn point() -> Option<(f64, f64)> {
        let p = POINT.load(Ordering::SeqCst);
        (p != i64::MIN).then_some((((p >> 32) as i32) as f64, (p as i32) as f64))
    }

    static BEFORE: AtomicIsize = AtomicIsize::new(0);
    /// Moment (ms depuis le lancement) où l'extrait est arrivé.
    static SINCE: AtomicU64 = AtomicU64::new(0);
    /// Pendant ce temps après l'arrivée, toute prise de main par l'appli est
    /// annulée (au-delà, c'est sans doute le pote qui est revenu sur l'appli).
    const GUARD_MS: u64 = 3000;

    fn now_ms() -> u64 {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
    }

    fn ours(hwnd: isize) -> bool {
        let mut pid = 0u32;
        // SAFETY: lecture seule sur une poignée de fenêtre.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid == std::process::id()
    }

    /// À appeler juste avant d'afficher l'extrait.
    pub fn remember() {
        // SAFETY: lecture seule.
        let fg = unsafe { GetForegroundWindow() };
        let mut r = [0i32; 4];
        // SAFETY: `r` a la taille d'un RECT (4 entiers de 32 bits).
        if fg != 0 && unsafe { GetWindowRect(fg, &mut r) } != 0 && r[2] > r[0] && r[3] > r[1] {
            let (x, y) = ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
            POINT.store(((x as i64) << 32) | (y as u32 as i64), Ordering::SeqCst);
        }
        if fg != 0 && !ours(fg) {
            BEFORE.store(fg, Ordering::SeqCst);
            SINCE.store(now_ms(), Ordering::SeqCst);
        } else {
            // Le pote est déjà sur l'appli : rien à rendre.
            SINCE.store(0, Ordering::SeqCst);
        }
    }

    /// Rend la main à la fenêtre d'avant si l'appli vient de la prendre.
    pub fn give_back() {
        let since = SINCE.load(Ordering::SeqCst);
        if since == 0 || now_ms().saturating_sub(since) > GUARD_MS {
            return;
        }
        let before = BEFORE.load(Ordering::SeqCst);
        // SAFETY: appels de base de Windows sur des poignées vérifiées.
        unsafe {
            let fg = GetForegroundWindow();
            if before != 0 && IsWindow(before) != 0 && fg != before && ours(fg) {
                SetForegroundWindow(before);
            }
        }
    }
}

/// Voir `foreground::give_back`.
pub fn give_focus_back() {
    #[cfg(windows)]
    foreground::give_back();
}

/// Extraits en attente au plus (au-delà, les nouveaux sont ignorés).
const QUEUE_MAX: usize = 3;

/// Affiche l'extrait, ou le met en file d'attente si un autre est déjà à
/// l'écran : il passera juste après, au lieu de le couper.
fn show_window(app: &AppHandle, show: ClipShow) -> Result<(), String> {
    let state = app.state::<AppState>();
    let busy = state.clips.pending.lock_ok().is_some()
        && state.clips.window.lock_ok().as_deref().is_some_and(|l| app.get_webview_window(l).is_some());
    if busy && !show.preview {
        let mut queue = state.clips.queue.lock_ok();
        if queue.len() >= QUEUE_MAX {
            journal::write(&format!("Extrait de {} ignoré (déjà {QUEUE_MAX} en attente)", show.from));
            return Ok(());
        }
        journal::write(&format!("Extrait de {} mis en attente (un autre est à l'écran)", show.from));
        warm_level(app, &show);
        queue.push_back(show);
        return Ok(());
    }
    show_now(app, show)
}

/// Passe à l'extrait suivant de la file ; ferme la fenêtre s'il n'y en a plus.
fn advance(app: &AppHandle) {
    let state = app.state::<AppState>();
    let next = state.clips.queue.lock_ok().pop_front();
    match next {
        Some(show) => {
            if show_now(app, show).is_err() {
                close(app);
            }
        }
        None => close(app),
    }
}

/// L'extrait `shown` est remplacé par `next` : faut-il le remettre en tête
/// de file ? Oui quand ton propre « Aperçu » passe devant l'extrait d'un
/// pote, qui sinon était perdu ; il repassera juste après, depuis le début.
fn comes_back(shown: &ClipShow, next: &ClipShow) -> bool {
    next.preview && !shown.preview
}

fn show_now(app: &AppHandle, show: ClipShow) -> Result<(), String> {
    #[cfg(windows)]
    foreground::remember();
    let state = app.state::<AppState>();
    let ask = show.ask;
    let before = state.clips.pending.lock_ok().replace(show.clone());
    let current = state.clips.window.lock_ok().clone();
    if let Some(w) = current.as_deref().and_then(|l| app.get_webview_window(l)) {
        if let Some(before) = before.filter(|b| comes_back(b, &show)) {
            journal::write(&format!("Extrait de {} remis en attente (aperçu)", before.from));
            state.clips.queue.lock_ok().push_front(before);
        }
        // L'extrait d'avant est remplacé : son son s'arrête avec lui (sinon il
        // continuait jusqu'à 30 s sous la carte « Afficher / Refuser »).
        stop_audio(&state);
        // La fenêtre se met elle-même à la bonne taille (clip_fit), une fois
        // l'extrait précédent caché : pas de saut visible.
        warm_level(app, &show);
        return app.emit_to(w.label(), "clip-show", &show).map_err(|e| e.to_string());
    }
    // Une fenêtre neuve à chaque fois : on ne réutilise jamais une fenêtre
    // en train de se fermer.
    let label = format!("{WINDOW_PREFIX}{}", state.clips.counter.fetch_add(1, Ordering::SeqCst) + 1);
    warm_level(app, &show);
    let ((width, height), pos) = spot(app, if ask { ASK_SIZE } else { SHOW_SIZE }, ask);
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("clip.html".into()))
        .title("Soundboard — extrait")
        .inner_size(width, height)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        // Créée visible mais sans le focus (affichée sans être activée), et
        // cliquer dessus ne retire pas la main au jeu.
        .focusable(false)
        .focused(false)
        // Fond transparent dès la création : pas de flash blanc avant que
        // la page soit chargée.
        .background_color(tauri::window::Color(0, 0, 0, 0))
        .visible(true);
    if let Some((x, y)) = pos {
        builder = builder.position(x, y);
    }
    // La fenêtre se charge puis lit l'extrait en attente (clip_pending).
    builder.build().map_err(|e| e.to_string())?;
    *state.clips.window.lock_ok() = Some(label);
    // WebView2 peut activer sa fenêtre en se chargeant, sans que Windows le
    // signale toujours : on vérifie encore quelques fois.
    #[cfg(windows)]
    std::thread::spawn(|| {
        for ms in [50, 150, 300, 600, 1200, 2000] {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            foreground::give_back();
        }
    });
    Ok(())
}

/// Joue le son de l'extrait (piste audio de la vidéo, ou son de l'image)
/// dans le casque choisi dans les réglages, comme une pré-écoute. La
/// fenêtre, elle, passerait par la sortie par défaut de Windows, qui n'est
/// pas toujours le casque. En cas d'échec (vidéo WebM en Opus…), la fenêtre
/// joue le son elle-même.
#[tauri::command]
pub async fn clip_audio(app: AppHandle, path: String, start_ms: u64, end_ms: Option<u64>, volume: f32, at_ms: Option<u64>) -> Result<(), String> {
    let state = app.state::<AppState>();
    let path = PathBuf::from(path);
    let dir = clips_dir(&state);
    if path.parent() != Some(dir.join("recus").as_path()) && path.parent() != Some(dir.join("envoi").as_path()) {
        return Err("fichier non autorisé".into());
    }
    // Le son d'un extrait reçu reste dans le casque : il ne part jamais dans
    // Discord par le micro (le salon croyait qu'on le diffusait).
    if !still_shown(&state, &path) {
        return Err("extrait déjà fermé".into());
    }
    play_audio(app.clone(), path, start_ms, end_ms, volume, false, true, at_ms, Vec::new()).await
}

/// Le son `path` est-il celui de l'extrait affiché en ce moment ? Un son
/// demandé par un extrait fermé ou remplacé entre-temps ne doit pas partir
/// (sinon il jouait jusqu'à 30 s sans fenêtre).
fn still_shown(state: &AppState, path: &Path) -> bool {
    state.clips.pending.lock_ok().as_ref().is_some_and(|c| {
        Path::new(&c.media) == path || c.sound.as_deref().is_some_and(|s| Path::new(s) == path)
    })
}

/// Fondu de sortie du son à la fin du passage.
const CLIP_END_FADE_MS: u32 = 250;

/// 🔇 sur la carte : coupe (ou remet, `on` faux) le son de l'extrait sans le
/// fermer. Un extrait dont le son part aussi dans Discord n'est coupé que
/// dans ton casque : tes potes continuent de l'entendre. Rend vrai dans ce
/// cas (le son tourne toujours, rien à relancer pour le remettre).
#[tauri::command]
pub fn clip_mute(state: State<AppState>, on: Option<bool>) -> bool {
    let on = on.unwrap_or(true);
    if state.clips.audio_discord.load(Ordering::SeqCst) {
        state.audio.mute_monitor(CLIP_SOUND_ID, on);
        return true;
    }
    if on {
        stop_audio(&state);
    }
    false
}

/// Forme du son de la vidéo choisie, pour s'y repérer en coupant le passage.
#[tauri::command]
pub async fn clip_waveform(app: AppHandle, media: String) -> Result<Vec<f32>, String> {
    let state = app.state::<AppState>();
    let media = sendable(&state, &media)?;
    let path = video_sound(&clips_dir(&state).join("envoi"), &media);
    tauri::async_runtime::spawn_blocking(move || analysis::waveform(&path, 1600)).await.map_err(|e| e.to_string())?
}

/// Son d'un extrait reçu, joué dans le casque et dans Discord.
const CLIP_SOUND_ID: &str = "extrait-recu";

/// Niveau du passage joué (gardé en mémoire), et sa fin (ms). Seul le
/// passage est décodé et mesuré (pas toute la vidéo, qui peut durer des
/// minutes) : moins de calcul, pas d'à-coup.
fn level_of(state: &AppState, path: &Path, start_ms: u64, end_ms: Option<u64>) -> Result<(crate::config::Analysis, u64), String> {
    let end = end_ms.unwrap_or(u64::MAX).min(start_ms.saturating_add(30_500));
    let cache_key = (path.to_path_buf(), start_ms, end);
    let known = state.clips.levels.lock_ok().iter().find(|(k, _)| *k == cache_key).map(|(_, a)| *a);
    if let Some(a) = known {
        return Ok((a, end));
    }
    let key = crate::config::SegmentKey { start_ms, end_ms: Some(end), fx: Default::default(), cuts: 0 };
    let mut a = analysis::analyze_segment(path, &key, &[])?;
    a.duration_ms += start_ms;
    let mut levels = state.clips.levels.lock_ok();
    if !levels.iter().any(|(k, _)| *k == cache_key) {
        if levels.len() >= 16 {
            levels.remove(0);
        }
        levels.push((cache_key, a));
    }
    Ok((a, end))
}

/// `for_clip` : son de la fenêtre d'extrait, joué seulement si elle montre
/// encore cet extrait une fois le niveau mesuré (ça peut prendre un moment).
/// `at_ms` : reprendre en cours de passage (le niveau reste celui du passage
/// entier, pour que le volume ne change pas selon l'endroit).
#[allow(clippy::too_many_arguments)]
async fn play_audio(
    app: AppHandle,
    path: PathBuf,
    start_ms: u64,
    end_ms: Option<u64>,
    volume: f32,
    discord: bool,
    for_clip: bool,
    at_ms: Option<u64>,
    cuts: Vec<crate::cuts::Cut>,
) -> Result<(), String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<AppState>();
        let (analysis, end) = level_of(&state, &path, start_ms, end_ms)?;
        if for_clip && !still_shown(&state, &path) {
            return Err("extrait déjà fermé".into());
        }
        let mut sound = extras::store_like(&path, analysis);
        sound.id = audio::PREVIEW_ID.into();
        let stop = end.min(analysis.duration_ms);
        sound.start_ms = at_ms.map_or(start_ms, |at| at.clamp(start_ms, stop.max(start_ms)));
        sound.end_ms = Some(stop);
        sound.cuts = cuts;
        sound.volume = volume.clamp(0.0, 2.0);
        // Le passage s'arrête en plein son : fondu de sortie au lieu d'une
        // coupure sèche (sans effet si le fichier finit avant).
        let request = |state: &AppState, sound: &Sound| PlayRequest { end_fade_ms: CLIP_END_FADE_MS, ..play_request(state, sound) };
        if discord {
            sound.id = CLIP_SOUND_ID.into();
            state.audio.stop(CLIP_SOUND_ID);
            state.audio.toggle_detached(request(&state, &sound));
            state.clips.audio_discord.store(true, Ordering::SeqCst);
            return Ok(());
        }
        let req = request(&state, &sound);
        state.audio.preview(req)?;
        state.clips.audio_on.store(true, Ordering::SeqCst);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// « Aperçu » : montre son propre extrait dans le coin de son écran, comme
/// le pote le verra (sans rien envoyer).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn clip_preview(
    app: AppHandle,
    media: String,
    sound_id: Option<String>,
    title: String,
    start_s: Option<f64>,
    end_s: Option<f64>,
    volume: Option<f32>,
    style: Option<String>,
    cuts: Option<Vec<Cut>>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut media = sendable(&state, &media)?;
    let dir = clips_dir(&state).join("envoi");
    if !media.exists() {
        return Err("choisis d'abord une image ou une vidéo".into());
    }
    let ext = media.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let kind = kind_of(&ext).ok_or("format non pris en charge")?;
    // Passages enlevés : l'aperçu montre la vidéo recollée, comme le pote la verra.
    let cut_video = if kind == "video" {
        let start_ms = (start_s.unwrap_or(0.0).clamp(0.0, 36_000.0) * 1000.0) as u64;
        let cuts = video_cuts(cuts, start_ms, video_end(start_ms, end_s));
        if cuts.is_empty() {
            None
        } else {
            Some(prepare_video(&app, &dir, &media, start_s, end_s, true, &cuts).await.ok_or(NEED_FFMPEG_FOR_CUTS)?)
        }
    } else {
        None
    };
    let (sound, start_ms, end_ms, volume) = if let Some(ready) = cut_video {
        media = ready;
        (None, 0, None, volume.unwrap_or(1.0).clamp(0.0, 2.0))
    } else if kind == "video" {
        let start_ms = (start_s.unwrap_or(0.0).clamp(0.0, 36_000.0) * 1000.0) as u64;
        let side = video_sound(&dir, &media);
        let sound = (side != media).then(|| side.to_string_lossy().into_owned());
        (sound, start_ms, video_end(start_ms, end_s), volume.unwrap_or(1.0).clamp(0.0, 2.0))
    } else {
        match sound_id.filter(|s| !s.is_empty()) {
            Some(id) => {
                // Copié à côté : la fenêtre ne lit que le dossier des extraits.
                let s = find_sound(&state, &id)?;
                // Passages enlevés : le passage tel qu'on l'entend, comme le
                // pote le recevra.
                let s2 = s.clone();
                let kept = tauri::async_runtime::spawn_blocking(move || crate::cuts::kept_wav(&s2)).await.ok().flatten().and_then(Result::ok);
                let sext = if kept.is_some() { "wav".into() } else { s.path.extension().and_then(|e| e.to_str()).unwrap_or("mp3").to_lowercase() };
                let copy = dir.join(format!("apercu-son.{sext}"));
                match &kept {
                    Some(data) => fs::write(&copy, data).map_err(|e| e.to_string())?,
                    None => {
                        fs::copy(&s.path, &copy).map_err(|e| e.to_string())?;
                    }
                }
                // Même nom pour chaque aperçu : le niveau mesuré pour le son
                // d'avant ne vaut plus.
                state.clips.levels.lock_ok().retain(|(k, _)| k.0 != copy);
                let (start_ms, end_ms) = if kept.is_some() { (0, None) } else { (s.start_ms, s.end_ms) };
                (Some(copy.to_string_lossy().into_owned()), start_ms, end_ms, s.volume)
            }
            None => (None, 0, None, 1.0),
        }
    };
    close(&app);
    let show = ClipShow {
        from: "Aperçu".into(),
        title: title.trim().chars().take(60).collect(),
        style: text_style(style.as_deref().unwrap_or("")),
        kind,
        media: media.to_string_lossy().into_owned(),
        sound,
        start_ms,
        end_ms,
        volume,
        gain: 1.0,
        from_id: String::new(),
        ask: false,
        preview: true,
        direct: false,
        look: None,
    };
    show_window(&app, show)
}

/// Image de l'essai (« Essayer » dans Réglages › Potes).
const TRY_IMAGE: &[u8] = include_bytes!("../assets/essai-extrait.png");

/// « Essayer » : une carte d'essai s'affiche à la place et à la taille
/// choisies (pas encore enregistrées), comme un extrait de pote.
/// (Le nom « Essai » avec `preview` dit à la fenêtre que c'est l'essai.)
/// `async` obligatoire : sous Windows, créer une fenêtre depuis une commande
/// ordinaire bloque toute l'appli (la carte ne s'affichait jamais).
#[tauri::command]
pub async fn clip_try(app: AppHandle, place: String, size: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let dir = clips_dir(&state).join("envoi");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let media = dir.join("essai-extrait.png");
    fs::write(&media, TRY_IMAGE).map_err(|e| e.to_string())?;
    // L'extrait d'un pote en cours n'est pas perdu : il repasse après l'essai.
    let show = ClipShow {
        from: "Essai".into(),
        title: String::new(),
        style: String::new(),
        kind: "image",
        media: media.to_string_lossy().into_owned(),
        sound: None,
        start_ms: 0,
        end_ms: None,
        volume: 1.0,
        gain: 1.0,
        from_id: String::new(),
        ask: false,
        preview: true,
        direct: false,
        look: Some((place, size)),
    };
    show_window(&app, show)
}

/// « Garder » : l'extrait reçu devient un pad (son + image).
#[tauri::command]
pub async fn clip_keep(app: AppHandle) -> Result<String, String> {
    let state = app.state::<AppState>();
    let c = state.clips.pending.lock_ok().clone().ok_or("l'extrait est déjà fermé")?;
    if c.preview {
        return Err("c'est ton propre extrait".into());
    }
    let media = PathBuf::from(&c.media);
    let ext_of = |p: &Path| p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    // Le son : à part, ou celui de la vidéo (MP4 = même conteneur que M4A).
    let (sound_path, sound_ext) = match &c.sound {
        Some(p) => (PathBuf::from(p), ext_of(Path::new(p))),
        None if c.kind == "video" && ext_of(&media) == "mp4" => (media.clone(), "m4a".to_string()),
        None if c.kind == "video" => return Err("le son de cette vidéo (WebM) ne peut pas devenir un pad".into()),
        None => return Err("cet extrait n'a pas de son à garder".into()),
    };
    let data = fs::read(&sound_path).map_err(|_| "l'extrait a déjà été effacé".to_string())?;
    let name = if c.title.trim().is_empty() { format!("Extrait de {}", c.from) } else { c.title.trim().to_string() };
    let sounds_dir = state.sounds_dir.clone();
    let index = state.config.lock_ok().sounds.len();
    let mut sound = tauri::async_runtime::spawn_blocking(move || store_sound(&data, &sound_ext, name, &sounds_dir, index))
        .await
        .map_err(|e| e.to_string())??;
    sound.start_ms = c.start_ms;
    sound.end_ms = c.end_ms.or_else(|| (c.kind == "video").then_some(c.start_ms.saturating_add(30_000)));
    sound.volume = c.volume;
    let id = sound.id.clone();
    let name = sound.name.clone();
    {
        let mut config = state.config.lock_ok();
        config.sounds.push(sound);
        state.save(&config)?;
    }
    if c.kind == "image" {
        if let Ok(img) = fs::read(&media) {
            if let Some(ext) = giphy::image_ext(&img) {
                let _ = store_image(&state, &id, (img, ext), None, "chosen");
            }
        }
    }
    let _ = app.emit("snapshot", state.snapshot());
    journal::write(&format!("Extrait de {} gardé en pad « {name} »", c.from));
    Ok(name)
}

/// L'extrait en attente (lu par la fenêtre quand elle s'ouvre).
#[tauri::command]
pub fn clip_pending(state: State<AppState>) -> Option<ClipShow> {
    state.clips.pending.lock_ok().clone()
}

/// La fenêtre de l'extrait se met à sa taille : la petite carte pour
/// demander, ou la forme de l'image ou de la vidéo (`width` × `height`).
/// Appelée pendant que rien n'est affiché : le changement ne se voit pas.
#[tauri::command]
pub fn clip_fit(app: AppHandle, window: tauri::WebviewWindow, ask: Option<bool>, width: Option<f64>, height: Option<f64>) {
    if !is_clip_window(window.label()) {
        return;
    }
    let ask = ask == Some(true);
    let base = if ask { ASK_SIZE } else { fit_size(width.unwrap_or(0.0), height.unwrap_or(0.0)) };
    place(&app, &window, base, ask);
}

/// Mesure à l'avance le niveau du son de l'extrait (pendant que la fenêtre
/// se charge) : quand la vidéo est prête, le son part tout de suite.
fn warm_level(app: &AppHandle, show: &ClipShow) {
    if show.kind != "video" && show.sound.is_none() {
        return;
    }
    let path = PathBuf::from(show.sound.clone().unwrap_or_else(|| show.media.clone()));
    let (start_ms, end_ms, app) = (show.start_ms, show.end_ms, app.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let _ = level_of(&app.state::<AppState>(), &path, start_ms, end_ms);
    });
}

/// Ferme l'extrait (fin, refus, ✕ ou « Tout arrêter »).
#[tauri::command]
pub async fn clip_close(app: AppHandle, media: Option<String>, why: Option<String>) {
    if let Some(why) = why {
        let why: String = why.chars().take(120).collect();
        journal::write(&format!("Extrait : fermé sans être lu ({why})"));
    }
    // La fenêtre ferme l'extrait `media` : si un autre est arrivé entre-temps,
    // c'est lui qui est attendu maintenant, on ne le ferme pas.
    if let Some(media) = media {
        let state = app.state::<AppState>();
        let other = state.clips.pending.lock_ok().as_ref().is_some_and(|c| c.media != media);
        if other {
            return;
        }
    }
    advance(&app);
}

pub fn close(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.clips.queue.lock_ok().clear();
        state.clips.pending.lock_ok().take();
        state.clips.window.lock_ok().take();
        stop_audio(&state);
    }
    for (label, w) in app.webview_windows() {
        if is_clip_window(&label) {
            let _ = w.destroy();
        }
    }
}

/// Coupe le son de l'extrait (casque et Discord).
fn stop_audio(state: &AppState) {
    if state.clips.audio_on.swap(false, Ordering::SeqCst) {
        state.audio.stop_preview();
    }
    if state.clips.audio_discord.swap(false, Ordering::SeqCst) {
        state.audio.stop(CLIP_SOUND_ID);
    }
}

/// Ferme l'extrait s'il vient de ce pote.
pub fn close_from(app: &AppHandle, from: &str) {
    let state = app.state::<AppState>();
    state.clips.stopped.lock_ok().insert(from.to_string(), Instant::now());
    let from_him = state.clips.pending.lock_ok().as_ref().is_some_and(|c| c.from_id == from);
    // Ses extraits en attente partent aussi ; ceux des autres restent.
    state.clips.queue.lock_ok().retain(|c| c.from_id != from);
    if from_him {
        advance(app);
    }
}

pub fn is_clip_window(label: &str) -> bool {
    label.starts_with(WINDOW_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_image_must_be_what_it_says() {
        assert_eq!(pasted_ext("PNG", b"\x89PNG\r\n\x1a\n...."), Ok("png"));
        assert_eq!(pasted_ext("jpeg", &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]), Ok("jpg"));
        assert_eq!(pasted_ext("gif", b"GIF89a...."), Ok("gif"));
        assert_eq!(pasted_ext("webp", b"RIFF\0\0\0\0WEBPVP8 "), Ok("webp"));
        // Pas une image, ou des octets qui ne vont pas avec le format annoncé.
        assert!(pasted_ext("exe", b"MZ").is_err());
        assert!(pasted_ext("mp4", b"\0\0\0 ftypisom").is_err());
        assert!(pasted_ext("png", b"MZ\x90\0 pas une image").is_err());
        assert!(pasted_ext("webp", b"RIFF").is_err());
    }

    /// Sous Windows, une fenêtre créée depuis une commande qui n'est pas
    /// `async` bloque l'appli : ça ne se voit pas dans les essais sous Linux.
    #[test]
    fn commands_that_open_the_clip_window_are_async() {
        let code = include_str!("clip.rs").replace("\r\n", "\n");
        let code = code.split("\nmod tests {").next().unwrap();
        let mut seen = 0;
        for part in code.split("#[tauri::command]\n").skip(1) {
            let body = part.split("\n}\n").next().unwrap();
            if ["show_window(", "show_now(", "advance("].iter().any(|f| body.contains(f)) {
                seen += 1;
                assert!(body.starts_with("pub async fn"), "{}", body.lines().next().unwrap());
            }
        }
        assert!(seen >= 3, "{seen}");
    }

    #[test]
    fn clip_card_goes_where_asked_and_stays_on_screen() {
        // Écran 1920 × 1040 utile (barre des tâches en bas).
        let area = (0.0, 0.0, 1920.0, 1040.0);
        let base = (498.0, 340.0);
        assert_eq!(layout(area, base, "bas-droite", 1.0), ((498.0, 340.0), (1402.0, 680.0)));
        assert_eq!(layout(area, base, "haut-gauche", 1.0), ((498.0, 340.0), (20.0, 20.0)));
        assert_eq!(layout(area, base, "bas-milieu", 1.0).1, (711.0, 680.0));
        assert_eq!(layout(area, base, "haut-milieu", 1.0).1 .1, 20.0);
        // Réglage inconnu : en bas à droite, comme avant.
        assert_eq!(layout(area, base, "", 1.0), layout(area, base, "bas-droite", 1.0));
        // Plus grande : même forme.
        let ((w, h), _) = layout(area, base, "bas-droite", size_factor("tres-grande"));
        assert_eq!((w, h), (872.0, 595.0));
        // Sur un petit écran, la très grande carte rétrécit pour tenir.
        let small = (0.0, 0.0, 800.0, 560.0);
        let ((w, h), (x, y)) = layout(small, (438.0, 490.0), "bas-droite", 1.75);
        assert!(h <= 520.0 && w <= 760.0 && x >= 20.0 && y >= 20.0, "{w}×{h} à {x},{y}");
        assert!(((w / h) - 438.0 / 490.0).abs() < 0.01);
        // Deuxième écran à gauche (coordonnées négatives).
        assert_eq!(layout((-1280.0, 0.0, 1280.0, 984.0), base, "haut-gauche", 1.0).1, (-1260.0, 20.0));
    }

    #[test]
    fn friend_clip_comes_back_after_my_own_preview() {
        let clip = |preview: bool| ClipShow {
            from: String::new(),
            title: String::new(),
            kind: "image",
            media: String::new(),
            sound: None,
            start_ms: 0,
            end_ms: None,
            volume: 1.0,
            gain: 1.0,
            style: String::new(),
            from_id: String::new(),
            ask: false,
            preview,
            direct: false,
            look: None,
        };
        // Mon aperçu passe devant l'extrait d'un pote : il repassera après.
        assert!(comes_back(&clip(false), &clip(true)));
        // Un aperçu remplacé par un autre aperçu, ou par l'extrait suivant
        // de la file : rien à remettre.
        assert!(!comes_back(&clip(true), &clip(true)));
        assert!(!comes_back(&clip(false), &clip(false)));
        assert!(!comes_back(&clip(true), &clip(false)));
    }

    #[test]
    fn window_takes_the_shape_of_the_video() {
        // Large (16:9) : carte large ; verticale (9:16) : carte haute.
        assert_eq!(fit_size(1920.0, 1080.0), (498.0, 340.0));
        let (w, h) = fit_size(1080.0, 1920.0);
        assert!(h > w && h <= 490.0 && w >= 300.0, "{w}×{h}");
        // Taille inconnue : la taille de départ.
        assert_eq!(fit_size(0.0, 0.0), SHOW_SIZE);
        // Formes extrêmes bornées.
        assert_eq!(fit_size(10_000.0, 10.0), fit_size(2.4, 1.0));
    }

    /// JPEG `w`×`h` fait par ffmpeg, avec une étiquette EXIF de sens `o`.
    fn jpeg_with_orientation(ff: &Path, dir: &Path, w: u32, h: u32, o: u16) -> PathBuf {
        let plain = dir.join(format!("plain-{o}.jpg"));
        let ok = std::process::Command::new(ff.join("ffmpeg"))
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc=size={w}x{h}"), "-frames:v", "1"])
            .arg(&plain)
            .status()
            .unwrap();
        assert!(ok.success());
        let data = fs::read(&plain).unwrap();
        // APP1 « Exif » en petit-boutiste : une seule entrée, Orientation.
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&o.to_le_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut seg = b"Exif\0\0".to_vec();
        seg.extend_from_slice(&tiff);
        let mut out = data[..2].to_vec();
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&((seg.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&seg);
        out.extend_from_slice(&data[2..]);
        let p = dir.join(format!("exif-{o}.jpg"));
        fs::write(&p, out).unwrap();
        p
    }

    #[test]
    fn reads_photo_orientation_and_transparency() {
        assert_eq!(jpeg_orientation(b"pas une image"), 1);
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x10\x08\x02".to_vec();
        png.extend_from_slice(&[0; 8]);
        assert!(!png_has_alpha(&png));
        png[25] = 6;
        assert!(png_has_alpha(&png));
    }

    /// Avec un ffmpeg sur la machine (Linux de test) : une photo de téléphone
    /// tournée par son étiquette EXIF arrive à l'endroit, plus petite ; un son
    /// joint est coupé à son passage.
    #[test]
    fn photos_and_sounds_are_shrunk_before_sending() {
        let Some(bin) = ["/usr/bin/ffmpeg", "/usr/local/bin/ffmpeg"].into_iter().map(Path::new).find(|p| p.exists()) else { return };
        let ff = bin.parent().unwrap();
        let dir = std::env::temp_dir().join(format!("sb-shrink-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let probe = |p: &Path, what: &str| {
            let out = std::process::Command::new(ff.join("ffprobe"))
                .args(["-v", "error", "-show_entries", what, "-of", "default=nw=1"])
                .arg(p)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).to_string()
        };
        // Photo en largeur 3000×2000 marquée « tourner de 90° » (6) : portrait.
        let src = jpeg_with_orientation(ff, &dir, 3000, 2000, 6);
        assert_eq!(jpeg_orientation(&fs::read(&src).unwrap()), 6);
        let out = dir.join("petite.jpg");
        youtube::run_ffmpeg(ff, youtube::shrink_image_args(&src, "transpose=1", &out), &out).unwrap();
        let info = probe(&out, "stream=width,height");
        assert!(info.contains("width=854") && info.contains("height=1280"), "{info}");
        // Le passage d'un son de 60 s, de 10 à 14 s.
        let song = dir.join("morceau.wav");
        let ok = std::process::Command::new(bin)
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=60"])
            .arg(&song)
            .status()
            .unwrap();
        assert!(ok.success());
        let cut = dir.join("passage.m4a");
        youtube::run_ffmpeg(ff, youtube::cut_sound_args(&song, 10.0, 4.0, &cut), &cut).unwrap();
        let info = probe(&cut, "stream=codec_name:format=duration");
        assert!(info.contains("codec_name=aac"), "{info}");
        let d: f64 = info.lines().find_map(|l| l.strip_prefix("duration=")).unwrap().parse().unwrap();
        assert!((d - 4.0).abs() < 0.2, "{d}");
        assert!(fs::metadata(&cut).unwrap().len() * 10 < fs::metadata(&song).unwrap().len());
        // Vidéo sans piste son : « En faire un son » le dit clairement.
        let mute = dir.join("muette.mp4");
        let ok = std::process::Command::new(bin)
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=duration=2"])
            .arg(&mute)
            .status()
            .unwrap();
        assert!(ok.success());
        let none = dir.join("rien.m4a");
        assert_eq!(youtube::run_ffmpeg(ff, youtube::cut_sound_args(&mute, 0.0, 2.0, &none), &none).unwrap_err(), "cette vidéo n'a pas de son");
        // L'image de la tuile d'un son tiré d'une vidéo : 320 px de large.
        let frame = dir.join("image.jpg");
        youtube::run_ffmpeg(ff, youtube::frame_args(&mute, 1.0, &frame), &frame).unwrap();
        assert!(probe(&frame, "stream=width").contains("width=320"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn video_cuts_stay_inside_the_sent_passage() {
        let cut = |from_ms, to_ms| Cut { from_ms, to_ms };
        // Passage de 10 s à 20 s : ce qui dépasse est ignoré, le reste est
        // compté depuis le début du passage.
        let cuts = [cut(15_000, 16_500), cut(8_000, 11_000), cut(25_000, 26_000)];
        assert_eq!(rel_cuts(&cuts, 10_000, Some(20_000)), [(0.0, 1.0), (5.0, 6.5)]);
        assert!(rel_cuts(&[], 10_000, None).is_empty());
        // Tout enlever ne veut rien dire : la vidéo reste entière.
        assert!(rel_cuts(&[cut(0, 60_000)], 10_000, Some(20_000)).is_empty());
    }

    #[test]
    fn video_sound_finds_the_separate_track() {
        let dir = std::env::temp_dir().join(format!("sb-vsound-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let video = dir.join("abc.mp4");
        fs::write(&video, b"v").unwrap();
        assert_eq!(video_sound(&dir, &video), video);
        fs::write(dir.join("abc-son.m4a"), b"a").unwrap();
        assert_eq!(video_sound(&dir, &video), dir.join("abc-son.m4a"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_phone_gets_each_clip_once() {
        let clip = |path: &str, at: u64| -> Recent {
            serde_json::from_value(serde_json::json!({ "path": path, "kind": "video", "title": "", "at": at })).unwrap()
        };
        let list = |kept: Vec<Recent>, history: Vec<Recent>, volume: f32| clips_for_phone(kept, history, |_| volume.into());
        let history = vec![clip("envoi/a.mp4", 9), clip("envoi/b.mp4", 3), clip("recus/c.png", 5), clip("recus/b.mp4", 2)];
        let got = list(vec![clip("favoris/a.mp4", 1)], history, 1.0);
        let seen: Vec<_> = got.iter().map(|v| (v.kept, v.clip.path.as_str())).collect();
        assert_eq!(seen, [(true, "favoris/a.mp4"), (false, "recus/c.png"), (false, "envoi/b.mp4")]);
        // Un autre passage ou un autre volume : même extrait, nouvelle version à copier.
        let mut other = clip("favoris/a.mp4", 1);
        other.start_s = Some(4.0);
        for other in [list(vec![other], vec![], 1.0), list(vec![clip("favoris/a.mp4", 1)], vec![], 0.5)] {
            assert!(other[0].id == got[0].id && other[0].version != got[0].version);
        }
    }

    #[test]
    fn video_end_keeps_15_seconds_at_most() {
        assert_eq!(video_end(42_000, Some(52.0)), Some(52_000));
        assert_eq!(video_end(0, Some(40.0)), Some(30_000));
        assert_eq!(video_end(10_000, Some(5.0)), None);
        assert_eq!(video_end(0, None), None);
    }

    #[test]
    fn trims_oldest_files_but_keeps_json() {
        let dir = std::env::temp_dir().join(format!("sb-trim-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.json"), b"[]").unwrap();
        for i in 0..5 {
            fs::write(dir.join(format!("{i}.png")), b"x").unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        trim_dir(&dir, 3);
        let mut left: Vec<String> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["2.png", "3.png", "4.png", "index.json"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clips_are_packed_and_unpacked() {
        let h = Header { media_ext: "gif".into(), media_len: 3, sound_ext: "mp3".into(), sound_len: 2, volume: 1.0, ..Default::default() };
        let data = pack(&h, b"GIF", b"ID");
        let (got, media, sound) = unpack(&data).unwrap();
        assert_eq!(got, h);
        assert_eq!(media, b"GIF");
        assert_eq!(sound, b"ID");
    }

    #[test]
    fn strange_clips_are_refused() {
        let h = Header { media_ext: "exe".into(), media_len: 3, ..Default::default() };
        assert!(unpack(&pack(&h, b"MZ!", b"")).is_err());
        let h = Header { media_ext: "png".into(), media_len: 9, ..Default::default() };
        assert!(unpack(&pack(&h, b"PNG", b"")).is_err());
        let h = Header { media_ext: "png".into(), media_len: 3, sound_ext: "bat".into(), sound_len: 1, ..Default::default() };
        assert!(unpack(&pack(&h, b"PNG", b"x")).is_err());
        assert!(unpack(b"bonjour").is_err());
        assert!(unpack(b"SBCLIP1\n\xff\xff\xff\xff").is_err());
    }
}
