//! « Partager une appli » : le son d'UNE appli du PC (Spotify…) part dans
//! le câble, donc dans Discord, sur sa propre voie « Musique ».
//!
//! Windows sait capter le son d'un seul processus et de ses sous-processus
//! (« process loopback », Windows 10 version 2004 et plus récent). On vise
//! le processus principal de l'appli : Spotify en lance plusieurs, ils sont
//! tous captés avec lui. Jamais tout le PC : Discord et la soundboard ne
//! sont jamais proposés (écho garanti).
//!
//! La capture est une copie : l'appli continue de jouer dans ton casque
//! comme d'habitude, et la musique n'est ajoutée qu'au câble (pas au
//! casque), donc pas de doublon. Rien n'est enregistré.

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Plus vieux Windows qui sait capter une seule appli (Windows 10 2004).
/// Microsoft annonce 20348 dans sa doc, mais la fonction marche depuis
/// 19041 (c'est le seuil qu'utilise OBS pour la même chose).
pub const MIN_BUILD: u32 = 19041;

pub const TOO_OLD: &str = "Ton Windows est trop ancien pour capter le son d'une seule appli : il faut Windows 10 version 2004 ou plus récent, ou Windows 11. Tout le reste de la soundboard marche normalement.";

/// Coupures du son partagé (tampon vide pendant que l'appli jouait), pour
/// le diagnostic. Une appli en pause n'envoie plus rien : ça compte aussi,
/// une seule fois par pause.
pub static UNDERRUNS: AtomicU64 = AtomicU64::new(0);
/// Son jeté parce que le tampon débordait (gros à-coup).
pub static OVERFLOWS: AtomicU64 = AtomicU64::new(0);

/// Une appli qui a du son, telle que la liste la montre.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AppEntry {
    /// Processus principal (celui qu'on capte, avec ses sous-processus).
    pub pid: u32,
    /// Nom du programme (Spotify.exe) : sert à la retrouver si elle est
    /// fermée puis rouverte.
    pub exe: String,
    /// Nom affiché (Spotify).
    pub name: String,
    /// Niveau du moment, de 0 à 1.
    pub level: f32,
    /// Au moins une de ses sessions joue en ce moment.
    pub playing: bool,
}

/// Un processus vu par Windows : son parent et son programme.
#[derive(Debug, Clone)]
pub struct Proc {
    pub parent: u32,
    pub exe: String,
}

/// Une session son de Windows : le processus qui l'a ouverte et son niveau.
#[derive(Debug, Clone, Copy)]
pub struct Session {
    pub pid: u32,
    pub peak: f32,
    pub active: bool,
}

/// Programmes jamais proposés : Discord (écho garanti), les services de
/// Windows (sons système).
pub fn never_offered(exe: &str) -> bool {
    let e = exe.to_ascii_lowercase();
    e.starts_with("discord")
        || matches!(e.as_str(), "svchost.exe" | "audiodg.exe" | "system" | "soundboard.exe" | "searchhost.exe" | "shellexperiencehost.exe")
}

/// Le processus `pid`, ou un de ses ancêtres, est `me` (la WebView de la
/// soundboard est un sous-processus de la soundboard).
fn descends_from(pid: u32, me: u32, procs: &HashMap<u32, Proc>) -> bool {
    let mut cur = pid;
    for _ in 0..32 {
        if cur == me {
            return true;
        }
        match procs.get(&cur) {
            Some(p) if p.parent != cur && p.parent != 0 => cur = p.parent,
            _ => return false,
        }
    }
    false
}

/// Le processus principal : on remonte les parents tant qu'ils portent le
/// même programme (Spotify.exe lance d'autres Spotify.exe, Steam lance
/// steamwebhelper.exe qui en relance d'autres…).
pub fn root_of(pid: u32, procs: &HashMap<u32, Proc>) -> u32 {
    let mut cur = pid;
    for _ in 0..32 {
        let Some(me) = procs.get(&cur) else { break };
        match procs.get(&me.parent) {
            Some(parent) if me.parent != cur && parent.exe.eq_ignore_ascii_case(&me.exe) => cur = me.parent,
            _ => break,
        }
    }
    cur
}

/// Nom lisible d'un programme.
pub fn display_name(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(exe);
    let known = [
        ("spotify", "Spotify"),
        ("chrome", "Google Chrome"),
        ("msedge", "Microsoft Edge"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vlc", "VLC"),
        ("deezer", "Deezer"),
        ("applemusic", "Apple Music"),
        ("itunes", "iTunes"),
        ("tidal", "TIDAL"),
        ("steamwebhelper", "Steam"),
        ("steam", "Steam"),
        ("wmplayer", "Lecteur Windows Media"),
        ("music.ui", "Lecteur multimédia"),
        ("foobar2000", "foobar2000"),
        ("obs64", "OBS"),
    ];
    let lower = stem.to_ascii_lowercase();
    if let Some((_, name)) = known.iter().find(|(k, _)| *k == lower) {
        return (*name).to_string();
    }
    let mut chars = stem.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => exe.to_string(),
    }
}

/// Les applis à proposer : une ligne par processus principal, les plus
/// fortes d'abord. Sans Discord, la soundboard et les sons système.
pub fn group(sessions: &[Session], procs: &HashMap<u32, Proc>, me: u32) -> Vec<AppEntry> {
    let mut apps: Vec<AppEntry> = Vec::new();
    for s in sessions {
        if s.pid == 0 || descends_from(s.pid, me, procs) {
            continue;
        }
        let root = root_of(s.pid, procs);
        let Some(exe) = procs.get(&root).map(|p| p.exe.clone()) else { continue };
        if never_offered(&exe) {
            continue;
        }
        match apps.iter_mut().find(|a| a.pid == root) {
            Some(a) => {
                a.level = a.level.max(s.peak);
                a.playing |= s.active;
            }
            None => apps.push(AppEntry {
                pid: root,
                name: display_name(&exe),
                exe,
                level: s.peak.clamp(0.0, 1.0),
                playing: s.active,
            }),
        }
    }
    // Deux Steam (steam.exe et steamwebhelper.exe) gardent chacun leur ligne :
    // seul le processus capté compte. Les plus fortes d'abord, puis par nom.
    apps.sort_by(|a, b| b.playing.cmp(&a.playing).then(b.level.total_cmp(&a.level)).then(a.name.cmp(&b.name)));
    apps
}

/// Le processus principal d'un programme qui tourne (pour reprendre après
/// une fermeture) : celui qui a une session son, sinon le plus haut.
pub fn find_root(exe: &str, sessions: &[Session], procs: &HashMap<u32, Proc>, me: u32) -> Option<u32> {
    if never_offered(exe) {
        return None;
    }
    let with_sound = group(sessions, procs, me).into_iter().find(|a| a.exe.eq_ignore_ascii_case(exe));
    if let Some(a) = with_sound {
        return Some(a.pid);
    }
    let mut roots: Vec<u32> = procs
        .iter()
        .filter(|(pid, p)| p.exe.eq_ignore_ascii_case(exe) && !descends_from(**pid, me, procs))
        .map(|(pid, _)| root_of(*pid, procs))
        .collect();
    roots.sort_unstable();
    roots.dedup();
    roots.into_iter().next()
}

/// Réglages de la baisse automatique, lus par le bus à chaque bloc (5 ms).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DuckParams {
    pub on_voice: bool,
    pub on_sound: bool,
    /// Profondeur en dB (12 = -12 dB).
    pub depth_db: f32,
    pub attack_s: f32,
    pub release_s: f32,
    /// La baisse tient ce temps après la dernière syllabe : sans ça, la
    /// musique remonte entre deux mots (effet de pompe).
    pub hold_s: f32,
    /// Niveau automatique : la musique arrive au même niveau dans Discord,
    /// que l'appli partagée soit réglée fort ou tout bas (voir `Leveler`).
    pub auto_level: bool,
}

impl Default for DuckParams {
    fn default() -> Self {
        Self { on_voice: true, on_sound: false, depth_db: 12.0, attack_s: 0.1, release_s: 0.6, hold_s: HOLD_S, auto_level: true }
    }
}

pub const HOLD_S: f32 = 0.3;

/// Les mêmes réglages, partagés entre le moteur et le bus (changés à chaud).
#[derive(Debug)]
pub struct Tuning {
    on_voice: AtomicBool,
    on_sound: AtomicBool,
    depth_db: AtomicU32,
    attack_ms: AtomicU32,
    release_ms: AtomicU32,
    auto_level: AtomicBool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self::new(DuckParams::default())
    }
}

impl Tuning {
    pub fn new(p: DuckParams) -> Self {
        let t = Self {
            on_voice: AtomicBool::new(false),
            on_sound: AtomicBool::new(false),
            depth_db: AtomicU32::new(0),
            attack_ms: AtomicU32::new(0),
            release_ms: AtomicU32::new(0),
            auto_level: AtomicBool::new(true),
        };
        t.set(p);
        t
    }

    pub fn set(&self, p: DuckParams) {
        self.on_voice.store(p.on_voice, Ordering::Relaxed);
        self.on_sound.store(p.on_sound, Ordering::Relaxed);
        self.depth_db.store(p.depth_db.clamp(0.0, 40.0).to_bits(), Ordering::Relaxed);
        self.attack_ms.store((p.attack_s * 1000.0).round().clamp(5.0, 2000.0) as u32, Ordering::Relaxed);
        self.release_ms.store((p.release_s * 1000.0).round().clamp(20.0, 5000.0) as u32, Ordering::Relaxed);
        self.auto_level.store(p.auto_level, Ordering::Relaxed);
    }

    pub fn params(&self) -> DuckParams {
        DuckParams {
            on_voice: self.on_voice.load(Ordering::Relaxed),
            on_sound: self.on_sound.load(Ordering::Relaxed),
            depth_db: f32::from_bits(self.depth_db.load(Ordering::Relaxed)),
            attack_s: self.attack_ms.load(Ordering::Relaxed) as f32 / 1000.0,
            release_s: self.release_ms.load(Ordering::Relaxed) as f32 / 1000.0,
            hold_s: HOLD_S,
            auto_level: self.auto_level(),
        }
    }

    pub fn auto_level(&self) -> bool {
        self.auto_level.load(Ordering::Relaxed)
    }
}

/// Niveau automatique de la voie « Musique ». Windows donne le son de
/// l'appli tel qu'elle le sort : Spotify réglé bas pour ton casque arrivait
/// tout bas dans Discord. Ici on suit le niveau des passages forts et on
/// ramène la musique à `LEVEL_TARGET_DB`, sans toucher à ce que tu entends.
///
/// - un passage plus fort est suivi tout de suite (pas de coup de volume) ;
/// - un passage plus calme ne fait remonter le volume qu'après `LEVEL_HOLD_S`,
///   et lentement (`LEVEL_FALL_DB_S`) : un couplet calme reste plus calme ;
/// - un silence (pause, entre deux titres) ne change rien.
#[derive(Debug, Clone, Default)]
pub struct Leveler {
    /// Niveau des passages forts (dB), inconnu tant que rien n'a joué.
    heard_db: Option<f32>,
    /// Puissance moyenne sur ~0,3 s.
    short_ms: f32,
    hold: f32,
    /// Correction appliquée en ce moment (dB).
    gain_db: f32,
}

/// Niveau visé pour les passages forts : celui de Spotify réglé à fond.
pub const LEVEL_TARGET_DB: f32 = -12.0;
/// En dessous, c'est du silence : on ne mesure pas.
const LEVEL_GATE_DB: f32 = -50.0;
/// La correction reste entre ces deux bornes.
const LEVEL_MIN_DB: f32 = -12.0;
const LEVEL_MAX_DB: f32 = 30.0;
const LEVEL_HOLD_S: f32 = 5.0;
const LEVEL_RISE_DB_S: f32 = 40.0;
const LEVEL_FALL_DB_S: f32 = 1.0;
/// Le volume monte doucement et descend vite.
const LEVEL_UP_DB_S: f32 = 12.0;
const LEVEL_DOWN_DB_S: f32 = 120.0;

impl Leveler {
    /// `ms` : puissance moyenne (carré des échantillons) d'un bloc de `secs`
    /// secondes. Renvoie le volume à atteindre à la fin du bloc suivant.
    pub fn feed(&mut self, ms: f32, secs: f32, on: bool) -> f32 {
        let db = |ms: f32| 10.0 * ms.max(1e-12).log10();
        let block_db = db(ms);
        if block_db > LEVEL_GATE_DB {
            match self.heard_db {
                None => {
                    self.short_ms = ms;
                    self.heard_db = Some(block_db);
                    self.hold = LEVEL_HOLD_S;
                }
                Some(heard) => {
                    self.short_ms += (ms - self.short_ms) * (1.0 - (-secs / 0.3).exp());
                    let short_db = db(self.short_ms);
                    let mut heard = heard;
                    if block_db > heard + 6.0 {
                        // Un passage d'un coup bien plus fort : suivi dans le bloc.
                        heard = block_db - 3.0;
                        self.hold = LEVEL_HOLD_S;
                    } else if short_db > heard {
                        heard = (heard + LEVEL_RISE_DB_S * secs).min(short_db);
                        self.hold = LEVEL_HOLD_S;
                    } else if short_db > heard - 2.0 {
                        self.hold = LEVEL_HOLD_S;
                    } else if self.hold > 0.0 {
                        self.hold -= secs;
                    } else {
                        heard = (heard - LEVEL_FALL_DB_S * secs).max(short_db);
                    }
                    self.heard_db = Some(heard);
                }
            }
        }
        let want = match self.heard_db {
            Some(heard) if on => (LEVEL_TARGET_DB - heard).clamp(LEVEL_MIN_DB, LEVEL_MAX_DB),
            _ => 0.0,
        };
        if self.gain_db < want {
            self.gain_db = (self.gain_db + LEVEL_UP_DB_S * secs).min(want);
        } else {
            self.gain_db = (self.gain_db - LEVEL_DOWN_DB_S * secs).max(want);
        }
        10f32.powf(self.gain_db / 20.0)
    }

    #[cfg(test)]
    pub fn gain_db(&self) -> f32 {
        self.gain_db
    }
}

/// La voie « Musique » avec son niveau automatique : mesure par blocs de
/// 10 ms, volume glissé d'un bloc à l'autre (aucun clic, aucun retard).
pub struct Leveled<S> {
    inner: S,
    tuning: Arc<Tuning>,
    /// Le volume appliqué, pour que la jauge montre ce qui part vraiment.
    shown: Arc<AtomicU32>,
    leveler: Leveler,
    block: usize,
    secs: f32,
    n: usize,
    sum: f32,
    gain: f32,
    step: f32,
}

impl<S: rodio::Source<Item = f32>> Leveled<S> {
    pub fn new(inner: S, tuning: Arc<Tuning>, shown: Arc<AtomicU32>) -> Self {
        let frames = (inner.sample_rate() as usize / 100).max(1);
        let block = frames * inner.channels().max(1) as usize;
        let secs = frames as f32 / inner.sample_rate().max(1) as f32;
        shown.store(1f32.to_bits(), Ordering::Relaxed);
        Self { inner, tuning, shown, leveler: Leveler::default(), block, secs, n: 0, sum: 0.0, gain: 1.0, step: 0.0 }
    }
}

impl<S: rodio::Source<Item = f32>> Iterator for Leveled<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let x = self.inner.next()?;
        self.sum += x * x;
        self.n += 1;
        self.gain += self.step;
        let y = x * self.gain;
        if self.n >= self.block {
            let target = self.leveler.feed(self.sum / self.n as f32, self.secs, self.tuning.auto_level());
            self.step = (target - self.gain) / self.block as f32;
            self.shown.store(target.to_bits(), Ordering::Relaxed);
            self.n = 0;
            self.sum = 0.0;
        }
        Some(y)
    }
}

impl<S: rodio::Source<Item = f32>> rodio::Source for Leveled<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<std::time::Duration> {
        self.inner.total_duration()
    }
}

/// Courbe de la baisse : descend et remonte en ligne droite *en dB* (donc
/// en douceur à l'oreille), en `attack_s` et `release_s` pour toute la
/// profondeur, et tient `hold_s` après la fin de la voix.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ducker {
    /// Baisse actuelle en dB (0 = pas baissé, négatif = baissé).
    gain_db: f32,
    hold: f32,
}

impl Ducker {
    /// `active` : ta voix (ou un son) est là pendant ce bloc de `secs`
    /// secondes. Renvoie le volume à appliquer (1 = pas baissé).
    pub fn feed(&mut self, active: bool, secs: f32, p: &DuckParams) -> f32 {
        if active {
            self.hold = p.hold_s;
        } else {
            self.hold = (self.hold - secs).max(0.0);
        }
        let depth = p.depth_db.max(0.0);
        let target = if (active || self.hold > 0.0) && depth > 0.0 { -depth } else { 0.0 };
        // La vitesse vient de la profondeur choisie : -12 dB en 100 ms,
        // ou -24 dB en 100 ms aussi si on baisse plus fort. Une remontée
        // sans profondeur (option coupée en pleine baisse) reprend celle
        // d'origine pour ne pas sauter d'un coup.
        let span = depth.max(-self.gain_db).max(1.0);
        if self.gain_db > target {
            self.gain_db = (self.gain_db - span / p.attack_s.max(0.001) * secs).max(target);
        } else if self.gain_db < target {
            self.gain_db = (self.gain_db + span / p.release_s.max(0.001) * secs).min(target);
        }
        10f32.powf(self.gain_db / 20.0)
    }

    #[cfg(test)]
    pub fn gain_db(&self) -> f32 {
        self.gain_db
    }
}

/// Ajoute le son capté au tampon lu par la voie « Musique » ; au-delà de
/// `max_len` (gros à-coup), on revient à mi-hauteur d'un coup.
pub fn push(buf: &Mutex<VecDeque<f32>>, samples: &[f32], max_len: usize, channels: usize) {
    let Ok(mut buf) = buf.lock() else { return };
    buf.extend(samples.iter().copied());
    if buf.len() > max_len {
        let mut excess = buf.len() - max_len / 2;
        excess -= excess % channels.max(1);
        buf.drain(..excess);
        OVERFLOWS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Plus fort niveau vu depuis la dernière lecture (bits d'un f32 ≥ 0 :
/// leur ordre est celui des nombres, `fetch_max` marche).
#[derive(Debug, Default)]
pub struct Peak(AtomicU32);

impl Peak {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn note(&self, block: &[f32]) {
        let p = block.iter().fold(0f32, |m, v| m.max(v.abs())).min(1.0);
        self.0.fetch_max(p.to_bits(), Ordering::Relaxed);
    }
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }
}

/// Comment une capture s'est arrêtée d'elle-même.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum CaptureEnd {
    /// L'appli a été fermée : on attend qu'elle revienne.
    AppClosed,
    /// Windows a coupé le flux (veille, pilote…) : on le rouvre.
    Stalled,
    Failed(String),
}

/// Une capture en cours, dans son propre fil.
pub struct Capture {
    stop: Arc<AtomicBool>,
    end: Arc<Mutex<Option<CaptureEnd>>>,
    /// Windows a ouvert la capture (sinon, elle est encore en route).
    ready: Arc<AtomicBool>,
    asked: std::time::Instant,
    pub peak: Arc<Peak>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Capture {
    /// Fin de la capture, si elle s'est arrêtée d'elle-même.
    pub fn ended(&self) -> Option<CaptureEnd> {
        let end = self.end.lock().ok().and_then(|e| e.clone());
        if end.is_none() && !self.is_ready() && self.asked.elapsed() >= OPEN_TIMEOUT {
            self.stop.store(true, Ordering::Relaxed);
            return Some(CaptureEnd::Failed(NO_ANSWER.into()));
        }
        end
    }

    /// La capture est ouverte et envoie le son.
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Le fil se réveille au plus tard toutes les 100 ms : on n'attend pas
        // ici (l'arrêt du son, lui, est immédiat : la voie est déjà coupée).
        drop(self.thread.take());
    }
}

/// Liste des applis qui ont du son en ce moment.
pub fn list() -> Result<Vec<AppEntry>, String> {
    win::supported()?;
    let (sessions, procs) = win::snapshot();
    Ok(group(&sessions, &procs, std::process::id()))
}

/// Retrouve l'appli `exe` (son processus principal), si elle tourne.
pub fn locate(exe: &str, pid_hint: Option<u32>) -> Option<u32> {
    let (sessions, procs) = win::snapshot();
    let me = std::process::id();
    if let Some(pid) = pid_hint {
        if procs.get(&pid).is_some_and(|p| p.exe.eq_ignore_ascii_case(exe)) && !never_offered(exe) && !descends_from(pid, me, &procs) {
            return Some(root_of(pid, &procs));
        }
    }
    find_root(exe, &sessions, &procs, me)
}

/// Windows a ce temps pour ouvrir une capture.
const OPEN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
const NO_ANSWER: &str = "Windows ne répond pas pour capter cette appli";

/// Lance la capture de `pid` (et de ses sous-processus), en stéréo à `rate`
/// Hz : Windows convertit lui-même à la fréquence du câble.
///
/// Avec `wait`, attend que Windows l'ait ouverte (au plus 3 s) pour dire
/// tout de suite ce qui cloche. Sans, rend la main aussitôt : les reprises
/// automatiques ne retiennent jamais le fil audio (sons, raccourcis).
pub fn start(pid: u32, rate: u32, sink: Arc<Mutex<VecDeque<f32>>>, max_len: usize, wait: bool) -> Result<Capture, String> {
    win::supported()?;
    let stop = Arc::new(AtomicBool::new(false));
    let end = Arc::new(Mutex::new(None));
    let peak = Arc::new(Peak::default());
    let ready = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (stop2, end2, peak2, ready2) = (stop.clone(), end.clone(), peak.clone(), ready.clone());
    let thread = std::thread::Builder::new()
        .name("partage-appli".into())
        .spawn(move || {
            crate::audio::raise_thread_priority();
            // Une erreur inattendue de Windows ne doit pas laisser une
            // capture « vivante » qui n'envoie plus rien : elle est rouverte.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                win::capture(pid, rate, &sink, max_len, &stop2, &peak2, |r| {
                    ready2.store(r.is_ok(), Ordering::Relaxed);
                    let _ = ready_tx.send(r);
                })
            }))
            .unwrap_or(Some(CaptureEnd::Stalled));
            if let Some(e) = result {
                if let Ok(mut slot) = end2.lock() {
                    *slot = Some(e);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    let capture = Capture { stop, end, peak, ready, asked: std::time::Instant::now(), thread: Some(thread) };
    if !wait {
        return Ok(capture);
    }
    match ready_rx.recv_timeout(OPEN_TIMEOUT) {
        Ok(Ok(())) => Ok(capture),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(NO_ANSWER.into()),
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::time::{Duration, Instant};
    use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, SessionState, StreamMode, WaveFormat};
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

    pub fn build() -> u32 {
        windows_registry::LOCAL_MACHINE
            .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .and_then(|k| k.get_string("CurrentBuildNumber"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    }

    pub fn supported() -> Result<(), String> {
        let b = build();
        // Build illisible : on essaie quand même, l'activation dira non.
        if b != 0 && b < MIN_BUILD {
            return Err(TOO_OLD.into());
        }
        Ok(())
    }

    fn processes() -> HashMap<u32, Proc> {
        let mut out = HashMap::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut e).is_ok() {
                loop {
                    let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                    out.insert(
                        e.th32ProcessID,
                        Proc { parent: e.th32ParentProcessID, exe: String::from_utf16_lossy(&e.szExeFile[..n]) },
                    );
                    if Process32NextW(snap, &mut e).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    fn sessions() -> Vec<Session> {
        let _ = wasapi::initialize_mta();
        let mut out = Vec::new();
        let Ok(devices) = DeviceEnumerator::new().and_then(|e| e.get_device_collection(&Direction::Render)) else {
            return out;
        };
        for i in 0..devices.get_nbr_devices().unwrap_or(0) {
            let Ok(list) = devices
                .get_device_at_index(i)
                .and_then(|d| d.get_iaudiosessionmanager())
                .and_then(|m| m.get_audiosessionenumerator())
            else {
                continue;
            };
            for j in 0..list.get_count().unwrap_or(0) {
                let Ok(s) = list.get_session(j) else { continue };
                let Ok(pid) = s.get_process_id() else { continue };
                let state = s.get_state();
                if matches!(state, Ok(SessionState::Expired)) {
                    continue;
                }
                let peak = s.get_audiometerinformation().and_then(|m| m.get_peak_value()).unwrap_or(0.0);
                out.push(Session { pid, peak, active: matches!(state, Ok(SessionState::Active)) });
            }
        }
        out
    }

    pub fn snapshot() -> (Vec<Session>, HashMap<u32, Proc>) {
        (sessions(), processes())
    }

    /// L'appli `root` (ou un de ses sous-processus) fait du son en ce moment.
    fn playing(root: u32) -> bool {
        let (sessions, procs) = snapshot();
        sessions.iter().any(|s| s.peak > 1e-4 && root_of(s.pid, &procs) == root)
    }

    /// Fil de capture : ne fait que copier. Renvoie pourquoi il s'est arrêté
    /// de lui-même (`None` : on lui a demandé d'arrêter).
    pub fn capture(
        pid: u32,
        rate: u32,
        sink: &Mutex<VecDeque<f32>>,
        max_len: usize,
        stop: &AtomicBool,
        peak: &Peak,
        ready: impl FnOnce(Result<(), String>),
    ) -> Option<CaptureEnd> {
        let _ = wasapi::initialize_mta();
        let format = WaveFormat::new(32, 32, &SampleType::Float, rate as usize, 2, None);
        let opened = (|| -> Result<_, String> {
            let mut client =
                AudioClient::new_application_loopback_client(pid, true).map_err(|e| e.to_string())?;
            // Tampon de 20 ms, réveil à chaque paquet (~10 ms).
            let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 200_000 };
            client.initialize_client(&format, &Direction::Capture, &mode).map_err(|e| e.to_string())?;
            let event = client.set_get_eventhandle().map_err(|e| e.to_string())?;
            let capture = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
            client.start_stream().map_err(|e| e.to_string())?;
            Ok((client, event, capture))
        })();
        let (client, event, capture) = match opened {
            Ok(v) => v,
            Err(e) => {
                let msg = if build() < 20348 && build() != 0 {
                    format!("{TOO_OLD} ({e})")
                } else {
                    format!("Windows refuse de capter cette appli ({e})")
                };
                ready(Err(msg.clone()));
                return Some(CaptureEnd::Failed(msg));
            }
        };
        ready(Ok(()));
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.ok();
        let mut bytes: VecDeque<u8> = VecDeque::with_capacity(rate as usize * 8 / 10);
        let mut samples: Vec<f32> = Vec::with_capacity(rate as usize / 5);
        let mut last_packet = Instant::now();
        let mut last_check = Instant::now();
        let end = loop {
            if stop.load(Ordering::Relaxed) {
                break None;
            }
            let woke = event.wait_for_event(100).is_ok();
            let mut failed = false;
            loop {
                match capture.get_next_packet_size() {
                    Ok(Some(n)) if n > 0 => {}
                    Ok(_) => break,
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
                bytes.clear();
                let Ok(info) = capture.read_from_device_to_deque(&mut bytes) else {
                    failed = true;
                    break;
                };
                samples.clear();
                if info.flags.silent {
                    // Windows dit « silence » : le contenu du paquet ne compte pas.
                    samples.resize(bytes.len() / 4, 0.0);
                } else {
                    let (a, b) = bytes.as_slices();
                    let mut carry = [0u8; 4];
                    let mut k = 0;
                    for &byte in a.iter().chain(b) {
                        carry[k] = byte;
                        k += 1;
                        if k == 4 {
                            let v = f32::from_le_bytes(carry);
                            samples.push(if v.is_finite() { v } else { 0.0 });
                            k = 0;
                        }
                    }
                }
                peak.note(&samples);
                push(sink, &samples, max_len, 2);
                last_packet = Instant::now();
            }
            if failed {
                break Some(CaptureEnd::Stalled);
            }
            if woke || last_check.elapsed() < Duration::from_secs(1) {
                continue;
            }
            last_check = Instant::now();
            if let Some(h) = process {
                if unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0 {
                    break Some(CaptureEnd::AppClosed);
                }
            }
            // Plus rien depuis 2 s alors que l'appli joue : Windows a coupé
            // le flux (sortie de veille…). En pause, elle n'envoie rien : normal.
            if last_packet.elapsed() >= Duration::from_secs(2) && playing(pid) {
                break Some(CaptureEnd::Stalled);
            }
        };
        let _ = client.stop_stream();
        if let Some(h) = process {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
        end
    }
}

#[cfg(not(windows))]
mod win {
    use super::*;

    pub fn supported() -> Result<(), String> {
        Err("le partage d'une appli n'existe que sous Windows".into())
    }

    pub fn snapshot() -> (Vec<Session>, HashMap<u32, Proc>) {
        (Vec::new(), HashMap::new())
    }

    pub fn capture(
        _pid: u32,
        _rate: u32,
        _sink: &Mutex<VecDeque<f32>>,
        _max_len: usize,
        _stop: &AtomicBool,
        _peak: &Peak,
        ready: impl FnOnce(Result<(), String>),
    ) -> Option<CaptureEnd> {
        let e = supported().unwrap_err();
        ready(Err(e.clone()));
        Some(CaptureEnd::Failed(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn procs(list: &[(u32, u32, &str)]) -> HashMap<u32, Proc> {
        list.iter().map(|&(pid, parent, exe)| (pid, Proc { parent, exe: exe.into() })).collect()
    }

    fn s(pid: u32, peak: f32) -> Session {
        Session { pid, peak, active: peak > 0.0 }
    }

    /// Un PC comme celui du prototype : Spotify (plusieurs processus),
    /// Brave, Steam, Discord, la soundboard et sa WebView, un service.
    fn pc() -> HashMap<u32, Proc> {
        procs(&[
            (4, 0, "System"),
            (900, 4, "explorer.exe"),
            (22900, 900, "Spotify.exe"),
            (22950, 22900, "Spotify.exe"),
            (22960, 22950, "Spotify.exe"),
            (12276, 900, "brave.exe"),
            (2072, 12276, "brave.exe"),
            (4112, 4, "svchost.exe"),
            (17784, 900, "soundboard.exe"),
            (17800, 17784, "msedgewebview2.exe"),
            (18000, 900, "steam.exe"),
            (18400, 18000, "steamwebhelper.exe"),
            (10596, 18400, "steamwebhelper.exe"),
            (30000, 900, "Discord.exe"),
            (30010, 30000, "Discord.exe"),
        ])
    }

    #[test]
    fn spotify_is_captured_from_its_main_process() {
        let p = pc();
        assert_eq!(root_of(22960, &p), 22900, "un sous-processus remonte au Spotify.exe principal");
        assert_eq!(root_of(10596, &p), 18400, "steamwebhelper remonte au premier steamwebhelper");
        assert_eq!(root_of(2072, &p), 12276);
        assert_eq!(root_of(12276, &p), 12276);
        // La session est sur un sous-processus : la ligne vise quand même le principal.
        let apps = group(&[s(22960, 0.4)], &p, 17784);
        assert_eq!(apps.len(), 1);
        assert_eq!((apps[0].pid, apps[0].name.as_str()), (22900, "Spotify"));
    }

    #[test]
    fn discord_the_soundboard_and_system_sounds_are_never_offered() {
        let p = pc();
        let sessions =
            [s(0, 0.5), s(4112, 0.01), s(17784, 0.3), s(17800, 0.3), s(30010, 0.6), s(22900, 0.4), s(2072, 0.002)];
        let apps = group(&sessions, &p, 17784);
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Spotify", "Brave"]);
        assert_eq!(find_root("Discord.exe", &sessions, &p, 17784), None);
        assert_eq!(find_root("soundboard.exe", &sessions, &p, 17784), None);
    }

    #[test]
    fn one_line_per_app_strongest_first() {
        let p = pc();
        let apps = group(&[s(2072, 0.1), s(22950, 0.2), s(22960, 0.6), s(10596, 0.0)], &p, 1);
        assert_eq!(apps.iter().map(|a| a.pid).collect::<Vec<_>>(), [22900, 12276, 18400]);
        assert!((apps[0].level - 0.6).abs() < 1e-6, "le plus fort des processus de Spotify");
        assert!(!apps[2].playing, "Steam muet reste listé, en dernier");
    }

    #[test]
    fn a_reopened_app_is_found_again_by_its_program() {
        let p = pc();
        // Spotify rouvert, pas encore de session son : on vise le principal.
        assert_eq!(find_root("spotify.exe", &[], &p, 17784), Some(22900));
        assert_eq!(find_root("Spotify.exe", &[s(22960, 0.3)], &p, 17784), Some(22900));
        assert_eq!(find_root("vlc.exe", &[], &p, 17784), None);
    }

    #[test]
    fn readable_names() {
        assert_eq!(display_name("Spotify.exe"), "Spotify");
        assert_eq!(display_name("chrome.exe"), "Google Chrome");
        assert_eq!(display_name("steamwebhelper.exe"), "Steam");
        assert_eq!(display_name("monappli.exe"), "Monappli");
    }

    /// Simule `secs` secondes de blocs de 5 ms, voix présente selon `voice`.
    fn run(d: &mut Ducker, p: &DuckParams, secs: f32, voice: impl Fn(f32) -> bool) -> Vec<f32> {
        let block = 0.005;
        (0..(secs / block).round() as usize)
            .map(|i| {
                d.feed(voice(i as f32 * block), block, p);
                d.gain_db()
            })
            .collect()
    }

    #[test]
    fn ducking_goes_down_in_100_ms_and_back_up_in_600_ms() {
        let p = DuckParams::default();
        let mut d = Ducker::default();
        // Tu parles 1 s puis tu te tais.
        let g = run(&mut d, &p, 3.0, |t| t < 1.0);
        let at = |t: f32| g[(t / 0.005).round() as usize - 1];
        assert!(at(0.05) < -5.0 && at(0.05) > -7.0, "à mi-chemin à 50 ms : {}", at(0.05));
        assert!((at(0.1) + 12.0).abs() < 0.01, "-12 dB atteints à 100 ms : {}", at(0.1));
        assert!((at(1.0) + 12.0).abs() < 0.01);
        // 300 ms de maintien, puis 600 ms de remontée.
        assert!((at(1.3) + 12.0).abs() < 0.15, "tient encore à +300 ms : {}", at(1.3));
        assert!(at(1.6) > -7.0 && at(1.6) < -5.0, "à mi-remontée : {}", at(1.6));
        assert!(at(1.91).abs() < 0.01, "revenu à 0 dB à +900 ms : {}", at(1.91));
        // Jamais de saut de plus de 0,6 dB d'un bloc à l'autre (pas de clic).
        assert!(g.windows(2).all(|w| (w[1] - w[0]).abs() <= 0.61));
    }

    #[test]
    fn no_pumping_between_words() {
        let p = DuckParams::default();
        let mut d = Ducker::default();
        // Des mots de 300 ms séparés de 250 ms de silence.
        let g = run(&mut d, &p, 4.0, |t| (t % 0.55) < 0.3);
        let after_first_word = &g[(0.1 / 0.005) as usize..];
        let worst = after_first_word.iter().fold(-99f32, |m, v| m.max(*v));
        assert!(worst < -11.9, "la musique ne remonte pas entre deux mots : {worst}");
    }

    /// Puissance d'une sinusoïde de niveau `db` (crête), pour les essais.
    fn tone_ms(db: f32) -> f32 {
        let a = 10f32.powf(db / 20.0);
        a * a / 2.0
    }

    fn level(l: &mut Leveler, ms: f32, secs: f32, on: bool) -> f32 {
        let mut g = 1.0;
        for _ in 0..(secs * 100.0) as usize {
            g = l.feed(ms, 0.01, on);
        }
        g
    }

    #[test]
    fn quiet_music_is_brought_up_to_the_target_and_loud_music_is_left_alone() {
        // Spotify réglé tout bas : −40 dB. Remonté vers −12 dB en quelques secondes.
        let mut l = Leveler::default();
        let quiet = tone_ms(-37.0); // puissance à −40 dB
        level(&mut l, quiet, 4.0, true);
        assert!((l.gain_db() - 28.0).abs() < 0.5, "{}", l.gain_db());
        // Réglé à fond (passages forts à −12 dB) : rien à corriger.
        let mut l = Leveler::default();
        level(&mut l, tone_ms(-9.0), 4.0, true);
        assert!(l.gain_db().abs() < 0.5, "{}", l.gain_db());
        // Presque inaudible : la correction s'arrête à sa borne.
        let mut l = Leveler::default();
        level(&mut l, tone_ms(-44.0), 10.0, true);
        assert!((l.gain_db() - LEVEL_MAX_DB).abs() < 0.01);
    }

    #[test]
    fn a_silence_or_a_calm_passage_does_not_pump_and_a_loud_one_is_followed_at_once() {
        let mut l = Leveler::default();
        let music = tone_ms(-27.0); // −30 dB
        level(&mut l, music, 4.0, true);
        let settled = l.gain_db();
        assert!((settled - 18.0).abs() < 0.5, "{settled}");
        // Pause de 30 s : rien ne bouge.
        level(&mut l, 0.0, 30.0, true);
        assert_eq!(l.gain_db(), settled);
        // Couplet 10 dB plus calme pendant 4 s : tenu, pas remonté.
        level(&mut l, tone_ms(-37.0), 4.0, true);
        assert!((l.gain_db() - settled).abs() < 0.01, "{}", l.gain_db());
        // Il dure : le volume remonte, mais lentement (1 dB par seconde).
        level(&mut l, tone_ms(-37.0), 4.0, true);
        assert!(l.gain_db() > settled + 1.0 && l.gain_db() < settled + 4.0, "{}", l.gain_db());
        // Le refrain revient 20 dB plus fort : suivi en moins de 100 ms.
        level(&mut l, tone_ms(-17.0), 0.1, true);
        assert!(l.gain_db() < 12.0, "{}", l.gain_db());
        level(&mut l, tone_ms(-17.0), 1.0, true);
        assert!((l.gain_db() - 8.0).abs() < 0.5, "{}", l.gain_db());
    }

    #[test]
    fn auto_level_off_leaves_the_sound_as_it_is_and_the_source_applies_it_without_a_click() {
        use rodio::Source;
        let mut l = Leveler::default();
        assert_eq!(level(&mut l, tone_ms(-40.0), 5.0, false), 1.0);

        // La vraie voie : une note à −40 dB, stéréo 48 kHz, ressort vers −12 dB.
        let rate = 48_000u32;
        let amp = 10f32.powf(-37.0 / 20.0);
        let frames = rate as usize * 5;
        let samples: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let x = amp * (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin();
                [x, x]
            })
            .collect();
        let source = rodio::buffer::SamplesBuffer::new(2, rate, samples.clone());
        let tuning = Arc::new(Tuning::default());
        let shown = Arc::new(AtomicU32::new(0));
        let leveled = Leveled::new(source, tuning.clone(), shown.clone());
        assert_eq!((leveled.channels(), leveled.sample_rate()), (2, rate));
        let out: Vec<f32> = leveled.collect();
        assert_eq!(out.len(), samples.len());
        let rms = |x: &[f32]| 10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).log10();
        let end = rms(&out[out.len() - 9600..]);
        assert!((end - LEVEL_TARGET_DB).abs() < 0.6, "{end}");
        assert!((f32::from_bits(shown.load(Ordering::Relaxed)) - 10f32.powf(28.0 / 20.0)).abs() < 2.0);
        // Le volume glisse : jamais de saut d'un échantillon à l'autre.
        let worst = out.windows(2).zip(samples.windows(2)).map(|(o, i)| (o[1] - o[0]).abs() - 40.0 * (i[1] - i[0]).abs()).fold(f32::MIN, f32::max);
        assert!(worst < 0.01, "{worst}");
    }

    #[test]
    fn ducking_can_be_turned_off_and_tuned() {
        let off = DuckParams { on_voice: false, ..DuckParams::default() };
        // `on_voice` est lu par le bus ; ici la courbe reste à 0 sans voix.
        let mut d = Ducker::default();
        assert!(run(&mut d, &off, 1.0, |_| false).iter().all(|v| *v == 0.0));
        let deep = DuckParams { depth_db: 20.0, attack_s: 0.2, ..DuckParams::default() };
        let mut d = Ducker::default();
        let g = run(&mut d, &deep, 0.5, |_| true);
        assert!((g[(0.2 / 0.005) as usize - 1] + 20.0).abs() < 0.01);
        let t = Tuning::new(deep);
        assert_eq!(t.params(), deep);
    }

    #[test]
    fn push_drops_whole_frames_when_full() {
        let buf = Mutex::new(VecDeque::new());
        push(&buf, &[0.0; 100], 64, 2);
        let len = buf.lock().unwrap().len();
        assert!(len <= 64 && len.is_multiple_of(2), "{len}");
    }
}
