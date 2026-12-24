use crate::{Fault, Target};
use rustix::fs::{CWD, RenameFlags};
use rustix::io::Errno;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};

/// Puts what was staged at `staged` where it was wanted. One rename, unless it is a directory going
/// over one that is there: then every file in it is a rename of its own, made only once nothing in
/// the way was found that a file may not replace.
pub(crate) fn settle(staged: &Path, target: &Target) -> Result<(), Fault> {
    let path = &target.path;
    if !target.overwrite {
        return claim(staged, path);
    }
    let there = std::fs::symlink_metadata(path).ok();
    match there {
        None => claim(staged, path),
        Some(there) if target.dir && there.is_dir() => merge(staged, path),
        Some(there) if target.dir || there.is_dir() => Err(in_the_way(path, target.dir)),
        Some(_) => std::fs::rename(staged, path).map_err(|e| Fault::of(&e, "write", path)),
    }
}

/// Renames without ever replacing: what appeared there since the copy was allowed is somebody's.
fn claim(from: &Path, to: &Path) -> Result<(), Fault> {
    let renamed = match rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // A filesystem with no such rename: checked and then renamed, which leaves a moment for
        // another writer.
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => match std::fs::symlink_metadata(to) {
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
            Err(_) => std::fs::rename(from, to),
        },
        renamed => renamed.map_err(io::Error::from),
    };
    renamed.map_err(|e| Fault::of(&e, "write", to))
}

fn in_the_way(path: &Path, dir: bool) -> Fault {
    Fault::new(match dir {
        true => format!(
            "{} is not a directory, and a directory has to go there",
            path.display()
        ),
        false => format!(
            "{} is a directory, and a file cannot take its place",
            path.display()
        ),
    })
}

fn merge(staged: &Path, over: &Path) -> Result<(), Fault> {
    let mut moves = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(dir) = pending.pop() {
        let from = staged.join(&dir);
        for entry in std::fs::read_dir(&from).map_err(|e| Fault::of(&e, "read", &from))? {
            let entry = entry.map_err(|e| Fault::of(&e, "read", &from))?;
            let below = dir.join(entry.file_name());
            let to = over.join(&below);
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            match std::fs::symlink_metadata(&to).ok().as_ref().map(Metadata::is_dir) {
                Some(true) if is_dir => pending.push(below),
                Some(there) if is_dir || there => return Err(in_the_way(&to, is_dir)),
                _ => moves.push(below),
            }
        }
    }
    for below in moves {
        let to = over.join(&below);
        std::fs::rename(staged.join(&below), &to).map_err(|e| {
            Fault::new(format!(
                "{}, so only part of the copy is in place",
                Fault::of(&e, "write", &to)
            ))
        })?;
    }
    Ok(())
}
