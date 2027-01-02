//! Écoute les paroles d'un son pour lui trouver une image qui va avec.
//!
//! Tout se passe sur le PC avec Whisper (whisper.cpp, modèle « small »,
//! environ 190 Mo téléchargés la première fois). Vosk, qui sert au mot
//! magique, ne convient pas ici : il ne connaît que le français et se trompe
//! dès qu'il y a de la musique ou des cris. Whisper tourne dans un programme
//! à part, en basse priorité, lancé seulement quand il y a un son à écouter :
//! rien ne reste en mémoire ensuite.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// whisper.cpp pour Windows, dans le paquet publié sur PyPI.
const EXE_URL: &str = "https://files.pythonhosted.org/packages/8d/9e/5d0ae83e7e42a9e3305d6de22008a7375721fcfc025cd81836fb6cd09678/whisper_cpp_cli-0.0.3-py3-none-win_amd64.whl";
const EXE_SHA256: &str = "b1d2005fc60c967670254614f4c21f37277e25d75c0d670d61f3ad409d53abe1";
/// Modèle multilingue officiel de whisper.cpp, version figée.
const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin";
const MODEL_SHA256: &str = "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb";
const MODEL_BYTES: u64 = 190_085_487;

const RATE: u32 = 16_000;
/// Le début du passage suffit pour savoir de quoi parle le son.
const MAX_LISTEN_MS: u64 = 20_000;
/// Un PC lent met quelques dizaines de secondes ; au-delà, on abandonne.
const TIMEOUT: Duration = Duration::from_secs(120);
/// Sous cette certitude moyenne, une phrase est ignorée.
const MIN_CONF: f64 = 0.5;
/// Après un échec d'installation, on réessaie plus tard, pas à chaque son.
const RETRY: Duration = Duration::from_secs(600);

/// Un seul son écouté (ou une seule installation) à la fois.
static BUSY: Mutex<()> = Mutex::new(());
static FAILED: Mutex<Option<Instant>> = Mutex::new(None);

fn exe_name() -> &'static str {
    if cfg!(windows) { "whisper-cpp.exe" } else { "whisper-cpp" }
}

fn installed(dir: &Path) -> bool {
    dir.join(exe_name()).is_file() && dir.join("model.bin").is_file()
}

/// Les paroles du passage `start_ms`..`end_ms` d'un son (vide : rien de
/// compréhensible). Bloquant : à lancer hors du fil de l'interface.
/// `on_status` reçoit l'avancement du téléchargement, la première fois.
pub fn words(tools: &Path, sound: &Path, start_ms: u64, end_ms: Option<u64>, on_status: impl Fn(&str)) -> Result<String, String> {
    let _busy = BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tools.join("whisper");
    if !installed(&dir) {
        let mut failed = FAILED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if failed.is_some_and(|t| t.elapsed() < RETRY) {
            return Err("écoute des paroles indisponible pour l'instant".into());
        }
        let done = tauri::async_runtime::block_on(install(&dir, on_status));
        *failed = done.is_err().then(Instant::now);
        if let Err(e) = &done {
            crate::journal::write(&format!("Écoute des paroles non installée ({e})"));
        }
        done?;
    }
    let samples = read_16k(sound, start_ms, end_ms)?;
    transcribe(&dir, &samples)
}

async fn install(dir: &Path, on_status: impl Fn(&str)) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("installation automatique seulement sous Windows".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    on_status("Première fois : téléchargement de l'écoute des paroles (190 Mo)…");
    let wheel = crate::youtube::fetch(EXE_URL, 5 << 20).await?;
    if crate::youtube::hex(&Sha256::digest(&wheel)) != EXE_SHA256 {
        return Err("empreinte de whisper.cpp différente".into());
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(wheel)).map_err(|e| e.to_string())?;
    let name = zip.file_names().find(|n| n.ends_with("/whisper-cpp.exe")).map(String::from).ok_or("archive incomplète")?;
    let mut exe = Vec::new();
    std::io::copy(&mut zip.by_name(&name).map_err(|e| e.to_string())?, &mut exe).map_err(|e| e.to_string())?;
    fetch_model(&dir.join("model.bin"), |percent| {
        on_status(&format!("Première fois : téléchargement de l'écoute des paroles ({percent} %)…"));
    })
    .await?;
    fs::write(dir.join(exe_name()), exe).map_err(|e| e.to_string())?;
    crate::journal::write("Écoute des paroles installée");
    Ok(())
}

/// Écrit au fur et à mesure (190 Mo ne passent pas par la mémoire), vérifie
/// l'empreinte, puis seulement donne au fichier son vrai nom.
async fn fetch_model(dest: &Path, on_percent: impl Fn(u64)) -> Result<(), String> {
    let part = dest.with_extension("part");
    let got = async {
        let mut file = fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut res = crate::youtube::client()?
            .get(MODEL_URL)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| format!("téléchargement impossible : {e}"))?;
        let (mut hash, mut len, mut shown) = (Sha256::new(), 0u64, 0);
        while let Some(chunk) = res.chunk().await.map_err(|e| format!("téléchargement interrompu : {e}"))? {
            len += chunk.len() as u64;
            if len > MODEL_BYTES {
                return Err("téléchargement trop gros".into());
            }
            hash.update(&chunk);
            file.write_all(&chunk).map_err(|e| e.to_string())?;
            let percent = len * 100 / MODEL_BYTES;
            if percent != shown {
                shown = percent;
                on_percent(percent);
            }
        }
        if crate::youtube::hex(&hash.finalize()) != MODEL_SHA256 {
            return Err("empreinte du modèle différente".to_string());
        }
        Ok(())
    }
    .await;
    let got = got.and_then(|()| fs::rename(&part, dest).map_err(|e| e.to_string()));
    if got.is_err() {
        let _ = fs::remove_file(&part);
    }
    got
}

/// Le passage en mono 16 kHz, ce que Whisper attend.
fn read_16k(path: &Path, start_ms: u64, end_ms: Option<u64>) -> Result<Vec<f32>, String> {
    use rodio::Source;
    let mut file = crate::decoder::AudioFile::open(path)?;
    let (rate, channels) = (file.sample_rate().max(1) as u64, file.channels().max(1) as usize);
    file.seek_ms(start_ms);
    let ms = end_ms.map_or(MAX_LISTEN_MS, |e| e.saturating_sub(start_ms)).min(MAX_LISTEN_MS);
    let frames = (ms * rate / 1000) as usize;
    let mut mono = Vec::with_capacity(frames);
    while mono.len() < frames {
        let (mut sum, mut n) = (0.0, 0);
        for s in file.by_ref().take(channels) {
            sum += s;
            n += 1;
        }
        if n < channels {
            break;
        }
        mono.push(sum / channels as f32);
    }
    Ok(to_16k(&mono, rate as u32))
}

/// Chaque échantillon de sortie est la moyenne de ceux qu'il remplace :
/// assez pour de la parole.
fn to_16k(mono: &[f32], rate: u32) -> Vec<f32> {
    let step = f64::from(rate) / f64::from(RATE);
    let len = (mono.len() as f64 / step) as usize;
    (0..len)
        .map(|i| {
            let from = (i as f64 * step) as usize;
            let to = (((i + 1) as f64 * step) as usize).clamp(from + 1, mono.len().max(from + 1));
            let part = &mono[from.min(mono.len())..to.min(mono.len())];
            part.iter().sum::<f32>() / part.len().max(1) as f32
        })
        .collect()
}

fn wav(samples: &[f32]) -> Vec<u8> {
    // Whisper refuse les sons de moins d'une seconde : complétés de silence.
    let len = samples.len().max(2 * RATE as usize);
    let bytes = (len * 2) as u32;
    let mut out = Vec::with_capacity(44 + len * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&bytes.to_le_bytes());
    for i in 0..len {
        let s = samples.get(i).copied().unwrap_or(0.0);
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

fn transcribe(dir: &Path, samples: &[f32]) -> Result<String, String> {
    // Noms relatifs, depuis son dossier : whisper.cpp n'ouvre pas un chemin
    // avec des accents (« C:\Users\Sébastien\… »).
    let (input, output) = (dir.join("son.wav"), dir.join("son.json"));
    let _ = fs::remove_file(&output);
    fs::write(&input, wav(samples)).map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4).to_string();
    let exe: PathBuf = dir.join(exe_name());
    let mut cmd = Command::new(exe);
    cmd.current_dir(dir)
        .args(["-m", "model.bin", "-f", "son.wav", "-of", "son", "-ojf", "-np", "-l", "auto"])
        .args(["-bs", "1", "-bo", "1", "-t", &threads])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Sans fenêtre, et après le jeu, Discord et l'appli.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut child = cmd.spawn().map_err(|e| format!("whisper n'a pas pu démarrer : {e}"))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if started.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                break Err("écoute trop longue".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => break Err(e.to_string()),
        }
    };
    let json = fs::read(&output);
    let _ = fs::remove_file(&input);
    let _ = fs::remove_file(&output);
    let status = status?;
    if !status.success() {
        return Err(format!("whisper s'est arrêté ({status})"));
    }
    // Un caractère peut être coupé entre deux morceaux : lecture tolérante.
    parse(&String::from_utf8_lossy(&json.map_err(|e| e.to_string())?))
}

/// Phrases que Whisper invente sur de la musique ou du silence (il a appris
/// sur des sous-titres).
const INVENTED: &[&str] =
    &["sous-titr", "sous titr", "amara.org", "subtitle", "subtitling", "regardé cette vidéo", "thanks for watching", "thank you for watching", "abonnez-vous", "like and subscribe"];

/// Garde les phrases sûres, en français ou en anglais (les autres langues
/// sortent surtout quand il ne comprend pas), sans les « [Musique] ».
fn parse(json: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("réponse de whisper illisible : {e}"))?;
    if !matches!(v["result"]["language"].as_str(), Some("fr" | "en")) {
        return Ok(String::new());
    }
    let mut kept: Vec<String> = Vec::new();
    for s in v["transcription"].as_array().into_iter().flatten() {
        let probs: Vec<f64> = s["tokens"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| !t["text"].as_str().unwrap_or("").starts_with("[_"))
            .filter_map(|t| t["p"].as_f64())
            .collect();
        if probs.is_empty() || probs.iter().sum::<f64>() / (probs.len() as f64) < MIN_CONF {
            continue;
        }
        let text = spoken(s["text"].as_str().unwrap_or(""));
        let low = text.to_lowercase();
        if text.is_empty() || INVENTED.iter().any(|i| low.contains(i)) || kept.last() == Some(&text) {
            continue;
        }
        kept.push(text);
    }
    Ok(kept.join("\n").chars().take(300).collect())
}

/// Sans les bruits décrits : « [Musique] », « (rires) », « *cri* », « ♪ ».
fn spoken(text: &str) -> String {
    let (mut out, mut depth, mut star) = (String::new(), 0u32, false);
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            '*' => star = !star,
            '♪' | '♫' | '\u{FFFD}' => {}
            _ if depth == 0 && !star => out.push(c),
            _ => {}
        }
    }
    let out = out.trim().trim_start_matches('-').trim();
    if out.chars().any(char::is_alphanumeric) { out.to_string() } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(lang: &str, segments: &[(&str, f64)]) -> String {
        let list: Vec<_> = segments
            .iter()
            .map(|(t, p)| serde_json::json!({ "text": t, "tokens": [{ "text": "[_BEG_]", "p": 0.01 }, { "text": t, "p": p }] }))
            .collect();
        serde_json::json!({ "result": { "language": lang }, "transcription": list }).to_string()
    }

    #[test]
    fn keeps_what_is_understood() {
        let json = answer("fr", &[(" [Musique]", 0.9), (" - Félicitations !", 0.8), (" Félicitations !", 0.8), (" bla bla", 0.3)]);
        assert_eq!(parse(&json).unwrap(), "Félicitations !");
        assert_eq!(parse(&answer("ko", &[("우드래", 0.9)])).unwrap(), "");
        assert_eq!(parse(&answer("fr", &[(" Sous-titres réalisés par la communauté d'Amara.org", 0.95)])).unwrap(), "");
        assert_eq!(parse(&answer("en", &[(" *Screams*", 0.9), (" (laughing) Bruh", 0.9)])).unwrap(), "Bruh");
        assert!(parse("pas du json").is_err());
    }

    #[test]
    fn converts_to_16k() {
        assert_eq!(to_16k(&vec![0.5; 48_000], 48_000).len(), 16_000);
        let out = to_16k(&vec![0.5; 44_100], 44_100);
        assert!((15_999..=16_000).contains(&out.len()) && out.iter().all(|s| (s - 0.5).abs() < 1e-6));
        // Son déjà plus grave que 16 kHz : étiré, sans planter.
        assert!((15_990..=16_000).contains(&to_16k(&vec![0.5; 8_000], 8_000).len()));
        assert!(to_16k(&[], 44_100).is_empty());
    }

    #[test]
    fn short_sounds_are_padded() {
        let w = wav(&[1.0; 100]);
        assert_eq!(w.len(), 44 + 2 * 32_000);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(i16::from_le_bytes([w[44], w[45]]), 32767);
    }

    /// Vraie installation et vraie écoute : SOUNDBOARD_LISTEN = un son à
    /// écouter, SOUNDBOARD_TOOLS = où installer.
    #[test]
    #[ignore]
    fn listens_for_real() {
        let tools = PathBuf::from(std::env::var("SOUNDBOARD_TOOLS").unwrap());
        for sound in std::env::var("SOUNDBOARD_LISTEN").unwrap().split(';') {
            let t = Instant::now();
            let heard = words(&tools, Path::new(sound), 0, None, |_| {});
            println!("ENTENDU {sound} en {:.1} s : {heard:?}", t.elapsed().as_secs_f32());
            assert!(!heard.unwrap().is_empty());
        }
    }
}
