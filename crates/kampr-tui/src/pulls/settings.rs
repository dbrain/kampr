//! How much a repository or its organisation may say, and the box that changes it.

use super::words::{clean, cut};
use crate::popup;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::BTreeMap;

const DEFAULT: &str = "named";
const MODES: [Option<&str>; 4] = [Some("named"), Some("list"), Some("muted"), None];

pub(super) enum Chose {
    Stay,
    Back,
    Set {
        name: String,
        mode: Option<&'static str>,
    },
}

pub(super) struct Settings {
    /// The repository and its organisation, or an organisation alone, with what each is set to.
    names: Vec<(String, Option<String>)>,
    force: String,
    at: usize,
}

fn organisation(name: &str) -> Option<&str> {
    name.split_once('/').map(|(organisation, _)| organisation)
}

/// GitHub's names are the same in any case, and the hub keeps them in lower case.
fn held<'a>(name: &str, notify: &'a BTreeMap<String, String>) -> Option<&'a String> {
    let mut held = notify.iter();
    held.find(|(of, _)| of.eq_ignore_ascii_case(name))
        .map(|(_, mode)| mode)
}

/// What is in force for `name`, in words.
pub(super) fn in_force(name: &str, notify: &BTreeMap<String, String>) -> String {
    let of = organisation(name);
    let shown = clean(name);
    match (
        held(name, notify),
        of.and_then(|of| Some((of, held(of, notify)?))),
    ) {
        (Some(mode), _) => format!("{shown} is {}", clean(mode)),
        (None, Some((of, mode))) => format!("{shown} is {}, as {} is", clean(mode), clean(of)),
        (None, None) => format!("{shown} is {DEFAULT}, the default"),
    }
}

impl Settings {
    pub fn new(name: &str, notify: &BTreeMap<String, String>) -> Self {
        let names = [Some(name), organisation(name)].into_iter().flatten();
        let names: Vec<_> = names
            .map(|name| (name.to_string(), held(name, notify).cloned()))
            .collect();
        let now = names[0].1.as_deref();
        Self {
            force: in_force(name, notify),
            at: MODES.iter().position(|mode| *mode == now).unwrap_or_default(),
            names,
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Chose {
        let last = self.names.len() * MODES.len() - 1;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.at = self.at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.at = (self.at + 1).min(last),
            KeyCode::Enter => return self.set(),
            KeyCode::Esc | KeyCode::Char('q') => return Chose::Back,
            _ => {}
        }
        Chose::Stay
    }

    pub fn choose(&mut self, i: usize) -> Chose {
        self.at = i.min(self.names.len() * MODES.len() - 1);
        self.set()
    }

    fn set(&self) -> Chose {
        Chose::Set {
            name: self.names[self.at / MODES.len()].0.clone(),
            mode: MODES[self.at % MODES.len()],
        }
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        let room = popup::inside(area).0.saturating_sub(1);
        let plain =
            |text: &str, style: Style| Line::from(Span::styled(format!(" {}", cut(text, room)), style));
        let mut lines = vec![plain(&self.force, Style::default().fg(t.dim))];
        let mut options = Vec::new();
        for (name, now) in &self.names {
            lines.push(Line::default());
            let bold = Style::default().fg(t.text).add_modifier(Modifier::BOLD);
            lines.push(plain(&clean(name), bold));
            for mode in MODES {
                let on = options.len() == self.at;
                let ground = Style::default().bg(if on { t.accent_soft } else { t.surface });
                let held = if mode == now.as_deref() { "●" } else { " " };
                options.push(lines.len());
                lines.push(Line::from(vec![
                    Span::styled(if on { " ▸ " } else { "   " }, ground.fg(t.accent_hi)),
                    Span::styled(
                        format!("{held} {:<8} ", mode.unwrap_or("default")),
                        ground.fg(t.accent),
                    ),
                    Span::styled(means(name, mode), ground.fg(t.dim)),
                ]));
            }
        }
        let total = lines.len();
        let title = "What it may say";
        let (rect, top) = popup::draw(title, " ↵ set · esc ", lines, options[self.at], area, buf, t);
        let rows = popup::rects(rect, top, total);
        (rect, options.into_iter().map(|line| rows[line]).collect())
    }
}

fn means(name: &str, mode: Option<&str>) -> &'static str {
    match mode {
        Some("named") => "loud when you are asked by name or answered",
        Some("list") => "listed, and never loud",
        Some(_) => "hidden",
        None if organisation(name).is_some() => "as its organisation is",
        None => DEFAULT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repositorys_own_setting_wins_over_its_organisations() {
        let set = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(n, m)| (n.to_string(), m.to_string()))
                .collect()
        };
        for (notify, said) in [
            (set(&[]), "a/b is named, the default"),
            (set(&[("a", "muted")]), "a/b is muted, as a is"),
            (set(&[("a", "muted"), ("a/b", "list")]), "a/b is list"),
            (set(&[("a/c", "muted")]), "a/b is named, the default"),
            (set(&[("A", "list")]), "a/b is list, as a is"),
        ] {
            assert_eq!(in_force("a/b", &notify), said);
        }
    }
}
