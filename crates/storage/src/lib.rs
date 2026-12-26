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
    /// KiB per second for this download; 0 is unlimited.
    pub speed_limit: u64,
    /// Result of work done after downloading (virus scan, extraction).
    pub note: Option<String>,
}

/// A saved site password. `Debug` is deliberately not derived.
#[derive(Clone, PartialEq)]
pub struct Login {
    pub host: String,
    pub user: String,
    pub password: String,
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
             CREATE TABLE IF NOT EXISTS logins(host TEXT PRIMARY KEY, secret BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        // Columns added after the first release. Failing means the column is already there.
        for column in [
            "sha256 TEXT",
            "position INTEGER NOT NULL DEFAULT 0",
            "speed_limit INTEGER NOT NULL DEFAULT 0",
            "note TEXT",
        ] {
            let _ = db.execute(&format!("ALTER TABLE downloads ADD COLUMN {column}"), []);
        }
        Ok(Store { db })
    }

    pub fn save(&self, r: &Record) -> Result<(), Error> {
        let url = secret::seal(r.url.as_bytes())
            .ok_or_else(|| Error::ToSqlConversionFailure("could not encrypt the link".into()))?;
        self.db.execute(
            "INSERT OR REPLACE INTO downloads(id,url,dir,name,file,status,downloaded,total,
             error,added_at,start_at,sha256,position,speed_limit,note)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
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
                r.speed_limit as i64,
                r.note,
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
             sha256,position,speed_limit,note FROM downloads ORDER BY position, id",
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
                speed_limit: row.get::<_, i64>(13)? as u64,
                note: row.get(14)?,
            }))
        })?;
        Ok(rows
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect())
    }

    /// The user name and password are encrypted together.
    pub fn save_login(&self, login: &Login) -> Result<(), Error> {
        let plain = serde_json::to_vec(&(&login.user, &login.password))
            .map_err(|e| Error::ToSqlConversionFailure(Box::new(e)))?;
        let sealed = secret::seal(&plain)
            .ok_or_else(|| Error::ToSqlConversionFailure("could not encrypt".into()))?;
        self.db.execute(
            "INSERT OR REPLACE INTO logins VALUES (?1,?2)",
            params![login.host, sealed],
        )?;
        Ok(())
    }

    pub fn delete_login(&self, host: &str) -> Result<(), Error> {
        self.db
            .execute("DELETE FROM logins WHERE host=?1", [host])?;
        Ok(())
    }

    pub fn logins(&self) -> Result<Vec<Login>, Error> {
        let mut q = self
            .db
            .prepare("SELECT host, secret FROM logins ORDER BY host")?;
        let rows = q.query_map([], |row| {
            let host: String = row.get(0)?;
            let sealed: Vec<u8> = row.get(1)?;
            let pair: Option<(String, String)> =
                secret::open(&sealed).and_then(|b| serde_json::from_slice(&b).ok());
            Ok(pair.map(|(user, password)| Login {
                host,
                user,
                password,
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
            speed_limit: 50,
            note: Some("scanned".into()),
        };
        {
            let s = Store::open(&path).unwrap();
            s.save(&r).unwrap();
            s.set("n", &7u32).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.load().unwrap(), [r]);
        let login = Login {
            host: "example.com".into(),
            user: "u".into(),
            password: "p".into(),
        };
        s.save_login(&login).unwrap();
        assert!(s.logins().unwrap() == [login]);
        s.delete_login("example.com").unwrap();
        assert!(s.logins().unwrap().is_empty());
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
