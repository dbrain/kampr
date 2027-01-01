use super::{Identity, Look};
use kampr_journal::SessionMarker;
use std::time::Duration;
use tokio::time::Instant;

/// How long one look at a pane's processes answers for. The pump turns on every frame the pane
/// draws, and a look walks the pane's process tree, which under a build is hundreds of reads.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// What one walk of a pane's processes says: which session it is, and what describes that session.
#[derive(Debug, Clone, Default)]
pub struct Looked {
    pub identity: Identity,
    pub marker: Option<SessionMarker>,
}

type Key = (Option<String>, Option<String>);

pub(super) struct Looks {
    look: Look,
    held: Option<(Instant, Key, Looked)>,
    reused: bool,
}

impl Looks {
    pub(super) fn new(look: Look) -> Self {
        Self {
            look,
            held: None,
            reused: false,
        }
    }

    /// The pane as last looked at, looked at again once that is old or the herd names another
    /// agent or directory.
    pub(super) fn turn(&mut self, local: &str, agent: Option<&str>, cwd: Option<&str>) -> Identity {
        if agent.is_none() {
            self.forget();
            return Identity::default();
        }
        let key = (agent.map(str::to_string), cwd.map(str::to_string));
        self.reused = self
            .held
            .as_ref()
            .is_some_and(|(at, held, _)| *held == key && at.elapsed() < LOOK_EVERY);
        if !self.reused {
            self.held = Some((Instant::now(), key, (self.look)(local)));
        }
        self.held
            .as_ref()
            .map(|(_, _, looked)| looked.identity.clone())
            .unwrap_or_default()
    }

    pub(super) fn marker(&self) -> Option<SessionMarker> {
        self.held
            .as_ref()
            .and_then(|(_, _, looked)| looked.marker.clone())
    }

    pub(super) fn forget(&mut self) {
        self.held = None;
        self.reused = false;
    }

    /// The frame a harness quits on may be the pane's last, so an answer that was reused is owed
    /// one more look.
    pub(super) fn again_at(&self) -> Option<Instant> {
        self.held
            .as_ref()
            .filter(|_| self.reused)
            .map(|(at, _, _)| *at + LOOK_EVERY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn counted() -> (Arc<AtomicUsize>, Looks) {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let looks = Looks::new(Box::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            Looked::default()
        }));
        (count, looks)
    }

    #[tokio::test(start_paused = true)]
    async fn a_pane_drawing_all_the_time_is_looked_at_once_a_second() {
        let (count, mut looks) = counted();
        for _ in 0..100 {
            looks.turn("n:1", Some("claude"), Some("/w"));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(count.load(Ordering::SeqCst), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn the_last_frame_is_followed_by_one_more_look_and_no_others() {
        let (count, mut looks) = counted();
        looks.turn("n:1", Some("claude"), None);
        assert_eq!(looks.again_at(), None, "fresh");
        tokio::time::sleep(Duration::from_millis(10)).await;
        looks.turn("n:1", Some("claude"), None);
        tokio::time::sleep_until(looks.again_at().expect("owed")).await;
        looks.turn("n:1", Some("claude"), None);
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert_eq!(looks.again_at(), None, "settled");
    }

    #[tokio::test(start_paused = true)]
    async fn whatever_could_have_moved_the_session_is_looked_at_at_once() {
        let (count, mut looks) = counted();
        looks.turn("n:1", Some("claude"), Some("/a"));
        looks.turn("n:1", Some("claude"), Some("/b"));
        looks.turn("n:1", Some("codex"), Some("/b"));
        looks.forget();
        looks.turn("n:1", Some("codex"), Some("/b"));
        looks.turn("n:1", None, Some("/b"));
        looks.turn("n:1", Some("codex"), Some("/b"));
        assert_eq!(count.load(Ordering::SeqCst), 5);
    }
}
