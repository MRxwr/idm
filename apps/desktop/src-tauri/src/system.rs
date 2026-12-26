//! Things the engine asks of the operating system: clipboard, sleep and shutdown.
use crate::manager::{category, Action, Manager, New};
use std::time::Duration;

/// A copied link that looks like a file (not an ordinary web page).
pub fn downloadable(text: &str) -> Option<String> {
    let text = text.trim();
    if text.len() > 4096 || text.contains(char::is_whitespace) {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let name = dm_common::filename::from_url(&url);
    let kind = category(&name);
    // Images and text are copied too often to be worth asking about.
    (kind != "Other" && kind != "Images" && !name.ends_with(".txt")).then(|| text.to_string())
}

/// Runs on its own thread: the sleep block belongs to the thread that requested it.
pub fn watch(manager: Manager) {
    let runtime = tauri::async_runtime::handle();
    std::thread::spawn(move || {
        let _runtime = runtime.inner().enter();
        let mut clipboard = None;
        let mut last: Option<String> = None;
        let mut awake = false;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let settings = manager.settings();
            let wanted = settings.keep_awake && manager.downloading();
            if wanted != awake {
                awake = wanted;
                keep_awake(awake);
            }
            if !settings.clipboard_watch {
                clipboard = None;
                last = None;
                continue;
            }
            let first = clipboard.is_none();
            if first {
                clipboard = arboard::Clipboard::new().ok();
            }
            let Some(text) = clipboard.as_mut().and_then(|c| c.get_text().ok()) else {
                continue;
            };
            if last.as_deref() == Some(text.as_str()) {
                continue;
            }
            last = Some(text.clone());
            // What was copied before watching started is left alone.
            if first {
                continue;
            }
            if let Some(url) = downloadable(&text) {
                // Fails harmlessly if the link is already in the list.
                let _ = manager.add(vec![New {
                    url,
                    confirm: true,
                    ..Default::default()
                }]);
            }
        }
    });
}

#[cfg(windows)]
fn keep_awake(on: bool) {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
    };
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: takes a plain flag value.
    unsafe {
        SetThreadExecutionState(flags);
    }
}

#[cfg(windows)]
pub fn power(action: Action) {
    match action {
        Action::None => {}
        Action::Sleep => {
            // SAFETY: plain flags. Sleep (not hibernate), do not force, keep wake timers.
            unsafe {
                windows_sys::Win32::System::Power::SetSuspendState(
                    false as _, false as _, false as _,
                );
            }
        }
        Action::Shutdown => {
            // A fixed system program with fixed arguments; nothing from outside is passed.
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let exe = std::path::Path::new(&root).join(r"System32\shutdown.exe");
            if let Err(e) = std::process::Command::new(exe)
                .args(["/s", "/t", "0"])
                .spawn()
            {
                eprintln!("could not shut down: {e}");
            }
        }
    }
}

#[cfg(not(windows))]
fn keep_awake(_on: bool) {}

#[cfg(not(windows))]
pub fn power(action: Action) {
    eprintln!("power actions are only available on Windows: {action:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_file_links_are_offered() {
        assert!(downloadable(" https://x.com/setup.exe?k=1 ").is_some());
        for no in [
            "https://x.com/page",
            "https://x.com/index.html",
            "https://x.com/a.png",
            "ftp://x/a.zip",
            "see https://x/a.zip",
        ] {
            assert!(downloadable(no).is_none(), "{no}");
        }
    }
}
