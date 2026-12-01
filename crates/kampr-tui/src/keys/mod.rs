//! The keys kampr answers to: herdr's own table (#289) with `[keys]` from `tui.toml` over it.

mod chord;
mod defaults;
mod names;

use crate::keymap::{self, Bind, Mode};
pub use chord::Chord;
use crossterm::event::KeyEvent;
pub use names::{action_name, bind_name};

const PREFIX: &str = "prefix";
const GOTO: &str = "direct-go-to";
const SWAP: &str = "direct-toggle-view";
const UNBOUND: &str = "unbound";

#[derive(Debug, Clone)]
struct Entry {
    mode: Mode,
    bind: Bind,
    name: String,
    chords: Vec<Chord>,
}

#[derive(Debug, Clone)]
pub struct Keymap {
    pub prefix: Chord,
    /// The switcher and the view swap, taken from a pane with no prefix in front of them.
    pub goto: Option<Chord>,
    pub swap: Option<Chord>,
    entries: Vec<Entry>,
    /// What `[keys]` asked for that could not be done, each in a sentence. None of it stops a launch.
    pub problems: Vec<String>,
}

impl Default for Keymap {
    fn default() -> Self {
        let entry = |mode| {
            move |(bind, chords): defaults::Default| Entry {
                mode,
                bind,
                name: bind_name(bind),
                chords: chords.iter().filter_map(|text| Chord::parse(text)).collect(),
            }
        };
        Self {
            prefix: Chord::of(keymap::HERDR_PREFIX),
            goto: Some(Chord::of(keymap::GOTO)),
            swap: Some(Chord::of(keymap::SWAP)),
            entries: defaults::prefix()
                .into_iter()
                .map(entry(Mode::Prefix))
                .chain(defaults::navigate().into_iter().map(entry(Mode::Navigate)))
                .collect(),
            problems: Vec::new(),
        }
    }
}

impl Keymap {
    pub fn configured(keys: Option<&toml::Value>) -> Self {
        let mut map = Self::default();
        let Some(keys) = keys else { return map };
        let Some(table) = keys.as_table() else {
            map.problems
                .push("keys is not a table of action names and chords".into());
            return map;
        };
        let mut asked: Vec<(&str, Vec<Chord>)> = Vec::new();
        for (name, value) in table {
            let Some(chords) = map.read(name, value) else {
                continue;
            };
            asked.push((name, chords));
        }
        for (name, chords) in &asked {
            map.direct(name, chords);
        }
        let plain = map.clone();
        let mentioned: Vec<&str> = asked.iter().map(|(name, _)| *name).collect();
        for entry in &mut map.entries {
            if mentioned.contains(&entry.name.as_str()) {
                entry.chords.clear();
            }
        }
        for (name, chords) in &asked {
            for at in 0..map.entries.len() {
                if map.entries[at].name == *name {
                    map.give(at, chords, true);
                }
            }
        }
        // A request that came to nothing is not an unbinding: what it stood in for comes back.
        for (name, chords) in &asked {
            for (at, entry) in plain.entries.iter().enumerate() {
                if entry.name == *name && !chords.is_empty() && map.entries[at].chords.is_empty() {
                    map.give(at, &entry.chords, false);
                }
            }
        }
        map
    }

    fn read(&mut self, name: &str, value: &toml::Value) -> Option<Vec<Chord>> {
        if !self.known(name) {
            self.problems.push(format!("{name} is not an action"));
            return None;
        }
        let texts: Vec<&str> = match value {
            toml::Value::String(text) if text.trim().is_empty() => Vec::new(),
            toml::Value::String(text) => vec![text],
            toml::Value::Array(list) if list.iter().all(toml::Value::is_str) => {
                list.iter().filter_map(toml::Value::as_str).collect()
            }
            _ => {
                self.problems
                    .push(format!("{name} wants a chord or a list of them"));
                return None;
            }
        };
        let mut chords = Vec::new();
        for text in &texts {
            let spelled = text.trim().strip_prefix("prefix+").unwrap_or(text);
            match Chord::parse(spelled) {
                Some(chord) if chord.is_esc() => self
                    .problems
                    .push(format!("{name}: esc always leaves, so it cannot be bound")),
                Some(chord) => chords.push(chord),
                None => self.problems.push(format!("{name}: {text:?} is not a chord")),
            }
        }
        (texts.is_empty() || !chords.is_empty()).then_some(chords)
    }

    fn known(&self, name: &str) -> bool {
        [PREFIX, GOTO, SWAP].contains(&name) || self.entries.iter().any(|entry| entry.name == name)
    }

    fn direct(&mut self, name: &str, chords: &[Chord]) {
        if ![PREFIX, GOTO, SWAP].contains(&name) {
            return;
        }
        let chord = match chords {
            [] if name == PREFIX => {
                self.problems.push("prefix cannot be unbound".into());
                return;
            }
            [] => None,
            [chord, rest @ ..] => {
                if !rest.is_empty() {
                    self.problems.push(format!("{name} takes one chord"));
                }
                if !chord.stands_alone() {
                    self.problems.push(format!(
                        "{name}: {} is typing, and needs ctrl, alt or a function key",
                        chord.label()
                    ));
                    return;
                }
                let others = [(PREFIX, Some(self.prefix)), (GOTO, self.goto), (SWAP, self.swap)];
                if let Some((other, _)) = others
                    .iter()
                    .find(|(other, held)| *other != name && *held == Some(*chord))
                {
                    self.problems
                        .push(format!("{name}: {} is already {other}", chord.label()));
                    return;
                }
                Some(*chord)
            }
        };
        match (name, chord) {
            (PREFIX, Some(chord)) => self.prefix = chord,
            (GOTO, chord) => self.goto = chord,
            (SWAP, chord) => self.swap = chord,
            _ => {}
        }
    }

    fn give(&mut self, at: usize, chords: &[Chord], say: bool) {
        for chord in chords {
            let (mode, name) = (self.entries[at].mode, self.entries[at].name.clone());
            let held = match mode == Mode::Prefix && *chord == self.prefix {
                true => Some("the prefix".to_string()),
                false => self
                    .entries
                    .iter()
                    .find(|other| other.mode == mode && other.name != name && other.chords.contains(chord))
                    .map(|other| other.name.clone()),
            };
            match held {
                Some(held) if say => self
                    .problems
                    .push(format!("{name}: {} is already {held}", chord.label())),
                Some(_) => {}
                None if self.entries[at].chords.contains(chord) => {}
                None => self.entries[at].chords.push(*chord),
            }
        }
    }

    pub fn bind(&self, mode: Mode, key: KeyEvent) -> Option<Bind> {
        let chord = Chord::of(key);
        if chord.is_esc() {
            return Some(Bind::Leave);
        }
        let find = |chord: Chord| {
            self.entries
                .iter()
                .find(|entry| entry.mode == mode && entry.chords.contains(&chord))
                .map(|entry| entry.bind)
        };
        find(chord).or_else(|| find(chord.loosened()))
    }

    pub fn is(&self, want: Option<Chord>, key: KeyEvent) -> bool {
        want == Some(Chord::of(key))
    }

    /// Every command the box lists, with the keys it is on.
    pub fn commands(&self) -> impl Iterator<Item = (Bind, &str, String)> {
        self.entries
            .iter()
            .filter(|entry| {
                entry.mode == Mode::Prefix
                    && !matches!(entry.bind, Bind::Do(keymap::Action::Commands))
                    && !entry.name.starts_with("switch-tab-")
            })
            .map(|entry| {
                let keys = match entry.chords.is_empty() {
                    true => String::new(),
                    false => self.say(&entry.name, true),
                };
                (entry.bind, entry.name.as_str(), keys)
            })
    }

    /// The keys an action is on as somebody would say them, or nothing when it is on none.
    pub fn keys(&self, name: &str) -> Option<String> {
        Some(self.say(name, true)).filter(|said| said != UNBOUND)
    }

    /// What swaps the view: the key with no prefix, or the one behind it where that is on none.
    pub fn swapping(&self) -> Option<String> {
        self.keys(SWAP).or_else(|| self.keys("toggle-view"))
    }

    /// A sentence about the keys of some actions, or nothing where one of them is on none.
    pub fn hint(&self, template: &str) -> Option<String> {
        Some(self.fill(template)).filter(|said| !said.contains(UNBOUND))
    }

    /// A row of the help with the keys each `{action}` is on put in its place, and `{a/b}` those of
    /// several together.
    pub fn fill(&self, template: &str) -> String {
        self.filled(template, true)
    }

    /// A footer, which is drawn over a keymap already open: no prefix is said, one key stands for
    /// each action, and one that is on none is left out.
    pub fn footer(&self, mode: Mode) -> Option<String> {
        let template = match mode {
            Mode::Prefix => {
                "PREFIX  esc cancel · {prefix} send prefix · {go-to} go to · {commands} commands · {navigate-mode} sidebar · {herd} herd · {fleet} fleet · {help} help"
            }
            Mode::Navigate => {
                "NAVIGATE the sidebar  {move-up/move-down} row · {open} open · {switch-machine} machine · {machine-up/machine-down} move machine · {new-session} new there · {make-on-host} more · {previous-list/next-list} its lists · {host-menu} its menu · {pin-pane} beside · {toggle-order} order · esc back"
            }
            other => return keymap::footer(other).map(str::to_string),
        };
        Some(
            template
                .split(" · ")
                .map(|part| self.filled(part, false))
                .filter(|part| !part.contains(UNBOUND))
                .collect::<Vec<_>>()
                .join(" · "),
        )
    }

    fn filled(&self, template: &str, full: bool) -> String {
        let mut out = String::new();
        let mut rest = template;
        while let Some((before, after)) = rest.split_once('{') {
            out.push_str(before);
            let Some((name, after)) = after.split_once('}') else {
                break;
            };
            match name.trim().is_empty() {
                // vi's paragraph keys, which are braces themselves.
                true => out.push_str(&format!("{{{name}}}")),
                false => out.push_str(&self.say(name, full)),
            }
            rest = after;
        }
        out + rest
    }

    fn say(&self, names: &str, full: bool) -> String {
        match names {
            PREFIX => return self.prefix.label(),
            GOTO => return self.goto.map_or(UNBOUND.into(), Chord::label),
            SWAP => return self.swap.map_or(UNBOUND.into(), Chord::label),
            _ => {}
        }
        let mut said = Vec::new();
        let mut prefixed = false;
        for name in names.split('/') {
            let Some(mode) = self
                .entries
                .iter()
                .find(|entry| entry.name == name || numbered(&entry.name, name))
                .map(|entry| entry.mode)
            else {
                continue;
            };
            prefixed |= mode == Mode::Prefix;
            let chords: Vec<Vec<Chord>> = self
                .entries
                .iter()
                .filter(|entry| entry.mode == mode && (entry.name == name || numbered(&entry.name, name)))
                .map(|entry| entry.chords.clone())
                .collect();
            let digits = (1..=9).map(|n| n.to_string());
            if chords.len() == 9
                && chords
                    .iter()
                    .zip(digits)
                    .all(|(on, digit)| on.iter().map(|c| c.label()).eq([digit]))
            {
                said.push("1-9".to_string());
                continue;
            }
            let each = chords.iter().flat_map(|on| match full {
                true => on.as_slice(),
                false => &on[..on.len().min(1)],
            });
            said.extend(each.map(|chord| match mode {
                Mode::Prefix => chord.label(),
                _ => chord.short(),
            }));
        }
        if said.is_empty() {
            return UNBOUND.into();
        }
        let pair = full && said.len() == 2;
        let together = match !pair && said.iter().all(|key| key.chars().count() == 1) {
            true => said.join("/"),
            false => said.join(" / "),
        };
        match full && prefixed {
            true => format!("prefix {together}"),
            false => together,
        }
    }
}

/// `switch-tab` stands for `switch-tab-1` to `switch-tab-9`, which only ever move together.
fn numbered(entry: &str, name: &str) -> bool {
    entry
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
}
