#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod manager;

use dm_engine::{Engine, Limiter, Options};
use manager::{Item, Manager};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Manager as _, State};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
fn default_folder(app: tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().download_dir().map_err(|e| e.to_string())
}

// `async` so that it runs inside the Tokio runtime.
#[tauri::command]
async fn add(m: State<'_, Manager>, urls: Vec<String>, folder: PathBuf) -> Result<(), String> {
    m.add(urls, folder)
}

#[tauri::command]
fn list(m: State<'_, Manager>) -> Vec<Item> {
    m.list()
}

#[tauri::command]
fn pause(m: State<'_, Manager>, id: u64) {
    m.pause(id);
}

#[tauri::command]
async fn resume(m: State<'_, Manager>, id: u64) -> Result<(), String> {
    m.resume(id);
    Ok(())
}

#[tauri::command]
fn remove(m: State<'_, Manager>, id: u64) {
    m.remove(id);
}

/// Only reveals the file. Downloads are never opened or executed from here.
#[tauri::command]
fn show_in_folder(app: tauri::AppHandle, m: State<'_, Manager>, id: u64) -> Result<(), String> {
    let file = m.file(id).ok_or("The file is not ready.")?;
    app.opener()
        .reveal_item_in_dir(file)
        .map_err(|e| e.to_string())
}

fn main() {
    let engine = Engine::new(Options::default(), Arc::new(Limiter::new(0)))
        .expect("could not start the download engine");
    tauri::Builder::default()
        // Must be first: a second launch focuses the running window.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Manager::new(engine))
        .invoke_handler(tauri::generate_handler![
            default_folder,
            add,
            list,
            pause,
            resume,
            remove,
            show_in_folder
        ])
        .run(tauri::generate_context!())
        .expect("could not start the window");
}
