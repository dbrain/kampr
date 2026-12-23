use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A proxy that refuses any request without the gate header, as the Caddy `kampr gate` prints does.
pub struct Bouncer {
    pub origin: String,
    pub turned_away: Arc<AtomicUsize>,
}

impl Bouncer {
    pub async fn in_front_of(origin: &str, secret: &str) -> Self {
        let target = origin
            .strip_prefix("http://")
            .expect("an http origin")
            .to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let turned_away = Arc::new(AtomicUsize::new(0));
        let wanted = format!("x-kampr-gate: {secret}\r\n");
        tokio::spawn({
            let turned_away = turned_away.clone();
            async move {
                while let Ok((mut client, _)) = listener.accept().await {
                    let mut head = Vec::new();
                    let mut byte = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") && client.read(&mut byte).await.is_ok_and(|n| n == 1) {
                        head.push(byte[0]);
                    }
                    if !String::from_utf8_lossy(&head)
                        .to_ascii_lowercase()
                        .contains(&wanted)
                    {
                        turned_away.fetch_add(1, Ordering::SeqCst);
                        let _ = client
                            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n")
                            .await;
                        continue;
                    }
                    let Ok(mut server) = tokio::net::TcpStream::connect(&target).await else {
                        continue;
                    };
                    tokio::spawn(async move {
                        if server.write_all(&head).await.is_ok() {
                            let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                        }
                    });
                }
            }
        });
        Self {
            origin: format!("http://127.0.0.1:{port}"),
            turned_away,
        }
    }
}
