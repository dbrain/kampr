use crate::unpack::unpack;
use crate::{Fault, Target};
use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use std::path::PathBuf;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// How many chunks wait for the disk before whoever sends them does.
const BEHIND: usize = 2;

/// What was put in place, and where.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Landed {
    pub path: PathBuf,
    pub files: u64,
    pub bytes: u64,
}

/// A copy being written. Dropped before [`Self::finish`] it leaves nothing behind.
pub struct Landing {
    pieces: mpsc::Sender<Piece>,
    writing: JoinHandle<Result<Landed, Fault>>,
}

enum Piece {
    Chunk(Vec<u8>),
    End,
}

impl Landing {
    /// `target` is what [`crate::target`] resolved. `ledger` is a directory to write the stage down
    /// in for as long as there is one.
    pub fn open(target: Target, ledger: Option<PathBuf>) -> Self {
        let (pieces, rx) = mpsc::channel(BEHIND);
        let from = Pieces {
            rx,
            chunk: Vec::new(),
            at: 0,
            ended: false,
        };
        Self {
            pieces,
            writing: tokio::task::spawn_blocking(move || unpack(from, &target, ledger.as_deref())),
        }
    }

    pub async fn send(&mut self, chunk: Vec<u8>) -> Result<(), Fault> {
        match self.pieces.send(Piece::Chunk(chunk)).await {
            Ok(()) => Ok(()),
            Err(_) => Err(match self.written().await {
                Err(why) => why,
                Ok(_) => Fault::new("more was sent than the copy holds"),
            }),
        }
    }

    pub async fn finish(mut self) -> Result<Landed, Fault> {
        let _ = self.pieces.send(Piece::End).await;
        self.written().await
    }

    async fn written(&mut self) -> Result<Landed, Fault> {
        (&mut self.writing)
            .await
            .unwrap_or_else(|_| Err(Fault::new("the copy broke off while it was being written")))
    }
}

/// The chunks as something to read. A sender that goes away without saying it is done is an error,
/// not an end.
struct Pieces {
    rx: mpsc::Receiver<Piece>,
    chunk: Vec<u8>,
    at: usize,
    ended: bool,
}

impl Read for Pieces {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at == self.chunk.len() && !self.ended {
            match self.rx.blocking_recv() {
                Some(Piece::Chunk(chunk)) => (self.chunk, self.at) = (chunk, 0),
                Some(Piece::End) => self.ended = true,
                None => return Err(Fault::new("the copy stopped part way, so nothing was written").into()),
            }
        }
        let n = out.len().min(self.chunk.len() - self.at);
        out[..n].copy_from_slice(&self.chunk[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}
