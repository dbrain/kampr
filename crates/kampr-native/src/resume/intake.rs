use super::store::{Owner, Store};
use super::watch::{lives, watch};
use super::{Resume, read_token};
use kampr_core::resume::{Action, Freshness, Token, Verdict, read};
use kampr_keep::SessionDir;
use kampr_proc::Table as _;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const KEEPER_WAIT: Duration = Duration::from_secs(2);

/// Reads one session's `OSC 7577` reports against its token and keeps what they accept.
pub(crate) struct Intake {
    store: Store,
    session: SessionDir,
    token: Token,
    label: Option<String>,
    stopped: AtomicBool,
    /// The provider's: once it is shutting down, an owner found dead was killed with its keeper.
    closing: Arc<AtomicBool>,
}

impl Intake {
    /// `None` for a session with no token: resume is off, the node is root, the session is a
    /// Docker shell, or it predates tokens.
    pub fn open(
        resume: Option<&Resume>,
        session: &SessionDir,
        known: Option<Token>,
        closing: &Arc<AtomicBool>,
    ) -> Option<Arc<Self>> {
        let resume = resume.filter(|r| r.active())?;
        if closing.load(Ordering::SeqCst) {
            return None;
        }
        let token = known.or_else(|| read_token(session.path()))?;
        let intake = Arc::new(Self {
            store: Store::new(resume.dir.clone()),
            session: session.clone(),
            token,
            label: session.spec().ok().and_then(|spec| spec.label),
            stopped: AtomicBool::new(false),
            closing: closing.clone(),
        });
        intake.reconcile();
        Some(intake)
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed) || self.closing.load(Ordering::SeqCst)
    }

    /// `replayed` is a report read again after a restart: it counts only past what was stored, and
    /// its age says nothing.
    pub fn report(self: &Arc<Self>, body: &[u8], offset: u64, replayed: bool) {
        let session = self.session.id();
        if offset <= self.store.read(session).offset {
            return;
        }
        let freshness = if replayed {
            Freshness::Replayed
        } else {
            Freshness::Live { now: now() }
        };
        let verdict = read(body, &self.token, freshness);
        let watch = self
            .store
            .update(session, |file| match verdict {
                Verdict::Ignored => None,
                Verdict::Rejected { pid } => {
                    file.owners.retain(|o| o.pid != pid);
                    file.offset = offset;
                    None
                }
                Verdict::Accepted(report) => {
                    let start = self.owns(report.pid)?;
                    let known = file
                        .owners
                        .iter()
                        .position(|o| o.pid == report.pid && o.start == start && !o.kampr);
                    if known.is_some_and(|at| file.owners[at].time > report.time) {
                        return None;
                    }
                    file.owners.retain(|o| o.pid != report.pid);
                    file.offset = offset;
                    file.label = self.label.clone();
                    match report.action {
                        Action::Clear => None,
                        Action::Set(command) => {
                            file.owners.push(Owner {
                                pid: report.pid,
                                start: start.clone(),
                                time: report.time,
                                command,
                                at: offset,
                                tried: false,
                                kampr: false,
                            });
                            Some((report.pid, start))
                        }
                    }
                }
            })
            .ok()
            .flatten();
        if let Some((pid, start)) = watch {
            self.watch(pid, start);
        }
    }

    /// The owner's start token when `pid` is alive and the session's own child or below it. Anything
    /// else may have been named by a report that was not written by the session's program.
    fn owns(&self, pid: u32) -> Option<Option<String>> {
        let child = self.child()?;
        let table = kampr_proc::here();
        let start = table.start(pid)?;
        let mut seen = HashSet::from([child]);
        let mut queue = vec![child];
        while let Some(at) = queue.pop() {
            if at == pid {
                return Some(Some(start.token));
            }
            for next in table.children(at) {
                if seen.insert(next) {
                    queue.push(next);
                }
            }
        }
        None
    }

    /// `keeper.json` is written once the child is running, so a child that reports at once can be
    /// read before it names the child.
    fn child(&self) -> Option<u32> {
        let until = std::time::Instant::now() + KEEPER_WAIT;
        loop {
            if let Some(keeper) = self.session.keeper() {
                return Some(keeper.child);
            }
            if std::time::Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A node that was away while an owner ended, or that starts beside one still running.
    fn reconcile(self: &Arc<Self>) {
        let running = self
            .store
            .update(self.session.id(), |file| {
                let mut running = Vec::new();
                if self.stopped() || !self.session.alive() {
                    return Vec::new();
                }
                file.owners.retain(|o| {
                    let alive = lives(o.pid, &o.start);
                    if alive {
                        running.push((o.pid, o.start.clone()));
                    }
                    alive
                });
                running
            })
            .unwrap_or_default();
        for (pid, start) in running {
            self.watch(pid, start);
        }
    }

    fn watch(self: &Arc<Self>, pid: u32, start: Option<String>) {
        let intake = self.clone();
        watch(
            self.store.clone(),
            self.session.clone(),
            pid,
            start,
            move || intake.stopped(),
            || {},
        );
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}
