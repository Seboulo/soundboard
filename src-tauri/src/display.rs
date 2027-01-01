//! Affichage choisi dans « Réglages › Affichage » : gardé dans son propre
//! fichier (`affichage.json`), à part des sons et des réglages. Un fichier
//! abîmé est mis de côté et l'appli reprend l'affichage d'origine. Les images
//! de fond sont rangées à côté, dans `fonds/`, déjà réduites par l'interface.

use crate::config::{read_patiently, write_atomic};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

pub const FILE: &str = "affichage.json";
pub const IMAGES: &str = "fonds";
const MAX_TEXT: usize = 1024 * 1024;
const MAX_IMAGE: usize = 8 * 1024 * 1024;
/// Un affichage exporté contient son image de fond.
const MAX_EXPORT: u64 = 16 * 1024 * 1024;

/// Une seule écriture à la fois.
static BUSY: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
pub struct DisplayFile {
    text: Option<String>,
    /// Le fichier existait mais il était illisible : il a été mis de côté.
    broken: bool,
}

/// Forme minimale : au moins un affichage. L'interface vérifie chaque valeur.
pub fn valid(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("views")?.as_array().map(|a| !a.is_empty()))
        .unwrap_or(false)
}

fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub fn image_path(dir: &Path, id: &str) -> Option<PathBuf> {
    valid_id(id).then(|| dir.join(IMAGES).join(format!("{id}.jpg")))
}

fn is_jpeg(data: &[u8]) -> bool {
    data.starts_with(&[0xFF, 0xD8, 0xFF])
}

fn load(dir: &Path) -> DisplayFile {
    let path = dir.join(FILE);
    // Des octets qui ne sont pas du texte : abîmé aussi, pas « absent ».
    let text = match read_patiently(&path) {
        Some(text) => text,
        None if path.exists() => String::new(),
        None => return DisplayFile { text: None, broken: false },
    };
    if valid(&text) {
        drop_unused_images(dir, &text);
        return DisplayFile { text: Some(text), broken: false };
    }
    let _ = fs::rename(&path, path.with_extension("corrupt.json"));
    DisplayFile { text: None, broken: true }
}

fn save(dir: &Path, text: &str) -> Result<(), String> {
    if text.len() > MAX_TEXT || !valid(text) {
        return Err("affichage illisible".into());
    }
    write_atomic(&dir.join(FILE), text)
}

/// Images de fond remplacées : effacées au lancement suivant seulement, pour
/// que « Annuler » puisse les remettre.
fn drop_unused_images(dir: &Path, text: &str) {
    let Ok(list) = fs::read_dir(dir.join(IMAGES)) else { return };
    for path in list.flatten().map(|e| e.path()) {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if path.extension().is_some_and(|e| e == "jpg") && valid_id(id) && !text.contains(&format!("\"{id}\"")) {
            let _ = fs::remove_file(path);
        }
    }
}

fn save_image(dir: &Path, id: &str, data: &[u8]) -> Result<(), String> {
    let path = image_path(dir, id).ok_or("image inconnue")?;
    if data.len() > MAX_IMAGE || !is_jpeg(data) {
        return Err("cette image ne peut pas servir de fond".into());
    }
    fs::create_dir_all(dir.join(IMAGES)).map_err(|e| e.to_string())?;
    fs::write(path, data).map_err(|e| e.to_string())
}

/// Ce que la sauvegarde complète emporte : le fichier et ses images, avec
/// leur nom dans le .zip.
pub fn backup_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let file = dir.join(FILE);
    let Some(text) = fs::read_to_string(&file).ok().filter(|t| valid(t)) else { return Vec::new() };
    let mut files = vec![(FILE.to_string(), file)];
    for path in fs::read_dir(dir.join(IMAGES)).into_iter().flatten().flatten().map(|e| e.path()) {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).filter(|id| valid_id(id)) else { continue };
        if text.contains(&format!("\"{id}\"")) {
            files.push((format!("{IMAGES}/{id}.jpg"), path));
        }
    }
    files
}

/// Remet l'affichage d'une sauvegarde. Une sauvegarde d'avant cette version
/// n'en a pas : l'affichage actuel reste.
pub fn restore(dir: &Path, text: &str, images: Vec<(String, Vec<u8>)>) {
    if !valid(text) {
        return;
    }
    for (id, data) in images {
        let _ = save_image(dir, &id, &data);
    }
    let _ = save(dir, text);
}

fn dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_config_dir().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn load_display(app: AppHandle) -> Result<DisplayFile, String> {
    let dir = dir(&app)?;
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    Ok(load(&dir))
}

#[tauri::command]
pub async fn save_display(app: AppHandle, text: String) -> Result<(), String> {
    let dir = dir(&app)?;
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    save(&dir, &text)
}

#[tauri::command]
pub async fn save_background(app: AppHandle, id: String, data: Vec<u8>) -> Result<(), String> {
    save_image(&dir(&app)?, &id, &data)
}

#[tauri::command]
pub async fn load_background(app: AppHandle, id: String) -> Result<Vec<u8>, String> {
    let path = image_path(&dir(&app)?, &id).ok_or("image inconnue")?;
    fs::read(path).map_err(|e| e.to_string())
}

/// Enregistre un affichage dans un fichier, à garder ou à donner à un pote.
#[tauri::command]
pub async fn export_display(app: AppHandle, name: String, text: String) -> Result<bool, String> {
    let safe: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    let Some(dest) = app
        .dialog()
        .file()
        .set_title("Exporter cet affichage")
        .set_file_name(format!("Affichage {}.json", safe.trim()))
        .add_filter("Affichage", &["json"])
        .blocking_save_file()
        .and_then(|f| f.into_path().ok())
    else {
        return Ok(false);
    };
    fs::write(dest, text).map(|_| true).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn import_display(app: AppHandle) -> Result<Option<String>, String> {
    let Some(src) = app
        .dialog()
        .file()
        .set_title("Importer un affichage")
        .add_filter("Affichage", &["json"])
        .blocking_pick_file()
        .and_then(|f| f.into_path().ok())
    else {
        return Ok(None);
    };
    if fs::metadata(&src).map_err(|e| e.to_string())?.len() > MAX_EXPORT {
        return Err("ce fichier est trop gros pour être un affichage".into());
    }
    // Un fichier qui n'est pas du texte : l'interface dira qu'il est abîmé.
    fs::read(&src).map(|b| Some(String::from_utf8_lossy(&b).into_owned())).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sb-affichage-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    const OK: &str = r#"{"views":[{"n":"Normal","d":{"img":"fond1"}}]}"#;
    const JPG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2];

    #[test]
    fn saved_then_read_back() {
        let dir = folder("ok");
        assert!(load(&dir).text.is_none() && !load(&dir).broken);
        save(&dir, OK).unwrap();
        assert_eq!(load(&dir).text.as_deref(), Some(OK));
        // Un état illisible n'écrase jamais le bon.
        assert!(save(&dir, "{oups").is_err());
        assert!(save(&dir, r#"{"views":[]}"#).is_err());
        assert_eq!(load(&dir).text.as_deref(), Some(OK));
    }

    #[test]
    fn broken_file_is_set_aside() {
        for bad in [&b"{\"views\":[{"[..], b"", b"null", &[0xFF, 0xFE, 0x00, 0x41]] {
            let dir = folder("abime");
            fs::write(dir.join(FILE), bad).unwrap();
            let res = load(&dir);
            assert!(res.broken && res.text.is_none());
            assert!(!dir.join(FILE).exists() && dir.join("affichage.corrupt.json").exists());
            // Au lancement suivant, plus rien d'abîmé.
            assert!(!load(&dir).broken);
        }
    }

    #[test]
    fn images_are_checked_and_unused_ones_dropped() {
        let dir = folder("fonds");
        for bad in ["../x", "", "A", "a.b", "c:\\x"] {
            assert!(save_image(&dir, bad, JPG).is_err(), "{bad}");
        }
        assert!(save_image(&dir, "fond1", b"MZ").is_err());
        save_image(&dir, "fond1", JPG).unwrap();
        save_image(&dir, "vieux", JPG).unwrap();
        save(&dir, OK).unwrap();
        load(&dir);
        assert!(image_path(&dir, "fond1").unwrap().exists());
        assert!(!image_path(&dir, "vieux").unwrap().exists());
    }
}
