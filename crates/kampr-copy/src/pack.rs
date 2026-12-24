use crate::seal::Sealer;
use crate::walk::{Item, special, walk};
use crate::{CHUNK, Fault};
use rustix::fs::{Mode, OFlags};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use tar::{Builder, EntryType, Header};
use tokio::sync::mpsc;

/// How many chunks are read ahead of whoever takes them.
const AHEAD: usize = 2;

/// The name everything in a copy travels under: the file itself, or the directory at its top. What
/// it is called where it lands is the receiving machine's to say.
pub(crate) const ROOT: &str = "root";

/// `path`, which [`crate::source`] has resolved, as a sealed tar read only as fast as it is taken.
/// The last item is an error if any of it could not be read, and the seal is then missing.
pub fn pack(path: &Path, dir: bool) -> mpsc::Receiver<Result<Vec<u8>, Fault>> {
    let (tx, rx) = mpsc::channel(AHEAD);
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let chunks = Chunks {
            tx: tx.clone(),
            buf: Vec::with_capacity(CHUNK),
        };
        if let Err(e) = build(&path, dir, chunks) {
            let _ = tx.blocking_send(Err(e));
        }
    });
    rx
}

fn build(path: &Path, dir: bool, chunks: Chunks) -> Result<(), Fault> {
    let mut tar = Builder::new(Sealer::new(chunks));
    let root = Path::new(ROOT);
    match dir {
        false => add_file(&mut tar, path, root)?,
        true => {
            let meta = std::fs::symlink_metadata(path).map_err(|e| Fault::of(&e, "read", path))?;
            add_dir(&mut tar, &meta, path, root)?;
            walk(path, &mut |below, full, item| {
                let name = root.join(below);
                match item {
                    Item::Dir(meta) => add_dir(&mut tar, &meta, full, &name),
                    Item::File(_) => add_file(&mut tar, full, &name),
                    Item::Link(to) => {
                        let mut header = header(EntryType::Symlink, 0, 0o777);
                        tar.append_link(&mut header, &name, &to)
                            .map_err(|e| Fault::of(&e, "read", full))
                    }
                    Item::LeftOut(_) => Ok(()),
                }
            })?;
        }
    }
    let sealed = tar.into_inner().and_then(Sealer::finish);
    sealed.map(drop).map_err(|e| Fault::of(&e, "read", path))
}

fn header(kind: EntryType, size: u64, mode: u32) -> Header {
    let mut header = Header::new_gnu();
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(mode & 0o777);
    header
}

fn add_dir<W: Write>(tar: &mut Builder<W>, meta: &Metadata, full: &Path, name: &Path) -> Result<(), Fault> {
    tar.append_data(
        &mut header(EntryType::Directory, 0, meta.mode()),
        name,
        io::empty(),
    )
    .map_err(|e| Fault::of(&e, "read", full))
}

fn add_file<W: Write>(tar: &mut Builder<W>, full: &Path, name: &Path) -> Result<(), Fault> {
    let blamed = |e: io::Error| Fault::of(&e, "read", full);
    let (mut file, meta) = open(full)?;
    let len = meta.len();
    // What `/proc` serves says it is empty and is not, and an empty copy of it would be a lie.
    if len == 0 && file.read(&mut [0]).map_err(blamed)? > 0 {
        return Err(Fault::new(format!(
            "{} does not say how long it is, so it cannot be copied: write what it holds to a file first",
            full.display()
        )));
    }
    let whole = Whole { file, left: len };
    tar.append_data(&mut header(EntryType::Regular, len, meta.mode()), name, whole)
        .map_err(blamed)
}

/// Opened without waiting, because a named pipe put where a file was a moment ago holds an ordinary
/// open until somebody writes to it.
pub(crate) fn open(path: &Path) -> Result<(File, Metadata), Fault> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let blamed = |e: io::Error| Fault::of(&e, "read", path);
    let file = File::from(rustix::fs::open(path, flags, Mode::empty()).map_err(|e| blamed(e.into()))?);
    let meta = file.metadata().map_err(blamed)?;
    match meta.is_file() {
        true => Ok((file, meta)),
        false => Err(not_a_file(path, special(&meta.file_type()))),
    }
}

pub(crate) fn not_a_file(path: &Path, what: &str) -> Fault {
    Fault::new(format!(
        "{} is {what}: only files and directories can be copied",
        path.display()
    ))
}

/// The length a file had when it was opened: one still being appended to is taken as it stood, and
/// one that lost its end is an error rather than padding.
struct Whole {
    file: File,
    left: u64,
}

impl Read for Whole {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 || out.is_empty() {
            return Ok(0);
        }
        let most = out.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        match self.file.read(&mut out[..most])? {
            0 => Err(io::Error::other("it got shorter while it was being read")),
            n => {
                self.left -= n as u64;
                Ok(n)
            }
        }
    }
}

struct Chunks {
    tx: mpsc::Sender<Result<Vec<u8>, Fault>>,
    buf: Vec<u8>,
}

impl Chunks {
    fn send(&mut self) -> io::Result<()> {
        let chunk = std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK));
        self.tx
            .blocking_send(Ok(chunk))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

impl Write for Chunks {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = data.len().min(CHUNK - self.buf.len());
        self.buf.extend_from_slice(&data[..n]);
        if self.buf.len() == CHUNK {
            self.send()?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.buf.is_empty() {
            true => Ok(()),
            false => self.send(),
        }
    }
}
