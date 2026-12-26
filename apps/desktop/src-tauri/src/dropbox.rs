//! The floating box: a small always-on-top window that accepts dragged links. It is its
//! own process, which exits when the setting is turned off or the engine stops.
use crate::control;
use crate::ui;
use serde_json::json;
use std::time::Duration;
use tauri::Manager as _;

pub const FLAG: &str = "--dropbox";

pub fn run() {
    let mut context = tauri::generate_context!();
    context.config_mut().identifier.push_str(".dropbox");
    context.config_mut().app.windows.clear();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|_, _, _| {}))
        .setup(|app| {
            let window = tauri::WebviewWindowBuilder::new(
                app,
                "drop",
                tauri::WebviewUrl::App("index.html#drop".into()),
            )
            .title("Drop links")
            .inner_size(96.0, 96.0)
            .resizable(false)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .disable_drag_drop_handler()
            .build()?;
            // Bottom-right of the screen, clear of the taskbar.
            if let Some(monitor) = window.primary_monitor()? {
                let (size, scale) = (monitor.size(), monitor.scale_factor());
                let offset = (180.0 * scale) as u32;
                window.set_position(tauri::PhysicalPosition::new(
                    size.width.saturating_sub(offset),
                    size.height.saturating_sub(offset),
                ))?;
            }
            let app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let wanted = control::call(&json!({"command": "settings"}))
                        .await
                        .is_ok_and(|s| s["floating_box"] == true);
                    if !wanted {
                        if let Some(w) = app.get_webview_window("drop") {
                            let _ = w.close();
                        }
                        app.exit(0);
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![ui::call])
        .run(context)
        .expect("could not open the floating box");
}
