//! Local transport for one request and one reply, limited to the current user.
//! Windows: a named pipe. Its default access rules let only the owner (and administrators)
//! write to it, remote clients are rejected, and the client checks that the server is this
//! same program, so another account cannot pose as the app to collect cookies.
use crate::{parse, read_frame, write_frame, Reply};
use std::future::Future;
use std::io;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

const TIMEOUT: Duration = Duration::from_secs(30);

async fn answer<S, H, F>(mut stream: S, handle: H)
where
    S: AsyncRead + AsyncWrite + Unpin,
    H: Fn(crate::Message) -> F,
    F: Future<Output = Reply>,
{
    let work = async {
        let Some(body) = read_frame(&mut stream).await? else {
            return Ok(());
        };
        let reply = match parse(&body) {
            Ok(m) => handle(m).await,
            Err(e) => Reply::err(e),
        };
        write_frame(&mut stream, &serde_json::to_vec(&reply)?).await?;
        // Wait for the client to close, so the reply is not lost with the pipe.
        let _ = read_frame(&mut stream).await;
        Ok::<_, io::Error>(())
    };
    let _ = tokio::time::timeout(TIMEOUT, work).await;
}

async fn exchange(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    body: &[u8],
) -> io::Result<Vec<u8>> {
    let work = async {
        write_frame(&mut stream, body).await?;
        read_frame(&mut stream)
            .await?
            .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
    };
    tokio::time::timeout(TIMEOUT, work)
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    pub fn endpoint(app: &str) -> String {
        let user: String = std::env::var("USERNAME")
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect();
        format!(r"\\.\pipe\{app}.{user}")
    }

    pub async fn serve<H, F>(name: &str, handle: H) -> io::Result<()>
    where
        H: Fn(crate::Message) -> F + Clone + Send + Sync + 'static,
        F: Future<Output = Reply> + Send,
    {
        let mut options = ServerOptions::new();
        options.reject_remote_clients(true);
        // Fails if someone else already owns the name.
        let mut server = options.first_pipe_instance(true).create(name)?;
        options.first_pipe_instance(false);
        loop {
            server.connect().await?;
            let connected = std::mem::replace(&mut server, options.create(name)?);
            let handle = handle.clone();
            tokio::spawn(async move { answer(connected, handle).await });
        }
    }

    fn server_is_this_program(handle: std::os::windows::io::RawHandle) -> bool {
        let mut pid = 0;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: the pipe handle is open for the duration of the call; the buffer and its
        // length match; the process handle is closed once.
        unsafe {
            if GetNamedPipeServerProcessId(handle.cast(), &mut pid) == 0 {
                return false;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return false;
            }
            let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(process);
            if ok == 0 {
                return false;
            }
        }
        let server = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
        std::env::current_exe().is_ok_and(|me| me.to_string_lossy().to_lowercase() == server)
    }

    pub async fn request(name: &str, body: &[u8]) -> io::Result<Vec<u8>> {
        let client = ClientOptions::new().open(name)?;
        if !server_is_this_program(client.as_raw_handle()) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        exchange(client, body).await
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::{UnixListener, UnixStream};

    pub fn endpoint(app: &str) -> String {
        let dir = std::env::var("XDG_RUNTIME_DIR")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".into());
        format!("{dir}/.{app}.sock")
    }

    pub async fn serve<H, F>(path: &str, handle: H) -> io::Result<()>
    where
        H: Fn(crate::Message) -> F + Clone + Send + Sync + 'static,
        F: Future<Output = Reply> + Send,
    {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        loop {
            let (stream, _) = listener.accept().await?;
            let handle = handle.clone();
            tokio::spawn(async move { answer(stream, handle).await });
        }
    }

    pub async fn request(path: &str, body: &[u8]) -> io::Result<Vec<u8>> {
        exchange(UnixStream::connect(path).await?, body).await
    }
}

pub use imp::{endpoint, request, serve};

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn request_and_reply() {
        let name = endpoint(&format!("dm-ipc-test-{}", std::process::id()));
        let server = name.clone();
        tokio::spawn(async move {
            serve(&server, |_| async { Reply::ok() }).await.unwrap();
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let reply = request(&name, br#"{"type":"ping"}"#).await.unwrap();
        assert_eq!(reply, br#"{"ok":true}"#);
        let reply = request(&name, br#"{"type":"shell"}"#).await.unwrap();
        assert!(String::from_utf8(reply)
            .unwrap()
            .contains("invalid message"));
    }
}
