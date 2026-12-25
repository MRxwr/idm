//! The window process. It holds no download state and exits when the window closes.
use crate::{control, process, BACKGROUND};
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{Manager as _, RunEvent};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
async fn call(command: String, args: Option<Value>) -> Result<Value, String> {
    let mut message = json!({ "command": command });
    if let Some(args) = args.filter(|a| a.as_object().is_some_and(|o| !o.is_empty())) {
        message["args"] = args;
    }
    control::call(&message).await
}

/// Only reveals the file. Downloads are never opened or executed from here.
#[tauri::command]
async fn show_in_folder(app: tauri::AppHandle, id: u64) -> Result<(), String> {
    let path = control::call(&json!({"command": "file_path", "args": {"id": id}})).await?;
    let path = path.as_str().ok_or("The file is not ready.")?;
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|e| e.to_string())
}

/// Starts the engine if it is not already running.
async fn ensure_engine() {
    let ping = json!({"command": "settings"});
    if control::call(&ping).await.is_ok() {
        return;
    }
    if let Err(e) = process::spawn(&[BACKGROUND]) {
        eprintln!("could not start the engine: {e}");
        return;
    }
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if control::call(&ping).await.is_ok() {
            return;
        }
    }
}

/// With background running turned off, closing the window stops everything.
async fn stop_engine_if_wanted() {
    let settings = control::call(&json!({"command": "settings"})).await;
    if settings.is_ok_and(|s| s["close_to_tray"] == false) {
        let _ = control::call(&json!({"command": "quit"})).await;
    }
}

pub fn run() {
    let mut context = tauri::generate_context!();
    // A separate name, so the window's single-instance lock differs from the engine's.
    context.config_mut().identifier.push_str(".window");
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            tauri::async_runtime::block_on(ensure_engine());
            let config = app.config().app.windows.first().ok_or("no window")?.clone();
            tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?.build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![call, show_in_folder])
        .build(context)
        .expect("could not open the window")
        .run(|_, event| {
            if let RunEvent::Exit = event {
                tauri::async_runtime::block_on(stop_engine_if_wanted());
            }
        });
}
