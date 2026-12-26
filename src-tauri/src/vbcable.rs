//! Installe VB-Cable depuis l'assistant : l'appli télécharge le pack officiel
//! sur le site de VB-Audio, le décompresse et lance son installeur (Windows
//! demande l'accord administrateur). VB-Cable reste un logiciel de VB-Audio,
//! en donationware : l'assistant le dit et renvoie vers leur site.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tauri::{AppHandle, Manager};

const PAGE_URL: &str = crate::VB_CABLE_URL;
const DOWNLOAD_BASE: &str = "https://download.vb-audio.com/Download_CABLE/";
/// Pack connu (novembre 2026) si la page ne donne pas de lien plus récent.
const FALLBACK_PACK: &str = "VBCABLE_Driver_Pack46.zip";

/// Lien du pack le plus récent cité sur la page de VB-Cable.
pub fn pack_url(page: &str) -> String {
    let re = regex::Regex::new(r"(?i)Download_CABLE/(VBCABLE_Driver_Pack(\d+)\.zip)").unwrap();
    let best = re
        .captures_iter(page)
        .filter_map(|c| Some((c[2].parse::<u32>().ok()?, c[1].to_string())))
        .max_by_key(|(n, _)| *n)
        .map(|(_, file)| file);
    format!("{DOWNLOAD_BASE}{}", best.as_deref().unwrap_or(FALLBACK_PACK))
}

/// L'installeur qui va avec ce PC parmi les fichiers du pack.
pub fn pick_setup<'a>(names: &[&'a str], arm64: bool) -> Option<&'a str> {
    let base = |n: &str| n.rsplit(['/', '\\']).next().unwrap_or(n).to_ascii_lowercase();
    let wanted: &[&str] = if arm64 {
        &["vbcable_setup_arm64.exe", "vbcable_setup_x64.exe"]
    } else {
        &["vbcable_setup_x64.exe"]
    };
    wanted.iter().find_map(|w| names.iter().copied().find(|n| base(n) == *w))
}

/// Décompresse tout le pack (l'installeur a besoin des pilotes à côté de lui).
fn unpack(zip_bytes: &[u8], dir: &Path) -> Result<(), String> {
    let tmp = dir.with_extension("download");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).map_err(|_| "le pack de VB-Cable est abîmé".to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = tmp.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut f = fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
    }
    if find_setup(&tmp).is_none() {
        let _ = fs::remove_dir_all(&tmp);
        return Err("installeur introuvable dans le pack de VB-Cable".into());
    }
    fs::rename(&tmp, dir).map_err(|e| e.to_string())
}

/// L'installeur déjà décompressé dans ce dossier, s'il y est.
fn find_setup(dir: &Path) -> Option<PathBuf> {
    let files: Vec<String> = walk(dir).iter().filter_map(|p| p.strip_prefix(dir).ok()).map(|p| p.to_string_lossy().into_owned()).collect();
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    pick_setup(&names, cfg!(target_arch = "aarch64") || is_arm64_windows()).map(|n| dir.join(n))
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// L'appli x64 peut tourner émulée sur un PC ARM : on regarde Windows.
fn is_arm64_windows() -> bool {
    std::env::var("PROCESSOR_ARCHITECTURE").is_ok_and(|a| a.eq_ignore_ascii_case("ARM64"))
        || std::env::var("PROCESSOR_ARCHITEW6432").is_ok_and(|a| a.eq_ignore_ascii_case("ARM64"))
}

#[cfg(windows)]
fn run_as_admin(exe: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let file = wide(exe);
    let cwd = wide(exe.parent().unwrap_or(exe));
    // Conseillé par Microsoft avant ShellExecute (fil à part, déjà fait = sans effet).
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    // « runas » : Windows affiche sa fenêtre « Autoriser cette application… »
    // et ne rend la main qu'une fois qu'on y a répondu.
    let code = unsafe { ShellExecuteW(None, w!("runas"), PCWSTR(file.as_ptr()), PCWSTR::null(), PCWSTR(cwd.as_ptr()), SW_SHOWNORMAL) };
    match code.0 as isize {
        n if n > 32 => Ok(()),
        // ERROR_CANCELLED : « Non » dans la fenêtre de Windows.
        5 | 1223 => Err("installation annulée : il faut répondre « Oui » quand Windows demande l'autorisation".into()),
        n => Err(format!("impossible de lancer l'installeur de VB-Cable (code {n})")),
    }
}

#[cfg(not(windows))]
fn run_as_admin(_exe: &Path) -> Result<(), String> {
    Err("l'installation de VB-Cable ne marche que sous Windows".into())
}

/// Télécharge le pack officiel et lance son installeur. Un pack déjà
/// décompressé est repris tel quel (« Relancer l'installeur »).
#[tauri::command]
pub async fn install_vb_cable(app: AppHandle) -> Result<(), String> {
    let page = match crate::online::client()?.get(PAGE_URL).timeout(Duration::from_secs(8)).send().await {
        Ok(res) => res.text().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    let url = pack_url(&page);
    let pack = url.rsplit('/').next().unwrap_or(FALLBACK_PACK).trim_end_matches(".zip").to_string();
    let root = app.path().app_data_dir().map_err(|e| e.to_string())?.join("vbcable");
    let dir = root.join(&pack);
    if find_setup(&dir).is_none() {
        let data = crate::youtube::fetch(&url, 20 << 20)
            .await
            .map_err(|_| "téléchargement de VB-Cable impossible : vérifie ta connexion, ou installe-le depuis son site".to_string())?;
        let dir = dir.clone();
        tauri::async_runtime::spawn_blocking(move || {
            // Les anciens packs ne servent plus.
            for old in fs::read_dir(&root).into_iter().flatten().flatten() {
                let _ = fs::remove_dir_all(old.path());
            }
            unpack(&data, &dir)
        })
        .await
        .map_err(|e| e.to_string())??;
    }
    let setup = find_setup(&dir).ok_or("installeur introuvable dans le pack de VB-Cable")?;
    tauri::async_runtime::spawn_blocking(move || run_as_admin(&setup)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_newest_pack_from_page() {
        // La vraie page cite aussi l'ancien pack (« Old package: …Pack43 »).
        let page = r#"<a href="https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack43.zip">old</a>
            <a href='Download_CABLE/VBCABLE_Driver_Pack47.zip'>new</a>"#;
        assert_eq!(pack_url(page), "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack47.zip");
        assert_eq!(pack_url(""), format!("{DOWNLOAD_BASE}{FALLBACK_PACK}"));
    }

    #[test]
    fn picks_setup_for_the_pc() {
        // Fichiers du vrai VBCABLE_Driver_Pack46.zip (le pilote ARM64 est
        // installé par VBCABLE_Setup_x64.exe).
        let names = ["readme.txt", "vbaudio_cable64arm_win10.sys", "VBCABLE_ControlPanel.exe", "VBCABLE_Setup.exe", "VBCABLE_Setup_x64.exe"];
        assert_eq!(pick_setup(&names, false), Some("VBCABLE_Setup_x64.exe"));
        // Pas d'installeur ARM à part dans le pack : celui en x64.
        assert_eq!(pick_setup(&names, true), Some("VBCABLE_Setup_x64.exe"));
        let arm = ["pack/VBCABLE_Setup_x64.exe", "pack/VBCABLE_Setup_ARM64.exe"];
        assert_eq!(pick_setup(&arm, true), Some("pack/VBCABLE_Setup_ARM64.exe"));
        assert_eq!(pick_setup(&["readme.txt"], false), None);
    }
}
