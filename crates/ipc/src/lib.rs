//! Messages between the browser extension, the native messaging host and the app.
//! Everything received is untrusted. The protocol can only add downloads and ping: it has
//! no way to run commands, choose paths or read files.
pub mod transport;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Chrome's own limit for messages to a host.
pub const MAX_MESSAGE: usize = 1 << 20;
const MAX_URL: usize = 8192;
const MAX_LINKS: usize = 500;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Message {
    Ping {},
    #[serde(rename_all = "camelCase")]
    Add {
        url: String,
        file_name: Option<String>,
        cookie: Option<String>,
        referer: Option<String>,
        user_agent: Option<String>,
    },
    AddMany {
        urls: Vec<String>,
    },
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Reply {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Reply {
    pub fn ok() -> Reply {
        Reply {
            ok: true,
            error: None,
        }
    }
    pub fn err(e: impl Into<String>) -> Reply {
        Reply {
            ok: false,
            error: Some(e.into()),
        }
    }
}

fn web_url(u: &str) -> bool {
    u.len() <= MAX_URL && url::Url::parse(u).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

pub fn parse(bytes: &[u8]) -> Result<Message, &'static str> {
    let m: Message = serde_json::from_slice(bytes).map_err(|_| "invalid message")?;
    match &m {
        Message::Ping {} => {}
        Message::Add {
            url,
            file_name,
            cookie,
            referer,
            user_agent,
        } => {
            if !web_url(url) {
                return Err("only http and https links are supported");
            }
            let too_long = |v: &Option<String>, max| v.as_ref().is_some_and(|v| v.len() > max);
            let unsafe_header = |v: &Option<String>| {
                v.as_ref()
                    .is_some_and(|v| v.chars().any(|c| c.is_control()))
            };
            if too_long(file_name, 1024)
                || too_long(cookie, 65536)
                || too_long(referer, MAX_URL)
                || too_long(user_agent, 1024)
                || [cookie, referer, user_agent].into_iter().any(unsafe_header)
            {
                return Err("invalid message");
            }
        }
        Message::AddMany { urls } => {
            if urls.is_empty() || urls.len() > MAX_LINKS || !urls.iter().all(|u| web_url(u)) {
                return Err("invalid link list");
            }
        }
    }
    Ok(m)
}

/// Native messaging framing: a 4-byte native-endian length, then JSON. `None` at end of input.
pub async fn read_frame(r: &mut (impl AsyncRead + Unpin)) -> std::io::Result<Option<Vec<u8>>> {
    read_frame_up_to(r, MAX_MESSAGE).await
}

pub(crate) async fn read_frame_up_to(
    r: &mut (impl AsyncRead + Unpin),
    max: usize,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut len = [0; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_ne_bytes(len) as usize;
    if len > max {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).await?;
    Ok(Some(body))
}

pub async fn write_frame(w: &mut (impl AsyncWrite + Unpin), body: &[u8]) -> std::io::Result<()> {
    write_frame_up_to(w, body, MAX_MESSAGE).await
}

pub(crate) async fn write_frame_up_to(
    w: &mut (impl AsyncWrite + Unpin),
    body: &[u8],
    max: usize,
) -> std::io::Result<()> {
    if body.len() > max {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    w.write_all(&(body.len() as u32).to_ne_bytes()).await?;
    w.write_all(body).await?;
    w.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_well_formed_messages() {
        assert_eq!(parse(br#"{"type":"ping"}"#), Ok(Message::Ping {}));
        assert!(parse(br#"{"type":"add","url":"https://x/a","userAgent":"UA"}"#).is_ok());
        for bad in [
            &br#"{"type":"run","cmd":"calc"}"#[..],
            br#"{"type":"add","url":"file:///c:/x"}"#,
            br#"{"type":"add","url":"https://x/a","dir":"C:\\"}"#,
            br#"{"type":"add","url":"https://x/a","cookie":"a\r\nHost: evil"}"#,
            br#"{"type":"addMany","urls":[]}"#,
            b"junk",
        ] {
            assert!(parse(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[tokio::test]
    async fn framing_round_trip_and_size_limit() {
        let (mut a, mut b) = tokio::io::duplex(64);
        write_frame(&mut a, b"hi").await.unwrap();
        assert_eq!(read_frame(&mut b).await.unwrap().unwrap(), b"hi");
        a.write_all(&u32::MAX.to_ne_bytes()).await.unwrap();
        assert!(read_frame(&mut b).await.is_err());
        drop(a);
        assert_eq!(read_frame(&mut b).await.unwrap(), None);
    }
}
