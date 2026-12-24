use crate::Fault;
use std::ffi::OsStr;
use std::fs::{DirBuilder, File};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PREFIX: &str = ".kampr-copy-";
const LOCK: &str = "lock";
/// Longer than making a stage and locking it takes, so another copy's is never swept as it starts.
const SETTLED: Duration = Duration::from_secs(60);

pub fn is_stage(name: &OsStr) -> bool {
    name.to_string_lossy().starts_with(PREFIX)
}

/// The hidden directory a copy is written in, beside where it will land so that putting it there is
/// a rename. Gone when this is dropped, with any parent directory made for it; one a killed process
/// left is swept by the next copy into the same directory, which can take its lock.
pub(crate) struct Stage {
    dir: PathBuf,
    made: Vec<PathBuf>,
    note: Option<PathBuf>,
    _lock: File,
}

impl Stage {
    /// `ledger` is where a node writes down what it has to clear if it is killed.
    pub fn beside(target: &Path, ledger: Option<&Path>) -> Result<Self, Fault> {
        let parent = target
            .parent()
            .ok_or_else(|| Fault::new(format!("{} cannot be replaced", target.display())))?;
        let blamed = |e: io::Error| Fault::of(&e, "write in", parent);
        let mut made = Made(Vec::new());
        made.parents(parent).map_err(blamed)?;
        sweep(parent);
        let id = ulid::Ulid::generate().to_string();
        let dir = parent.join(format!("{PREFIX}{id}"));
        let note = ledger.map(|ledger| ledger.join(&id));
        if let Some(note) = &note {
            note.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(blamed)?;
            std::fs::write(note, dir.as_os_str().as_encoded_bytes()).map_err(blamed)?;
        }
        let locked = DirBuilder::new().mode(0o700).create(&dir).and_then(|()| {
            let lock = File::create_new(dir.join(LOCK))?;
            lock.try_lock()?;
            Ok(lock)
        });
        match locked {
            Ok(lock) => Ok(Self {
                dir,
                made: std::mem::take(&mut made.0),
                note,
                _lock: lock,
            }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                let _ = note.map(std::fs::remove_file);
                Err(blamed(e))
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// The parent directories made for this copy stay: it is in one of them now.
    pub fn landed(&mut self) {
        self.made.clear();
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        let _ = self.note.take().map(std::fs::remove_file);
        Made(std::mem::take(&mut self.made));
    }
}

/// Directories made on the way to a target, removed again when dropped if nothing is in them.
struct Made(Vec<PathBuf>);

impl Made {
    fn parents(&mut self, dir: &Path) -> io::Result<()> {
        let missing: Vec<&Path> = dir.ancestors().take_while(|dir| !dir.exists()).collect();
        for dir in missing.into_iter().rev() {
            match std::fs::create_dir(dir) {
                Ok(()) => self.0.push(dir.to_path_buf()),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        for dir in self.0.iter().rev() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

fn sweep(parent: &Path) {
    for entry in std::fs::read_dir(parent).into_iter().flatten().flatten() {
        let abandoned = || {
            let lock = File::open(entry.path().join(LOCK)).ok()?;
            let age = lock.metadata().ok()?.modified().ok()?.elapsed().ok()?;
            (age > SETTLED && lock.try_lock().is_ok()).then_some(())
        };
        if is_stage(&entry.file_name()) && abandoned().is_some() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stage_a_killed_copy_left_is_swept_and_a_live_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let live = Stage::beside(&dir.path().join("a"), None).unwrap();
        let dead = dir.path().join(format!("{PREFIX}DEAD"));
        std::fs::create_dir(&dead).unwrap();
        for lock in [live.dir.join(LOCK), dead.join(LOCK)] {
            let file = File::options().create(true).append(true).open(lock).unwrap();
            file.set_modified(std::time::SystemTime::now() - SETTLED * 2)
                .unwrap();
        }
        let _next = Stage::beside(&dir.path().join("b"), None).unwrap();
        assert!(live.dir.exists());
        assert!(!dead.exists());
    }

    #[test]
    fn a_copy_that_comes_to_nothing_takes_the_directories_it_made_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let stage = Stage::beside(&dir.path().join("x/y/file"), None).unwrap();
        assert!(dir.path().join("x/y").is_dir());
        drop(stage);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
