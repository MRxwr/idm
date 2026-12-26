//! The download list, queue, schedule and settings. Independent of Tauri so it can be tested.
use crate::post;
use base64::Engine as _;
use dm_engine::{CancellationToken, Engine, Limiter, Options, Outcome, Progress, Request};
use dm_storage::{Login, Record, Store};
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
    /// Ask for the name and folder before a single link or a browser download starts.
    pub confirm_downloads: bool,
    pub clipboard_watch: bool,
    pub keep_awake: bool,
    pub schedule_enabled: bool,
    /// Minutes after local midnight.
    pub schedule_from: u32,
    pub schedule_to: u32,
    /// KiB per second between those times; 0 is unlimited.
    pub schedule_limit: u64,
    pub scan_downloads: bool,
    pub auto_extract: bool,
    pub floating_box: bool,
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
            confirm_downloads: true,
            clipboard_watch: false,
            keep_awake: true,
            schedule_enabled: false,
            schedule_from: 8 * 60,
            schedule_to: 18 * 60,
            schedule_limit: 500,
            scan_downloads: true,
            auto_extract: false,
            floating_box: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Waiting for the user to accept it.
    Confirm,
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
            Status::Confirm => "confirm",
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
    pub folder: PathBuf,
    pub sha256: Option<String>,
    /// KiB per second; 0 is unlimited.
    pub speed_limit: u64,
    pub note: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    #[default]
    None,
    Sleep,
    Shutdown,
}

/// What happens when the queue empties. Never saved: it applies to this session only.
#[derive(Clone, Copy, Default, Serialize)]
pub struct Power {
    pub action: Action,
    /// Set once the queue has emptied: when the action will run.
    pub deadline: Option<u64>,
}

const POWER_DELAY: u64 = 60;

/// `file[08-11].zip` becomes four links.
pub fn expand(url: &str) -> Result<Vec<String>, String> {
    let range = url.match_indices('[').find_map(|(open, _)| {
        let close = open + url[open..].find(']')?;
        let (a, b) = url[open + 1..close].split_once('-')?;
        let digits =
            |s: &str| !s.is_empty() && s.len() <= 9 && s.bytes().all(|c| c.is_ascii_digit());
        (digits(a) && digits(b)).then_some((open, close, a, b))
    });
    let Some((open, close, a, b)) = range else {
        return Ok(vec![url.into()]);
    };
    let (from, to): (u64, u64) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
    if to < from || to - from >= 500 {
        return Err("A link pattern can make between 1 and 500 links.".into());
    }
    let width = if a.starts_with('0') { a.len() } else { 0 };
    Ok((from..=to)
        .map(|n| format!("{}{n:0width$}{}", &url[..open], &url[close + 1..]))
        .collect())
}

fn in_window(minute: u32, from: u32, to: u32) -> bool {
    if from <= to {
        (from..to).contains(&minute)
    } else {
        minute >= from || minute < to
    }
}

/// The speed limit in KiB/s that applies at this minute of the day.
fn limit_at(s: &Settings, minute: u32) -> u64 {
    if s.schedule_enabled && in_window(minute, s.schedule_from, s.schedule_to) {
        s.schedule_limit
    } else {
        s.speed_limit
    }
}

fn local_minute() -> u32 {
    use chrono::Timelike;
    let t = chrono::Local::now();
    t.hour() * 60 + t.minute()
}

fn checksum(text: &str) -> Result<Option<String>, String> {
    let t = text.trim().to_ascii_lowercase();
    match t.len() {
        0 => Ok(None),
        64 if t.bytes().all(|c| c.is_ascii_hexdigit()) => Ok(Some(t)),
        _ => Err("A SHA-256 checksum is 64 letters and digits (0-9, a-f).".into()),
    }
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
    pub sha256: Option<String>,
    /// Wait for the user before starting.
    pub confirm: bool,
}

pub enum Event {
    Completed(String),
    Failed(String),
    /// Something is waiting for the user: show the window.
    Attention,
    Power(Action),
}

struct Entry {
    item: Item,
    request: Request,
    stop: CancellationToken,
    progress: watch::Receiver<Progress>,
    file: Option<PathBuf>,
    /// Removal with files was asked for while it was still running.
    delete_after_stop: bool,
    /// Place in the queue as last saved.
    position: u64,
}

struct Inner {
    entries: Vec<Entry>,
    settings: Settings,
    engine: Arc<Engine>,
    store: Store,
    next_id: u64,
    power: Power,
    completed_since_armed: bool,
    rate: u64,
    /// Finished files still being scanned or unpacked.
    processing: usize,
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
    s.schedule_from %= 24 * 60;
    s.schedule_to %= 24 * 60;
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
        let rate = limit_at(&settings, local_minute());
        let limiter = Arc::new(Limiter::new(rate.saturating_mul(1024)));
        let mut entries = Vec::new();
        for r in store.load().map_err(|e| e.to_string())? {
            // Anything that was running when the app stopped goes back to the queue.
            let status = match r.status.as_str() {
                "completed" => Status::Completed,
                "failed" => Status::Failed,
                "scheduled" => Status::Scheduled,
                "confirm" => Status::Confirm,
                "queued" | "downloading" if settings.resume_on_start => Status::Queued,
                _ => Status::Paused,
            };
            let file_name = url::Url::parse(&r.url)
                .ok()
                .filter(|u| dm_common::filename::from_url(u) != r.name)
                .map(|_| r.name.clone());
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
                    folder: r.dir.clone(),
                    sha256: r.sha256.clone(),
                    speed_limit: r.speed_limit,
                    // A scan or unpack cut off by exit is not reported as done.
                    note: r.note.filter(|n| n != SCANNING),
                },
                request: Request {
                    url: r.url,
                    dir: r.dir,
                    sha256: r.sha256,
                    // A name that differs from the link's (chosen by the user or the server)
                    // must survive a restart.
                    file_name,
                    limiter: Some(own_limiter(r.speed_limit)),
                    ..Default::default()
                },
                stop: CancellationToken::new(),
                progress: watch::channel(Progress::default()).1,
                file: r.file,
                delete_after_stop: false,
                position: r.position,
            });
        }
        renumber(&store, &mut entries);
        let next_id = entries.iter().map(|e| e.item.id).max().unwrap_or(0);
        let engine = engine(&settings, &limiter)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                entries,
                settings,
                engine,
                store,
                next_id,
                power: Power::default(),
                completed_since_armed: false,
                rate,
                processing: 0,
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
            let mut guard = self.lock();
            let g = &mut *guard;
            let new = clean(new, &g.settings.folder);
            check_proxy(&new.proxy)?;
            if new.connections != g.settings.connections || new.proxy != g.settings.proxy {
                g.engine = engine(&new, &self.limiter)?;
            }
            g.store.set("settings", &new).map_err(|e| e.to_string())?;
            g.settings = new;
            apply_rate(g, &self.limiter);
        }
        self.pump();
        Ok(())
    }

    pub fn engine(&self) -> Arc<Engine> {
        self.lock().engine.clone()
    }

    /// Adds links; all are validated before any is added. Needs a Tokio runtime.
    pub fn add(&self, new: Vec<New>) -> Result<(), String> {
        let mut attention = false;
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
                let sha = checksum(n.sha256.as_deref().unwrap_or(""))?;
                ready.push((New { sha256: sha, ..n }, name, folder));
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
                        status: match (n.confirm, start_at) {
                            (true, _) => Status::Confirm,
                            (false, Some(_)) => Status::Scheduled,
                            (false, None) => Status::Queued,
                        },
                        downloaded: 0,
                        total: None,
                        connections: 0,
                        segments: Vec::new(),
                        error: None,
                        added_at: now(),
                        start_at,
                        folder: dir.clone(),
                        sha256: n.sha256.clone(),
                        speed_limit: 0,
                        note: None,
                    },
                    request: Request {
                        url: n.url,
                        dir,
                        file_name: n.file_name,
                        headers: n.headers,
                        sha256: n.sha256,
                        limiter: Some(own_limiter(0)),
                    },
                    stop: CancellationToken::new(),
                    progress: watch::channel(Progress::default()).1,
                    file: None,
                    delete_after_stop: false,
                    position: g.entries.len() as u64,
                };
                let asks = entry.item.status == Status::Confirm;
                g.entries.push(entry);
                let last = g.entries.len() - 1;
                let inner = &mut *g;
                persist_at(&inner.store, &mut inner.entries, last);
                attention |= asks;
            }
        }
        if attention {
            (self.notify)(Event::Attention);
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
            let mut request = e.request.clone();
            if let Some(value) = authorization(&g.store, &request.url) {
                request.headers.push(("authorization".into(), value));
            }
            let (engine, request, stop, id) =
                (g.engine.clone(), request, e.stop.clone(), e.item.id);
            let me = self.clone();
            tokio::spawn(async move {
                let result = engine.download(&request, stop, tx).await;
                me.finished(id, result);
            });
        }
    }

    fn finished(&self, id: u64, result: Result<Outcome, dm_engine::Error>) {
        let mut work = None;
        let event = {
            let mut guard = self.lock();
            let g = &mut *guard;
            let Some(index) = g.entries.iter().position(|e| e.item.id == id) else {
                return;
            };
            if g.entries[index].delete_after_stop {
                let mut e = g.entries.remove(index);
                // It may have finished just before the cancel arrived.
                if let Ok(Outcome::Completed(path)) = result {
                    e.file = Some(path);
                }
                discard(&e);
                if let Err(err) = g.store.delete(id) {
                    eprintln!("could not update the history: {err}");
                }
                renumber(&g.store, &mut g.entries);
                drop(guard);
                self.pump();
                return;
            }
            let e = &mut g.entries[index];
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
                    post::mark_from_internet(&path);
                    let steps = steps(&g.settings, &path);
                    if steps.0 || steps.1 {
                        e.item.note = Some(SCANNING.into());
                        g.processing += 1;
                        work = Some((path.clone(), steps));
                    }
                    e.file = Some(path);
                    g.completed_since_armed = true;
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
        if let Some((path, (scan, extract))) = work {
            let me = self.clone();
            tokio::task::spawn_blocking(move || me.process(id, &path, scan, extract));
        }
        self.pump();
    }

    /// Scans, then unpacks. A file with a threat is never unpacked.
    fn process(&self, id: u64, path: &Path, scan: bool, extract: bool) {
        let mut notes = Vec::new();
        let mut threat = false;
        if scan {
            match post::scan(path) {
                post::Scan::Clean => notes.push("scanned: no threats".to_string()),
                post::Scan::Threat => {
                    threat = true;
                    notes.push("Windows Defender found a threat".into());
                }
                post::Scan::Unavailable => notes.push("could not scan".into()),
            }
        }
        if extract && !threat {
            match post::unzip(path) {
                Ok(dir) => notes.push(format!(
                    "unpacked to {}",
                    dir.file_name().unwrap_or_default().to_string_lossy()
                )),
                Err(e) => notes.push(format!("not unpacked: {e}")),
            }
        }
        let mut g = self.lock();
        let g = &mut *g;
        g.processing -= 1;
        if let Some(e) = g.entries.iter_mut().find(|e| e.item.id == id) {
            e.item.note = Some(notes.join(", "));
            persist(&g.store, e);
        }
    }

    /// Changes one download's limit, also while it runs.
    pub fn set_limit(&self, id: u64, kib: u64) {
        let mut g = self.lock();
        let g = &mut *g;
        if let Some(e) = g.entries.iter_mut().find(|e| e.item.id == id) {
            e.item.speed_limit = kib;
            if let Some(l) = &e.request.limiter {
                l.set_rate(kib.saturating_mul(1024));
            }
            persist(&g.store, e);
        }
    }

    /// Host names and user names only; passwords never leave the store.
    pub fn logins(&self) -> Vec<(String, String)> {
        let all = self.lock().store.logins().unwrap_or_default();
        all.into_iter().map(|l| (l.host, l.user)).collect()
    }

    pub fn save_login(&self, site: &str, user: &str, password: &str) -> Result<(), String> {
        let host = host_of(site).ok_or("Enter a site such as example.com")?;
        if user.is_empty() || user.contains(':') || password.is_empty() {
            return Err("Enter a user name (without ':') and a password.".into());
        }
        self.lock()
            .store
            .save_login(&Login {
                host,
                user: user.into(),
                password: password.into(),
            })
            .map_err(|e| e.to_string())
    }

    pub fn delete_login(&self, host: &str) -> Result<(), String> {
        self.lock()
            .store
            .delete_login(host)
            .map_err(|e| e.to_string())
    }

    /// Call about every second: starts due scheduled items and saves progress.
    pub fn tick(&self) {
        {
            let mut g = self.lock();
            let g = &mut *g;
            let time = now();
            apply_rate(g, &self.limiter);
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
        self.check_power();
    }

    /// Arms the countdown once the queue has emptied, and runs the action after it.
    fn check_power(&self) {
        let due = {
            let mut g = self.lock();
            let g = &mut *g;
            let busy = g.entries.iter().any(|e| {
                matches!(
                    e.item.status,
                    Status::Queued | Status::Downloading | Status::Pausing
                )
            });
            let busy = busy || g.processing > 0;
            if g.power.action == Action::None || busy || !g.completed_since_armed {
                g.power.deadline = None;
                None
            } else {
                match g.power.deadline {
                    None => {
                        g.power.deadline = Some(now() + POWER_DELAY);
                        Some(Event::Attention)
                    }
                    Some(t) if now() >= t => {
                        let action = g.power.action;
                        g.power = Power::default();
                        Some(Event::Power(action))
                    }
                    Some(_) => None,
                }
            }
        };
        if let Some(event) = due {
            (self.notify)(event);
        }
    }

    pub fn power(&self) -> Power {
        self.lock().power
    }

    /// `Action::None` also cancels a running countdown.
    pub fn set_when_finished(&self, action: Action) {
        let mut g = self.lock();
        g.power = Power {
            action,
            deadline: None,
        };
        g.completed_since_armed = false;
    }

    pub fn downloading(&self) -> bool {
        self.lock()
            .entries
            .iter()
            .any(|e| e.item.status == Status::Downloading)
    }

    /// Accepts an item that was waiting, with the name and folder the user chose.
    pub fn start(
        &self,
        id: u64,
        name: &str,
        folder: PathBuf,
        sha256: &str,
        later: bool,
    ) -> Result<(), String> {
        let sha = checksum(sha256)?;
        if !folder.is_absolute() {
            return Err("Choose a folder to save into.".into());
        }
        {
            let mut g = self.lock();
            let g = &mut *g;
            let Some(index) = g
                .entries
                .iter()
                .position(|e| e.item.id == id && e.item.status == Status::Confirm)
            else {
                return Ok(());
            };
            let e = &mut g.entries[index];
            if !name.trim().is_empty() {
                e.item.name = dm_common::filename::sanitize(name);
                e.item.category = category(&e.item.name);
                e.request.file_name = Some(e.item.name.clone());
            }
            e.item.folder.clone_from(&folder);
            e.request.dir = folder;
            e.item.sha256.clone_from(&sha);
            e.request.sha256 = sha;
            e.item.status = if later {
                Status::Paused
            } else {
                Status::Queued
            };
            persist_at(&g.store, &mut g.entries, index);
        }
        self.pump();
        Ok(())
    }

    /// Gives an expired download a fresh link. The part already downloaded is reused only if
    /// the server shows it is the same file.
    pub fn set_url(&self, id: u64, url: &str) -> Result<(), String> {
        let url = url.trim();
        if !url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")) {
            return Err("Only http and https links are supported.".into());
        }
        {
            let mut g = self.lock();
            let g = &mut *g;
            let Some(index) = g.entries.iter().position(|e| {
                e.item.id == id && matches!(e.item.status, Status::Failed | Status::Paused)
            }) else {
                return Err("Pause the download first.".into());
            };
            let e = &mut g.entries[index];
            e.request.url = url.into();
            // Cookies belonged to the old link.
            e.request.headers.clear();
            e.item.status = Status::Queued;
            e.item.error = None;
            persist_at(&g.store, &mut g.entries, index);
        }
        self.pump();
        Ok(())
    }

    /// Moves an item one place up or down the queue.
    pub fn shift(&self, id: u64, up: bool) {
        {
            let mut g = self.lock();
            let g = &mut *g;
            let Some(i) = g.entries.iter().position(|e| e.item.id == id) else {
                return;
            };
            let j = if up { i.checked_sub(1) } else { Some(i + 1) };
            let Some(j) = j.filter(|j| *j < g.entries.len()) else {
                return;
            };
            g.entries.swap(i, j);
            for index in 0..g.entries.len() {
                persist_at(&g.store, &mut g.entries, index);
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

    /// Takes the item off the list. With `delete_files`, its file or partial data too.
    pub fn remove(&self, id: u64, delete_files: bool) {
        {
            let mut g = self.lock();
            let Some(index) = g.entries.iter().position(|e| e.item.id == id) else {
                return;
            };
            let running = matches!(
                g.entries[index].item.status,
                Status::Downloading | Status::Pausing
            );
            g.entries[index].stop.cancel();
            if running && delete_files {
                // Files are in use: finish the removal when the download has stopped.
                g.entries[index].delete_after_stop = true;
                g.entries[index].item.status = Status::Pausing;
                return;
            }
            let g = &mut *g;
            let e = g.entries.remove(index);
            if delete_files {
                discard(&e);
            }
            if let Err(e) = g.store.delete(id) {
                eprintln!("could not update the history: {e}");
            }
            renumber(&g.store, &mut g.entries);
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

/// Only the file this download produced, or its own partial data.
fn discard(e: &Entry) {
    match &e.file {
        Some(file) => {
            if let Err(err) = std::fs::remove_file(file) {
                eprintln!("could not delete the file: {err}");
            }
        }
        None => dm_engine::discard_partial(&e.request.dir, &e.request.url),
    }
}

fn apply_rate(g: &mut Inner, limiter: &Limiter) {
    let rate = limit_at(&g.settings, local_minute());
    // Changing the rate resets the limiter, so only do it when the value changes.
    if rate != g.rate {
        g.rate = rate;
        limiter.set_rate(rate.saturating_mul(1024));
    }
}

fn persist_at(store: &Store, entries: &mut [Entry], index: usize) {
    entries[index].position = index as u64;
    save(store, &entries[index]);
}

const SCANNING: &str = "checking file";

fn own_limiter(kib: u64) -> Arc<Limiter> {
    Arc::new(Limiter::new(kib.saturating_mul(1024)))
}

/// Whether to scan and whether to unpack this file.
fn steps(s: &Settings, path: &Path) -> (bool, bool) {
    let zip = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    (s.scan_downloads && cfg!(windows), s.auto_extract && zip)
}

/// `host` or `host:port` from what the user typed.
fn host_of(site: &str) -> Option<String> {
    let text = site.trim();
    let full = if text.contains("://") {
        text.to_string()
    } else {
        format!("https://{text}")
    };
    let url = url::Url::parse(&full).ok()?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    })
}

/// Passwords go only to the exact saved host, and never over unencrypted HTTP
/// (this computer excepted).
fn authorization(store: &Store, link: &str) -> Option<String> {
    let url = url::Url::parse(link).ok()?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if url.scheme() != "https" && !local {
        return None;
    }
    let key = match url.port() {
        Some(p) => format!("{}:{p}", url.host_str()?),
        None => url.host_str()?.to_string(),
    };
    let login = store.logins().ok()?.into_iter().find(|l| l.host == key)?;
    let pair = format!("{}:{}", login.user, login.password);
    Some(format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
    ))
}

fn renumber(store: &Store, entries: &mut [Entry]) {
    for index in 0..entries.len() {
        if entries[index].position != index as u64 {
            persist_at(store, entries, index);
        }
    }
}

/// Saves a row without moving it in the queue.
fn persist(store: &Store, e: &Entry) {
    save(store, e);
}

fn save(store: &Store, e: &Entry) {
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
        sha256: e.item.sha256.clone(),
        position: e.position,
        speed_limit: e.item.speed_limit,
        note: e.item.note.clone(),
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
        m.remove(id, false);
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

    #[test]
    fn link_patterns() {
        assert_eq!(expand("http://x/a.zip").unwrap(), ["http://x/a.zip"]);
        assert_eq!(expand("http://[::1]/a").unwrap(), ["http://[::1]/a"]);
        assert_eq!(
            expand("http://x/f[08-10].z").unwrap(),
            ["http://x/f08.z", "http://x/f09.z", "http://x/f10.z"]
        );
        assert_eq!(expand("http://x/[9-11]").unwrap()[0], "http://x/9");
        assert!(expand("http://x/[5-1]").is_err());
        assert!(expand("http://x/[1-501]").is_err());
    }

    #[test]
    fn speed_schedule_including_overnight() {
        let s = Settings {
            speed_limit: 0,
            schedule_enabled: true,
            schedule_from: 22 * 60,
            schedule_to: 6 * 60,
            schedule_limit: 100,
            ..Default::default()
        };
        assert_eq!(limit_at(&s, 23 * 60), 100);
        assert_eq!(limit_at(&s, 5 * 60), 100);
        assert_eq!(limit_at(&s, 12 * 60), 0);
    }

    #[tokio::test]
    async fn confirm_rename_checksum_and_delete_from_disk() {
        let dir = temp("confirm");
        let m = manager(&dir);
        let url = format!("{}/a.txt", server(0).await);
        m.add(vec![New {
            confirm: true,
            ..link(&url)
        }])
        .unwrap();
        assert_eq!(m.list()[0].status, Status::Confirm);
        assert!(m.start(1, "b.txt", dir.clone(), "nonsense", false).is_err());
        // SHA-256 of "hello".
        let sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        m.start(1, "../b.txt", dir.clone(), sha, false).unwrap();
        wait_for(&m, 0, Status::Completed).await;
        assert!(dir.join("b.txt").exists());
        m.remove(1, true);
        assert!(!dir.join("b.txt").exists());
    }

    #[tokio::test]
    async fn queue_order_is_kept_and_power_waits_for_a_finished_download() {
        let dir = temp("order");
        let base = server(0).await;
        {
            let m = manager(&dir);
            // A Defender scan would delay the countdown, as it should.
            m.set_settings(Settings {
                scan_downloads: false,
                ..m.settings()
            })
            .unwrap();
            let waiting = |n: &str| New {
                start_at: Some(now() + 3600),
                ..link(&format!("{base}/{n}"))
            };
            m.add(vec![waiting("1"), waiting("2"), waiting("3")])
                .unwrap();
            m.shift(3, true);
            m.set_when_finished(Action::Sleep);
            m.tick();
            assert!(m.power().deadline.is_none(), "nothing has finished yet");
            m.resume(1);
            wait_for(&m, 0, Status::Completed).await;
            m.tick();
            assert!(m.power().deadline.is_some());
            m.set_when_finished(Action::None);
            assert!(m.power().deadline.is_none());
        }
        let names: Vec<_> = manager(&dir)
            .list()
            .iter()
            .map(|i| i.name.clone())
            .collect();
        assert_eq!(names, ["1", "3", "2"]);
        let m = manager(&dir);
        m.remove(1, false);
        m.add(vec![New {
            start_at: Some(now() + 3600),
            ..link(&format!("{base}/4"))
        }])
        .unwrap();
        drop(m);
        let names: Vec<_> = manager(&dir)
            .list()
            .iter()
            .map(|i| i.name.clone())
            .collect();
        assert_eq!(names, ["3", "2", "4"]);
    }

    #[test]
    fn passwords_go_only_to_the_saved_secure_host() {
        let store = Store::in_memory().unwrap();
        store
            .save_login(&Login {
                host: host_of("https://Example.com/x").unwrap(),
                user: "u".into(),
                password: "p".into(),
            })
            .unwrap();
        assert_eq!(
            authorization(&store, "https://example.com/f").unwrap(),
            "Basic dTpw"
        );
        for no in [
            "http://example.com/f",
            "https://evil.com/f",
            "https://sub.example.com/f",
            "https://example.com:8443/f",
        ] {
            assert!(authorization(&store, no).is_none(), "{no}");
        }
    }

    #[tokio::test]
    async fn downloaded_zip_is_unpacked_and_limit_is_saved() {
        let dir = temp("unzip");
        let m = manager(&dir);
        m.set_settings(Settings {
            auto_extract: true,
            scan_downloads: false,
            ..m.settings()
        })
        .unwrap();
        // An empty ZIP is 22 bytes; the test server answers "hello", which is not one.
        m.add(vec![link(&format!("{}/a.zip", server(0).await))])
            .unwrap();
        m.set_limit(1, 250);
        wait_for(&m, 0, Status::Completed).await;
        for _ in 0..200 {
            if m.list()[0].note.as_deref() != Some(SCANNING) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let item = m.list().remove(0);
        assert!(item.note.unwrap().starts_with("not unpacked"));
        drop(m);
        assert_eq!(manager(&dir).list()[0].speed_limit, 250);
    }
}
