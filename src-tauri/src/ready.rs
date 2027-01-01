//! Sons prêts en mémoire.
//!
//! Avant, chaque son était lu sur le disque au fil de la lecture, dans le
//! fil audio de Windows, et deux fois (casque et câble) : si le disque ou
//! l'antivirus faisait attendre une lecture (chargement d'un jeu…), le fil
//! audio attendait aussi, et ça craquait.
//!
//! Maintenant, un son court (30 s au plus) est décodé une seule fois, hors
//! du fil audio, et le casque et le câble lisent la même copie en mémoire :
//! - la première fois, le début (100 ms) est décodé tout de suite et la
//!   suite dans un fil à part, des centaines de fois plus vite que la
//!   lecture : le son part aussi vite qu'avant ;
//! - les fois suivantes, il est déjà là.
//!
//! Le même cache garde les sons avec effets (calculés en entier). Au plus
//! ~64 Mo ; les plus anciens partent en premier.

use crate::audio::PlayRequest;
use crate::sound_fx::Rendered;
use rodio::Source;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Au-delà, un son est lu au fil de l'eau depuis le disque (mémoire).
pub const SHORT_MS: u64 = 30_000;
const MAX_ENTRIES: usize = 64;
/// ~64 Mo d'échantillons.
const MAX_SAMPLES: usize = 16 << 20;
/// La préparation au démarrage n'occupe pas plus de la moitié du cache.
pub const PREPARE_SAMPLES: usize = MAX_SAMPLES / 2;
/// Début décodé tout de suite, avant de lancer le son (en secondes).
const FIRST_PART: f32 = 0.1;
/// Taille des morceaux décodés ensuite (en secondes).
const CHUNK_PART: f32 = 0.5;

/// Le son a manqué en cours de lecture (décodage plus lent que la lecture :
/// ne devrait jamais arriver). Pour le diagnostic.
pub static LATE: AtomicU64 = AtomicU64::new(0);

/// Tout ce qui change les échantillons d'un son préparé.
#[derive(PartialEq, Clone, Debug)]
pub struct Key {
    path: PathBuf,
    /// Taille et date du fichier : un fichier remplacé est relu.
    stamp: Option<(u64, SystemTime)>,
    start_ms: u64,
    end_ms: Option<u64>,
    cuts: Vec<crate::cuts::Cut>,
    looping: bool,
    fx: crate::sound_fx::SoundFx,
    end_fade_ms: u32,
    duration_ms: Option<u64>,
}

impl Key {
    pub fn of(req: &PlayRequest) -> Self {
        let stamp = std::fs::metadata(&req.path).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
        Self {
            path: req.path.clone(),
            stamp,
            start_ms: req.start_ms,
            end_ms: req.end_ms,
            cuts: req.cuts.clone(),
            looping: req.looping,
            fx: req.fx,
            end_fade_ms: req.end_fade_ms,
            duration_ms: req.duration_ms,
        }
    }
}

/// Un son court sans effets se prépare en mémoire (en boucle aussi) ; les
/// autres sont décodés au fil de la lecture (voir `Streamed`).
pub fn fits(req: &PlayRequest) -> bool {
    req.fx.is_neutral() && req.duration_ms.is_some_and(|ms| ms <= SHORT_MS)
}

/// Sons prêts, partagés entre le moteur et la préparation en tâche de fond.
#[derive(Clone, Default)]
pub struct Cache(Arc<Mutex<VecDeque<(Key, Rendered)>>>);

impl Cache {
    pub fn get(&self, key: &Key) -> Option<Rendered> {
        let mut entries = self.0.lock().ok()?;
        let i = entries.iter().position(|(k, _)| k == key)?;
        let entry = entries.remove(i)?;
        let sound = entry.1.clone();
        entries.push_back(entry);
        Some(sound)
    }

    pub fn contains(&self, key: &Key) -> bool {
        self.0.lock().is_ok_and(|e| e.iter().any(|(k, _)| k == key))
    }

    /// Place prise par un son déjà prêt.
    pub fn len_of(&self, key: &Key) -> Option<usize> {
        self.0.lock().ok()?.iter().find(|(k, _)| k == key).map(|(_, r)| r.data.len())
    }

    pub fn put(&self, key: Key, sound: Rendered) {
        if sound.data.len() > MAX_SAMPLES {
            return;
        }
        let Ok(mut entries) = self.0.lock() else { return };
        entries.retain(|(k, _)| *k != key);
        let mut total: usize = entries.iter().map(|(_, r)| r.data.len()).sum::<usize>() + sound.data.len();
        while total > MAX_SAMPLES || entries.len() >= MAX_ENTRIES {
            let Some((_, old)) = entries.pop_front() else { break };
            total -= old.data.len();
        }
        entries.push_back((key, sound));
    }

    pub fn is_empty(&self) -> bool {
        self.0.lock().map_or(true, |e| e.is_empty())
    }

    pub fn clear(&self) {
        if let Ok(mut entries) = self.0.lock() {
            *entries = VecDeque::new();
        }
    }

    #[cfg(test)]
    pub fn samples(&self) -> usize {
        self.0.lock().map_or(0, |e| e.iter().map(|(_, r)| r.data.len()).sum())
    }
}

/// Décode tout le son d'un coup (préparation en tâche de fond).
pub fn decode_all(source: impl Source<Item = f32>) -> Rendered {
    let channels = source.channels().max(1);
    let rate = source.sample_rate().max(1);
    let data: Vec<f32> = source.collect();
    Rendered { data: data.into(), channels, rate }
}

struct Shared {
    chunks: Mutex<Vec<Arc<[f32]>>>,
    done: AtomicBool,
}

/// Un son en cours de décodage, lisible pendant qu'il se remplit.
pub struct Progressive {
    shared: Arc<Shared>,
    channels: u16,
    rate: u32,
}

impl Progressive {
    /// Décode le début tout de suite, la suite dans un fil à part. Une fois
    /// fini, le son entier va dans `cache` pour les fois suivantes.
    pub fn start(mut source: impl Source<Item = f32> + Send + 'static, key: Key, cache: Cache) -> Self {
        let channels = source.channels().max(1);
        let rate = source.sample_rate().max(1);
        let frame = channels as usize;
        let part = |seconds: f32| ((rate as f32 * seconds) as usize).max(1) * frame;
        let first_len = part(FIRST_PART);
        let first: Vec<f32> = source.by_ref().take(first_len).collect();
        let finished = first.len() < first_len;
        let shared = Arc::new(Shared { chunks: Mutex::new(vec![first.into()]), done: AtomicBool::new(finished) });
        let this = Self { shared: shared.clone(), channels, rate };
        let keep = move |shared: &Shared| {
            let chunks = shared.chunks.lock().map(|c| c.clone()).unwrap_or_default();
            let data: Vec<f32> = chunks.iter().flat_map(|c| c.iter().copied()).collect();
            cache.put(key, Rendered { data: data.into(), channels, rate });
        };
        if finished {
            keep(&shared);
            return this;
        }
        let chunk_len = part(CHUNK_PART);
        let spawned = std::thread::Builder::new().name("decode".into()).spawn(move || {
            loop {
                let chunk: Vec<f32> = source.by_ref().take(chunk_len).collect();
                let last = chunk.len() < chunk_len;
                if !chunk.is_empty() {
                    if let Ok(mut chunks) = shared.chunks.lock() {
                        chunks.push(chunk.into());
                    }
                }
                if last {
                    break;
                }
            }
            shared.done.store(true, Ordering::Release);
            keep(&shared);
        });
        if spawned.is_err() {
            // Sans fil : le son s'arrête après son début plutôt que de bloquer.
            this.shared.done.store(true, Ordering::Release);
        }
        this
    }

    pub fn reader(&self, looping: bool) -> ProgressiveSource {
        let first = self.shared.chunks.lock().ok().and_then(|c| c.first().cloned()).unwrap_or_else(|| Arc::from([]));
        ProgressiveSource { shared: self.shared.clone(), chunk: first, index: 0, pos: 0, silence: 0, looping, channels: self.channels, rate: self.rate }
    }
}

/// Lecture d'un son en cours de décodage (casque ou câble).
pub struct ProgressiveSource {
    shared: Arc<Shared>,
    chunk: Arc<[f32]>,
    index: usize,
    pos: usize,
    /// Échantillons de silence encore à rendre pour finir une trame.
    silence: usize,
    /// Repart du début une fois arrivé au bout.
    looping: bool,
    channels: u16,
    rate: u32,
}

impl ProgressiveSource {
    /// Revient au premier morceau ; faux si le son est vide.
    fn rewind(&mut self) -> bool {
        let first = self.shared.chunks.lock().ok().and_then(|c| c.first().cloned());
        let Some(first) = first.filter(|c| !c.is_empty()) else { return false };
        (self.chunk, self.index, self.pos) = (first, 0, 0);
        true
    }

    fn following_chunk(&self) -> Option<Arc<[f32]>> {
        self.shared.chunks.lock().ok().and_then(|c| c.get(self.index + 1).cloned())
    }
}

impl Iterator for ProgressiveSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.silence > 0 {
            self.silence -= 1;
            return Some(0.0);
        }
        loop {
            if let Some(&v) = self.chunk.get(self.pos) {
                self.pos += 1;
                return Some(v);
            }
            let next = match self.following_chunk() {
                Some(c) => Some(c),
                // Fini : un dernier morceau a pu arriver juste avant.
                None if self.shared.done.load(Ordering::Acquire) => match self.following_chunk() {
                    Some(c) => Some(c),
                    None if self.looping && self.rewind() => continue,
                    None => return None,
                },
                None => None,
            };
            match next {
                Some(c) => {
                    self.index += 1;
                    self.chunk = c;
                    self.pos = 0;
                }
                None => {
                    // Pas encore décodé : une trame de silence (les morceaux
                    // finissent tous sur une trame entière), sans attendre.
                    LATE.fetch_add(1, Ordering::Relaxed);
                    self.silence = self.channels as usize - 1;
                    return Some(0.0);
                }
            }
        }
    }
}

impl Source for ProgressiveSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Morceaux gardés d'avance par `Streamed` (en secondes).
const AHEAD: f32 = 6.0;
/// Un lecteur plus en retard que ça (sortie coupée par Windows) n'empêche
/// plus de libérer les morceaux déjà lus (en secondes).
const BEHIND: f32 = 6.0;

/// Un son long ou une musique de fond, décodé une seule fois hors du fil
/// audio de Windows, quelques secondes avant d'être entendu.
///
/// Avant, il était décodé deux fois (casque et câble) dans le fil audio, et
/// une musique en boucle restait décodée en entier en mémoire, deux fois
/// aussi : environ 40 Mo par minute de musique.
pub struct Streamed {
    shared: Arc<Window>,
    channels: u16,
    rate: u32,
}

struct Window {
    state: Mutex<WindowState>,
    done: AtomicBool,
    /// Le fil qui décode, réveillé quand un morceau est lu.
    decoder: std::sync::OnceLock<std::thread::Thread>,
}

#[derive(Default)]
struct WindowState {
    chunks: VecDeque<Arc<[f32]>>,
    /// Numéro du premier morceau gardé.
    base: usize,
    /// Morceau en cours de chaque lecteur (`None` : lecteur parti).
    readers: Vec<Option<usize>>,
}

impl WindowState {
    /// Oublie ce que tout le monde a lu. Renvoie l'avance sur le lecteur le
    /// plus avancé, en morceaux ; `None` s'il n'y a plus de lecteur.
    fn trim(&mut self, behind: usize) -> Option<usize> {
        let first = self.readers.iter().flatten().max().copied()?;
        let last = self.readers.iter().flatten().min().copied()?;
        let keep = last.max(first.saturating_sub(behind));
        while self.base < keep && self.chunks.pop_front().is_some() {
            self.base += 1;
        }
        Some((self.base + self.chunks.len()).saturating_sub(first))
    }
}

impl Streamed {
    /// `again` rouvre le son au début quand il est en boucle.
    pub fn start<S, F>(mut source: S, mut again: Option<F>) -> Self
    where
        S: Source<Item = f32> + Send + 'static,
        F: FnMut() -> Option<S> + Send + 'static,
    {
        let channels = source.channels().max(1);
        let rate = source.sample_rate().max(1);
        let frame = channels as usize;
        let part = |seconds: f32| ((rate as f32 * seconds) as usize).max(1) * frame;
        let first: Vec<f32> = source.by_ref().take(part(FIRST_PART)).collect();
        let state = WindowState { chunks: VecDeque::from([first.into()]), ..Default::default() };
        let shared = Arc::new(Window { state: Mutex::new(state), done: AtomicBool::new(false), decoder: Default::default() });
        let this = Self { shared: shared.clone(), channels, rate };
        let chunk_len = part(CHUNK_PART);
        let (ahead, behind) = ((AHEAD / CHUNK_PART) as usize, (BEHIND / CHUNK_PART) as usize);
        let spawned = std::thread::Builder::new().name("decode".into()).spawn(move || {
            let _ = shared.decoder.set(std::thread::current());
            let _ = crate::survive(|| loop {
                let mut chunk: Vec<f32> = Vec::with_capacity(chunk_len);
                chunk.extend(source.by_ref().take(chunk_len));
                let mut last = false;
                while chunk.len() < chunk_len {
                    // Fin du son : en boucle, le début suit sans blanc.
                    let Some(next) = again.as_mut().and_then(|f| f()) else {
                        last = true;
                        break;
                    };
                    source = next;
                    let had = chunk.len();
                    chunk.extend(source.by_ref().take(chunk_len - had));
                    if chunk.len() == had {
                        last = true;
                        break;
                    }
                }
                {
                    let Ok(mut state) = shared.state.lock() else { break };
                    if !chunk.is_empty() {
                        state.chunks.push_back(chunk.into());
                    }
                }
                if last {
                    break;
                }
                // Assez d'avance : on attend que la lecture avance.
                loop {
                    let Ok(left) = shared.state.lock().map(|mut s| s.trim(behind)) else { return };
                    match left {
                        // Arrêté (les lecteurs sont créés avant que ce fil ne
                        // rende son premier morceau, voir `reader`).
                        None if Arc::strong_count(&shared) == 1 => return,
                        Some(n) if n < ahead => break,
                        _ => std::thread::park_timeout(Duration::from_millis(500)),
                    }
                }
            });
            shared.done.store(true, Ordering::Release);
        });
        if spawned.is_err() {
            this.shared.done.store(true, Ordering::Release);
        }
        this
    }

    pub fn reader(&self) -> StreamedSource {
        let (mut id, mut first) = (0, Arc::from([]));
        if let Ok(mut state) = self.shared.state.lock() {
            id = state.readers.len();
            state.readers.push(Some(0));
            first = state.chunks.front().cloned().unwrap_or(first);
        }
        // Le décodage attendait peut-être qu'on l'écoute.
        if let Some(t) = self.shared.decoder.get() {
            t.unpark();
        }
        StreamedSource { shared: self.shared.clone(), id, chunk: first, index: 0, pos: 0, silence: 0, channels: self.channels, rate: self.rate }
    }
}

/// Lecture d'un son `Streamed` (casque ou câble).
pub struct StreamedSource {
    shared: Arc<Window>,
    id: usize,
    chunk: Arc<[f32]>,
    index: usize,
    pos: usize,
    silence: usize,
    channels: u16,
    rate: u32,
}

impl StreamedSource {
    /// Passe au morceau suivant, s'il est prêt.
    fn advance(&mut self) -> bool {
        let Ok(mut state) = self.shared.state.lock() else { return false };
        // En retard de plusieurs secondes : on reprend où il reste du son.
        let next = (self.index + 1).max(state.base);
        let Some(chunk) = state.chunks.get(next - state.base).cloned() else { return false };
        state.readers[self.id] = Some(next);
        drop(state);
        (self.chunk, self.index, self.pos) = (chunk, next, 0);
        self.wake();
        true
    }

    fn wake(&self) {
        if let Some(t) = self.shared.decoder.get() {
            t.unpark();
        }
    }
}

impl Drop for StreamedSource {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.readers[self.id] = None;
        }
        self.wake();
    }
}

impl Iterator for StreamedSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.silence > 0 {
            self.silence -= 1;
            return Some(0.0);
        }
        loop {
            if let Some(&v) = self.chunk.get(self.pos) {
                self.pos += 1;
                return Some(v);
            }
            let done = self.shared.done.load(Ordering::Acquire);
            if self.advance() {
                continue;
            }
            if done {
                return None;
            }
            LATE.fetch_add(1, Ordering::Relaxed);
            self.silence = self.channels as usize - 1;
            return Some(0.0);
        }
    }
}

impl Source for StreamedSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    fn key(n: u64) -> Key {
        Key {
            path: PathBuf::from(format!("son-{n}.wav")),
            stamp: None,
            start_ms: 0,
            end_ms: None,
            cuts: vec![],
            looping: false,
            fx: Default::default(),
            end_fade_ms: 0,
            duration_ms: None,
        }
    }

    fn ramp(len: usize) -> Vec<f32> {
        (0..len).map(|i| (i % 1000) as f32 / 1000.0 - 0.5).collect()
    }

    #[test]
    fn progressive_reading_gives_exactly_the_decoded_sound_and_caches_it() {
        // 2 s stéréo : un début et plusieurs morceaux.
        let data = ramp(48_000 * 2 * 2);
        let cache = Cache::default();
        let p = Progressive::start(SamplesBuffer::new(2, 48_000, data.clone()), key(1), cache.clone());
        // Le début est là tout de suite, avant la fin du décodage.
        let mut early = p.reader(false);
        assert!((&mut early).take(4800 * 2).eq(data[..4800 * 2].iter().copied()));
        // Le fil finit par ranger le son entier (en vrai, bien avant que la
        // lecture, à la vitesse du son, n'arrive au bout du début).
        for _ in 0..400 {
            if cache.contains(&key(1)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(cache.get(&key(1)).unwrap().data[..] == data[..]);
        assert!(early.eq(data[4800 * 2..].iter().copied()));
        assert!(p.reader(false).eq(data.iter().copied()));
        assert!(p.reader(false).eq(data.iter().copied()));
    }

    #[test]
    fn a_very_short_sound_is_ready_at_once() {
        let data = ramp(480 * 2);
        let cache = Cache::default();
        let p = Progressive::start(SamplesBuffer::new(2, 48_000, data.clone()), key(2), cache.clone());
        assert!(cache.contains(&key(2)));
        assert!(p.reader(false).eq(data.iter().copied()));
    }

    #[test]
    fn cache_stays_under_its_limit_and_drops_the_oldest() {
        let cache = Cache::default();
        // 50 sons de 30 s stéréo à 48 kHz (2,88 M échantillons chacun).
        let one = 30 * 48_000 * 2;
        for n in 0..50 {
            cache.put(key(n), Rendered { data: vec![0.0; one].into(), channels: 2, rate: 48_000 });
            assert!(cache.samples() <= MAX_SAMPLES);
        }
        assert!(cache.contains(&key(49)));
        assert!(!cache.contains(&key(0)));
    }

    #[test]
    fn a_replaced_file_is_not_served_from_the_cache() {
        let dir = std::env::temp_dir().join(format!("sb-ready-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        std::fs::write(&path, b"un").unwrap();
        let req = |p: &PathBuf| PlayRequest {
            id: "a".into(),
            path: p.clone(),
            gain: 1.0,
            volume: 1.0,
            target_lufs: -28.0,
            start_ms: 0,
            end_ms: None,
            cuts: vec![],
            duration_ms: Some(1000),
            looping: false,
            keep_playing: false,
            fx: Default::default(),
            end_fade_ms: 0,
            background: false,
        };
        let before = Key::of(&req(&path));
        std::fs::write(&path, b"un autre son").unwrap();
        assert_ne!(Key::of(&req(&path)), before);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Lit `n` échantillons en laissant au décodage le temps de suivre (en
    /// vrai, la lecture est des centaines de fois plus lente).
    fn read(source: &mut StreamedSource, n: usize) -> Vec<f32> {
        let mut out = Vec::new();
        while out.len() < n {
            let chunk = source.chunk.len() - source.pos;
            if chunk == 0 {
                for _ in 0..1000 {
                    let ready = source.shared.state.lock().is_ok_and(|s| s.base + s.chunks.len() > source.index + 1);
                    if ready || source.shared.done.load(Ordering::Acquire) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            let Some(v) = source.next() else { break };
            out.push(v);
        }
        out
    }

    #[test]
    fn a_long_sound_is_streamed_exactly_and_stays_small_in_memory() {
        let data = ramp(1000 * 2 * 40);
        let open = { let data = data.clone(); move || SamplesBuffer::new(2, 1000, data.clone()) };
        let s = Streamed::start(open(), None::<fn() -> Option<SamplesBuffer<f32>>>);
        let (mut a, mut b) = (s.reader(), s.reader());
        drop(s);
        let mut got = (Vec::new(), Vec::new());
        for _ in 0..40 {
            got.0.extend(read(&mut a, 2000));
            got.1.extend(read(&mut b, 2000));
            let kept: usize = a.shared.state.lock().unwrap().chunks.iter().map(|c| c.len()).sum();
            assert!(kept <= 2000 * 8, "{kept} échantillons gardés");
        }
        assert!(got.0 == data && got.1 == data);
        assert_eq!((a.next(), b.next()), (None, None));
    }

    #[test]
    fn a_long_loop_repeats_without_a_gap_and_ends_with_its_readers() {
        let data = ramp(1000 * 2 * 7 + 34);
        let open = { let data = data.clone(); move || Some(SamplesBuffer::new(2, 1000, data.clone())) };
        let s = Streamed::start(open().unwrap(), Some(open));
        let mut a = s.reader();
        // Un lecteur bloqué (sortie coupée) ne retient pas toute la musique.
        let mut stuck = s.reader();
        drop(s);
        let got = read(&mut a, data.len() * 5);
        assert!(got.iter().eq(data.iter().cycle().take(data.len() * 5)));
        let kept: usize = a.shared.state.lock().unwrap().chunks.iter().map(|c| c.len()).sum();
        assert!(kept <= 2000 * 14, "{kept} échantillons gardés");
        assert!(stuck.nth(5000).is_some());
        let shared = Arc::downgrade(&a.shared);
        drop((a, stuck));
        for _ in 0..1000 {
            if shared.strong_count() == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("le fil de décodage ne s'est pas arrêté");
    }

    #[test]
    fn a_short_loop_repeats_from_memory() {
        let data = ramp(480 * 2 * 30);
        let p = Progressive::start(SamplesBuffer::new(2, 48_000, data.clone()), key(3), Cache::default());
        while !p.shared.done.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(p.reader(true).take(data.len() * 3).eq(data.iter().copied().cycle().take(data.len() * 3)));
        assert!(p.reader(false).eq(data.iter().copied()));
    }
}
