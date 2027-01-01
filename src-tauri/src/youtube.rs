//! Ajout d'un son depuis un lien YouTube, avec yt-dlp.
//!
//! yt-dlp n'est pas livré avec l'app : il est téléchargé au premier usage
//! depuis ses versions officielles sur GitHub (empreinte SHA-256 vérifiée),
//! puis mis à jour par lui-même au plus une fois par jour, car YouTube
//! change souvent.
//!
//! On demande la piste audio M4A (AAC) que YouTube propose presque toujours :
//! elle se lit sans ffmpeg.

use crate::LockExt;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

const RELEASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/";
const EXE: &str = "yt-dlp.exe";
const MAX_EXE: usize = 80 * 1024 * 1024;
/// Vidéos plus longues ignorées : on veut un son, pas un film.
const MAX_DURATION_S: u32 = 20 * 60;
const UPDATE_EVERY: Duration = Duration::from_secs(24 * 3600);

/// Vrai pour les adresses YouTube reconnues (vidéos, shorts, liens courts).
pub fn is_youtube(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    matches!(host, "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtu.be")
}

/// Vrai pour un reel ou une publication Instagram (vidéo publique).
pub fn is_instagram(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = parsed.path();
    (matches!(host, "instagram.com" | "m.instagram.com") && ["/reel/", "/reels/", "/p/", "/tv/"].iter().any(|p| path.contains(p)))
        || host == "instagr.am"
}

/// Vrai pour une vidéo TikTok (lien complet ou lien court de partage).
pub fn is_tiktok(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    let path = parsed.path();
    match host.as_str() {
        "vm.tiktok.com" | "vt.tiktok.com" => path.len() > 1,
        "tiktok.com" | "www.tiktok.com" | "m.tiktok.com" => path.contains("/video/") || path.starts_with("/t/"),
        _ => false,
    }
}

/// Vrai pour un message X (Twitter) : la vidéo qu'il contient.
pub fn is_x_post(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    let host = host.strip_prefix("www.").or_else(|| host.strip_prefix("mobile.")).unwrap_or(&host);
    matches!(host, "x.com" | "twitter.com") && parsed.path().contains("/status/")
}

/// Site d'un lien dont on peut prendre le son (YouTube, Instagram, TikTok, X).
pub fn sound_site(url: &str) -> Option<&'static str> {
    if is_youtube(url) {
        Some("YouTube")
    } else if is_instagram(url) {
        Some("Instagram")
    } else if is_tiktok(url) {
        Some("TikTok")
    } else if is_x_post(url) {
        Some("X")
    } else {
        None
    }
}

/// Erreur de yt-dlp sur Instagram qui veut dire « il faut être connecté ».
fn instagram_needs_login(line: &str) -> bool {
    let l = line.to_lowercase();
    ["login", "log in", "unreachable", "cookies", "rate-limit", "private", "not available"].iter().any(|k| l.contains(k))
}

/// Nom du son : la première ligne non vide de ce que yt-dlp a affiché
/// (légende du reel pour Instagram, titre ailleurs), 60 caractères au plus.
fn sound_title(printed: &str, site: &str) -> String {
    let line = printed.lines().map(str::trim).find(|l| !l.is_empty() && *l != "NA").unwrap_or("");
    let title: String = line.chars().take(60).collect::<String>().trim().to_string();
    if title.is_empty() { format!("Son {site}") } else { title }
}

pub(crate) fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("Soundboard/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| e.to_string())
}

pub(crate) async fn fetch(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let mut res = client()?
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("téléchargement impossible ({url}) : {e}"))?;
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        data.extend_from_slice(&chunk);
        if data.len() > max {
            return Err("téléchargement trop gros".into());
        }
    }
    Ok(data)
}

/// Trouve l'empreinte d'un fichier dans le SHA2-256SUMS des versions de yt-dlp.
pub fn expected_hash(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file && hash.len() == 64).then(|| hash.to_lowercase())
    })
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Deno : depuis novembre 2025, yt-dlp a besoin d'un moteur JavaScript pour
/// YouTube (sinon des formats manquent). Posé à côté de yt-dlp.exe, il est
/// trouvé tout seul.
const DENO_ZIP: &str = "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip";
const DENO_MAX: usize = 120 * 1024 * 1024;
static DENO_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Empreinte du fichier « .sha256sum » de Deno (« Hash : ABCD… »).
fn deno_hash(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_hexdigit()).find(|w| w.len() == 64).map(str::to_lowercase)
}

/// Installe Deno à côté de yt-dlp, en arrière-plan (une seule fois) : la
/// première récupération ne l'attend pas.
fn ensure_deno(tools_dir: &Path) {
    if !cfg!(windows) || tools_dir.join("deno.exe").exists() {
        return;
    }
    if DENO_BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let dir = tools_dir.to_path_buf();
    tauri::async_runtime::spawn(async move {
        let res = install_deno(&dir).await;
        crate::journal::write(&match res {
            Ok(()) => "Deno installé pour yt-dlp".to_string(),
            Err(e) => format!("Deno non installé ({e})"),
        });
        DENO_BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

async fn install_deno(dir: &Path) -> Result<(), String> {
    let sums = fetch(&format!("{DENO_ZIP}.sha256sum"), 4096).await?;
    let expected = deno_hash(&String::from_utf8_lossy(&sums)).ok_or("empreinte de Deno introuvable")?;
    let data = fetch(DENO_ZIP, DENO_MAX).await?;
    if hex(&Sha256::digest(&data)) != expected {
        return Err("empreinte de Deno différente".into());
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut file = zip.by_name("deno.exe").map_err(|e| e.to_string())?;
    let mut exe = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut exe).map_err(|e| e.to_string())?;
    let tmp = dir.join("deno.download");
    fs::write(&tmp, &exe).map_err(|e| e.to_string())?;
    fs::rename(&tmp, dir.join("deno.exe")).map_err(|e| e.to_string())
}

/// ffmpeg (versions préparées par yt-dlp, environ 90 Mo, une seule fois) :
/// permet de ne récupérer que le passage choisi d'une vidéo, même longue.
const FFMPEG_BASE: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download/";
const FFMPEG_ZIP: &str = "ffmpeg-master-latest-win64-gpl-shared.zip";
const FFMPEG_MAX: usize = 200 * 1024 * 1024;
static FFMPEG_LOCK: tauri::async_runtime::Mutex<()> = tauri::async_runtime::Mutex::const_new(());

/// ffmpeg essayé cette session : `Some(true)` il démarre, `Some(false)`
/// Windows refuse de le lancer (DLL abîmée, ou bloquée par la sécurité de
/// Windows, « Contrôle intelligent des applications »).
static FFMPEG_WORKS: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);
/// Réinstallation déjà tentée cette session (une seule fois : si Windows
/// bloque ffmpeg, retélécharger 90 Mo n'y change rien).
static FFMPEG_RETRIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Message quand ffmpeg est là mais ne démarre pas.
/// Fichier posé dans `tools/ffmpeg` quand même un ffmpeg neuf ne démarre pas.
const BLOCKED_MARK: &str = "bloque-par-windows.txt";
pub const FFMPEG_BLOCKED: &str = "Windows refuse de lancer l'outil vidéo ffmpeg (souvent le « Contrôle intelligent des applications » de Sécurité Windows) : la vidéo part telle quelle";

fn ffmpeg_installed(tools_dir: &Path) -> Option<PathBuf> {
    let dir = tools_dir.join("ffmpeg");
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    dir.join(exe).exists().then_some(dir)
}

/// Lance `ffmpeg -version` une fois par session pour savoir s'il démarre
/// vraiment (une DLL abîmée ou bloquée ne se voit qu'au lancement).
fn ffmpeg_starts(dir: &Path) -> bool {
    if let Some(ok) = *FFMPEG_WORKS.lock_ok() {
        return ok;
    }
    let exe = dir.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    let ok = command(&exe)
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        crate::journal::write("ffmpeg ne démarre pas (DLL abîmée ou bloquée par Windows)");
    }
    *FFMPEG_WORKS.lock_ok() = Some(ok);
    ok
}

/// Dossier de ffmpeg s'il est installé et qu'il démarre.
pub fn ffmpeg_ready(tools_dir: &Path) -> Option<PathBuf> {
    let dir = ffmpeg_installed(tools_dir)?;
    ffmpeg_starts(&dir).then_some(dir)
}

/// Plus grand côté d'un extrait converti (480p, en large ou en hauteur).
/// La carte chez le pote fait 480 points de large au plus : en 720p, la
/// moitié de l'image ne se voyait pas et le fichier pesait deux fois plus
/// sur la place limitée du relais.
const NORMALIZE_LONG_SIDE: u32 = 854;

/// Réglages de ffmpeg pour un extrait « propre », que tout PC lit sans
/// à-coup : H.264 (couleurs yuv420p) + AAC dans un MP4, une image clé par
/// seconde, index au début du fichier (`+faststart`), 480p et 30 images/s au
/// plus, débit plafonné (30 s font 5 Mo au plus, souvent bien moins). Le passage choisi est coupé ici :
/// chez le pote, la vidéo commence à 0, sans saut à faire. `cuts` : passages
/// enlevés au milieu (secondes depuis le début du passage), recollés ici.
pub fn normalize_args(video: &Path, audio: Option<&Path>, start_s: f64, dur_s: f64, with_sound: bool, cuts: &[(f64, f64)], out: &Path) -> Vec<std::ffi::OsString> {
    clean_args(video, audio, start_s.max(0.0), dur_s.clamp(0.5, 30.0), with_sound, cuts, None, out)
}

/// Vidéo filmée avec le téléphone, trop lourde pour le salon : mêmes réglages,
/// ses 80 premières secondes (13 Mo au plus). Le passage se choisit ensuite.
pub fn shrink_video_args(video: &Path, out: &Path) -> Vec<std::ffi::OsString> {
    clean_args(video, None, 0.0, 80.0, true, &[], None, out)
}

/// Filtres qui enlèvent des passages (secondes depuis le début du passage)
/// et recollent le reste : les images et le son d'après avancent d'autant.
/// `None` : rien à enlever.
fn cut_filters(cuts: &[(f64, f64)]) -> Option<(String, String)> {
    let cuts: Vec<_> = cuts.iter().filter(|(a, b)| b > a).collect();
    if cuts.is_empty() {
        return None;
    }
    let inside = cuts.iter().map(|(a, b)| format!("between(t,{a:.3},{b:.3})")).collect::<Vec<_>>().join("+");
    let shift = cuts.iter().map(|(a, b)| format!("gte(T,{b:.3})*{:.3}", b - a)).collect::<Vec<_>>().join("+");
    let keep = format!("select='not({inside})',setpts='PTS-({shift})/TB'");
    // Le son par tranches de 10 ms : la coupure tombe au bon endroit.
    let akeep = format!("asetnsamples=n=480:p=0,aselect='not({inside})',asetpts='PTS-({shift})/TB'");
    Some((keep, akeep))
}

#[allow(clippy::too_many_arguments)]
fn clean_args(video: &Path, audio: Option<&Path>, start_s: f64, dur_s: f64, with_sound: bool, cuts: &[(f64, f64)], extra_af: Option<String>, out: &Path) -> Vec<std::ffi::OsString> {
    let n = NORMALIZE_LONG_SIDE;
    let start = format!("{start_s:.3}");
    let dur = format!("{dur_s:.3}");
    let mut a: Vec<std::ffi::OsString> = Vec::new();
    let mut push = |x: &str| a.push(x.into());
    for x in ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-ss", &start, "-t", &dur, "-i"] {
        push(x);
    }
    a.push(video.into());
    let sidecar = audio.filter(|_| with_sound);
    if let Some(s) = sidecar {
        for x in ["-ss", &start, "-t", &dur, "-i"] {
            a.push(x.into());
        }
        a.push(s.into());
    }
    let scale = format!("scale=w='if(gt(iw\\,ih)\\,trunc(min({n}\\,iw)/2)*2\\,-2)':h='if(gt(iw\\,ih)\\,-2\\,trunc(min({n}\\,ih)/2)*2)'");
    let cut = cut_filters(cuts);
    let vf = match &cut {
        Some((keep, _)) => format!("{keep},{scale}"),
        None => scale,
    };
    let af = [cut.map(|(_, a)| a), extra_af].into_iter().flatten().collect::<Vec<_>>().join(",");
    let mut push = |x: &str| a.push(x.into());
    push("-map");
    push("0:v:0");
    if with_sound {
        push("-map");
        push(if sidecar.is_some() { "1:a:0" } else { "0:a:0?" });
    }
    for x in [
        "-c:v", "libx264", "-preset", "faster", "-crf", "26", "-maxrate", "1200k", "-bufsize", "2400k", "-pix_fmt", "yuv420p", "-vf", &vf,
        "-fpsmax", "30", "-force_key_frames", "expr:gte(t,n_forced*1)",
    ] {
        push(x);
    }
    if with_sound {
        for x in ["-c:a", "aac", "-b:a", "96k", "-ac", "2"] {
            push(x);
        }
        if !af.is_empty() {
            push("-af");
            push(&af);
        }
    } else {
        push("-an");
    }
    for x in ["-movflags", "+faststart", "-f", "mp4"] {
        push(x);
    }
    a.push(out.into());
    a
}

/// Convertit le passage d'une vidéo en extrait « propre » (voir
/// `normalize_args`) dans `out`.
#[allow(clippy::too_many_arguments)]
pub fn normalize_clip(ffmpeg_dir: &Path, video: &Path, audio: Option<&Path>, start_s: f64, dur_s: f64, with_sound: bool, cuts: &[(f64, f64)], out: &Path) -> Result<(), String> {
    run_ffmpeg(ffmpeg_dir, normalize_args(video, audio, start_s, dur_s, with_sound, cuts, out), out)
}

/// Son d'un extrait lu par un téléphone : au niveau `lufs` (None : celui
/// d'origine), puis au volume choisi, sans saturer.
fn phone_level(lufs: Option<f32>, volume: f32) -> String {
    let level = lufs.map(|l| format!("loudnorm=I={l}:TP=-1.5:LRA=11,")).unwrap_or_default();
    // loudnorm passe en 192 kHz : retour à 48 kHz.
    format!("{level}volume={volume},alimiter=limit=0.9:level=false,aresample=48000")
}

/// Comme `normalize_args`, pour un téléphone. `passage` : début et durée (s).
pub fn phone_args(video: &Path, audio: Option<&Path>, passage: (f64, f64), cuts: &[(f64, f64)], lufs: Option<f32>, volume: f32, out: &Path) -> Vec<std::ffi::OsString> {
    clean_args(video, audio, passage.0.max(0.0), passage.1.clamp(0.5, 30.0), true, cuts, Some(phone_level(lufs, volume)), out)
}

/// Une photo ou un GIF en vidéo, pour un téléphone : jusqu'au bout de son son
/// (`sound` : fichier et passage), 6 secondes au moins, comme sur le PC.
/// `turn` : filtre qui remet la photo à l'endroit.
pub fn phone_photo_args(image: &Path, turn: &str, sound: Option<(&Path, (f64, f64))>, lufs: Option<f32>, volume: f32, out: &Path) -> Vec<std::ffi::OsString> {
    let gif = image.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    // Une photo est lue et réduite une seule fois, puis répétée.
    let (input, repeat, rate): (&[&str], _, _) =
        if gif { (&["-stream_loop", "-1"], "", ["-fpsmax", "30"]) } else { (&["-noautorotate"], ",loop=-1:1,setpts=N/10/TB", ["-r", "10"]) };
    let mut a: Vec<std::ffi::OsString> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"].iter().chain(input).map(Into::into).collect();
    a.push("-i".into());
    a.push(image.into());
    if let Some((path, (start, dur))) = sound {
        a.extend(["-ss", &format!("{start:.3}"), "-t", &format!("{:.3}", dur.clamp(0.5, 30.0)), "-i"].map(Into::into));
        a.push(path.into());
    }
    // Transparence sur fond noir, comme sur le PC ; H.264 veut des côtés pairs.
    let turn = if turn.is_empty() { String::new() } else { format!("{turn},") };
    let fit = format!("min(1\\,{PHOTO_LONG_SIDE}/max(iw\\,ih))/2)*2");
    let vf = format!("{turn}scale=w='trunc(iw*{fit}':h='trunc(ih*{fit}',format=gbrap,premultiply=inplace=1,format=yuv420p{repeat}");
    a.extend(["-map", "0:v:0", "-vf", &vf, "-c:v", "libx264", "-preset", "faster", "-crf", "24"].map(Into::into));
    a.extend(rate.map(Into::into));
    if sound.is_some() {
        let af = format!("{},apad=whole_dur=6", phone_level(lufs, volume));
        a.extend(["-map", "1:a:0", "-af", &af, "-c:a", "aac", "-b:a", "96k", "-ac", "2", "-shortest"].map(Into::into));
    } else {
        a.extend(["-t", "6"].map(Into::into));
    }
    a.extend(["-movflags", "+faststart", "-f", "mp4"].map(Into::into));
    a.push(out.into());
    a
}

/// Plus grand côté d'une photo allégée avant l'envoi (la carte chez le pote
/// fait 480 points de large au plus : 1280 reste net sur un écran très fin).
const PHOTO_LONG_SIDE: u32 = 1280;

/// Photo allégée : 1280 px au plus, en JPEG (ou en PNG si elle a de la
/// transparence). `turn` : filtre qui la remet à l'endroit (photo de
/// téléphone tournée par son étiquette EXIF, que ffmpeg n'applique pas ici).
pub fn shrink_image_args(src: &Path, turn: &str, out: &Path) -> Vec<std::ffi::OsString> {
    let n = PHOTO_LONG_SIDE;
    let scale = format!("scale=w='if(gt(iw\\,ih)\\,min({n}\\,iw)\\,-2)':h='if(gt(iw\\,ih)\\,-2\\,min({n}\\,ih))'");
    let vf = if turn.is_empty() { scale } else { format!("{turn},{scale}") };
    let jpeg = out.extension().is_some_and(|e| e == "jpg");
    let mut a: Vec<std::ffi::OsString> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-noautorotate", "-i"].iter().map(Into::into).collect();
    a.push(src.into());
    for x in ["-frames:v", "1", "-vf", &vf] {
        a.push(x.into());
    }
    if jpeg {
        for x in ["-q:v", "4"] {
            a.push(x.into());
        }
    }
    a.push(out.into());
    a
}

/// Le passage d'un son (30 s au plus) en AAC, pour l'envoyer avec un extrait.
pub fn cut_sound_args(src: &Path, start_s: f64, dur_s: f64, out: &Path) -> Vec<std::ffi::OsString> {
    let start = format!("{:.3}", start_s.max(0.0));
    let dur = format!("{:.3}", dur_s.clamp(0.5, 30.0));
    let mut a: Vec<std::ffi::OsString> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-ss", &start, "-t", &dur, "-i"].iter().map(Into::into).collect();
    a.push(src.into());
    for x in ["-vn", "-map", "0:a:0", "-c:a", "aac", "-b:a", "128k", "-ac", "2", "-movflags", "+faststart", "-f", "mp4"] {
        a.push(x.into());
    }
    a.push(out.into());
    a
}

/// Une image de la vidéo à `at_s`, en JPEG de 320 px de large (tuile d'un son).
pub fn frame_args(src: &Path, at_s: f64, out: &Path) -> Vec<std::ffi::OsString> {
    let at = format!("{:.3}", at_s.max(0.0));
    let mut a: Vec<std::ffi::OsString> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-ss", &at, "-i"].iter().map(Into::into).collect();
    a.push(src.into());
    for x in ["-frames:v", "1", "-vf", "scale=320:-2", "-q:v", "4", "-f", "image2"] {
        a.push(x.into());
    }
    a.push(out.into());
    a
}

/// Lance ffmpeg ; `out` doit exister et ne pas être vide ensuite.
pub fn run_ffmpeg(ffmpeg_dir: &Path, args: Vec<std::ffi::OsString>, out: &Path) -> Result<(), String> {
    let exe = ffmpeg_dir.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    let _ = fs::remove_file(out);
    // Un début après la fin de la vidéo donne un MP4 vide sans erreur ; une
    // image toute noire, elle, est vraiment petite.
    let least = if args.iter().any(|a| a == "image2") { 1 } else { 2048 };
    let res = command(&exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("ffmpeg ne démarre pas ({e})"))?;
    let size = fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    if !res.status.success() || size < least {
        let _ = fs::remove_file(out);
        let err = String::from_utf8_lossy(&res.stderr);
        if err.contains("matches no streams") {
            return Err("cette vidéo n'a pas de son".into());
        }
        let why = err.lines().last().unwrap_or("").to_string();
        return Err(format!("conversion impossible ({why})"));
    }
    Ok(())
}

/// Installe ffmpeg à côté de yt-dlp (une seule fois) et renvoie son dossier.
pub async fn ensure_ffmpeg(tools_dir: &Path, on_status: impl Fn(&str)) -> Result<PathBuf, String> {
    if let Some(dir) = ffmpeg_ready(tools_dir) {
        return Ok(dir);
    }
    // Installé mais il ne démarre pas : on le retélécharge une fois (fichier
    // abîmé). S'il ne démarre toujours pas, Windows le bloque : inutile
    // d'insister.
    let blocked_before = ffmpeg_installed(tools_dir).is_some_and(|d| d.join(BLOCKED_MARK).exists());
    if blocked_before || ffmpeg_installed(tools_dir).is_some() && FFMPEG_RETRIED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err(FFMPEG_BLOCKED.into());
    }
    if !cfg!(windows) {
        return Err("ffmpeg n'est installé tout seul que sous Windows".into());
    }
    on_status("Première fois : téléchargement de l'outil vidéo ffmpeg (environ 90 Mo)…");
    // Deux demandes en même temps : la seconde attend la première.
    let _one = FFMPEG_LOCK.lock().await;
    if let Some(dir) = ffmpeg_ready(tools_dir) {
        return Ok(dir);
    }
    let sums = fetch(&format!("{FFMPEG_BASE}checksums.sha256"), 64 * 1024).await?;
    let expected = expected_hash(&String::from_utf8_lossy(&sums), FFMPEG_ZIP).ok_or("empreinte de ffmpeg introuvable")?;
    let data = fetch(&format!("{FFMPEG_BASE}{FFMPEG_ZIP}"), FFMPEG_MAX).await?;
    let dir = tools_dir.to_path_buf();
    let res = tauri::async_runtime::spawn_blocking(move || unpack_ffmpeg(&data, &expected, &dir))
        .await
        .map_err(|e| e.to_string())?;
    crate::journal::write(&match &res {
        Ok(()) => "ffmpeg installé pour les extraits vidéo".to_string(),
        Err(e) => format!("ffmpeg non installé ({e})"),
    });
    res?;
    *FFMPEG_WORKS.lock_ok() = None;
    let installed = ffmpeg_installed(tools_dir).ok_or("ffmpeg introuvable après l'installation")?;
    ffmpeg_ready(tools_dir).ok_or_else(|| {
        // Même neuf, il ne démarre pas : Windows le bloque. On le note dans
        // son dossier pour ne pas le retélécharger à chaque lancement
        // (supprimer le dossier relance un essai).
        FFMPEG_RETRIED.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = fs::write(installed.join(BLOCKED_MARK), "");
        FFMPEG_BLOCKED.to_string()
    })
}

/// Vérifie l'archive de ffmpeg puis garde ffmpeg.exe, ffprobe.exe et leurs DLL
/// dans `tools/ffmpeg` (posé d'un coup : jamais à moitié installé).
fn unpack_ffmpeg(data: &[u8], expected: &str, tools_dir: &Path) -> Result<(), String> {
    if hex(&Sha256::digest(data)) != expected {
        return Err("empreinte de ffmpeg différente".into());
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
    let tmp = tools_dir.join("ffmpeg.download");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().replace('\\', "/");
        let Some((folder, file)) = name.rsplit_once('/') else { continue };
        let wanted = file == "ffmpeg.exe" || file == "ffprobe.exe" || file.to_lowercase().ends_with(".dll");
        if !folder.ends_with("bin") || !wanted || file.contains("..") {
            continue;
        }
        let mut out = fs::File::create(tmp.join(file)).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
    }
    if !tmp.join("ffmpeg.exe").exists() {
        let _ = fs::remove_dir_all(&tmp);
        return Err("ffmpeg.exe absent de l'archive".into());
    }
    let dir = tools_dir.join("ffmpeg");
    let _ = fs::remove_dir_all(&dir);
    fs::rename(&tmp, &dir).map_err(|e| e.to_string())
}

/// Installe yt-dlp dans `tools_dir` s'il n'y est pas encore et renvoie son chemin.
pub async fn ensure(tools_dir: &Path, on_status: impl Fn(&str)) -> Result<PathBuf, String> {
    let exe = tools_dir.join(EXE);
    if exe.exists() {
        ensure_deno(tools_dir);
        return Ok(exe);
    }
    on_status("Première fois : téléchargement de yt-dlp (environ 18 Mo)…");
    refresh(tools_dir).await?;
    ensure_deno(tools_dir);
    Ok(exe)
}

/// Met yt-dlp à la dernière version officielle : compare l'empreinte du
/// fichier installé à celle publiée et, si elle diffère, télécharge le
/// nouveau (vérifié) à sa place. Plus sûr que `yt-dlp -U`, que yt-dlp
/// déconseille désormais pour les anciennes versions, et dont l'échec
/// passait inaperçu : yt-dlp restait vieux et YouTube finissait par le
/// refuser.
pub async fn refresh(tools_dir: &Path) -> Result<(), String> {
    let exe = tools_dir.join(EXE);
    let sums = fetch(&format!("{RELEASE}SHA2-256SUMS"), 64 * 1024).await?;
    let expected = expected_hash(&String::from_utf8_lossy(&sums), EXE)
        .ok_or("empreinte de yt-dlp introuvable")?;
    let current = fs::read(&exe).ok().map(|d| hex(&Sha256::digest(&d)));
    if current.as_deref() != Some(expected.as_str()) {
        let data = fetch(&format!("{RELEASE}{EXE}"), MAX_EXE).await?;
        if hex(&Sha256::digest(&data)) != expected {
            return Err("le fichier yt-dlp téléchargé ne correspond pas à son empreinte officielle ; réessaie dans quelques minutes".into());
        }
        fs::create_dir_all(tools_dir).map_err(|e| e.to_string())?;
        // Nom propre à chaque mise à jour : deux mises à jour en même temps
        // (deux liens collés, recherche d'extraits) n'écrivent pas dans le
        // même fichier, qui pouvait être mis en place à moitié écrit.
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = tools_dir.join(format!("yt-dlp-{n}.download"));
        fs::write(&tmp, &data).map_err(|e| e.to_string())?;
        if let Err(e) = fs::rename(&tmp, &exe) {
            // yt-dlp en cours d'utilisation (Windows refuse de le remplacer) :
            // on ne laisse pas traîner 18 Mo dans le dossier.
            let _ = fs::remove_file(&tmp);
            return Err(e.to_string());
        }
        if current.is_some() {
            crate::journal::write("yt-dlp mis à jour");
        }
    }
    let _ = fs::write(tools_dir.join("last-update"), b"");
    Ok(())
}

fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    // Deno est posé à côté de yt-dlp, mais yt-dlp ne le cherche que dans le
    // PATH : sans lui, YouTube ne donne qu'une partie des formats (« Requested
    // format is not available »). On ajoute donc le dossier au PATH.
    if let Some(dir) = exe.parent() {
        let mut paths = vec![dir.to_path_buf()];
        if let Some(old) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&old));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
    }
    // L'appli n'a pas de console : sans entrée explicite, yt-dlp hérite
    // d'une entrée invalide.
    cmd.stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Pas de fenêtre de console qui clignote.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Traduit les refus connus de yt-dlp en une raison claire. `None` : erreur
/// inattendue (on peut retenter autrement).
pub fn explain(line: &str) -> Option<String> {
    let l = line.to_lowercase();
    let says = |keys: &[&str]| keys.iter().any(|k| l.contains(k));
    let why = if says(&["confirm your age", "age-restricted", "inappropriate for some users"]) {
        "vidéo réservée aux adultes : YouTube demande d'être connecté, elle ne peut pas être récupérée"
    } else if says(&["not a bot", "sign in to confirm"]) {
        "YouTube bloque les récupérations depuis ta connexion pour le moment : réessaie dans quelques minutes"
    } else if says(&["private video", "this video is private"]) {
        "vidéo privée : seul son auteur peut la voir"
    } else if says(&["members-only", "join this channel", "members only"]) {
        "vidéo réservée aux membres de la chaîne"
    } else if says(&["not available in your country", "blocked it in your country", "geo restrict", "geo-restrict"]) {
        "vidéo bloquée dans ton pays"
    } else if says(&["is live", "live event", "premieres in", "this live"]) {
        "c'est un direct (ou une première pas encore diffusée) : prends une vidéo déjà publiée"
    } else if says(&["video unavailable", "has been removed", "no longer available", "account associated", "terminated"]) {
        "vidéo supprimée ou indisponible"
    } else if says(&["copyright"]) {
        "vidéo retirée pour droits d'auteur"
    } else if says(&["login required", "log in", "logged-in", "requires authentication", "rate-limit reached", "cookies"]) {
        "ce site demande d'être connecté pour cette vidéo (Instagram, Facebook…) : essaie un autre lien"
    } else if says(&["unsupported url"]) {
        "ce site n'est pas pris en charge"
    } else if says(&["unable to download webpage", "getaddrinfo", "timed out", "connection", "network is unreachable"]) {
        "vidéo injoignable, vérifie le lien et ta connexion"
    } else if says(&["http error 404", "not found"]) {
        "lien introuvable : vérifie qu'il est complet"
    } else {
        return None;
    };
    Some(why.to_string())
}

/// Met yt-dlp à jour au plus une fois par jour. Une erreur n'est pas bloquante.
pub fn update_if_stale(exe: &Path) {
    let Some(dir) = exe.parent() else { return };
    let stamp = dir.join("last-update");
    let fresh = fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < UPDATE_EVERY);
    if fresh {
        return;
    }
    if let Err(e) = tauri::async_runtime::block_on(refresh(dir)) {
        crate::journal::write(&format!("yt-dlp non mis à jour ({e})"));
        // Pas de nouvel essai à chaque son : demain.
        let _ = fs::write(&stamp, b"");
    }
}

/// Erreur inattendue de `download_audio` (format refusé, yt-dlp trop
/// vieux…) : un nouvel essai, yt-dlp à jour et formats élargis, peut passer.
pub fn worth_retry(err: &str) -> bool {
    ["YouTube", "Instagram", "TikTok", "X"].iter().any(|site| err.starts_with(&format!("{site} : ")))
}

/// Erreur d'un import arrêté avec ✕ : l'interface ne l'affiche pas comme une panne.
pub const CANCELLED: &str = "Import annulé";

/// Arrête yt-dlp et ce qu'il a lancé : yt-dlp.exe démarre lui-même un second
/// processus (et ffmpeg pour convertir), qui survivraient à un simple `kill`.
fn stop_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Ce que yt-dlp a écrit.
struct Run {
    ok: bool,
    /// Sortie standard sans les lignes d'avancement (titre, légende).
    printed: String,
    stderr: String,
}

/// Lance yt-dlp, envoie l'avancement (0 à 100) à `on_progress` et l'arrête
/// dès que `cancel` passe à vrai (vérifié toutes les 100 ms) : `None` alors.
fn run_cancellable(mut cmd: Command, cancel: &AtomicBool, on_progress: &impl Fn(f32)) -> Result<Option<Run>, String> {
    use std::io::{BufRead, BufReader, Read};
    use std::process::Stdio;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("yt-dlp n'a pas pu démarrer : {e}"))?;
    let mut stderr = child.stderr.take();
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let (tx, rx) = channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    let mut printed = String::new();
    loop {
        if cancel.load(Ordering::SeqCst) {
            stop_tree(&mut child);
            return Ok(None);
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => match progress_of(&line) {
                Some(p) => on_progress(p),
                None => {
                    printed.push_str(&line);
                    printed.push('\n');
                }
            },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if cancel.load(Ordering::SeqCst) {
        return Ok(None);
    }
    let stderr = err_reader.join().unwrap_or_default();
    Ok(Some(Run { ok: status.success(), printed, stderr }))
}

/// Télécharge la piste audio d'une vidéo. Renvoie les données et le titre.
///
/// Sans ffmpeg, seule une piste M4A (AAC) convient, car l'appli la lit
/// telle quelle. Avec ffmpeg (nouvel essai), n'importe quelle piste est
/// acceptée puis convertie en M4A : YouTube ne propose pas toujours de M4A.
/// `on_progress` reçoit l'avancement (0 à 100) ; `cancel` arrête tout
/// (erreur `CANCELLED`).
pub fn download_audio(
    exe: &Path,
    url: &str,
    work_dir: &Path,
    ffmpeg: Option<&Path>,
    cancel: &AtomicBool,
    on_progress: impl Fn(f32),
) -> Result<WebSound, String> {
    let Some(site) = sound_site(url) else {
        return Err("ce lien n'est pas une vidéo YouTube, Instagram, TikTok ou X".into());
    };
    let _ = fs::remove_dir_all(work_dir);
    fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
    let mut cmd = command(exe);
    match ffmpeg {
        Some(dir) => {
            cmd.args(["-f", "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]/bestaudio/best[height<=480]/best"])
                .args(["-x", "--audio-format", "m4a", "--ffmpeg-location"])
                .arg(dir);
        }
        None => {
            cmd.args(["-f", "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]"]);
        }
    }
    cmd.args([
        "--no-playlist",
        "--no-warnings",
        "--quiet",
        "--no-simulate",
        // Avancement, une ligne par étape, sur la sortie standard.
        "--progress",
        "--newline",
        "--progress-template",
        "download:SBPCT %(progress._percent_str)s",
        "--print",
        "SBTHUMB %(thumbnail)s",
        "--print",
        // Instagram : « Video by compte » comme titre ; la légende du
        // reel donne un nom bien plus parlant.
        if site == "Instagram" { "%(description,title)s" } else { "title" },
        "--max-filesize",
        "60M",
        "--match-filter",
        // « <=? » : une vidéo dont le site ne donne pas la durée (souvent
        // les reels Instagram) passe ; avec « <= », yt-dlp l'ignorait sans
        // erreur et rien n'était téléchargé. La taille reste plafonnée.
        &format!("duration <=? {MAX_DURATION_S}"),
        "-o",
    ])
    .arg(work_dir.join("audio.%(ext)s"))
    // Après « -- », le lien ne peut pas être pris pour une option.
    .arg("--")
    .arg(url.trim());
    let Some(run) = run_cancellable(cmd, cancel, &on_progress)? else {
        let _ = fs::remove_dir_all(work_dir);
        return Err(CANCELLED.into());
    };
    if !run.ok {
        let line = run.stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("erreur inconnue");
        let line = line.trim().trim_start_matches("ERROR: ");
        crate::journal::write(&format!("yt-dlp (son) : {line}"));
        if line.contains("does not pass filter") {
            return Err(format!("vidéo ignorée : plus de {} minutes", MAX_DURATION_S / 60));
        }
        if site == "Instagram" && instagram_needs_login(line) {
            return Err("ce reel est privé ou réservé à ceux qui sont connectés à Instagram : l'appli ne peut prendre que les reels publics".into());
        }
        if let Some(why) = explain(line) {
            return Err(why);
        }
        let short: String = line.chars().take(200).collect();
        return Err(format!("{site} : {short}"));
    }
    let file = fs::read_dir(work_dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|e| e == "m4a" || e == "mp4"));
    let Some(file) = file else {
        // Sans ffmpeg, rien d'utilisable : le nouvel essai (ffmpeg, toute
        // piste audio convertie) a sa chance.
        if ffmpeg.is_none() {
            return Err(format!("{site} : pas de piste audio M4A"));
        }
        return Err(format!("vidéo ignorée : pas de piste audio compatible, ou plus de {} minutes", MAX_DURATION_S / 60));
    };
    let (printed, thumbnail) = split_thumbnail(&run.printed);
    let title = sound_title(&printed, site);
    let data = fs::read(&file).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(work_dir);
    Ok(WebSound { data, title, thumbnail })
}

/// Le son d'une vidéo du web.
pub struct WebSound {
    pub data: Vec<u8>,
    pub title: String,
    /// Adresse de la miniature de la vidéo, pour la tuile du son.
    pub thumbnail: Option<String>,
}

/// Sépare l'adresse de la miniature (« SBTHUMB … ») du titre affiché.
fn split_thumbnail(printed: &str) -> (String, Option<String>) {
    let (thumbs, rest): (Vec<&str>, Vec<&str>) = printed.lines().partition(|l| l.starts_with("SBTHUMB "));
    let url = thumbs.first().map(|l| l["SBTHUMB ".len()..].trim()).filter(|u| thumbnail_allowed(u));
    (rest.join("\n"), url.map(String::from))
}

/// Seulement les serveurs d'images des sites pris en charge.
fn thumbnail_allowed(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else { return false };
    let Some(host) = u.host_str() else { return false };
    let sites =
        ["ytimg.com", "cdninstagram.com", "fbcdn.net", "twimg.com", "tiktokcdn.com", "tiktokcdn-us.com", "tiktokcdn-eu.com"];
    u.scheme() == "https" && sites.iter().any(|d| host.ends_with(&format!(".{d}")))
}

/// Télécharge la miniature d'une vidéo. Le son compte plus que son image :
/// quinze secondes au plus, et `None` si elle ne vient pas.
pub async fn fetch_thumbnail(url: &str) -> Option<(Vec<u8>, &'static str)> {
    let res = client().ok()?.get(url).timeout(Duration::from_secs(15)).send().await.ok()?.error_for_status().ok()?;
    if res.content_length().is_some_and(|n| n > 8 * 1024 * 1024) {
        return None;
    }
    let data = res.bytes().await.ok()?;
    let ext = image_ext(&data)?;
    (data.len() <= 8 * 1024 * 1024).then(|| (data.to_vec(), ext))
}

/// Vrai pour un lien web qu'on peut donner à yt-dlp (YouTube, TikTok, X…).
/// Sites dont un extrait peut partir par lien seul : l'appli du pote ne
/// télécharge que depuis ces sites connus (jamais une adresse de son réseau).
pub fn is_shareable_link(url: &str) -> bool {
    const SITES: [&str; 12] = [
        "youtube.com", "youtu.be", "tiktok.com", "x.com", "twitter.com", "reddit.com",
        "redd.it", "instagram.com", "twitch.tv", "streamable.com", "dailymotion.com", "vimeo.com",
    ];
    reqwest::Url::parse(url.trim()).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some_and(|h| SITES.iter().any(|s| h == *s || h.ends_with(&format!(".{s}"))))
    })
}

pub fn is_web_link(url: &str) -> bool {
    reqwest::Url::parse(url.trim()).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

/// Une vidéo récupérée pour un extrait : le fichier vidéo, et à part la
/// piste audio quand YouTube ne donne pas les deux ensemble (Shorts, HD).
pub struct WebVideo {
    pub video: PathBuf,
    pub audio: Option<PathBuf>,
    pub title: String,
}

/// Choix des formats, du plus simple au plus courant :
/// 1. un seul fichier image + son (MP4 H.264) assez léger ;
/// 2. image (MP4 H.264, 480p au plus, en largeur comme en hauteur pour les
///    Shorts verticaux) + son (M4A) séparés : sans ffmpeg, yt-dlp les garde
///    en deux fichiers, que l'appli rejoue ensemble ;
/// 3. vidéo plus longue : la plus petite image en H.264 (240p au moins) ;
/// 4. pareil sans exiger le H.264.
///
/// Vérifié avec yt-dlp sur des fiches de Short, de vidéo et de longue vidéo.
const VIDEO_FORMATS: &str = "b[ext=mp4][filesize<8M]/b[ext=mp4][filesize_approx<8M]\
/bv[ext=mp4][vcodec^=avc1][height<=854][width<=854][filesize<7M]+ba[ext=m4a]\
/bv[ext=mp4][vcodec^=avc1][height<=854][width<=854][filesize_approx<7M]+ba[ext=m4a]\
/wv[ext=mp4][vcodec^=avc1][height>=240][width>=240]+ba[ext=m4a]\
/bv[height<=854][width<=854]+ba[ext=m4a]/b";

/// Passage avec ffmpeg : 480p au plus (H.264 + AAC de préférence), réunis en MP4.
const CUT_FORMATS: &str = "bv*[ext=mp4][vcodec^=avc1][height<=480]+ba[ext=m4a]\
/b[ext=mp4][vcodec^=avc1][height<=480]/bv*[height<=480]+ba/b[height<=480]/b";

/// Lance la mise à jour du jour sans attendre (elle ralentissait la
/// récupération qui la précédait).
pub fn update_in_background(exe: &Path) {
    let exe = exe.to_path_buf();
    std::thread::spawn(move || update_if_stale(&exe));
}

/// Pourcentage d'une ligne de progression (« SBPCT  42.3% »).
fn progress_of(line: &str) -> Option<f32> {
    line.trim().strip_prefix("SBPCT")?.trim().trim_end_matches('%').trim().parse().ok()
}

/// Publication Instagram sans vidéo (une ou plusieurs photos) : on prend
/// alors la photo, avec `instagram_image`.
pub const NO_VIDEO: &str = "cette publication Instagram n'a pas de vidéo";

fn says_no_video(line: &str) -> bool {
    line.to_lowercase().contains("there is no video in this post")
}

/// Image d'une publication Instagram qui n'est qu'une photo (la première,
/// s'il y en a plusieurs). Renvoie l'image, son extension et la légende.
pub async fn instagram_image(exe: &Path, url: &str) -> Result<(Vec<u8>, &'static str, String), String> {
    let mut cmd = command(exe);
    cmd.args([
        "--no-warnings",
        "--ignore-no-formats-error",
        "--skip-download",
        "-I",
        "1",
        "--print",
        "thumbnail",
        "--print",
        "%(description,title)s",
        "--",
    ])
    .arg(url.trim());
    let out = tauri::async_runtime::spawn_blocking(move || cmd.output())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("yt-dlp n'a pas pu démarrer : {e}"))?;
    let printed = String::from_utf8_lossy(&out.stdout);
    let Some(image_url) = instagram_image_url(&printed) else {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().rev().find(|l| l.contains("ERROR")).unwrap_or("").trim_start_matches("ERROR: ");
        crate::journal::write(&format!("photo Instagram introuvable : {line}"));
        return Err(if instagram_needs_login(line) {
            "cette publication est privée ou réservée à ceux qui sont connectés à Instagram : l'appli ne peut prendre que les publications publiques".into()
        } else {
            "photo de la publication introuvable : réessaie, ou prends une publication avec une vidéo".into()
        });
    };
    let data = fetch(image_url, 8 * 1024 * 1024).await.map_err(|_| "photo de la publication impossible à télécharger : réessaie".to_string())?;
    let ext = image_ext(&data).ok_or("la photo de la publication n'est pas dans un format pris en charge")?;
    let caption: String = printed.lines().skip(1).collect::<Vec<_>>().join("\n");
    let title = sound_title(&caption, "Instagram");
    Ok((data, ext, if title == "Son Instagram" { "Photo Instagram".into() } else { title }))
}

/// Adresse de la photo (première ligne affichée), seulement sur les serveurs
/// d'images d'Instagram : jamais une autre adresse.
fn instagram_image_url(printed: &str) -> Option<&str> {
    let line = printed.lines().next()?.trim();
    let u = reqwest::Url::parse(line).ok()?;
    let host = u.host_str()?;
    (u.scheme() == "https" && ["cdninstagram.com", "fbcdn.net"].iter().any(|d| host.ends_with(&format!(".{d}")))).then_some(line)
}

/// Extension d'une image d'après ses premiers octets.
fn image_ext(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if data.starts_with(b"\x89PNG") {
        Some("png")
    } else if data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// Vidéo entière trop lourde : on peut alors n'en récupérer qu'un passage.
pub const TOO_BIG: &str = "vidéo trop lourde (8 Mo au plus) : prends une vidéo plus courte";

/// Passage récupéré avec ffmpeg : 40 s, de quoi choisir les 30 s à envoyer.
pub const CUT_WINDOW_S: f64 = 40.0;

/// Comment yt-dlp récupère la vidéo.
enum Fetch<'a> {
    /// Vidéo entière, 4 morceaux à la fois, avec l'avancement.
    Fast,
    /// Vidéo entière, sans options (secours).
    Simple,
    /// Seulement le passage qui commence à `start` (secondes), avec ffmpeg :
    /// toute vidéo marche, même longue.
    Cut { start: f64, ffmpeg: &'a Path },
}

/// Télécharge une petite vidéo pour un extrait (8 Mo au plus : le relais limite les envois).
/// Avec `cut` (début en secondes, dossier de ffmpeg), seul le passage de
/// `CUT_WINDOW_S` secondes est récupéré ; le fichier commence alors à 0.
/// `on_progress` reçoit l'avancement (0 à 100) de chaque fichier.
pub fn download_video(exe: &Path, url: &str, work_dir: &Path, cut: Option<(f64, &Path)>, on_progress: impl Fn(f32)) -> Result<WebVideo, String> {
    if !is_web_link(url) {
        return Err("colle un lien qui commence par https://".into());
    }
    // Récupération rapide (4 morceaux à la fois, avancement en %) ; si yt-dlp
    // la refuse sur ce PC (« [Errno 22] Invalid argument » vu sous Windows),
    // on refait la récupération simple d'avant, sans ces options.
    // Une raison connue (vidéo privée, réservée aux adultes…) : inutile de retenter.
    let first = match cut {
        Some((start, ffmpeg)) => Fetch::Cut { start, ffmpeg },
        None => Fetch::Fast,
    };
    let title = match run_video(exe, url, work_dir, first, &on_progress) {
        Ok(t) => t,
        Err(line) if says_no_video(&line) => return Err(NO_VIDEO.into()),
        Err(line) => match explain(&line) {
            Some(why) => return Err(why),
            None => run_video(exe, url, work_dir, Fetch::Simple, &on_progress).map_err(|line| {
                crate::journal::write(&format!("yt-dlp : {line}"));
                explain(&line).unwrap_or_else(|| {
                    let short: String = line.chars().take(200).collect();
                    format!("vidéo : {short}")
                })
            })?,
        },
    };
    let files: Vec<PathBuf> = fs::read_dir(work_dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| !p.to_string_lossy().ends_with(".part"))
        .collect();
    let ext_is = |p: &PathBuf, exts: &[&str]| p.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.contains(&e));
    let audio = files.iter().find(|p| ext_is(p, &["m4a", "mp3", "aac"])).cloned();
    let video = files
        .iter()
        .find(|p| ext_is(p, &["mp4", "webm"]))
        .cloned()
        .ok_or(TOO_BIG)?;
    Ok(WebVideo { video, audio, title: title.chars().take(60).collect() })
}

/// Lance yt-dlp pour `download_video` ; renvoie le titre, ou la dernière
/// ligne d'erreur.
fn run_video(exe: &Path, url: &str, work_dir: &Path, how: Fetch, on_progress: &impl Fn(f32)) -> Result<String, String> {
    use std::io::{BufRead, BufReader, Read};
    use std::process::Stdio;
    let _ = fs::remove_dir_all(work_dir);
    fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
    let mut cmd = command(exe);
    cmd.args(["--no-playlist", "--no-warnings", "--quiet", "--no-simulate", "--print", "title"]);
    if !matches!(how, Fetch::Simple) {
        cmd.args([
            // Avancement, une ligne par étape, sur la sortie standard.
            "--progress",
            "--newline",
            "--progress-template",
            "download:SBPCT %(progress._percent_str)s",
            // Plusieurs morceaux à la fois : YouTube bride une connexion seule.
            "-N",
            "4",
        ]);
    }
    match how {
        Fetch::Cut { start, ffmpeg } => {
            // Image et son réunis en un MP4 (H.264 de préférence, lu partout).
            // Pas de --max-filesize : il jugerait la taille de la vidéo entière.
            let start = start.max(0.0);
            cmd.arg("--ffmpeg-location")
                .arg(ffmpeg)
                .args(["--download-sections", &format!("*{start:.1}-{:.1}", start + CUT_WINDOW_S)])
                .args(["-f", CUT_FORMATS, "--merge-output-format", "mp4", "-o"])
                .arg(work_dir.join("video.%(ext)s"));
        }
        _ => {
            cmd.args(["-f", VIDEO_FORMATS, "--max-filesize", "8M", "-o"]).arg(work_dir.join("video.%(format_id)s.%(ext)s"));
        }
    }
    let mut child = cmd
        .arg("--")
        .arg(url.trim())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("yt-dlp n'a pas pu démarrer : {e}"))?;
    let mut stderr = child.stderr.take();
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let mut title = String::new();
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            match progress_of(&line) {
                Some(p) => on_progress(p),
                None if title.is_empty() && !line.trim().is_empty() => title = line.trim().to_string(),
                None => {}
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = err_reader.join().unwrap_or_default();
    if !status.success() {
        let line = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("erreur inconnue");
        return Err(line.trim().trim_start_matches("ERROR: ").to_string());
    }
    Ok(title)
}

/// Une vidéo trouvée par mots-clés.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct Found {
    pub url: String,
    pub title: String,
    pub thumb: String,
    pub duration_s: Option<u32>,
}

/// Lit les lignes « id \t durée \t titre » données par yt-dlp. Les id
/// bizarres sont écartés : l'adresse et la miniature en sont tirées.
pub fn parse_found(out: &str) -> Vec<Found> {
    out.lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            let id = it.next()?.trim();
            let dur = it.next()?.trim();
            let title = it.next()?.trim();
            if id.len() != 11 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return None;
            }
            Some(Found {
                url: format!("https://www.youtube.com/watch?v={id}"),
                title: title.chars().take(100).collect(),
                thumb: format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"),
                duration_s: dur.parse::<f64>().ok().map(|d| d.round() as u32),
            })
        })
        .collect()
}

/// Cherche des vidéos YouTube par mots-clés (sans rien télécharger) :
/// `count` résultats à partir du n° `start` (1 pour la première page).
pub fn search(exe: &Path, query: &str, start: u32, count: u32) -> Result<Vec<Found>, String> {
    let q: String = query.trim().chars().filter(|c| !c.is_control()).take(100).collect();
    if q.is_empty() {
        return Err("tape quelques mots".into());
    }
    let start = start.clamp(1, 100);
    let end = start + count.clamp(1, 24) - 1;
    let output = command(exe)
        .args(["--flat-playlist", "--no-warnings", "--ignore-errors", "--print", "%(id)s\t%(duration)s\t%(title)s"])
        .arg("-I")
        .arg(format!("{start}:{end}"))
        .arg("--")
        .arg(format!("ytsearch{end}:{q}"))
        .output()
        .map_err(|e| format!("yt-dlp n'a pas pu démarrer : {e}"))?;
    let found = parse_found(&String::from_utf8_lossy(&output.stdout));
    if found.is_empty() && !output.status.success() {
        return Err("recherche impossible, vérifie ta connexion".into());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Avec un ffmpeg sur la machine (Linux de test), la conversion donne
    /// bien un MP4 H.264 + AAC, à la bonne taille et coupé au passage.
    #[test]
    fn normalized_clip_is_h264_aac_480p() {
        let Some(bin) = ["/usr/bin/ffmpeg", "/usr/local/bin/ffmpeg"].into_iter().map(Path::new).find(|p| p.exists()) else { return };
        let ff = bin.parent().unwrap();
        let dir = std::env::temp_dir().join(format!("sb-norm-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("haute.webm");
        let ok = Command::new(bin)
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=1080x1920:rate=30", "-f", "lavfi", "-i", "sine=frequency=440"])
            .args(["-t", "8", "-r", "60", "-c:v", "libvpx-vp9", "-deadline", "realtime", "-c:a", "libopus"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(ok.success());
        let out = dir.join("pret.mp4");
        normalize_clip(ff, &src, None, 2.0, 4.0, true, &[], &out).unwrap();
        let probe = Command::new(ff.join("ffprobe"))
            .args(["-v", "error", "-show_entries", "stream=codec_name,width,height,pix_fmt,avg_frame_rate:format=duration", "-of", "default=nw=1"])
            .arg(&out)
            .output()
            .unwrap();
        let info = String::from_utf8_lossy(&probe.stdout).to_string();
        assert!(info.contains("codec_name=h264") && info.contains("codec_name=aac"), "{info}");
        assert!(info.contains("width=480") && info.contains("height=854") && info.contains("pix_fmt=yuv420p"), "{info}");
        // Une vidéo à 60 images/s repart à 30 : deux fois moins lourde.
        assert!(info.contains("avg_frame_rate=30/1"), "{info}");
        let d: f64 = info.lines().find_map(|l| l.strip_prefix("duration=")).unwrap().parse().unwrap();
        assert!((d - 4.0).abs() < 0.2, "{d}");
        // Pour le téléphone : même passage, au niveau demandé (sinus à -18 dB).
        let phone = dir.join("telephone");
        run_ffmpeg(ff, phone_args(&src, None, (2.0, 4.0), &[], Some(-16.0), 0.5, &phone), &phone).unwrap();
        let probe = Command::new(bin).args(["-nostats", "-i"]).arg(&phone).args(["-af", "ebur128", "-f", "null", "-"]).output().unwrap();
        let log = String::from_utf8_lossy(&probe.stderr).to_string();
        let lufs: f64 = log.rsplit("I:").next().and_then(|s| s.split_whitespace().next()).unwrap().parse().unwrap();
        assert!((lufs + 22.0).abs() < 1.5, "{lufs}");
        assert!(log.contains("48000 Hz") && log.contains("Duration: 00:00:04"), "{log}");
        // Vidéo entière du téléphone : les 8 secondes y sont.
        run_ffmpeg(ff, shrink_video_args(&src, &phone), &phone).unwrap();
        let probe = Command::new(bin).args(["-nostats", "-i"]).arg(&phone).output().unwrap();
        assert!(String::from_utf8_lossy(&probe.stderr).contains("Duration: 00:00:08"));
        // Une photo et un GIF, aux côtés impairs : en vidéo, avec un son de
        // 8 s ou 6 s en silence.
        let probe = |p: &Path| {
            let args = ["-v", "error", "-show_entries", "stream=codec_name,width,height:format=duration", "-of", "default=nw=1"];
            String::from_utf8_lossy(&Command::new(ff.join("ffprobe")).args(args).arg(p).output().unwrap().stdout).to_string()
        };
        for (name, sound) in [("photo.png", Some((src.as_path(), (0.0, 30.0)))), ("anim.gif", None)] {
            let image = dir.join(name);
            let args = ["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=301x201:rate=10", "-frames:v", if sound.is_some() { "1" } else { "5" }];
            assert!(Command::new(bin).args(args).arg(&image).status().unwrap().success());
            run_ffmpeg(ff, phone_photo_args(&image, "", sound, Some(-16.0), 1.0, &phone), &phone).unwrap();
            let info = probe(&phone);
            assert!(info.contains("width=300") && info.contains("height=200"), "{info}");
            assert_eq!(info.contains("codec_name=aac"), sound.is_some(), "{info}");
            let d: f64 = info.lines().find_map(|l| l.strip_prefix("duration=")).unwrap().parse().unwrap();
            assert!((d - if sound.is_some() { 8.0 } else { 6.0 }).abs() < 0.3, "{d}");
        }
        // Passages enlevés au milieu : 6 s moins 1,5 s et 0,5 s, son compris ;
        // le son recollé ne se décale pas (même durée que l'image).
        normalize_clip(ff, &src, None, 1.0, 6.0, true, &[(1.0, 2.5), (4.0, 4.5)], &out).unwrap();
        let probe = Command::new(ff.join("ffprobe"))
            .args(["-v", "error", "-show_entries", "stream=codec_type,duration", "-of", "default=nw=1"])
            .arg(&out)
            .output()
            .unwrap();
        let info = String::from_utf8_lossy(&probe.stdout).to_string();
        let durs: Vec<f64> = info.lines().filter_map(|l| l.strip_prefix("duration=")?.parse().ok()).collect();
        assert_eq!(durs.len(), 2, "{info}");
        assert!(durs.iter().all(|d| (d - 4.0).abs() < 0.15), "{info}");
        // Pour le téléphone aussi.
        run_ffmpeg(ff, phone_args(&src, None, (1.0, 6.0), &[(1.0, 2.5)], None, 1.0, &phone), &phone).unwrap();
        let probe = Command::new(bin).args(["-nostats", "-i"]).arg(&phone).output().unwrap();
        assert!(String::from_utf8_lossy(&probe.stderr).contains("Duration: 00:00:04.5"), "{}", String::from_utf8_lossy(&probe.stderr));
        // Début après la fin : erreur claire, pas de fichier vide.
        assert!(normalize_clip(ff, &src, None, 20.0, 4.0, true, &[], &out).is_err());
        assert!(!out.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recognizes_youtube_links() {
        assert!(is_youtube("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(is_youtube("https://youtu.be/dQw4w9WgXcQ?t=42"));
        assert!(is_youtube("https://youtube.com/shorts/abc"));
        assert!(is_youtube(" https://music.youtube.com/watch?v=x "));
        assert!(!is_youtube("https://evil.com/youtube.com"));
        assert!(!is_youtube("https://youtube.com.evil.com/watch"));
        assert!(!is_youtube("file:///C:/youtube.com"));
        assert!(!is_youtube("--exec calc"));
        assert!(is_instagram("https://www.instagram.com/reel/C1a2B3c4D5e/?igsh=abc"));
        assert!(is_instagram("https://instagram.com/reels/C1a2B3c4D5e/"));
        assert!(is_instagram("https://www.instagram.com/p/C1a2B3c4D5e/"));
        assert!(!is_instagram("https://www.instagram.com/someone/"));
        assert!(!is_instagram("https://instagram.com.evil.com/reel/x/"));
        assert_eq!(sound_site("https://youtu.be/x"), Some("YouTube"));
        assert_eq!(sound_site("https://www.instagram.com/reel/x/"), Some("Instagram"));
        assert_eq!(sound_site("https://www.tiktok.com/@a.b/video/7301234567890"), Some("TikTok"));
        assert_eq!(sound_site("https://vm.tiktok.com/ZMabc123/"), Some("TikTok"));
        assert_eq!(sound_site("https://www.tiktok.com/@someone"), None);
        assert_eq!(sound_site("https://x.com/user/status/1790000000000000000"), Some("X"));
        assert_eq!(sound_site("https://mobile.twitter.com/user/status/1"), Some("X"));
        assert_eq!(sound_site("https://x.com/user"), None);
        assert_eq!(sound_site("https://x.com.evil.com/a/status/1"), None);
        assert!(is_web_link("https://www.tiktok.com/@a/video/1"));
        assert!(!is_web_link("--exec calc"));
        assert!(!is_web_link("file:///C:/x.mp4"));
        assert!(is_shareable_link("https://www.youtube.com/watch?v=x"));
        assert!(is_shareable_link("https://vm.tiktok.com/abc"));
        assert!(!is_shareable_link("https://192.168.1.1/video.mp4"));
        assert!(!is_shareable_link("https://evil-youtube.com/x"));
        assert!(!is_shareable_link("http://youtube.com/x"));
    }

    #[test]
    fn reads_deno_hash() {
        let text = "\r\nAlgorithm : SHA256\r\nHash      : CBA84B26E0DF5AE7F74FC66B86A95B866872A86292EBD84FA1E959927EDD93BF\r\nPath      : C:\\a\\deno.zip\r\n";
        assert_eq!(deno_hash(text).as_deref(), Some("cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf"));
    }

    #[test]
    fn reads_progress_lines() {
        assert_eq!(progress_of("SBPCT   42.3%"), Some(42.3));
        assert_eq!(progress_of("SBPCT 100.0%"), Some(100.0));
        assert_eq!(progress_of("Mon titre"), None);
    }

    #[cfg(unix)]
    fn shell(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        cmd
    }

    #[cfg(unix)]
    #[test]
    fn reports_progress_and_keeps_the_title() {
        let seen = std::sync::Mutex::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let run = run_cancellable(shell("echo 'SBPCT  12.0%'; echo 'Mon son'; echo 'SBPCT 100.0%'"), &cancel, &|p| seen.lock().unwrap().push(p))
            .unwrap()
            .unwrap();
        assert!(run.ok);
        assert_eq!(*seen.lock().unwrap(), vec![12.0, 100.0]);
        assert_eq!(sound_title(&run.printed, "YouTube"), "Mon son");
    }

    #[cfg(unix)]
    #[test]
    fn cancel_stops_a_long_download() {
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::SeqCst);
        });
        let started = std::time::Instant::now();
        let run = run_cancellable(shell("echo 'SBPCT 5%'; exec sleep 30"), &cancel, &|_| {}).unwrap();
        assert!(run.is_none());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn unpacks_ffmpeg_bin_only() {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.add_directory("ff/bin/", o).unwrap();
            for (name, data) in [("ff/bin/ffmpeg.exe", "a"), ("ff/bin/ffprobe.exe", "b"), ("ff/bin/avcodec-63.dll", "c"), ("ff/bin/ffplay.exe", "d"), ("ff/doc/x.dll", "e")] {
                z.start_file(name, o).unwrap();
                z.write_all(data.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        let data = buf.into_inner();
        let dir = std::env::temp_dir().join(format!("sb-ff-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(unpack_ffmpeg(&data, "bad", &dir).is_err());
        unpack_ffmpeg(&data, &hex(&Sha256::digest(&data)), &dir).unwrap();
        let mut got: Vec<_> = fs::read_dir(dir.join("ffmpeg")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        got.sort();
        assert_eq!(got, ["avcodec-63.dll", "ffmpeg.exe", "ffprobe.exe"]);
        assert!(!dir.join("ffmpeg.download").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn explains_known_refusals() {
        assert!(explain("ERROR: [youtube] x: Sign in to confirm your age. This video may be inappropriate for some users.").unwrap().contains("adultes"));
        assert!(explain("ERROR: [youtube] x: Sign in to confirm you're not a bot").unwrap().contains("bloque"));
        assert!(explain("ERROR: [youtube] x: Private video. Sign in if you've been granted access").unwrap().contains("privée"));
        assert!(explain("ERROR: [youtube] x: Video unavailable").unwrap().contains("supprimée"));
        assert!(explain("[Errno 22] Invalid argument").is_none());
    }

    #[test]
    fn parses_search_results() {
        let out = "dQw4w9WgXcQ\t212.0\tRick Astley - Never Gonna Give You Up\nbad id\t3\tx\nabcdefghij_\tNA\tSans durée\n";
        let f = parse_found(out);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].url, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(f[0].thumb, "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg");
        assert_eq!(f[0].duration_s, Some(212));
        assert_eq!(f[1].duration_s, None);
        assert_eq!(f[1].title, "Sans durée");
    }

    #[test]
    fn splits_thumbnail_from_title() {
        let (title, thumb) = split_thumbnail("SBTHUMB https://i.ytimg.com/vi/x/maxresdefault.jpg\nMon titre\nsuite\n");
        assert_eq!(title, "Mon titre\nsuite");
        assert_eq!(thumb.as_deref(), Some("https://i.ytimg.com/vi/x/maxresdefault.jpg"));
        assert_eq!(split_thumbnail("SBTHUMB NA\nTitre"), ("Titre".into(), None));
        assert_eq!(split_thumbnail("Titre"), ("Titre".into(), None));
        assert!(thumbnail_allowed("https://p16-sign-va.tiktokcdn.com/a~b.image?x=1"));
        assert!(!thumbnail_allowed("http://i.ytimg.com/x.jpg"));
        assert!(!thumbnail_allowed("https://i.ytimg.com.evil.net/x.jpg"));
        assert!(!thumbnail_allowed("https://127.0.0.1/x.jpg"));
    }

    #[test]
    fn names_the_sound() {
        assert_eq!(sound_title("\n  Quand le prof dit « pas de devoirs » 😂 #fun\nligne 2\n", "Instagram"), "Quand le prof dit « pas de devoirs » 😂 #fun");
        assert_eq!(sound_title("NA\n", "Instagram"), "Son Instagram");
        assert_eq!(sound_title("", "TikTok"), "Son TikTok");
        assert_eq!(sound_title(&"a".repeat(100), "X").chars().count(), 60);
        assert!(says_no_video("[Instagram] BsOGulcndj-: There is no video in this post"));
        assert!(!says_no_video("[Instagram] abc: This content is unreachable"));
        assert_eq!(instagram_image_url("https://scontent-iad3-1.cdninstagram.com/v/t51/a.jpg?x=1\nlégende"), Some("https://scontent-iad3-1.cdninstagram.com/v/t51/a.jpg?x=1"));
        assert_eq!(instagram_image_url("https://evil.com/a.jpg?cdninstagram.com"), None);
        assert_eq!(instagram_image_url("http://scontent.cdninstagram.com/a.jpg"), None);
        assert_eq!(instagram_image_url("NA"), None);
        assert_eq!(image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(image_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_ext(b"<html>"), None);
        assert!(instagram_needs_login("[Instagram] abc: Main webpage is locked behind the login page"));
        assert!(instagram_needs_login("[Instagram] abc: This content is unreachable"));
        assert!(!instagram_needs_login("[Instagram] abc: Unable to download webpage: timed out"));
    }

    #[test]
    fn finds_hash() {
        let sums = "aa  yt-dlp\n33121d192d706e62f684a06f80918e3f3a8ba52ac3a65213b6951c39c7d9f555  yt-dlp.exe\nbb  yt-dlp_x86.exe\n";
        assert_eq!(
            expected_hash(sums, "yt-dlp.exe").as_deref(),
            Some("33121d192d706e62f684a06f80918e3f3a8ba52ac3a65213b6951c39c7d9f555")
        );
        assert_eq!(expected_hash(sums, "nope.exe"), None);
    }
}
