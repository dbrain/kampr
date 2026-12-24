use crate::{Fault, MOST_ENTRIES, stage};
use std::fs::Metadata;
use std::os::unix::fs::FileTypeExt;
use std::path::{Component, Path, PathBuf};

pub(crate) enum Item {
    Dir(Metadata),
    File(Metadata),
    Link(PathBuf),
    /// Not carried, and what it is.
    LeftOut(&'static str),
}

/// Everything below `root`, a directory before what is in it, each with its path relative to
/// `root`. No link is followed, so a loop cannot make a tree endless and one pointing out of it
/// takes nothing with it.
pub(crate) fn walk(
    root: &Path,
    visit: &mut dyn FnMut(&Path, &Path, Item) -> Result<(), Fault>,
) -> Result<(), Fault> {
    let mut pending = vec![PathBuf::new()];
    let mut seen = 0;
    while let Some(dir) = pending.pop() {
        let full = root.join(&dir);
        let mut names = Vec::new();
        for entry in std::fs::read_dir(&full).map_err(|e| Fault::of(&e, "read", &full))? {
            seen += 1;
            if seen > MOST_ENTRIES {
                return Err(Fault::new(format!(
                    "{} holds more than {MOST_ENTRIES} files: archive it first, and copy the archive",
                    root.display()
                )));
            }
            names.push(entry.map_err(|e| Fault::of(&e, "read", &full))?.file_name());
        }
        names.sort();
        let mut below = Vec::new();
        for name in names.into_iter().filter(|name| !stage::is_stage(name)) {
            let (path, full) = (dir.join(&name), full.join(&name));
            let meta = std::fs::symlink_metadata(&full).map_err(|e| Fault::of(&e, "read", &full))?;
            let item = item(meta, &full, dir.components().count())?;
            if matches!(item, Item::Dir(_)) {
                below.push(path.clone());
            }
            visit(&path, &full, item)?;
        }
        pending.extend(below.into_iter().rev());
    }
    Ok(())
}

fn item(meta: Metadata, full: &Path, depth: usize) -> Result<Item, Fault> {
    let kind = meta.file_type();
    if kind.is_dir() {
        return Ok(Item::Dir(meta));
    }
    if kind.is_file() {
        return Ok(Item::File(meta));
    }
    if kind.is_symlink() {
        let to = std::fs::read_link(full).map_err(|e| Fault::of(&e, "read", full))?;
        return Ok(match stays_inside(&to, depth) {
            true => Item::Link(to),
            false => Item::LeftOut("a link out of the directory"),
        });
    }
    Ok(Item::LeftOut(special(&kind)))
}

pub(crate) fn special(kind: &std::fs::FileType) -> &'static str {
    match () {
        () if kind.is_fifo() => "a named pipe",
        () if kind.is_socket() => "a socket",
        () => "a device",
    }
}

/// Whether a link in a directory `depth` below the root of a copy points within the copy. A `..`
/// after a name is refused whatever it comes to: the name may be a link itself, and then its parent
/// is not the directory the path reads as.
pub(crate) fn stays_inside(to: &Path, depth: usize) -> bool {
    let mut up = 0;
    let mut named = false;
    for part in to.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(_) => named = true,
            Component::ParentDir if !named => up += 1,
            _ => return false,
        }
    }
    up <= depth && !to.as_os_str().is_empty()
}

#[cfg(test)]
mod tests {
    use super::stays_inside;
    use std::path::Path;

    #[test]
    fn a_link_is_carried_only_when_it_cannot_leave_the_copy() {
        for (to, depth, inside) in [
            ("libfoo.so.1", 0, true),
            ("./sub/file", 0, true),
            ("../shared/x", 1, true),
            ("..", 1, true),
            ("../x", 0, false),
            ("../../x", 1, false),
            ("/etc/passwd", 3, false),
            ("l/../../x", 3, false),
            ("", 0, false),
        ] {
            assert_eq!(stays_inside(Path::new(to), depth), inside, "{to} at {depth}");
        }
    }
}
