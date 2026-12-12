#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use serde::Serialize;
use std::{fs, path::Path};

#[derive(Serialize)]
struct Entry { name: String, path: String, directory: bool }
#[derive(Serialize)]
struct Folder { entries: Vec<Entry>, parent: Option<String>, truncated: bool }

#[tauri::command]
async fn pick_target(folder: bool) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dialog = rfd::FileDialog::new();
        let selected = if folder { dialog.pick_folder() } else { dialog.pick_file() };
        selected.map(|p| p.to_string_lossy().into_owned())
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_folder(path: String) -> Result<Folder, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = Path::new(&path);
        if !dir.is_absolute() || !dir.is_dir() { return Err("Папка не найдена".into()); }
        let parent = dir.parent().map(|p| p.to_string_lossy().into_owned());
        let mut entries = Vec::new();
        let mut truncated = false;
        for item in fs::read_dir(dir).map_err(|e| format!("Не удалось открыть папку: {e}"))? {
            let Ok(item) = item else { continue };
            if entries.len() == 500 { truncated = true; break; }
            let path = item.path();
            entries.push(Entry { name: item.file_name().to_string_lossy().into_owned(), directory: path.is_dir(), path: path.to_string_lossy().into_owned() });
        }
        entries.sort_by(|a,b| b.directory.cmp(&a.directory).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(Folder { entries, parent, truncated })
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn open_target(target: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let t = target.trim();
        if t.starts_with("https://") || t.starts_with("http://") || t.to_ascii_lowercase().starts_with("https://") || t.to_ascii_lowercase().starts_with("http://") {
            let u = url::Url::parse(t).map_err(|_| "Некорректный адрес сайта".to_string())?;
            if !matches!(u.scheme(), "https"|"http") || u.host_str().is_none() { return Err("Разрешены только HTTP(S)-сайты".into()); }
            return open::that(u.as_str()).map_err(|e| format!("Не удалось открыть сайт: {e}"));
        }
        let p = Path::new(t);
        if !p.is_absolute() || !p.exists() { return Err("Путь не найден. Проверьте ярлык в настройках.".into()); }
        open::that(p).map_err(|e| format!("Не удалось открыть объект: {e}"))
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn open_recycle_bin() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    { std::process::Command::new("explorer.exe").arg("shell:RecycleBinFolder").spawn().map(|_| ()).map_err(|e| e.to_string()) }
    #[cfg(not(target_os = "windows"))]
    { Err("Корзина доступна только в Windows".into()) }
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![pick_target, list_folder, open_target, open_recycle_bin])
        .run(tauri::generate_context!())
        .expect("Sora Desktop failed to start");
}
