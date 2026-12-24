use crate::field::Field;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_core::provider::AgentStatus;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};
use std::cell::Cell;
use std::ops::Range;

const MAX_SHOWN: usize = 12;
const COMMANDS: &str = ">";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Pane(String),
    Container {
        node: String,
        id: String,
    },
    Run(crate::keymap::Bind),
    /// docs/30's filter terms, as they read: held until cleared, kept on this desk, or taken off it.
    Focus(String),
    Stand(String),
    Unstand(String),
    /// A line a session printed (docs/30 §3): its pane, the query to find in it, and the title of a
    /// session that has ended.
    Output {
        pane: String,
        query: String,
        ended: Option<String>,
    },
    /// A turn of a conversation (docs/30 §5): `hit` is absent where its title is what matched, and
    /// `ended` is the title of one no pane is on.
    Said {
        pane: String,
        query: String,
        hit: Option<kampr_core::wire::ConvoMatch>,
        ended: Option<String>,
    },
    File {
        node: String,
        path: String,
        line: Option<u32>,
    },
    /// Searches conversations and files too, or stops.
    Everywhere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Agent(AgentStatus),
    Container { running: bool },
    Command,
    Filter,
    Output,
    Said,
    File,
}

impl Mark {
    /// Whether a node chose it, rather than the letters of its name.
    fn found(self) -> bool {
        matches!(self, Self::Output | Self::Said | Self::File)
    }
}

/// The parts of a note on as few rows as hold them, so none of it is past the edge. Three at most:
/// a herd of machines all out of time must not push out what the others found.
fn packed(note: &str, room: usize) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    for part in note.split(" · ") {
        match rows.last_mut() {
            Some(row) if row.chars().count() + 3 + part.chars().count() <= room => {
                row.push_str(" · ");
                row.push_str(part);
            }
            _ => rows.push(part.to_string()),
        }
    }
    rows.truncate(3);
    rows
}

/// The key that searches everywhere, or stops.
pub fn everywhere(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('f') && key.modifiers == KeyModifiers::CONTROL
}

#[derive(Debug, Clone)]
pub struct Item {
    pub to: Pick,
    pub name: String,
    pub place: String,
    pub mark: Mark,
    /// A filter in force keeps it off the sidebar; the box lists it anyway.
    pub hidden: bool,
}

/// herdr's `goto` (`prefix g`, #289): a query over every pane and container on every node, matched
/// against its name and where it lives.
#[derive(Debug, Default)]
pub struct Switcher {
    query: Option<Field>,
    at: usize,
    /// The rows there were to draw items on: none before it has been drawn, when no key picks one.
    room: Cell<usize>,
}

pub enum Went {
    Stayed,
    Closed,
    To(Pick),
}

impl Switcher {
    pub fn open(&mut self) {
        self.query = Some(Field::default());
        self.at = 0;
        self.room.set(0);
    }

    /// The same box, already past the `>` that turns it over to the commands.
    pub fn open_commands(&mut self) {
        self.open();
        self.insert(COMMANDS);
    }

    pub fn commanding(&self) -> bool {
        self.query
            .as_ref()
            .is_some_and(|query| query.text().starts_with(COMMANDS))
    }

    pub fn query(&self) -> &str {
        self.query.as_ref().map_or("", Field::text)
    }

    pub fn active(&self) -> bool {
        self.query.is_some()
    }

    pub fn insert(&mut self, text: &str) {
        if let Some(query) = self.query.as_mut() {
            text.chars()
                .filter(|c| !c.is_control())
                .for_each(|c| query.insert(c));
            self.at = 0;
        }
    }

    pub fn close(&mut self) {
        self.query = None;
    }

    pub fn key(&mut self, key: KeyEvent, items: &[Item]) -> Went {
        let Some(query) = self.query.as_ref() else {
            return Went::Stayed;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        // Bare while nothing is typed, because then a digit cannot be the start of a name; behind
        // alt once something is.
        if let KeyCode::Char(c @ '1'..='9') = key.code
            && (alt || query.is_empty() || query.text() == COMMANDS)
        {
            let n = c as usize - '1' as usize;
            let picked = matches(query.text(), items).get(n).map(|item| item.to.clone());
            let shown = self.shown().contains(&n);
            return match picked {
                Some(to) if shown => {
                    self.query = None;
                    Went::To(to)
                }
                Some(_) => {
                    self.at = n;
                    Went::Stayed
                }
                None => Went::Stayed,
            };
        }
        match key.code {
            KeyCode::Esc => {
                self.query = None;
                return Went::Closed;
            }
            KeyCode::Enter if self.room.get() == 0 => return Went::Stayed,
            KeyCode::Enter => {
                let picked = matches(query.text(), items)
                    .get(self.at)
                    .map(|item| item.to.clone());
                self.query = None;
                return picked.map_or(Went::Closed, Went::To);
            }
            KeyCode::Up => self.at = self.at.saturating_sub(1),
            KeyCode::Char('p') if ctrl => self.at = self.at.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => self.at += 1,
            KeyCode::Char('n') if ctrl => self.at += 1,
            _ => {
                if let Some(query) = self.query.as_mut() {
                    let before = query.text().to_string();
                    query.key(key);
                    if query.text() != before {
                        self.at = 0;
                    }
                }
            }
        }
        let query = self.query.as_ref().map_or("", Field::text);
        self.at = self.at.min(matches(query, items).len().saturating_sub(1));
        Went::Stayed
    }

    fn shown(&self) -> Range<usize> {
        crate::popup::shown(0, self.at, self.room.get().min(MAX_SHOWN))
    }

    /// The box it drew and the row each item is on, for the pointer.
    pub fn render(
        &self,
        buf: &mut Buffer,
        area: Rect,
        items: &[Item],
        note: Option<&str>,
        everywhere: bool,
        t: &crate::theme::Theme,
    ) -> Option<(Rect, Vec<(Rect, Pick)>)> {
        let query = self.query.as_ref()?;
        let found = matches(query.text(), items);
        let width = area.width.saturating_sub(4).min(72);
        let notes = note.map_or_else(Vec::new, |note| packed(note, width.saturating_sub(6) as usize));
        let chrome = 3 + notes.len() as u16;
        let drawn = width >= 20 && area.height > chrome;
        self.room
            .set(if drawn { (area.height - chrome) as usize } else { 0 });
        if !drawn {
            return None;
        }
        let shown = self.shown();
        let height = found.len().clamp(1, shown.len()) as u16 + chrome;
        let popup = Rect {
            x: area.x + (area.width - width) / 2,
            y: area.y + area.height.saturating_sub(height) / 3,
            width,
            height,
        };
        let inner = width.saturating_sub(2) as usize;
        let mut rows = Vec::new();
        let mut lines = vec![Line::from(vec![
            Span::styled(" › ", Style::default().fg(t.accent).bg(t.surface)),
            Span::styled(
                query.marked('▏'),
                Style::default()
                    .fg(t.text)
                    .bg(t.surface)
                    .add_modifier(Modifier::BOLD),
            ),
        ])];
        if found.is_empty() {
            lines.push(Line::from(Span::styled(
                "   nothing matches",
                Style::default().fg(t.mute).bg(t.surface),
            )));
        }
        for (i, item) in found.iter().enumerate().skip(shown.start).take(shown.len()) {
            let ground = match i == self.at {
                true => t.accent_soft,
                false => t.surface,
            };
            rows.push((
                Rect {
                    x: popup.x + 1,
                    y: popup.y + 1 + lines.len() as u16,
                    width: inner as u16,
                    height: 1,
                },
                item.to.clone(),
            ));
            let digit = match i < 9 {
                true => format!(" {}", i + 1),
                false => "  ".to_string(),
            };
            let place = match item.hidden {
                true => format!("hidden · {} ", item.place),
                false => format!("{} ", item.place),
            };
            let room = inner.saturating_sub(place.chars().count() + 7);
            let name: String = item.name.chars().take(room).collect();
            let pad = inner.saturating_sub(7 + name.chars().count() + place.chars().count());
            let body = match i == self.at {
                true => Style::default()
                    .fg(t.accent_hi)
                    .bg(ground)
                    .add_modifier(Modifier::BOLD),
                false if item.hidden => Style::default().fg(t.mute).bg(ground),
                false => Style::default().fg(t.text).bg(ground),
            };
            lines.push(
                Line::from(vec![
                    Span::styled(digit, Style::default().fg(t.mute).bg(ground)),
                    match item.mark {
                        Mark::Agent(status) => Span::styled(
                            format!(" {} ", crate::sidebar::glyph(status)),
                            Style::default().fg(t.status(status)).bg(ground),
                        ),
                        Mark::Command => Span::styled(" › ", Style::default().fg(t.accent).bg(ground)),
                        Mark::Filter => Span::styled(" ◇ ", Style::default().fg(t.accent).bg(ground)),
                        Mark::Output => Span::styled(" ⌕ ", Style::default().fg(t.mute).bg(ground)),
                        Mark::Said => Span::styled(" ❝ ", Style::default().fg(t.accent).bg(ground)),
                        Mark::File => Span::styled(" ≡ ", Style::default().fg(t.dim).bg(ground)),
                        Mark::Container { running } => Span::styled(
                            " ▣ ",
                            Style::default()
                                .fg(if running { t.done } else { t.idle })
                                .bg(ground),
                        ),
                    },
                    Span::styled(name, body),
                    Span::styled(" ".repeat(pad + 2), Style::default().bg(ground)),
                    Span::styled(place, Style::default().fg(t.mute).bg(ground)),
                ])
                .style(Style::default().bg(ground)),
            );
        }
        for note in notes {
            lines.push(Line::from(Span::styled(
                format!("   {note}"),
                Style::default().fg(t.mute).bg(t.surface),
            )));
        }
        let toggle = match everywhere {
            true => "● ctrl+f everywhere",
            false => "○ ctrl+f everywhere",
        };
        if !self.commanding() {
            let across = toggle.chars().count() as u16;
            rows.push((
                Rect {
                    x: popup.x + 2,
                    y: popup.y + popup.height - 1,
                    width: across.min(width - 3),
                    height: 1,
                },
                Pick::Everywhere,
            ));
        }
        Clear.render(popup, buf);
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(t.accent))
                    .title(Span::styled(
                        match self.commanding() {
                            true => " run ",
                            false => " go to ",
                        },
                        Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
                    ))
                    .title_bottom(match self.commanding() {
                        true => Line::styled(" ↑↓ pick · ↵ run · 1-9 · esc ", Style::default().fg(t.mute)),
                        false => Line::from(vec![
                            Span::styled(
                                format!(" {toggle}"),
                                Style::default().fg(if everywhere { t.accent_hi } else { t.mute }),
                            ),
                            Span::styled(
                                " · ↑↓ pick · ↵ go · 1-9 · > commands · esc ",
                                Style::default().fg(t.mute),
                            ),
                        ]),
                    }),
            )
            .style(Style::default().bg(t.surface))
            .render(popup, buf);
        Some((popup, rows))
    }
}

/// Best first. An empty query is everything in the order it was handed over, and so is a query of
/// filter terms, whose items were chosen by the filter rather than by their letters.
pub fn matches<'a>(query: &str, items: &'a [Item]) -> Vec<&'a Item> {
    let query = query.strip_prefix(COMMANDS).unwrap_or(query);
    if crate::filter::parse(query).is_some() {
        return items.iter().collect();
    }
    // Beside what a search found, a name has to hold the words rather than their letters somewhere,
    // or the names that do not are what fills the box.
    let words: Vec<String> = match items.iter().any(|i| matches!(i.mark, Mark::Said | Mark::File)) {
        true => query.split_whitespace().map(str::to_lowercase).collect(),
        false => Vec::new(),
    };
    let mut scored: Vec<(i32, usize, &Item)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.mark.found())
        .filter_map(|(i, item)| {
            let hay = format!("{} {}", item.name, item.place);
            let lower = hay.to_lowercase();
            if !words.iter().all(|word| lower.contains(word)) {
                return None;
            }
            score(query, &hay).map(|s| (s, i, item))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let found = items.iter().filter(|item| item.mark.found());
    scored.into_iter().map(|(_, _, item)| item).chain(found).collect()
}

/// Every query character in order, case-insensitively, scored up for runs and for landing on the
/// start of a word, so `wheel` ranks "fix the wheel" above "who held everything else".
fn score(query: &str, hay: &str) -> Option<i32> {
    let hay: Vec<char> = hay.chars().flat_map(char::to_lowercase).collect();
    let mut at = 0;
    let mut total = 0;
    let mut last: Option<usize> = None;
    for q in query
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
    {
        let found = (at..hay.len()).find(|&i| hay[i] == q)?;
        total += 1;
        if last.is_some_and(|l| l + 1 == found) {
            total += 4;
        }
        if found == 0 || !hay[found - 1].is_alphanumeric() {
            total += 3;
        }
        last = Some(found);
        at = found + 1;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_and_a_word_start_outrank_letters_scattered_through_the_text() {
        let close = score("wheel", "fix the wheel").expect("a match");
        let spread = score("wheel", "who held everything else").expect("a match");
        assert!(close > spread, "{close} vs {spread}");
        assert_eq!(score("zz", "fix the wheel"), None);
    }
}
