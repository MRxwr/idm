//! What the window may ask of the background engine.
use crate::manager::{expand, Action, Manager, New, Settings};
use dm_ipc::transport;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

const PIPE: &str = "com.mrxwr.downloadmanager.control";

pub fn endpoint() -> String {
    transport::endpoint(PIPE)
}

#[derive(Deserialize)]
#[serde(tag = "command", content = "args", rename_all = "snake_case")]
pub enum Command {
    Add {
        urls: Vec<String>,
        folder: Option<PathBuf>,
        #[serde(rename = "startAt")]
        start_at: Option<u64>,
        sha256: Option<String>,
    },
    Start {
        id: u64,
        name: String,
        folder: PathBuf,
        sha256: String,
        later: bool,
    },
    SetUrl {
        id: u64,
        url: String,
    },
    Shift {
        id: u64,
        up: bool,
    },
    Limit {
        id: u64,
        kib: u64,
    },
    Logins,
    SaveLogin {
        site: String,
        user: String,
        password: String,
    },
    DeleteLogin {
        host: String,
    },
    Power,
    WhenFinished {
        action: Action,
    },
    List,
    Pause {
        id: u64,
    },
    Resume {
        id: u64,
    },
    Remove {
        id: u64,
        #[serde(rename = "deleteFiles")]
        delete_files: bool,
    },
    Settings,
    SaveSettings {
        settings: Box<Settings>,
    },
    FilePath {
        id: u64,
    },
    Quit,
}

/// Runs one command. `Quit` is left to the caller, which owns the process.
pub fn run(m: &Manager, command: Command) -> Result<Value, String> {
    Ok(match command {
        Command::Add {
            urls,
            folder,
            start_at,
            sha256,
        } => {
            let mut links = Vec::new();
            for url in &urls {
                links.extend(expand(url)?);
            }
            // One link gets the confirmation box; a batch starts at once.
            let confirm = links.len() == 1 && start_at.is_none() && m.settings().confirm_downloads;
            let sha256 = sha256.filter(|s| !s.trim().is_empty());
            if sha256.is_some() && links.len() > 1 {
                return Err("A checksum works with a single link.".into());
            }
            m.add(
                links
                    .into_iter()
                    .map(|url| New {
                        url,
                        folder: folder.clone(),
                        start_at,
                        sha256: sha256.clone(),
                        confirm,
                        ..Default::default()
                    })
                    .collect(),
            )?;
            Value::Null
        }
        Command::Start {
            id,
            name,
            folder,
            sha256,
            later,
        } => {
            m.start(id, &name, folder, &sha256, later)?;
            Value::Null
        }
        Command::SetUrl { id, url } => {
            m.set_url(id, &url)?;
            Value::Null
        }
        Command::Shift { id, up } => {
            m.shift(id, up);
            Value::Null
        }
        Command::Limit { id, kib } => {
            m.set_limit(id, kib);
            Value::Null
        }
        Command::Logins => json!(m.logins()),
        Command::SaveLogin {
            site,
            user,
            password,
        } => {
            m.save_login(&site, &user, &password)?;
            Value::Null
        }
        Command::DeleteLogin { host } => {
            m.delete_login(&host)?;
            Value::Null
        }
        Command::Power => json!(m.power()),
        Command::WhenFinished { action } => {
            m.set_when_finished(action);
            Value::Null
        }
        Command::List => json!(m.list()),
        Command::Pause { id } => {
            m.pause(id);
            Value::Null
        }
        Command::Resume { id } => {
            m.resume(id);
            Value::Null
        }
        Command::Remove { id, delete_files } => {
            m.remove(id, delete_files);
            Value::Null
        }
        Command::Settings => json!(m.settings()),
        Command::SaveSettings { settings } => {
            m.set_settings(*settings)?;
            Value::Null
        }
        Command::FilePath { id } => json!(m.file(id).ok_or("The file is not ready.")?),
        Command::Quit => Value::Null,
    })
}

/// Wire form of a result: `{"ok": value}` or `{"err": message}`.
pub fn encode(result: Result<Value, String>) -> Vec<u8> {
    let v = match result {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e }),
    };
    serde_json::to_vec(&v).unwrap_or_default()
}

pub async fn call(command: &Value) -> Result<Value, String> {
    let body = serde_json::to_vec(command).map_err(|e| e.to_string())?;
    let reply = transport::request(&endpoint(), &body)
        .await
        .map_err(|_| "The background engine is not running.".to_string())?;
    let mut v: Value = serde_json::from_slice(&reply).map_err(|e| e.to_string())?;
    match v.get("err").and_then(Value::as_str) {
        Some(e) => Err(e.to_string()),
        None => Ok(v["ok"].take()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dm_storage::Store;

    #[tokio::test]
    async fn commands_parse_and_run() {
        let m = Manager::new(
            Store::in_memory().unwrap(),
            &std::env::temp_dir(),
            Box::new(|_| {}),
        )
        .unwrap();
        let parse = |v: Value| serde_json::from_value::<Command>(v).unwrap();
        let listed = run(&m, parse(json!({"command": "list"}))).unwrap();
        assert_eq!(listed, json!([]));
        let mut s = run(&m, parse(json!({"command": "settings"}))).unwrap();
        s["max_active"] = json!(5);
        run(
            &m,
            parse(json!({"command": "save_settings", "args": {"settings": s}})),
        )
        .unwrap();
        assert_eq!(m.settings().max_active, 5);
        let bad = json!({"command": "add", "args": {"urls": ["ftp://x"], "folder": null, "startAt": null, "sha256": null}});
        assert!(run(&m, parse(bad)).is_err());
        assert!(serde_json::from_value::<Command>(json!({"command": "exec"})).is_err());
    }
}
