//! Son d'arrivée : quand tu rejoins un salon vocal Discord, le son choisi
//! part tout seul dans Discord (tout le monde l'entend une fois).
//!
//! Discord n'ouvre ton micro (le câble) que dans un salon vocal, et le garde
//! ouvert même micro coupé (il te prévient quand tu parles en sourdine). On
//! regarde donc toutes les 3 s si Discord enregistre sur un des micros de
//! Windows : quand ça commence, tu viens d'arriver.

use crate::{play_request, AppState, LockExt};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// Micro fermé moins longtemps que ça : une reconnexion, pas une arrivée.
const MIN_AWAY: Duration = Duration::from_secs(20);
/// Pas deux arrivées de suite (changer de salon vocal toutes les minutes).
const MIN_GAP: Duration = Duration::from_secs(120);
/// Laisse à Discord le temps de se connecter et de jouer son propre son.
const DELAY: Duration = Duration::from_millis(1500);

/// Suit l'état du micro de Discord et dit quand on vient d'arriver.
#[derive(Default)]
pub struct Watch {
    /// État au dernier coup d'œil (None : pas encore regardé).
    was_on: Option<bool>,
    off_since: Option<Instant>,
    last_played: Option<Instant>,
}

impl Watch {
    /// `on` : Discord enregistre en ce moment. Vrai : jouer le son d'arrivée.
    pub fn feed(&mut self, on: bool, now: Instant) -> bool {
        let was = self.was_on.replace(on);
        match (was, on) {
            // Déjà dans un salon à l'ouverture de l'appli : pas une arrivée.
            (None, _) => false,
            (Some(true), false) => {
                self.off_since = Some(now);
                false
            }
            (Some(false), true) => {
                let away_long = self.off_since.is_none_or(|t| now.duration_since(t) >= MIN_AWAY);
                let not_again = self.last_played.is_none_or(|t| now.duration_since(t) >= MIN_GAP);
                if away_long && not_again {
                    self.last_played = Some(now);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

/// Lancé une fois au démarrage ; ne regarde rien tant qu'aucun son n'est choisi.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("arrivee".into())
        .spawn(move || {
            #[cfg(windows)]
            let _ = wasapi::initialize_mta();
            let mut watch = Watch::default();
            loop {
                let chosen = app.state::<AppState>().config.lock_ok().settings.arrival_sound.clone();
                let Some(id) = chosen else {
                    // Rien de choisi : on oublie l'état, la prochaine fois
                    // repart de « déjà là ».
                    watch = Watch::default();
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                };
                if watch.feed(discord_recording(), Instant::now()) {
                    std::thread::sleep(DELAY);
                    let _ = crate::survive(|| play(&app, &id));
                }
                std::thread::sleep(Duration::from_secs(3));
            }
        })
        .ok();
}

fn play(app: &AppHandle, id: &str) {
    let state = app.state::<AppState>();
    let sound = state.config.lock_ok().sounds.iter().find(|s| s.id == id).cloned();
    let Some(sound) = sound else { return };
    // Toujours chez toi (dans ton Discord), même si tes sons partent chez un pote.
    state.audio.toggle_detached(play_request(&state, &sound));
    let _ = app.emit("sound-triggered", &sound.id);
}

/// Discord enregistre sur un des micros de Windows (il est dans un salon vocal).
#[cfg(windows)]
fn discord_recording() -> bool {
    use wasapi::{DeviceEnumerator, Direction, SessionState};
    let Ok(devices) = DeviceEnumerator::new().and_then(|e| e.get_device_collection(&Direction::Capture)) else {
        return false;
    };
    // Notre propre micro est toujours une session active : sans l'écarter,
    // chaque coup d'œil (toutes les 3 s) listait tous les processus de Windows.
    let me = std::process::id();
    let mut unknown = Vec::new();
    let count = devices.get_nbr_devices().unwrap_or(0);
    for i in 0..count {
        let Ok(sessions) = devices
            .get_device_at_index(i)
            .and_then(|d| d.get_iaudiosessionmanager())
            .and_then(|m| m.get_audiosessionenumerator())
        else {
            continue;
        };
        for j in 0..sessions.get_count().unwrap_or(0) {
            let Ok(session) = sessions.get_session(j) else { continue };
            if !matches!(session.get_state(), Ok(SessionState::Active)) {
                continue;
            }
            // L'identifiant contient le chemin du programme (…\Discord.exe).
            let id = session.get_session_identifier().unwrap_or_default().to_lowercase();
            if id.contains("discord") {
                return true;
            }
            match session.get_process_id() {
                Ok(pid) if pid != me && pid != 0 => unknown.push(pid),
                _ => {}
            }
        }
    }
    crate::replay::any_discord(&unknown)
}

#[cfg(not(windows))]
fn discord_recording() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn already_in_a_call_at_startup_is_not_an_arrival() {
        let mut w = Watch::default();
        let t = Instant::now();
        assert!(!w.feed(true, t));
        assert!(!w.feed(true, t + Duration::from_secs(3)));
    }

    #[test]
    fn joining_plays_once_and_short_drops_do_not() {
        let mut w = Watch::default();
        let t = Instant::now();
        assert!(!w.feed(false, t));
        assert!(w.feed(true, t + Duration::from_secs(3)), "arrivée");
        // Coupure de 6 s (reconnexion) : pas de nouveau son.
        assert!(!w.feed(false, t + Duration::from_secs(60)));
        assert!(!w.feed(true, t + Duration::from_secs(66)));
        // Parti 1 min puis revenu, mais moins de 2 min après le dernier son.
        assert!(!w.feed(false, t + Duration::from_secs(70)));
        assert!(!w.feed(true, t + Duration::from_secs(110)));
        // Parti longtemps, revenu : nouveau son.
        assert!(!w.feed(false, t + Duration::from_secs(200)));
        assert!(w.feed(true, t + Duration::from_secs(400)));
    }
}
