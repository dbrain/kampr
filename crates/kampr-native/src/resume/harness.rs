//! Records Kampr writes for a harness it knows how to bring back (docs/25), beside the ones a
//! program registers itself over `OSC 7577`. Claude only: it alone says which conversation a
//! process holds (`~/.claude/sessions/<pid>.json`).

use super::store::{Owner, Store};
use super::watch::{lives, watch};
use super::{Resume, Standing, claude, standing_of};
use crate::procs;
use kampr_core::resume::Command;
use kampr_journal::{PaneProcess, SessionMarker};
use kampr_keep::{Mode, SessionDir, Spec};
use kampr_proc::Table as _;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// What a harness wrote down about the process running it: the node's journals, which live above
/// this crate.
pub type Markers = Arc<dyn Fn(&PaneProcess) -> Option<SessionMarker> + Send + Sync>;

pub(crate) struct Harnesses {
    markers: Markers,
    store: Store,
    watched: Arc<Mutex<HashSet<(String, u32)>>>,
    closing: Arc<AtomicBool>,
}

impl Harnesses {
    pub fn new(resume: Option<&Resume>, markers: Option<Markers>, closing: &Arc<AtomicBool>) -> Option<Self> {
        let resume = resume.filter(|r| r.active())?;
        Some(Self {
            markers: markers?,
            store: Store::new(resume.dir.clone()),
            watched: Arc::default(),
            closing: closing.clone(),
        })
    }

    /// Whether `session` is running a harness this keeps a record of, so that it is looked at
    /// again while it does: `/clear` and `/resume` change the conversation and not the herd.
    pub fn keep(&self, session: &SessionDir) -> bool {
        let Ok(spec) = session.spec() else {
            return false;
        };
        if !resumable(&spec) || standing_of(session) != Standing::Running {
            return false;
        }
        self.settle(session);
        let Some((process, command)) = self.found(session) else {
            return false;
        };
        let id = session.id().to_string();
        let ours = self
            .store
            .update(&id, |file| {
                if file.owners.iter().any(|o| o.pid == process.pid && !o.kampr) {
                    return false;
                }
                let same = |o: &Owner| o.kampr && o.pid == process.pid && o.start == process.start;
                if file.owners.iter().any(|o| same(o) && o.command == command) {
                    return true;
                }
                file.owners.retain(|o| !(o.kampr && o.pid == process.pid));
                file.label = spec.label.clone();
                file.owners.push(Owner {
                    pid: process.pid,
                    start: process.start.clone(),
                    time: now(),
                    command,
                    at: 0,
                    tried: false,
                    kampr: true,
                });
                true
            })
            .unwrap_or(false);
        if ours && self.watched.lock().unwrap().insert((id.clone(), process.pid)) {
            let (watched, closing) = (self.watched.clone(), self.closing.clone());
            watch(
                self.store.clone(),
                session.clone(),
                process.pid,
                process.start,
                move || closing.load(Ordering::SeqCst),
                move || {
                    watched.lock().unwrap().remove(&(id, process.pid));
                },
            );
        }
        true
    }

    /// A record of ours whose program ended while no node was watching it.
    fn settle(&self, session: &SessionDir) {
        let id = session.id();
        let stale = |o: &Owner| {
            o.kampr
                && !lives(o.pid, &o.start)
                && !self.watched.lock().unwrap().contains(&(id.to_string(), o.pid))
        };
        if self.closing.load(Ordering::SeqCst) || !self.store.read(id).owners.iter().any(stale) {
            return;
        }
        let _ = self.store.update(id, |file| file.owners.retain(|o| !stale(o)));
    }

    fn found(&self, session: &SessionDir) -> Option<(PaneProcess, Command)> {
        let fg = procs::foreground(session.keeper()?.child)?;
        let (name, process) = procs::harness(&fg)?;
        if name != kampr_journal::claude::AGENT {
            return None;
        }
        let marker = (self.markers)(&process)?;
        // Nothing has been said until the first prompt makes a transcript.
        marker.transcript.as_ref()?;
        let argv = claude::resume_argv(&kampr_proc::here().argv(process.pid)?, &marker.session)?;
        let cwd = marker
            .cwd
            .map(|cwd| cwd.display().to_string())
            .or_else(|| procs::cwd(process.pid));
        Some((process, Command { argv, cwd }))
    }
}

/// What could come back on this machine: not a program with no terminal, a shell into a container,
/// or a run of a fleet.
fn resumable(spec: &Spec) -> bool {
    spec.mode != Mode::Pipe && spec.container.is_none() && spec.cohort.is_none()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}
