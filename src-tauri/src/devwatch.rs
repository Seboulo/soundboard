//! Windows prévient l'appli dès qu'un casque, un micro ou le périphérique
//! par défaut change (`IMMNotificationClient`), au lieu d'attendre la
//! vérification suivante (toutes les 3 s, gardée en filet de sécurité).
//!
//! Le rappel de Windows ne fait que lever un drapeau : la vraie vérification
//! se fait dans le fil de surveillance de `lib.rs`.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

static CHANGED: Mutex<bool> = Mutex::new(false);
static WAKE: Condvar = Condvar::new();

/// Un périphérique a changé.
pub fn notify() {
    if let Ok(mut changed) = CHANGED.lock() {
        *changed = true;
        WAKE.notify_all();
    }
}

/// Attend un changement signalé par Windows, au plus `timeout`. Vrai s'il y
/// en a eu un (le drapeau est alors baissé).
pub fn wait(timeout: Duration) -> bool {
    let Ok(guard) = CHANGED.lock() else {
        std::thread::sleep(timeout);
        return false;
    };
    let (mut guard, _) = WAKE.wait_timeout_while(guard, timeout, |changed| !*changed).unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *guard)
}

#[cfg(windows)]
mod win {
    use windows::core::{implement, Result, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
        DEVICE_STATE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

    #[implement(IMMNotificationClient)]
    struct Client;

    impl IMMNotificationClient_Impl for Client_Impl {
        fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
            super::notify();
            Ok(())
        }
        fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
            super::notify();
            Ok(())
        }
        fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
            super::notify();
            Ok(())
        }
        fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
            super::notify();
            Ok(())
        }
        // Volume, nom… : rien qui demande de rouvrir l'audio.
        fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
            Ok(())
        }
    }

    pub fn start() {
        let _ = std::thread::Builder::new().name("devwatch".into()).spawn(|| {
            // SAFETY: COM initialisé sur ce fil, qui reste en vie (park) aussi
            // longtemps que l'appli : l'abonnement garde ses objets valides.
            unsafe {
                if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                    return;
                }
                let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                else {
                    return;
                };
                let client: IMMNotificationClient = Client.into();
                if enumerator.RegisterEndpointNotificationCallback(&client).is_err() {
                    return;
                }
                loop {
                    std::thread::park();
                }
            }
        });
    }
}

/// S'abonne aux changements de périphériques (Windows seulement ; ailleurs,
/// la vérification toutes les 3 s suffit).
pub fn start() {
    #[cfg(windows)]
    win::start();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_wakes_on_notify_and_times_out_otherwise() {
        assert!(!wait(Duration::from_millis(20)));
        let t = std::thread::spawn(|| wait(Duration::from_secs(5)));
        std::thread::sleep(Duration::from_millis(50));
        notify();
        assert!(t.join().unwrap());
        // Drapeau baissé : l'attente suivante ne revient pas tout de suite.
        assert!(!wait(Duration::from_millis(20)));
    }
}
