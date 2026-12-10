//! docs/31 §5: whether a listening port speaks HTTP, asked once per process holding it, so a port
//! a forward cannot carry (a database, ssh) is not offered as one.

use std::time::Duration;
use tokio::net::TcpStream;

/// A dev server answers `HEAD /` at once, unless it is building its first page: that one is let
/// through as not yet known rather than held up.
const ASK: Duration = Duration::from_secs(2);
const DIAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    Web,
    Other,
    Silent,
    Closed,
}

/// `0x15` opens a TLS alert record, a TLS server's answer to plain text.
fn heard(seen: &[u8], ended: bool) -> Heard {
    match (seen.first(), ended) {
        _ if seen.starts_with(b"HTTP/") => Heard::Web,
        (Some(0x15), _) => Heard::Web,
        (Some(_), _) => Heard::Other,
        (None, true) => Heard::Closed,
        (None, false) => Heard::Silent,
    }
}

/// None when it could not tell. A close with nothing said is a TLS server that took offence or
/// something else that did, so a handshake settles it.
pub async fn web(port: u16) -> Option<bool> {
    let (seen, ended) = super::tls::ask(dial(port).await?, port, ASK).await?;
    match heard(&seen, ended) {
        Heard::Web => Some(true),
        Heard::Other => Some(false),
        Heard::Silent => None,
        Heard::Closed => {
            let stream = dial(port).await?;
            let shook = tokio::time::timeout(ASK, super::tls::wrap(stream)).await;
            Some(matches!(shook, Ok(Ok(_))))
        }
    }
}

async fn dial(port: u16) -> Option<TcpStream> {
    for host in ["127.0.0.1", "::1"] {
        if let Ok(Ok(stream)) = tokio::time::timeout(DIAL, TcpStream::connect((host, port))).await {
            return Some(stream);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn the_first_bytes_back_say_whether_it_was_http() {
        for (seen, ended, want) in [
            (&b"HTTP/1.1 200 OK\r\n"[..], true, Heard::Web),
            (b"HTTP/1.0 400 Bad Request\r\n", false, Heard::Web),
            (b"\x15\x03\x03\x00\x02\x02\x46", true, Heard::Web),
            (b"SSH-2.0-OpenSSH_9.9\r\n", false, Heard::Other),
            (b"-ERR unknown command 'HEAD'\r\n", true, Heard::Other),
            (b"", true, Heard::Closed),
            (b"", false, Heard::Silent),
        ] {
            assert_eq!(
                heard(seen, ended),
                want,
                "{:?} ended {ended}",
                String::from_utf8_lossy(seen)
            );
        }
    }

    /// Answers every connection with `reply` once it has been asked something, then closes.
    async fn answering(reply: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("an address").port();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 512];
                let _ = socket.read(&mut buf).await;
                let _ = socket.write_all(reply).await;
            }
        });
        port
    }

    #[tokio::test]
    async fn a_server_is_asked_and_judged_by_its_answer() {
        let http = answering(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await;
        let redis = answering(b"-ERR unknown command\r\n").await;
        let closes = answering(b"").await;
        let silent = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let quiet = silent.local_addr().expect("an address").port();
        assert_eq!(web(http).await, Some(true));
        assert_eq!(web(redis).await, Some(false));
        assert_eq!(
            web(closes).await,
            Some(false),
            "a close that will not shake hands either"
        );
        assert_eq!(web(quiet).await, None);
    }
}
