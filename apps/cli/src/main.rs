use clap::Parser;
use dm_engine::{CancellationToken, Engine, Limiter, Options, Outcome, Progress, Request};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fast, resumable downloader. Press Ctrl+C to pause; run the same command to resume.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// One or more http/https URLs.
    #[arg(required = true)]
    urls: Vec<String>,
    /// Folder to save into.
    #[arg(short, long, default_value = ".")]
    dir: PathBuf,
    /// File name (single URL only).
    #[arg(short, long)]
    name: Option<String>,
    /// Connections per file (1-32).
    #[arg(short, long, default_value_t = 8)]
    connections: usize,
    /// Files downloaded at the same time.
    #[arg(short = 'j', long, default_value_t = 3)]
    jobs: usize,
    /// Total speed limit in KiB/s (0 = unlimited).
    #[arg(short, long, default_value_t = 0)]
    limit: u64,
    /// Expected SHA-256 (single URL only).
    #[arg(long)]
    sha256: Option<String>,
    /// Proxy, for example http://127.0.0.1:8080
    #[arg(long)]
    proxy: Option<String>,
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    if args.urls.len() > 1 && (args.name.is_some() || args.sha256.is_some()) {
        eprintln!("--name and --sha256 work with a single URL");
        std::process::exit(2);
    }
    let opts = Options {
        max_connections: args.connections,
        proxy: args.proxy.clone(),
        ..Default::default()
    };
    let global = Arc::new(Limiter::new(args.limit.saturating_mul(1024)));
    let engine = match Engine::new(opts, global) {
        Ok(e) => Arc::new(e),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let stop = CancellationToken::new();
    let on_ctrl_c = stop.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            on_ctrl_c.cancel();
        }
    });

    let slots = Arc::new(tokio::sync::Semaphore::new(args.jobs.max(1)));
    let mut tasks = Vec::new();
    for url in args.urls {
        let req = Request {
            url,
            dir: args.dir.clone(),
            file_name: args.name.clone(),
            sha256: args.sha256.clone(),
            headers: Vec::new(),
            limiter: None,
        };
        let (engine, stop, slots) = (engine.clone(), stop.clone(), slots.clone());
        let (tx, rx) = tokio::sync::watch::channel(Progress::default());
        let label = url::Url::parse(&req.url)
            .map(|u| dm_common::filename::from_url(&u))
            .unwrap_or_else(|_| "?".into());
        let handle = tokio::spawn(async move {
            let _permit = slots.acquire_owned().await;
            engine.download(&req, stop, tx).await
        });
        tasks.push((label, rx, handle, 0u64));
    }

    let mut last = Instant::now();
    while tasks.iter().any(|t| !t.2.is_finished()) {
        // Wake for the next screen update, or as soon as everything has finished.
        let until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < until && tasks.iter().any(|t| !t.2.is_finished()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let secs = last.elapsed().as_secs_f64();
        last = Instant::now();
        let (mut done, mut total, mut conns, mut delta) = (0, 0, 0, 0);
        for t in &mut tasks {
            let p = t.1.borrow().clone();
            delta += p.downloaded.saturating_sub(t.3);
            // The first sample after a resume is not transfer speed.
            if t.3 == 0 {
                delta = delta.saturating_sub(p.downloaded);
            }
            t.3 = p.downloaded;
            done += p.downloaded;
            total += p.total.unwrap_or(0);
            conns += p.connections;
        }
        let speed = delta as f64 / secs;
        let eta = if speed > 0.0 && total > done {
            format!("{}s left", ((total - done) as f64 / speed) as u64)
        } else {
            String::new()
        };
        print!(
            "\r{} / {}  {}/s  {conns} connections  {eta}      ",
            size(done),
            size(total),
            size(speed as u64)
        );
        let _ = std::io::stdout().flush();
    }
    println!();

    let mut failed = false;
    for (label, _, handle, _) in tasks {
        match handle.await {
            Ok(Ok(Outcome::Completed(p))) => println!("saved: {}", p.display()),
            Ok(Ok(Outcome::Paused)) => println!("paused: {label} (run the same command to resume)"),
            Ok(Err(e)) => {
                failed = true;
                eprintln!("failed: {label}: {e}");
            }
            Err(e) => {
                failed = true;
                eprintln!("failed: {label}: {e}");
            }
        }
    }
    std::process::exit(i32::from(failed));
}

fn size(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB"] {
        if v < 1024.0 {
            return format!("{v:.1} {unit}");
        }
        v /= 1024.0;
    }
    format!("{v:.2} TiB")
}
