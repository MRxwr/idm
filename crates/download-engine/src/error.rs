#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("only http and https URLs are supported")]
    UnsupportedScheme,
    #[error("invalid URL")]
    InvalidUrl,
    #[error("invalid header or proxy setting: {0}")]
    InvalidSetting(String),
    #[error("the server refused the link (HTTP {0}); it may have expired. Run again with a fresh URL to resume")]
    LinkExpired(u16),
    #[error("server returned HTTP {0}")]
    Status(u16),
    #[error("the server is limiting requests (HTTP {0})")]
    RateLimited(u16),
    #[error("network error: {0}")]
    Network(String),
    #[error("invalid server response: {0}")]
    BadResponse(&'static str),
    #[error("the file changed on the server during the download")]
    RemoteChanged,
    #[error("not enough disk space: need {need} bytes, {available} available")]
    DiskSpace { need: u64, available: u64 },
    #[error("SHA-256 mismatch: the file is corrupted or is not the expected file")]
    Integrity,
    #[error("this download is already running")]
    AlreadyRunning,
    #[error("disk error: {0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    pub(crate) fn retryable(&self) -> bool {
        match self {
            Error::Network(_) | Error::RateLimited(_) | Error::BadResponse(_) => true,
            Error::Status(s) => *s >= 500 || *s == 408,
            _ => false,
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        // The URL may carry tokens, so it is removed before the message is kept.
        let e = e.without_url();
        let mut msg = e.to_string();
        let mut src = std::error::Error::source(&e);
        while let Some(s) = src {
            msg = format!("{msg}: {s}");
            src = s.source();
        }
        Error::Network(msg)
    }
}
