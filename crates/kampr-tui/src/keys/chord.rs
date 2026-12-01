use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// One key and what is held with it, in one spelling whatever the terminal reported: a capital is
/// its letter with shift, and a symbol is itself, since the shift that typed it is already spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    code: KeyCode,
    held: KeyModifiers,
}

const HELD: KeyModifiers = KeyModifiers::CONTROL
    .union(KeyModifiers::ALT)
    .union(KeyModifiers::SHIFT);

impl Chord {
    pub const fn new(code: KeyCode, held: KeyModifiers) -> Self {
        Self { code, held }
    }

    pub fn of(key: KeyEvent) -> Self {
        let held = key.modifiers.intersection(HELD);
        match key.code {
            KeyCode::BackTab => Self::new(KeyCode::Tab, held | KeyModifiers::SHIFT),
            KeyCode::Char(c) if c.is_ascii_uppercase() => {
                Self::new(KeyCode::Char(c.to_ascii_lowercase()), held | KeyModifiers::SHIFT)
            }
            KeyCode::Char(c) if !c.is_ascii_alphanumeric() => Self::new(key.code, held - KeyModifiers::SHIFT),
            code => Self::new(code, held),
        }
    }

    /// What this one answers to when nothing is bound to it as it is: alt is how a terminal spells
    /// an escape that came just before, and a named key is the same key whatever is held.
    pub fn loosened(self) -> Self {
        match self.code {
            KeyCode::Char(_) => Self::new(self.code, self.held - KeyModifiers::ALT),
            code => Self::new(code, KeyModifiers::NONE),
        }
    }

    pub fn is_esc(self) -> bool {
        self.code == KeyCode::Esc
    }

    /// Whether this one can be taken from a pane with no prefix in front of it.
    pub fn stands_alone(self) -> bool {
        matches!(self.code, KeyCode::F(_)) || self.held.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (held, key) = match text.strip_suffix('+') {
            Some("") => ("", "+"),
            Some(rest) => (rest.strip_suffix('+')?, "+"),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let mut modifiers = KeyModifiers::NONE;
        for word in held.split('+').filter(|word| !word.is_empty()) {
            let next = match word.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => KeyModifiers::CONTROL,
                "alt" => KeyModifiers::ALT,
                "shift" => KeyModifiers::SHIFT,
                _ => return None,
            };
            if modifiers.contains(next) {
                return None;
            }
            modifiers |= next;
        }
        let code = match code(key)? {
            // A capital on its own is a shifted letter; in `Ctrl+A` it is only how it was written.
            KeyCode::Char(c) if !modifiers.is_empty() => KeyCode::Char(c.to_ascii_lowercase()),
            code => code,
        };
        Some(Self::of(KeyEvent::new(code, modifiers)))
    }

    pub fn label(self) -> String {
        let mut out = String::new();
        for (held, word) in [
            (KeyModifiers::CONTROL, "ctrl+"),
            (KeyModifiers::ALT, "alt+"),
            (KeyModifiers::SHIFT, "shift+"),
        ] {
            if self.held.contains(held) {
                out.push_str(word);
            }
        }
        out + &name(self.code)
    }

    /// A keymap that is already open says a capital as it is typed.
    pub fn short(self) -> String {
        match self.code {
            KeyCode::Char(c) if self.held == KeyModifiers::SHIFT => c.to_ascii_uppercase().to_string(),
            _ => self.label(),
        }
    }
}

const NAMED: &[(&str, KeyCode)] = &[
    ("space", KeyCode::Char(' ')),
    ("minus", KeyCode::Char('-')),
    ("plus", KeyCode::Char('+')),
    ("comma", KeyCode::Char(',')),
    ("tab", KeyCode::Tab),
    ("enter", KeyCode::Enter),
    ("esc", KeyCode::Esc),
    ("backspace", KeyCode::Backspace),
    ("insert", KeyCode::Insert),
    ("delete", KeyCode::Delete),
    ("home", KeyCode::Home),
    ("end", KeyCode::End),
    ("pgup", KeyCode::PageUp),
    ("pgdn", KeyCode::PageDown),
    ("pageup", KeyCode::PageUp),
    ("pagedown", KeyCode::PageDown),
    ("up", KeyCode::Up),
    ("down", KeyCode::Down),
    ("left", KeyCode::Left),
    ("right", KeyCode::Right),
];

fn code(key: &str) -> Option<KeyCode> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return (!c.is_control()).then_some(KeyCode::Char(c));
    }
    let lower = key.to_ascii_lowercase();
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse().ok())
        && (1..=12).contains(&n)
    {
        return Some(KeyCode::F(n));
    }
    NAMED
        .iter()
        .find(|(word, _)| *word == lower)
        .map(|(_, code)| *code)
}

fn name(code: KeyCode) -> String {
    match code {
        KeyCode::Char(' ') => "space".into(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::F(n) => format!("f{n}"),
        other => NAMED
            .iter()
            .find(|(_, named)| *named == other)
            .map(|(word, _)| word.to_string())
            .unwrap_or_default(),
    }
}
