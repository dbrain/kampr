use super::keeper::KeeperWatch;
use super::*;
use kampr_keep::{Launch, Spec};
use std::sync::Barrier;
use std::sync::atomic::AtomicUsize;

const SOON: Duration = Duration::from_secs(10);
const RETAKEN: Duration = Duration::from_millis(100);
/// Long enough for a let-go that was going to happen too soon to have happened.
const PATIENCE: Duration = Duration::from_millis(500);

struct Kept {
    dir: SessionDir,
    child: u32,
    /// Moves when the herd has something to look at again.
    told: Told,
    _keepers: kampr_testkit::Keepers,
    _root: tempfile::TempDir,
}

impl Kept {
    fn new() -> Self {
        Self::running("echo up; exec cat")
    }

    fn running(script: &str) -> Self {
        let root = tempfile::Builder::new().prefix("kl").tempdir_in("/tmp").unwrap();
        let keepers = kampr_testkit::Keepers::under(root.path());
        let spec = Spec::new(["sh", "-c", script].map(str::to_string).to_vec());
        let dir = kampr_keep::spawn(root.path(), spec, Launch::Detached, &kampr_testkit::keeper()).unwrap();
        Self {
            child: dir.keeper().unwrap().child,
            dir,
            told: Told {
                topology: watch::channel(0).0,
                copied: broadcast::channel(1).0,
            },
            _keepers: keepers,
            _root: root,
        }
    }

    fn live(&self, keepers: KeeperWatch) -> Arc<Live> {
        Live::start_watching(
            self.dir.clone(),
            self.dir.path().join("graphics"),
            self.told.clone(),
            None,
            None,
            Arc::default(),
            keepers,
        )
    }

    fn kill_keeper(&self) {
        let pid = self.dir.keeper().unwrap().keeper;
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        until("the keeper to die", || !self.dir.kept());
    }

    /// Its terminal has nobody holding it any more.
    fn hung_up(&self) -> bool {
        unsafe { libc::kill(self.child as i32, 0) != 0 }
    }
}

fn until(what: &str, probe: impl Fn() -> bool) {
    let end = Instant::now() + SOON;
    while !probe() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn watching(
    kept: impl Fn(&SessionDir) -> bool + Send + Sync + 'static,
    open: impl Fn(u32) -> Option<kampr_watch::Exit> + Send + Sync + 'static,
) -> KeeperWatch {
    KeeperWatch {
        kept: Box::new(kept),
        open: Box::new(open),
        retaken: RETAKEN,
    }
}

#[test]
fn output_that_never_stops_is_not_a_look_at_the_job_each_time() {
    let kept = Kept::running("while :; do echo up; sleep 0.02; done");
    let live = kept.live(watching(SessionDir::kept, really_open));
    until("the first look", || live.looks.load(Ordering::Relaxed) > 0);
    let before = live.looks.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(2));
    let looks = live.looks.load(Ordering::Relaxed) - before;
    live.stop();
    assert!(
        (2..=10).contains(&looks),
        "{looks} looks in two seconds of output"
    );
}

fn really_open(pid: u32) -> Option<kampr_watch::Exit> {
    kampr_watch::Exit::open(pid).unwrap()
}

/// Listed for as long as `listed` says, as a Mac lists a process whose exit has been announced.
fn lingering(listed: &Arc<AtomicBool>) -> impl Fn(&SessionDir) -> bool + Send + Sync + 'static {
    let listed = listed.clone();
    move |_| listed.load(Ordering::SeqCst)
}

/// Where nobody typed there is no terminal to let go of, and the herd is still owed the end.
fn ends_once_unlisted(kept: &Kept, listed: &AtomicBool, typed: bool) {
    // Past whatever else wakes the clock.
    std::thread::sleep(WORKING + PATIENCE);
    assert_eq!(
        kept.hung_up(),
        !typed,
        "let go of while it may have been coming back"
    );
    let mut told = kept.told.topology.subscribe();
    told.mark_unchanged();
    listed.store(false, Ordering::SeqCst);
    until("the terminal to hang up", || kept.hung_up());
    until("the herd to be told", || told.has_changed().unwrap());
}

#[test]
fn a_keeper_slow_to_die_is_let_go_of_once_it_has() {
    for typed in [true, false] {
        let kept = Kept::new();
        let listed = Arc::new(AtomicBool::new(true));
        let live = kept.live(watching(lingering(&listed), really_open));
        if typed {
            live.write_master(b"typed\n").unwrap();
        }
        kept.kill_keeper();
        ends_once_unlisted(&kept, &listed, typed);
        live.stop();
    }
}

/// Watched again, its end would be announced again at once, and put off what is owed it for ever.
#[test]
fn a_keeper_slow_to_die_is_not_watched_again_meanwhile() {
    let kept = Kept::new();
    let opens = Arc::new(AtomicUsize::new(0));
    let mut zombie = std::process::Command::new("true").spawn().unwrap();
    let pid = zombie.id();
    let live = kept.live(watching(|_| true, {
        let opens = opens.clone();
        move |_| {
            opens.fetch_add(1, Ordering::SeqCst);
            really_open(pid)
        }
    }));
    live.write_master(b"typed\n").unwrap();
    std::thread::sleep(PATIENCE);
    let seen = opens.load(Ordering::SeqCst);
    live.stop();
    zombie.wait().unwrap();
    assert!((1..=10).contains(&seen), "{seen} times");
}

/// The clock's first look meets the test twice: once there, and once the keeper is dead.
fn held_look() -> (Arc<Barrier>, impl Fn() + Send + Sync + 'static) {
    let gate = Arc::new(Barrier::new(2));
    let theirs = gate.clone();
    let first = AtomicBool::new(true);
    (gate, move || {
        if first.swap(false, Ordering::SeqCst) {
            theirs.wait();
            theirs.wait();
        }
    })
}

#[test]
fn a_keeper_that_died_before_it_was_watched_is_let_go_of() {
    for opening in [false, true] {
        let kept = Kept::new();
        let (gate, hold) = held_look();
        let live = match opening {
            false => kept.live(watching(
                move |dir| {
                    hold();
                    dir.kept()
                },
                really_open,
            )),
            true => kept.live(watching(SessionDir::kept, move |pid| {
                hold();
                really_open(pid)
            })),
        };
        gate.wait();
        live.write_master(b"typed\n").unwrap();
        kept.kill_keeper();
        gate.wait();
        until("the terminal to hang up", || kept.hung_up());
        live.stop();
    }
}

/// Both at once: past watching when it was first looked at, and listed for a while after.
#[test]
fn a_keeper_listed_past_the_time_it_could_be_watched_is_let_go_of() {
    for typed in [true, false] {
        let kept = Kept::new();
        let listed = Arc::new(AtomicBool::new(true));
        let (gate, hold) = held_look();
        let live = kept.live(watching(lingering(&listed), move |pid| {
            hold();
            really_open(pid)
        }));
        gate.wait();
        if typed {
            live.write_master(b"typed\n").unwrap();
        }
        kept.kill_keeper();
        gate.wait();
        ends_once_unlisted(&kept, &listed, typed);
        live.stop();
    }
}

/// One systemd restarted has another pid in the same directory.
#[test]
fn a_keeper_with_a_successor_is_not_let_go_of_until_that_one_dies() {
    let kept = Kept::new();
    let listed = Arc::new(AtomicBool::new(true));
    let live = kept.live(watching(lingering(&listed), really_open));
    live.write_master(b"typed\n").unwrap();
    let mut successor = std::process::Command::new("sleep").arg("600").spawn().unwrap();
    kept.kill_keeper();
    let mut info = kept.dir.keeper().unwrap();
    info.keeper = successor.id();
    info.keeper_start = None;
    std::fs::write(
        kept.dir.path().join("keeper.json"),
        serde_json::to_vec(&info).unwrap(),
    )
    .unwrap();
    std::thread::sleep(PATIENCE);
    assert!(
        !kept.hung_up(),
        "let go of with its successor holding the terminal"
    );
    successor.kill().unwrap();
    successor.wait().unwrap();
    listed.store(false, Ordering::SeqCst);
    until("the terminal to hang up", || kept.hung_up());
    live.stop();
}

/// Listed until asked `asks` more times once `armed`, and unlisted from then on: what a Mac does at
/// whatever moment of the clock's turn the exit completes.
fn unlisted_after(
    asks: usize,
    armed: &Arc<AtomicBool>,
) -> impl Fn(&SessionDir) -> bool + Send + Sync + 'static {
    let (armed, left) = (armed.clone(), AtomicUsize::new(asks));
    move |_| {
        !armed.load(Ordering::SeqCst)
            || left
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok()
    }
}

/// Whichever look of the clock's saw it listed last, the end is told.
#[test]
fn a_keeper_unlisted_between_two_looks_is_let_go_of() {
    for asks in 1..=4 {
        let kept = Kept::new();
        let armed = Arc::new(AtomicBool::new(false));
        let live = kept.live(watching(unlisted_after(asks, &armed), really_open));
        kept.kill_keeper();
        std::thread::sleep(WORKING + PATIENCE);
        assert!(kept.hung_up());
        let mut told = kept.told.topology.subscribe();
        told.mark_unchanged();
        armed.store(true, Ordering::SeqCst);
        let end = Instant::now() + SOON;
        while !told.has_changed().unwrap() {
            assert!(Instant::now() < end, "never told, unlisted after {asks} looks");
            std::thread::sleep(Duration::from_millis(5));
        }
        live.stop();
    }
}

/// The first line is answered while the rest is still being written, which is what a program that
/// ends at once looks like on a busy machine.
#[test]
fn what_a_keystroke_set_off_is_news_however_soon_it_ends() {
    let kept = Kept::new();
    let live = kept.live(watching(SessionDir::kept, really_open));
    let mut typed = b"\x1b]7501;state=done:app=t\x07\n".to_vec();
    typed.extend(b"and more\n".repeat(20_000));
    live.write(&typed).unwrap();
    until("the report", || live.program().is_some());
    assert_eq!(live.status(), AgentStatus::Done);
    live.write(b"x").unwrap();
    assert_eq!(live.status(), AgentStatus::Idle, "typing reads it");
    live.stop();
}
