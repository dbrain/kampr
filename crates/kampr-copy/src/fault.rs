use std::io::{self, ErrorKind};
use std::path::Path;

/// Why a copy did not happen, in the words the agent reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault(pub String);

impl Fault {
    pub fn new(why: impl Into<String>) -> Self {
        Self(why.into())
    }

    pub(crate) fn of(e: &io::Error, doing: &str, path: &Path) -> Self {
        if let Some(own) = e.get_ref().and_then(|e| e.downcast_ref::<Self>()) {
            return own.clone();
        }
        let path = path.display();
        Self(match e.kind() {
            ErrorKind::NotFound => format!("no such file or directory: {path}"),
            ErrorKind::PermissionDenied => format!("not permitted to {doing} {path}"),
            ErrorKind::ReadOnlyFilesystem => format!("{path} is on a read-only filesystem"),
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
                format!("no space left on the disk for {path}")
            }
            ErrorKind::AlreadyExists => already_there(&path),
            ErrorKind::NotADirectory => format!("part of {path} is a file, not a directory"),
            _ => format!("could not {doing} {path}: {e}"),
        })
    }
}

pub(crate) fn already_there(path: &std::path::Display<'_>) -> String {
    format!("{path} already exists; pass overwrite: true to replace it")
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Fault {}

impl From<Fault> for io::Error {
    fn from(fault: Fault) -> Self {
        Self::other(fault)
    }
}
