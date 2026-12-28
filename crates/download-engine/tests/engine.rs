//! Integration tests against a local HTTP server with fault injection.
use dm_engine::{CancellationToken, Engine, Error, Limiter, Options, Outcome, Progress, Request};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

#[derive(Default, Clone)]
struct Config {
    body: Vec<u8>,
    etag: String,
    ranges: bool,
    no_length: bool,
    /// Cut this many responses short.
    drops: usize,
    /// Answer this many requests with 429.
    rate_limit: usize,
    wrong_content_range: bool,
    status: Option<u16>,
    delay_ms: u64,
    disposition: Option<String>,
}

struct Server {
    cfg: Arc<Mutex<Config>>,
    ranges_seen: Arc<Mutex<Vec<String>>>,
    base: String,
}

impl Server {
    async fn start(cfg: Config) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let cfg = Arc::new(Mutex::new(cfg));
        let ranges_seen = Arc::new(Mutex::new(Vec::new()));
        let (c, seen) = (cfg.clone(), ranges_seen.clone());
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                tokio::spawn(serve(s, c.clone(), seen.clone()));
            }
        });
        Server {
            cfg,
            ranges_seen,
            base,
        }
    }
    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base)
    }
}

async fn serve(mut s: TcpStream, cfg: Arc<Mutex<Config>>, seen: Arc<Mutex<Vec<String>>>) {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head).to_lowercase();
    let header = |name: &str| {
        head.lines()
            .find_map(|l| l.strip_prefix(&format!("{name}: ")).map(str::to_string))
    };
    let range = header("range");
    let (c, limited, drop_it) = {
        let mut g = cfg.lock().unwrap();
        if let Some(r) = &range {
            seen.lock().unwrap().push(r.clone());
        }
        // Never fail the probe (`bytes=0-`), only segment requests.
        let probe = range.as_deref() == Some("bytes=0-");
        let limited = !probe && g.rate_limit > 0;
        if limited {
            g.rate_limit -= 1;
        }
        let drop_it = !probe && !limited && g.drops > 0;
        if drop_it {
            g.drops -= 1;
        }
        (g.clone(), limited, drop_it)
    };
    if limited || c.status.is_some() {
        let code = c.status.unwrap_or(429);
        let msg = format!(
            "HTTP/1.1 {code} X\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        );
        let _ = s.write_all(msg.as_bytes()).await;
        return;
    }
    let total = c.body.len();
    let if_range_ok = header("if-range").is_none_or(|v| v == c.etag.to_lowercase());
    let parsed = range
        .filter(|_| c.ranges && if_range_ok && total > 0)
        .and_then(|r| {
            let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
            let a: usize = a.parse().ok()?;
            let b: usize = b.parse().unwrap_or(total - 1);
            Some((a, b.min(total - 1)))
        });
    let mut out = String::new();
    let (from, to) = match parsed {
        Some((a, b)) => {
            let shown = if c.wrong_content_range && b + 1 - a != total {
                a + 1
            } else {
                a
            };
            out += &format!(
                "HTTP/1.1 206 Partial Content\r\ncontent-range: bytes {shown}-{b}/{total}\r\n"
            );
            (a, b + 1)
        }
        None => {
            out += "HTTP/1.1 200 OK\r\n";
            (0, total)
        }
    };
    if !c.no_length {
        out += &format!("content-length: {}\r\n", to - from);
    }
    if !c.etag.is_empty() {
        out += &format!("etag: {}\r\n", c.etag);
    }
    if let Some(d) = &c.disposition {
        out += &format!("content-disposition: {d}\r\n");
    }
    out += "connection: close\r\n\r\n";
    if s.write_all(out.as_bytes()).await.is_err() {
        return;
    }
    let mut body = &c.body[from..to];
    if drop_it {
        body = &body[..body.len() / 2];
    }
    for piece in body.chunks(16 * 1024) {
        if c.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(c.delay_ms)).await;
        }
        if s.write_all(piece).await.is_err() {
            return;
        }
    }
    let _ = s.shutdown().await;
}

fn data(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

fn config(len: usize) -> Config {
    Config {
        body: data(len, 7),
        etag: "\"v1\"".into(),
        ranges: true,
        ..Default::default()
    }
}

fn engine() -> Engine {
    let opts = Options {
        max_connections: 4,
        min_segment: 64 * 1024,
        max_retries: 4,
        retry_base: Duration::from_millis(10),
        ..Default::default()
    };
    Engine::new(opts, Arc::new(Limiter::new(0))).unwrap()
}

fn request(url: String, dir: &Path) -> Request {
    Request {
        url,
        dir: dir.into(),
        ..Default::default()
    }
}

fn channel() -> watch::Sender<Progress> {
    watch::channel(Progress::default()).0
}

async fn run(req: &Request) -> Result<Outcome, Error> {
    engine()
        .download(req, CancellationToken::new(), channel())
        .await
}

fn completed(o: Outcome) -> std::path::PathBuf {
    match o {
        Outcome::Completed(p) => p,
        Outcome::Paused => panic!("paused"),
    }
}

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

/// Starts a slow download, pauses it once some data has arrived.
async fn pause_midway(req: &Request) {
    let stop = CancellationToken::new();
    let (tx, mut rx) = watch::channel(Progress::default());
    let trigger = stop.clone();
    tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            if rx.borrow().downloaded > 200_000 {
                trigger.cancel();
                break;
            }
        }
    });
    assert_eq!(
        engine().download(req, stop, tx).await.unwrap(),
        Outcome::Paused
    );
}

#[tokio::test]
async fn segmented_download_is_exact_and_leaves_no_temp_files() {
    let server = Server::start(config(3_000_000)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = completed(
        run(&request(server.url("a.bin"), dir.path()))
            .await
            .unwrap(),
    );
    assert_eq!(std::fs::read(&path).unwrap(), data(3_000_000, 7));
    assert_eq!(files(dir.path()), ["a.bin"]);
    // Sparse only while downloading; other programs get an ordinary file.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const SPARSE: u32 = 0x200;
        assert_eq!(
            std::fs::metadata(&path).unwrap().file_attributes() & SPARSE,
            0
        );
    }
    assert!(server.ranges_seen.lock().unwrap().len() > 3);
}

#[tokio::test]
async fn pause_then_resume_fetches_only_the_rest() {
    let server = Server::start(Config {
        delay_ms: 15,
        ..config(2_000_000)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let req = request(server.url("a.bin"), dir.path());
    pause_midway(&req).await;
    assert!(files(dir.path()).contains(&"a.bin.part".into()));
    server.ranges_seen.lock().unwrap().clear();
    server.cfg.lock().unwrap().delay_ms = 0;
    let path = completed(run(&req).await.unwrap());
    assert_eq!(std::fs::read(path).unwrap(), data(2_000_000, 7));
    let requested: usize = server
        .ranges_seen
        .lock()
        .unwrap()
        .iter()
        .filter_map(|r| {
            let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
            Some(b.parse::<usize>().ok()? + 1 - a.parse::<usize>().ok()?)
        })
        .sum();
    assert!(
        requested < 1_900_000,
        "resume re-requested {requested} bytes"
    );
}

#[tokio::test]
async fn refreshed_url_resumes_the_same_partial_file() {
    let server = Server::start(Config {
        delay_ms: 15,
        ..config(2_000_000)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    pause_midway(&request(server.url("a.bin?token=old"), dir.path())).await;
    server.cfg.lock().unwrap().delay_ms = 0;
    let path = completed(
        run(&request(server.url("a.bin?token=new"), dir.path()))
            .await
            .unwrap(),
    );
    assert_eq!(path.file_name().unwrap(), "a.bin");
    assert_eq!(files(dir.path()), ["a.bin"]);
}

#[tokio::test]
async fn changed_remote_file_restarts_instead_of_mixing() {
    let server = Server::start(Config {
        delay_ms: 15,
        ..config(2_000_000)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let req = request(server.url("a.bin"), dir.path());
    pause_midway(&req).await;
    {
        let mut c = server.cfg.lock().unwrap();
        c.body = data(2_000_000, 99);
        c.etag = "\"v2\"".into();
        c.delay_ms = 0;
    }
    let path = completed(run(&req).await.unwrap());
    assert_eq!(std::fs::read(path).unwrap(), data(2_000_000, 99));
}

#[tokio::test]
async fn recovers_from_dropped_connections_and_rate_limits() {
    let server = Server::start(Config {
        drops: 3,
        rate_limit: 3,
        ..config(2_000_000)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = completed(
        run(&request(server.url("a.bin"), dir.path()))
            .await
            .unwrap(),
    );
    assert_eq!(std::fs::read(path).unwrap(), data(2_000_000, 7));
}

#[tokio::test]
async fn wrong_content_range_is_never_written() {
    let server = Server::start(Config {
        wrong_content_range: true,
        ..config(1_000_000)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let err = run(&request(server.url("a.bin"), dir.path()))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::BadResponse(_)), "{err}");
    assert!(!dir.path().join("a.bin").exists());
}

#[tokio::test]
async fn server_without_ranges_falls_back_to_one_connection() {
    for no_length in [false, true] {
        let server = Server::start(Config {
            ranges: false,
            no_length,
            ..config(500_000)
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let path = completed(
            run(&request(server.url("a.bin"), dir.path()))
                .await
                .unwrap(),
        );
        assert_eq!(std::fs::read(path).unwrap(), data(500_000, 7));
    }
}

#[tokio::test]
async fn empty_file() {
    let server = Server::start(config(0)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = completed(
        run(&request(server.url("e.txt"), dir.path()))
            .await
            .unwrap(),
    );
    assert_eq!(std::fs::metadata(path).unwrap().len(), 0);
}

#[tokio::test]
async fn never_overwrites_and_sanitizes_server_names() {
    let cfg = Config {
        disposition: Some("attachment; filename=\"../../x.txt\"".into()),
        ..config(1000)
    };
    let server = Server::start(cfg).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x.txt"), b"mine").unwrap();
    let path = completed(run(&request(server.url("y"), dir.path())).await.unwrap());
    assert_eq!(path, dir.path().join("x (1).txt"));
    assert_eq!(std::fs::read(dir.path().join("x.txt")).unwrap(), b"mine");
}

#[tokio::test]
async fn checksum_is_verified() {
    let server = Server::start(Config {
        body: b"abc".to_vec(),
        ..config(3)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(server.url("abc"), dir.path());
    req.sha256 = Some("0".repeat(64));
    assert!(matches!(run(&req).await, Err(Error::Integrity)));
    assert!(files(dir.path()).is_empty());
    req.sha256 = Some("BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD".into());
    completed(run(&req).await.unwrap());
}

#[tokio::test]
async fn expired_link_and_bad_scheme_are_reported() {
    let server = Server::start(Config {
        status: Some(403),
        ..config(10)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let r = run(&request(server.url("a"), dir.path())).await;
    assert!(matches!(r, Err(Error::LinkExpired(403))));
    let r = run(&request("file:///etc/passwd".into(), dir.path())).await;
    assert!(matches!(r, Err(Error::UnsupportedScheme)));
}

#[tokio::test]
async fn speed_limit_is_applied() {
    let server = Server::start(config(400_000)).await;
    let dir = tempfile::tempdir().unwrap();
    let e = Engine::new(Options::default(), Arc::new(Limiter::new(800_000))).unwrap();
    let start = std::time::Instant::now();
    e.download(
        &request(server.url("a"), dir.path()),
        CancellationToken::new(),
        channel(),
    )
    .await
    .unwrap();
    assert!(start.elapsed() >= Duration::from_millis(400));
}

#[tokio::test]
async fn concurrent_downloads_of_the_same_name_do_not_collide() {
    let server = Server::start(Config {
        delay_ms: 2,
        ..config(500_000)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let a = request(server.url("1/a.bin"), dir.path());
    let b = request(server.url("2/a.bin"), dir.path());
    let (x, y) = tokio::join!(run(&a), run(&b));
    let (x, y) = (completed(x.unwrap()), completed(y.unwrap()));
    assert_ne!(x, y);
    for p in [x, y] {
        assert_eq!(std::fs::read(p).unwrap(), data(500_000, 7));
    }
}

#[tokio::test]
async fn pausing_a_non_resumable_download_leaves_no_partial_file() {
    let server = Server::start(Config {
        ranges: false,
        delay_ms: 15,
        ..config(2_000_000)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    pause_midway(&request(server.url("a.bin"), dir.path())).await;
    assert!(!dir.path().join("a.bin.part").exists());
}
