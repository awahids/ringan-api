//! Ringan API desktop shell (Tauri). Replaces the former Electron shell:
//! starts the same local server (server.js, run by a bundled Node) and shows the UI in a native
//! webview. Data stays where the Electron version kept it:
//!   Windows: %APPDATA%\Ringan API\data      macOS: ~/Library/Application Support/Ringan API/data
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_shell::process::{CommandChild, CommandEvent};
use tauri_plugin_shell::ShellExt;

#[derive(Default)]
struct Server {
    child: Mutex<Option<CommandChild>>,
    /// Origin of the local server once it is up, e.g. "http://127.0.0.1:4877".
    origin: Arc<Mutex<Option<String>>>,
}

fn data_dir(app: &AppHandle) -> PathBuf {
    if let Ok(d) = std::env::var("RINGAN_DATA") {
        return PathBuf::from(d);
    }
    // Same folder as Electron's app.getPath('userData') + "/data", so existing collections stay put.
    let base = app.path().config_dir().unwrap_or_else(|_| PathBuf::from("."));
    base.join("Ringan API").join("data")
}

/// Key that encrypts AI provider keys in ai.json, stored in the OS credential store.
fn secret_key() -> Option<String> {
    let entry = keyring::Entry::new("Ringan API", "ai-key-encryption").ok()?;
    if let Ok(k) = entry.get_password() {
        if k.len() == 64 {
            return Some(k);
        }
    }
    let k = hex::encode(rand::random::<[u8; 32]>());
    entry.set_password(&k).ok()?;
    Some(k)
}

/// Which download fits this copy (used by the update check): the portable zip carries a `.portable` marker.
fn runtime_kind() -> &'static str {
    let portable = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(".portable").exists())).unwrap_or(false);
    if portable {
        "portable"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else if cfg!(windows) {
        "win"
    } else {
        "linux"
    }
}

/// Opens http(s) links that leave the app in the system browser.
fn open_external(app: &AppHandle, url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = app.opener().open_url(url, None::<&str>);
    }
}

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

fn show_error(app: &AppHandle, msg: &str) {
    if let Some(w) = main_window(app) {
        let _ = w.eval(&format!("window.ringanFail && window.ringanFail({})", serde_json::to_string(msg).unwrap_or_default()));
    }
}

fn start_server(app: &AppHandle) -> Result<(), String> {
    let res = app.path().resource_dir().map_err(|e| e.to_string())?.join("app");
    let server_js = res.join("server.js");
    if !server_js.exists() {
        return Err(format!("File aplikasi tidak ditemukan: {}", server_js.display()));
    }
    let data = data_dir(app);
    let mut envs: HashMap<String, String> = HashMap::new();
    envs.insert("RINGAN_DATA".into(), data.display().to_string());
    envs.insert("RINGAN_DESKTOP".into(), "tauri".into());
    envs.insert("RINGAN_RUNTIME".into(), runtime_kind().into());
    envs.insert("RINGAN_ARCH".into(), if cfg!(target_arch = "aarch64") { "arm64".into() } else { "x64".into() });
    if let Some(k) = secret_key() {
        envs.insert("RINGAN_SECRET_KEY".into(), k);
    }
    if let Ok(p) = std::env::var("PORT") {
        envs.insert("PORT".into(), p);
    }
    let (mut rx, child) = app
        .shell()
        .sidecar("node")
        .map_err(|e| e.to_string())?
        .args([server_js.display().to_string(), "--no-open".into()])
        .current_dir(res)
        .envs(envs)
        .spawn()
        .map_err(|e| format!("Node tidak bisa dijalankan: {e}"))?;
    let state = app.state::<Server>();
    *state.child.lock().unwrap() = Some(child);
    let origin = state.origin.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut log = String::new();
        let mut ready = false;
        while let Some(ev) = rx.recv().await {
            match ev {
                CommandEvent::Stdout(line) | CommandEvent::Stderr(line) => {
                    let text = String::from_utf8_lossy(&line).to_string();
                    if log.len() < 8000 {
                        log.push_str(&text);
                    }
                    if !ready {
                        if let Some(i) = text.find("http://127.0.0.1:") {
                            let url = text[i..].split_whitespace().next().unwrap_or("").to_string();
                            if let Ok(u) = url::Url::parse(&url) {
                                ready = true;
                                *origin.lock().unwrap() = Some(u.origin().ascii_serialization());
                                if let Some(w) = main_window(&app) {
                                    let _ = w.navigate(u);
                                }
                            }
                        }
                    }
                }
                CommandEvent::Terminated(t) => {
                    if !ready {
                        let how = match (t.code, t.signal) {
                            (Some(c), _) => format!("kode {c}"),
                            (None, Some(s)) => format!("dihentikan sistem, sinyal {s}"),
                            _ => "tanpa kode".into(),
                        };
                        let hint = if cfg!(target_os = "macos") && t.code.is_none() {
                            "\n\nmacOS menghentikan Node bawaan aplikasi. Unduh versi terbaru dari halaman rilis, atau jalankan di Terminal:\ncodesign --force --deep --sign - \"/Applications/Ringan API.app\""
                        } else {
                            ""
                        };
                        show_error(&app, &format!("Server berhenti ({how}).{hint}\n\n{}", log.trim()).trim_end().to_string());
                    }
                    break;
                }
                CommandEvent::Error(e) => {
                    if !ready {
                        show_error(&app, &e);
                    }
                }
                _ => {}
            }
        }
    });
    Ok(())
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let data = MenuItem::with_id(app, "open-data", "Buka folder data", true, None::<&str>)?;
    let reload = MenuItem::with_id(app, "reload", "Muat ulang", true, Some("CmdOrCtrl+R"))?;
    let app_menu = Submenu::with_items(app, "Ringan API", true, &[
        &PredefinedMenuItem::about(app, None, None)?,
        &PredefinedMenuItem::separator(app)?,
        &PredefinedMenuItem::hide(app, None)?,
        &PredefinedMenuItem::hide_others(app, None)?,
        &PredefinedMenuItem::separator(app)?,
        &PredefinedMenuItem::quit(app, None)?,
    ])?;
    let edit = Submenu::with_items(app, "Edit", true, &[
        &PredefinedMenuItem::undo(app, None)?,
        &PredefinedMenuItem::redo(app, None)?,
        &PredefinedMenuItem::separator(app)?,
        &PredefinedMenuItem::cut(app, None)?,
        &PredefinedMenuItem::copy(app, None)?,
        &PredefinedMenuItem::paste(app, None)?,
        &PredefinedMenuItem::select_all(app, None)?,
    ])?;
    let view = Submenu::with_items(app, "View", true, &[&reload, &PredefinedMenuItem::fullscreen(app, None)?])?;
    let window = Submenu::with_items(app, "Window", true, &[&PredefinedMenuItem::minimize(app, None)?, &PredefinedMenuItem::maximize(app, None)?, &PredefinedMenuItem::close_window(app, None)?])?;
    let help = Submenu::with_items(app, "Help", true, &[&data])?;
    Menu::with_items(app, &[&app_menu, &edit, &view, &window, &help])
}

fn create_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let origin = app.state::<Server>().origin.clone();
    let nav_app = app.clone();
    let new_app = app.clone();
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Ringan API")
        .inner_size(1440.0, 900.0)
        .min_inner_size(900.0, 560.0)
        .background_color(tauri::window::Color(0x15, 0x17, 0x1c, 0xff))
        .disable_drag_drop_handler()
        // The window never navigates away from the app: other links open in the system browser.
        .on_navigation(move |u| {
            let s = u.as_str();
            if u.scheme() == "tauri" || s.starts_with("http://tauri.localhost") || s.starts_with("about:") {
                return true;
            }
            let ok = origin.lock().unwrap().as_deref().map(|o| s.starts_with(o)).unwrap_or(false);
            if !ok {
                open_external(&nav_app, s);
            }
            ok
        })
        .on_new_window(move |u, _features| {
            open_external(&new_app, u.as_str());
            tauri::webview::NewWindowResponse::Deny
        })
        .build()
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = main_window(app) {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Server::default())
        .setup(|app| {
            let handle = app.handle().clone();
            if cfg!(target_os = "macos") {
                app.set_menu(build_menu(&handle)?)?;
            }
            create_window(&handle)?;
            if let Err(e) = start_server(&handle) {
                show_error(&handle, &e);
            }
            Ok(())
        })
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open-data" => {
                let _ = app.opener().open_path(data_dir(app).display().to_string(), None::<&str>);
            }
            "reload" => {
                if let Some(w) = main_window(app) {
                    let _ = w.eval("location.reload()");
                }
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("Ringan API gagal dijalankan")
        .run(|app, ev| {
            if let RunEvent::Exit = ev {
                if let Some(child) = app.state::<Server>().child.lock().unwrap().take() {
                    let _ = child.kill();
                }
            }
        });
}
