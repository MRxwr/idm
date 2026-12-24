//! Resume state. It never stores the URL or any header, only a hash of the URL, so tokens
//! and cookies are not written to disk. (Phase 3 moves this into SQLite.)
use crate::segments::Segment;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct State {
    pub version: u32,
    pub url_hash: String,
    pub file_name: String,
    pub total: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub segments: Vec<Segment>,
}

pub fn hash_url(u: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(u.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl State {
    pub fn load(path: &Path) -> Option<State> {
        let s: State = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        (s.version == VERSION && crate::segments::valid(&s.segments, s.total)).then_some(s)
    }

    /// Atomic replace, so a crash leaves either the old or the new state.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        let tmp = path.with_extension("tmp");
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&serde_json::to_vec(self)?)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    }

    /// Whether the remote file is provably the one this partial file came from.
    /// Without an ETag or Last-Modified there is no proof, so the answer is no.
    pub fn matches(
        &self,
        total: u64,
        etag: &Option<String>,
        last_modified: &Option<String>,
    ) -> bool {
        if self.total != total {
            return false;
        }
        match (&self.etag, etag) {
            (Some(a), Some(b)) => a == b,
            _ => self.last_modified.is_some() && self.last_modified == *last_modified,
        }
    }
}
