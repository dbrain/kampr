//! Keeps what each session would be brought back from (docs/25): some seconds after the herd
//! changes, and while output goes on or a harness runs, never per byte of it.

use crate::live::Live;
use crate::procs;
use crate::provider::{Inner, PREFIX};
use crate::resume::{Resume, Shell, Shells, Standing, shell_argv, standing_of};
use kampr_keep::{Mode, SessionDir, Spec};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::oneshot;

const SETTLE: Duration = Duration::from_secs(2);
const BUSY: Duration = Duration::from_secs(10);
/// How stale a Claude's conversation id may get when nothing else moves the herd: `/clear` and
/// `/resume` change it without a trace in the herd.
const HARNESS: Duration = Duration::from_secs(60);

/// What one look found: a screen still moving, and a harness kept by id.
#[derive(Default)]
pub(crate) struct Pass {
    moved: bool,
    harness: bool,
}

/// What the screen was at, and everything else that was kept, by session.
pub(crate) type Kept = HashMap<String, (crate::live::Reading, Shell)>;

pub(crate) struct Saver {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Saver {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

pub(crate) fn spawn(inner: &Arc<Inner>) -> Option<Saver> {
    let shells = inner.config.resume.as_ref().and_then(Resume::kept_shells);
    if shells.is_none() && inner.harnesses.is_none() {
        return None;
    }
    let weak = Arc::downgrade(inner);
    let topology = inner.topology.subscribe();
    let (stop, stopped) = oneshot::channel();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .ok()?;
    let thread = std::thread::Builder::new()
        .name("kampr-native-kept".into())
        .spawn(move || runtime.block_on(run(weak, topology, stopped)))
        .ok()?;
    Some(Saver {
        stop: Some(stop),
        thread: Some(thread),
    })
}

async fn run(
    inner: Weak<Inner>,
    mut topology: tokio::sync::watch::Receiver<u64>,
    mut stopped: oneshot::Receiver<()>,
) {
    let mut wait = SETTLE;
    loop {
        tokio::select! {
            _ = &mut stopped => return,
            () = tokio::time::sleep(wait) => {}
        }
        topology.borrow_and_update();
        // Output that never pauses moves no status, so it is looked at again by itself.
        let Some(pass) = inner.upgrade().map(|inner| inner.keep(false)) else {
            return;
        };
        if pass.moved {
            wait = BUSY;
            continue;
        }
        wait = SETTLE;
        let again = async {
            match pass.harness {
                true => tokio::time::sleep(HARNESS).await,
                false => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = &mut stopped => return,
            changed = topology.changed() => if changed.is_err() { return },
            () = again => {}
        }
    }
}

impl Inner {
    /// `leaving` is a node going away, which is the last anybody will see of a session a reboot is
    /// about to take.
    pub(crate) fn keep(&self, leaving: bool) -> Pass {
        let shells = self.config.resume.as_ref().and_then(Resume::kept_shells);
        let mut pass = Pass::default();
        if shells.is_none() && self.harnesses.is_none() {
            return pass;
        }
        let lives = self.lives.lock().unwrap().clone();
        let mut kept = self.kept.lock().unwrap();
        let mut present = HashSet::new();
        for session in kampr_keep::list(&self.config.root).unwrap_or_default() {
            if let Some(harnesses) = &self.harnesses {
                pass.harness |= harnesses.keep(&session);
            }
            if let Some(shells) = &shells {
                let live = lives.get(session.id()).map(Arc::as_ref);
                pass.moved |= self.keep_shell(shells, &mut kept, &session, live, leaving);
            }
            present.insert(session.id().to_string());
        }
        kept.retain(|id, _| present.contains(id));
        if let Some(shells) = shells {
            shells.prune(&self.config.root, now());
        }
        pass
    }

    fn keep_shell(
        &self,
        shells: &Shells,
        kept: &mut Kept,
        session: &SessionDir,
        live: Option<&Live>,
        leaving: bool,
    ) -> bool {
        let id = session.id();
        let standing = standing_of(session);
        if standing == Standing::Over {
            kept.remove(id);
            shells.remove(id);
            return false;
        }
        let held = kept.get(id);
        let ended = match (standing, held) {
            (Standing::Lost(at), None) => {
                // It was lost before this node looked, so only its keeper can say when.
                if let Some(at) = at {
                    let _ = shells.update(id, |shell| {
                        shell.ended.get_or_insert(at);
                    });
                }
                return false;
            }
            (Standing::Lost(_), Some((_, shell))) if shell.ended.is_some() => return false,
            (Standing::Lost(at), Some(_)) => Some(at.unwrap_or_else(now)),
            _ => leaving.then(now),
        };
        let (Some(live), Ok(spec)) = (live, session.spec()) else {
            return false;
        };
        let Some(reading) = live.reading() else {
            return false;
        };
        // A lost session's pid may be another process's by now.
        let running = session
            .keeper()
            .filter(|_| standing == Standing::Running)
            .and_then(|k| procs::foreground(k.child));
        let cwd = running
            .and_then(|fg| procs::cwd(fg.pid))
            .or_else(|| held.map(|(_, shell)| shell.cwd.clone()))
            .or_else(|| spec.cwd.clone());
        let Some(shell) = cwd.and_then(|cwd| self.shell_of(session, &spec, cwd, live)) else {
            return false;
        };
        let moved = held.is_none_or(|(at, _)| *at != reading);
        let same = held.is_some_and(|(_, was)| {
            *was == Shell {
                seen: was.seen,
                ended,
                ..shell.clone()
            }
        });
        if !moved && same {
            return false;
        }
        let whole = Shell {
            ended,
            text: live.still(),
            ..shell.clone()
        };
        // A lost session with no file is one whose offer was spent.
        let still = || {
            session.spec().is_ok()
                && standing_of(session) != Standing::Over
                && (standing == Standing::Running || shells.holds(id))
        };
        if let Err(e) = shells.save(id, &whole, still) {
            tracing::warn!(session = id, error = %e, "keeping a session's screen");
            return false;
        }
        kept.insert(id.to_string(), (reading, Shell { ended, ..shell }));
        moved && standing == Standing::Running
    }

    /// `None` for what could not come back as a shell of this machine: a program with no terminal,
    /// one in a container, a run of a fleet.
    fn shell_of(&self, session: &SessionDir, spec: &Spec, cwd: String, live: &Live) -> Option<Shell> {
        if spec.mode == Mode::Pipe || spec.container.is_some() || spec.cohort.is_some() {
            return None;
        }
        let (cols, rows) = live.with_screen(|s| s.size());
        let workspace = spec.workspace.as_ref().map(|id| {
            let name = self.workspaces.lock().unwrap().name(id).unwrap_or(id).to_string();
            (id.clone(), name)
        });
        let pane = format!("{PREFIX}{}", session.id());
        Some(Shell {
            label: spec.label.clone(),
            cwd,
            argv: shell_argv(&spec.argv),
            workspace,
            tab: self.layouts.lock().unwrap().around(&pane),
            cols,
            rows,
            seen: now(),
            ended: None,
            text: String::new(),
        })
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
