//! Mot magique : tu dis un mot (ou quelques mots) au micro et le son part.
//!
//! La reconnaissance tourne sur le PC, hors ligne, avec Vosk (petit modèle
//! français, environ 40 Mo). Elle ne cherche que les mots choisis : tout le
//! reste de ce que tu dis est classé « inconnu » et jamais gardé. Un mot
//! n'est retenu que si Vosk en est presque sûr (`MIN_CONF`), pour éviter
//! qu'une phrase qui y ressemble lance le son.
//!
//! Ce fichier ne connaît ni l'appli ni Tauri : il reçoit la voix nettoyée
//! (mono 48 kHz, celle qui part dans Discord) et dit quel son a été appelé.
//! Le lancement, l'installation et les réglages sont dans `magic_watch.rs`.

use libloading::Library;
use std::ffi::{c_char, c_float, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Sous ce niveau de confiance (0–1), un mot entendu est ignoré. Mesuré sur
/// de vraies voix : les bons mots sortent à 0,94–1,0, les ressemblances
/// (« ceci est » pris pour « surprise ») vers 0,65.
pub const MIN_CONF: f64 = 0.85;
/// Un même mot répété ne relance pas le son tout de suite.
const COOLDOWN: Duration = Duration::from_secs(2);
/// Vosk travaille en 16 kHz ; la voix arrive en 48 kHz.
const RATE: f32 = 16_000.0;
const DECIMATE: usize = 3;
/// Silence parfait au-delà duquel la voix n'est plus transmise (2 s).
const SILENCE_SKIP: usize = 2 * 48_000;

/// Ce que reçoit le fil d'écoute.
pub enum Msg {
    Audio(Vec<f32>),
    /// Nouvelle liste de mots : (id du son, mot ou phrase).
    Words(Vec<(String, String)>),
}

/// Branché par le fil d'écoute ; le fil du micro y dépose sa voix.
static TAP: Mutex<Option<SyncSender<Msg>>> = Mutex::new(None);
/// Réglage éteint : le fil du micro ne touche même pas au verrou.
static LISTENING: AtomicBool = AtomicBool::new(false);
/// Échantillons de silence parfait d'affilée (seul le fil du micro y écrit).
static ZEROS: AtomicUsize = AtomicUsize::new(0);

/// Appelé par le fil du micro avec la voix nettoyée. Ne bloque jamais : si
/// l'écoute est en retard, le morceau est perdu (pas le son dans Discord).
pub fn feed(samples: &[f32]) {
    if !LISTENING.load(Ordering::Relaxed) || samples.is_empty() {
        return;
    }
    // Après 2 s de silence parfait (porte de voix fermée, micro coupé),
    // Vosk a fini sa phrase : rien à copier ni à analyser.
    if samples.iter().all(|&s| s == 0.0) {
        if ZEROS.fetch_add(samples.len(), Ordering::Relaxed) > SILENCE_SKIP {
            return;
        }
    } else {
        ZEROS.store(0, Ordering::Relaxed);
    }
    let Ok(tap) = TAP.try_lock() else { return };
    if let Some(tx) = tap.as_ref() {
        let _ = tx.try_send(Msg::Audio(samples.to_vec()));
    }
}

pub fn set_tap(tx: Option<SyncSender<Msg>>) {
    let mut tap = TAP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    LISTENING.store(tx.is_some(), Ordering::Relaxed);
    *tap = tx;
}

/// Mots d'un mot magique, comme Vosk les écrit : minuscules, apostrophe
/// droite, sans ponctuation autour.
pub fn normalize(phrase: &str) -> Vec<String> {
    phrase
        .to_lowercase()
        .replace(['’', '`'], "'")
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '!' | '?' | ';' | ':' | '"' | '«' | '»'))
        .map(|w| w.trim_matches(|c: char| c == '\'' || c == '-'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Grammaire Vosk : les phrases cherchées, plus « [unk] » pour tout le reste.
pub fn grammar(phrases: &[Vec<String>]) -> String {
    let mut list: Vec<String> = phrases.iter().map(|p| p.join(" ")).collect();
    list.sort();
    list.dedup();
    list.push("[unk]".into());
    serde_json::to_string(&list).unwrap_or_else(|_| "[\"[unk]\"]".into())
}

/// Le son appelé dans un résultat de Vosk (`{"result":[{"word","conf"}…]}`) :
/// tous les mots de la phrase, à la suite et chacun sûr à `MIN_CONF`. La
/// phrase la plus longue gagne (« super » et « super mario »).
pub fn heard<'a>(result: &str, phrases: &'a [(String, Vec<String>)]) -> Option<&'a str> {
    let v: serde_json::Value = serde_json::from_str(result).ok()?;
    let words: Vec<(&str, f64)> = v
        .get("result")?
        .as_array()?
        .iter()
        .filter_map(|w| Some((w.get("word")?.as_str()?, w.get("conf")?.as_f64()?)))
        .collect();
    phrases
        .iter()
        .filter(|(_, p)| !p.is_empty() && p.len() <= words.len())
        .filter(|(_, p)| {
            words.windows(p.len()).any(|win| win.iter().zip(p).all(|((w, c), want)| w == want && *c >= MIN_CONF))
        })
        .max_by_key(|(_, p)| p.len())
        .map(|(id, _)| id.as_str())
}

/// Passe de 48 kHz (−1..1) à 16 kHz à l'échelle 16 bits attendue par Vosk.
/// Moyenne de 3 échantillons : assez pour une voix (rien d'utile au-dessus
/// de 8 kHz pour reconnaître un mot).
#[derive(Default)]
pub struct Down {
    acc: f32,
    n: usize,
}

impl Down {
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &s in input {
            self.acc += s;
            self.n += 1;
            if self.n == DECIMATE {
                out.push((self.acc / DECIMATE as f32 * 32767.0).clamp(-32768.0, 32767.0));
                self.acc = 0.0;
                self.n = 0;
            }
        }
    }
}

// ---------- Vosk (libvosk chargée à la demande) ----------

type ModelNew = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type ModelFree = unsafe extern "C" fn(*mut c_void);
type FindWord = unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int;
type RecNewGrm = unsafe extern "C" fn(*mut c_void, c_float, *const c_char) -> *mut c_void;
type RecSetWords = unsafe extern "C" fn(*mut c_void, c_int);
type RecAccept = unsafe extern "C" fn(*mut c_void, *const c_float, c_int) -> c_int;
type RecResult = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type RecFree = unsafe extern "C" fn(*mut c_void);
type SetLog = unsafe extern "C" fn(c_int);

struct Api {
    model_new: ModelNew,
    model_free: ModelFree,
    find_word: FindWord,
    rec_new_grm: RecNewGrm,
    rec_set_words: RecSetWords,
    rec_accept: RecAccept,
    rec_result: RecResult,
    rec_free: RecFree,
}

/// La bibliothèque reste chargée jusqu'à la fermeture de l'appli (la
/// décharger pendant qu'un fil s'en sert planterait tout).
static LIB: Mutex<Option<&'static Library>> = Mutex::new(None);

fn load_lib(path: &Path) -> Result<&'static Library, String> {
    let mut slot = LIB.lock().map_err(|e| e.to_string())?;
    if let Some(lib) = *slot {
        return Ok(lib);
    }
    // Ses DLL (libstdc++…) sont dans le même dossier : Windows doit les
    // chercher là, pas à côté de Soundboard.exe.
    #[cfg(windows)]
    let lib: Library = unsafe {
        libloading::os::windows::Library::load_with_flags(path, libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH)
    }
    .map(Into::into)
    .map_err(|e| e.to_string())?;
    #[cfg(not(windows))]
    let lib = unsafe { Library::new(path) }.map_err(|e| e.to_string())?;
    let lib: &'static Library = Box::leak(Box::new(lib));
    *slot = Some(lib);
    Ok(lib)
}

fn api(lib: &'static Library) -> Result<Api, String> {
    unsafe {
        macro_rules! sym {
            ($name:literal) => {
                *lib.get(concat!($name, "\0").as_bytes()).map_err(|e| format!("{}: {e}", $name))?
            };
        }
        let set_log: SetLog = sym!("vosk_set_log_level");
        set_log(-1);
        Ok(Api {
            model_new: sym!("vosk_model_new"),
            model_free: sym!("vosk_model_free"),
            find_word: sym!("vosk_model_find_word"),
            rec_new_grm: sym!("vosk_recognizer_new_grm"),
            rec_set_words: sym!("vosk_recognizer_set_words"),
            rec_accept: sym!("vosk_recognizer_accept_waveform_f"),
            rec_result: sym!("vosk_recognizer_result"),
            rec_free: sym!("vosk_recognizer_free"),
        })
    }
}

/// Modèle de langue chargé (environ 100 Mo de mémoire), rendu à Windows
/// quand l'écoute s'arrête.
pub struct Model {
    api: Api,
    ptr: *mut c_void,
}

// Vosk accepte qu'un modèle serve depuis un autre fil.
unsafe impl Send for Model {}

impl Model {
    pub fn load(lib_path: &Path, model_dir: &Path) -> Result<Model, String> {
        let api = api(load_lib(lib_path)?)?;
        let path = CString::new(native_path(model_dir)?).map_err(|e| e.to_string())?;
        let ptr = unsafe { (api.model_new)(path.as_ptr()) };
        if ptr.is_null() {
            return Err("modèle de reconnaissance illisible".into());
        }
        Ok(Model { api, ptr })
    }

    /// Le mot existe-t-il dans le vocabulaire du modèle ?
    pub fn knows(&self, word: &str) -> bool {
        let Ok(w) = CString::new(word) else { return false };
        unsafe { (self.api.find_word)(self.ptr, w.as_ptr()) >= 0 }
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        unsafe { (self.api.model_free)(self.ptr) }
    }
}

struct Recognizer<'m> {
    model: &'m Model,
    ptr: *mut c_void,
}

impl<'m> Recognizer<'m> {
    fn new(model: &'m Model, grammar: &str) -> Option<Self> {
        let g = CString::new(grammar).ok()?;
        let ptr = unsafe { (model.api.rec_new_grm)(model.ptr, RATE, g.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        unsafe { (model.api.rec_set_words)(ptr, 1) };
        Some(Recognizer { model, ptr })
    }

    /// Vrai quand une phrase est finie : `result()` la donne.
    fn accept(&mut self, samples: &[f32]) -> bool {
        unsafe { (self.model.api.rec_accept)(self.ptr, samples.as_ptr(), samples.len() as c_int) == 1 }
    }

    fn result(&mut self) -> String {
        let p = unsafe { (self.model.api.rec_result)(self.ptr) };
        if p.is_null() {
            return String::new();
        }
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

impl Drop for Recognizer<'_> {
    fn drop(&mut self) {
        unsafe { (self.model.api.rec_free)(self.ptr) }
    }
}

/// Chemin tel que Vosk l'ouvre sous Windows (page de code du système, pas
/// UTF-8) : un dossier « C:\Users\Sébastien\… » serait introuvable sinon. On
/// prend le nom court 8.3 s'il existe, puis la page de code de Windows.
#[cfg(windows)]
fn native_path(path: &Path) -> Result<Vec<u8>, String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows::core::PCWSTR;
    use windows::Win32::Globalization::{WideCharToMultiByte, CP_ACP};
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut short = vec![0u16; 1024];
    let n = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut short)) } as usize;
    let chosen: Vec<u16> = if n > 0 && n < short.len() { short[..n].to_vec() } else { wide[..wide.len() - 1].to_vec() };
    if chosen.iter().all(|&c| c < 0x80) {
        return Ok(std::ffi::OsString::from_wide(&chosen).to_string_lossy().into_owned().into_bytes());
    }
    let mut lossy = windows::core::BOOL(0);
    let len = unsafe { WideCharToMultiByte(CP_ACP, 0, &chosen, None, None, Some(&mut lossy)) };
    let mut out = vec![0u8; len.max(0) as usize];
    unsafe { WideCharToMultiByte(CP_ACP, 0, &chosen, Some(&mut out), None, None) };
    if len <= 0 || lossy.as_bool() {
        return Err("le dossier de l'appli a un nom que la reconnaissance vocale ne sait pas ouvrir".into());
    }
    Ok(out)
}

#[cfg(not(windows))]
fn native_path(path: &Path) -> Result<Vec<u8>, String> {
    Ok(path.to_string_lossy().into_owned().into_bytes())
}

/// Fin de phrase plus tôt que le réglage d'origine du modèle (0,5 s de
/// silence après un mot cherché) : le son part ~0,2 s plus vite, sans
/// changer ce qui est reconnu (vérifié sur de vraies voix).
pub fn faster_endpoint(conf: &str) -> String {
    conf.lines()
        .map(|l| match l.split_once('=') {
            Some(("--endpoint.rule2.min-trailing-silence", _)) => "--endpoint.rule2.min-trailing-silence=0.3",
            Some(("--endpoint.rule3.min-trailing-silence", _)) => "--endpoint.rule3.min-trailing-silence=0.6",
            _ => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Ce que l'écoute dit à l'appli.
pub enum Event<'a> {
    /// Mots retenus (`known`) ; ceux de `unknown` ne sont pas dans le
    /// vocabulaire : leurs sons ne partiront pas.
    Words { known: usize, unknown: Vec<String> },
    /// Le son `id` a été appelé.
    Heard(&'a str),
}

/// Écoute jusqu'à ce que le fil du micro et l'appli lâchent le canal.
pub fn listen(model: &Model, rx: Receiver<Msg>, mut on_event: impl FnMut(Event)) {
    let mut phrases: Vec<(String, Vec<String>)> = Vec::new();
    let mut rec: Option<Recognizer> = None;
    let mut down = Down::default();
    let mut buf = Vec::new();
    let mut last_hit: Option<Instant> = None;
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Words(list) => {
                let mut unknown = Vec::new();
                phrases = list
                    .into_iter()
                    .filter_map(|(id, phrase)| {
                        let words = normalize(&phrase);
                        let missing: Vec<&String> = words.iter().filter(|w| !model.knows(w)).collect();
                        if !missing.is_empty() {
                            unknown.extend(missing.into_iter().cloned());
                            return None;
                        }
                        (!words.is_empty()).then_some((id, words))
                    })
                    .collect();
                unknown.sort();
                unknown.dedup();
                on_event(Event::Words { known: phrases.len(), unknown });
                let list: Vec<Vec<String>> = phrases.iter().map(|(_, p)| p.clone()).collect();
                rec = if phrases.is_empty() { None } else { Recognizer::new(model, &grammar(&list)) };
            }
            Msg::Audio(samples) => {
                let Some(r) = rec.as_mut().filter(|_| !samples.is_empty()) else { continue };
                buf.clear();
                down.push(&samples, &mut buf);
                if !r.accept(&buf) {
                    continue;
                }
                let result = r.result();
                if let Some(id) = heard(&result, &phrases) {
                    if last_hit.is_none_or(|t| t.elapsed() >= COOLDOWN) {
                        last_hit = Some(Instant::now());
                        on_event(Event::Heard(id));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, s: &str) -> (String, Vec<String>) {
        (id.into(), normalize(s))
    }

    #[test]
    fn normalise_comme_vosk() {
        assert_eq!(normalize("  C’est LA fête ! "), vec!["c'est", "la", "fête"]);
        assert_eq!(normalize("« Banane »"), vec!["banane"]);
        assert!(normalize(" ?! ").is_empty());
    }

    #[test]
    fn grammaire_avec_inconnu() {
        let g = grammar(&[normalize("banane"), normalize("la fête"), normalize("banane")]);
        assert_eq!(g, r#"["banane","la fête","[unk]"]"#);
    }

    #[test]
    fn mot_sur_seulement() {
        let phrases = [p("a", "surprise"), p("b", "discord")];
        let sure = r#"{"result":[{"conf":1.0,"word":"[unk]"},{"conf":0.97,"word":"discord"}],"text":"[unk] discord"}"#;
        assert_eq!(heard(sure, &phrases), Some("b"));
        let doubt = r#"{"result":[{"conf":0.65,"word":"surprise"}],"text":"surprise"}"#;
        assert_eq!(heard(doubt, &phrases), None);
        assert_eq!(heard(r#"{"text":""}"#, &phrases), None);
    }

    #[test]
    fn phrase_entiere_et_plus_longue() {
        let phrases = [p("court", "super"), p("long", "super mario")];
        let r = r#"{"result":[{"conf":0.99,"word":"super"},{"conf":0.95,"word":"mario"}]}"#;
        assert_eq!(heard(r, &phrases), Some("long"));
        let r = r#"{"result":[{"conf":0.99,"word":"super"},{"conf":1.0,"word":"[unk]"}]}"#;
        assert_eq!(heard(r, &phrases), Some("court"));
        let r = r#"{"result":[{"conf":0.99,"word":"mario"},{"conf":0.99,"word":"super"}]}"#;
        assert_eq!(heard(r, &[p("long", "super mario")]), None);
    }

    #[test]
    fn fin_de_phrase_plus_rapide() {
        let conf = "--beam=13.0\n--endpoint.rule2.min-trailing-silence=0.5\n--endpoint.rule3.min-trailing-silence=1.0\n--endpoint.rule4.min-trailing-silence=2.0\n";
        let out = faster_endpoint(conf);
        assert!(out.contains("rule2.min-trailing-silence=0.3\n") && out.contains("rule3.min-trailing-silence=0.6\n"));
        assert!(out.contains("--beam=13.0\n") && out.contains("rule4.min-trailing-silence=2.0\n"));
    }

    #[test]
    fn passe_en_16_khz() {
        let mut d = Down::default();
        let mut out = Vec::new();
        d.push(&[0.5, 0.5], &mut out);
        assert!(out.is_empty());
        d.push(&[0.5, 1.0, 1.0, 1.0, 0.0], &mut out);
        assert_eq!(out.len(), 2);
        assert!((out[0] - 0.5 * 32767.0).abs() < 1.0);
        assert!((out[1] - 32767.0).abs() < 1.0);
    }
}
