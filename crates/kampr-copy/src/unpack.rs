use crate::landing::Landed;
use crate::pack::ROOT;
use crate::seal::Unsealer;
use crate::stage::Stage;
use crate::walk::stays_inside;
use crate::{Fault, MOST_ENTRIES, Target, settle};
use std::fs::{File, OpenOptions, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use tar::{Archive, EntryType};

/// Reads a whole copy into a stage beside `target` and, only once its seal agrees, puts it there.
pub(crate) fn unpack(from: impl Read, target: &Target, ledger: Option<&Path>) -> Result<Landed, Fault> {
    let mut stage = Stage::beside(&target.path, ledger)?;
    let mut sealed = Unsealer::new(from);
    let mut tree = Tree::new(stage.path());
    let blamed = |e: io::Error| Fault::of(&e, "write", &target.path);
    for entry in Archive::new(&mut sealed).entries().map_err(blamed)? {
        tree.add(entry.map_err(blamed)?, &target.path)?;
    }
    // A tar says where it ends, and the seal is past that.
    io::copy(&mut sealed, &mut io::sink()).map_err(blamed)?;
    tree.finish(target)?;
    settle::settle(&stage.path().join(ROOT), target)?;
    let (files, bytes) = (tree.files, tree.bytes);
    stage.landed();
    Ok(Landed {
        path: target.path.clone(),
        files,
        bytes,
    })
}

struct Tree<'a> {
    stage: &'a Path,
    /// Made last, so nothing is ever written through one.
    links: Vec<(PathBuf, PathBuf)>,
    /// Given last, so one that may not be written in can still be filled.
    modes: Vec<(PathBuf, u32)>,
    entries: u64,
    files: u64,
    bytes: u64,
}

impl<'a> Tree<'a> {
    fn new(stage: &'a Path) -> Self {
        Self {
            stage,
            links: Vec::new(),
            modes: Vec::new(),
            entries: 0,
            files: 0,
            bytes: 0,
        }
    }

    fn add<R: Read>(&mut self, mut entry: tar::Entry<'_, R>, target: &Path) -> Result<(), Fault> {
        self.entries += 1;
        if self.entries > MOST_ENTRIES + 1 {
            return Err(Fault::new(format!("more than {MOST_ENTRIES} files were sent")));
        }
        let name = entry
            .path()
            .map_err(|e| Fault::of(&e, "write", target))?
            .into_owned();
        let below = checked(&name)?;
        let blamed = |e: io::Error| Fault::of(&e, "write", &target.join(&below));
        let path = self.stage.join(&name);
        let mode = entry.header().mode().map_err(blamed)?;
        match entry.header().entry_type() {
            EntryType::Directory => {
                std::fs::create_dir(&path).map_err(blamed)?;
                self.modes.push((path, (mode & 0o755) | 0o700));
            }
            EntryType::Regular => {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)
                    .map_err(blamed)?;
                self.bytes += io::copy(&mut entry, &mut file).map_err(blamed)?;
                self.files += 1;
                // Never writable by others whatever it was, and otherwise as it was: a private key
                // stays private and a program stays one.
                file.set_permissions(Permissions::from_mode(mode & 0o755))
                    .map_err(blamed)?;
            }
            EntryType::Symlink => {
                let to = entry
                    .link_name()
                    .map_err(blamed)?
                    .unwrap_or_default()
                    .into_owned();
                let depth = below.components().count().checked_sub(1);
                if !depth.is_some_and(|depth| stays_inside(&to, depth)) {
                    return Err(Fault::new(format!(
                        "{} was sent as a link out of the directory, so nothing was written",
                        below.display()
                    )));
                }
                self.links.push((path, to));
                self.files += 1;
            }
            _ => {
                return Err(Fault::new(format!(
                    "{} was sent as something that is neither a file nor a directory, so nothing was written",
                    below.display()
                )));
            }
        }
        Ok(())
    }

    fn finish(&mut self, target: &Target) -> Result<(), Fault> {
        let blamed = |e: io::Error| Fault::of(&e, "write", &target.path);
        let root = self.stage.join(ROOT);
        let arrived = std::fs::symlink_metadata(&root).ok().map(|meta| meta.is_dir());
        if arrived != Some(target.dir) {
            return Err(Fault::new(
                "what arrived is not what was asked for, so nothing was written",
            ));
        }
        // Deepest first, so that one named inside another finds nothing there to be made through.
        self.links
            .sort_by_key(|(path, _)| std::cmp::Reverse(path.components().count()));
        for (path, to) in self.links.drain(..) {
            std::os::unix::fs::symlink(to, path).map_err(blamed)?;
        }
        for (path, mode) in self.modes.drain(..).rev() {
            std::fs::set_permissions(path, Permissions::from_mode(mode)).map_err(blamed)?;
        }
        if !target.dir {
            File::open(&root)
                .and_then(|file| file.sync_all())
                .map_err(blamed)?;
        }
        Ok(())
    }
}

/// The path below the root of the copy. A name from another machine is `root` and then plain names,
/// or it is refused.
fn checked(name: &Path) -> Result<PathBuf, Fault> {
    let mut parts = name.components();
    let rooted = parts.next() == Some(Component::Normal(ROOT.as_ref()));
    let below = parts.as_path().to_path_buf();
    match rooted && parts.all(|part| matches!(part, Component::Normal(_))) {
        true => Ok(below),
        false => Err(Fault::new(format!(
            "{} was sent, which is outside what was asked for, so nothing was written",
            name.display()
        ))),
    }
}
