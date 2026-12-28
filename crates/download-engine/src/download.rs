use crate::probe::{self, Info};
use crate::segments::{self, Segment};
use crate::state::{hash_url, State, VERSION};
use crate::{Error, Limiter};
use dm_common::filename;
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use reqwest::StatusCode;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct Options {
    pub max_connections: usize,
    /// Segments smaller than twice this are not split.
    pub min_segment: u64,
    /// Consecutive failures without progress before giving up.
    pub max_retries: u32,
    pub retry_base: Duration,
    pub read_timeout: Duration,
    pub proxy: Option<String>,
    /// Bytes per second for each download; 0 is unlimited.
    pub speed_limit: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_connections: 8,
            min_segment: 1 << 20,
            max_retries: 8,
            retry_base: Duration::from_millis(500),
            read_timeout: Duration::from_secs(30),
            proxy: None,
            speed_limit: 0,
        }
    }
}

#[derive(Clone, Default)]
pub struct Request {
    pub url: String,
    pub dir: PathBuf,
    pub file_name: Option<String>,
    /// Extra headers (for example cookies). Held in memory only.
    pub headers: Vec<(String, String)>,
    pub sha256: Option<String>,
    /// This download's own speed limit; the rate may be changed while it runs.
    pub limiter: Option<Arc<Limiter>>,
}

impl Request {
    fn own_limiter(&self, default_rate: u64) -> Arc<Limiter> {
        self.limiter
            .clone()
            .unwrap_or_else(|| Arc::new(Limiter::new(default_rate)))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub connections: usize,
    /// `(start, end, bytes done)` of each segment; empty for single-connection downloads.
    pub segments: Vec<(u64, u64, u64)>,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Completed(PathBuf),
    /// Cancelled by the caller; partial data is kept.
    Paused,
}

/// How often the partial file is flushed and its progress saved.
const CHECKPOINT_EVERY: Duration = Duration::from_secs(5);

pub struct Engine {
    client: reqwest::Client,
    opts: Options,
    global: Arc<Limiter>,
}

struct Shared {
    client: reqwest::Client,
    url: url::Url,
    headers: HeaderMap,
    if_range: Option<String>,
    etag: Option<String>,
    total: u64,
    segs: Mutex<Vec<Segment>>,
    file: Arc<File>,
    /// Flushed through its own handle: on Windows one handle does one operation at a time,
    /// so flushing the writing handle would stall every connection.
    flusher: Arc<File>,
    limiters: [Arc<Limiter>; 2],
    downloaded: AtomicU64,
    active: AtomicUsize,
    /// Lowered when the server rate-limits us.
    allowed: AtomicUsize,
    opts: Options,
    stop: CancellationToken,
}

impl Engine {
    pub fn new(opts: Options, global: Arc<Limiter>) -> Result<Self, Error> {
        let redirects = reqwest::redirect::Policy::custom(|a| {
            let downgrade = a.url().scheme() == "http"
                && a.previous().last().is_some_and(|p| p.scheme() == "https");
            if downgrade {
                a.error("refusing redirect from https to http")
            } else if a.previous().len() >= 10 {
                a.error("too many redirects")
            } else {
                a.follow()
            }
        });
        let mut b = reqwest::Client::builder()
            .redirect(redirects)
            .referer(false)
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(opts.read_timeout)
            .user_agent(concat!("dm/", env!("CARGO_PKG_VERSION")))
            // One TCP connection per segment; HTTP/2 would multiplex them all onto one.
            .http1_only();
        if let Some(p) = &opts.proxy {
            let proxy =
                reqwest::Proxy::all(p).map_err(|_| Error::InvalidSetting("proxy".into()))?;
            b = b.proxy(proxy);
        }
        Ok(Self {
            client: b.build()?,
            opts,
            global,
        })
    }

    /// Downloads one file. Safe to call concurrently. Cancel `stop` to pause; call again
    /// with the same (or a refreshed) URL to resume.
    pub async fn download(
        &self,
        req: &Request,
        stop: CancellationToken,
        progress: watch::Sender<Progress>,
    ) -> Result<Outcome, Error> {
        let url = url::Url::parse(&req.url).map_err(|_| Error::InvalidUrl)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Error::UnsupportedScheme);
        }
        let headers = build_headers(&req.headers)?;
        let Some((info, first)) = self.probe(&url, &headers, &stop).await? else {
            return Ok(Outcome::Paused);
        };

        let name = match &req.file_name {
            Some(n) => filename::sanitize(n),
            None => info
                .disposition_name
                .as_deref()
                .map(filename::sanitize)
                .unwrap_or_else(|| filename::from_url(&url)),
        };
        std::fs::create_dir_all(&req.dir)?;
        let url_hash = hash_url(&req.url);
        let slot = Slot::open(&req.dir, &name, &url_hash, &info)?;

        let finished = match info.ranged_total {
            Some(total) if total > 0 => {
                drop(first);
                self.segmented(
                    &slot,
                    url,
                    headers,
                    url_hash,
                    info,
                    total,
                    &stop,
                    &progress,
                    req.own_limiter(self.opts.speed_limit),
                )
                .await?
            }
            _ => {
                let result = self
                    .single(
                        &slot,
                        &url,
                        &headers,
                        first,
                        &stop,
                        &progress,
                        req.own_limiter(self.opts.speed_limit),
                    )
                    .await;
                // It cannot be resumed, so an unfinished file is only clutter.
                if !matches!(result, Ok(true)) {
                    let _ = std::fs::remove_file(&slot.part);
                }
                result?
            }
        };
        if !finished {
            return Ok(Outcome::Paused);
        }

        if let Some(expected) = &req.sha256 {
            let path = slot.part.clone();
            let actual = blocking(move || sha256_file(&path)).await?;
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                slot.discard();
                return Err(Error::Integrity);
            }
        }
        let done = publish(&slot.part, &req.dir, &slot.name)?;
        slot.discard();
        Ok(Outcome::Completed(done))
    }

    /// Makes one request to confirm the link is downloadable with these headers.
    pub async fn check(&self, url: &str, headers: &[(String, String)]) -> Result<(), Error> {
        let url = url::Url::parse(url).map_err(|_| Error::InvalidUrl)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Error::UnsupportedScheme);
        }
        let response = self
            .client
            .get(url)
            .headers(build_headers(headers)?)
            .header(header::RANGE, "bytes=0-")
            .send()
            .await?;
        probe::check_status(&response)
    }

    /// Returns `None` if paused while waiting.
    async fn probe(
        &self,
        url: &url::Url,
        headers: &HeaderMap,
        stop: &CancellationToken,
    ) -> Result<Option<(Info, reqwest::Response)>, Error> {
        let mut failures = 0;
        loop {
            let attempt = async {
                let r = self
                    .client
                    .get(url.clone())
                    .headers(headers.clone())
                    .header(header::RANGE, "bytes=0-")
                    .send()
                    .await?;
                // An empty file cannot satisfy any range.
                let r = if r.status() == StatusCode::RANGE_NOT_SATISFIABLE {
                    self.client
                        .get(url.clone())
                        .headers(headers.clone())
                        .send()
                        .await?
                } else {
                    r
                };
                let wait = probe::retry_after(&r);
                if let Err(e) = probe::check_status(&r) {
                    return Ok::<_, Error>(Err((e, wait)));
                }
                Ok(Ok((probe::info(&r)?, r)))
            };
            let result = tokio::select! {
                _ = stop.cancelled() => return Ok(None),
                r = attempt => r,
            };
            let (err, wait) = match result {
                Ok(Ok(found)) => return Ok(Some(found)),
                Ok(Err(e)) => e,
                Err(e) => (e, None),
            };
            failures += 1;
            if !err.retryable() || failures > self.opts.max_retries {
                return Err(err);
            }
            tokio::select! {
                _ = stop.cancelled() => return Ok(None),
                _ = tokio::time::sleep(wait.unwrap_or_else(|| backoff(self.opts.retry_base, failures))) => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn segmented(
        &self,
        slot: &Slot,
        url: url::Url,
        headers: HeaderMap,
        url_hash: String,
        info: Info,
        total: u64,
        stop: &CancellationToken,
        progress: &watch::Sender<Progress>,
        own: Arc<Limiter>,
    ) -> Result<bool, Error> {
        let max = self.opts.max_connections.clamp(1, 32);
        let resumed = State::load(&slot.state).filter(|s| {
            s.matches(total, &info.etag, &info.last_modified)
                && std::fs::metadata(&slot.part).is_ok_and(|m| m.len() == total)
        });
        let segs = match resumed {
            Some(s) => s.segments,
            None => {
                let have = std::fs::metadata(&slot.part).map(|m| m.len()).unwrap_or(0);
                check_space(&slot.dir, total.saturating_sub(have))?;
                segments::initial(total, max as u64, self.opts.min_segment)
            }
        };
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&slot.part)?;
        // Otherwise NTFS first fills everything before a far segment with zeros, which
        // made several connections far slower than one.
        set_sparse(&file, true);
        file.set_len(total)?;

        // Weak ETags cannot be used with If-Range.
        let if_range = info
            .etag
            .clone()
            .filter(|e| !e.starts_with("W/"))
            .or_else(|| info.last_modified.clone());
        let done: u64 = segs.iter().map(|s| s.done).sum();
        let shared = Arc::new(Shared {
            client: self.client.clone(),
            url,
            headers,
            if_range,
            etag: info.etag.clone(),
            total,
            segs: Mutex::new(segs),
            file: Arc::new(file),
            flusher: Arc::new(OpenOptions::new().write(true).open(&slot.part)?),
            limiters: [self.global.clone(), own],
            downloaded: AtomicU64::new(done),
            active: AtomicUsize::new(0),
            allowed: AtomicUsize::new(max),
            opts: self.opts.clone(),
            stop: stop.child_token(),
        });
        let mut state = State {
            version: VERSION,
            url_hash,
            file_name: slot.name.clone(),
            total,
            etag: info.etag,
            last_modified: info.last_modified,
            segments: Vec::new(),
        };
        checkpoint(&shared, &mut state, &slot.state).await?;

        let mut workers = JoinSet::new();
        for id in 0..max {
            workers.spawn(worker(shared.clone(), id));
        }
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let mut saved = tokio::time::Instant::now();
        let mut failure = None;
        loop {
            tokio::select! {
                joined = workers.join_next() => match joined {
                    None => {
                        let left = shared.segs.lock().unwrap().iter().any(|s| s.remaining() > 0);
                        if !left || failure.is_some() || shared.stop.is_cancelled() {
                            break;
                        }
                        // Every extra connection retired: worker 0 finishes the rest.
                        workers.spawn(worker(shared.clone(), 0));
                    }
                    Some(Ok(Ok(()))) => {}
                    Some(Ok(Err(e))) => {
                        failure.get_or_insert(e);
                        shared.stop.cancel();
                    }
                    Some(Err(e)) => {
                        failure.get_or_insert(Error::Io(std::io::Error::other(e)));
                        shared.stop.cancel();
                    }
                },
                _ = tick.tick() => {
                    report(&shared, progress);
                    if saved.elapsed() >= CHECKPOINT_EVERY {
                        checkpoint(&shared, &mut state, &slot.state).await?;
                        saved = tokio::time::Instant::now();
                    }
                }
            }
        }
        report(&shared, progress);
        let complete = failure.is_none()
            && shared
                .segs
                .lock()
                .unwrap()
                .iter()
                .all(|s| s.remaining() == 0);
        // A finished file is left to the system to write out, as browsers do. Waiting for
        // the disk here made fast downloads several times slower.
        if complete {
            // No holes are left, so make it an ordinary file again.
            set_sparse(&shared.file, false);
            return Ok(true);
        }
        checkpoint(&shared, &mut state, &slot.state).await?;
        if let Some(e) = failure {
            return Err(e);
        }
        if stop.is_cancelled() {
            Ok(false)
        } else {
            Err(Error::BadResponse("download ended early"))
        }
    }

    /// One connection, for servers without Range support. Cannot resume: every attempt
    /// starts from the beginning.
    #[allow(clippy::too_many_arguments)]
    async fn single(
        &self,
        slot: &Slot,
        url: &url::Url,
        headers: &HeaderMap,
        first: reqwest::Response,
        stop: &CancellationToken,
        progress: &watch::Sender<Progress>,
        own: Arc<Limiter>,
    ) -> Result<bool, Error> {
        let limiters = [self.global.clone(), own];
        let total = first.content_length();
        if let Some(t) = total {
            check_space(&slot.dir, t)?;
        }
        // Any old segment state no longer describes this file.
        let _ = std::fs::remove_file(&slot.state);
        let mut response = Some(first);
        let mut failures = 0;
        loop {
            let file = Arc::new(File::create(&slot.part)?);
            let attempt = async {
                let mut r = match response.take() {
                    Some(r) => r,
                    None => {
                        let r = self
                            .client
                            .get(url.clone())
                            .headers(headers.clone())
                            .send()
                            .await?;
                        probe::check_status(&r)?;
                        r
                    }
                };
                let expected = r.content_length();
                let mut written = 0u64;
                while let Some(chunk) = r.chunk().await? {
                    let len = chunk.len() as u64;
                    for l in &limiters {
                        l.take(len).await;
                    }
                    let f = file.clone();
                    let at = written;
                    blocking(move || write_at(&f, &chunk, at)).await?;
                    written += len;
                    progress.send_replace(Progress {
                        downloaded: written,
                        total: expected,
                        connections: 1,
                        segments: Vec::new(),
                    });
                }
                if expected.is_some_and(|e| e != written) {
                    return Err(Error::BadResponse("response was cut short"));
                }
                Ok::<_, Error>(())
            };
            let result = tokio::select! {
                _ = stop.cancelled() => return Ok(false),
                r = attempt => r,
            };
            match result {
                Ok(()) => return Ok(true),
                Err(e) => {
                    failures += 1;
                    if !e.retryable() || failures > self.opts.max_retries {
                        return Err(e);
                    }
                }
            }
            tokio::select! {
                _ = stop.cancelled() => return Ok(false),
                _ = tokio::time::sleep(backoff(self.opts.retry_base, failures)) => {}
            }
        }
    }
}

async fn worker(sh: Arc<Shared>, id: usize) -> Result<(), Error> {
    let mut failures = 0u32;
    loop {
        if sh.stop.is_cancelled() || id >= sh.allowed.load(Ordering::Relaxed) {
            return Ok(());
        }
        let Some(i) = segments::claim(&mut sh.segs.lock().unwrap(), sh.opts.min_segment) else {
            return Ok(());
        };
        let before = sh.segs.lock().unwrap()[i].done;
        sh.active.fetch_add(1, Ordering::Relaxed);
        let mut wait = None;
        let result = tokio::select! {
            _ = sh.stop.cancelled() => Ok(()),
            r = fetch(&sh, i, &mut wait) => r,
        };
        sh.active.fetch_sub(1, Ordering::Relaxed);
        let progressed = {
            let mut segs = sh.segs.lock().unwrap();
            segs[i].claimed = false;
            segs[i].done > before
        };
        let Err(e) = result else {
            failures = 0;
            continue;
        };
        if progressed {
            failures = 0;
        }
        if matches!(e, Error::RateLimited(_)) {
            // Back off to fewer connections; worker 0 always stays.
            let now = sh.allowed.load(Ordering::Relaxed);
            sh.allowed.store((now / 2).max(1), Ordering::Relaxed);
            if id > 0 && id >= (now / 2).max(1) {
                return Ok(());
            }
        }
        failures += 1;
        if !e.retryable() || failures > sh.opts.max_retries {
            // Extra connections may be refused while others work fine: just retire.
            let others = sh.active.load(Ordering::Relaxed) > 0;
            let refused = matches!(e, Error::RateLimited(_) | Error::Status(_));
            return if others && refused { Ok(()) } else { Err(e) };
        }
        tokio::select! {
            _ = sh.stop.cancelled() => return Ok(()),
            _ = tokio::time::sleep(wait.unwrap_or_else(|| backoff(sh.opts.retry_base, failures))) => {}
        }
    }
}

/// Requests the rest of segment `i` and writes it in place.
async fn fetch(sh: &Shared, i: usize, wait: &mut Option<Duration>) -> Result<(), Error> {
    let (from, to) = {
        let s = &sh.segs.lock().unwrap()[i];
        (s.pos(), s.end)
    };
    if from >= to {
        return Ok(());
    }
    let mut req = sh
        .client
        .get(sh.url.clone())
        .headers(sh.headers.clone())
        .header(header::RANGE, format!("bytes={from}-{}", to - 1));
    if let Some(v) = &sh.if_range {
        req = req.header(header::IF_RANGE, v);
    }
    let mut r = req.send().await?;
    *wait = probe::retry_after(&r);
    probe::check_status(&r)?;
    if r.status() != StatusCode::PARTIAL_CONTENT {
        return Err(if sh.if_range.is_some() {
            Error::RemoteChanged
        } else {
            Error::BadResponse("server ignored the Range request")
        });
    }
    match probe::content_range(r.headers()) {
        Some((a, b, t)) if a == from && b == to - 1 && t == sh.total => {}
        Some((_, _, t)) if t != sh.total => return Err(Error::RemoteChanged),
        _ => {
            return Err(Error::BadResponse(
                "Content-Range does not match the request",
            ))
        }
    }
    let etag = probe::text(r.headers(), header::ETAG);
    if etag.is_some() && sh.etag.is_some() && etag != sh.etag {
        return Err(Error::RemoteChanged);
    }
    while let Some(mut chunk) = r.chunk().await? {
        // Another worker may have split this segment and lowered `end`.
        let (pos, room) = {
            let s = &sh.segs.lock().unwrap()[i];
            (s.pos(), s.remaining())
        };
        chunk.truncate(room.min(chunk.len() as u64) as usize);
        let len = chunk.len() as u64;
        for l in &sh.limiters {
            l.take(len).await;
        }
        let file = sh.file.clone();
        // Once started, a blocking write finishes even if this future is dropped. `done`
        // only advances afterwards, so a dropped write is simply downloaded again.
        blocking(move || write_at(&file, &chunk, pos)).await?;
        let finished = {
            let s = &mut sh.segs.lock().unwrap()[i];
            // A split during the write can leave `end` inside the bytes just written.
            let credit = len.min(s.remaining());
            s.done += credit;
            sh.downloaded.fetch_add(credit, Ordering::Relaxed);
            s.remaining() == 0
        };
        if finished {
            return Ok(());
        }
    }
    Err(Error::BadResponse("response was cut short"))
}

fn report(sh: &Shared, progress: &watch::Sender<Progress>) {
    progress.send_replace(Progress {
        downloaded: sh.downloaded.load(Ordering::Relaxed),
        total: Some(sh.total),
        connections: sh.active.load(Ordering::Relaxed),
        segments: sh
            .segs
            .lock()
            .unwrap()
            .iter()
            .map(|s| (s.start, s.end, s.done))
            .collect(),
    });
}

/// Snapshot first, then flush data, then save: the state never claims bytes not on disk.
async fn checkpoint(sh: &Shared, state: &mut State, path: &Path) -> Result<(), Error> {
    state.segments = sh.segs.lock().unwrap().clone();
    let file = sh.flusher.clone();
    blocking(move || file.sync_data()).await?;
    state.save(path)?;
    Ok(())
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, Error> {
    Ok(tokio::task::spawn_blocking(f)
        .await
        .map_err(std::io::Error::other)??)
}

/// Best effort: drives without sparse files (FAT, exFAT) just refuse.
#[cfg(windows)]
fn set_sparse(f: &File, sparse: bool) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    let flag = u8::from(sparse);
    let mut returned = 0;
    // SAFETY: the handle is open for writing, and the input is the one-byte
    // FILE_SET_SPARSE_BUFFER, alive for this synchronous call.
    unsafe {
        DeviceIoControl(
            f.as_raw_handle() as _,
            FSCTL_SET_SPARSE,
            std::ptr::from_ref(&flag).cast(),
            1,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        );
    }
}

#[cfg(not(windows))]
fn set_sparse(_: &File, _: bool) {}

#[cfg(unix)]
fn write_at(f: &File, buf: &[u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, offset)
}

#[cfg(windows)]
fn write_at(f: &File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, offset)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

fn backoff(base: Duration, failures: u32) -> Duration {
    let exp = base.saturating_mul(1 << failures.saturating_sub(1).min(6));
    let jitter = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() % 250);
    exp.min(Duration::from_secs(30))
        + exp
            .mul_f64(f64::from(jitter) / 1000.0)
            .min(Duration::from_secs(5))
}

fn build_headers(list: &[(String, String)]) -> Result<HeaderMap, Error> {
    let mut map = HeaderMap::new();
    for (k, v) in list {
        let bad = || Error::InvalidSetting(format!("header {k}"));
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|_| bad())?;
        if [
            header::RANGE,
            header::IF_RANGE,
            header::HOST,
            header::CONTENT_LENGTH,
        ]
        .contains(&name)
        {
            return Err(bad());
        }
        let mut value = HeaderValue::from_str(v).map_err(|_| bad())?;
        value.set_sensitive(true);
        map.append(name, value);
    }
    map.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    Ok(map)
}

fn check_space(dir: &Path, need: u64) -> Result<(), Error> {
    let available = fs4::available_space(dir)?;
    if need > available {
        return Err(Error::DiskSpace { need, available });
    }
    Ok(())
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Deletes the partial files of an unfinished download of `url` in `dir`. Does nothing if
/// that download is running.
pub fn discard_partial(dir: &Path, url: &str) {
    let hash = hash_url(url);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if !path.to_string_lossy().ends_with(".dmpart.json") {
            continue;
        }
        let Some(state) = State::load(&path) else {
            continue;
        };
        if state.url_hash == hash && filename::sanitize(&state.file_name) == state.file_name {
            if let Ok(slot) = Slot::lock(dir, &state.file_name) {
                slot.discard();
            }
        }
    }
}

/// The partial file, state file and lock reserved for one download.
struct Slot {
    dir: PathBuf,
    name: String,
    part: PathBuf,
    state: PathBuf,
    lock_path: PathBuf,
    _lock: File,
}

impl Slot {
    fn paths(dir: &Path, name: &str) -> (PathBuf, PathBuf, PathBuf) {
        (
            dir.join(format!("{name}.part")),
            dir.join(format!("{name}.dmpart.json")),
            dir.join(format!("{name}.dmlock")),
        )
    }

    /// Picks an existing partial download of this file, else a free name.
    fn open(dir: &Path, name: &str, url_hash: &str, info: &Info) -> Result<Slot, Error> {
        let mut by_validators = None;
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if !path.to_string_lossy().ends_with(".dmpart.json") {
                continue;
            }
            let Some(s) = State::load(&path) else {
                continue;
            };
            // The name inside the file is untrusted too.
            if filename::sanitize(&s.file_name) != s.file_name {
                continue;
            }
            if s.url_hash == url_hash {
                return Slot::lock(dir, &s.file_name);
            }
            // Same file behind a refreshed (previously expired) URL.
            let total = info.ranged_total.unwrap_or(0);
            // Across URLs only a strong ETag is proof enough; a date is not.
            let strong = info.etag.as_ref().is_some_and(|e| !e.starts_with("W/"));
            if strong && s.total == total && s.etag == info.etag {
                by_validators = Some(s.file_name);
            }
        }
        if let Some(n) = by_validators {
            return Slot::lock(dir, &n);
        }
        for n in 0..10_000 {
            let candidate = filename::numbered(name, n);
            let (part, state, _) = Slot::paths(dir, &candidate);
            if state.exists() {
                continue;
            }
            let slot = match Slot::lock(dir, &candidate) {
                Ok(s) => s,
                Err(Error::AlreadyRunning) => continue,
                Err(e) => return Err(e),
            };
            // A `.part` without our state file may belong to someone else.
            if dir.join(&candidate).exists() || part.exists() {
                slot.unlock();
                continue;
            }
            return Ok(slot);
        }
        Err(Error::Io(std::io::Error::other("no free file name")))
    }

    fn lock(dir: &Path, name: &str) -> Result<Slot, Error> {
        let (part, state, lock_path) = Slot::paths(dir, name);
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;
        lock.try_lock().map_err(|_| Error::AlreadyRunning)?;
        Ok(Slot {
            dir: dir.into(),
            name: name.into(),
            part,
            state,
            lock_path,
            _lock: lock,
        })
    }

    fn unlock(self) {
        let path = self.lock_path.clone();
        drop(self);
        let _ = std::fs::remove_file(path);
    }

    fn discard(self) {
        let _ = std::fs::remove_file(&self.part);
        let _ = std::fs::remove_file(&self.state);
        self.unlock();
    }
}

/// Moves the finished file into place without ever replacing an existing one.
fn publish(part: &Path, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    use std::io::ErrorKind::AlreadyExists;
    for n in 0..10_000 {
        let target = dir.join(filename::numbered(name, n));
        match std::fs::hard_link(part, &target) {
            Ok(()) => {
                std::fs::remove_file(part)?;
                return Ok(target);
            }
            Err(e) if e.kind() == AlreadyExists => continue,
            // FAT/exFAT have no hard links: reserve the name, then rename over it.
            Err(_) => match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
            {
                Ok(_) => {
                    std::fs::rename(part, &target)?;
                    return Ok(target);
                }
                Err(e) if e.kind() == AlreadyExists => continue,
                Err(e) => return Err(e),
            },
        }
    }
    Err(std::io::Error::other("no free file name"))
}
