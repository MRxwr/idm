//! The download list, independent of Tauri so it can be tested.
//! The list is held in memory only: saved history arrives with the storage crate.
use dm_engine::{CancellationToken, Engine, Outcome, Progress, Request};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::{watch, Semaphore};

const SIMULTANEOUS: usize = 3;

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Downloading,
    Pausing,
    Paused,
    Completed,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: u64,
    pub name: String,
    pub status: Status,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub connections: usize,
    pub error: Option<String>,
}

struct Entry {
    item: Item,
    request: Request,
    stop: CancellationToken,
    progress: watch::Receiver<Progress>,
    file: Option<PathBuf>,
}

pub struct Manager {
    engine: Arc<Engine>,
    entries: Arc<Mutex<Vec<Entry>>>,
    slots: Arc<Semaphore>,
    next_id: Mutex<u64>,
}

impl Manager {
    pub fn new(engine: Engine) -> Self {
        Self {
            engine: Arc::new(engine),
            entries: Default::default(),
            slots: Arc::new(Semaphore::new(SIMULTANEOUS)),
            next_id: Mutex::new(0),
        }
    }

    /// Adds links. Must be called inside a Tokio runtime.
    pub fn add(&self, urls: Vec<String>, dir: PathBuf) -> Result<(), String> {
        if !dir.is_absolute() {
            return Err("Choose a folder to save into.".into());
        }
        let parsed = urls
            .iter()
            .map(|u| match url::Url::parse(u) {
                Ok(p) if matches!(p.scheme(), "http" | "https") => Ok(p),
                _ => Err("Only http and https links are supported.".to_string()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (url, parsed) in urls.into_iter().zip(parsed) {
            let mut entries = self.entries.lock().unwrap();
            if entries
                .iter()
                .any(|e| e.request.url == url && e.item.status != Status::Completed)
            {
                return Err("That link is already in the list.".into());
            }
            let id = {
                let mut n = self.next_id.lock().unwrap();
                *n += 1;
                *n
            };
            entries.push(Entry {
                item: Item {
                    id,
                    name: dm_common::filename::from_url(&parsed),
                    status: Status::Queued,
                    downloaded: 0,
                    total: None,
                    connections: 0,
                    error: None,
                },
                request: Request {
                    url,
                    dir: dir.clone(),
                    ..Default::default()
                },
                stop: CancellationToken::new(),
                progress: watch::channel(Progress::default()).1,
                file: None,
            });
            drop(entries);
            self.start(id);
        }
        Ok(())
    }

    fn start(&self, id: u64) {
        let (tx, rx) = watch::channel(Progress::default());
        let stop = CancellationToken::new();
        let request = {
            let mut entries = self.entries.lock().unwrap();
            let Some(e) = entries.iter_mut().find(|e| e.item.id == id) else {
                return;
            };
            e.item.status = Status::Queued;
            e.item.error = None;
            e.stop = stop.clone();
            e.progress = rx;
            e.request.clone()
        };
        let (engine, entries, slots) = (
            self.engine.clone(),
            self.entries.clone(),
            self.slots.clone(),
        );
        tokio::spawn(async move {
            let update = |f: &dyn Fn(&mut Entry)| {
                if let Some(e) = entries.lock().unwrap().iter_mut().find(|e| e.item.id == id) {
                    f(e)
                }
            };
            let _permit = tokio::select! {
                p = slots.acquire_owned() => p,
                _ = stop.cancelled() => return update(&|e| e.item.status = Status::Paused),
            };
            update(&|e| {
                if e.item.status == Status::Queued {
                    e.item.status = Status::Downloading
                }
            });
            let result = engine.download(&request, stop, tx).await;
            update(&|e| {
                sync(e);
                e.item.connections = 0;
                match &result {
                    Ok(Outcome::Completed(path)) => {
                        e.item.status = Status::Completed;
                        if let Some(n) = path.file_name() {
                            e.item.name = n.to_string_lossy().into_owned();
                        }
                        e.file = Some(path.clone());
                    }
                    Ok(Outcome::Paused) => e.item.status = Status::Paused,
                    Err(err) => {
                        e.item.status = Status::Failed;
                        e.item.error = Some(err.to_string());
                    }
                }
            });
        });
    }

    pub fn list(&self) -> Vec<Item> {
        let mut entries = self.entries.lock().unwrap();
        entries
            .iter_mut()
            .map(|e| {
                if matches!(e.item.status, Status::Downloading | Status::Pausing) {
                    sync(e);
                }
                e.item.clone()
            })
            .collect()
    }

    pub fn pause(&self, id: u64) {
        if let Some(e) = self
            .entries
            .lock()
            .unwrap()
            .iter_mut()
            .find(|e| e.item.id == id)
        {
            if matches!(e.item.status, Status::Queued | Status::Downloading) {
                e.item.status = Status::Pausing;
                e.stop.cancel();
            }
        }
    }

    pub fn resume(&self, id: u64) {
        let stopped =
            self.entries.lock().unwrap().iter().any(|e| {
                e.item.id == id && matches!(e.item.status, Status::Paused | Status::Failed)
            });
        if stopped {
            self.start(id);
        }
    }

    /// Takes the item off the list. Files on disk are left alone.
    pub fn remove(&self, id: u64) {
        self.entries.lock().unwrap().retain(|e| {
            if e.item.id == id {
                e.stop.cancel();
            }
            e.item.id != id
        });
    }

    pub fn file(&self, id: u64) -> Option<PathBuf> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.item.id == id)?
            .file
            .clone()
    }
}

fn sync(e: &mut Entry) {
    let p = e.progress.borrow();
    // Nothing has been reported yet: keep what was shown before.
    if p.downloaded == 0 && p.total.is_none() {
        return;
    }
    e.item.downloaded = p.downloaded;
    e.item.total = p.total;
    e.item.connections = p.connections;
}

#[cfg(test)]
mod tests {
    use super::*;
    use dm_engine::{Limiter, Options};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn manager() -> Manager {
        Manager::new(Engine::new(Options::default(), Arc::new(Limiter::new(0))).unwrap())
    }

    async fn wait_for(m: &Manager, status: Status) -> Item {
        for _ in 0..500 {
            let item = m.list().remove(0);
            if item.status == status {
                return item;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never became {status:?}: {:?}", m.list());
    }

    /// A one-shot server: the first connection stalls, later ones answer in full.
    async fn server() -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/a.txt", l.local_addr().unwrap());
        tokio::spawn(async move {
            let mut first = true;
            let mut held = Vec::new();
            while let Ok((mut s, _)) = l.accept().await {
                let _ = s.read(&mut [0; 2048]).await;
                if std::mem::take(&mut first) {
                    held.push(s);
                    continue;
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello",
                    )
                    .await;
                let _ = s.shutdown().await;
            }
        });
        url
    }

    #[tokio::test]
    async fn add_pause_resume_complete_remove() {
        let dir = std::env::temp_dir().join(format!("dm-manager-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let m = manager();
        let url = server().await;
        m.add(vec![url.clone()], dir.clone()).unwrap();
        assert!(m.add(vec![url], dir.clone()).is_err());
        wait_for(&m, Status::Downloading).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let id = m.list()[0].id;
        m.pause(id);
        wait_for(&m, Status::Paused).await;
        m.resume(id);
        wait_for(&m, Status::Completed).await;
        assert_eq!(std::fs::read(m.file(id).unwrap()).unwrap(), b"hello");
        m.remove(id);
        assert!(m.list().is_empty());
        assert!(dir.join("a.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn rejects_other_schemes_and_relative_folders() {
        let m = manager();
        let abs = std::env::temp_dir();
        assert!(m.add(vec!["file:///etc/passwd".into()], abs).is_err());
        assert!(m.add(vec!["http://x/a".into()], "rel".into()).is_err());
        assert!(m.list().is_empty());
    }
}
