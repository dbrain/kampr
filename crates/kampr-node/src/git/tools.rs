//! `git` and `gh` run for a client's write: in the operator's login environment, since a hook, a
//! signing key and `gh` are found there and not in a service manager's, and with nothing to ask.

use super::child::{self, Ran};
use super::pr::Seen;
use crate::config::git::Git;
use kampr_core::deadline;
use kampr_core::login::{self, Env};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Before a hub or a client stops waiting, so what git said still gets there.
const LONGEST: Duration = deadline::GIT.saturating_sub(Duration::from_secs(20));

#[derive(Default)]
pub struct Tools {
    config: Git,
    login: OnceLock<Env>,
    busy: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    pub(super) seen: Seen,
}

impl Tools {
    pub fn new(config: Git) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    /// The ops this machine takes, as `NodeEntry.ops` names them.
    pub fn ops(&self) -> Vec<&'static str> {
        if self.find("git").is_none() {
            return Vec::new();
        }
        let mut ops = super::write::OPS.to_vec();
        ops.push(super::WHERE);
        if self.gh().is_some() {
            ops.push(super::write::PR);
        }
        ops
    }

    pub(super) fn gh(&self) -> Option<PathBuf> {
        match self.config.gh.trim() {
            "off" => None,
            "" => self.find("gh"),
            path => Some(PathBuf::from(path)).filter(|p| p.is_file()),
        }
    }

    /// Asked at every publication of the herd, so it reads the login environment only where an op
    /// has already had it read.
    fn find(&self, name: &str) -> Option<PathBuf> {
        let mut path = match &self.config.env {
            Some(env) => login::path_of(env).unwrap_or_default().to_string(),
            None => std::env::var("PATH").unwrap_or_default(),
        };
        if self.config.env.is_none() {
            let home = std::env::var("HOME").unwrap_or_default();
            for more in [
                self.login
                    .get()
                    .and_then(|env| login::path_of(env))
                    .unwrap_or_default(),
                &format!("{home}/.local/bin"),
                "/usr/local/bin:/opt/homebrew/bin:/home/linuxbrew/.linuxbrew/bin",
            ] {
                path = format!("{path}:{more}");
            }
        }
        path.split(':')
            .filter(|dir| dir.starts_with('/'))
            .map(|dir| Path::new(dir).join(name))
            .find(|at| at.is_file())
    }

    /// Blocking, for as long as the operator's shell takes the first time.
    pub(super) fn command(&self, program: impl AsRef<std::ffi::OsStr>, root: &Path) -> Command {
        let mut command = Command::new(program);
        match &self.config.env {
            Some(env) => command.env_clear().envs(env.iter().cloned()),
            None => command.envs(
                self.login
                    .get_or_init(|| login::capture(&login::shell()).unwrap_or_default())
                    .iter()
                    .cloned(),
            ),
        };
        for inherited in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_TRACE2_PARENT_SID",
        ] {
            command.env_remove(inherited);
        }
        command
            .current_dir(root)
            .env("GIT_TERMINAL_PROMPT", "0")
            // Empty, where unset would fall back to `core.askPass` and a window on the desk.
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env("GIT_EDITOR", ":")
            .env("GIT_SEQUENCE_EDITOR", ":")
            .env("GIT_PAGER", "cat")
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1")
            // What git says is matched on, and it is translated.
            .env("LC_ALL", "C.UTF-8")
            .env("LANGUAGE", "C");
        command
    }

    pub(super) fn git(&self, root: &Path, args: &[&str], stdin: Option<&[u8]>) -> Ran {
        let mut command = self.command("git", root);
        command.args(args);
        child::run(command, stdin, LONGEST)
    }

    /// As [`Self::git`], over a remote: ssh asks nothing, with whatever command the operator set.
    pub(super) fn reaching(&self, root: &Path, args: &[&str]) -> Ran {
        let mut command = self.command("git", root);
        self.quiet_ssh(root, &mut command);
        command.args(args);
        child::run(command, None, LONGEST)
    }

    pub(super) fn run(&self, command: Command, stdin: Option<&[u8]>) -> Ran {
        child::run(command, stdin, LONGEST)
    }

    fn quiet_ssh(&self, root: &Path, command: &mut Command) {
        let set = |name: &str| {
            let of = command.get_envs().find(|(k, _)| *k == name);
            match (of, &self.config.env) {
                (Some((_, value)), _) => value.map(|v| v.to_string_lossy().into_owned()),
                (None, None) => std::env::var(name).ok(),
                (None, Some(_)) => None,
            }
        };
        let ssh = set("GIT_SSH_COMMAND").or_else(|| self.said(root, &["config", "core.sshCommand"]));
        let ssh = match ssh {
            Some(ssh) => ssh,
            None if set("GIT_SSH").is_some() => return,
            None => "ssh".into(),
        };
        command.env("GIT_SSH_COMMAND", format!("{ssh} -o BatchMode=yes"));
    }

    /// One line git answers with, or nothing.
    pub(super) fn said(&self, root: &Path, args: &[&str]) -> Option<String> {
        let ran = self.git(root, args, None);
        let said = ran.out.trim();
        (ran.ok && !said.is_empty()).then(|| said.to_string())
    }

    /// One at a time in a repository: two of git's own at once and the second is refused for the
    /// index lock.
    pub(super) fn turn(&self, root: &Path) -> Arc<Mutex<()>> {
        let mut busy = self.busy.lock().expect("the repositories in use");
        busy.retain(|_, held| Arc::strong_count(held) > 1);
        busy.entry(root.to_path_buf()).or_default().clone()
    }
}
