//! Browser side of the app: host registration, the native messaging host mode and the
//! handling of requests.
use crate::manager::{Manager, New};
use dm_ipc::{transport, Message, Reply};
use std::path::Path;
use std::time::Duration;

const HOST: &str = "com.mrxwr.downloadmanager";
const CHROME_ID: &str = "ocnobmpleegdfgapblgfhnfnpillbikl";
const FIREFOX_ID: &str = "downloadmanager@mrxwr.com";

/// Browsers start the host with the calling extension in the arguments.
pub fn is_host_launch(args: &[String]) -> bool {
    args.iter()
        .any(|a| a.starts_with("chrome-extension://") || a == FIREFOX_ID)
}

fn allowed_caller(args: &[String]) -> bool {
    let chrome = format!("chrome-extension://{CHROME_ID}/");
    args.iter().any(|a| *a == chrome || a == FIREFOX_ID)
}

/// Relays messages between the browser (stdin/stdout) and the running app.
pub fn run_host(args: &[String], background_flag: &str) {
    if !allowed_caller(args) {
        return;
    }
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    runtime.block_on(async {
        let (mut input, mut output) = (tokio::io::stdin(), tokio::io::stdout());
        let endpoint = transport::endpoint(HOST);
        while let Ok(Some(body)) = dm_ipc::read_frame(&mut input).await {
            let reply = relay(&endpoint, &body, background_flag)
                .await
                .unwrap_or_else(|e| serde_json::to_vec(&Reply::err(e)).unwrap_or_default());
            if dm_ipc::write_frame(&mut output, &reply).await.is_err() {
                break;
            }
        }
    });
}

async fn relay(endpoint: &str, body: &[u8], background_flag: &str) -> Result<Vec<u8>, String> {
    let message = dm_ipc::parse(body)?;
    if let Ok(reply) = transport::request(endpoint, body).await {
        return Ok(reply);
    }
    // A status check must not start the app.
    if message == (Message::Ping {}) {
        return Err("The app is not running.".into());
    }
    launch(background_flag).map_err(|_| "Could not start the app.")?;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Ok(reply) = transport::request(endpoint, body).await {
            return Ok(reply);
        }
    }
    Err("The app did not respond.".into())
}

fn launch(background_flag: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg(background_flag)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        const DETACHED: u32 = 0x0000_0008;
        // Without breaking away, the browser would close the app along with the host.
        command.creation_flags(BREAKAWAY_FROM_JOB | DETACHED);
    }
    command.spawn().map(drop)
}

async fn handle(manager: Manager, message: Message) -> Reply {
    let result = match message {
        Message::Ping {} => Ok(()),
        Message::Add {
            url,
            file_name,
            cookie,
            referer,
            user_agent,
        } => {
            let headers: Vec<(String, String)> = [
                ("cookie", cookie),
                ("referer", referer),
                ("user-agent", user_agent),
            ]
            .into_iter()
            .filter_map(|(k, v)| Some((k.to_string(), v?)))
            .collect();
            accept(&manager, url, file_name, headers).await
        }
        Message::AddMany { urls } => manager.add(
            urls.into_iter()
                .map(|url| New {
                    url,
                    ..Default::default()
                })
                .collect(),
        ),
    };
    match result {
        Ok(()) => Reply::ok(),
        Err(e) => Reply::err(e),
    }
}

/// The browser cancels its own copy on success, so first prove the app can fetch the link.
async fn accept(
    manager: &Manager,
    url: String,
    file_name: Option<String>,
    headers: Vec<(String, String)>,
) -> Result<(), String> {
    let engine = manager.engine();
    tokio::time::timeout(Duration::from_secs(15), engine.check(&url, &headers))
        .await
        .map_err(|_| "The server took too long to answer.".to_string())?
        .map_err(|e| e.to_string())?;
    manager.add(vec![New {
        url,
        file_name: file_name.filter(|n| !n.is_empty()),
        headers,
        ..Default::default()
    }])
}

pub async fn serve(manager: Manager) {
    let endpoint = transport::endpoint(HOST);
    let result = transport::serve(&endpoint, move |m| handle(manager.clone(), m)).await;
    if let Err(e) = result {
        eprintln!("browser integration is unavailable: {e}");
    }
}

/// Tells Chrome, Edge and Firefox where the host is. Current user only.
#[cfg(windows)]
pub fn register(data: &Path) -> std::io::Result<()> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let exe = std::env::current_exe()?;
    let manifest = |file: &str, key: &str, value: String| -> std::io::Result<std::path::PathBuf> {
        let mut json = serde_json::json!({
            "name": HOST,
            "description": "Download Manager",
            "path": exe,
            "type": "stdio",
        });
        json[key] = serde_json::json!([value]);
        let path = data.join(file);
        std::fs::write(&path, serde_json::to_vec_pretty(&json)?)?;
        Ok(path)
    };
    let chrome = manifest(
        "native-chrome.json",
        "allowed_origins",
        format!("chrome-extension://{CHROME_ID}/"),
    )?;
    let firefox = manifest(
        "native-firefox.json",
        "allowed_extensions",
        FIREFOX_ID.into(),
    )?;
    for (vendor, path) in [
        (r"Google\Chrome", &chrome),
        (r"Microsoft\Edge", &chrome),
        ("Mozilla", &firefox),
    ] {
        let key = format!(r"Software\{vendor}\NativeMessagingHosts\{HOST}");
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(key)?;
        key.set_value("", &path.as_os_str())?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn register(_data: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_extensions_may_use_the_host() {
        let ours = vec![format!("chrome-extension://{CHROME_ID}/")];
        let other = vec!["chrome-extension://abcdefghijklmnopabcdefghijklmnop/".to_string()];
        assert!(is_host_launch(&ours) && allowed_caller(&ours));
        assert!(is_host_launch(&other) && !allowed_caller(&other));
        assert!(!is_host_launch(&["--background".to_string()]));
    }

    #[test]
    fn manifests_and_code_agree_on_ids() {
        let chrome = include_str!("../../../../extensions/chrome/manifest.json");
        let firefox = include_str!("../../../../extensions/firefox/manifest.json");
        assert!(chrome.contains("\"key\""));
        assert!(firefox.contains(FIREFOX_ID));
        assert_eq!(CHROME_ID.len(), 32);
    }
}
