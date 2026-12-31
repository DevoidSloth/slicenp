//! Desktop shell: connects the interface to one `slicenp_core::session::Session`.

use serde_json::Value;
use slicenp_core::session::Session;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{path::BaseDirectory, AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

/// Files passed on the command line or by the system, kept until the interface asks for them.
#[derive(Default)]
struct Opened(Mutex<Vec<String>>);

/// Slicing blocks for a long time, so every call gets its own thread. `progress` and `cancel` run alongside.
#[tauri::command]
async fn rpc(session: State<'_, Arc<Session>>, method: String, params: Value) -> Result<Value, String> {
    let s = session.inner().clone();
    tauri::async_runtime::spawn_blocking(move || s.call(&method, params).map_err(|e| e.to_string()))
        .await
        .map_err(|_| "The slicing engine stopped unexpectedly. Save your project and restart SliceNP.".to_string())?
}

#[tauri::command]
fn take_opened_files(opened: State<Opened>) -> Vec<String> {
    std::mem::take(&mut *opened.0.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Settings folder. SLICENP_CONFIG_DIR moves it, for portable installs and tests.
fn config_dir(app: &AppHandle) -> Result<PathBuf, String> {
    match std::env::var_os("SLICENP_CONFIG_DIR").filter(|d| !d.is_empty()) {
        Some(d) => Ok(d.into()),
        None => app.path().app_config_dir().map_err(|e| e.to_string()),
    }
}
fn user_packs(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(config_dir(app)?.join("packs"))
}
#[tauri::command]
fn packs_dir(app: AppHandle) -> Result<String, String> {
    Ok(user_packs(&app)?.to_string_lossy().into_owned())
}
#[tauri::command]
fn open_packs_dir(app: AppHandle) -> Result<(), String> {
    let d = user_packs(&app)?;
    std::fs::create_dir_all(&d).map_err(|e| format!("Cannot create {}: {e}", d.display()))?;
    app.opener().open_path(d.to_string_lossy(), None::<&str>).map_err(|e| format!("Cannot open {}: {e}", d.display()))
}

/// Starts the version that an update just installed.
#[tauri::command]
fn restart(app: AppHandle) {
    app.request_restart();
}

fn bambu_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let d = app.path().temp_dir().map_err(|e| e.to_string())?.join("SliceNP");
    std::fs::create_dir_all(&d).map_err(|e| format!("Cannot create {}: {e}", d.display()))?;
    Ok(d)
}
fn file_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).take(80).collect();
    let s = s.trim_matches([' ', '.']);
    if s.is_empty() { "plate".into() } else { s.into() }
}
/// Everything outside the unreserved characters of RFC 3986.
fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
fn bambu_url(path: &Path, name: &str) -> String {
    format!("bambu-connect://import-file?path={}&name={}&version=1.0.0", encode(&path.to_string_lossy()), encode(name))
}

/// Where to export the file that is handed to Bambu Connect.
#[tauri::command]
fn bambu_temp(app: AppHandle, name: String) -> Result<String, String> {
    Ok(bambu_dir(&app)?.join(format!("{}.gcode.3mf", file_name(&name))).to_string_lossy().into_owned())
}
/// The address is built here so the interface cannot open anything else.
#[tauri::command]
fn bambu_open(app: AppHandle, path: PathBuf, name: String) -> Result<(), String> {
    if path.parent() != Some(&bambu_dir(&app)?) || !path.is_file() {
        return Err("The exported file was not found.".into());
    }
    app.opener()
        .open_url(bambu_url(&path, &name), None::<&str>)
        .map_err(|e| format!("Bambu Connect did not open. Install it from Bambu Lab, or export the file and open it there. ({e})"))
}

fn open_files(app: &AppHandle, files: impl IntoIterator<Item = PathBuf>) {
    let files: Vec<String> = files.into_iter().filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned()).collect();
    if files.is_empty() {
        return;
    }
    app.state::<Opened>().0.lock().unwrap_or_else(|e| e.into_inner()).extend(files);
    let _ = app.emit("open-files", ());
}

/// The standard menu bar with "Check for Updates" where Mac apps keep it, below About.
#[cfg(target_os = "macos")]
fn mac_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem};
    let menu = Menu::default(app)?;
    if let Some(first) = menu.items()?.first().and_then(|m| m.as_submenu()) {
        first.insert(&MenuItem::with_id(app, "updates", "Check for Updates…", true, None::<&str>)?, 1)?;
    }
    Ok(menu)
}

pub fn run() {
    let mut builder = tauri::Builder::default();
    #[cfg(any(windows, target_os = "linux"))]
    {
        // Has to be the first plugin. Opening another file hands it to the running window.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            open_files(app, args.into_iter().skip(1).map(|a| Path::new(&cwd).join(a)));
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }));
    }
    #[cfg(target_os = "macos")]
    {
        builder = builder.menu(mac_menu).on_menu_event(|app, e| {
            if e.id() == "updates" {
                let _ = app.emit("check-updates", ());
            }
        });
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Opened::default())
        .setup(|app| {
            // Packs are only shipped when built with tauri.packs.conf.json. The user's own come from the settings folder.
            let packs = [app.path().resolve("packs", BaseDirectory::Resource).ok(), user_packs(app.handle()).ok()];
            let presets = config_dir(app.handle()).ok().map(|d| d.join("presets"));
            app.manage(Arc::new(Session::with_user(packs.into_iter().flatten().collect(), presets)));
            open_files(app.handle(), std::env::args_os().skip(1).map(PathBuf::from));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![rpc, take_opened_files, bambu_temp, bambu_open, packs_dir, open_packs_dir, restart])
        .build(tauri::generate_context!())
        .expect("SliceNP could not start")
        .run(|_app, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event {
                open_files(_app, urls.iter().filter_map(|u| u.to_file_path().ok()));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bambu_connect_address() {
        assert_eq!(bambu_url(Path::new("/tmp/a b&c.gcode.3mf"), "a b&c"), "bambu-connect://import-file?path=%2Ftmp%2Fa%20b%26c.gcode.3mf&name=a%20b%26c&version=1.0.0");
        assert_eq!(file_name("../x:y"), "_x_y");
        assert_eq!(file_name(" . "), "plate");
    }
}
