use kampr_core::conversation::{Live, RunState, Update};
use std::collections::HashSet;
use std::mem::{Discriminant, discriminant};

/// Everything standing a conversation can say, at nothing.
pub(super) fn blank() -> [Update; 7] {
    [
        Update::Live(Live::default()),
        Update::State(RunState::Idle),
        Update::Trouble(None),
        Update::Tasks(Vec::new()),
        Update::Controls(Vec::new()),
        Update::Actions(Vec::new()),
        Update::Asks(Vec::new()),
    ]
}

/// A source speaks when something changes and a client keeps what it last held, so a value that
/// went to nothing while the client was away is one no source would say again. Opened, each is
/// stated once: the source's own word, or its blank where the source has said all it has.
pub(super) struct Opening {
    terminal: bool,
    said: HashSet<Discriminant<Update>>,
    standing: bool,
}

impl Opening {
    pub fn of(terminal: bool) -> Self {
        Self {
            terminal,
            said: HashSet::new(),
            standing: false,
        }
    }

    pub fn take(&mut self, update: Update) -> Vec<Update> {
        if self.standing {
            return vec![update];
        }
        if update != Update::Standing {
            self.said.insert(discriminant(&update));
            return vec![update];
        }
        self.standing = true;
        blank()
            .into_iter()
            .filter(|blank| !self.said.contains(&discriminant(blank)) && !self.elsewhere(blank))
            .collect()
    }

    /// A terminal's question comes off its screen or its hooks, and its controls off a screen read
    /// that lands after the opening.
    fn elsewhere(&self, update: &Update) -> bool {
        self.terminal && matches!(update, Update::Asks(_) | Update::Controls(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_source_did_not_say_is_stated_at_nothing_once() {
        let mut opening = Opening::of(false);
        let running = Update::State(RunState::Running);
        assert_eq!(opening.take(running.clone()), vec![running]);
        let said = opening.take(Update::Standing);
        assert_eq!(said.len(), 6);
        assert!(!said.contains(&Update::State(RunState::Idle)), "{said:?}");
        assert!(said.contains(&Update::Tasks(Vec::new())));
        assert_eq!(opening.take(Update::Trouble(None)), vec![Update::Trouble(None)]);
    }

    #[test]
    fn a_terminals_question_and_controls_are_not_blanked() {
        let said = Opening::of(true).take(Update::Standing);
        assert!(!said.contains(&Update::Asks(Vec::new())));
        assert!(!said.contains(&Update::Controls(Vec::new())));
        assert_eq!(said.len(), 5);
    }
}
