//! Work on a finished file: mark it as from the internet, scan it, unpack it.
//! Nothing here ever runs a downloaded file.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 20 << 30;

/// Tells Windows the file came from the internet, so SmartScreen and Office stay careful.
/// Browsers do this for their downloads; taking them over must not lose it.
pub fn mark_from_internet(path: &Path) {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        // Fails harmlessly on drives without streams (FAT, exFAT).
        let _ = fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(windows))]
    let _ = path;
}

#[derive(Debug, PartialEq)]
pub enum Scan {
    Clean,
    Threat,
    Unavailable,
}

/// MpCmdRun exits with 0 for no threat (or a removed one) and 2 for a remaining threat.
fn verdict(code: Option<i32>, file_still_there: bool) -> Scan {
    match code {
        _ if !file_still_there => Scan::Threat,
        Some(0) => Scan::Clean,
        Some(2) => Scan::Threat,
        _ => Scan::Unavailable,
    }
}

#[cfg(windows)]
pub fn scan(path: &Path) -> Scan {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let Some(programs) = std::env::var_os("ProgramFiles") else {
        return Scan::Unavailable;
    };
    let exe = Path::new(&programs).join(r"Windows Defender\MpCmdRun.exe");
    // A fixed program; the path is passed as one argument, never through a shell.
    let status = std::process::Command::new(exe)
        .args(["-Scan", "-ScanType", "3", "-File"])
        .arg(path)
        .creation_flags(NO_WINDOW)
        .status();
    match status {
        Ok(s) => verdict(s.code(), path.exists()),
        Err(_) => Scan::Unavailable,
    }
}

#[cfg(not(windows))]
pub fn scan(path: &Path) -> Scan {
    verdict(None, path.exists())
}

/// A new folder next to the archive, never an existing one.
fn new_folder(archive: &Path) -> io::Result<PathBuf> {
    let parent = archive.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let stem = archive
        .file_stem()
        .map(|s| dm_common::filename::sanitize(&s.to_string_lossy()))
        .ok_or(io::ErrorKind::InvalidInput)?;
    for n in 0..1000 {
        let dir = parent.join(dm_common::filename::numbered(&stem, n));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Unpacks a ZIP. On any problem the new folder is removed and the archive is left alone.
pub fn unzip(archive: &Path) -> Result<PathBuf, String> {
    let file = File::open(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| "not a readable ZIP".to_string())?;
    if zip.len() > MAX_FILES {
        return Err("too many files in the ZIP".into());
    }
    let dir = new_folder(archive).map_err(|e| e.to_string())?;
    let result = extract(&mut zip, &dir);
    if result.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    result.map(|()| dir)
}

fn extract(zip: &mut zip::ZipArchive<File>, dir: &Path) -> Result<(), String> {
    let mut left = MAX_BYTES.min(fs4::available_space(dir).map_err(|e| e.to_string())?);
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|_| "damaged or password-protected ZIP".to_string())?;
        // Links could point outside the folder.
        if entry.is_symlink() {
            continue;
        }
        // Rejects absolute paths and `..`; each part is then made a safe Windows name.
        let inside = entry
            .enclosed_name()
            .ok_or_else(|| "unsafe path in the ZIP".to_string())?;
        let mut target = dir.to_path_buf();
        for part in inside.components() {
            if let std::path::Component::Normal(p) = part {
                target.push(dm_common::filename::sanitize(&p.to_string_lossy()));
            }
        }
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| e.to_string())?;
        // Count real bytes: sizes written in the archive can lie.
        let written =
            io::copy(&mut (&mut entry).take(left + 1), &mut out).map_err(|e| e.to_string())?;
        if written > left {
            return Err("the ZIP unpacks to more than the space allowed".into());
        }
        left -= written;
        drop(out);
        mark_from_internet(&target);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn archive(tag: &str, names: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dm-zip-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pack.zip");
        let mut w = zip::ZipWriter::new(File::create(&path).unwrap());
        for n in names {
            w.start_file(*n, SimpleFileOptions::default()).unwrap();
            w.write_all(b"data").unwrap();
        }
        w.finish().unwrap();
        path
    }

    #[test]
    fn unpacks_into_a_new_folder() {
        let a = archive("ok", &["a.txt", "sub/b.txt"]);
        let first = unzip(&a).unwrap();
        assert_eq!(fs::read(first.join("sub/b.txt")).unwrap(), b"data");
        assert_ne!(unzip(&a).unwrap(), first);
    }

    #[test]
    fn refuses_paths_that_escape() {
        let a = archive("bad", &["ok.txt", "../evil.txt"]);
        assert!(unzip(&a).is_err());
        let parent = a.parent().unwrap();
        assert!(!parent.join("evil.txt").exists());
        assert!(!parent.join("pack").exists(), "partial output is removed");
    }

    #[test]
    fn scan_results_are_not_assumed_clean() {
        assert_eq!(verdict(Some(0), true), Scan::Clean);
        assert_eq!(verdict(Some(2), true), Scan::Threat);
        assert_eq!(verdict(Some(0), false), Scan::Threat);
        assert_eq!(verdict(Some(5), true), Scan::Unavailable);
        assert_eq!(verdict(None, true), Scan::Unavailable);
    }

    #[cfg(windows)]
    #[test]
    fn marks_and_scans_a_real_file() {
        let a = archive("win", &["a.txt"]);
        let dir = unzip(&a).unwrap();
        let mut stream = dir.join("a.txt").into_os_string();
        stream.push(":Zone.Identifier");
        assert!(fs::read_to_string(stream).unwrap().contains("ZoneId=3"));
        assert_eq!(scan(&a), Scan::Clean);
    }
}
