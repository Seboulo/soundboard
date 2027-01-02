//! Moteur audio.
//!
//! Chaque son est joué deux fois en parallèle : dans le casque (pour que tu
//! l'entendes) et dans le câble virtuel (que Discord utilise comme micro).
//! Le vrai micro est aussi capté et renvoyé dans le câble virtuel, pour que
//! ta voix et les sons arrivent ensemble dans Discord.
//!
//! Les flux audio ne sont pas `Send` sur toutes les plateformes, donc tout
//! vit dans un thread dédié piloté par des messages.

use crate::LockExt;
use crate::config::Settings;
use crate::denoise::{self, MicFilters, MicLevel, MicMeter, MicProcessor, Recording};
use crate::dynamics::LookaheadLimiter;
use crate::resample::{self, Kernel, SincWindow};
use crate::sound_fx::{self, Rendered, RenderedSource, SoundFx};
use rodio::cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rodio::cpal::{self, SampleFormat};
use crate::decoder::AudioFile;
use crate::mixer::{Bus, Ducker, Voice};
use crate::ready;
use rodio::{OutputStream, Source};
use serde::Serialize;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Morceau du nom du périphérique de sortie de VB-Audio Virtual Cable.
pub const VB_CABLE_OUTPUT: &str = "CABLE Input";
/// Côté enregistrement du câble : ce que Discord prend comme micro.
pub const VB_CABLE_CAPTURE: &str = "CABLE Output";


type Reply = Sender<Result<(), String>>;
type PlayReply = Sender<Result<PlayOutcome, String>>;

/// Ce qu'il faut pour jouer un son (découpe et gain déjà calculés).
#[derive(Clone)]
pub struct PlayRequest {
    pub id: String,
    pub path: PathBuf,
    /// Gain de l'égalisation (volume ressenti commun).
    pub gain: f32,
    /// Curseur de volume du son (0–2), appliqué après le compresseur.
    pub volume: f32,
    /// Volume ressenti visé (LUFS) : le compresseur et le limiteur s'y calent.
    pub target_lufs: f32,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    /// Passages enlevés au milieu.
    pub cuts: Vec<crate::cuts::Cut>,
    /// Durée jouée, pour la barre de progression.
    pub duration_ms: Option<u64>,
    pub looping: bool,
    /// Pas coupé quand un autre son démarre (option « un nouveau son coupe les autres »).
    pub keep_playing: bool,
    /// Effets de l'éditeur.
    pub fx: SoundFx,
    /// Fondu de sortie à la fin du passage (ms) ; 0 : le petit anti-clic.
    pub end_fade_ms: u32,
    /// Musique de fond : plus bas, et baissée quand tu parles.
    pub background: bool,
}

/// Durée des fondus des sons en boucle.
const FADE: Duration = Duration::from_millis(400);
/// Fondu quand on coupe un son qui n'est pas en boucle (anti-clic).
const STOP_FADE: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PlayOutcome {
    Started,
    Stopped,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PlayingStatus {
    pub id: String,
    pub elapsed_ms: u64,
    pub duration_ms: Option<u64>,
    pub looping: bool,
}

/// Ce que le moteur signale à l'interface.
pub enum AudioEvent {
    /// Sons en cours (~10 fois par seconde pendant la lecture, puis une liste vide).
    Playing(Vec<PlayingStatus>),
    /// Niveau du micro, seulement quand l'indicateur est affiché.
    Mic(MicLevel),
    /// Niveau habituel de ta voix (dBFS), à garder pour le prochain
    /// lancement : envoyé quand il est connu, puis s'il bouge de 2 dB.
    /// Avec le nom du micro réellement ouvert (pas « par défaut »).
    Learned(Option<String>, f32),
    /// Windows avait coupé ce flux (veille, pilote redémarré…) : l'audio a
    /// été rouvert, avec ce résultat.
    Reopened(&'static str, Result<(), String>),
    /// Le partage d'une appli a changé d'état, ou son niveau (si demandé).
    Share(ShareStatus),
}

/// État de « Partager une appli », pour l'interface.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ShareStatus {
    pub active: bool,
    /// Nom affiché (Spotify) et programme (Spotify.exe).
    pub app: Option<String>,
    pub exe: Option<String>,
    /// "off", "live" (en direct), "waiting" (appli fermée, on attend
    /// qu'elle revienne), "reconnecting" (Windows a coupé, on rouvre),
    /// "error".
    pub state: &'static str,
    pub message: Option<String>,
    /// Niveau envoyé dans le câble (0 à 1), depuis le dernier état.
    pub level: f32,
}

impl ShareStatus {
    fn off() -> Self {
        Self { active: false, app: None, exe: None, state: "off", message: None, level: 0.0 }
    }
}

/// Identifiant réservé à la pré-écoute dans l'éditeur (casque uniquement).
pub const PREVIEW_ID: &str = "__preview";

enum Command {
    /// Erreur inattendue pendant une commande (tests).
    #[cfg(test)]
    Crash,
    Configure(Box<Settings>, Reply),
    /// Joue le son, ou l'arrête s'il est déjà en cours.
    Toggle(PlayRequest, Option<PlayReply>),
    Preview(PlayRequest, Reply),
    StopAll,
    Stop(String),
    /// Coupe (vrai) ou remet (faux) un son dans le casque seulement : ce qui
    /// part dans Discord continue.
    MuteMonitor(String, bool),
    /// Arrête un son en douceur (✕ de la barre « En cours »).
    FadeStop(String),
    /// Nouveau volume d'un son, appliqué tout de suite s'il joue.
    SoundVolume(String, f32),
    /// Nouveau volume des sons dans Discord (barre de lecture), appliqué
    /// aussi aux sons en cours, sans rouvrir l'audio.
    DiscordVolume(f32),
    StopPreview,
    SetMicMuted(bool),
    /// Bip de censure : vrai à l'appui de la touche, faux au relâchement.
    Bleep(bool),
    /// Bip test de l'assistant : deux notes dans Discord et le casque.
    TestChime(Reply),
    /// Fait entendre dans le casque ce qui sort du câble (ce que Discord reçoit).
    ListenCable(bool, Reply),
    /// Fait entendre ta voix traitée (antibruit, porte, volume) dans le casque.
    HearMyself(bool, Reply),
    /// Démarre (vrai) ou arrête (faux) l'enregistrement d'un son au micro ;
    /// l'arrêt renvoie ta voix traitée (mono 48 kHz).
    MicRecord(bool, Sender<Result<Vec<f32>, String>>),
    /// Donne accès à l'enregistrement du micro (test de voix).
    RecordSlot(Sender<Result<Arc<Mutex<RecordSlot>>, String>>),
    /// Sons à préparer en mémoire en tâche de fond (raccourcis, favoris).
    Prepare(Vec<PlayRequest>),
    /// Mesure le délai entre un son lancé et son retour par CABLE Output.
    MeasureDelay(Sender<Result<Vec<f32>, String>>),
    ShareStart(String, Option<u32>, Sender<Result<ShareStatus, String>>),
    ShareStop,
    ShareVolume(f32),
    ShareTune(crate::appshare::DuckParams),
    ShareStatus(Sender<ShareStatus>),
}

/// Échange entre le moteur et le fil du micro pour le test de voix.
#[derive(Default)]
pub enum RecordSlot {
    #[default]
    Idle,
    /// Enregistrer tant d'échantillons (48 kHz).
    Wanted(usize),
    Running,
    Done(Recording),
}

#[derive(Clone)]
pub struct AudioHandle {
    tx: Sender<Command>,
    meter_on: Arc<AtomicBool>,
    share_meter_on: Arc<AtomicBool>,
}

impl AudioHandle {
    pub fn spawn(on_event: impl Fn(AudioEvent) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let meter_on = Arc::new(AtomicBool::new(false));
        let share_meter_on = Arc::new(AtomicBool::new(false));
        let (flag, share_flag) = (meter_on.clone(), share_meter_on.clone());
        thread::Builder::new()
            .name("audio".into())
            .spawn(move || run(rx, flag, share_flag, on_event))
            .expect("impossible de démarrer le thread audio");
        Self { tx, meter_on, share_meter_on }
    }

    /// Partage le son de l'appli `exe` (processus `pid` si encore valable)
    /// dans le câble.
    pub fn share_start(&self, exe: String, pid: Option<u32>) -> Result<ShareStatus, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::ShareStart(exe, pid, reply))?;
        wait(rx)
    }

    /// Coupe le partage tout de suite (au bloc suivant, 5 ms).
    pub fn share_stop(&self) {
        let _ = self.send(Command::ShareStop);
    }

    pub fn share_volume(&self, volume: f32) {
        let _ = self.send(Command::ShareVolume(volume));
    }

    pub fn share_tune(&self, params: crate::appshare::DuckParams) {
        let _ = self.send(Command::ShareTune(params));
    }

    pub fn share_status(&self) -> ShareStatus {
        let (reply, rx) = mpsc::channel();
        if self.send(Command::ShareStatus(reply)).is_err() {
            return ShareStatus::off();
        }
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| ShareStatus::off())
    }

    /// Envoyer le niveau du partage toutes les 100 ms (fenêtre ouverte).
    pub fn set_share_meter(&self, on: bool) {
        self.share_meter_on.store(on, Ordering::Relaxed);
    }

    /// Coupe ou rallume le micro ; les sons passent toujours.
    pub fn set_mic_muted(&self, muted: bool) {
        let _ = self.send(Command::SetMicMuted(muted));
    }

    /// Bip de censure : ta voix est remplacée par un bip jusqu'à `bleep(false)`.
    pub fn bleep(&self, on: bool) {
        let _ = self.send(Command::Bleep(on));
    }

    /// Bip test : tes potes l'entendent dans Discord si tout est bien réglé.
    pub fn test_chime(&self) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::TestChime(reply))?;
        wait(rx)
    }

    /// Active l'envoi du niveau du micro (indicateur des réglages).
    pub fn set_meter(&self, on: bool) {
        self.meter_on.store(on, Ordering::Relaxed);
    }

    pub fn configure(&self, settings: Settings) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::Configure(Box::new(settings), reply))?;
        wait(rx)
    }

    pub fn toggle(&self, req: PlayRequest) -> Result<PlayOutcome, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::Toggle(req, Some(reply)))?;
        wait(rx)
    }

    /// Variante sans attente, utilisée par les raccourcis globaux.
    pub fn toggle_detached(&self, req: PlayRequest) {
        let _ = self.send(Command::Toggle(req, None));
    }

    pub fn preview(&self, req: PlayRequest) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::Preview(req, reply))?;
        wait(rx)
    }

    pub fn stop_all(&self) {
        let _ = self.send(Command::StopAll);
    }

    /// Arrête un son tout de suite (sans fondu).
    pub fn stop(&self, id: &str) {
        let _ = self.send(Command::Stop(id.to_string()));
    }

    /// Coupe ou remet le son `id` dans ton casque seulement ; Discord (le
    /// câble) continue de le recevoir.
    pub fn mute_monitor(&self, id: &str, muted: bool) {
        let _ = self.send(Command::MuteMonitor(id.to_string(), muted));
    }

    /// Arrête un son en douceur, comme un second clic sur sa tuile.
    pub fn fade_stop(&self, id: &str) {
        let _ = self.send(Command::FadeStop(id.to_string()));
    }

    /// Change le volume (0–2) d'un son en cours, sans le relancer.
    pub fn sound_volume(&self, id: &str, volume: f32) {
        let _ = self.send(Command::SoundVolume(id.to_string(), volume));
    }

    pub fn discord_volume(&self, volume: f32) {
        let _ = self.send(Command::DiscordVolume(volume));
    }

    pub fn listen_cable(&self, on: bool) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::ListenCable(on, reply))?;
        wait(rx)
    }

    pub fn hear_myself(&self, on: bool) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::HearMyself(on, reply))?;
        wait(rx)
    }

    /// Enregistre `seconds` secondes du micro, brut et traité. Bloquant.
    pub fn record_voice(&self, seconds: usize) -> Result<Recording, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::RecordSlot(reply))?;
        let slot = wait(rx)?;
        *slot.lock().map_err(|e| e.to_string())? = RecordSlot::Wanted(seconds * denoise::RATE as usize);
        let deadline = Instant::now() + Duration::from_secs(seconds as u64 + 5);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
            let mut slot = slot.lock().map_err(|e| e.to_string())?;
            if let RecordSlot::Done(_) = &*slot {
                if let RecordSlot::Done(r) = std::mem::take(&mut *slot) {
                    return Ok(r);
                }
            }
        }
        *slot.lock().map_err(|e| e.to_string())? = RecordSlot::Idle;
        Err("le micro n'a rien envoyé : vérifie qu'il est branché et choisi dans les réglages".into())
    }

    pub fn stop_preview(&self) {
        let _ = self.send(Command::StopPreview);
    }

    /// Délais mesurés (ms) entre un son lancé et son arrivée de l'autre côté
    /// du câble, là où Discord le prend (quelques secondes).
    pub fn measure_delay(&self) -> Result<Vec<f32>, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::MeasureDelay(reply))?;
        wait(rx)
    }

    /// Prépare ces sons en mémoire, en tâche de fond : le premier appui sur
    /// leur raccourci part aussi vite que les suivants, effets compris.
    pub fn prepare(&self, sounds: Vec<PlayRequest>) {
        let _ = self.send(Command::Prepare(sounds));
    }

    /// Enregistrer un son au micro : `true` démarre, `false` arrête et
    /// renvoie la voix enregistrée.
    pub fn mic_record(&self, start: bool) -> Result<Vec<f32>, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Command::MicRecord(start, reply))?;
        wait(rx)
    }

    fn send(&self, cmd: Command) -> Result<(), String> {
        self.tx
            .send(cmd)
            .map_err(|_| "le moteur audio s'est arrêté".to_string())
    }
}

fn wait<T>(rx: Receiver<Result<T, String>>) -> Result<T, String> {
    rx.recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| Err("le moteur audio ne répond pas".into()))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceList {
    pub outputs: Vec<String>,
    pub inputs: Vec<String>,
    pub default_output: Option<String>,
    pub default_input: Option<String>,
    /// Nom de la sortie VB-Cable si elle est installée.
    pub vb_cable: Option<String>,
}

/// Liste des casques et micros, relue toutes les 3 s par `watch_devices`.
///
/// Sous Windows, on lit seulement les noms (propriétés du périphérique) :
/// `cpal::Host::output_devices()` ouvre au contraire un client audio sur
/// chaque périphérique et teste une soixantaine de formats, ce qui passe par
/// audiodg.exe. Fait toutes les 3 s pendant des jours, ça faisait gonfler
/// audiodg de millions de handles et ramer tout Windows.
#[cfg(windows)]
pub fn list_devices() -> DeviceList {
    win_devices::list().unwrap_or_else(|_| cpal_devices())
}

#[cfg(not(windows))]
pub fn list_devices() -> DeviceList {
    cpal_devices()
}

/// Liste par cpal : sûre, mais lourde sous Windows (voir `list_devices`).
fn cpal_devices() -> DeviceList {
    let host = cpal::default_host();
    let names = |it: Option<Vec<cpal::Device>>| -> Vec<String> {
        it.unwrap_or_default()
            .iter()
            .filter_map(|d| d.name().ok())
            .collect()
    };
    let outputs = names(host.output_devices().ok().map(|d| d.collect()));
    let inputs = names(host.input_devices().ok().map(|d| d.collect()));
    device_list(
        outputs,
        inputs,
        host.default_output_device().and_then(|d| d.name().ok()),
        host.default_input_device().and_then(|d| d.name().ok()),
    )
}

fn device_list(
    outputs: Vec<String>,
    inputs: Vec<String>,
    default_output: Option<String>,
    default_input: Option<String>,
) -> DeviceList {
    let vb_cable = outputs
        .iter()
        .find(|n| n.contains(VB_CABLE_OUTPUT))
        .cloned();
    DeviceList { outputs, inputs, default_output, default_input, vb_cable }
}

#[cfg(windows)]
mod win_devices {
    use super::{device_list, DeviceList};
    use wasapi::{Direction, DeviceEnumerator};

    thread_local! {
        // COM une fois par fil, en STA comme cpal (sur un fil déjà
        // initialisé autrement, l'appel échoue sans conséquence).
        static COM: () = {
            let _ = wasapi::initialize_sta();
        };
    }

    pub fn list() -> Result<DeviceList, wasapi::WasapiError> {
        COM.with(|_| {});
        let enumerator = DeviceEnumerator::new()?;
        let names = |dir: Direction| -> Result<Vec<String>, wasapi::WasapiError> {
            let collection = enumerator.get_device_collection(&dir)?;
            Ok((&collection)
                .into_iter()
                .filter_map(|d| d.ok()?.get_friendlyname().ok())
                .collect())
        };
        let default = |dir: Direction| {
            enumerator.get_default_device(&dir).ok()?.get_friendlyname().ok()
        };
        Ok(device_list(
            names(Direction::Render)?,
            names(Direction::Capture)?,
            default(Direction::Render),
            default(Direction::Capture),
        ))
    }
}

/// Fréquence et canaux d'un périphérique tels que Windows les règle.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct DeviceFormat {
    pub rate: u32,
    pub channels: u16,
}

pub fn output_format(name: Option<&str>) -> Option<DeviceFormat> {
    let c = find_output(name)?.default_output_config().ok()?;
    Some(DeviceFormat { rate: c.sample_rate().0, channels: c.channels() })
}

pub fn input_format(name: Option<&str>) -> Option<DeviceFormat> {
    let c = find_input(name)?.default_input_config().ok()?;
    Some(DeviceFormat { rate: c.sample_rate().0, channels: c.channels() })
}

/// Côté enregistrement du câble (« CABLE Output »).
pub fn cable_capture_format() -> Option<DeviceFormat> {
    let device = find_input_where(|n| n.contains(VB_CABLE_CAPTURE))?;
    let c = device.default_input_config().ok()?;
    Some(DeviceFormat { rate: c.sample_rate().0, channels: c.channels() })
}

fn find_output(name: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    match name {
        None => host.default_output_device(),
        // `devices()` plutôt que `output_devices()` : ce dernier sonde tous
        // les périphériques. Ici on ne teste que ceux qui portent ce nom.
        Some(name) => host
            .devices()
            .ok()?
            .filter(|d| d.name().is_ok_and(|n| n == name))
            .find(|d| d.default_output_config().is_ok()),
    }
}

/// Le niveau de voix retenu vaut-il pour le micro ouvert (`name`) ? Un
/// niveau gardé sans nom de micro (« par défaut », anciennes versions) ne
/// vaut plus : on ne sait pas de quel micro il vient.
fn learned_fits(learned: &crate::config::MicLearned, name: Option<&str>) -> bool {
    name.is_some() && learned.device.as_deref() == name && learned.speech_db >= denoise::LEARNED_MIN_DB
}

fn find_input(name: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    match name {
        // Le câble en micro par défaut (« Régler Discord pour moi ») : l'app
        // s'écouterait elle-même, elle prend un vrai micro.
        None => host
            .default_input_device()
            .filter(|d| !d.name().is_ok_and(|n| n.contains(VB_CABLE_CAPTURE)))
            .or_else(|| find_input_where(|n| !n.contains(VB_CABLE_CAPTURE))),
        Some(name) => find_input_where(|n| n == name),
    }
}

/// Premier micro dont le nom convient, sans sonder les autres (voir
/// `find_output`).
fn find_input_where(wanted: impl Fn(&str) -> bool) -> Option<cpal::Device> {
    cpal::default_host()
        .devices()
        .ok()?
        .filter(|d| d.name().is_ok_and(|n| wanted(&n)))
        .find(|d| d.default_input_config().is_ok())
}

struct Output {
    /// Gardé ouvert tant que la sortie sert (`None` : bus seul, pour les tests).
    _stream: Option<OutputStream>,
    /// Tous les sons de la sortie passent par ce bus (mélange + limiteur).
    bus: Bus,
}

impl Output {
    /// `keep_last` : garder les 30 dernières secondes (sortie vers Discord).
    fn open(device: &cpal::Device, keep_last: bool) -> Result<Self, String> {
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let tap = if keep_last { crate::replay::cable_ring(config.sample_rate().0) } else { None };
        let (bus, source) = Bus::with_tap(config.channels(), config.sample_rate().0, tap);
        let (stream, handle) =
            OutputStream::try_from_device_config(device, config).map_err(|e| e.to_string())?;
        handle.play_raw(source).map_err(|e| e.to_string())?;
        Ok(Self { _stream: Some(stream), bus })
    }

    /// Les sons sont convertis à la fréquence de la sortie avant le bus.
    fn rate(&self) -> u32 {
        self.bus.rate()
    }
}

struct Playing {
    id: String,
    voices: Vec<Voice>,
    /// Voix du casque (pas celle du câble), pour la couper seule.
    monitor_voice: Option<usize>,
    /// Curseur du son au départ : le changer en cours de route joue sur le
    /// rapport entre les deux.
    volume: f32,
    /// Niveau du son par rapport au volume de sa sortie (musique de fond
    /// plus basse, curseur changé en cours de route).
    level: f32,
    /// Coupé dans le casque seulement.
    monitor_muted: bool,
    started: Instant,
    duration_ms: Option<u64>,
    looping: bool,
    keep_playing: bool,
    background: bool,
    /// Volume visé par les fondus (bits d'un f32), partagé avec les sources.
    fade_target: Option<Arc<AtomicU32>>,
    /// Durée du fondu d'arrêt.
    fade: Duration,
    /// Arrêt en fondu en cours depuis cet instant.
    stopping: Option<Instant>,
    /// Son en boucle (musique de fond…) : relancé si l'audio est rouvert.
    request: Option<PlayRequest>,
}

impl Playing {
    /// Remet chaque voix au volume voulu : celui de sa sortie × celui du son.
    fn apply_volumes(&self, settings: &Settings) {
        for (i, voice) in self.voices.iter().enumerate() {
            let out = match Some(i) == self.monitor_voice {
                true if self.monitor_muted => 0.0,
                true => settings.monitor_volume,
                false => settings.master_volume,
            };
            voice.set_volume(out * self.level);
        }
    }

    fn is_finished(&self) -> bool {
        self.voices.iter().all(Voice::is_done) || self.stopping.is_some_and(|t| t.elapsed() > self.fade + Duration::from_millis(50))
    }
}

#[derive(Default)]
struct Engine {
    settings: Settings,
    monitor: Option<Output>,
    virt: Option<Output>,
    mic_stream: Option<cpal::Stream>,
    /// Nom du micro ouvert (le vrai, même réglé sur « par défaut »).
    mic_name: Option<String>,
    mic_voice: Option<Voice>,
    mic_muted: bool,
    /// Bip de censure en cours : le drapeau arrête le bip (en fondu).
    bleep: Option<Arc<AtomicBool>>,
    meter: Arc<MicMeter>,
    playing: Vec<Playing>,
    /// Écoute du câble en cours : les sons ne passent plus directement par
    /// le casque, on entend seulement ce qui sort du câble.
    cable_stream: Option<cpal::Stream>,
    cable_voice: Option<Voice>,
    /// Copie de la voix traitée, remplie seulement quand le drapeau est levé.
    mic_tap: Option<(Arc<AtomicBool>, SampleBuffer)>,
    /// Ta voix renvoyée dans le casque (« M'écouter »).
    hear_voice: Option<Voice>,
    /// Test de voix, partagé avec le fil du micro.
    mic_record: Option<Arc<Mutex<RecordSlot>>>,
    /// Son enregistré au micro (Some pendant l'enregistrement).
    mic_take: Option<MicTake>,
    /// Sons courts et sons avec effets prêts en mémoire (voir `ready`).
    cache: ready::Cache,
    /// Sons à garder prêts (raccourcis, favoris), et leur préparation en
    /// cours : un nouveau numéro arrête la précédente.
    prepared: Vec<PlayRequest>,
    prepare_run: Arc<AtomicU64>,
    /// Le cache a été vidé (appli au repos) : à refaire au prochain son.
    prepare_again: bool,
    /// Dernier son joué ou arrêté (voir `FX_CACHE_IDLE`).
    last_activity: Option<Instant>,
    /// Trames captées par le micro : s'il n'avance plus, Windows l'a coupé.
    mic_ticks: Option<Arc<AtomicU64>>,
    health: Health,
    /// Les réglages sont arrivés : l'audio doit être ouvert.
    configured: bool,
    /// Casque, câble ou micro qui n'a pas voulu s'ouvrir.
    retry: Retry,
    /// Musiques de fond en attente d'une sortie qui s'ouvre.
    lost_loops: Vec<PlayRequest>,
    /// Sons dont les effets se calculent encore.
    rendering: Vec<Pending>,
    /// Effets tout juste calculés, pour le son qui part (trop longs pour le cache).
    just_rendered: Option<(ready::Key, Rendered)>,
    /// « Partager une appli » en cours (jamais au démarrage).
    share: Option<Share>,
    /// Réglages de sa baisse automatique, lus à chaud par le bus du câble.
    share_tuning: Arc<crate::appshare::Tuning>,
}

/// Réponse à donner une fois le son parti (ou abandonné).
type StartReply = Box<dyn FnOnce(Result<(), String>) + Send>;

/// Un son dont les effets se calculent encore.
struct Pending {
    req: PlayRequest,
    monitor_only: bool,
    reply: StartReply,
    rx: Receiver<Result<(ready::Key, Rendered), String>>,
}

/// On attend au plus ce temps les effets d'un son court.
const RENDER_WAIT: Duration = Duration::from_millis(40);

/// Le partage du son d'une appli : sa voie « Musique » sur le bus du câble
/// et la capture qui la remplit.
struct Share {
    exe: String,
    name: String,
    pid: Option<u32>,
    voice: Option<Voice>,
    capture: Option<crate::appshare::Capture>,
    state: &'static str,
    message: Option<String>,
    /// Prochain essai pour retrouver l'appli ou rouvrir la capture.
    retry_at: Instant,
    wait: Duration,
    level: f32,
    /// Volume posé par le niveau automatique (pour la jauge).
    auto_gain: Arc<AtomicU32>,
    /// Dernière ouverture réussie de la capture.
    opened_at: Instant,
}

/// Le son capté attend au plus 200 ms (gros à-coup seulement).
const SHARE_MAX: Duration = Duration::from_millis(200);
/// L'appli fermée est cherchée toutes les 2 s ; une capture coupée par
/// Windows est rouverte au plus toutes les 5 s, puis de moins en moins.
const SHARE_LOOK_EVERY: Duration = Duration::from_secs(2);

/// Un flux qui n'avance plus depuis ce temps a été coupé par Windows.
const STALL: Duration = Duration::from_secs(2);
/// Entre deux réouvertures ratées, on attend de plus en plus (au plus 1 min).
const REOPEN_FIRST_WAIT: Duration = Duration::from_secs(5);
const REOPEN_MAX_WAIT: Duration = Duration::from_secs(60);
/// Noms des flux surveillés, dans l'ordre de `Engine::counters`.
const STREAMS: [&str; 3] = ["casque", "câble", "micro"];

/// Surveille que le casque, le câble et le micro avancent encore.
///
/// Quand Windows coupe un flux (sortie de veille, pilote USB qui redémarre,
/// casque qui revient sous le même nom), cpal le signale seulement dans la
/// console puis arrête le flux pour de bon : sans ça, plus aucun son ni
/// voix n'arrivait dans Discord jusqu'au redémarrage de l'appli.
#[derive(Default)]
struct Health {
    /// Dernière valeur vue de chaque compteur, et depuis quand.
    seen: [Option<(u64, Instant)>; 3],
    /// Pas de nouvelle réouverture avant cet instant.
    next_try: Option<Instant>,
    wait: Duration,
    /// Dernière fois qu'un flux était arrêté.
    last_stall: Option<Instant>,
}

impl Health {
    /// Le premier flux arrêté depuis `STALL`, s'il y en a un.
    fn check(&mut self, counters: [Option<u64>; 3], now: Instant) -> Option<usize> {
        let mut stalled = None;
        for (i, counter) in counters.into_iter().enumerate() {
            let slot = &mut self.seen[i];
            match (counter, slot.as_mut()) {
                (None, _) => *slot = None,
                (Some(v), None) => *slot = Some((v, now)),
                (Some(v), Some((last, since))) => {
                    if v != *last {
                        (*last, *since) = (v, now);
                    } else if now.duration_since(*since) >= STALL && stalled.is_none() {
                        stalled = Some(i);
                    }
                }
            }
        }
        match stalled {
            Some(_) => self.last_stall = Some(now),
            // Une minute sans souci : la prochaine coupure est réparée aussitôt.
            None if self.last_stall.is_some_and(|t| now.duration_since(t) > REOPEN_MAX_WAIT) => {
                self.wait = Duration::ZERO;
                self.next_try = None;
                self.last_stall = None;
            }
            None => {}
        }
        stalled
    }

    /// Vrai si on peut rouvrir maintenant ; la fois suivante attendra plus.
    fn may_reopen(&mut self, now: Instant) -> bool {
        if self.next_try.is_some_and(|t| now < t) {
            return false;
        }
        self.wait = if self.wait.is_zero() { REOPEN_FIRST_WAIT } else { (self.wait * 2).min(REOPEN_MAX_WAIT) };
        self.next_try = Some(now + self.wait);
        true
    }

    /// Les flux viennent d'être rouverts : on repart de zéro pour chacun.
    fn reset_streams(&mut self) {
        self.seen = Default::default();
    }
}

/// Nouveaux essais pour un flux qui n'a pas voulu s'ouvrir.
///
/// Juste après une veille, le pilote n'est pas toujours prêt : le casque ou
/// le câble est là mais refuse de s'ouvrir. Sans nouvel essai, le son ne
/// revenait qu'en redémarrant l'appli (ou en rebranchant le casque).
#[derive(Default)]
struct Retry {
    at: Option<Instant>,
    wait: Duration,
}

impl Retry {
    /// Vrai quand il faut réessayer : au bout de 5 s, puis de moins en moins
    /// souvent (au plus toutes les minutes) tant qu'il manque un flux.
    fn due(&mut self, missing: bool, now: Instant) -> bool {
        if !missing {
            *self = Self::default();
            return false;
        }
        match self.at {
            Some(t) if now < t => return false,
            Some(_) => self.wait = (self.wait * 2).min(REOPEN_MAX_WAIT),
            None => self.wait = REOPEN_FIRST_WAIT,
        }
        let due = self.at.is_some();
        self.at = Some(now + self.wait);
        due
    }
}

/// Voix enregistrée pour en faire un son, partagée avec le fil du micro.
type MicTake = Arc<Mutex<Option<Vec<f32>>>>;
/// Une minute au plus.
const MIC_TAKE_MAX: usize = 60 * denoise::RATE as usize;

/// Sans aucun son pendant 10 min (appli laissée près de l'horloge), les sons
/// avec effets gardés en mémoire (jusqu'à 64 Mo) sont rendus à Windows. Le
/// prochain se recalcule, comme la première fois.
const FX_CACHE_IDLE: Duration = Duration::from_secs(600);

fn run(rx: Receiver<Command>, meter_on: Arc<AtomicBool>, share_meter_on: Arc<AtomicBool>, on_event: impl Fn(AudioEvent)) {
    let mut engine = Engine::default();
    let mut last_share = ShareStatus::off();
    let mut last_status: Vec<PlayingStatus> = Vec::new();
    let mut last_learned: Option<f32> = None;
    let mut ticks = 0u32;
    loop {
        let pause = if engine.rendering.is_empty() { 100 } else { 10 };
        match rx.recv_timeout(Duration::from_millis(pause)) {
            // Une erreur inattendue (fichier abîmé, pilote capricieux) ne doit
            // pas couper tout le son jusqu'au redémarrage de l'appli.
            Ok(cmd) => {
                if crate::survive(|| engine.handle(cmd)).is_none() {
                    crate::journal::write("Audio : erreur inattendue pendant une commande, le moteur continue");
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if !engine.rendering.is_empty() {
            let _ = crate::survive(|| engine.start_ready());
        }
        engine.playing.retain(|p| {
            let done = p.is_finished();
            if done {
                p.voices.iter().for_each(Voice::stop);
            }
            !done
        });
        let status = engine.status();
        if !(status.is_empty() && last_status.is_empty()) {
            on_event(AudioEvent::Playing(status.clone()));
        }
        if !status.is_empty() {
            engine.last_activity = Some(Instant::now());
        } else if !engine.cache.is_empty() && engine.last_activity.is_none_or(|t| t.elapsed() > FX_CACHE_IDLE) {
            engine.cache.clear();
            engine.prepare_again = true;
        }
        last_status = status;
        if meter_on.load(Ordering::Relaxed) && engine.mic_stream.is_some() {
            on_event(AudioEvent::Mic(engine.meter.read()));
        }
        // Toutes les 10 s environ.
        ticks = ticks.wrapping_add(1);
        if ticks.is_multiple_of(100) && engine.mic_stream.is_some() {
            match engine.meter.learned_db() {
                Some(db) if last_learned.is_none_or(|last| (db - last).abs() >= 2.0) => {
                    last_learned = Some(db);
                    on_event(AudioEvent::Learned(engine.mic_name.clone(), db));
                }
                Some(_) => {}
                // Micro rouvert : la prochaine mesure sera envoyée.
                None => last_learned = None,
            }
        }
        let now = Instant::now();
        engine.share_tick(now);
        let share = engine.share_status();
        let changed = (share.state, &share.app, &share.message) != (last_share.state, &last_share.app, &last_share.message);
        if changed || (share.active && share_meter_on.load(Ordering::Relaxed)) {
            on_event(AudioEvent::Share(share.clone()));
        }
        last_share = share;
        if let Some(which) = engine.health.check(engine.counters(), now) {
            if engine.health.may_reopen(now) {
                let result = engine.reopen();
                on_event(AudioEvent::Reopened(STREAMS[which], result));
            }
        } else if engine.retry.due(engine.missing().iter().any(|m| *m), now) {
            if let Some((which, result)) = engine.reopen_missing() {
                on_event(AudioEvent::Reopened(STREAMS[which], result));
            }
        }
    }
}

impl Engine {
    /// Compteurs du casque, du câble et du micro (`None` : pas ouvert).
    fn counters(&self) -> [Option<u64>; 3] {
        [
            self.monitor.as_ref().map(|o| o.bus.ticks()),
            self.virt.as_ref().map(|o| o.bus.ticks()),
            self.mic_ticks.as_ref().map(|t| t.load(Ordering::Relaxed)),
        ]
    }

    /// Rouvre tout l'audio avec les mêmes réglages, comme quand on rebranche
    /// un casque ; les sons en boucle (musique de fond…) repartent.
    fn reopen(&mut self) -> Result<(), String> {
        let loops = self.take_loops();
        let settings = self.settings.clone();
        let result = self.configure(settings);
        self.restart(loops);
        result
    }

    /// Les sons en boucle en cours, et ceux qui attendent une sortie.
    fn take_loops(&mut self) -> Vec<PlayRequest> {
        let mut loops = std::mem::take(&mut self.lost_loops);
        loops.extend(self.playing.iter().filter(|p| p.stopping.is_none()).filter_map(|p| p.request.clone()));
        loops
    }

    /// Relance ces sons ; ceux qui n'ont aucune sortie attendent la prochaine.
    fn restart(&mut self, loops: Vec<PlayRequest>) {
        for req in loops {
            if self.monitor.is_none() && self.virt.is_none() {
                self.lost_loops.push(req);
            } else {
                let _ = self.start(req, false);
            }
        }
    }

    /// Ce qui devrait être ouvert et ne l'est pas (voir `STREAMS`).
    fn missing(&self) -> [bool; 3] {
        let cable = self.settings.virtual_device.is_some();
        [
            self.configured && self.monitor.is_none(),
            self.configured && cable && self.virt.is_none(),
            self.configured && self.settings.mic_enabled && self.virt.is_some() && self.mic_stream.is_none(),
        ]
    }

    /// Essaie d'ouvrir seulement ce qui manque, sans couper ce qui marche.
    /// `None` : rien de neuf. Sinon, ce qui est revenu et ce qui manque encore.
    fn reopen_missing(&mut self) -> Option<(usize, Result<(), String>)> {
        let before = self.missing();
        let mut errors = Vec::new();
        if before[0] {
            self.open_monitor(&mut errors);
        }
        if before[1] {
            self.open_cable(&mut errors);
        }
        if self.missing()[2] {
            self.open_mic(&mut errors);
        }
        let after = self.missing();
        let which = (0..3).find(|&i| before[i] && !after[i])?;
        self.health.reset_streams();
        if which < 2 {
            // Une musique de fond repart sur toutes les sorties.
            let loops = self.take_loops();
            for p in self.playing.iter().filter(|p| p.request.is_some()) {
                p.voices.iter().for_each(Voice::stop);
            }
            self.playing.retain(|p| p.request.is_none());
            self.restart(loops);
        }
        Some((which, if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }))
    }

    fn open_monitor(&mut self, errors: &mut Vec<String>) {
        match find_output(self.settings.monitor_device.as_deref()) {
            Some(dev) => match Output::open(&dev, false) {
                Ok(o) => self.monitor = Some(o),
                Err(e) => errors.push(format!("le casque ne s'ouvre pas ({e}).")),
            },
            None => errors.push("casque introuvable : il est peut-être débranché. Rebranche-le, le son reprendra tout seul.".into()),
        }
    }

    fn open_cable(&mut self, errors: &mut Vec<String>) {
        // Sans câble virtuel choisi, on ne joue que dans le casque : jouer deux
        // fois sur la sortie par défaut doublerait le son.
        let Some(name) = self.settings.virtual_device.clone() else { return };
        match find_output(Some(&name)) {
            Some(dev) => match Output::open(&dev, true) {
                Ok(o) => self.virt = Some(o),
                Err(e) => errors.push(format!("le câble virtuel ne s'ouvre pas ({e}).")),
            },
            None => errors.push(format!("câble virtuel « {name} » introuvable : Discord n'entend plus les sons. Réinstalle VB-Cable ou choisis un autre câble.")),
        }
    }

    fn open_mic(&mut self, errors: &mut Vec<String>) {
        if self.settings.mic_enabled && self.virt.is_some() {
            if let Err(e) = self.start_mic() {
                errors.push(format!("micro : {e}. Rebranche-le ou choisis-en un autre, ta voix reprendra toute seule."));
            }
        }
    }

    fn configure(&mut self, settings: Settings) -> Result<(), String> {
        // Le câble va être rouvert (peut-être à une autre fréquence) : la
        // voie « Musique » repart dessus à la fin.
        let share = self.share.take().map(|mut s| {
            if let Some(v) = s.voice.take() {
                v.stop();
            }
            s.capture = None;
            s
        });
        self.stop_all();
        self.stop_cable();
        self.stop_hearing();
        self.mic_tap = None;
        self.mic_record = None;
        self.mic_take = None;
        if let Some(v) = self.mic_voice.take() {
            v.stop();
        }
        self.mic_stream = None;
        self.mic_ticks = None;
        self.monitor = None;
        self.virt = None;
        self.health.reset_streams();
        self.settings = settings;

        let mut errors = Vec::new();

        self.open_monitor(&mut errors);
        self.open_cable(&mut errors);
        self.open_mic(&mut errors);
        self.configured = true;
        self.retry = Retry::default();

        self.share_tuning.set(share_params(&self.settings));
        if let Some(mut s) = share {
            s.retry_at = Instant::now();
            s.wait = Duration::ZERO;
            if self.virt.is_none() {
                // Repris tout seul quand le câble revient (audio rouvert).
                s.state = "error";
                s.message = Some("Câble virtuel introuvable : la musique ne part plus dans Discord".into());
            }
            self.share = Some(s);
            self.share_tick(Instant::now());
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    fn stop_cable(&mut self) {
        if let Some(v) = self.cable_voice.take() {
            v.stop();
        }
        self.cable_stream = None;
    }

    fn stop_hearing(&mut self) {
        if let Some(v) = self.hear_voice.take() {
            v.stop();
        }
        if let Some((flag, _)) = &self.mic_tap {
            flag.store(false, Ordering::Relaxed);
        }
    }

    /// Volume de ta voix (coupée par le raccourci ou le bip = silence).
    fn mic_level(&self) -> f32 {
        let level = if self.mic_muted || self.bleep.is_some() { 0.0 } else { self.settings.mic_volume };
        // Voix coupée : personne ne l'entend, la musique de fond n'a pas à baisser.
        MIC_SILENT.store(level <= 0.0, Ordering::Relaxed);
        level
    }

    fn apply_mic_level(&self) {
        for voice in [&self.mic_voice, &self.hear_voice].into_iter().flatten() {
            voice.set_volume(self.mic_level());
        }
    }

    /// Bip de censure : dans Discord (et un peu dans le casque), à la place
    /// de ta voix tant que la touche est tenue.
    fn bleep(&mut self, on: bool) {
        if !on {
            if let Some(release) = self.bleep.take() {
                release.store(true, Ordering::Relaxed);
                self.apply_mic_level();
            }
            return;
        }
        if self.bleep.is_some() {
            return;
        }
        let release = Arc::new(AtomicBool::new(false));
        let targets = [
            (&self.virt, BLEEP_LEVEL * self.settings.master_volume.max(0.3)),
            (&self.monitor, BLEEP_LEVEL * 0.5 * self.settings.monitor_volume),
        ];
        let mut any = false;
        for (output, volume) in targets {
            if let Some(output) = output {
                output.bus.add(Box::new(Beep::new(output.rate(), release.clone())), volume);
                any = true;
            }
        }
        if any {
            self.bleep = Some(release);
            self.apply_mic_level();
        }
    }

    /// Bip test : par-dessus ta voix (sans la couper), assez fort pour être
    /// repéré dans un salon.
    fn test_chime(&mut self) -> Result<(), String> {
        let virt = self.virt.as_ref().ok_or("pas de sortie vers Discord : choisis « CABLE Input » dans les réglages")?;
        virt.bus.add(Box::new(Chime::new(virt.rate())), BLEEP_LEVEL * self.settings.master_volume.max(0.3));
        if let Some(monitor) = &self.monitor {
            monitor.bus.add(Box::new(Chime::new(monitor.rate())), BLEEP_LEVEL * 0.5 * self.settings.monitor_volume);
        }
        Ok(())
    }

    fn hear_myself(&mut self, on: bool) -> Result<(), String> {
        self.stop_hearing();
        if !on {
            return Ok(());
        }
        let monitor = self.monitor.as_ref().ok_or("casque introuvable")?;
        let (flag, tap) = self
            .mic_tap
            .as_ref()
            .ok_or("ta voix n'est pas envoyée : active « Envoyer ma voix dans Discord » et choisis le câble")?;
        // Écouter le câble ferait entendre ta voix deux fois.
        self.cable_voice.take().inspect(Voice::stop);
        self.cable_stream = None;
        if let Ok(mut buf) = tap.lock() {
            buf.clear();
        }
        flag.store(true, Ordering::Relaxed);
        let source = MicSource::new(tap.clone(), 1, denoise::RATE);
        let voice = monitor
            .bus
            .add(Box::new(Resample::new(source, monitor.rate())), self.mic_level());
        self.hear_voice = Some(voice);
        Ok(())
    }

    fn listen_cable(&mut self, on: bool) -> Result<(), String> {
        self.stop_cable();
        self.stop_hearing();
        if !on {
            return Ok(());
        }
        let monitor = self.monitor.as_ref().ok_or("casque introuvable")?;
        let device = find_input_where(|n| n.contains(VB_CABLE_CAPTURE))
            .ok_or("« CABLE Output » introuvable : VB-Cable est-il installé ?")?;
        let supported = device.default_input_config().map_err(|e| e.to_string())?;
        let channels = supported.channels();
        let rate = supported.sample_rate().0;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let max_len = (rate as usize * channels as usize) / 5;
        let buffer = Arc::new(Mutex::new(VecDeque::with_capacity(max_len * 2)));
        let filter: CaptureFilter = Box::new(|samples| samples.collect());
        let stream = open_capture(&device, &config, format, buffer.clone(), max_len, filter)?;
        stream.play().map_err(|e| e.to_string())?;
        let source = MicSource::new(buffer, channels, rate);
        let voice = monitor
            .bus
            .add(Box::new(Resample::new(source, monitor.rate())), self.settings.monitor_volume);
        self.cable_stream = Some(stream);
        self.cable_voice = Some(voice);
        Ok(())
    }

    fn start_mic(&mut self) -> Result<(), String> {
        let virt = self.virt.as_ref().ok_or("pas de câble virtuel")?;
        let device = find_input(self.settings.mic_device.as_deref()).ok_or("introuvable")?;
        if device.name().is_ok_and(|n| n.contains(VB_CABLE_CAPTURE)) {
            // Le câble renverrait dans lui-même : larsen garanti.
            return Err("le micro choisi est le câble virtuel, choisis ton vrai micro".into());
        }
        let supported = device.default_input_config().map_err(|e| e.to_string())?;
        let channels = supported.channels();
        let sample_rate = supported.sample_rate().0;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        // Le vrai nom du micro ouvert : avec « micro par défaut de Windows »,
        // le niveau retenu ne doit pas servir à un autre micro si le micro
        // par défaut a changé entre-temps.
        self.mic_name = device.name().ok();
        let filters = MicFilters {
            denoise: self.settings.noise_suppression,
            strong: self.settings.strong_denoise,
            gate: self.settings.voice_gate,
            gate_auto: self.settings.gate_auto,
            gate_threshold: self.settings.gate_threshold.clamp(0.0, 1.0),
            level: self.settings.voice_leveler,
            eq: self.settings.voice_eq,
            calibration: self.settings.mic_calibration,
            far_voices: self.settings.far_voices,
            learned_db: self
                .settings
                .mic_learned
                .as_ref()
                .filter(|l| learned_fits(l, self.mic_name.as_deref()))
                .map(|l| l.speech_db.min(-1.0)),
        };
        self.meter.forget();

        // Le micro sort du filtre en mono 48 kHz. 200 ms de marge au plus :
        // la lecture rattrape en douceur la dérive des horloges (voir
        // `MicSource`), ce plafond ne sert qu'en cas de gros à-coup.
        let max_len = denoise::RATE as usize / 5;
        let buffer = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(max_len * 2)));
        let mut processor =
            MicProcessor::new(channels, sample_rate, filters, self.settings.voice_effect, self.meter.clone());

        // Le nettoyage (IA comprise) tourne dans son propre fil : le fil du
        // micro ne fait que copier, il ne prend jamais de retard (un retard
        // là fait perdre des bouts de son au pilote = micro-coupures).
        let (raw_tx, raw_rx) = mpsc::sync_channel::<Vec<f32>>(64);
        let out = buffer.clone();
        let tap_on = Arc::new(AtomicBool::new(false));
        let tap = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(max_len * 2)));
        let (tap_on2, tap2) = (tap_on.clone(), tap.clone());
        let ticks = Arc::new(AtomicU64::new(0));
        let ticks2 = ticks.clone();
        let record = Arc::new(Mutex::new(RecordSlot::Idle));
        let record2 = record.clone();
        let take: MicTake = Arc::new(Mutex::new(None));
        let take2 = take.clone();
        thread::Builder::new()
            .name("micro".into())
            .spawn(move || {
                raise_thread_priority();
                // Les musiques de fond baissent quand tu parles (pas quand
                // ta voix est coupée : personne ne l'entend).
                let mut music_duck = Ducker::default();
                let mut silence = Vec::new();
                // S'arrête tout seul quand le micro est fermé (raw_tx lâché).
                while let Ok(chunk) = raw_rx.recv() {
                    // Compté ici : si ce fil s'arrête, le micro est rouvert.
                    ticks2.fetch_add(1, Ordering::Relaxed);
                    let mut cleaned = Vec::with_capacity(chunk.len());
                    processor.process(chunk.into_iter(), &mut cleaned);
                    let heard = if MIC_SILENT.load(Ordering::Relaxed) {
                        silence.resize(cleaned.len(), 0.0);
                        &silence
                    } else {
                        &cleaned
                    };
                    let g = music_duck.feed(heard, denoise::RATE, crate::mixer::BACKGROUND_UNDER_VOICE);
                    crate::mixer::VOICE_DUCK.store(g.to_bits(), Ordering::Relaxed);
                    // Voie « Musique » d'une appli partagée : elle baisse
                    // quand ta voix passe (même seuil, ~-42 dBFS).
                    crate::mixer::VOICE_ACTIVE.store(voice_present(heard), Ordering::Relaxed);
                    // Mot magique : la voix telle que Discord l'entend
                    // (rien quand ton micro est coupé).
                    crate::magic::feed(heard);
                    if tap_on2.load(Ordering::Relaxed) {
                        push(&tap2, cleaned.clone(), max_len);
                    }
                    if let Ok(mut t) = take2.lock() {
                        if let Some(v) = t.as_mut() {
                            let room = MIC_TAKE_MAX.saturating_sub(v.len());
                            v.extend_from_slice(&cleaned[..room.min(cleaned.len())]);
                        }
                    }
                    push(&out, cleaned, max_len);
                    if let Ok(mut slot) = record2.try_lock() {
                        match &*slot {
                            RecordSlot::Wanted(n) => {
                                processor.start_recording(*n);
                                *slot = RecordSlot::Running;
                            }
                            RecordSlot::Running => {
                                if let Some(r) = processor.take_recording() {
                                    *slot = RecordSlot::Done(r);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                crate::mixer::VOICE_DUCK.store(1.0f32.to_bits(), Ordering::Relaxed);
                crate::mixer::VOICE_ACTIVE.store(false, Ordering::Relaxed);
            })
            .map_err(|e| e.to_string())?;
        let filter: CaptureFilter = Box::new(move |samples| {
            if raw_tx.try_send(samples.collect()).is_err() {
                CAPTURE_OVERFLOWS.fetch_add(1, Ordering::Relaxed);
            }
            Vec::new()
        });
        let dummy = Arc::new(Mutex::new(VecDeque::new()));
        let stream = open_capture(&device, &config, format, dummy, max_len, filter)?;
        stream.play().map_err(|e| e.to_string())?;

        let mic = MicSource::new(buffer, 1, denoise::RATE);
        let volume = self.mic_level();
        let voice = virt
            .bus
            .add(Box::new(Resample::new(mic, virt.rate())), volume);

        self.mic_stream = Some(stream);
        self.mic_ticks = Some(ticks);
        self.mic_voice = Some(voice);
        self.mic_tap = Some((tap_on, tap));
        self.mic_record = Some(record);
        self.mic_take = Some(take);
        Ok(())
    }


    fn handle(&mut self, cmd: Command) {
        match cmd {
            #[cfg(test)]
            Command::Crash => panic!("erreur inattendue (test)"),
            Command::Configure(settings, reply) => {
                let _ = reply.send(self.configure(*settings));
            }
            Command::Toggle(req, reply) => {
                self.toggle(req, move |res| match reply {
                    Some(reply) => {
                        let _ = reply.send(res);
                    }
                    None => {
                        if let Err(e) = res {
                            crate::journal::write(&format!("Lecture impossible : {e}"));
                        }
                    }
                });
            }
            Command::Preview(req, reply) => {
                self.stop(PREVIEW_ID);
                self.play(req, true, Box::new(move |res| {
                    let _ = reply.send(res);
                }));
            }
            Command::StopAll => self.stop_all(),
            Command::Stop(id) => {
                self.forget_pending(Some(&id));
                self.lost_loops.retain(|r| r.id != id);
                self.playing.retain(|p| {
                    if p.id == id {
                        p.voices.iter().for_each(Voice::stop);
                    }
                    p.id != id
                });
            }
            Command::MuteMonitor(id, muted) => {
                for p in self.playing.iter_mut().filter(|p| p.id == id) {
                    p.monitor_muted = muted;
                    p.apply_volumes(&self.settings);
                }
            }
            Command::FadeStop(id) => {
                self.stop(&id);
            }
            Command::SoundVolume(id, volume) => {
                for p in self.playing.iter_mut().filter(|p| p.id == id && p.volume > 0.0) {
                    let background = if p.background { crate::mixer::BACKGROUND_LEVEL } else { 1.0 };
                    p.level = background * volume / p.volume;
                    p.apply_volumes(&self.settings);
                }
            }
            Command::DiscordVolume(volume) => {
                self.settings.master_volume = volume;
                self.playing.iter().for_each(|p| p.apply_volumes(&self.settings));
                // L'appli partagée suit aussi ce curseur.
                if let Some(voice) = self.share.as_ref().and_then(|s| s.voice.as_ref()) {
                    voice.set_volume(self.share_level());
                }
            }
            Command::ListenCable(on, reply) => {
                let _ = reply.send(self.listen_cable(on));
            }
            Command::HearMyself(on, reply) => {
                let _ = reply.send(self.hear_myself(on));
            }
            Command::StopPreview => {
                self.stop(PREVIEW_ID);
            }
            Command::MeasureDelay(reply) => {
                let _ = reply.send(self.measure_delay());
            }
            Command::Prepare(sounds) => {
                self.prepared = sounds;
                // Le cache ne se vide pas avant 10 min sans son.
                self.last_activity = Some(Instant::now());
                self.start_preparing();
            }
            Command::MicRecord(start, reply) => {
                let res = match &self.mic_take {
                    None => Err("ta voix n'est pas envoyée : active « Envoyer ma voix dans Discord » et choisis ton micro dans les réglages".to_string()),
                    Some(take) => {
                        let mut t = take.lock_ok();
                        if start {
                            *t = Some(Vec::with_capacity(10 * denoise::RATE as usize));
                            Ok(Vec::new())
                        } else {
                            Ok(t.take().unwrap_or_default())
                        }
                    }
                };
                let _ = reply.send(res);
            }
            Command::RecordSlot(reply) => {
                let _ = reply.send(self.mic_record.clone().ok_or_else(|| {
                    "ta voix n'est pas envoyée : active « Envoyer ma voix dans Discord » et choisis le câble".to_string()
                }));
            }
            Command::SetMicMuted(muted) => {
                self.mic_muted = muted;
                self.apply_mic_level();
            }
            Command::Bleep(on) => self.bleep(on),
            Command::TestChime(reply) => {
                let _ = reply.send(self.test_chime());
            }
            Command::ShareStart(exe, pid, reply) => {
                let _ = reply.send(self.share_start(exe, pid));
            }
            Command::ShareStop => self.share_stop(),
            Command::ShareVolume(v) => {
                self.settings.app_share_volume = v.clamp(0.0, 2.0);
                if let Some(voice) = self.share.as_ref().and_then(|s| s.voice.as_ref()) {
                    voice.set_volume(self.share_level());
                }
            }
            Command::ShareTune(p) => self.share_tuning.set(p),
            Command::ShareStatus(reply) => {
                let _ = reply.send(self.share_status());
            }
        }
    }

    /// Volume de la voie « Musique » (curseur, jusqu'à 200 %, × volume
    /// général des sons).
    fn share_level(&self) -> f32 {
        self.settings.app_share_volume.clamp(0.0, 2.0) * self.settings.master_volume.max(0.0)
    }

    fn share_start(&mut self, exe: String, pid: Option<u32>) -> Result<ShareStatus, String> {
        self.share_stop();
        if self.virt.is_none() {
            return Err("pas de câble virtuel : choisis VB-Cable dans les réglages pour partager une appli".into());
        }
        if crate::appshare::never_offered(&exe) {
            return Err("Discord et la soundboard ne peuvent pas être partagés (écho garanti)".into());
        }
        let name = crate::appshare::display_name(&exe);
        let pid = crate::appshare::locate(&exe, pid).ok_or_else(|| format!("{name} n'est pas ouvert"))?;
        self.share = Some(Share {
            exe,
            name,
            pid: Some(pid),
            voice: None,
            capture: None,
            state: "live",
            message: None,
            retry_at: Instant::now(),
            wait: Duration::ZERO,
            level: 0.0,
            auto_gain: Arc::new(AtomicU32::new(1f32.to_bits())),
            opened_at: Instant::now(),
        });
        if let Err(e) = self.share_open(true) {
            self.share_stop();
            return Err(e);
        }
        Ok(self.share_status())
    }

    /// Ouvre la voie « Musique » et la capture de l'appli du partage.
    /// `wait` : seulement quand tu cliques (voir `appshare::start`).
    fn share_open(&mut self, wait: bool) -> Result<(), String> {
        let virt = self.virt.as_ref().ok_or("pas de câble virtuel")?;
        let rate = virt.rate();
        let level = self.share_level();
        let tuning = self.share_tuning.clone();
        let share = self.share.as_mut().ok_or("pas de partage")?;
        let pid = share.pid.ok_or("appli fermée")?;
        let buffer: SampleBuffer = Arc::new(Mutex::new(VecDeque::with_capacity(rate as usize)));
        let max_len = (rate as f64 * SHARE_MAX.as_secs_f64()) as usize * 2;
        let capture = crate::appshare::start(pid, rate, buffer.clone(), max_len, wait)?;
        // En stéréo jusqu'au câble ; la lecture rattrape la petite dérive
        // entre l'horloge de ton casque et celle du câble, comme le micro.
        let source = MicSource::with_counter(buffer, 2, rate, &crate::appshare::UNDERRUNS);
        let source = crate::appshare::Leveled::new(source, tuning.clone(), share.auto_gain.clone());
        if let Some(v) = share.voice.take() {
            v.stop();
        }
        share.voice = Some(virt.bus.add_share(Box::new(source), level, tuning));
        // Une reprise reste « Reconnexion… » jusqu'à ce que Windows ait ouvert.
        if capture.is_ready() {
            share.state = "live";
            share.message = None;
        }
        share.capture = Some(capture);
        share.opened_at = Instant::now();
        Ok(())
    }

    fn share_stop(&mut self) {
        if let Some(mut s) = self.share.take() {
            if let Some(v) = s.voice.take() {
                v.stop();
            }
            s.capture = None;
        }
    }

    /// Toutes les 100 ms : l'appli fermée revient, une capture coupée par
    /// Windows (veille) est rouverte.
    fn share_tick(&mut self, now: Instant) {
        let Some(share) = self.share.as_mut() else { return };
        if let Some(capture) = &share.capture {
            share.level = share.level.max(capture.peak.take());
            if share.state != "live" && capture.is_ready() {
                share.state = "live";
                share.message = None;
                journal_share(&format!("partage de {} repris", share.name));
            }
            if let Some(end) = capture.ended() {
                share.capture = None;
                if let Some(v) = share.voice.take() {
                    v.stop();
                }
                match end {
                    crate::appshare::CaptureEnd::AppClosed => {
                        journal_share(&format!("{} a été fermé : en attente", share.name));
                        share.pid = None;
                        share.state = "waiting";
                        share.message = Some(format!("En attente de {}", share.name));
                        share.wait = Duration::ZERO;
                        share.retry_at = now + SHARE_LOOK_EVERY;
                    }
                    crate::appshare::CaptureEnd::Stalled => {
                        // Rouverte tout de suite la première fois (veille), puis
                        // de moins en moins si ça recommence aussitôt (une appli
                        // que Windows ne sait pas capter ne tourne pas en boucle).
                        if share.opened_at.elapsed() > REOPEN_MAX_WAIT {
                            share.wait = Duration::ZERO;
                        }
                        if share.wait.is_zero() {
                            journal_share(&format!("capture de {} coupée par Windows, réouverture", share.name));
                        }
                        share.wait = if share.wait.is_zero() {
                            Duration::from_millis(500)
                        } else {
                            (share.wait * 4).clamp(REOPEN_FIRST_WAIT, REOPEN_MAX_WAIT)
                        };
                        share.state = "reconnecting";
                        share.message = Some("Reconnexion…".into());
                        share.retry_at = now + share.wait;
                    }
                    crate::appshare::CaptureEnd::Failed(e) => {
                        share.state = "error";
                        share.message = Some(e);
                        share.wait = REOPEN_FIRST_WAIT;
                        share.retry_at = now + REOPEN_FIRST_WAIT;
                    }
                }
            }
            return;
        }
        if now < share.retry_at || self.virt.is_none() {
            return;
        }
        let exe = share.exe.clone();
        let hint = share.pid;
        match crate::appshare::locate(&exe, hint) {
            None => {
                share.pid = None;
                share.state = "waiting";
                share.message = Some(format!("En attente de {}", share.name));
                share.retry_at = now + SHARE_LOOK_EVERY;
            }
            Some(pid) => {
                share.pid = Some(pid);
                let wait = share.wait;
                if share.state != "reconnecting" {
                    share.state = "reconnecting";
                    share.message = Some("Reconnexion…".into());
                }
                if let Err(e) = self.share_open(false) {
                    let Some(share) = self.share.as_mut() else { return };
                    share.state = "error";
                    share.message = Some(e);
                    share.wait = if wait.is_zero() { REOPEN_FIRST_WAIT } else { (wait * 2).min(REOPEN_MAX_WAIT) };
                    share.retry_at = now + share.wait;
                }
            }
        }
    }

    fn share_status(&mut self) -> ShareStatus {
        let master = self.share_level();
        match self.share.as_mut() {
            None => ShareStatus::off(),
            Some(s) => {
                let auto = f32::from_bits(s.auto_gain.load(Ordering::Relaxed));
                let level = (std::mem::take(&mut s.level) * auto * master).min(1.0);
                ShareStatus {
                    active: true,
                    app: Some(s.name.clone()),
                    exe: Some(s.exe.clone()),
                    state: s.state,
                    message: s.message.clone(),
                    level,
                }
            }
        }
    }

    fn status(&self) -> Vec<PlayingStatus> {
        self.playing
            .iter()
            .filter(|p| p.stopping.is_none())
            .map(|p| PlayingStatus {
                id: p.id.clone(),
                elapsed_ms: p.started.elapsed().as_millis() as u64,
                duration_ms: p.duration_ms,
                looping: p.looping,
            })
            .collect()
    }

    fn toggle(&mut self, req: PlayRequest, reply: impl FnOnce(Result<PlayOutcome, String>) + Send + 'static) {
        if self.stop(&req.id) {
            return reply(Ok(PlayOutcome::Stopped));
        }
        if self.settings.stop_previous {
            let others: Vec<String> = self
                .playing
                .iter()
                .filter(|p| !p.keep_playing && p.stopping.is_none())
                .map(|p| p.id.clone())
                .chain(self.rendering.iter().filter(|p| !p.req.keep_playing).map(|p| p.req.id.clone()))
                .collect();
            for id in others {
                self.stop(&id);
            }
        }
        self.play(req, false, Box::new(move |res| reply(res.map(|()| PlayOutcome::Started))));
    }

    fn start(&mut self, req: PlayRequest, monitor_only: bool) -> Result<(), String> {
        let request = (req.looping && !monitor_only && req.id != PREVIEW_ID).then(|| req.clone());
        if std::mem::take(&mut self.prepare_again) {
            self.start_preparing();
        }
        // Effets : calculés une fois (voir `play`), partagés par le casque et le câble.
        let rendered = if req.fx.is_neutral() { None } else { Some(self.rendered(&req)?) };
        // Son court : lu en mémoire, décodé une seule fois hors du fil audio.
        let mut in_memory = None;
        let mut progressive = None;
        let mut streamed = None;
        if !req.fx.is_neutral() {
            // Déjà calculé ci-dessus.
        } else if ready::fits(&req) {
            let key = ready::Key::of(&req);
            match self.cache.get(&key) {
                Some(r) => in_memory = Some(r),
                None => progressive = Some(ready::Progressive::start(passage(&req)?, key, self.cache.clone())),
            }
        } else {
            // Long : décodé une fois, hors du fil audio, quelques secondes
            // d'avance seulement en mémoire.
            let again = req.looping.then(|| {
                let req = req.clone();
                move || passage(&req).ok()
            });
            streamed = Some(ready::Streamed::start(passage(&req)?, again));
        }
        let mut targets = Vec::new();
        // Pendant l'écoute du câble, le son arrive déjà au casque par là.
        if self.cable_voice.is_none() || monitor_only {
            targets.push((&self.monitor, self.settings.monitor_volume, false));
        }
        if !monitor_only {
            targets.push((&self.virt, self.settings.master_volume, true));
        }
        // Les sons en boucle démarrent et s'arrêtent en douceur ; les autres
        // ont un fondu très court, pour ne pas claquer quand on les coupe.
        let fade = if req.looping { FADE } else { STOP_FADE };
        let fade_target = Some(Arc::new(AtomicU32::new(1.0f32.to_bits())));
        let level = if req.background { crate::mixer::BACKGROUND_LEVEL } else { 1.0 };
        let mut voices = Vec::new();
        let mut monitor_voice = None;
        for (output, out_volume, to_discord) in targets {
            let Some(output) = output else { continue };
            let raw: Box<dyn Source<Item = f32> + Send> = match (&rendered, &in_memory, &progressive, &streamed) {
                (Some(r), ..) | (None, Some(r), ..) => Box::new(RenderedSource::new(r.clone(), req.looping)),
                (_, _, Some(p), _) => Box::new(p.reader(req.looping)),
                (_, _, _, Some(s)) => Box::new(s.reader()),
                _ => continue,
            };
            let source: Box<dyn Source<Item = f32> + Send> =
                Box::new(Resample::new(Leveler::new(raw, Levels::of(&req)), output.rate()));
            let source: Box<dyn Source<Item = f32> + Send> = match &fade_target {
                Some(target) => Box::new(Fader::new(source, target.clone(), fade)),
                None => source,
            };
            // Discord envoie le micro en mono : on replie le son nous-mêmes,
            // sans laisser les passages en opposition de phase s'annuler.
            let source: Box<dyn Source<Item = f32> + Send> =
                if to_discord && source.channels() == 2 { Box::new(MonoSafe::new(source)) } else { source };
            if !to_discord {
                monitor_voice = Some(voices.len());
            }
            voices.push(if req.background {
                output.bus.add_music(source, out_volume * level)
            } else {
                output.bus.add_sound(source, out_volume)
            });
        }
        if voices.is_empty() {
            return Err("aucune sortie audio configurée".into());
        }
        self.playing.push(Playing {
            id: req.id,
            voices,
            monitor_voice,
            volume: req.volume,
            level,
            monitor_muted: false,
            background: req.background,
            started: Instant::now(),
            duration_ms: req.duration_ms,
            looping: req.looping,
            keep_playing: req.keep_playing,
            fade_target,
            fade,
            stopping: None,
            request,
        });
        Ok(())
    }

    /// Le son découpé avec ses effets, calculé une fois puis gardé en cache.
    fn rendered(&mut self, req: &PlayRequest) -> Result<Rendered, String> {
        if let Some((key, r)) = self.just_rendered.take() {
            if key == ready::Key::of(req) {
                return Ok(r);
            }
        }
        let key = ready::Key::of(req);
        if let Some(r) = self.cache.get(&key) {
            return Ok(r);
        }
        let r = render_fx(req)?;
        self.cache.put(key, r.clone());
        Ok(r)
    }

    /// Joue `req`. Ses effets pas encore prêts sont calculés dans un fil à
    /// part : un long son avec effets bloquait tout le moteur pendant le
    /// calcul (« Tout arrêter » compris).
    fn play(&mut self, req: PlayRequest, monitor_only: bool, reply: StartReply) {
        if req.fx.is_neutral() || self.cache.contains(&ready::Key::of(&req)) {
            return reply(self.start(req, monitor_only));
        }
        let (tx, rx) = mpsc::channel();
        let (job, cache) = (req.clone(), self.cache.clone());
        let spawned = thread::Builder::new().name("effets".into()).spawn(move || {
            let key = ready::Key::of(&job);
            let sound = crate::survive(|| render_fx(&job)).unwrap_or_else(|| Err("fichier abîmé".into()));
            if let Ok(r) = &sound {
                cache.put(key.clone(), r.clone());
            }
            let _ = tx.send(sound.map(|r| (key, r)));
        });
        if let Err(e) = spawned {
            return reply(Err(e.to_string()));
        }
        // Son court : prêt en quelques millisecondes, il part comme avant.
        let done = rx.recv_timeout(RENDER_WAIT).ok();
        let pending = Pending { req, monitor_only, reply, rx };
        match done {
            Some(sound) => self.start_rendered(pending, sound),
            None => self.rendering.push(pending),
        }
    }

    fn start_rendered(&mut self, p: Pending, sound: Result<(ready::Key, Rendered), String>) {
        let res = sound.and_then(|r| {
            self.just_rendered = Some(r);
            self.start(p.req, p.monitor_only)
        });
        self.just_rendered = None;
        (p.reply)(res);
    }

    /// Lance les sons dont les effets viennent d'être calculés.
    fn start_ready(&mut self) {
        for p in std::mem::take(&mut self.rendering) {
            match p.rx.try_recv() {
                Ok(sound) => self.start_rendered(p, sound),
                Err(mpsc::TryRecvError::Empty) => self.rendering.push(p),
                Err(mpsc::TryRecvError::Disconnected) => (p.reply)(Err("effets non calculés".into())),
            }
        }
    }

    /// Oublie les sons pas encore partis (`None` : tous) ; vrai s'il y en avait.
    fn forget_pending(&mut self, id: Option<&str>) -> bool {
        let before = self.rendering.len();
        let (dropped, kept) = std::mem::take(&mut self.rendering).into_iter().partition(|p| id.is_none_or(|id| p.req.id == id));
        self.rendering = kept;
        let dropped: Vec<Pending> = dropped;
        dropped.into_iter().for_each(|p| (p.reply)(Ok(())));
        before != self.rendering.len()
    }

    /// Envoie un petit bip dans le câble et chronomètre son retour par
    /// CABLE Output, comme Discord le reçoit : bus de mélange, Windows,
    /// VB-Cable et capture compris. Ta voix est coupée pendant la mesure.
    fn measure_delay(&mut self) -> Result<Vec<f32>, String> {
        if self.playing.iter().any(|p| p.stopping.is_none()) {
            return Err("arrête d'abord les sons en cours".into());
        }
        let virt = self.virt.as_ref().ok_or("le câble n'est pas ouvert : choisis CABLE Input dans les réglages")?;
        let device = find_input_where(|n| n.contains(VB_CABLE_CAPTURE))
            .ok_or("« CABLE Output » introuvable : VB-Cable est-il installé ?")?;
        let supported = device.default_input_config().map_err(|e| e.to_string())?;
        let channels = supported.channels().max(1) as usize;
        let rate = supported.sample_rate().0.max(1);
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let heard: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        let armed = Arc::new(AtomicBool::new(false));
        let (heard2, armed2) = (heard.clone(), armed.clone());
        let filter: CaptureFilter = Box::new(move |samples| {
            let now = Instant::now();
            if !armed2.load(Ordering::Relaxed) {
                samples.for_each(drop);
                return Vec::new();
            }
            let data: Vec<f32> = samples.collect();
            if let Some(i) = data.iter().position(|s| s.abs() > CLICK_HEARD) {
                // Le paquet arrive d'un coup : le bip est arrivé autant de
                // trames avant la fin du paquet.
                let after = (data.len() - i) / channels;
                let at = now.checked_sub(Duration::from_secs_f64(after as f64 / rate as f64)).unwrap_or(now);
                armed2.store(false, Ordering::Relaxed);
                if let Ok(mut h) = heard2.lock() {
                    *h = Some(at);
                }
            }
            Vec::new()
        });
        let stream = open_capture(&device, &config, format, Arc::new(Mutex::new(VecDeque::new())), 1, filter)?;
        stream.play().map_err(|e| e.to_string())?;
        if let Some(v) = &self.mic_voice {
            v.set_volume(0.0);
        }
        thread::sleep(Duration::from_millis(300));
        let mut delays = Vec::new();
        for _ in 0..DELAY_MEASURES {
            if let Ok(mut h) = heard.lock() {
                *h = None;
            }
            armed.store(true, Ordering::Relaxed);
            let t0 = Instant::now();
            let voice = virt.bus.add(click(virt.rate()), 1.0);
            while t0.elapsed() < Duration::from_secs(1) {
                if let Some(at) = heard.lock().ok().and_then(|h| *h) {
                    delays.push(at.saturating_duration_since(t0).as_secs_f32() * 1000.0);
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            armed.store(false, Ordering::Relaxed);
            voice.stop();
            thread::sleep(Duration::from_millis(150));
        }
        drop(stream);
        self.apply_mic_level();
        if delays.is_empty() {
            return Err("le bip n'est pas revenu par CABLE Output : vérifie que le câble choisi est CABLE Input et que le volume d'enregistrement de CABLE Output n'est pas à zéro dans Windows".into());
        }
        Ok(delays)
    }

    /// Lance la préparation des sons de `prepared`, en arrêtant celle d'avant.
    fn start_preparing(&mut self) {
        let run = self.prepare_run.fetch_add(1, Ordering::Relaxed) + 1;
        if self.prepared.is_empty() {
            return;
        }
        let (sounds, cache, current) = (self.prepared.clone(), self.cache.clone(), self.prepare_run.clone());
        let _ = thread::Builder::new().name("preparer".into()).spawn(move || {
            lower_thread_priority();
            let mut budget = ready::PREPARE_SAMPLES;
            for req in sounds {
                if current.load(Ordering::Relaxed) != run {
                    return;
                }
                let key = ready::Key::of(&req);
                // Déjà prêt : il occupe sa part, sinon la préparation suivante
                // en ajoutait d'autres qui le chassaient, et ainsi de suite.
                if let Some(len) = cache.len_of(&key) {
                    budget = budget.saturating_sub(len);
                    continue;
                }
                // Trop gros pour ce qui reste : inutile de le décoder pour le
                // jeter (refait à chaque réglage changé).
                if samples_of(&req).is_none_or(|n| n > budget) {
                    continue;
                }
                let sound = if !req.fx.is_neutral() {
                    render_fx(&req)
                } else if ready::fits(&req) {
                    passage(&req).map(ready::decode_all)
                } else {
                    continue;
                };
                let Ok(sound) = sound else { continue };
                if sound.data.len() > budget {
                    continue;
                }
                budget -= sound.data.len();
                cache.put(key, sound);
            }
        });
    }

    /// Arrête un son ; renvoie vrai s'il était en cours.
    fn stop(&mut self, id: &str) -> bool {
        let mut found = self.forget_pending(Some(id));
        let waiting = self.lost_loops.len();
        self.lost_loops.retain(|r| r.id != id);
        found |= waiting != self.lost_loops.len();
        self.playing.retain_mut(|p| {
            if p.id != id || p.stopping.is_some() {
                return true;
            }
            found = true;
            match &p.fade_target {
                // Fondu de sortie : le son est retiré une fois silencieux.
                Some(target) => {
                    target.store(0.0f32.to_bits(), Ordering::Relaxed);
                    p.stopping = Some(Instant::now());
                    true
                }
                None => {
                    p.voices.iter().for_each(Voice::stop);
                    false
                }
            }
        });
        found
    }

    fn stop_all(&mut self) {
        self.forget_pending(None);
        self.lost_loops.clear();
        for p in self.playing.drain(..) {
            p.voices.iter().for_each(Voice::stop);
        }
    }
}

/// Le passage choisi du fichier : découpé, passages enlevés, petit fondu à
/// la fin. Le même pour la lecture au fil de l'eau et pour la mémoire.
fn passage(req: &PlayRequest) -> Result<impl Source<Item = f32> + Send + 'static, String> {
    let mut decoder = AudioFile::open(&req.path)?;
    let length = match req.end_ms {
        Some(end) => Duration::from_millis(
            end.saturating_sub(req.start_ms).saturating_sub(crate::cuts::removed_ms(&req.cuts, req.start_ms, Some(end))),
        ),
        None => Duration::from_secs(24 * 3600),
    };
    decoder.seek_ms(req.start_ms);
    let decoder = crate::cuts::SkipCuts::new(decoder, req.start_ms, &req.cuts);
    // Fondu de 5 ms à la fin du passage : une découpe ne claque plus.
    let frames = req.duration_ms.map(|ms| ms * decoder.sample_rate() as u64 / 1000);
    Ok(EndFade::new(decoder.take_duration(length), frames, req.end_fade_ms))
}

/// Taille approchée d'un son préparé, sans le décoder (`None` : illisible
/// ou durée inconnue).
fn samples_of(req: &PlayRequest) -> Option<usize> {
    let file = AudioFile::open(&req.path).ok()?;
    let speed = req.fx.speed as f64 * 2f64.powf(req.fx.pitch as f64 / 12.0);
    let per_second = file.sample_rate() as f64 * file.channels() as f64 * speed;
    Some((req.duration_ms? as f64 / 1000.0 * per_second) as usize)
}

/// Le son découpé avec ses effets, calculé en entier.
fn render_fx(req: &PlayRequest) -> Result<Rendered, String> {
    let mut decoder = AudioFile::open(&req.path)?;
    decoder.seek_ms(req.start_ms);
    let end = req.end_ms.map(|e| e.saturating_sub(crate::cuts::removed_ms(&req.cuts, req.start_ms, Some(e))));
    let decoder = crate::cuts::SkipCuts::new(decoder, req.start_ms, &req.cuts);
    Ok(sound_fx::render(decoder, req.start_ms, end, &req.fx, req.looping))
}

/// Applique le gain du son puis aplatit ce qui dépasse encore.
///
/// L'égalisation règle un seul gain par son ; ici, un compresseur doux
/// (3:1, 10 dB au-dessus du volume visé : -18 dBFS pour -28 LUFS) calme les
/// cris au milieu d'un son. Puis vient le curseur de volume du son, que le
/// compresseur ne reprend donc plus, et un limiteur à anticipation (2 ms)
/// qui empêche tout pic de dépasser 23 dB au-dessus du volume visé (-5 dBFS
/// pour -28 LUFS ; plus haut si le curseur dépasse 100 %, jamais au-delà
/// de -1 dBFS) sans déformer l'onde. Les trois réglages de volume ressenti
/// sonnent ainsi pareil, juste plus ou moins fort. Tout est en flottant : un MP3 dont les crêtes dépassent
/// 0 dBFS n'est plus écrêté au décodage.
struct Leveler<S> {
    inner: S,
    channels: usize,
    gain: f32,
    volume: f32,
    threshold: f32,
    /// Enveloppe des pics (suit vite la montée, redescend en 50 ms).
    env: f32,
    /// Réduction du compresseur, lissée (attaque 2 ms, relâche 200 ms).
    reduce: f32,
    env_release: f32,
    attack: f32,
    release: f32,
    limiter: LookaheadLimiter,
    frame: Vec<f32>,
    frame_pos: usize,
    /// Trames de silence encore à pousser pour vider le limiteur à la fin.
    tail: Option<usize>,
    /// Trames de retard du limiteur à sauter au début : le son garde
    /// exactement sa durée (une boucle ne gagne pas de petit blanc).
    skip: usize,
}

const COMP_ABOVE_TARGET_DB: f32 = 10.0;
const COMP_RATIO: f32 = 3.0;
const LIMIT_ABOVE_TARGET_DB: f32 = 23.0;
/// Plafond absolu des sons : -1 dBFS.
const LIMIT_MAX: f32 = 0.891;

/// Réglages de niveau d'un son joué.
#[derive(Clone, Copy)]
struct Levels {
    gain: f32,
    volume: f32,
    target_lufs: f32,
}

impl Levels {
    fn of(req: &PlayRequest) -> Self {
        Self { gain: req.gain, volume: req.volume.max(0.0), target_lufs: req.target_lufs.clamp(-40.0, -14.0) }
    }

    fn threshold(&self) -> f32 {
        10f32.powf((self.target_lufs + COMP_ABOVE_TARGET_DB) / 20.0)
    }

    fn ceiling(&self) -> f32 {
        let base = 10f32.powf((self.target_lufs + LIMIT_ABOVE_TARGET_DB) / 20.0);
        (base * self.volume.max(1.0)).min(LIMIT_MAX)
    }
}

impl<S: Source<Item = f32>> Leveler<S> {
    fn new(inner: S, levels: Levels) -> Self {
        let channels = inner.channels().max(1) as usize;
        let rate = inner.sample_rate().max(1) as f32;
        // Le compresseur avance par échantillon (canaux entrelacés), le
        // limiteur par trame.
        let per_second = rate * channels as f32;
        let coef = |seconds: f32| (-1.0 / (per_second * seconds)).exp();
        let lookahead = (rate * 0.002).round() as usize;
        let limiter = LookaheadLimiter::new(channels, lookahead, levels.ceiling(), (-1.0 / (rate * 0.08)).exp());
        Self {
            inner,
            channels,
            gain: levels.gain,
            volume: levels.volume,
            threshold: levels.threshold(),
            env: 0.0,
            reduce: 1.0,
            env_release: coef(0.05),
            attack: coef(0.002),
            release: coef(0.2),
            skip: limiter.latency(),
            limiter,
            frame: vec![0.0; channels],
            frame_pos: channels,
            tail: None,
        }
    }

    fn compress(&mut self, x: f32) -> f32 {
        let x = x * self.gain;
        let level = x.abs();
        self.env = if level > self.env { level } else { level + (self.env - level) * self.env_release };
        let wanted = if self.env > self.threshold {
            (self.env / self.threshold).powf(1.0 / COMP_RATIO - 1.0)
        } else {
            1.0
        };
        let coef = if wanted < self.reduce { self.attack } else { self.release };
        self.reduce = wanted + (self.reduce - wanted) * coef;
        x * self.reduce * self.volume
    }

    /// Trame suivante, passée par le compresseur puis le limiteur.
    fn next_frame(&mut self) -> bool {
        if self.tail.is_none() {
            let mut n = 0;
            for i in 0..self.channels {
                match self.inner.next() {
                    Some(x) => {
                        self.frame[i] = self.compress(x);
                        n += 1;
                    }
                    None => break,
                }
            }
            if n < self.channels {
                self.tail = Some(self.limiter.latency());
            }
        }
        if let Some(t) = self.tail.as_mut() {
            if *t == 0 {
                return false;
            }
            *t -= 1;
            self.frame.iter_mut().for_each(|f| *f = 0.0);
        }
        self.limiter.process(&mut self.frame);
        true
    }
}

impl<S: Source<Item = f32>> Iterator for Leveler<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.frame_pos >= self.channels {
            loop {
                if !self.next_frame() {
                    return None;
                }
                if self.skip == 0 {
                    break;
                }
                self.skip -= 1;
            }
            self.frame_pos = 0;
        }
        let v = self.frame[self.frame_pos];
        self.frame_pos += 1;
        Some(v)
    }
}

impl<S: Source<Item = f32>> Source for Leveler<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

/// Convertit un son à la fréquence de la sortie, d'un seul tenant.
///
/// rodio sait le faire, mais il recommence sa conversion à chaque bloc du
/// fichier (ou tous les 512 échantillons dans un mélangeur), ce qui laisse un
/// petit clic à chaque raccord : le son grésille. Une fois à la bonne
/// fréquence, rodio n'y touche plus.
///
/// Interpolation par sinus cardinal fenêtré (voir `resample`) : rien ne se
/// perd dans l'aigu et aucun parasite ne s'ajoute (la cubique perdait 2 dB
/// et ajoutait du souffle métallique vers 16 kHz en passant de 44,1 à 48 kHz).
struct Resample<S> {
    inner: S,
    channels: usize,
    rate: u32,
    /// Avancée dans le son d'origine pour chaque échantillon produit.
    step: f64,
    /// Position entre l'échantillon central de la fenêtre et le suivant.
    pos: f64,
    window: SincWindow,
    /// Trames de silence encore à pousser après la fin du son, pour faire
    /// sortir ses derniers échantillons ; `None` tant qu'il n'est pas fini.
    tail: Option<usize>,
    input: Vec<f32>,
    frame: Vec<f32>,
    frame_pos: usize,
}

impl<S: Source<Item = f32>> Resample<S> {
    fn new(inner: S, rate: u32) -> Self {
        let channels = inner.channels().max(1) as usize;
        let step = inner.sample_rate().max(1) as f64 / rate.max(1) as f64;
        let mut this = Self {
            inner,
            channels,
            rate,
            step,
            pos: 0.0,
            window: SincWindow::new(Kernel::for_ratio(1.0 / step), channels),
            tail: None,
            input: Vec::with_capacity(channels),
            frame: vec![0.0; channels],
            frame_pos: channels,
        };
        if step != 1.0 {
            // Le premier échantillon lu doit être le début du son.
            for _ in 0..=resample::DELAY {
                this.push_next();
            }
        }
        this
    }

    /// Pousse la trame suivante du son dans la fenêtre (du silence après la
    /// fin). Faux quand il n'y a plus rien à faire sortir.
    fn push_next(&mut self) -> bool {
        if self.tail.is_none() {
            self.input.clear();
            self.input.extend((&mut self.inner).take(self.channels));
            if self.input.len() == self.channels {
                self.window.push(&self.input);
                return true;
            }
            self.tail = Some(resample::DELAY + 1);
        }
        match self.tail.as_mut() {
            Some(0) => false,
            Some(n) => {
                *n -= 1;
                self.input.clear();
                self.input.resize(self.channels, 0.0);
                self.window.push(&self.input);
                true
            }
            None => unreachable!(),
        }
    }
}

impl<S: Source<Item = f32>> Iterator for Resample<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.step == 1.0 {
            return self.inner.next();
        }
        if self.frame_pos >= self.frame.len() {
            if self.tail == Some(0) {
                return None;
            }
            self.window.read(self.pos, &mut self.frame);
            self.frame_pos = 0;
            self.pos += self.step;
            while self.pos >= 1.0 {
                self.pos -= 1.0;
                if !self.push_next() {
                    break;
                }
            }
        }
        let sample = self.frame[self.frame_pos];
        self.frame_pos += 1;
        Some(sample)
    }
}

impl<S: Source<Item = f32>> Source for Resample<S> {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels as u16
    }
    fn sample_rate(&self) -> u32 {
        if self.step == 1.0 {
            self.inner.sample_rate()
        } else {
            self.rate
        }
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

/// Applique un fondu qui suit `target` (0 à 1), échantillon par échantillon.
/// Repli stéréo → mono qui résiste aux opposition de phase.
///
/// Un mélange (G + D) / 2 efface ce qui est en opposition de phase entre
/// les deux canaux (basses « élargies », certaines réverbs, vieux memes mal
/// mixés) : le son devient creux ou disparaît chez les autres. Ici, quand
/// la différence G − D porte nettement plus d'énergie que la somme, on
/// bascule en douceur vers la différence. Les deux canaux de sortie
/// reçoivent le même signal.
struct MonoSafe<S> {
    inner: S,
    pending: Option<f32>,
    sum_energy: f32,
    diff_energy: f32,
    weight: f32,
    smooth: f32,
}

impl<S: Source<Item = f32>> MonoSafe<S> {
    fn new(inner: S) -> Self {
        // Énergies lissées sur ~50 ms, bascule sur ~30 ms.
        let rate = inner.sample_rate().max(1) as f32;
        Self { inner, pending: None, sum_energy: 0.0, diff_energy: 0.0, weight: 0.0, smooth: (-1.0 / (rate * 0.05)).exp() }
    }

    /// Mélange d'une trame, et mise à jour des mesures.
    fn fold(&mut self, l: f32, r: f32) -> f32 {
        let (sum, diff) = ((l + r) * 0.5, (l - r) * 0.5);
        let a = self.smooth;
        self.sum_energy = a * self.sum_energy + (1.0 - a) * sum * sum;
        self.diff_energy = a * self.diff_energy + (1.0 - a) * diff * diff;
        // Opposition de phase marquée : la différence est 4× plus forte (6 dB).
        let target = if self.diff_energy > 4.0 * self.sum_energy + 1e-9 { 1.0 } else { 0.0 };
        self.weight += (target - self.weight) * (1.0 - a.powf(1.6));
        sum * (1.0 - self.weight) + diff * self.weight
    }
}

impl<S: Source<Item = f32>> Iterator for MonoSafe<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if let Some(v) = self.pending.take() {
            return Some(v);
        }
        let l = self.inner.next()?;
        let r = self.inner.next().unwrap_or(l);
        let m = self.fold(l, r);
        self.pending = Some(m);
        Some(m)
    }
}

impl<S: Source<Item = f32>> Source for MonoSafe<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

/// Petit fondu de sortie sur les dernières millisecondes d'un passage dont
/// la longueur est connue.
struct EndFade<S> {
    inner: S,
    pos: u64,
    fade_from: u64,
    total: u64,
}

impl<S: Source<Item = f32>> EndFade<S> {
    fn new(inner: S, frames: Option<u64>, fade_ms: u32) -> Self {
        let ch = inner.channels().max(1) as u64;
        let total = frames.map_or(u64::MAX, |f| f * ch);
        let ms = crate::sound_fx::DECLICK_MS.max(fade_ms as f32);
        // Jamais plus de la moitié du passage.
        let fade = ((ms * inner.sample_rate() as f32 / 1000.0) as u64 * ch).min(total / 2);
        Self { inner, pos: 0, fade_from: total.saturating_sub(fade), total }
    }
}

impl<S: Source<Item = f32>> Iterator for EndFade<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let s = self.inner.next()?;
        let pos = self.pos;
        self.pos += 1;
        if pos < self.fade_from {
            return Some(s);
        }
        let left = self.total.saturating_sub(pos) as f32;
        let span = (self.total - self.fade_from).max(1) as f32;
        Some(s * (left / span).powi(2))
    }
}

impl<S: Source<Item = f32>> Source for EndFade<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

/// Ta voix est coupée en ce moment (raccourci, bip ou volume à zéro).
static MIC_SILENT: AtomicBool = AtomicBool::new(false);

/// Nombre de bips de la mesure du délai.
const DELAY_MEASURES: usize = 5;
/// Au-dessus (-34 dBFS), le bip est arrivé : le câble est muet sinon (voix coupée).
const CLICK_HEARD: f32 = 0.02;

/// Bip de 10 ms à 1 kHz pour la mesure du délai.
fn click(rate: u32) -> Box<dyn Source<Item = f32> + Send> {
    let n = (rate / 100).max(1) as usize;
    let data: Vec<f32> = (0..n).map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / rate as f32).sin() * 0.5).collect();
    Box::new(rodio::buffer::SamplesBuffer::new(1, rate, data))
}

/// Volume du bip de censure (-12 dBFS) : net, sans couvrir les sons.
const BLEEP_LEVEL: f32 = 0.25;
/// Le bip s'arrête tout seul au bout de 15 s (touche restée « tenue » si
/// le relâchement n'a pas été vu).
const BLEEP_MAX: Duration = Duration::from_secs(15);

/// Bip de censure : 1 kHz, fondu de 5 ms à l'appui et au relâchement (pas
/// de clic), jusqu'à ce que `release` soit levé.
struct Beep {
    rate: u32,
    n: u64,
    gain: f32,
    step: f32,
    release: Arc<AtomicBool>,
}

impl Beep {
    fn new(rate: u32, release: Arc<AtomicBool>) -> Self {
        let rate = rate.max(8000);
        Self { rate, n: 0, gain: 0.0, step: 1.0 / (rate as f32 * 0.005), release }
    }
}

impl Iterator for Beep {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let stop = self.release.load(Ordering::Relaxed) || self.n > BLEEP_MAX.as_secs() * self.rate as u64;
        if stop {
            self.gain -= self.step;
            if self.gain <= 0.0 {
                return None;
            }
        } else {
            self.gain = (self.gain + self.step).min(1.0);
        }
        // 1 kHz : un nombre rond de périodes par seconde, on repart de 0
        // chaque seconde sans saut (et sans perdre en précision).
        let t = (self.n % self.rate as u64) as f32 / self.rate as f32;
        self.n += 1;
        Some((t * 1000.0 * std::f32::consts::TAU).sin() * self.gain)
    }
}

impl Source for Beep {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        1
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Bip test : deux notes douces (la puis mi, 180 ms chacune), comme une
/// sonnette, avec fondu pour ne pas claquer.
struct Chime {
    rate: u32,
    n: u32,
}

impl Chime {
    const NOTES: [f32; 2] = [880.0, 1318.5];
    const NOTE_S: f32 = 0.18;

    fn new(rate: u32) -> Self {
        Self { rate: rate.max(8000), n: 0 }
    }

    fn len(&self) -> u32 {
        (self.rate as f32 * Self::NOTE_S) as u32 * Self::NOTES.len() as u32
    }
}

impl Iterator for Chime {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.n >= self.len() {
            return None;
        }
        let per_note = (self.rate as f32 * Self::NOTE_S) as u32;
        let i = self.n / per_note;
        let k = (self.n % per_note) as f32;
        let t = k / self.rate as f32;
        // Montée de 5 ms, puis descente douce jusqu'à la fin de la note.
        let attack = (k / (self.rate as f32 * 0.005)).min(1.0);
        let decay = 1.0 - k / per_note as f32;
        self.n += 1;
        Some((t * Self::NOTES[i as usize] * std::f32::consts::TAU).sin() * attack * decay)
    }
}

impl Source for Chime {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        1
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(Self::NOTE_S * Self::NOTES.len() as f32))
    }
}

struct Fader<S> {
    inner: S,
    gain: f32,
    step: f32,
    target: Arc<AtomicU32>,
}

impl<S: Source<Item = f32>> Fader<S> {
    fn new(inner: S, target: Arc<AtomicU32>, fade: Duration) -> Self {
        let per_second = inner.sample_rate() as f32 * inner.channels() as f32;
        Self {
            step: 1.0 / (per_second * fade.as_secs_f32()).max(1.0),
            inner,
            gain: 0.0,
            target,
        }
    }
}

impl<S: Source<Item = f32>> Iterator for Fader<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.inner.next()?;
        let target = f32::from_bits(self.target.load(Ordering::Relaxed));
        if self.gain < target {
            self.gain = (self.gain + self.step).min(target);
        } else if self.gain > target {
            self.gain = (self.gain - self.step).max(target);
        }
        Some(sample * self.gain)
    }
}

impl<S: Source<Item = f32>> Source for Fader<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

/// Passe le fil courant en priorité haute. Le nettoyage du micro (IA
/// comprise) doit rendre 10 ms de son toutes les 10 ms : en priorité
/// normale, un jeu qui occupe tous les cœurs le fait attendre, et la voix
/// a des micro-coupures. Il ne consomme pas plus pour autant.
#[cfg(windows)]
pub(crate) fn raise_thread_priority() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    const THREAD_PRIORITY_HIGHEST: i32 = 2;
    // SAFETY: deux fonctions de base de Windows, sur le fil courant ; un
    // refus (valeur 0) laisse simplement la priorité normale.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
}

#[cfg(not(windows))]
pub(crate) fn raise_thread_priority() {}

/// La préparation des sons passe après le jeu et le son.
#[cfg(windows)]
fn lower_thread_priority() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    const THREAD_PRIORITY_LOWEST: i32 = -2;
    // SAFETY: comme `raise_thread_priority`.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

#[cfg(not(windows))]
fn lower_thread_priority() {}

/// Coupures du son capté depuis le lancement (micro ou écoute du câble) :
/// tampon vide (le son manque) ou trop plein (on a jeté du son). Chacune
/// s'entend comme un petit clic : le diagnostic les affiche.
pub static CAPTURE_UNDERRUNS: AtomicU64 = AtomicU64::new(0);
pub static CAPTURE_OVERFLOWS: AtomicU64 = AtomicU64::new(0);

fn push(buf: &Mutex<VecDeque<f32>>, samples: Vec<f32>, max_len: usize) {
    let Ok(mut buf) = buf.lock() else { return };
    buf.extend(samples);
    if buf.len() > max_len {
        // Gros à-coup seulement : on revient à mi-hauteur d'un coup.
        let excess = buf.len() - max_len / 2;
        buf.drain(..excess);
        CAPTURE_OVERFLOWS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Échantillons captés en attente d'être joués.
type SampleBuffer = Arc<Mutex<VecDeque<f32>>>;

/// Ta voix est là dans ce bloc (au-dessus de ~-42 dBFS, comme `Ducker`).
fn voice_present(block: &[f32]) -> bool {
    !block.is_empty() && block.iter().map(|v| v * v).sum::<f32>() / block.len() as f32 > 0.008 * 0.008
}

/// Réglages de la baisse de la voie « Musique », tels qu'enregistrés.
pub fn share_params(s: &Settings) -> crate::appshare::DuckParams {
    crate::appshare::DuckParams {
        on_voice: s.app_share_duck_voice,
        on_sound: s.app_share_duck_sound,
        depth_db: s.app_share_duck_db.clamp(3.0, 24.0),
        attack_s: s.app_share_attack_ms.clamp(20, 1000) as f32 / 1000.0,
        release_s: s.app_share_release_ms.clamp(100, 3000) as f32 / 1000.0,
        hold_s: crate::appshare::HOLD_S,
        auto_level: s.app_share_auto_level,
    }
}

fn journal_share(line: &str) {
    crate::journal::write(&format!("Partage d'une appli : {line}"));
}

type CaptureFilter = Box<dyn FnMut(&mut dyn Iterator<Item = f32>) -> Vec<f32> + Send>;

/// Ouvre un périphérique d'entrée et range ce qu'il capte (passé par
/// `filter`) dans `buffer`.
fn open_capture(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: SampleFormat,
    buffer: Arc<Mutex<VecDeque<f32>>>,
    max_len: usize,
    mut filter: CaptureFilter,
) -> Result<cpal::Stream, String> {
    let err_fn = |e| crate::journal::write(&format!("Audio : erreur de capture ({e})"));
    // Presque tous les micros arrivent en f32 ; quelques pilotes annoncent
    // des entiers (16 ou 32 bits, parfois 8) : on les ramène tous à −1…1.
    macro_rules! capture {
        ($sample:ty, $to_f32:expr) => {
            device.build_input_stream(
                config,
                move |data: &[$sample], _: &_| {
                    let mut it = data.iter().map($to_f32);
                    push(&buffer, filter(&mut it), max_len)
                },
                err_fn,
                None,
            )
        };
    }
    match format {
        SampleFormat::F32 => capture!(f32, |s| *s),
        SampleFormat::F64 => capture!(f64, |s| *s as f32),
        SampleFormat::I16 => capture!(i16, |s| *s as f32 / 32768.0),
        SampleFormat::U16 => capture!(u16, |s| (*s as f32 - 32768.0) / 32768.0),
        SampleFormat::I32 => capture!(i32, |s| *s as f32 / 2_147_483_648.0),
        SampleFormat::I8 => capture!(i8, |s| *s as f32 / 128.0),
        SampleFormat::U8 => capture!(u8, |s| (*s as f32 - 128.0) / 128.0),
        other => return Err(format!("format non géré : {other:?}")),
    }
    .map_err(|e| e.to_string())
}

/// Source rodio infinie qui lit les échantillons du micro (ou du câble).
///
/// Le micro et le câble ont chacun leur horloge : l'un va toujours un poil
/// plus vite que l'autre. Au lieu de jeter ou d'inventer des bouts de son
/// (des micro-coupures), la lecture accélère ou ralentit de quelques
/// dixièmes de pour cent pour garder ~40 ms d'avance : inaudible.
/// Elle attend aussi d'avoir cette avance avant de démarrer, et si le son
/// manque quand même, la dernière valeur s'éteint en douceur (pas de clic).
struct MicSource {
    buffer: Arc<Mutex<VecDeque<f32>>>,
    /// Compteur des manques (micro, écoute du câble, ou appli partagée).
    underruns: &'static AtomicU64,
    local: VecDeque<f32>,
    channels: u16,
    sample_rate: u32,
    primed: bool,
    /// Avance visée dans le tampon, en trames, et avance moyenne mesurée.
    target: f64,
    fill: f64,
    /// Avancée dans le son capté pour chaque trame jouée (≈ 1).
    step: f64,
    pos: f64,
    window: SincWindow,
    frame: Vec<f32>,
    frame_pos: usize,
}

impl MicSource {
    fn new(buffer: Arc<Mutex<VecDeque<f32>>>, channels: u16, sample_rate: u32) -> Self {
        Self::with_counter(buffer, channels, sample_rate, &CAPTURE_UNDERRUNS)
    }

    fn with_counter(
        buffer: Arc<Mutex<VecDeque<f32>>>,
        channels: u16,
        sample_rate: u32,
        underruns: &'static AtomicU64,
    ) -> Self {
        let ch = channels.max(1) as usize;
        Self {
            buffer,
            underruns,
            local: VecDeque::new(),
            channels: channels.max(1),
            sample_rate,
            primed: false,
            target: sample_rate as f64 * 0.04,
            fill: 0.0,
            step: 1.0,
            pos: 0.0,
            window: SincWindow::new(Kernel::for_ratio(1.0), ch),
            frame: vec![0.0; ch],
            frame_pos: ch,
        }
    }

    /// Prochaine trame captée, ou la précédente qui s'éteint s'il n'y a rien.
    fn pull_frame(&mut self) -> Vec<f32> {
        let ch = self.channels as usize;
        if self.local.len() < ch {
            // Par petits paquets (~1 ms) : on mesure l'avance souvent, et on
            // ne verrouille pas à chaque trame.
            if let Ok(mut buf) = self.buffer.lock() {
                let waiting = (buf.len() / ch) as f64;
                self.fill += (waiting - self.fill) * 0.002;
                // Après un manque, on reprend avec toute l'avance : repartir
                // avec la moitié en provoquait un autre juste après (des
                // micro-coupures en rafale au lieu d'une seule).
                if !self.primed && waiting >= self.target {
                    self.primed = true;
                    self.fill = waiting;
                }
                if self.primed {
                    // Avance trop grande : on lit un peu plus vite, et inversement.
                    let error = (self.fill - self.target) / self.target;
                    let wanted = 1.0 + (error * 0.004).clamp(-0.005, 0.005);
                    self.step += (wanted - self.step) * 0.05;
                    let n = (buf.len() - buf.len() % ch).min(64 * ch);
                    self.local.extend(buf.drain(..n));
                }
            }
        }
        if self.local.len() >= ch {
            return self.local.drain(..ch).collect();
        }
        if self.primed {
            self.underruns.fetch_add(1, Ordering::Relaxed);
            self.primed = false;
        }
        (0..ch).map(|c| self.window.newest(c) * 0.9).collect()
    }
}

impl Iterator for MicSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let ch = self.channels as usize;
        if self.frame_pos >= ch {
            while self.pos >= 1.0 {
                self.pos -= 1.0;
                let next = self.pull_frame();
                self.window.push(&next);
            }
            self.window.read(self.pos, &mut self.frame);
            self.pos += self.step;
            self.frame_pos = 0;
        }
        let v = self.frame[self.frame_pos];
        self.frame_pos += 1;
        Some(v)
    }
}

impl Source for MicSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {

    /// La voie « Musique » lit le son capté au rythme du câble pendant que
    /// l'appli l'envoie au rythme de ton casque, un peu plus vite, par
    /// paquets irréguliers : ni trou ni débordement après le démarrage.
    fn shared_app_drift(minutes: u32) {
        let rate = 48_000u32;
        let buffer: SampleBuffer = Arc::new(Mutex::new(VecDeque::new()));
        let mut src = MicSource::with_counter(buffer.clone(), 2, rate, &crate::appshare::UNDERRUNS);
        let max_len = rate as usize / 5 * 2;
        let (u0, o0) = (
            crate::appshare::UNDERRUNS.load(Ordering::Relaxed),
            crate::appshare::OVERFLOWS.load(Ordering::Relaxed),
        );
        // L'appli joue 0,1 % trop vite ; paquets de 7 à 13 ms.
        let app_rate = rate as f64 * 1.001;
        let mut produced = 0.0f64;
        let mut phase = 0.0f64;
        let mut jitter = 7u32;
        let mut packet = Vec::new();
        let blocks = minutes as usize * 60 * 200;
        let mut checksum = 0.0f32;
        for b in 0..blocks {
            let now = (b + 1) as f64 * 0.005;
            while produced / app_rate < now - 0.004 {
                jitter = (jitter * 7 + 3) % 7 + 7;
                let n = (app_rate * jitter as f64 / 1000.0) as usize;
                packet.clear();
                for _ in 0..n {
                    let v = (phase.sin() * 0.3) as f32;
                    phase += 0.05;
                    packet.push(v);
                    packet.push(v);
                }
                crate::appshare::push(&buffer, &packet, max_len, 2);
                produced += n as f64;
            }
            for _ in 0..240 * 2 {
                checksum += src.next().unwrap().abs();
            }
        }
        let under = crate::appshare::UNDERRUNS.load(Ordering::Relaxed) - u0;
        let over = crate::appshare::OVERFLOWS.load(Ordering::Relaxed) - o0;
        assert!(checksum > 0.0);
        // Un seul manque permis : avant d'avoir 40 ms d'avance au départ.
        assert!(under <= 1 && over == 0, "{minutes} min : {under} manques, {over} débordements");
    }

    #[test]
    fn shared_app_has_no_gap_for_3_minutes_of_drift() {
        shared_app_drift(3);
    }

    /// 30 minutes : `cargo test --release -- --ignored shared_app_30`.
    #[test]
    #[ignore]
    fn shared_app_30_minutes_without_a_gap() {
        let t = Instant::now();
        shared_app_drift(30);
        // Coût du rattrapage de dérive (stéréo) : part d'un cœur.
        let cpu = t.elapsed().as_secs_f64() / (30.0 * 60.0) * 100.0;
        eprintln!("rattrapage de dérive stéréo : {cpu:.3} % d'un cœur");
        assert!(cpu < 2.0, "{cpu:.3} %");
    }

    #[test]
    fn mono_fold_survives_phase_inversion() {
        let rate = 48_000;
        let tone: Vec<f32> = (0..rate).flat_map(|i| {
            let v = (i as f32 * 0.05).sin() * 0.5;
            [v, -v] // canaux en opposition de phase
        }).collect();
        let src = rodio::buffer::SamplesBuffer::new(2, rate as u32, tone);
        let out: Vec<f32> = MonoSafe::new(src).collect();
        let tail = &out[out.len() / 2..];
        let rms = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt();
        // Un simple (G + D) / 2 donnerait du silence ; ici on garde le son.
        assert!(rms > 0.3, "rms {rms}");
        assert!(tail.chunks(2).all(|f| f[0] == f[1]));
    }

    use super::*;

    fn test_request(path: &std::path::Path) -> PlayRequest {
        PlayRequest {
            id: "son".into(),
            path: path.to_path_buf(),
            gain: 1.6,
            volume: 0.9,
            target_lufs: -28.0,
            start_ms: 120,
            end_ms: Some(1700),
            cuts: vec![crate::cuts::Cut { from_ms: 500, to_ms: 800 }],
            duration_ms: Some(1280),
            looping: false,
            keep_playing: false,
            fx: SoundFx::default(),
            end_fade_ms: 0,
            background: false,
        }
    }

    /// Un moteur avec un casque et un câble sans carte son : on lit les bus
    /// à la main.
    fn engine() -> (Engine, crate::mixer::BusSource, crate::mixer::BusSource) {
        let (monitor, heard) = Bus::new(2, 48_000);
        let (virt, sent) = Bus::new(2, 48_000);
        let engine = Engine {
            monitor: Some(Output { _stream: None, bus: monitor }),
            virt: Some(Output { _stream: None, bus: virt }),
            settings: Settings { master_volume: 0.8, monitor_volume: 0.5, ..Settings::default() },
            ..Engine::default()
        };
        (engine, heard, sent)
    }

    fn tone_file(name: &str, seconds: usize) -> PathBuf {
        let path = std::env::temp_dir().join(format!("sb-{name}-{}.wav", std::process::id()));
        let tone: Vec<f32> = (0..44_100 * seconds).flat_map(|i| [(i as f32 * 0.03).sin() * 0.3; 2]).collect();
        std::fs::write(&path, crate::calibration::wav_bytes_of(&tone, 2, 44_100)).unwrap();
        path
    }

    fn whole(path: &std::path::Path, seconds: u64) -> PlayRequest {
        PlayRequest { start_ms: 0, end_ms: None, cuts: vec![], duration_ms: Some(seconds * 1000), volume: 1.0, ..test_request(path) }
    }

    /// Volume du casque et de Discord du son en cours.
    fn volumes(e: &Engine) -> (f32, f32) {
        let p = &e.playing[0];
        (p.voices[0].volume(), p.voices[1].volume())
    }

    #[test]
    fn a_sound_is_heard_again_when_discord_volume_leaves_zero() {
        let path = tone_file("zero", 2);
        let (mut e, _h, _s) = engine();
        e.start(whole(&path, 2), false).unwrap();
        e.handle(Command::DiscordVolume(0.0));
        assert_eq!(volumes(&e), (0.5, 0.0));
        e.handle(Command::DiscordVolume(0.6));
        assert_eq!(volumes(&e), (0.5, 0.6));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn volume_changes_do_not_undo_each_other() {
        let path = tone_file("volumes", 2);
        let (mut e, _h, _s) = engine();
        e.start(PlayRequest { looping: true, background: true, ..whole(&path, 2) }, false).unwrap();
        let level = crate::mixer::BACKGROUND_LEVEL;
        let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5;
        // Volume du son réglé en direct, puis volume dans Discord : les deux comptent.
        e.handle(Command::SoundVolume("son".into(), 0.5));
        e.handle(Command::DiscordVolume(0.4));
        assert!(close(volumes(&e), (0.25 * level, 0.2 * level)), "{:?}", volumes(&e));
        // Casque coupé puis remis : toujours au niveau d'une musique de fond.
        e.handle(Command::MuteMonitor("son".into(), true));
        assert!(close(volumes(&e), (0.0, 0.2 * level)), "{:?}", volumes(&e));
        e.handle(Command::DiscordVolume(0.8));
        e.handle(Command::MuteMonitor("son".into(), false));
        assert!(close(volumes(&e), (0.25 * level, 0.4 * level)), "{:?}", volumes(&e));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn an_unexpected_error_does_not_kill_the_sound() {
        let (tx, rx) = mpsc::channel();
        let off = || Arc::new(AtomicBool::new(false));
        let (meter, share) = (off(), off());
        let engine = thread::spawn(move || run(rx, meter, share, |_| {}));
        tx.send(Command::Crash).unwrap();
        thread::sleep(Duration::from_millis(300));
        let (reply, answer) = mpsc::channel();
        assert!(tx.send(Command::ShareStatus(reply)).is_ok() && answer.recv_timeout(Duration::from_secs(2)).is_ok(), "le moteur s'est arrêté");
        drop(tx);
        engine.join().unwrap();
    }

    #[test]
    fn a_long_sound_with_effects_does_not_block_the_engine() {
        let path = tone_file("effets", 60);
        let (mut e, _h, _s) = engine();
        let fx = SoundFx { pitch: 3.0, echo: 0.5, ..SoundFx::default() };
        let t = Instant::now();
        e.handle(Command::Toggle(PlayRequest { fx, ..whole(&path, 60) }, None));
        let blocked = t.elapsed();
        eprintln!("moteur bloqué {blocked:?}");
        e.handle(Command::StopAll);
        assert!(blocked < Duration::from_millis(250), "moteur bloqué {blocked:?}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_sound_waiting_for_its_effects_starts_or_is_forgotten() {
        let path = tone_file("attente", 5);
        let (mut e, _h, _s) = engine();
        let fx = SoundFx { pitch: 3.0, ..SoundFx::default() };
        let req = PlayRequest { fx, ..whole(&path, 5) };
        let (tx, rx) = mpsc::channel();
        e.handle(Command::Toggle(req.clone(), Some(tx.clone())));
        for _ in 0..3000 {
            e.start_ready();
            if !e.playing.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(e.playing.len(), 1);
        assert_eq!(rx.recv().unwrap(), Ok(PlayOutcome::Started));
        // « Tout arrêter » pendant le calcul : le son ne part pas après coup.
        e.stop_all();
        e.cache.clear();
        e.handle(Command::Toggle(req, Some(tx)));
        e.handle(Command::StopAll);
        assert!(rx.recv_timeout(Duration::from_secs(1)).is_ok());
        assert!(e.rendering.is_empty() && e.playing.is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_stream_that_would_not_open_is_tried_again() {
        let (mut r, t0) = (Retry::default(), Instant::now());
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert!(!r.due(true, at(0)));
        assert!(!r.due(true, at(4)));
        assert!(r.due(true, at(5)));
        assert!(!r.due(true, at(14)));
        assert!(r.due(true, at(15)));
        // Revenu : la prochaine fois, on repart de 5 s.
        assert!(!r.due(false, at(16)));
        assert!(!r.due(true, at(17)));
        assert!(r.due(true, at(22)));

        // Le câble et le micro manquent, le casque marche : on ne touche pas au casque.
        let (mut e, _h, _s) = engine();
        e.virt = None;
        e.configured = true;
        e.settings.virtual_device = Some("un câble qui n'existe pas".into());
        e.settings.mic_enabled = true;
        assert_eq!(e.missing(), [false, true, false]);
        assert!(e.reopen_missing().is_none());
        assert!(e.monitor.is_some());
        let (virt, _source) = Bus::new(2, 48_000);
        e.virt = Some(Output { _stream: None, bus: virt });
        assert_eq!(e.missing(), [false, false, true]);
    }

    /// Mémoire privée du test, en Mo.
    #[cfg(target_os = "linux")]
    fn memory_mb() -> usize {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|l| l.starts_with("RssAnon")).unwrap();
        line.split_whitespace().nth(1).unwrap().parse::<usize>().unwrap() / 1024
    }

    /// Une musique de fond de 2 min ne reste pas décodée en mémoire (deux
    /// fois : casque et câble). Seul : `cargo test background_music -- --ignored`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn background_music_does_not_fill_the_memory() {
        let path = tone_file("fond", 120);
        let (mut e, mut h, mut s) = engine();
        let before = memory_mb();
        e.start(PlayRequest { looping: true, background: true, ..whole(&path, 120) }, false).unwrap();
        for _ in 0..125 * 48_000 * 2 {
            h.next();
            s.next();
        }
        let after = memory_mb();
        eprintln!("mémoire : {before} Mo avant, {after} Mo après 2 min de musique");
        assert!(after < before + 30, "{before} Mo puis {after} Mo");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_sound_read_from_memory_is_exactly_the_one_read_from_disk() {
        let dir = std::env::temp_dir().join(format!("sb-memoire-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("son.wav");
        let rate = 44_100;
        let tone: Vec<f32> = (0..rate * 2).flat_map(|i| {
            let v = (i as f32 * 0.03).sin() * 0.8;
            [v, v * 0.5]
        }).collect();
        std::fs::write(&path, crate::calibration::wav_bytes_of(&tone, 2, rate as u32)).unwrap();
        let req = test_request(&path);
        assert!(ready::fits(&req));

        // Avant : lu au fil de l'eau ; après : en mémoire, ou en cours de décodage.
        let disk: Vec<f32> = Resample::new(Leveler::new(passage(&req).unwrap(), Levels::of(&req)), 48_000).collect();
        let memory = ready::decode_all(passage(&req).unwrap());
        let from_memory: Vec<f32> =
            Resample::new(Leveler::new(RenderedSource::new(memory, false), Levels::of(&req)), 48_000).collect();
        let cache = ready::Cache::default();
        let p = ready::Progressive::start(passage(&req).unwrap(), ready::Key::of(&req), cache.clone());
        for _ in 0..400 {
            if cache.contains(&ready::Key::of(&req)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let progressive: Vec<f32> = Resample::new(Leveler::new(p.reader(false), Levels::of(&req)), 48_000).collect();
        assert!(disk.len() > 48_000);
        assert!(disk == from_memory, "mémoire : {} contre {} échantillons", from_memory.len(), disk.len());
        assert!(disk == progressive, "décodage en cours : {} contre {}", progressive.len(), disk.len());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn long_sounds_and_effects_keep_their_own_path() {
        let req = test_request(std::path::Path::new("x.wav"));
        assert!(ready::fits(&PlayRequest { looping: true, ..req.clone() }));
        assert!(!ready::fits(&PlayRequest { duration_ms: Some(ready::SHORT_MS + 1), ..req.clone() }));
        assert!(!ready::fits(&PlayRequest { duration_ms: None, ..req.clone() }));
        assert!(!ready::fits(&PlayRequest { fx: SoundFx { echo: 0.5, ..SoundFx::default() }, ..req }));
    }

    #[test]
    fn a_stream_that_stops_is_reopened_once_then_with_growing_waits() {
        let mut h = Health::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // Casque et câble avancent, le micro reste bloqué à 7.
        assert_eq!(h.check([Some(1), Some(1), Some(7)], at(0)), None);
        assert_eq!(h.check([Some(50), Some(50), Some(7)], at(1000)), None);
        assert_eq!(h.check([Some(100), Some(100), Some(7)], at(2100)), Some(2));
        assert!(h.may_reopen(at(2100)));
        // Toujours bloqué juste après : on attend 5 s avant de réessayer…
        assert!(!h.may_reopen(at(3000)));
        assert!(h.may_reopen(at(7200)));
        // … puis 10 s.
        assert!(!h.may_reopen(at(15000)));
        assert!(h.may_reopen(at(17300)));
    }

    #[test]
    fn streams_that_keep_moving_are_never_reopened() {
        let mut h = Health::default();
        let t0 = Instant::now();
        for i in 0..100u64 {
            // Même au repos, chaque sortie avance (blocs de silence).
            assert_eq!(h.check([Some(i), Some(i * 2), None], t0 + Duration::from_millis(i * 100)), None);
        }
    }

    #[test]
    fn a_closed_stream_is_not_a_stalled_one() {
        let mut h = Health::default();
        let t0 = Instant::now();
        assert_eq!(h.check([Some(1), None, None], t0), None);
        assert_eq!(h.check([None, None, None], t0 + Duration::from_secs(10)), None);
        // Rouvert : son temps repart de zéro.
        assert_eq!(h.check([Some(1), None, None], t0 + Duration::from_secs(11)), None);
        assert_eq!(h.check([Some(1), None, None], t0 + Duration::from_secs(12)), None);
    }

    #[test]
    fn after_a_quiet_minute_the_next_cut_is_fixed_at_once() {
        let mut h = Health::default();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        h.check([Some(1), None, None], at(0));
        assert_eq!(h.check([Some(1), None, None], at(3)), Some(0));
        assert!(h.may_reopen(at(3)));
        h.reset_streams();
        for s in 4..70 {
            assert_eq!(h.check([Some(s), None, None], at(s)), None);
        }
        assert_eq!(h.check([Some(69), None, None], at(72)), Some(0));
        assert!(h.may_reopen(at(72)));
    }

    #[test]
    fn learned_voice_level_only_fits_the_microphone_it_was_measured_on() {
        let learned = |device: Option<&str>, speech_db| crate::config::MicLearned { device: device.map(str::to_string), speech_db };
        assert!(learned_fits(&learned(Some("Micro USB"), -30.0), Some("Micro USB")));
        // Micro par défaut changé dans Windows : l'ancien niveau ne sert pas.
        assert!(!learned_fits(&learned(Some("Micro USB"), -30.0), Some("Casque Bluetooth")));
        // Gardé sans nom (réglage « par défaut ») : on ne sait pas d'où il vient.
        assert!(!learned_fits(&learned(None, -30.0), Some("Micro USB")));
        assert!(!learned_fits(&learned(None, -30.0), None));
        assert!(!learned_fits(&learned(Some("Micro USB"), -60.0), Some("Micro USB")));
    }
    use rodio::buffer::SamplesBuffer;

    #[test]
    fn leveler_keeps_length_and_caps_peaks_without_clipping_overs() {
        // Stéréo 44,1 kHz avec des crêtes au-dessus de 0 dBFS (comme un MP3
        // poussé fort) : rien n'est écrêté, tout passe sous le plafond, et le
        // son garde exactement sa durée (boucles sans blanc).
        let data: Vec<f32> = (0..44_100).flat_map(|i| {
            let v = (i as f32 * 0.03).sin() * 1.3;
            [v, -v]
        }).collect();
        let len = data.len();
        let levels = Levels { gain: 1.0, volume: 1.0, target_lufs: -28.0 };
        let ceiling = levels.ceiling();
        assert!((ceiling - 0.56).abs() < 0.01);
        let out: Vec<f32> = Leveler::new(SamplesBuffer::new(2, 44_100, data), levels).collect();
        assert_eq!(out.len(), len);
        let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak <= ceiling + 1e-4, "peak {peak}");
        assert!(peak > ceiling * 0.9);
    }

    #[test]
    fn volume_slider_is_not_eaten_by_the_compressor() {
        // Un son déjà au-dessus du seuil du compresseur : 200 % doit donner
        // vraiment +6 dB (avant : à peine +2 dB).
        let tone = |volume: f32| {
            let data: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.05).sin() * 0.2).collect();
            let levels = Levels { gain: 1.0, volume, target_lufs: -28.0 };
            let out: Vec<f32> = Leveler::new(SamplesBuffer::new(1, 44_100, data), levels).collect();
            (out[22_050..].iter().map(|v| v * v).sum::<f32>() / 22_050.0).sqrt()
        };
        let db = 20.0 * (tone(2.0) / tone(1.0)).log10();
        assert!((db - 6.0).abs() < 0.5, "{db}");
    }

    #[test]
    fn resample_keeps_float_precision() {
        // Un son très faible (-100 dBFS) n'est plus arrondi à zéro.
        let data: Vec<f32> = (0..4410).map(|i| (i as f32 * 0.1).sin() * 1e-5).collect();
        let out: Vec<f32> = Resample::new(SamplesBuffer::new(1, 44_100, data), 48_000).collect();
        let peak = out[100..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.5e-5 && peak < 2e-5, "{peak}");
    }
}
