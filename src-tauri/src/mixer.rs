//! Table de mixage d'une sortie (casque ou câble).
//!
//! rodio additionne chaque son de son côté et envoie la somme telle quelle :
//! deux sons forts, ou un son et ta voix en même temps, dépassent 0 dBFS et
//! Windows écrête (le son grésille dans Discord). Ici tous les sons d'une
//! sortie passent par un seul bus, qui les additionne par blocs de 5 ms puis
//! baisse doucement le total juste avant qu'il ne sature. Le bloc suivant
//! est déjà connu quand on joue celui-ci : le limiteur voit venir les pics
//! et n'a jamais besoin de couper net.

use crate::dynamics::TruePeak;
use crate::replay::Ring;
use rodio::Source;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Plafond du total : -0,5 dBFS.
const CEILING: f32 = 0.944;
/// Le limiteur relâche en ~150 ms.
const RELEASE_SECONDS: f32 = 0.15;

/// Volume des sons pendant qu'un pote parle dans Discord (bits d'un f32,
/// 1.0 = pas baissé). Réglé par la capture de Discord, voir `replay`.
pub static DUCK: AtomicU32 = AtomicU32::new(0x3f80_0000);
/// Volume des musiques de fond pendant que tu parles (bits d'un f32).
/// Réglé par le fil du micro.
pub static VOICE_DUCK: AtomicU32 = AtomicU32::new(0x3f80_0000);
/// Une musique de fond joue à ce volume (-10 dB) sous les autres sons…
pub const BACKGROUND_LEVEL: f32 = 0.32;
/// …et descend à ce volume (encore -10 dB) quand tu parles.
pub const BACKGROUND_UNDER_VOICE: f32 = 0.32;

/// Suit une voix pour baisser des sons pendant qu'elle parle : descend vite,
/// remonte doucement, et garde la baisse 0,5 s après la dernière syllabe pour
/// ne pas faire « pomper » le son entre les mots.
#[derive(Debug, Clone, Copy)]
pub struct Ducker {
    gain: f32,
    hold: f32,
}

impl Default for Ducker {
    fn default() -> Self {
        Self { gain: 1.0, hold: 0.0 }
    }
}

impl Ducker {
    /// `block` : échantillons mono à `rate` Hz ; `depth` : volume pendant la
    /// voix. Renvoie le volume à appliquer maintenant.
    pub fn feed(&mut self, block: &[f32], rate: u32, depth: f32) -> f32 {
        if block.is_empty() {
            return self.gain;
        }
        let secs = block.len() as f32 / rate.max(1) as f32;
        let rms = (block.iter().map(|v| v * v).sum::<f32>() / block.len() as f32).sqrt();
        // Voix au-dessus de ~-42 dBFS.
        if rms > 0.008 {
            self.hold = 0.5;
        } else {
            self.hold = (self.hold - secs).max(0.0);
        }
        let target = if self.hold > 0.0 { depth } else { 1.0 };
        // Descend en ~60 ms, remonte en ~400 ms.
        let tau = if target < self.gain { 0.06 } else { 0.4 };
        let k = 1.0 - (-secs / tau).exp();
        self.gain += (target - self.gain) * k;
        self.gain
    }
}

type BoxedSource = Box<dyn Source<Item = f32> + Send>;

/// Ta voix est là (telle que Discord l'entend) : réglé par le fil du micro
/// toutes les 10 ms, lu par la voie « Musique » d'une appli partagée.
pub static VOICE_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Commande d'un son en cours sur le bus.
#[derive(Clone)]
pub struct Voice {
    volume: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

impl Voice {
    #[cfg(test)]
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }

    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.max(0.0).to_bits(), Ordering::Relaxed);
    }
    /// Arrête le son tout de suite (au bloc suivant).
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    /// Le son est fini (ou arrêté) et a quitté le bus.
    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }
}

struct Track {
    source: BoxedSource,
    channels: usize,
    voice: Voice,
    /// Volume appliqué au bloc précédent (les changements glissent sur un bloc).
    gain: f32,
    /// Baissé quand un pote parle (les sons oui, ta voix non).
    duckable: bool,
    /// Musique de fond : baissée aussi quand tu parles.
    music: bool,
    /// Son d'une appli partagée (voie « Musique ») : sa propre baisse.
    share: Option<ShareTrack>,
}

/// Baisse de la voie « Musique » : réglages partagés avec le moteur (changés
/// à chaud, sans rouvrir l'audio) et état de la courbe.
struct ShareTrack {
    tuning: Arc<crate::appshare::Tuning>,
    duck: crate::appshare::Ducker,
}

/// Côté moteur : ajoute des sons au bus.
#[derive(Clone)]
pub struct Bus {
    tracks: Arc<Mutex<Vec<Track>>>,
    rate: u32,
    /// Blocs déjà joués : s'il n'avance plus, Windows a coupé la sortie
    /// (veille, pilote redémarré…) et le moteur la rouvre.
    ticks: Arc<AtomicU64>,
}

impl Bus {
    /// Crée le bus et la source à donner à rodio.
    #[cfg(test)]
    pub fn new(channels: u16, rate: u32) -> (Self, BusSource) {
        Self::with_tap(channels, rate, None)
    }

    /// Comme `new`, et tout ce qui sort du bus est aussi copié dans `tap`
    /// (les 30 dernières secondes, pour « Rejouer »).
    pub fn with_tap(channels: u16, rate: u32, tap: Option<Arc<Ring>>) -> (Self, BusSource) {
        let channels = channels.max(1);
        let rate = rate.max(1);
        let tracks = Arc::new(Mutex::new(Vec::new()));
        let ticks = Arc::new(AtomicU64::new(0));
        let block = (rate as usize / 200).max(32);
        let source = BusSource {
            tracks: tracks.clone(),
            ticks: ticks.clone(),
            channels: channels as usize,
            rate,
            block,
            mix: vec![0.0; block * channels as usize],
            ahead: vec![0.0; block * channels as usize],
            ahead_target: 1.0,
            out: Vec::with_capacity(block * channels as usize),
            out_pos: 0,
            gain: 1.0,
            release_step: block as f32 / (rate as f32 * RELEASE_SECONDS),
            frame: Vec::with_capacity(8),
            primed: false,
            meters: vec![TruePeak::default(); channels.max(1) as usize],
            tap,
        };
        (Self { tracks, rate, ticks }, source)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Nombre de blocs joués depuis l'ouverture (avance même en silence).
    pub fn ticks(&self) -> u64 {
        self.ticks.load(Ordering::Relaxed)
    }

    /// Joue `source` (déjà à la fréquence du bus) à ce volume.
    pub fn add(&self, source: BoxedSource, volume: f32) -> Voice {
        self.add_track(source, volume, false, false)
    }

    /// Comme `add`, pour un son de la soundboard : il baisse quand un pote
    /// parle (si l'option est activée).
    pub fn add_sound(&self, source: BoxedSource, volume: f32) -> Voice {
        self.add_track(source, volume, true, false)
    }

    /// Comme `add_sound`, pour une musique de fond : elle baisse aussi quand
    /// tu parles.
    pub fn add_music(&self, source: BoxedSource, volume: f32) -> Voice {
        self.add_track(source, volume, true, true)
    }

    /// Le son d'une appli partagée : ni baissé quand un pote parle, ni
    /// compté comme un son ; il baisse selon `tuning` quand tu parles (et
    /// pendant un son, si l'option est mise).
    pub fn add_share(&self, source: BoxedSource, volume: f32, tuning: Arc<crate::appshare::Tuning>) -> Voice {
        let share = ShareTrack { tuning, duck: crate::appshare::Ducker::default() };
        self.push_track(source, volume, false, false, Some(share))
    }

    fn add_track(&self, source: BoxedSource, volume: f32, duckable: bool, music: bool) -> Voice {
        self.push_track(source, volume, duckable, music, None)
    }

    fn push_track(&self, source: BoxedSource, volume: f32, duckable: bool, music: bool, share: Option<ShareTrack>) -> Voice {
        let voice = Voice {
            volume: Arc::new(AtomicU32::new(volume.max(0.0).to_bits())),
            stop: Arc::new(AtomicBool::new(false)),
            done: Arc::new(AtomicBool::new(false)),
        };
        let track = Track {
            channels: source.channels().max(1) as usize,
            source,
            voice: voice.clone(),
            gain: volume.max(0.0),
            duckable,
            music,
            share,
        };
        if let Ok(mut tracks) = self.tracks.lock() {
            tracks.push(track);
        }
        voice
    }
}

/// Côté rodio : source infinie qui sort le mélange limité.
pub struct BusSource {
    tracks: Arc<Mutex<Vec<Track>>>,
    ticks: Arc<AtomicU64>,
    channels: usize,
    rate: u32,
    /// Taille d'un bloc, en trames.
    block: usize,
    mix: Vec<f32>,
    /// Bloc mélangé d'avance (celui qui sera joué au prochain tour).
    ahead: Vec<f32>,
    ahead_target: f32,
    out: Vec<f32>,
    out_pos: usize,
    gain: f32,
    release_step: f32,
    frame: Vec<f32>,
    primed: bool,
    meters: Vec<TruePeak>,
    tap: Option<Arc<Ring>>,
}

impl BusSource {
    /// Mélange le bloc suivant dans `mix` et renvoie le gain qu'il lui faut.
    fn mix_block(&mut self) -> f32 {
        self.mix.iter_mut().for_each(|v| *v = 0.0);
        let ch = self.channels;
        let duck = f32::from_bits(DUCK.load(Ordering::Relaxed));
        let voice_duck = f32::from_bits(VOICE_DUCK.load(Ordering::Relaxed));
        let block_secs = self.block as f32 / self.rate as f32;
        let voice_active = VOICE_ACTIVE.load(Ordering::Relaxed);
        if let Ok(mut tracks) = self.tracks.lock() {
            // Un son de la soundboard joue (pas une musique de fond).
            let sound_active =
                tracks.iter().any(|t| t.duckable && !t.music && !t.voice.stop.load(Ordering::Relaxed));
            for track in tracks.iter_mut() {
                if track.voice.stop.load(Ordering::Relaxed) {
                    continue;
                }
                let mut target = f32::from_bits(track.voice.volume.load(Ordering::Relaxed));
                if track.duckable {
                    target *= duck;
                }
                if track.music {
                    target *= voice_duck;
                }
                if let Some(share) = track.share.as_mut() {
                    let p = share.tuning.params();
                    let active = (p.on_voice && voice_active) || (p.on_sound && sound_active);
                    target *= share.duck.feed(active, block_secs, &p);
                }
                let start = track.gain;
                let step = (target - start) / self.block as f32;
                for f in 0..self.block {
                    self.frame.clear();
                    self.frame.extend((&mut track.source).take(track.channels));
                    if self.frame.len() < track.channels {
                        track.voice.done.store(true, Ordering::Relaxed);
                        break;
                    }
                    let g = start + step * f as f32;
                    let dst = &mut self.mix[f * ch..(f + 1) * ch];
                    if track.channels == ch {
                        for (d, s) in dst.iter_mut().zip(&self.frame) {
                            *d += s * g;
                        }
                    } else if track.channels == 1 {
                        dst.iter_mut().for_each(|d| *d += self.frame[0] * g);
                    } else if ch == 1 {
                        dst[0] += self.frame.iter().sum::<f32>() / track.channels as f32 * g;
                    } else {
                        for (i, d) in dst.iter_mut().enumerate() {
                            *d += self.frame[i % track.channels] * g;
                        }
                    }
                }
                track.gain = target;
            }
            tracks.retain(|t| {
                let stopped = t.voice.stop.load(Ordering::Relaxed);
                if stopped {
                    t.voice.done.store(true, Ordering::Relaxed);
                }
                !stopped && !t.voice.done.load(Ordering::Relaxed)
            });
        }
        // Vrais pics, comme les limiteurs de la voix et des sons.
        let mut peak = 0.0f32;
        for (i, &v) in self.mix.iter().enumerate() {
            peak = peak.max(self.meters[i % ch].push(v));
        }
        if peak > CEILING {
            CEILING / peak
        } else {
            1.0
        }
    }

    fn refill(&mut self) {
        self.ticks.fetch_add(1, Ordering::Relaxed);
        if !self.primed {
            self.ahead_target = self.mix_block();
            std::mem::swap(&mut self.ahead, &mut self.mix);
            self.primed = true;
        }
        // On joue le bloc d'avance ; le suivant est mélangé pour savoir
        // jusqu'où baisser d'ici la fin de celui-ci.
        let current_target = self.ahead_target;
        let next_target = self.mix_block();
        std::mem::swap(&mut self.ahead, &mut self.mix);
        self.ahead_target = next_target;

        let wanted = current_target.min(next_target);
        let start = self.gain.min(current_target);
        let end = if wanted < start { wanted } else { (start + self.release_step).min(wanted) };
        let ch = self.channels;
        self.out.clear();
        for f in 0..self.block {
            let g = start + (end - start) * (f + 1) as f32 / self.block as f32;
            for c in 0..ch {
                self.out.push((self.mix[f * ch + c] * g).clamp(-1.0, 1.0));
            }
        }
        self.gain = end;
        self.out_pos = 0;
        if let Some(tap) = &self.tap {
            tap.push(&self.out, ch, self.rate);
        }
    }
}

impl Iterator for BusSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.out_pos >= self.out.len() {
            self.refill();
        }
        let v = self.out[self.out_pos];
        self.out_pos += 1;
        Some(v)
    }
}

impl Source for BusSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels as u16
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

    fn tone(amp: f32, frames: usize, channels: u16) -> BoxedSource {
        let data: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let v = (i as f32 * 0.05).sin() * amp;
                std::iter::repeat_n(v, channels as usize)
            })
            .collect();
        Box::new(SamplesBuffer::new(channels, 48_000, data))
    }

    /// Niveau crête de chaque bloc de 5 ms (stéréo, 48 kHz).
    fn block_peaks(out: &mut BusSource, blocks: usize) -> Vec<f32> {
        (0..blocks).map(|_| (0..480).map(|_| out.next().unwrap().abs()).fold(0.0, f32::max)).collect()
    }

    fn constant(v: f32, secs: f32) -> BoxedSource {
        Box::new(SamplesBuffer::new(2, 48_000, vec![v; (48_000.0 * secs) as usize * 2]))
    }

    /// Un seul test : `VOICE_ACTIVE` est commun à tout le programme.
    #[test]
    fn shared_app_ducks_under_voice_and_sounds_and_stops_at_once() {
        use crate::appshare::{DuckParams, Tuning};
        let tuning = Arc::new(Tuning::new(DuckParams::default()));
        let (bus, mut out) = Bus::new(2, 48_000);
        let music = bus.add_share(constant(0.5, 60.0), 1.0, tuning.clone());
        let db = |v: f32| 20.0 * (v / 0.5).log10();

        // Sans voix : la musique passe telle quelle.
        let p = block_peaks(&mut out, 40);
        assert!(db(p[39]).abs() < 0.05, "{}", db(p[39]));

        // Ta voix arrive : -12 dB en ~100 ms (20 blocs, +1 d'avance du limiteur).
        VOICE_ACTIVE.store(true, Ordering::Relaxed);
        let p = block_peaks(&mut out, 40);
        assert!(db(p[10]) > -9.0, "pas d'un coup : {}", db(p[10]));
        assert!((db(p[25]) + 12.0).abs() < 0.3, "-12 dB après 100 ms : {}", db(p[25]));
        VOICE_ACTIVE.store(false, Ordering::Relaxed);
        // 300 ms de maintien + 600 ms de remontée.
        let p = block_peaks(&mut out, 200);
        assert!((db(p[50]) + 12.0).abs() < 0.3, "tient pendant 250 ms : {}", db(p[50]));
        assert!(db(p[199]).abs() < 0.05, "revenue : {}", db(p[199]));

        // Un son de la soundboard ne la baisse pas…
        let sound = bus.add_sound(constant(0.0, 10.0), 1.0);
        let p = block_peaks(&mut out, 40);
        assert!(db(p[39]).abs() < 0.05, "option coupée : {}", db(p[39]));
        // …sauf si l'option est mise (réglage changé à chaud).
        tuning.set(DuckParams { on_sound: true, ..DuckParams::default() });
        let p = block_peaks(&mut out, 40);
        assert!((db(p[39]) + 12.0).abs() < 0.3, "baissée pendant le son : {}", db(p[39]));
        sound.stop();
        // Baisse désactivée : rien ne baisse même en parlant.
        tuning.set(DuckParams { on_voice: false, on_sound: false, ..DuckParams::default() });
        VOICE_ACTIVE.store(true, Ordering::Relaxed);
        let p = block_peaks(&mut out, 300);
        VOICE_ACTIVE.store(false, Ordering::Relaxed);
        assert!(db(p[299]).abs() < 0.05, "désactivée : {}", db(p[299]));

        // Couper : plus rien dès le bloc d'avance suivant (≤ 10 ms).
        music.stop();
        let p = block_peaks(&mut out, 4);
        assert!(p[2] == 0.0 && p[3] == 0.0, "{p:?}");
    }

    #[test]
    fn shared_app_adds_no_delay_to_the_voice() {
        use crate::appshare::{DuckParams, Tuning};
        let click = || -> BoxedSource {
            let mut v = vec![0.0f32; 48_000 * 2];
            v[2_000 * 2] = 0.5;
            v[2_000 * 2 + 1] = 0.5;
            Box::new(SamplesBuffer::new(2, 48_000, v))
        };
        let first_click = |with_music: bool| {
            let (bus, mut out) = Bus::new(2, 48_000);
            bus.add(click(), 1.0);
            if with_music {
                let tuning = Arc::new(Tuning::new(DuckParams { on_voice: false, ..DuckParams::default() }));
                bus.add_share(constant(0.0, 2.0), 1.0, tuning);
            }
            (0..48_000).position(|_| out.next().unwrap() > 0.25)
        };
        assert_eq!(first_click(false), first_click(true));
        assert!(first_click(true).is_some());
    }

    #[test]
    fn single_quiet_sound_passes_untouched() {
        let (bus, mut out) = Bus::new(2, 48_000);
        let voice = bus.add(tone(0.5, 4800, 1), 1.0);
        let got: Vec<f32> = (&mut out).take(9600).collect();
        let peak = got.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.5).abs() < 0.01, "peak {peak}");
        // Mono copié sur les deux canaux.
        assert!(got.chunks(2).all(|f| f[0] == f[1]));
        (&mut out).take(2000).count();
        assert!(voice.is_done());
    }

    #[test]
    fn loud_sum_is_limited_without_clipping() {
        let (bus, mut out) = Bus::new(2, 48_000);
        for _ in 0..3 {
            bus.add(tone(0.8, 48_000, 2), 1.0);
        }
        let got: Vec<f32> = (&mut out).take(96_000).collect();
        let peak = got.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak <= CEILING + 1e-4, "peak {peak}");
        assert!(peak > 0.8, "trop baissé : {peak}");
    }

    #[test]
    fn ducker_drops_fast_and_comes_back() {
        let mut d = Ducker::default();
        let voice = vec![0.2f32; 480];
        let silence = vec![0.0f32; 480];
        // 100 ms de voix : déjà presque en bas.
        let mut g = 1.0;
        for _ in 0..10 {
            g = d.feed(&voice, 48_000, 0.3);
        }
        assert!(g < 0.45, "gain {g}");
        // Juste après la voix : on reste baissé (pas de « pompage »).
        for _ in 0..20 {
            g = d.feed(&silence, 48_000, 0.3);
        }
        assert!(g < 0.45, "gain {g}");
        // 3 s plus tard : revenu.
        for _ in 0..300 {
            g = d.feed(&silence, 48_000, 0.3);
        }
        assert!(g > 0.95, "gain {g}");
    }

    #[test]
    fn music_follows_the_voice_duck_but_sounds_do_not() {
        let (bus, mut out) = Bus::new(1, 48_000);
        bus.add_music(tone(0.5, 48_000, 1), 1.0);
        VOICE_DUCK.store(0.25f32.to_bits(), Ordering::Relaxed);
        (&mut out).take(4800).count();
        let peak = (&mut out).take(4800).fold(0.0f32, |m, v| m.max(v.abs()));
        VOICE_DUCK.store(1.0f32.to_bits(), Ordering::Relaxed);
        assert!((peak - 0.125).abs() < 0.01, "peak {peak}");
    }

    #[test]
    fn stop_and_volume_changes() {
        let (bus, mut out) = Bus::new(1, 48_000);
        let voice = bus.add(tone(0.5, 48_000, 1), 1.0);
        (&mut out).take(4800).count();
        voice.set_volume(0.0);
        (&mut out).take(960).count();
        assert!((&mut out).take(4800).all(|v| v == 0.0));
        voice.stop();
        (&mut out).take(960).count();
        assert!(voice.is_done());
    }

    #[test]
    fn ticks_advance_even_in_silence() {
        let (bus, mut out) = Bus::new(2, 48_000);
        assert_eq!(bus.ticks(), 0);
        // 100 ms de silence : 20 blocs de 5 ms.
        (&mut out).take(48_00 * 2).count();
        assert!(bus.ticks() >= 20, "{}", bus.ticks());
    }
}
