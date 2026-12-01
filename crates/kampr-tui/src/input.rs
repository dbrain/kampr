use crate::keymap::{self, Action, Bind, Mode};
use crate::keys::{Chord, Keymap};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Do(Action),
    /// Bytes for the focused pane, over `input` as `text`. Never a terminal stream.
    ToPane(String),
    /// Named keys for the focused pane, over `input` as `keys`: the pane's side encodes them,
    /// for the chords no byte stream can carry (shift+Enter is indistinguishable from Enter in
    /// one).
    ToKeys(Vec<String>),
    /// The keymap on top of the stack changed; the footer has to be redrawn.
    Redrew,
}

/// A **mode stack**, not a prefix flag.
///
/// [`Mode::Prefix`] is one-shot: it is popped before the key it captured is looked up.
/// [`Mode::Copy`], [`Mode::Resize`] and [`Mode::Navigate`] are modal — they stay until `esc` or
/// `q` closes them, they take no prefix, and while one is open every key in it is kampr's rather
/// than the pane's (#289, #290).
#[derive(Debug, Clone)]
pub struct Router {
    stack: Vec<Mode>,
    pub keys: Keymap,
}

impl Default for Router {
    fn default() -> Self {
        Self::with(Keymap::default())
    }
}

impl Router {
    pub fn with(keys: Keymap) -> Self {
        Self {
            stack: vec![Mode::Pane],
            keys,
        }
    }

    pub fn with_prefix(prefix: KeyEvent) -> Self {
        let mut keys = Keymap::default();
        keys.prefix = Chord::of(prefix);
        Self::with(keys)
    }

    pub fn prefixes(&self, key: KeyEvent) -> bool {
        self.keys.is(Some(self.keys.prefix), key)
    }

    pub fn mode(&self) -> Mode {
        *self.stack.last().unwrap_or(&Mode::Pane)
    }

    pub fn modal(&self) -> bool {
        matches!(
            self.mode(),
            Mode::Copy | Mode::Resize | Mode::Navigate | Mode::Results
        )
    }

    pub fn footer(&self) -> Option<String> {
        self.keys.footer(self.mode())
    }

    pub fn enter(&mut self, mode: Mode) {
        self.stack.push(mode);
    }

    pub fn leave(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        if key.kind == KeyEventKind::Release {
            return Outcome::Nothing;
        }
        match self.mode() {
            Mode::Pane => {
                if self.prefixes(key) {
                    self.enter(Mode::Prefix);
                    return Outcome::Redrew;
                }
                to_pane(key, Outcome::Nothing)
            }
            Mode::Prefix => {
                self.leave();
                // `cat -v` printed `^B` once for `ctrl+b ctrl+b`, so the second prefix is
                // delivered as a byte and is never looked up as a binding (#290).
                if self.prefixes(key) {
                    return to_pane(key, Outcome::Nothing);
                }
                match self.keys.bind(Mode::Prefix, key) {
                    Some(bind) => self.apply(bind),
                    // Anything that is not a binding after the prefix goes to the pane.
                    None => to_pane(key, Outcome::Redrew),
                }
            }
            modal => match self.modal_bind(modal, key) {
                Some(bind) => self.apply(bind),
                // A modal keymap swallows the keyboard; an unbound key is not the pane's.
                None => Outcome::Nothing,
            },
        }
    }

    fn modal_bind(&self, mode: Mode, key: KeyEvent) -> Option<Bind> {
        match mode {
            Mode::Navigate => self.keys.bind(mode, key),
            fixed => keymap::lookup(fixed, key),
        }
    }

    pub fn apply(&mut self, bind: Bind) -> Outcome {
        match bind {
            Bind::Do(action) => Outcome::Do(action),
            Bind::Enter(mode) => {
                self.enter(mode);
                Outcome::Redrew
            }
            Bind::Leave => {
                self.leave();
                Outcome::Redrew
            }
        }
    }
}

/// The keys that go to the pane, and the outcome an unbound key takes when `encode` has no
/// bytes for it.
fn to_pane(key: KeyEvent, unbound: Outcome) -> Outcome {
    // A legacy terminal sends the same byte for the two, so the pane cannot tell them apart:
    // the chord goes out as a named key and the pane's side encodes it.
    if key.code == KeyCode::Enter && key.modifiers == KeyModifiers::SHIFT {
        return Outcome::ToKeys(vec!["shift+enter".into()]);
    }
    encode(key).map_or(unbound, Outcome::ToPane)
}

/// One key as the bytes a PTY would have seen.
///
/// Home, End, PageUp, PageDown, Insert and Delete are **not** in herdr's key grammar (#8) and go
/// as their escape sequences here rather than through `keys`.
pub fn encode(key: KeyEvent) -> Option<String> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let base = match key.code {
        KeyCode::Char(c) => {
            if ctrl {
                control(c)?
            } else {
                c.to_string()
            }
        }
        KeyCode::Enter => "\r".into(),
        KeyCode::Tab => "\t".into(),
        KeyCode::BackTab => "\u{1b}[Z".into(),
        KeyCode::Backspace => "\u{7f}".into(),
        KeyCode::Esc => "\u{1b}".into(),
        KeyCode::Up => "\u{1b}[A".into(),
        KeyCode::Down => "\u{1b}[B".into(),
        KeyCode::Right => "\u{1b}[C".into(),
        KeyCode::Left => "\u{1b}[D".into(),
        KeyCode::Home => "\u{1b}[H".into(),
        KeyCode::End => "\u{1b}[F".into(),
        KeyCode::Insert => "\u{1b}[2~".into(),
        KeyCode::Delete => "\u{1b}[3~".into(),
        KeyCode::PageUp => "\u{1b}[5~".into(),
        KeyCode::PageDown => "\u{1b}[6~".into(),
        KeyCode::F(n) => function(n)?,
        _ => return None,
    };
    Some(match alt {
        true => format!("\u{1b}{base}"),
        false => base,
    })
}

fn control(c: char) -> Option<String> {
    let byte = match c {
        'a'..='z' => c as u8 - b'a' + 1,
        'A'..='Z' => c as u8 - b'A' + 1,
        '@' | ' ' => 0,
        '[' => 27,
        '\\' | '4' => 28,
        ']' | '5' => 29,
        '^' | '6' => 30,
        '_' | '?' | '/' | '7' => 31,
        _ => return None,
    };
    Some((byte as char).to_string())
}

fn function(n: u8) -> Option<String> {
    let text = match n {
        1 => "\u{1b}OP",
        2 => "\u{1b}OQ",
        3 => "\u{1b}OR",
        4 => "\u{1b}OS",
        5 => "\u{1b}[15~",
        6 => "\u{1b}[17~",
        7 => "\u{1b}[18~",
        8 => "\u{1b}[19~",
        9 => "\u{1b}[20~",
        10 => "\u{1b}[21~",
        11 => "\u{1b}[23~",
        12 => "\u{1b}[24~",
        _ => return None,
    };
    Some(text.into())
}
