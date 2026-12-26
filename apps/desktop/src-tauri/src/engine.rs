//! The background process: downloads, history, schedule, tray and browser connection.
//! It has no window, so WebView2 is never loaded here.
use crate::control::{self, Command};
use crate::manager::{Event, Manager};
use crate::{browser, process, system, BACKGROUND};
use dm_storage::Store;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager as _, RunEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_notification::NotificationExt;

/// The window is its own process; it brings itself forward if already open.
fn open_window() {
    if let Err(e) = process::spawn(&[]) {
        eprintln!("could not open the window: {e}");
    }
}

/// A second copy exits at once, so this is safe to repeat.
fn open_box() {
    if let Err(e) = process::spawn(&[crate::dropbox::FLAG]) {
        eprintln!("could not open the floating box: {e}");
    }
}

async fn serve_window(app: tauri::AppHandle, manager: Manager) {
    let endpoint = control::endpoint();
    let result = dm_ipc::transport::serve_own(&endpoint, move |body| {
        let (app, manager) = (app.clone(), manager.clone());
        async move {
            let result = serde_json::from_slice::<Command>(&body)
                .map_err(|_| "invalid command".to_string())
                .and_then(|command| apply(&app, &manager, command));
            control::encode(result)
        }
    })
    .await;
    if let Err(e) = result {
        eprintln!("the window cannot connect: {e}");
    }
}

fn apply(
    app: &tauri::AppHandle,
    manager: &Manager,
    command: Command,
) -> Result<serde_json::Value, String> {
    if let Command::SaveSettings { settings } = &command {
        let start = settings.start_with_windows;
        if start != manager.settings().start_with_windows {
            let auto = app.autolaunch();
            if start { auto.enable() } else { auto.disable() }.map_err(|e| e.to_string())?;
        }
    }
    if matches!(command, Command::Quit) {
        let app = app.clone();
        // Leave time for the reply to be sent.
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            app.exit(0);
        });
    }
    let saving = matches!(command, Command::SaveSettings { .. });
    let result = control::run(manager, command);
    if saving && result.is_ok() && manager.settings().floating_box {
        open_box();
    }
    result
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data = app.path().app_data_dir()?;
    std::fs::create_dir_all(&data)?;
    let handle = app.handle().clone();
    let notify = Box::new(move |event| {
        let (title, body) = match event {
            Event::Completed(name) => ("Download complete", name),
            Event::Failed(name) => ("Download failed", name),
            Event::Attention => return open_window(),
            Event::Power(action) => return system::power(action),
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
    system::watch(manager.clone());
    if manager.settings().floating_box {
        open_box();
    }
    tauri::async_runtime::spawn(serve_window(app.handle().clone(), manager.clone()));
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
            "open" => open_window(),
            // Progress is already on disk, so unfinished items resume next launch.
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|_, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_window();
            }
        })
        .build(app)?;
    Ok(())
}

pub fn run() {
    let mut context = tauri::generate_context!();
    // The config describes the window process; the engine never has a window.
    context.config_mut().app.windows.clear();
    tauri::Builder::default()
        // Must be first: there is only ever one engine.
        .plugin(tauri_plugin_single_instance::init(|_, _, _| {}))
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg(BACKGROUND)
                .build(),
        )
        .setup(setup)
        .build(context)
        .expect("could not start the engine")
        .run(|_, event| {
            // There is never a window here, so only an explicit Quit may end the process.
            if let RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit();
            }
        });
}
