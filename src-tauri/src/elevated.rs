//! Jeux lancés en administrateur.
//!
//! Windows ne transmet pas les touches d'une fenêtre lancée en
//! administrateur à une appli normale (protection « UIPI ») : ni le
//! raccourci de Windows ni le crochet clavier ne voient rien, et les
//! raccourcis ne marchent plus du tout dans ce jeu, sans explication.
//! On repère ce cas (un jeu en plein écran, en administrateur, au premier
//! plan) pour le dire, et proposer de relancer la soundboard en
//! administrateur.

/// Argument donné à la soundboard relancée : le numéro de l'ancienne, à
/// attendre avant de démarrer (sinon elle se croirait déjà ouverte).
pub const RELAUNCH_ARG: &str = "--relance=";

/// La soundboard elle-même tourne en administrateur.
pub fn self_elevated() -> bool {
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(imp::self_elevated)
}

/// Le programme au premier plan, s'il est en administrateur et en plein
/// écran (un jeu), et pas la soundboard : le nom de son .exe.
pub fn foreground_elevated_game() -> Option<String> {
    let (name, fullscreen) = imp::foreground_elevated()?;
    (fullscreen && !NOT_GAMES.iter().any(|n| name.eq_ignore_ascii_case(n))).then_some(name)
}

/// Programmes de Windows lancés en administrateur qui ne sont pas des jeux.
const NOT_GAMES: [&str; 6] = ["Taskmgr.exe", "mmc.exe", "regedit.exe", "consent.exe", "explorer.exe", "LogonUI.exe"];

/// Relance la soundboard en administrateur (Windows demande la permission).
/// Si c'est accepté, l'appelant ferme celle-ci.
pub fn relaunch_as_admin() -> Result<(), String> {
    imp::relaunch()
}

/// Soundboard relancée : attend que l'ancienne soit fermée (10 s au plus).
pub fn wait_for_previous() {
    let Some(pid) = std::env::args().find_map(|a| a.strip_prefix(RELAUNCH_ARG).and_then(|p| p.parse::<u32>().ok())) else {
        return;
    };
    imp::wait_for_exit(pid);
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use windows::core::{w, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, WaitForSingleObject,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, SW_SHOWNORMAL};

    /// Vrai si le processus est en administrateur ; un jeton qu'on n'a pas
    /// le droit de lire compte aussi (il est d'un niveau au-dessus du nôtre).
    unsafe fn elevated(process: HANDLE) -> Option<bool> {
        let mut token = HANDLE::default();
        if let Err(e) = OpenProcessToken(process, TOKEN_QUERY, &mut token) {
            return (e.code() == ERROR_ACCESS_DENIED.to_hresult()).then_some(true);
        }
        let mut info = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut info as *mut TOKEN_ELEVATION as *mut c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        read.is_ok().then_some(info.TokenIsElevated != 0)
    }

    pub fn self_elevated() -> bool {
        // SAFETY: pseudo-handle du processus courant, rien à fermer.
        unsafe { elevated(GetCurrentProcess()) == Some(true) }
    }

    pub fn foreground_elevated() -> Option<(String, bool)> {
        // SAFETY: appels de lecture seule ; chaque handle ouvert est fermé.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == std::process::id() {
                return None;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let is_elevated = elevated(process);
            let mut buf = [0u16; 520];
            let mut size = buf.len() as u32;
            let name = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size)
                .ok()
                .map(|()| String::from_utf16_lossy(&buf[..size as usize]));
            let _ = CloseHandle(process);
            if is_elevated != Some(true) {
                return None;
            }
            let name = name?.rsplit(['\\', '/']).next()?.to_string();
            // Plein écran (ou fenêtre sans bord qui couvre l'écran) : un jeu.
            let mut rect = RECT::default();
            let mut monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let fullscreen = GetWindowRect(hwnd, &mut rect).is_ok()
                && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool()
                && covers(rect, monitor.rcMonitor);
            Some((name, fullscreen))
        }
    }

    fn covers(w: RECT, m: RECT) -> bool {
        let (mw, mh) = ((m.right - m.left).max(1), (m.bottom - m.top).max(1));
        (w.right.min(m.right) - w.left.max(m.left)) * 10 >= mw * 9 && (w.bottom.min(m.bottom) - w.top.max(m.top)) * 10 >= mh * 9
    }

    pub fn relaunch() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe: Vec<u16> = exe.as_os_str().encode_wide_nul();
        let arg: Vec<u16> = format!("{}{}", super::RELAUNCH_ARG, std::process::id()).encode_utf16().chain([0]).collect();
        // SAFETY: chaînes terminées par zéro, gardées en vie pendant l'appel.
        let result = unsafe { ShellExecuteW(None, w!("runas"), PCWSTR(exe.as_ptr()), PCWSTR(arg.as_ptr()), None, SW_SHOWNORMAL) };
        // Plus de 32 : lancé ; sinon refusé (souvent « Non » à Windows).
        if result.0 as isize > 32 {
            Ok(())
        } else {
            Err("relance annulée : la soundboard reste comme avant".into())
        }
    }

    pub fn wait_for_exit(pid: u32) {
        // SAFETY: handle fermé après l'attente.
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(process, 10_000);
                let _ = CloseHandle(process);
            }
        }
    }

    trait WideNul {
        fn encode_wide_nul(&self) -> Vec<u16>;
    }

    impl WideNul for std::ffi::OsStr {
        fn encode_wide_nul(&self) -> Vec<u16> {
            use std::os::windows::ffi::OsStrExt;
            self.encode_wide().chain([0]).collect()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_window_covering_the_screen_counts_as_fullscreen() {
            let r = |left, top, right, bottom| RECT { left, top, right, bottom };
            let screen = r(0, 0, 1920, 1080);
            assert!(covers(r(0, 0, 1920, 1080), screen));
            assert!(covers(r(-8, -8, 1928, 1088), screen));
            assert!(!covers(r(100, 100, 1200, 800), screen));
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn self_elevated() -> bool {
        false
    }
    pub fn foreground_elevated() -> Option<(String, bool)> {
        None
    }
    pub fn relaunch() -> Result<(), String> {
        Err("seulement sous Windows".into())
    }
    pub fn wait_for_exit(_: u32) {}
}
