//! First request: finds size, validators, filename and whether Range requests work.
use crate::Error;
use reqwest::header::{self, HeaderMap};
use reqwest::{Response, StatusCode};

pub struct Info {
    /// Set only when the server honoured a Range request.
    pub ranged_total: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub disposition_name: Option<String>,
}

pub fn text(h: &HeaderMap, name: header::HeaderName) -> Option<String> {
    h.get(name)
        .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
        .map(str::to_string)
}

/// Parses `bytes start-end/total`.
pub fn content_range(h: &HeaderMap) -> Option<(u64, u64, u64)> {
    let v = text(h, header::CONTENT_RANGE)?;
    let (range, total) = v.strip_prefix("bytes ")?.split_once('/')?;
    let (a, b) = range.split_once('-')?;
    Some((
        a.trim().parse().ok()?,
        b.trim().parse().ok()?,
        total.trim().parse().ok()?,
    ))
}

pub fn check_status(r: &Response) -> Result<(), Error> {
    let s = r.status();
    match s.as_u16() {
        _ if s.is_success() => Ok(()),
        401 | 403 | 404 | 410 => Err(Error::LinkExpired(s.as_u16())),
        429 | 503 => Err(Error::RateLimited(s.as_u16())),
        other => Err(Error::Status(other)),
    }
}

pub fn retry_after(r: &Response) -> Option<std::time::Duration> {
    let secs: u64 = text(r.headers(), header::RETRY_AFTER)?
        .trim()
        .parse()
        .ok()?;
    Some(std::time::Duration::from_secs(secs.min(300)))
}

pub fn info(r: &Response) -> Result<Info, Error> {
    let h = r.headers();
    let ranged_total = if r.status() == StatusCode::PARTIAL_CONTENT {
        match content_range(h) {
            Some((0, _, total)) => Some(total),
            _ => return Err(Error::BadResponse("bad Content-Range")),
        }
    } else {
        None
    };
    Ok(Info {
        ranged_total,
        etag: text(h, header::ETAG),
        last_modified: text(h, header::LAST_MODIFIED),
        disposition_name: text(h, header::CONTENT_DISPOSITION)
            .and_then(|v| dm_common::filename::from_content_disposition(&v)),
    })
}
