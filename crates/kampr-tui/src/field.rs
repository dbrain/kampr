//! A line of text being typed: the caret, and the keys that move it.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Default, Clone)]
pub struct Field {
    text: String,
    /// A byte offset into `text`, always on a character boundary.
    cursor: usize,
}

impl Field {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn take(&mut self) -> String {
        std::mem::take(self).text
    }

    /// What is before the caret, which is where an attachment has to look.
    pub fn before(&self) -> &str {
        &self.text[..self.cursor]
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }

    pub fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn insert_str(&mut self, text: &str) {
        text.chars().for_each(|c| self.insert(c));
    }

    /// The text with `mark` standing at the caret.
    pub fn marked(&self, mark: char) -> String {
        let (before, after) = self.text.split_at(self.cursor);
        format!("{before}{mark}{after}")
    }

    /// An editing key of one line, and whether it was one: readline's where a key has no name of
    /// its own.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('a') if ctrl => self.home(),
            KeyCode::Char('e') if ctrl => self.end(),
            KeyCode::Char('u') if ctrl => self.cut(0, self.cursor),
            KeyCode::Char('k') if ctrl => self.cut(self.cursor, self.text.len()),
            KeyCode::Char('w') if ctrl => self.cut(self.word_back(), self.cursor),
            KeyCode::Backspace if ctrl || alt => self.cut(self.word_back(), self.cursor),
            KeyCode::Left if ctrl || alt => self.cursor = self.word_back(),
            KeyCode::Right if ctrl || alt => self.cursor = self.word_next(),
            KeyCode::Home => self.home(),
            KeyCode::End => self.end(),
            KeyCode::Left => self.step(false, &[]),
            KeyCode::Right => self.step(true, &[]),
            KeyCode::Backspace => self.backspace(&[]),
            KeyCode::Delete => self.delete(&[]),
            KeyCode::Char(c) if !ctrl && !alt => self.insert(c),
            _ => return false,
        }
        true
    }

    /// How far one key reaches: a character, or the whole of a label, which is one thing.
    fn reach(&self, forward: bool, labels: &[String]) -> usize {
        let (before, after) = self.text.split_at(self.cursor);
        let whole = labels.iter().find(|label| match forward {
            true => after.starts_with(label.as_str()),
            false => before.ends_with(label.as_str()),
        });
        let one = match forward {
            true => after.chars().next(),
            false => before.chars().next_back(),
        };
        match (whole, one) {
            (Some(label), _) => label.len(),
            (None, Some(c)) => c.len_utf8(),
            (None, None) => 0,
        }
    }

    pub fn cut(&mut self, from: usize, to: usize) {
        self.text.replace_range(from..to, "");
        if self.cursor > from {
            self.cursor = self.cursor.saturating_sub(to - from).max(from);
        }
    }

    pub fn backspace(&mut self, labels: &[String]) {
        self.cut(self.cursor - self.reach(false, labels), self.cursor);
    }

    pub fn delete(&mut self, labels: &[String]) {
        self.cut(self.cursor, self.cursor + self.reach(true, labels));
    }

    pub fn step(&mut self, forward: bool, labels: &[String]) {
        let by = self.reach(forward, labels);
        match forward {
            true => self.cursor += by,
            false => self.cursor -= by,
        }
    }

    fn word_back(&self) -> usize {
        let lead = self.before().trim_end();
        lead.char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map_or(0, |(at, c)| at + c.len_utf8())
    }

    fn word_next(&self) -> usize {
        let after = &self.text[self.cursor..];
        let gap = after.len() - after.trim_start().len();
        after[gap..]
            .find(char::is_whitespace)
            .map_or(self.text.len(), |at| self.cursor + gap + at)
    }
}

impl From<&str> for Field {
    fn from(text: &str) -> Self {
        Self {
            text: text.to_string(),
            cursor: text.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn every_editing_key_moves_or_cuts_where_the_caret_is() {
        use KeyCode::*;
        let (no, ctrl, alt) = (KeyModifiers::NONE, KeyModifiers::CONTROL, KeyModifiers::ALT);
        for (keys, want) in [
            (vec![(Left, no), (Char('x'), no)], "one tẅx|o"),
            (vec![(Home, no), (Char('x'), no)], "x|one tẅo"),
            (vec![(Home, no), (End, no), (Char('x'), no)], "one tẅox|"),
            (vec![(Char('a'), ctrl), (Delete, no)], "|ne tẅo"),
            (
                vec![(Char('a'), ctrl), (Char('e'), ctrl), (Backspace, no)],
                "one tẅ|",
            ),
            (vec![(Left, no), (Left, no), (Char('u'), ctrl)], "|ẅo"),
            (vec![(Left, no), (Left, no), (Char('k'), ctrl)], "one t|"),
            (vec![(Char('w'), ctrl)], "one |"),
            (vec![(Char('w'), ctrl), (Char('w'), ctrl)], "|"),
            (vec![(Backspace, alt)], "one |"),
            (vec![(Left, ctrl)], "one |tẅo"),
            (vec![(Home, no), (Right, ctrl)], "one| tẅo"),
            (vec![(Home, no), (Right, alt), (Right, alt)], "one tẅo|"),
            (vec![(Home, no), (Left, no), (Backspace, no)], "|one tẅo"),
        ] {
            let mut field = Field::from("one tẅo");
            for (code, modifiers) in &keys {
                assert!(field.key(key(*code, *modifiers)), "{code:?} is an editing key");
            }
            assert_eq!(field.marked('|'), want, "{keys:?}");
        }
    }

    #[test]
    fn a_key_that_is_not_an_editing_key_is_left_to_whoever_owns_the_line() {
        let mut field = Field::from("one");
        for (code, modifiers) in [
            (KeyCode::Enter, KeyModifiers::NONE),
            (KeyCode::Up, KeyModifiers::NONE),
            (KeyCode::Char('c'), KeyModifiers::CONTROL),
            (KeyCode::Char('3'), KeyModifiers::ALT),
        ] {
            assert!(!field.key(key(code, modifiers)), "{code:?}");
        }
        assert_eq!(field.text(), "one");
    }
}
