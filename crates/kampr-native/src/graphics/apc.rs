//! vte swallows `APC` whole, so no emulator ever sees kitty's graphics commands; this follows the
//! bytes for `ESC _ G … ESC \` itself.

/// One command's bytes past this are dropped, as the attachment route would refuse the picture.
const MOST: usize = 16 << 20;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Esc,
    Start,
    Body {
        graphics: bool,
    },
    BodyEsc {
        graphics: bool,
    },
}

enum Step {
    Nothing,
    Open,
    Push,
    Done,
}

fn step(state: State, byte: u8) -> (State, Step) {
    if matches!(byte, 0x18 | 0x1a) {
        return (State::Ground, Step::Nothing);
    }
    match (state, byte) {
        (State::Ground, 0x1b) | (State::Esc, 0x1b) => (State::Esc, Step::Nothing),
        (State::Esc, b'_') => (State::Start, Step::Nothing),
        (State::Ground | State::Esc, _) => (State::Ground, Step::Nothing),
        (State::Start, b'G') => (State::Body { graphics: true }, Step::Open),
        (State::Start, 0x1b) => (State::BodyEsc { graphics: false }, Step::Nothing),
        (State::Start, _) => (State::Body { graphics: false }, Step::Nothing),
        (State::Body { graphics }, 0x1b) => (State::BodyEsc { graphics }, Step::Nothing),
        (State::Body { graphics }, _) => (
            State::Body { graphics },
            if graphics { Step::Push } else { Step::Nothing },
        ),
        (State::BodyEsc { graphics }, b'\\') => {
            (State::Ground, if graphics { Step::Done } else { Step::Nothing })
        }
        // An escape inside a string ends it and starts a sequence of its own.
        (State::BodyEsc { .. }, b'_') => (State::Start, Step::Nothing),
        (State::BodyEsc { .. }, 0x1b) => (State::Esc, Step::Nothing),
        (State::BodyEsc { .. }, _) => (State::Ground, Step::Nothing),
    }
}

#[derive(Debug, Default)]
pub(crate) struct Apc {
    state: State,
    body: Vec<u8>,
    over: bool,
}

impl Apc {
    /// Where in `bytes` the next graphics command ends, consuming nothing.
    pub fn peek(&self, bytes: &[u8]) -> Option<usize> {
        let mut state = self.state;
        for (i, &byte) in bytes.iter().enumerate() {
            let (next, step) = step(state, byte);
            if matches!(step, Step::Done) {
                return Some(i + 1);
            }
            state = next;
        }
        None
    }

    /// The command `bytes` finish, which can only be at their last byte when they end no later
    /// than where [`Self::peek`] said.
    pub fn advance(&mut self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut done = None;
        for &byte in bytes {
            let (next, step) = step(self.state, byte);
            self.state = next;
            match step {
                Step::Nothing => {}
                Step::Open => {
                    self.body.clear();
                    self.over = false;
                }
                Step::Push if self.body.len() < MOST => self.body.push(byte),
                Step::Push => self.over = true,
                Step::Done => {
                    let body = std::mem::take(&mut self.body);
                    done = (!self.over).then_some(body);
                }
            }
        }
        done
    }

    pub fn idle(&self) -> bool {
        matches!(self.state, State::Ground | State::Esc)
    }
}

#[cfg(test)]
mod tests {
    use super::Apc;

    #[test]
    fn finds_each_command_wherever_the_reads_split_it() {
        let stream = b"a\x1b_Ga=q,i=1;AAAA\x1b\\b\x1b_other\x1b\\\x1b]0;t\x07\x1b_Gi=2\x1b\\";
        let want: Vec<&[u8]> = vec![b"a=q,i=1;AAAA", b"i=2"];
        for cut in 0..stream.len() {
            let mut apc = Apc::default();
            let mut got = Vec::new();
            for part in [&stream[..cut], &stream[cut..]] {
                let mut rest = part;
                while !rest.is_empty() {
                    let end = apc.peek(rest).unwrap_or(rest.len());
                    got.extend(apc.advance(&rest[..end]));
                    rest = &rest[end..];
                }
            }
            assert_eq!(got, want, "cut at {cut}");
        }
    }

    #[test]
    fn an_abandoned_command_yields_nothing() {
        let mut apc = Apc::default();
        assert_eq!(apc.advance(b"\x1b_Ga=q\x18\x1b\\"), None);
        assert_eq!(apc.advance(b"\x1b_Ga=q\x1b[0m\x1b\\"), None);
        assert!(apc.idle());
    }
}
