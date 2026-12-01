//! What a session that registered nothing is brought back from: where it was, where it stood and
//! what it last showed, as rendered text.

use super::store::{lock, named, sessions, write_private};
use super::{Resume, standing::standing};
use crate::layout::Node;
use kampr_core::login;
use kampr_core::procfs::is_shell;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const DIR: &str = "shells";
const COUNT: usize = 64;
const AGE: u64 = 30 * 24 * 60 * 60;
const SUFFIX: &str = "/shell";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Shell {
    pub label: Option<String>,
    pub cwd: String,
    pub argv: Vec<String>,
    /// By id and by name: a reboot takes the names file with the sessions.
    pub workspace: Option<(String, String)>,
    /// The whole tab it stood in, so its place can be found again whichever of it returns first.
    pub tab: Option<Node>,
    pub cols: u16,
    pub rows: u16,
    /// When this was written, which is all that is known of the end of a session nobody saw end.
    pub seen: u64,
    pub ended: Option<u64>,
    pub text: String,
}

impl Shell {
    pub fn ended_at(&self) -> u64 {
        self.ended.unwrap_or(self.seen)
    }

    /// What a new session's log starts with: the old screen, and a rule saying when it ended.
    pub fn replay(&self) -> Vec<u8> {
        let said = match self.ended {
            Some(_) => "ended",
            None => "last seen",
        };
        let when = local_time(self.ended_at());
        format!("\x1b[0m{}\x1b[0;2m── {said} {when} ──\x1b[0m\r\n", self.text).into_bytes()
    }
}

/// A command that is not a shell ended with its session, so what comes back is a shell beside what
/// it printed.
pub(crate) fn shell_argv(argv: &[String]) -> Vec<String> {
    let program = argv.first().map(|a| a.rsplit('/').next().unwrap_or(a));
    let runs_one = argv
        .iter()
        .skip(1)
        .any(|a| !a.starts_with('-') || (!a.starts_with("--") && a.contains('c')));
    match program.is_some_and(is_shell) && !runs_one {
        true => argv.to_vec(),
        false => vec![login::shell(), "-l".into()],
    }
}

pub(crate) fn id_of(session: &str) -> String {
    format!("{session}{SUFFIX}")
}

pub(crate) fn session_of(id: &str) -> Option<&str> {
    id.strip_suffix(SUFFIX)
}

pub(crate) struct Shells {
    dir: PathBuf,
}

impl Shells {
    pub fn new(resume: &Resume) -> Self {
        Self {
            dir: resume.dir.join(DIR),
        }
    }

    fn path(&self, session: &str) -> PathBuf {
        self.dir.join(format!("{session}.json"))
    }

    pub fn read(&self, session: &str) -> Option<Shell> {
        serde_json::from_slice(&std::fs::read(self.path(session)).ok()?).ok()
    }

    /// `still` is asked under the lock a removal takes, so a session that is closed while its screen
    /// is being read is not put back.
    pub fn save(&self, session: &str, shell: &Shell, still: impl FnOnce() -> bool) -> std::io::Result<()> {
        if !named(session) {
            return Err(std::io::Error::other("not a session id"));
        }
        let _held = lock(&self.dir)?;
        match still() {
            true => write_private(&self.dir, session, &serde_json::to_vec(shell)?),
            false => Ok(()),
        }
    }

    pub fn update(&self, session: &str, change: impl FnOnce(&mut Shell)) -> std::io::Result<()> {
        let _held = lock(&self.dir)?;
        let Some(mut shell) = self.read(session) else {
            return Ok(());
        };
        let before = shell.clone();
        change(&mut shell);
        match shell == before {
            true => Ok(()),
            false => write_private(&self.dir, session, &serde_json::to_vec(&shell)?),
        }
    }

    /// Under the lock, so that of two that ask for one, one is answered.
    pub fn take(&self, session: &str) -> Option<Shell> {
        if !named(session) {
            return None;
        }
        let _held = lock(&self.dir).ok()?;
        let shell = self.read(session).filter(|s| Path::new(&s.cwd).is_dir())?;
        std::fs::remove_file(self.path(session)).ok()?;
        Some(shell)
    }

    pub fn holds(&self, session: &str) -> bool {
        named(session) && self.path(session).exists()
    }

    pub fn remove(&self, session: &str) {
        if self.holds(session) {
            let _held = lock(&self.dir);
            let _ = std::fs::remove_file(self.path(session));
        }
    }

    pub fn remove_all(&self) {
        match std::fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(dir = %self.dir.display(), error = %e, "deleting the shells that were kept");
            }
            _ => {}
        }
    }

    /// Those whose session is not among `standing` and whose directory is there.
    pub fn lost(&self, standing: &HashSet<String>) -> Vec<(String, Shell)> {
        sessions(&self.dir)
            .into_iter()
            .filter(|session| !standing.contains(session))
            .filter_map(|session| Some((session.clone(), self.read(&session)?)))
            .filter(|(_, shell)| Path::new(&shell.cwd).is_dir())
            .collect()
    }

    /// `old` came back as `new`: the places the others kept name it so.
    pub fn renamed(&self, old: &str, new: &str) {
        for session in sessions(&self.dir) {
            let _ = self.update(&session, |shell| {
                shell.tab = shell.tab.take().map(|tab| tab.renamed(old, new));
            });
        }
    }

    /// What no running session stands behind is kept for a while and up to a number.
    pub fn prune(&self, root: &Path, now: u64) {
        let standing = standing(root);
        let mut lost: Vec<(u64, String)> = sessions(&self.dir)
            .into_iter()
            .filter(|session| !standing.contains(session))
            .map(|session| (self.read(&session).map_or(0, |s| s.ended_at()), session))
            .collect();
        lost.sort_unstable_by(|a, b| b.cmp(a));
        for (n, (at, session)) in lost.iter().enumerate() {
            if n >= COUNT || at + AGE < now {
                self.remove(session);
            }
        }
    }
}

fn local_time(unix: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let at = unix as libc::time_t;
    // SAFETY: a zeroed tm is a valid one to write into, and both pointers outlive the call.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&at, &mut tm);
        tm
    };
    let month = MONTHS.get(tm.tm_mon as usize).unwrap_or(&"");
    format!(
        "{} {month} {} {:02}:{:02}",
        tm.tm_mday,
        tm.tm_year + 1900,
        tm.tm_hour,
        tm.tm_min
    )
}
