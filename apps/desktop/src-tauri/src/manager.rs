//! The download list, queue, schedule and settings. Independent of Tauri so it can be tested.
use dm_engine::{CancellationToken, Engine, Limiter, Options, Outcome, Progress, Request};
use dm_storage::{Record, Store};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub folder: PathBuf,
    pub max_active: usize,
    pub connections: usize,
    /// KiB per second for all downloads together; 0 is unlimited.
    pub speed_limit: u64,
    pub category_folders: bool,
    pub resume_on_start: bool,
    pub close_to_tray: bool,
    pub notifications: bool,
    pub start_with_windows: bool,
    pub language: String,
    /// `http://host:port`; empty uses the Windows proxy settings.
    pub proxy: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folder: PathBuf::new(),
            max_active: 3,
            connections: 8,
            speed_limit: 0,
            category_folders: false,
            resume_on_start: true,
            close_to_tray: true,
            notifications: true,
            start_with_windows: false,
            language: "en".into(),
            proxy: String::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Scheduled,
    Queued,
    Downloading,
    Pausing,
    Paused,
    Completed,
    Failed,
}

impl Status {
    fn key(self) -> &'static str {
        match self {
            Status::Scheduled => "scheduled",
            Status::Queued => "queued",
            Status::Downloading => "downloading",
            Status::Pausing => "pausing",
            Status::Paused => "paused",
            Status::Completed => "completed",
            Status::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: u64,
    pub name: String,
    pub category: &'static str,
    pub status: Status,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub connections: usize,
    pub segments: Vec<(u64, u64, u64)>,
    pub error: Option<String>,
    pub added_at: u64,
    pub start_at: Option<u64>,
}

pub fn category(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase();
    match ext.as_str() {
        "zip" | "rar" | "7z" | "gz" | "xz" | "bz2" | "tar" | "iso" => "Archives",
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "m4v" => "Videos",
        "mp3" | "flac" | "wav" | "m4a" | "ogg" | "aac" => "Music",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "epub" => "Documents",
        "exe" | "msi" | "msix" | "apk" | "dmg" | "deb" => "Programs",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" => "Images",
        _ => "Other",
    }
}

/// What to add. `headers` (cookies) stay in memory and are never saved.
#[derive(Default, Clone)]
pub struct New {
    pub url: String,
    /// `None` uses the configured folder.
    pub folder: Option<PathBuf>,
    pub file_name: Option<String>,
    pub headers: Vec<(String, String)>,
    pub start_at: Option<u64>,
}

pub enum Event {
    Completed(String),
    Failed(String),
}

struct Entry {
    item: Item,
    request: Request,
    stop: CancellationToken,
    progress: watch::Receiver<Progress>,
    file: Option<PathBuf>,
}

struct Inner {
    entries: Vec<Entry>,
    settings: Settings,
    engine: Arc<Engine>,
    store: Store,
    next_id: u64,
}

type Notify = Box<dyn Fn(Event) + Send + Sync>;

#[derive(Clone)]
pub struct Manager {
    inner: Arc<Mutex<Inner>>,
    limiter: Arc<Limiter>,
    notify: Arc<Notify>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn engine(s: &Settings, limiter: &Arc<Limiter>) -> Result<Arc<Engine>, String> {
    let opts = Options {
        max_connections: s.connections,
        proxy: (!s.proxy.is_empty()).then(|| s.proxy.clone()),
        ..Default::default()
    };
    Engine::new(opts, limiter.clone())
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

fn clean(mut s: Settings, default_folder: &Path) -> Settings {
    s.max_active = s.max_active.clamp(1, 10);
    s.connections = s.connections.clamp(1, 32);
    if !s.folder.is_absolute() {
        s.folder = default_folder.into();
    }
    s.proxy = s.proxy.trim().to_string();
    if s.language != "ar" {
        s.language = "en".into();
    }
    s
}

impl Manager {
    /// Loads the saved list. Call `tick` afterwards, inside a Tokio runtime, to start work.
    pub fn new(store: Store, default_folder: &Path, notify: Notify) -> Result<Self, String> {
        let settings = clean(
            store
                .get("settings")
                .map_err(|e| e.to_string())?
                .unwrap_or_default(),
            default_folder,
        );
        let limiter = Arc::new(Limiter::new(settings.speed_limit.saturating_mul(1024)));
        let mut entries = Vec::new();
        for r in store.load().map_err(|e| e.to_string())? {
            // Anything that was running when the app stopped goes back to the queue.
            let status = match r.status.as_str() {
                "completed" => Status::Completed,
                "failed" => Status::Failed,
                "scheduled" => Status::Scheduled,
                "queued" | "downloading" if settings.resume_on_start => Status::Queued,
                _ => Status::Paused,
            };
            entries.push(Entry {
                item: Item {
                    id: r.id,
                    category: category(&r.name),
                    name: r.name,
                    status,
                    downloaded: r.downloaded,
                    total: r.total,
                    connections: 0,
                    segments: Vec::new(),
                    error: r.error,
                    added_at: r.added_at,
                    start_at: r.start_at,
                },
                request: Request {
                    url: r.url,
                    dir: r.dir,
                    ..Default::default()
                },
                stop: CancellationToken::new(),
                progress: watch::channel(Progress::default()).1,
                file: r.file,
            });
        }
        let next_id = entries.iter().map(|e| e.item.id).max().unwrap_or(0);
        let engine = engine(&settings, &limiter)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                entries,
                settings,
                engine,
                store,
                next_id,
            })),
            limiter,
            notify: Arc::new(notify),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    pub fn set_settings(&self, new: Settings) -> Result<(), String> {
        {
            let mut g = self.lock();
            let new = clean(new, &g.settings.folder);
            check_proxy(&new.proxy)?;
            if new.connections != g.settings.connections || new.proxy != g.settings.proxy {
                g.engine = engine(&new, &self.limiter)?;
            }
            if new.speed_limit != g.settings.speed_limit {
                self.limiter.set_rate(new.speed_limit.saturating_mul(1024));
            }
            g.store.set("settings", &new).map_err(|e| e.to_string())?;
            g.settings = new;
        }
        self.pump();
        Ok(())
    }

    pub fn engine(&self) -> Arc<Engine> {
        self.lock().engine.clone()
    }

    /// Adds links; all are validated before any is added. Needs a Tokio runtime.
    pub fn add(&self, new: Vec<New>) -> Result<(), String> {
        {
            let mut g = self.lock();
            let mut ready = Vec::new();
            for n in new {
                let parsed = match url::Url::parse(&n.url) {
                    Ok(p) if matches!(p.scheme(), "http" | "https") => p,
                    _ => return Err("Only http and https links are supported.".into()),
                };
                let folder = n
                    .folder
                    .clone()
                    .unwrap_or_else(|| g.settings.folder.clone());
                if !folder.is_absolute() {
                    return Err("Choose a folder to save into.".into());
                }
                let waiting =
                    |e: &Entry| e.request.url == n.url && e.item.status != Status::Completed;
                if g.entries.iter().any(waiting)
                    || ready.iter().any(|(r, ..): &(New, _, _)| r.url == n.url)
                {
                    return Err("That link is already in the list.".into());
                }
                let name = match &n.file_name {
                    Some(f) => dm_common::filename::sanitize(f),
                    None => dm_common::filename::from_url(&parsed),
                };
                ready.push((n, name, folder));
            }
            for (n, name, mut dir) in ready {
                if g.settings.category_folders {
                    dir.push(category(&name));
                }
                g.next_id += 1;
                let start_at = n.start_at.filter(|t| *t > now());
                let entry = Entry {
                    item: Item {
                        id: g.next_id,
                        category: category(&name),
                        name,
                        status: if start_at.is_some() {
                            Status::Scheduled
                        } else {
                            Status::Queued
                        },
                        downloaded: 0,
                        total: None,
                        connections: 0,
                        segments: Vec::new(),
                        error: None,
                        added_at: now(),
                        start_at,
                    },
                    request: Request {
                        url: n.url,
                        dir,
                        file_name: n.file_name,
                        headers: n.headers,
                        sha256: None,
                    },
                    stop: CancellationToken::new(),
                    progress: watch::channel(Progress::default()).1,
                    file: None,
                };
                persist(&g.store, &entry);
                g.entries.push(entry);
            }
        }
        self.pump();
        Ok(())
    }

    /// Starts queued items, oldest first, while there is a free slot.
    fn pump(&self) {
        let mut g = self.lock();
        let g = &mut *g;
        let running = |s: Status| matches!(s, Status::Downloading | Status::Pausing);
        let mut active = g.entries.iter().filter(|e| running(e.item.status)).count();
        for e in &mut g.entries {
            if active >= g.settings.max_active {
                break;
            }
            if e.item.status != Status::Queued {
                continue;
            }
            active += 1;
            let (tx, rx) = watch::channel(Progress::default());
            e.item.status = Status::Downloading;
            e.item.error = None;
            e.stop = CancellationToken::new();
            e.progress = rx;
            persist(&g.store, e);
            let (engine, request, stop, id) = (
                g.engine.clone(),
                e.request.clone(),
                e.stop.clone(),
                e.item.id,
            );
            let me = self.clone();
            tokio::spawn(async move {
                let result = engine.download(&request, stop, tx).await;
                me.finished(id, result);
            });
        }
    }

    fn finished(&self, id: u64, result: Result<Outcome, dm_engine::Error>) {
        let event = {
            let mut g = self.lock();
            let g = &mut *g;
            let Some(e) = g.entries.iter_mut().find(|e| e.item.id == id) else {
                return;
            };
            sync(e);
            e.item.connections = 0;
            e.item.segments.clear();
            let event = match result {
                Ok(Outcome::Completed(path)) => {
                    e.item.status = Status::Completed;
                    if let Some(n) = path.file_name() {
                        e.item.name = n.to_string_lossy().into_owned();
                        e.item.category = category(&e.item.name);
                    }
                    if let Ok(m) = std::fs::metadata(&path) {
                        e.item.downloaded = m.len();
                        e.item.total = Some(m.len());
                    }
                    e.file = Some(path);
                    Some(Event::Completed(e.item.name.clone()))
                }
                Ok(Outcome::Paused) => {
                    e.item.status = Status::Paused;
                    None
                }
                Err(err) => {
                    e.item.status = Status::Failed;
                    e.item.error = Some(err.to_string());
                    Some(Event::Failed(e.item.name.clone()))
                }
            };
            persist(&g.store, e);
            event.filter(|_| g.settings.notifications)
        };
        if let Some(event) = event {
            (self.notify)(event);
        }
        self.pump();
    }

    /// Call about every second: starts due scheduled items and saves progress.
    pub fn tick(&self) {
        {
            let mut g = self.lock();
            let g = &mut *g;
            let time = now();
            for e in &mut g.entries {
                match e.item.status {
                    Status::Scheduled if e.item.start_at.is_none_or(|t| t <= time) => {
                        e.item.status = Status::Queued;
                        persist(&g.store, e);
                    }
                    Status::Downloading => {
                        sync(e);
                        persist(&g.store, e);
                    }
                    _ => {}
                }
            }
        }
        self.pump();
    }

    pub fn list(&self) -> Vec<Item> {
        self.lock()
            .entries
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
        {
            let mut g = self.lock();
            let g = &mut *g;
            if let Some(e) = g.entries.iter_mut().find(|e| e.item.id == id) {
                match e.item.status {
                    Status::Downloading => {
                        e.item.status = Status::Pausing;
                        e.stop.cancel();
                    }
                    Status::Queued | Status::Scheduled => e.item.status = Status::Paused,
                    _ => return,
                }
                persist(&g.store, e);
            }
        }
        self.pump();
    }

    pub fn resume(&self, id: u64) {
        {
            let mut g = self.lock();
            let g = &mut *g;
            if let Some(e) = g.entries.iter_mut().find(|e| e.item.id == id) {
                if matches!(
                    e.item.status,
                    Status::Paused | Status::Failed | Status::Scheduled
                ) {
                    e.item.status = Status::Queued;
                    e.item.error = None;
                    persist(&g.store, e);
                }
            }
        }
        self.pump();
    }

    /// Takes the item off the list. Files on disk are left alone.
    pub fn remove(&self, id: u64) {
        {
            let mut g = self.lock();
            g.entries.retain(|e| {
                if e.item.id == id {
                    e.stop.cancel();
                }
                e.item.id != id
            });
            if let Err(e) = g.store.delete(id) {
                eprintln!("could not update the history: {e}");
            }
        }
        self.pump();
    }

    pub fn file(&self, id: u64) -> Option<PathBuf> {
        self.lock()
            .entries
            .iter()
            .find(|e| e.item.id == id)?
            .file
            .clone()
    }
}

/// Passwords are refused because settings are not stored encrypted.
fn check_proxy(proxy: &str) -> Result<(), String> {
    if proxy.is_empty() {
        return Ok(());
    }
    match url::Url::parse(proxy) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.has_host() => {
            if u.username().is_empty() && u.password().is_none() {
                Ok(())
            } else {
                Err("Proxies that need a password are not supported yet.".into())
            }
        }
        _ => Err("The proxy must look like http://host:port".into()),
    }
}

fn persist(store: &Store, e: &Entry) {
    let status = match e.item.status {
        Status::Pausing => Status::Paused,
        s => s,
    };
    let result = store.save(&Record {
        id: e.item.id,
        url: e.request.url.clone(),
        dir: e.request.dir.clone(),
        name: e.item.name.clone(),
        file: e.file.clone(),
        status: status.key().into(),
        downloaded: e.item.downloaded,
        total: e.item.total,
        error: e.item.error.clone(),
        added_at: e.item.added_at,
        start_at: e.item.start_at,
    });
    // A full disk must not stop running downloads.
    if let Err(e) = result {
        eprintln!("could not save the history: {e}");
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
    e.item.segments.clone_from(&p.segments);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dm-manager-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn manager(dir: &Path) -> Manager {
        let store = Store::open(&dir.join("h.db")).unwrap();
        Manager::new(store, dir, Box::new(|_| {})).unwrap()
    }

    fn link(url: &str) -> New {
        New {
            url: url.into(),
            ..Default::default()
        }
    }

    async fn wait_for(m: &Manager, index: usize, status: Status) {
        for _ in 0..500 {
            if m.list()[index].status == status {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never became {status:?}: {:?}", m.list());
    }

    /// The first `stall` connections hang; later ones answer in full.
    async fn server(stall: usize) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            let mut seen = 0;
            let mut held = Vec::new();
            while let Ok((mut s, _)) = l.accept().await {
                let _ = s.read(&mut [0; 2048]).await;
                seen += 1;
                if seen <= stall {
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
    async fn pause_resume_complete_remove() {
        let dir = temp("basic");
        let m = manager(&dir);
        let url = format!("{}/a.txt", server(1).await);
        m.add(vec![link(&url)]).unwrap();
        assert!(m.add(vec![link(&url)]).is_err());
        tokio::time::sleep(Duration::from_millis(100)).await;
        let id = m.list()[0].id;
        m.pause(id);
        wait_for(&m, 0, Status::Paused).await;
        m.resume(id);
        wait_for(&m, 0, Status::Completed).await;
        assert_eq!(std::fs::read(m.file(id).unwrap()).unwrap(), b"hello");
        m.remove(id);
        assert!(m.list().is_empty());
        assert!(dir.join("a.txt").exists());
    }

    #[tokio::test]
    async fn history_survives_restart_and_interrupted_items_resume() {
        let dir = temp("restart");
        let base = server(1).await;
        {
            let m = manager(&dir);
            m.add(vec![New {
                headers: vec![("cookie".into(), "session=TOPSECRET".into())],
                ..link(&format!("{base}/b.txt"))
            }])
            .unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        for f in std::fs::read_dir(&dir).unwrap() {
            let bytes = std::fs::read(f.unwrap().path()).unwrap_or_default();
            assert!(!bytes.windows(9).any(|w| w == b"TOPSECRET"));
        }
        // Simulates the next launch. The old task still holds the file lock in this
        // process, so save elsewhere in the list.
        let store = Store::open(&dir.join("h.db")).unwrap();
        let saved = store.load().unwrap();
        assert_eq!(saved[0].status, "downloading");
        let m = Manager::new(store, &dir, Box::new(|_| {})).unwrap();
        assert_eq!(m.list()[0].status, Status::Queued);
    }

    #[tokio::test]
    async fn queue_limit_schedule_and_categories() {
        let dir = temp("queue");
        let m = manager(&dir);
        m.set_settings(Settings {
            max_active: 1,
            category_folders: true,
            ..m.settings()
        })
        .unwrap();
        let base = server(1).await;
        let later = New {
            start_at: Some(now() + 3600),
            ..link(&format!("{base}/c.zip"))
        };
        m.add(vec![
            link(&format!("{base}/a.pdf")),
            link(&format!("{base}/b.mp4")),
            later,
        ])
        .unwrap();
        let states: Vec<_> = m.list().iter().map(|i| i.status).collect();
        assert_eq!(
            states,
            [Status::Downloading, Status::Queued, Status::Scheduled]
        );
        // Let the first request reach the server, which holds it open.
        tokio::time::sleep(Duration::from_millis(150)).await;
        m.pause(1);
        wait_for(&m, 1, Status::Completed).await;
        assert!(dir.join("Videos").join("b.mp4").exists());
        assert_eq!(m.list()[2].status, Status::Scheduled);
        m.resume(3);
        wait_for(&m, 2, Status::Completed).await;
    }

    #[tokio::test]
    async fn proxy_setting_is_validated() {
        let m = manager(&temp("proxy"));
        let with = |p: &str| Settings {
            proxy: p.into(),
            ..m.settings()
        };
        for bad in ["nonsense", "socks5://h:1", "http://user:pw@h:1"] {
            assert!(m.set_settings(with(bad)).is_err(), "{bad}");
        }
        m.set_settings(with(" http://127.0.0.1:8080 ")).unwrap();
        assert_eq!(m.settings().proxy, "http://127.0.0.1:8080");
    }

    #[tokio::test]
    async fn rejects_bad_input() {
        let m = manager(&temp("bad"));
        assert!(m.add(vec![link("file:///etc/passwd")]).is_err());
        assert!(m
            .add(vec![New {
                folder: Some("rel".into()),
                ..link("http://x/a")
            }])
            .is_err());
        assert!(m.list().is_empty());
    }
}
