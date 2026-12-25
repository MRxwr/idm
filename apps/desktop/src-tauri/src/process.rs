//! Starting the other halves of the app.
use std::process::{Command, Stdio};

/// Runs this program again, detached from the current process.
pub fn spawn(args: &[&str]) -> std::io::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        const DETACHED: u32 = 0x0000_0008;
        // Without breaking away, a browser would close the app along with its host.
        command.creation_flags(BREAKAWAY_FROM_JOB | DETACHED);
        if command.spawn().is_ok() {
            return Ok(());
        }
        // Some launchers forbid breaking away.
        command.creation_flags(DETACHED);
    }
    command.spawn().map(drop)
}
