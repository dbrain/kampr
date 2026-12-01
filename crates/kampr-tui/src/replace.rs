//! A file swapped for its next contents in one step, so nothing reading it ever sees half of it.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

const LINKS: usize = 40;

/// Through a symlink, which a dotfile often is and which a rename would replace.
pub fn whole(path: &Path, text: &str) -> std::io::Result<()> {
    let path = behind(path)?;
    let mode = match std::fs::metadata(&path) {
        Ok(held) if held.permissions().readonly() => {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                format!("{} is read-only", path.display()),
            ));
        }
        Ok(held) => Some(held.permissions()),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let staged = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let done = std::fs::write(&staged, text)
        .and_then(|()| mode.map_or(Ok(()), |mode| std::fs::set_permissions(&staged, mode)))
        .and_then(|()| std::fs::rename(&staged, &path));
    if done.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    done
}

fn behind(path: &Path) -> std::io::Result<PathBuf> {
    let mut path = path.to_path_buf();
    for _ in 0..LINKS {
        match std::fs::read_link(&path) {
            Ok(to) => path = path.parent().unwrap_or(Path::new("")).join(to),
            Err(_) => return Ok(path),
        }
    }
    Err(Error::other(format!("{} is a loop of links", path.display())))
}
