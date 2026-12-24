use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD};

use crate::adapter::Registry;
use crate::error::JournalError;
use crate::model::Attachment;
use crate::root::TranscriptRoot;

pub const IMAGE: &str = "image";

/// Anything a client should offer as a download rather than try to render.
pub const FILE: &str = "file";

/// An answer the node composed itself — a diff, a listing, a commit — whose type is the node's
/// own word rather than anything read off a file.
pub const TEXT: &str = "text";

/// The largest body this node will hand back for one attachment.
///
/// The biggest single attachment measured on a real machine is a Codex `view_image` output of
/// **3 034 194 base64 characters — 2.22 MB decoded** (probe #247), inside a rollout of 88.7 MB.
/// 8 MiB is between three and four times that, so nothing measured is refused, and it is the
/// bound that matters: the length is read off the record's own base64 and checked *before*
/// anything is allocated, so a record claiming a gigabyte costs a comparison rather than a
/// gigabyte.
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// How much of the transcript one fetch will read looking for the end of its record. The largest
/// record measured is the 3 034 411-byte one above, and this is the ceiling the node already
/// applies to the largest thing it will read off any socket (`MAX_MESH_MESSAGE_BYTES`).
///
/// `FileJournal::take_lines` holds the same record to the same ceiling on the way in: one no fetch
/// could reach the end of is not a record worth buffering whole.
pub(crate) const MAX_RECORD_BYTES: u64 = 16 * 1024 * 1024;

/// Which transcript a parser is reading, so the ids it mints can be resolved again. The path is
/// relative to the adapter's root wherever it can be, so an id survives a root that moves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub agent: String,
    pub path: String,
}

impl Origin {
    pub fn new(agent: &str, root: &TranscriptRoot, path: &Path) -> Self {
        let relative = path.strip_prefix(root.path()).unwrap_or(path);
        Self {
            agent: agent.to_string(),
            path: relative.to_string_lossy().into_owned(),
        }
    }

    pub fn locate(&self, offset: u64, index: u32, bytes: u64) -> Locator {
        Locator {
            agent: self.agent.clone(),
            path: self.path.clone(),
            offset,
            index,
            bytes,
        }
    }
}

/// Where an attachment is, rather than what it is: the transcript, the byte the record starts at,
/// and which attachment of that record it is. The transcript on disk is already the store, so
/// nothing is copied and nothing has to be invalidated — an id simply stops resolving when the
/// record it names is no longer there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locator {
    pub agent: String,
    pub path: String,
    pub offset: u64,
    pub index: u32,
    /// What the header said the body was. A transcript is a file that grows, and an offset into
    /// one that has been rewritten under it points at a record that is no longer the record the
    /// id was minted from — so the size is carried and checked, and a mismatch is a refusal
    /// rather than somebody else's picture arriving under this marker.
    pub bytes: u64,
}

/// Not a path separator, not legal in a JSON string, and not something a filename can hold.
const SEP: char = '\u{1f}';

impl Locator {
    pub fn encode(&self) -> String {
        let Self {
            agent,
            path,
            offset,
            index,
            bytes,
        } = self;
        URL_SAFE_NO_PAD.encode(format!("{agent}{SEP}{path}{SEP}{offset}{SEP}{index}{SEP}{bytes}"))
    }

    pub fn decode(id: &str) -> Result<Self, JournalError> {
        match Source::decode(id)? {
            Source::Record(locator) => Ok(locator),
            _ => Err(refuse()),
        }
    }
}

/// The tag a file id carries in the first field. A record id is five fields and has been since the
/// first build that minted one, so arity is what separates a record from everything else and an
/// installed client's id keeps decoding to exactly what it decoded to before. Within the
/// two-field form the tag is what separates the kinds, so a new one costs nothing.
const FILE_TAG: &str = "file";

/// The same path, asked about rather than read: what `git` says has changed in it since HEAD.
const DIFF_TAG: &str = "diff";

/// A file the **node itself** wrote, out of a paste a client sent it.
///
/// The third two-field form, and the only one of them that is not gated as typing is. A `file` id
/// names any path on the machine and nothing minted it, which is why it is answered only for a
/// device that may type; this one can only ever name a file directly inside the node's own pastes
/// directory, put there minutes ago by a client, and the node checks that before it reads a byte.
/// Looking at a screenshot somebody pasted into an agent session is reading — the same argument
/// that lets a read-only device fetch a record's attachment.
const PASTE_TAG: &str = "paste";

const STAGED_TAG: &str = "staged";
const UNSTAGED_TAG: &str = "unstaged";
const ZIP_TAG: &str = "zip";
const COPY_TAG: &str = "copy";
const LS_TAG: &str = "ls";
const REPO_TAG: &str = "repo";
const SHOW_TAG: &str = "show";
const COMMIT_TAG: &str = "commit";
const BRANCH_TAG: &str = "branch";
const FIND_TAG: &str = "find";
const NAMES_TAG: &str = "names";
const GRAPHIC_TAG: &str = "img";
const ORIGINAL_TAG: &str = "imgsrc";

/// A plain path on the node's filesystem, with no transcript behind it and no working directory
/// to resolve against.
///
/// This is the form a **client** builds: it saw a path in a tool call and wants the bytes, and
/// nothing minted an id for it. Which is why the node gates it on a device that may send input —
/// a device that can type into a terminal can already `cat` the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRef {
    pub path: PathBuf,
}

impl FileRef {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn encode(&self) -> String {
        self.encode_as(FILE_TAG)
    }

    pub fn encode_as(&self, tag: &str) -> String {
        URL_SAFE_NO_PAD.encode(format!("{tag}{SEP}{}", self.path.display()))
    }

    pub fn header(&self) -> Attachment {
        let mime = image_mime(&self.path);
        Attachment {
            id: self.encode(),
            kind: if mime.is_some() { IMAGE } else { FILE }.to_string(),
            mime: mime.map(str::to_string),
            bytes: None,
            name: self.path.file_name().map(|n| n.to_string_lossy().into_owned()),
        }
    }

    /// The path with `~` expanded, refused unless it is then absolute. Nothing on disk is looked at.
    pub fn absolute(&self, home: &Path) -> Result<PathBuf, JournalError> {
        let path = self.against(home);
        match path.is_absolute() {
            true => Ok(path),
            false => Err(refuse()),
        }
    }

    /// The path this id names, resolved against `home` and proved to be an absolute regular file
    /// — the same checks [`Self::fetch`] makes before it reads a byte, without reading one.
    pub fn resolve(&self, home: &Path) -> Result<PathBuf, JournalError> {
        let path = self.against(home);
        if !path.is_absolute() {
            return Err(refuse());
        }
        if !std::fs::metadata(&path).map_err(|_| refuse())?.is_file() {
            return Err(refuse());
        }
        Ok(path)
    }

    /// The path with a **leading** `~/` resolved against `home`, and nothing else touched.
    ///
    /// `~user/x` is deliberately not expanded: guessing at another account's home would hand over
    /// a different user's files under a gate that reasoned about this one, so it falls through as
    /// a relative path and is refused. A `~` anywhere but the front is an ordinary character in a
    /// filename and stays one.
    ///
    /// The separators after `~` belong to the prefix rather than starting a new root — `Path::join`
    /// with an absolute argument *replaces*, so without the trim `~//etc/hosts` would resolve to
    /// `/etc/hosts` rather than to one inside the home.
    fn against(&self, home: &Path) -> PathBuf {
        let Some(text) = self.path.to_str() else {
            return self.path.clone();
        };
        let Some(rest) = text.strip_prefix("~/") else {
            // A bare `~` is the home itself. `join("")` would leave a trailing separator, and a
            // path that ends in one cannot name a regular file.
            return match text {
                "~" => home.to_path_buf(),
                _ => self.path.clone(),
            };
        };
        home.join(rest.trim_start_matches('/'))
    }

    /// The regular file this id names, opened, with the length of the handle that was opened.
    ///
    /// **`stat` before `open`**: opening a fifo with no writer on the other end blocks for ever,
    /// and a path naming one has to be refused rather than waited on. The handle is stat'd again
    /// afterwards, so the size a caller relies on is the size of the file that was actually
    /// opened.
    pub fn open(&self, home: &Path) -> Result<(PathBuf, std::fs::File, u64), JournalError> {
        let path = self.resolve(home)?;
        let file = std::fs::File::open(&path).map_err(|_| refuse())?;
        let stat = file.metadata().map_err(|_| refuse())?;
        if !stat.is_file() {
            return Err(refuse());
        }
        Ok((path, file, stat.len()))
    }

    /// The bytes at that path, or the same refusal everything else here gives.
    ///
    /// `home` is the node's own — `Config::journal_home()`, which is the operator's home rather
    /// than the process's whenever the two differ. An empty one expands `~/x` to the relative `x`
    /// and the check below refuses it, which is the honest answer on a machine with no `$HOME`.
    pub fn fetch(&self, home: &Path) -> Result<Fetched, JournalError> {
        let (path, mut file, len) = self.open(home)?;
        if len > MAX_BYTES {
            return Err(JournalError::TooLarge(len));
        }
        let mut data = Vec::with_capacity(len.min(MAX_BYTES) as usize);
        (&mut file)
            .take(MAX_BYTES + 1)
            .read_to_end(&mut data)
            .map_err(|_| refuse())?;
        // A file that grew between the two reads is refused rather than truncated: a body short of
        // what it claims is the shape of a wrong answer that looks right.
        if data.len() as u64 > MAX_BYTES {
            return Err(JournalError::TooLarge(data.len() as u64));
        }
        if data.is_empty() {
            return Err(refuse());
        }
        let mime = image_mime(&path);
        Ok(Fetched {
            kind: match mime {
                Some(_) => IMAGE.to_string(),
                None => FILE.to_string(),
            },
            mime: mime.map(str::to_string),
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
            data,
        })
    }
}

/// Which two states of a file a diff compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Between {
    /// HEAD and the worktree: every uncommitted change.
    Head,
    /// HEAD and the index: what a commit would take.
    Staged,
    /// The index and the worktree: what a commit would leave behind.
    Unstaged,
}

impl Between {
    fn tag(self) -> &'static str {
        match self {
            Self::Head => DIFF_TAG,
            Self::Staged => STAGED_TAG,
            Self::Unstaged => UNSTAGED_TAG,
        }
    }

    fn of(tag: &str) -> Option<Self> {
        [Self::Head, Self::Staged, Self::Unstaged]
            .into_iter()
            .find(|between| between.tag() == tag)
    }
}

/// How a diff is read: `w`, `u<lines>` or `w,u<lines>` in an id.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reading {
    pub ignore_whitespace: bool,
    pub context: Option<u32>,
}

impl Reading {
    const MOST_CONTEXT: u32 = 100_000;

    fn parse(how: &str) -> Option<Self> {
        let (ignore_whitespace, context) = match how.strip_prefix('w') {
            Some("") => {
                return Some(Self {
                    ignore_whitespace: true,
                    context: None,
                });
            }
            Some(rest) => (true, rest.strip_prefix(',')?),
            None => (false, how),
        };
        let lines = context.strip_prefix('u')?;
        let plain = lines.bytes().all(|b| b.is_ascii_digit());
        let lines = lines.parse().ok().filter(|n| plain && *n <= Self::MOST_CONTEXT)?;
        Some(Self {
            ignore_whitespace,
            context: Some(lines),
        })
    }
}

impl Reading {
    /// `id` with this as its last field, or as it is when nobody chose.
    fn after(self, id: String) -> String {
        match self == Self::default() {
            true => id,
            false => format!("{id}{SEP}{self}"),
        }
    }
}

impl std::fmt::Display for Reading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.ignore_whitespace, self.context) {
            (true, Some(lines)) => write!(f, "w,u{lines}"),
            (true, None) => f.write_str("w"),
            (false, Some(lines)) => write!(f, "u{lines}"),
            (false, None) => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Record(Locator),
    File(FileRef),
    /// A file's uncommitted changes rather than its contents. Gated exactly as [`Self::File`] is,
    /// and for the same reason: it reads a path on the node, and a device that can type into a
    /// terminal can already run `git diff` there.
    Diff(FileRef),
    /// What is in the index and not in HEAD, and what is in the worktree and not in the index.
    Staged(FileRef),
    Unstaged(FileRef),
    /// One of those three read some other way than `git` would by itself (docs/33).
    Read {
        file: FileRef,
        between: Between,
        reading: Reading,
    },
    /// A directory, archived as it is read.
    Zip(FileRef),
    /// A file or directory as a copy between machines carries it (docs/28), for a hub alone: the
    /// hub judges a copy before it asks for one, and the HTTP route has judged nothing.
    Copy(FileRef),
    /// One of this node's own pastes, and nothing else — see [`PASTE_TAG`].
    Paste(FileRef),
    Ls(FileRef),
    Repo(FileRef),
    Show {
        file: FileRef,
        rev: String,
    },
    Commit {
        repo: FileRef,
        sha: String,
        reading: Reading,
    },
    /// Everything committed on the branch checked out in `root` since it left its base.
    Branch {
        root: FileRef,
        reading: Reading,
    },
    /// The files below `base` whose path ends in `tail`, for a relative path an agent wrote against
    /// some directory other than the one it was asked from.
    Find {
        base: FileRef,
        tail: String,
    },
    /// The files and directories below `base` whose name is like `query`, for a search typed into
    /// the file browser.
    Names {
        base: FileRef,
        query: String,
    },
    /// A picture a program in a Kampr session drew with kitty's graphics protocol, by its image
    /// id; the pane in the route says whose (docs/32).
    Graphic(u32),
    /// What that picture was made from when the node still has it, as a program draws a
    /// thumbnail of a picture it was handed; the picture itself otherwise.
    Original(u32),
}

impl Source {
    pub fn encode(&self) -> String {
        match self {
            Self::Record(locator) => locator.encode(),
            Self::File(file) => file.encode(),
            Self::Diff(file) => file.encode_as(DIFF_TAG),
            Self::Staged(file) => file.encode_as(STAGED_TAG),
            Self::Unstaged(file) => file.encode_as(UNSTAGED_TAG),
            Self::Read {
                file,
                between,
                reading,
            } => URL_SAFE_NO_PAD.encode(format!(
                "{}{SEP}{}{SEP}{reading}",
                between.tag(),
                file.path.display()
            )),
            Self::Zip(dir) => dir.encode_as(ZIP_TAG),
            Self::Copy(path) => path.encode_as(COPY_TAG),
            Self::Paste(file) => file.encode_as(PASTE_TAG),
            Self::Ls(dir) => dir.encode_as(LS_TAG),
            Self::Repo(path) => path.encode_as(REPO_TAG),
            Self::Show { file, rev } => {
                URL_SAFE_NO_PAD.encode(format!("{SHOW_TAG}{SEP}{}{SEP}{rev}", file.path.display()))
            }
            Self::Commit { repo, sha, reading } => {
                let commit = format!("{COMMIT_TAG}{SEP}{}{SEP}{sha}", repo.path.display());
                URL_SAFE_NO_PAD.encode(reading.after(commit))
            }
            Self::Branch { root, reading } => {
                let branch = format!("{BRANCH_TAG}{SEP}{}", root.path.display());
                URL_SAFE_NO_PAD.encode(reading.after(branch))
            }
            Self::Find { base, tail } => {
                URL_SAFE_NO_PAD.encode(format!("{FIND_TAG}{SEP}{}{SEP}{tail}", base.path.display()))
            }
            Self::Names { base, query } => {
                URL_SAFE_NO_PAD.encode(format!("{NAMES_TAG}{SEP}{}{SEP}{query}", base.path.display()))
            }
            Self::Graphic(image) => URL_SAFE_NO_PAD.encode(format!("{GRAPHIC_TAG}{SEP}{image}")),
            Self::Original(image) => URL_SAFE_NO_PAD.encode(format!("{ORIGINAL_TAG}{SEP}{image}")),
        }
    }

    /// Every form that reads a path a client chose, which is every form gated as typing is. Both
    /// gates — the HTTP route and the mesh peer — ask this rather than enumerating (#304).
    pub fn is_path_form(&self) -> bool {
        match self {
            Self::File(_)
            | Self::Diff(_)
            | Self::Staged(_)
            | Self::Unstaged(_)
            | Self::Read { .. }
            | Self::Zip(_)
            | Self::Copy(_)
            | Self::Ls(_)
            | Self::Repo(_)
            | Self::Show { .. }
            | Self::Commit { .. }
            | Self::Branch { .. }
            | Self::Find { .. }
            | Self::Names { .. } => true,
            Self::Record(_) | Self::Paste(_) | Self::Graphic(_) | Self::Original(_) => false,
        }
    }

    pub fn decode(id: &str) -> Result<Self, JournalError> {
        if id.is_empty() || id.len() > 4096 {
            return Err(refuse());
        }
        let raw = URL_SAFE_NO_PAD.decode(id).map_err(|_| refuse())?;
        let text = String::from_utf8(raw).map_err(|_| refuse())?;
        let parts: Vec<&str> = text.split(SEP).collect();
        match parts.as_slice() {
            [agent, path, offset, index, bytes] => Ok(Self::Record(Locator {
                agent: (*agent).to_string(),
                path: (*path).to_string(),
                offset: offset.parse().map_err(|_| refuse())?,
                index: index.parse().map_err(|_| refuse())?,
                bytes: bytes.parse().map_err(|_| refuse())?,
            })),
            [tag, path] if *tag == FILE_TAG && !path.is_empty() => Ok(Self::File(FileRef::new(*path))),
            [tag, path] if *tag == DIFF_TAG && !path.is_empty() => Ok(Self::Diff(FileRef::new(*path))),
            [tag, path] if *tag == STAGED_TAG && !path.is_empty() => Ok(Self::Staged(FileRef::new(*path))),
            [tag, path] if *tag == UNSTAGED_TAG && !path.is_empty() => {
                Ok(Self::Unstaged(FileRef::new(*path)))
            }
            [tag, path] if *tag == ZIP_TAG && !path.is_empty() => Ok(Self::Zip(FileRef::new(*path))),
            [tag, path] if *tag == COPY_TAG && !path.is_empty() => Ok(Self::Copy(FileRef::new(*path))),
            [tag, path] if *tag == PASTE_TAG && !path.is_empty() => Ok(Self::Paste(FileRef::new(*path))),
            [tag, path] if *tag == LS_TAG && !path.is_empty() => Ok(Self::Ls(FileRef::new(*path))),
            [tag, path] if *tag == REPO_TAG && !path.is_empty() => Ok(Self::Repo(FileRef::new(*path))),
            [tag, image] if *tag == GRAPHIC_TAG => Ok(Self::Graphic(image.parse().map_err(|_| refuse())?)),
            [tag, image] if *tag == ORIGINAL_TAG => Ok(Self::Original(image.parse().map_err(|_| refuse())?)),
            [tag, path, how] if !path.is_empty() && Between::of(tag).is_some() => Ok(Self::Read {
                file: FileRef::new(*path),
                between: Between::of(tag).ok_or_else(refuse)?,
                reading: Reading::parse(how).ok_or_else(refuse)?,
            }),
            [tag, path, rev] if *tag == SHOW_TAG && !path.is_empty() && is_rev(rev) => Ok(Self::Show {
                file: FileRef::new(*path),
                rev: (*rev).to_string(),
            }),
            [tag, path, sha] if *tag == COMMIT_TAG && !path.is_empty() && is_sha(sha) => Ok(Self::Commit {
                repo: FileRef::new(*path),
                sha: (*sha).to_string(),
                reading: Reading::default(),
            }),
            [tag, path, sha, how] if *tag == COMMIT_TAG && !path.is_empty() && is_sha(sha) => {
                Ok(Self::Commit {
                    repo: FileRef::new(*path),
                    sha: (*sha).to_string(),
                    reading: Reading::parse(how).ok_or_else(refuse)?,
                })
            }
            [tag, root] if *tag == BRANCH_TAG && !root.is_empty() => Ok(Self::Branch {
                root: FileRef::new(*root),
                reading: Reading::default(),
            }),
            [tag, root, how] if *tag == BRANCH_TAG && !root.is_empty() => Ok(Self::Branch {
                root: FileRef::new(*root),
                reading: Reading::parse(how).ok_or_else(refuse)?,
            }),
            [tag, base, tail] if *tag == FIND_TAG && !base.is_empty() && is_tail(tail) => Ok(Self::Find {
                base: FileRef::new(*base),
                tail: (*tail).to_string(),
            }),
            [tag, base, query] if *tag == NAMES_TAG && !base.is_empty() && is_query(query) => {
                Ok(Self::Names {
                    base: FileRef::new(*base),
                    query: (*query).to_string(),
                })
            }
            _ => Err(refuse()),
        }
    }
}

/// Plain segments only, so a match is always somewhere below the base it was asked under.
fn is_tail(tail: &str) -> bool {
    (1..=1024).contains(&tail.len())
        && !tail.starts_with('~')
        && !tail.chars().any(char::is_control)
        && tail.split('/').all(|segment| !matches!(segment, "" | "." | ".."))
}

fn is_query(query: &str) -> bool {
    query.len() <= 256 && !query.trim().is_empty() && !query.chars().any(char::is_control)
}

/// Both reach `git`'s argv, so the alphabet is what keeps either from being read as an option, a
/// pathspec or a second revision.
fn is_rev(rev: &str) -> bool {
    (1..=100).contains(&rev.len())
        && !rev.starts_with('-')
        && rev
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.~^/@{}-".contains(&b))
}

fn is_sha(sha: &str) -> bool {
    (4..=64).contains(&sha.len()) && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn refuse() -> JournalError {
    JournalError::NotFound(String::new())
}

/// What an extension is worth, and it is the only thing a file on disk offers. Deliberately short:
/// a type that is not on it is a download, which is the safe answer for `text/html` and for the
/// scriptable document `image/svg+xml` names.
pub fn image_mime(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        _ => return None,
    })
}

/// One attachment as it sits in a record, borrowed from the parsed record rather than copied: a
/// single `view_image` output is megabytes, and a parse that cloned it would pay that on every
/// record it walked past.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Att<'a> {
    pub kind: &'static str,
    pub mime: Option<&'a str>,
    pub name: Option<&'a str>,
    pub data: &'a str,
}

impl Att<'_> {
    pub fn header(&self, locator: Locator) -> Attachment {
        Attachment {
            id: locator.encode(),
            kind: self.kind.to_string(),
            mime: self.mime.map(str::to_string),
            bytes: Some(decoded_len(self.data)),
            name: self.name.map(str::to_string),
        }
    }

    pub fn fetch(&self) -> Result<Fetched, JournalError> {
        if decoded_len(self.data) > MAX_BYTES {
            return Err(JournalError::TooLarge(decoded_len(self.data)));
        }
        let data = STANDARD
            .decode(self.data)
            .or_else(|_| STANDARD_NO_PAD.decode(self.data))
            .map_err(|_| JournalError::NotFound(String::new()))?;
        // A 200 with nothing behind it is a client telling its operator the node answered with no
        // bytes at all, which is a true sentence about a broken route and a confusing one here.
        if data.is_empty() {
            return Err(JournalError::NotFound(String::new()));
        }
        Ok(Fetched {
            kind: self.kind.to_string(),
            mime: self.mime.map(str::to_string),
            name: self.name.map(str::to_string),
            data,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub kind: String,
    pub mime: Option<String>,
    pub name: Option<String>,
    pub data: Vec<u8>,
}

/// The exact length the base64 decodes to, without decoding it.
///
/// Public because every path that takes base64 off a socket has to apply its ceiling *before* it
/// allocates, or a body claiming a gigabyte costs a gigabyte to refuse.
pub fn decoded_len(b64: &str) -> u64 {
    let padding = b64.bytes().rev().take_while(|b| *b == b'=').count();
    (b64.len().saturating_sub(padding) as u64) * 3 / 4
}

/// The bytes behind an `att.id`, or a refusal.
///
/// **Two independent checks, and both are load-bearing.** The id arrives from the network, so the
/// path inside it is resolved through the adapter's own [`TranscriptRoot`] — canonicalised, and
/// proved to be inside it, which is what stops `../`, an absolute path and a symlink pointing out.
/// That alone would still let a caller name *another* pane's transcript, which is inside the root
/// and perfectly readable, so the resolved file must also be the one this pane is on — a path the
/// node derived itself and the request had no say in.
pub fn fetch(journals: &Registry, id: &str, transcript: &Path) -> Result<Fetched, JournalError> {
    let locator = Locator::decode(id)?;
    let adapter = journals
        .get(&locator.agent)
        .ok_or_else(|| JournalError::NotFound(locator.agent.clone()))?;
    let resolved = adapter.root().contain(&locator.path)?;
    let expected = transcript
        .canonicalize()
        .map_err(|_| JournalError::NotFound(locator.path.clone()))?;
    if resolved != expected {
        return Err(JournalError::Escape(locator.path.clone()));
    }
    let record = read_record(&resolved, locator.offset)?;
    let found = adapter.attachment(&record, locator.index)?;
    if found.data.len() as u64 != locator.bytes {
        return Err(JournalError::NotFound(id.to_string()));
    }
    Ok(found)
}

pub fn nth<'a>(found: Vec<Att<'a>>, index: u32) -> Result<Fetched, JournalError> {
    found
        .into_iter()
        .nth(index as usize)
        .ok_or_else(|| JournalError::NotFound(index.to_string()))?
        .fetch()
}

/// The headers a record's attachments go on the wire as, in the order a parser meets them.
pub fn headers(origin: &Origin, offset: u64, found: &[Att<'_>]) -> Vec<Attachment> {
    found
        .iter()
        .enumerate()
        .map(|(i, att)| {
            let bytes = decoded_len(att.data);
            att.header(origin.locate(offset, i as u32, bytes))
        })
        .collect()
}

fn read_record(path: &Path, offset: u64) -> Result<String, JournalError> {
    let mut file = std::fs::File::open(path)?;
    if file.metadata()?.len() <= offset {
        return Err(JournalError::NotFound(offset.to_string()));
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut line = Vec::new();
    BufReader::new(file.take(MAX_RECORD_BYTES))
        .read_until(b'\n', &mut line)
        .map_err(JournalError::Io)?;
    String::from_utf8(line).map_err(|_| JournalError::NotFound(offset.to_string()))
}
