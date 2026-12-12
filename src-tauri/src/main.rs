#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use serde::{Serialize, Deserialize};
use tauri::{Manager, menu::{Menu, MenuItem}, tray::TrayIconBuilder};
use tauri_plugin_autostart::ManagerExt;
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
        if let Some(id) = t.strip_prefix("steam://rungameid/") {
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) { return Err("Некорректный ID игры Steam".into()); }
            return open::that(t).map_err(|e| e.to_string());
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

fn entry(path: std::path::PathBuf) -> Option<Entry> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    if name.eq_ignore_ascii_case("desktop.ini") || name.starts_with('.') { return None; }
    Some(Entry { name, directory: path.is_dir(), path: path.to_string_lossy().into_owned() })
}

#[tauri::command]
async fn import_desktop() -> Result<Vec<Entry>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut roots = Vec::new();
        if let Some(p) = dirs::desktop_dir() { roots.push(p); }
        if let Some(p) = std::env::var_os("PUBLIC") { roots.push(std::path::PathBuf::from(p).join("Desktop")); }
        let mut out = Vec::new();
        for root in roots {
            if let Ok(items) = fs::read_dir(root) {
                for f in items.flatten().take(2000) {
                    if let Some(e) = entry(f.path()) { out.push(e); }
                }
            }
        }
        out.sort_by(|a,b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out.dedup_by(|a,b| a.path.eq_ignore_ascii_case(&b.path));
        out
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_many(folders: bool) -> Result<Vec<Entry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dialog = rfd::FileDialog::new();
        let paths = if folders { dialog.pick_folders() } else { dialog.pick_files() };
        paths.unwrap_or_default().into_iter().filter_map(entry).collect()
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn inspect_paths(paths: Vec<String>) -> Result<Vec<Entry>, String> {
    tauri::async_runtime::spawn_blocking(move || paths.into_iter().take(2000)
        .map(std::path::PathBuf::from).filter(|p| p.is_absolute() && p.exists())
        .filter_map(entry).collect()).await.map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct RegionRect { x: i32, y: i32, w: i32, h: i32, radius: i32 }

#[tauri::command]
fn desktop_regions(window: tauri::WebviewWindow, rects: Vec<RegionRect>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::{Foundation::{POINT, RECT}, Graphics::Gdi::{CreateRectRgn, CreateRoundRectRgn, CombineRgn, DeleteObject, RGN_OR, ClientToScreen, SetWindowRgn}, UI::WindowsAndMessaging::GetWindowRect};
        let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as windows_sys::Win32::Foundation::HWND;
        unsafe {
            let mut wr: RECT = std::mem::zeroed();
            let mut origin = POINT { x: 0, y: 0 };
            if GetWindowRect(hwnd, &mut wr) == 0 || ClientToScreen(hwnd, &mut origin) == 0 { return Err("Не удалось определить границы рабочего стола".into()); }
            let ox = origin.x - wr.left;
            let oy = origin.y - wr.top;
            let region = CreateRectRgn(0,0,0,0);
            if region.is_null() { return Err("Не удалось создать область виджетов".into()); }
            for r in rects.into_iter().take(32) {
                if r.w <= 0 || r.h <= 0 { continue; }
                let x = r.x.saturating_add(ox);
                let y = r.y.saturating_add(oy);
                let part = if r.radius > 0 { CreateRoundRectRgn(x,y,x.saturating_add(r.w),y.saturating_add(r.h),r.radius,r.radius) } else { CreateRectRgn(x,y,x.saturating_add(r.w),y.saturating_add(r.h)) };
                if !part.is_null() { CombineRgn(region, region, part, RGN_OR); DeleteObject(part); }
            }
            if SetWindowRgn(hwnd, region, 1) == 0 { DeleteObject(region); return Err("Не удалось применить области виджетов".into()); }
        }
    }
    #[cfg(not(target_os = "windows"))]
    { let _ = (window, rects); }
    Ok(())
}

#[tauri::command]
fn startup_status(app: tauri::AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
fn set_startup(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    if enabled { app.autolaunch().enable() } else { app.autolaunch().disable() }.map_err(|e| e.to_string())
}

fn walk_shortcuts(root: &Path, depth: usize, out: &mut Vec<Entry>) {
    if depth > 7 || out.len() >= 2000 { return; }
    if let Ok(items) = fs::read_dir(root) {
        for f in items.flatten() {
            if out.len() >= 2000 { break; }
            let p = f.path();
            let Ok(kind) = f.file_type() else { continue };
            if kind.is_dir() { walk_shortcuts(&p, depth+1, out); }
            else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url")) {
                if let Some(e) = entry(p) { out.push(e); }
            }
        }
    }
}

#[tauri::command]
async fn discover_apps() -> Result<Vec<Entry>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut out = Vec::new();
        for var in ["APPDATA", "ProgramData"] {
            if let Some(p) = std::env::var_os(var) {
                walk_shortcuts(&std::path::PathBuf::from(p).join("Microsoft").join("Windows").join("Start Menu").join("Programs"),0,&mut out);
            }
        }
        out.sort_by_key(|e| e.name.to_lowercase());
        out
    }).await.map_err(|e| e.to_string())
}

fn vdf_pair(line: &str) -> Option<(&str,&str)> {
    let mut parts = line.split('"');
    parts.next()?; let key=parts.next()?; parts.next()?; let value=parts.next()?;
    Some((key,value))
}

#[tauri::command]
async fn discover_steam() -> Result<Vec<Entry>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut roots = Vec::new();
        #[cfg(target_os = "windows")]
        {
            use winreg::{enums::HKEY_CURRENT_USER, RegKey};
            if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Valve\Steam") {
                if let Ok(p) = key.get_value::<String,_>("SteamPath") { roots.push(std::path::PathBuf::from(p)); }
            }
        }
        if let Some(p) = std::env::var_os("ProgramFiles(x86)") { roots.push(std::path::PathBuf::from(p).join("Steam")); }
        let mut libraries = roots.clone();
        for root in roots {
            if let Ok(vdf) = fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
                for (k,v) in vdf.lines().filter_map(vdf_pair) {
                    if k == "path" { libraries.push(std::path::PathBuf::from(v.replace(r"\\", r"\"))); }
                }
            }
        }
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for lib in libraries {
            let Ok(files) = fs::read_dir(lib.join("steamapps")) else { continue };
            for f in files.flatten().take(5000) {
                let p = f.path();
                let n = f.file_name(); let n = n.to_string_lossy();
                if !n.starts_with("appmanifest_") || !n.ends_with(".acf") { continue; }
                let id = &n[12..n.len()-4];
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) || seen.contains(id) { continue; }
                let Ok(acf) = fs::read_to_string(p) else { continue };
                let Some((_,name)) = acf.lines().filter_map(vdf_pair).find(|(k,_)| *k=="name") else { continue };
                seen.insert(id.to_owned());
                out.push(Entry { name:name.to_owned(), path:format!("steam://rungameid/{id}"), directory:false });
            }
        }
        out.sort_by_key(|e| e.name.to_lowercase()); out
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_backup(contents: String) -> Result<bool, String> {
    if contents.len() > 25 * 1024 * 1024 { return Err("Резервная копия слишком большая".into()); }
    tauri::async_runtime::spawn_blocking(move || {
        let Some(p) = rfd::FileDialog::new().set_file_name("Sora-Desktop-backup.json").add_filter("JSON", &["json"]).save_file() else { return Ok(false); };
        fs::write(p, contents).map_err(|e| e.to_string())?; Ok(true)
    }).await.map_err(|e| e.to_string())?
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") { let _ = w.unminimize(); let _ = w.show(); }
        }))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .setup(|app| {
            let show = MenuItem::with_id(app, "show", "Показать виджеты", true, None::<&str>)?;
            let hide = MenuItem::with_id(app, "hide", "Скрыть виджеты", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &hide, &quit])?;
            let mut tray = TrayIconBuilder::new().menu(&menu).tooltip("Sora Desktop");
            if let Some(icon) = app.default_window_icon() { tray = tray.icon(icon.clone()); }
            tray.on_menu_event(|app, e| match e.id.as_ref() {
                "show" => { if let Some(w) = app.get_webview_window("main") { let _ = w.unminimize(); let _ = w.show(); } },
                "hide" => { if let Some(w) = app.get_webview_window("main") { let _ = w.hide(); } },
                "quit" => app.exit(0),
                _ => {}
            }).build(app)?;
            if let Ok(dir) = app.path().app_config_dir() {
                let marker = dir.join("desktop-mode-initialized");
                if !marker.exists() && fs::create_dir_all(&dir).is_ok() {
                    if app.autolaunch().enable().is_ok() { let _ = fs::write(marker, "1"); }
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close(); let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![pick_target, list_folder, open_target, open_recycle_bin, import_desktop, pick_many, inspect_paths, desktop_regions, startup_status, set_startup, discover_apps, discover_steam, save_backup])
        .run(tauri::generate_context!())
        .expect("Sora Desktop failed to start");
}
