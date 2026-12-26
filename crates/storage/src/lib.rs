//! SQLite persistence for the download list and settings. Cookies and request headers are
//! never stored.
mod secret;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};
use std::path::{Path, PathBuf};

pub use rusqlite::Error;

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub id: u64,
    pub url: String,
    pub dir: PathBuf,
    pub name: String,
    pub file: Option<PathBuf>,
    pub status: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
    pub added_at: u64,
    pub start_at: Option<u64>,
    pub sha256: Option<String>,
    /// Place in the queue; lower starts first.
    pub position: u64,
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, Error> {
        Store::setup(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Store, Error> {
        Store::setup(Connection::open_in_memory()?)
    }

    fn setup(db: Connection) -> Result<Store, Error> {
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS downloads(
                 id INTEGER PRIMARY KEY, url BLOB NOT NULL, dir TEXT NOT NULL,
                 name TEXT NOT NULL, file TEXT, status TEXT NOT NULL,
                 downloaded INTEGER NOT NULL, total INTEGER, error TEXT,
                 added_at INTEGER NOT NULL, start_at INTEGER);
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        // Columns added after the first release. Failing means the column is already there.
        for column in ["sha256 TEXT", "position INTEGER NOT NULL DEFAULT 0"] {
            let _ = db.execute(&format!("ALTER TABLE downloads ADD COLUMN {column}"), []);
        }
        Ok(Store { db })
    }

    pub fn save(&self, r: &Record) -> Result<(), Error> {
        let url = secret::seal(r.url.as_bytes())
            .ok_or_else(|| Error::ToSqlConversionFailure("could not encrypt the link".into()))?;
        self.db.execute(
            "INSERT OR REPLACE INTO downloads(id,url,dir,name,file,status,downloaded,total,
             error,added_at,start_at,sha256,position)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                r.id as i64,
                url,
                r.dir.to_string_lossy(),
                r.name,
                r.file.as_ref().map(|p| p.to_string_lossy()),
                r.status,
                r.downloaded as i64,
                r.total.map(|t| t as i64),
                r.error,
                r.added_at as i64,
                r.start_at.map(|t| t as i64),
                r.sha256,
                r.position as i64,
            ],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: u64) -> Result<(), Error> {
        self.db
            .execute("DELETE FROM downloads WHERE id=?1", [id as i64])?;
        Ok(())
    }

    /// Rows whose link cannot be decrypted (another Windows user, damaged data) are skipped.
    pub fn load(&self) -> Result<Vec<Record>, Error> {
        let mut q = self.db.prepare(
            "SELECT id,url,dir,name,file,status,downloaded,total,error,added_at,start_at,
             sha256,position FROM downloads ORDER BY position, id",
        )?;
        let rows = q.query_map([], |row| {
            let sealed: Vec<u8> = row.get(1)?;
            let Some(url) = secret::open(&sealed).and_then(|b| String::from_utf8(b).ok()) else {
                return Ok(None);
            };
            Ok(Some(Record {
                id: row.get::<_, i64>(0)? as u64,
                url,
                dir: row.get::<_, String>(2)?.into(),
                name: row.get(3)?,
                file: row.get::<_, Option<String>>(4)?.map(Into::into),
                status: row.get(5)?,
                downloaded: row.get::<_, i64>(6)? as u64,
                total: row.get::<_, Option<i64>>(7)?.map(|t| t as u64),
                error: row.get(8)?,
                added_at: row.get::<_, i64>(9)? as u64,
                start_at: row.get::<_, Option<i64>>(10)?.map(|t| t as u64),
                sha256: row.get(11)?,
                position: row.get::<_, i64>(12)? as u64,
            }))
        })?;
        Ok(rows
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect())
    }

    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<(), Error> {
        let json =
            serde_json::to_string(value).map_err(|e| Error::ToSqlConversionFailure(Box::new(e)))?;
        self.db.execute(
            "INSERT OR REPLACE INTO settings VALUES (?1,?2)",
            [key, &json],
        )?;
        Ok(())
    }

    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, Error> {
        let json: Option<String> = self
            .db
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_survives_reopen() {
        let path = std::env::temp_dir().join(format!("dm-store-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let r = Record {
            id: 3,
            url: "https://example.com/a?token=SECRET123".into(),
            dir: "/d".into(),
            name: "a".into(),
            file: None,
            status: "paused".into(),
            downloaded: 5,
            total: Some(200 << 30),
            error: None,
            added_at: 1,
            start_at: Some(9),
            sha256: Some("ab".into()),
            position: 2,
        };
        {
            let s = Store::open(&path).unwrap();
            s.save(&r).unwrap();
            s.set("n", &7u32).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.load().unwrap(), [r]);
        assert_eq!(s.get::<u32>("n").unwrap(), Some(7));
        s.delete(3).unwrap();
        assert!(s.load().unwrap().is_empty());
        drop(s);
        let _ = std::fs::remove_file(path);
    }

    #[cfg(windows)]
    #[test]
    fn links_are_encrypted_on_windows() {
        let sealed = secret::seal(b"token=SECRET123").unwrap();
        assert!(!sealed.windows(9).any(|w| w == b"SECRET123"));
        assert_eq!(secret::open(&sealed).unwrap(), b"token=SECRET123");
    }
}
