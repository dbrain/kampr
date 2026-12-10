//! One forwarded TCP stream carried as `fwd.*` frames (docs/31 §4), the same at every hop: the
//! hub pumps a hyper connection's bytes, a node in between pumps another link's, and the owning
//! node pumps its socket to `localhost`.

use crate::peers::ATT_CHUNK_BYTES;
use base64::Engine;
use serde_json::{Value, json};
use std::future::Future;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

pub const FWD_WINDOW: u32 = 4;

/// Streams a peer carries towards one hub at once; past it `fwd.open` is refused as `busy`. The
/// hub queues its own requests to [`FWD_HUB_STREAMS`], below this, so a page loading hundreds of
/// modules waits rather than fails.
pub const FWD_STREAMS: usize = 64;
pub const FWD_HUB_STREAMS: usize = 32;

#[derive(Debug, PartialEq, Eq)]
pub enum Fwd {
    Data(Vec<u8>),
    More(u32),
    End,
    Stop,
}

impl Fwd {
    pub fn parse(message: &Value) -> Option<Self> {
        Some(match message["t"].as_str()? {
            "fwd.data" => Self::Data(
                base64::engine::general_purpose::STANDARD
                    .decode(message["b64"].as_str()?)
                    .ok()?,
            ),
            "fwd.more" => Self::More(message["n"].as_u64().unwrap_or(1).min(u64::from(FWD_WINDOW)) as u32),
            "fwd.end" => Self::End,
            _ => Self::Stop,
        })
    }
}

/// Where one side's frames go. Data takes the lane every terminal frame overtakes.
pub trait Lane: Send + Sync + 'static {
    fn control(&self, frame: Value) -> bool;
    fn data(&self, frame: Value) -> impl Future<Output = bool> + Send;
}

/// Runs until both directions have ended or either side stops. `events` is everything the far end
/// sends for this stream; `credit` is what it granted on open.
pub async fn pump<S, L>(stream: S, rid: u64, mut events: mpsc::Receiver<Fwd>, lane: L, credit: u32)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
    L: Lane,
{
    let lane = std::sync::Arc::new(lane);
    let (mut reading, mut writing) = tokio::io::split(stream);
    let (grant, mut granted) = mpsc::unbounded_channel::<u32>();
    let reader = {
        let lane = lane.clone();
        tokio::spawn(async move {
            let mut credit = credit;
            let mut buf = vec![0u8; ATT_CHUNK_BYTES];
            loop {
                while credit == 0 {
                    match granted.recv().await {
                        Some(n) => credit += n,
                        None => return false,
                    }
                }
                match reading.read(&mut buf).await {
                    // On the data lane, behind the last chunk: the control lane overtakes it.
                    Ok(0) | Err(_) => return lane.data(json!({ "t": "fwd.end", "rid": rid })).await,
                    Ok(n) => {
                        let b64 = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                        if !lane
                            .data(json!({ "t": "fwd.data", "rid": rid, "b64": b64 }))
                            .await
                        {
                            return false;
                        }
                        credit -= 1;
                    }
                }
            }
        })
    };
    let mut reader = AbortOnDrop(reader);
    let mut read_done = false;
    let mut write_done = false;
    while !(read_done && write_done) {
        tokio::select! {
            ended = &mut reader.0, if !read_done => {
                if !matches!(ended, Ok(true)) {
                    break;
                }
                read_done = true;
            }
            event = events.recv() => match event {
                Some(Fwd::Data(data)) if !write_done => {
                    if writing.write_all(&data).await.is_err() {
                        break;
                    }
                    lane.control(json!({ "t": "fwd.more", "rid": rid, "n": 1 }));
                }
                Some(Fwd::More(n)) => {
                    let _ = grant.send(n);
                }
                Some(Fwd::End) => {
                    let _ = writing.shutdown().await;
                    write_done = true;
                }
                Some(Fwd::Data(_)) | Some(Fwd::Stop) | None => {
                    return;
                }
            }
        }
    }
    if !(read_done && write_done) {
        lane.control(json!({ "t": "fwd.stop", "rid": rid }));
    }
}

struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Hands each side's frames to the other's event queue, as the link would.
    struct Wire {
        to: mpsc::Sender<Fwd>,
        seen: std::sync::Arc<Mutex<Vec<String>>>,
    }

    impl Lane for Wire {
        fn control(&self, frame: Value) -> bool {
            self.seen
                .lock()
                .unwrap()
                .push(frame["t"].as_str().unwrap_or_default().to_string());
            self.to.try_send(Fwd::parse(&frame).expect("a fwd frame")).is_ok()
        }

        async fn data(&self, frame: Value) -> bool {
            self.seen.lock().unwrap().push("fwd.data".into());
            self.to
                .send(Fwd::parse(&frame).expect("a fwd frame"))
                .await
                .is_ok()
        }
    }

    #[tokio::test]
    async fn bytes_cross_both_ways_under_the_window_and_both_ends_close() {
        let (a_tx, a_rx) = mpsc::channel(FWD_WINDOW as usize + 8);
        let (b_tx, b_rx) = mpsc::channel(FWD_WINDOW as usize + 8);
        let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
        let (near, mut here) = tokio::io::duplex(1024);
        let (far, mut there) = tokio::io::duplex(1024);
        let one = tokio::spawn(pump(
            near,
            1,
            a_rx,
            Wire {
                to: b_tx,
                seen: seen.clone(),
            },
            FWD_WINDOW,
        ));
        let two = tokio::spawn(pump(
            far,
            1,
            b_rx,
            Wire {
                to: a_tx,
                seen: seen.clone(),
            },
            FWD_WINDOW,
        ));
        let big: Vec<u8> = (0..ATT_CHUNK_BYTES * 9 + 5).map(|i| (i % 251) as u8).collect();
        let sent = big.clone();
        let writer = tokio::spawn(async move {
            here.write_all(&sent).await.unwrap();
            here.shutdown().await.unwrap();
            let mut back = Vec::new();
            here.read_to_end(&mut back).await.unwrap();
            back
        });
        let mut got = Vec::new();
        there.read_to_end(&mut got).await.unwrap();
        assert!(got == big, "{} of {} bytes", got.len(), big.len());
        there.write_all(b"pong").await.unwrap();
        there.shutdown().await.unwrap();
        assert_eq!(writer.await.unwrap(), b"pong");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            one.await.unwrap();
            two.await.unwrap();
        })
        .await
        .expect("both pumps end once both directions have");
        assert!(
            !seen.lock().unwrap().iter().any(|t| t == "fwd.stop"),
            "a clean close is no abort"
        );
    }

    #[tokio::test]
    async fn a_far_end_that_stops_ends_the_stream() {
        let (tx, rx) = mpsc::channel(8);
        let (lane_tx, _lane_rx) = mpsc::channel(64);
        let (near, mut here) = tokio::io::duplex(1024);
        let pumping = tokio::spawn(pump(
            near,
            7,
            rx,
            Wire {
                to: lane_tx,
                seen: Default::default(),
            },
            1,
        ));
        tx.send(Fwd::Stop).await.unwrap();
        pumping.await.unwrap();
        let mut rest = Vec::new();
        assert_eq!(here.read_to_end(&mut rest).await.unwrap(), 0);
    }

    #[test]
    fn a_grant_past_the_window_is_the_window() {
        assert_eq!(
            Fwd::parse(&json!({ "t": "fwd.more", "n": 1000 })),
            Some(Fwd::More(FWD_WINDOW))
        );
        assert_eq!(Fwd::parse(&json!({ "t": "fwd.data", "b64": "!!" })), None);
    }
}
