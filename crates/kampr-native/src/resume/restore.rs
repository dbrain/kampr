use super::Resume;
use super::shells::{Shell, id_of, session_of};
use super::standing::standing;
use super::store::{Owner, Store};
use kampr_core::resume::Command;
use std::collections::HashSet;
use std::path::Path;

/// A record whose session is gone, as the herd lists it (docs/25): enough to tell what would be run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resumable {
    /// `<session id>/<pid>`, or `<session id>/shell`, which a `resume` names.
    pub id: String,
    pub label: Option<String>,
    pub command: Command,
    /// Present on a shell brought back from what it last showed, which nothing registered.
    pub shell: Option<Lost>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    pub ended: u64,
    pub workspace: Option<String>,
}

/// A record on its way to being a session again.
pub(crate) enum Taken {
    Program(Option<String>, Owner),
    Shell(Box<Shell>),
}

impl Taken {
    pub fn argv(&self) -> Vec<String> {
        match self {
            Self::Program(_, owner) => launch_argv(&owner.command),
            Self::Shell(shell) => shell.argv.clone(),
        }
    }

    pub fn cwd(&self) -> Option<String> {
        match self {
            Self::Program(_, owner) => owner.command.cwd.clone(),
            Self::Shell(shell) => Some(shell.cwd.clone()),
        }
    }

    pub fn label(&self) -> Option<String> {
        match self {
            Self::Program(label, _) => label.clone(),
            Self::Shell(shell) => shell.label.clone(),
        }
    }

    pub fn size(&self) -> (u16, u16) {
        match self {
            Self::Program(..) => (80, 24),
            Self::Shell(shell) => (shell.cols, shell.rows),
        }
    }

    pub fn before(&self) -> Vec<u8> {
        match self {
            Self::Program(..) => Vec::new(),
            Self::Shell(shell) => shell.replay(),
        }
    }
}

/// Records whose session no longer stands and that no resume was tried on, their `cwd` still there. A
/// session's shell is offered only where none of its programs is.
pub(crate) fn listed(resume: &Resume, standing: &HashSet<String>) -> Vec<Resumable> {
    if !resume.active() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut programs = HashSet::new();
    for (session, file) in Store::new(resume.dir.clone()).all() {
        if standing.contains(&session) {
            continue;
        }
        for owner in file.owners.iter().filter(|o| !o.tried && cwd_exists(&o.command)) {
            programs.insert(session.clone());
            out.push(Resumable {
                id: format!("{session}/{}", owner.pid),
                label: file.label.clone(),
                command: owner.command.clone(),
                shell: None,
            });
        }
    }
    let shells = resume.kept_shells();
    for (session, shell) in shells.map(|s| s.lost(standing)).unwrap_or_default() {
        if programs.contains(&session) {
            continue;
        }
        out.push(Resumable {
            id: id_of(&session),
            shell: Some(Lost {
                ended: shell.ended_at(),
                workspace: shell.workspace.map(|(_, name)| name),
            }),
            label: shell.label,
            command: Command {
                argv: shell.argv,
                cwd: Some(shell.cwd),
            },
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

fn cwd_exists(command: &Command) -> bool {
    command.cwd.as_deref().is_none_or(|cwd| Path::new(cwd).is_dir())
}

/// The record `id` names, gone from the store once the caller has it. A program's is marked tried
/// before it is handed back: a resume that fails is not offered again.
pub(crate) fn take(resume: &Resume, standing: &HashSet<String>, id: &str) -> Option<Taken> {
    if !resume.active() {
        return None;
    }
    let (session, pid) = id.split_once('/')?;
    if standing.contains(session) {
        return None;
    }
    if session_of(id).is_some() {
        return resume
            .kept_shells()?
            .take(session)
            .map(|shell| Taken::Shell(Box::new(shell)));
    }
    let pid: u32 = pid.parse().ok()?;
    let store = Store::new(resume.dir.clone());
    let (label, owner) = store
        .update(session, |file| {
            let owner = file
                .owners
                .iter_mut()
                .find(|o| o.pid == pid && !o.tried && cwd_exists(&o.command))?;
            owner.tried = true;
            let owner = owner.clone();
            Some((file.label.clone(), owner))
        })
        .ok()??;
    // The session is gone, so its replay offset means nothing once its last owner is spent.
    let spent = store.update(session, |file| {
        file.owners.retain(|o| o.pid != pid);
        file.owners.is_empty()
    });
    if spent.unwrap_or(false) {
        forget(resume, session);
    }
    Some(Taken::Program(label, owner))
}

/// A shell that could not be started runs nothing twice by being offered again.
pub(crate) fn give_back(resume: &Resume, id: &str, taken: &Taken) {
    if let (Taken::Shell(shell), Some(session), Some(shells)) = (taken, session_of(id), resume.kept_shells())
    {
        let _ = shells.save(session, shell, || true);
    }
}

pub(crate) fn forget(resume: &Resume, session: &str) {
    Store::new(resume.dir.clone()).remove(session);
    if let Some(shells) = resume.kept_shells() {
        shells.remove(session);
    }
}

/// A login shell only gives the program the environment its user would have had; every element of
/// `argv` reaches it as one argument, never as shell text.
fn launch_argv(command: &Command) -> Vec<String> {
    let mut argv = vec![
        "sh".to_string(),
        "-lc".into(),
        "exec \"$@\"".into(),
        "kampr-resume".into(),
    ];
    argv.extend(command.argv.iter().cloned());
    argv
}

/// Every record a reboot now would leave, each with whether its session still runs: what
/// `kampr resume ls` shows. The node writes them; this only reads.
pub fn recorded(resume: &Resume, root: &Path) -> Vec<(Resumable, bool)> {
    let standing = standing(root);
    listed(resume, &HashSet::new())
        .into_iter()
        .map(|r| {
            let running =
                r.id.split_once('/')
                    .is_some_and(|(session, _)| standing.contains(session));
            (r, running)
        })
        .collect()
}

/// Every record `kampr attach` could offer for a session id or a prefix of one, whose keeper
/// under `root` is gone.
pub fn offered(resume: &Resume, root: &Path, session: &str) -> Vec<Resumable> {
    listed(resume, &standing(root))
        .into_iter()
        .filter(|r| {
            r.id.split_once('/')
                .is_some_and(|(id, _)| id.starts_with(session))
        })
        .collect()
}

/// Starts record `id` as a new session under `config`, with a token of its own, for a caller
/// with no provider (`kampr attach`). A program's record is spent from here on whatever becomes of it.
pub fn start(config: &crate::NativeConfig, id: &str) -> anyhow::Result<Option<kampr_keep::SessionDir>> {
    let Some(resume) = config.resume.as_ref() else {
        return Ok(None);
    };
    let Some(taken) = take(resume, &standing(&config.root), id) else {
        return Ok(None);
    };
    let mut spec = kampr_keep::Spec::new(taken.argv());
    spec.cwd = taken.cwd();
    spec.label = taken.label();
    (spec.cols, spec.rows) = taken.size();
    let token = super::issue(Some(resume), &mut spec);
    let launch = config.launch.unwrap_or_else(kampr_keep::Launch::auto);
    let session = kampr_keep::spawn_after(&config.root, spec, launch, &config.keeper, &taken.before())
        .inspect_err(|_| give_back(resume, id, &taken))?;
    if let Some(token) = token {
        super::write_token(session.path(), &token)?;
    }
    Ok(Some(session))
}
