//! One question put to a node again and again, and which answer is to the last of them.

use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Asking {
    /// When it was last asked, which also tells one ask from another.
    asked: Option<Instant>,
    waiting: bool,
    trouble: Option<String>,
}

impl Asking {
    pub fn due(&self, now: Instant, every: Duration) -> bool {
        match self.asked {
            Some(at) => !self.waiting && now.duration_since(at) >= every,
            None => true,
        }
    }

    pub fn ask(&mut self, at: Instant) {
        self.asked = Some(at);
        self.waiting = true;
    }

    /// The socket went, and whatever was asked on it.
    pub fn lost(&mut self) {
        self.asked = None;
        self.waiting = false;
    }

    /// Whether this answers the last ask rather than one since replaced.
    pub fn answers(&self, at: Instant) -> bool {
        self.waiting && self.asked == Some(at)
    }

    pub fn told(&mut self) {
        self.waiting = false;
        self.trouble = None;
    }

    pub fn refused(&mut self, why: String) {
        self.waiting = false;
        self.trouble = Some(why);
    }

    pub fn waiting(&self) -> bool {
        self.waiting
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGAIN: Duration = Duration::from_secs(120);

    #[test]
    fn it_is_asked_again_when_its_time_comes_and_at_once_on_a_new_socket() {
        let start = Instant::now();
        let mut ask = Asking::default();
        assert!(ask.due(start, AGAIN), "as it opens");
        ask.ask(start);
        assert!(!ask.due(start + AGAIN, AGAIN), "one at a time");
        assert!(ask.answers(start));
        ask.told();
        assert!(!ask.due(start + AGAIN - Duration::from_secs(1), AGAIN));
        assert!(ask.due(start + AGAIN, AGAIN));
        let next = start + AGAIN;
        ask.ask(next);
        assert!(!ask.answers(start), "an answer to an ask since replaced");
        ask.refused("no".into());
        assert!(
            !ask.due(next + Duration::from_secs(1), AGAIN),
            "a refusal waits its turn"
        );
        ask.ask(next);
        ask.lost();
        assert!(!ask.answers(next));
        assert!(ask.due(next, AGAIN));
    }
}
