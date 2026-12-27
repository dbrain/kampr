use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Stops every keeper under a root when dropped, so a test that panics leaves none behind. A field
/// or local holding one must be dropped before the tempdir it names: `stop_keepers` reads the pids
/// out of it.
pub struct Keepers(PathBuf);

impl Keepers {
    pub fn under(root: impl Into<PathBuf>) -> Self {
        Self(root.into())
    }
}

impl Drop for Keepers {
    fn drop(&mut self) {
        stop_keepers(&self.0);
    }
}

/// Kills every keeper under a node's native root, and its fleet runs' roots, with its child's
/// process group. A detached keeper outlives the node by design, and a tempdir removed under it
/// does not stop it, so a harness that started one must end it.
pub fn stop_keepers(root: &Path) {
    let fleets = std::fs::read_dir(root.join("fleet"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path());
    let sessions: Vec<_> = std::iter::once(root.to_path_buf())
        .chain(fleets)
        .flat_map(|dir| kampr_keep::list(&dir).unwrap_or_default())
        .collect();
    for session in &sessions {
        if let Some(keeper) = session.keeper() {
            unsafe {
                libc::kill(-(keeper.child as i32), libc::SIGKILL);
                libc::kill(keeper.keeper as i32, libc::SIGKILL);
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Some(left) = sessions.iter().find(|s| s.alive()) {
        if Instant::now() >= deadline {
            let left = format!(
                "the keeper of {} outlived its test: {}",
                left.path().display(),
                state_of(left)
            );
            assert!(std::thread::panicking(), "{left}");
            eprintln!("{left}");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn state_of(session: &kampr_keep::SessionDir) -> String {
    let Some(keeper) = session.keeper() else {
        return "it has no keeper.json".into();
    };
    let pids = format!("{},{}", keeper.keeper, keeper.child);
    std::process::Command::new("ps")
        .args(["-o", "pid,ppid,pgid,stat,wchan,command", "-p", &pids])
        .output()
        .map_or_else(
            |e| e.to_string(),
            |out| String::from_utf8_lossy(&out.stdout).into_owned(),
        )
}
