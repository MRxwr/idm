#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod browser;
mod manager;

use dm_storage::Store;
use manager::{Event, Item, Manager, New, Settings};
use std::path::PathBuf;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager as _, RunEvent, State};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

const BACKGROUND: &str = "--background";

/// The window (and WebView2 with it) only exists while it is open, to save memory.
fn show(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }
    let app = app.clone();
    // Creating a window inside a tray or menu handler can deadlock on Windows.
    tauri::async_runtime::spawn(async move {
        let Some(config) = app.config().app.windows.first() else {
            return;
        };
        let built = tauri::WebviewWindowBuilder::from_config(&app, config).and_then(|b| b.build());
        if let Err(e) = built {
            eprintln!("could not open the window: {e}");
        }
    });
}

// Commands that may start downloads are `async` so they run inside the Tokio runtime.
#[tauri::command]
async fn add(
    m: State<'_, Manager>,
    urls: Vec<String>,
    folder: Option<PathBuf>,
    start_at: Option<u64>,
) -> Result<(), String> {
    m.add(
        urls.into_iter()
            .map(|url| New {
                url,
                folder: folder.clone(),
                start_at,
                ..Default::default()
            })
            .collect(),
    )
}

#[tauri::command]
fn list(m: State<'_, Manager>) -> Vec<Item> {
    m.list()
}

#[tauri::command]
async fn pause(m: State<'_, Manager>, id: u64) -> Result<(), String> {
    m.pause(id);
    Ok(())
}

#[tauri::command]
async fn resume(m: State<'_, Manager>, id: u64) -> Result<(), String> {
    m.resume(id);
    Ok(())
}

#[tauri::command]
async fn remove(m: State<'_, Manager>, id: u64) -> Result<(), String> {
    m.remove(id);
    Ok(())
}

#[tauri::command]
fn settings(m: State<'_, Manager>) -> Settings {
    m.settings()
}

#[tauri::command]
async fn save_settings(
    app: tauri::AppHandle,
    m: State<'_, Manager>,
    settings: Settings,
) -> Result<(), String> {
    let start = settings.start_with_windows;
    if start != m.settings().start_with_windows {
        let auto = app.autolaunch();
        if start { auto.enable() } else { auto.disable() }.map_err(|e| e.to_string())?;
    }
    m.set_settings(settings)
}

/// Only reveals the file. Downloads are never opened or executed from here.
#[tauri::command]
fn show_in_folder(app: tauri::AppHandle, m: State<'_, Manager>, id: u64) -> Result<(), String> {
    let file = m.file(id).ok_or("The file is not ready.")?;
    app.opener()
        .reveal_item_in_dir(file)
        .map_err(|e| e.to_string())
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data = app.path().app_data_dir()?;
    std::fs::create_dir_all(&data)?;
    let handle = app.handle().clone();
    let notify = Box::new(move |event| {
        let (title, body) = match event {
            Event::Completed(name) => ("Download complete", name),
            Event::Failed(name) => ("Download failed", name),
        };
        let _ = handle
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show();
    });
    let store = Store::open(&data.join("history.db"))?;
    let manager = Manager::new(store, &app.path().download_dir()?, notify)?;
    app.manage(manager.clone());
    if let Err(e) = browser::register(&data) {
        eprintln!("could not register the browser integration: {e}");
    }
    tauri::async_runtime::spawn(browser::serve(manager.clone()));
    tauri::async_runtime::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(1));
        loop {
            every.tick().await;
            manager.tick();
        }
    });

    let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    TrayIconBuilder::new()
        .icon(app.default_window_icon().ok_or("missing icon")?.clone())
        .tooltip("Download Manager")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show(app),
            // Progress is already on disk, so unfinished items resume next launch.
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show(tray.app_handle());
            }
        })
        .build(app)?;

    if !std::env::args().any(|a| a == BACKGROUND) {
        show(app.handle());
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if browser::is_host_launch(&args) {
        browser::run_host(&args, BACKGROUND);
        return;
    }
    tauri::Builder::default()
        // Must be first: a second launch focuses the running window.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|a| a == BACKGROUND) {
                show(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg(BACKGROUND)
                .build(),
        )
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            add,
            list,
            pause,
            resume,
            remove,
            settings,
            save_settings,
            show_in_folder
        ])
        .build(tauri::generate_context!())
        .expect("could not start the app")
        .run(|app, event| {
            // `code` is None when the last window closed, Some when Quit was chosen.
            if let RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                if app.state::<Manager>().settings().close_to_tray {
                    api.prevent_exit();
                }
            }
        });
}
