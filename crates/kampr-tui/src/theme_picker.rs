use crate::popup;
use crate::theme::{THEMES, Theme};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

pub struct ThemePicker {
    at: usize,
    /// What was on screen when it opened, for the way out that keeps nothing.
    pub was: Theme,
}

pub enum Took {
    Stay,
    Show(Theme),
    Keep(&'static str),
    Back,
}

impl ThemePicker {
    pub fn new(now: Theme) -> Self {
        let at = THEMES
            .iter()
            .position(|each| each.theme.skinned(now.skinned) == now)
            .unwrap_or(0);
        Self { at, was: now }
    }

    pub fn key(&mut self, key: KeyEvent, now: Theme) -> Took {
        let last = THEMES.len() - 1;
        let to = match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.at.checked_sub(1).unwrap_or(last),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => (self.at + 1) % THEMES.len(),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Char('s') => return Took::Show(now.skinned(!now.skinned)),
            KeyCode::Enter => return Took::Keep(THEMES[self.at].key),
            KeyCode::Esc | KeyCode::Char('q') => return Took::Back,
            _ => return Took::Stay,
        };
        self.show(to, now)
    }

    /// A click shows a theme, and one on the theme already showing keeps it.
    pub fn choose(&mut self, i: usize, now: Theme) -> Took {
        match i == self.at {
            true => Took::Keep(THEMES[i].key),
            false => self.show(i, now),
        }
    }

    fn show(&mut self, to: usize, now: Theme) -> Took {
        self.at = to;
        Took::Show(THEMES[to].theme.skinned(now.skinned))
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        let mut lines: Vec<Line<'static>> = THEMES
            .iter()
            .enumerate()
            .map(|(i, each)| row(each.name, &each.theme, i == self.at, t))
            .collect();
        lines.push(Line::default());
        let panes = match (t.skinned, *t == crate::theme::TERMINAL.skinned(true)) {
            (true, false) => "the theme's own colours",
            _ => "your terminal's colours",
        };
        lines.push(Line::from(vec![
            Span::styled("   inside a pane   ", Style::default().fg(t.mute)),
            Span::styled(panes, Style::default().fg(t.text)),
        ]));
        let keys = " ↑↓ show · ↵ keep · s colours inside a pane · esc ";
        let (popup, top) = popup::draw("theme", keys, lines, self.at, area, buf, t);
        (popup, popup::rects(popup, top, THEMES.len()))
    }
}

fn row(name: &'static str, each: &Theme, on: bool, t: &Theme) -> Line<'static> {
    let own = Style::default().bg(each.bg);
    let (mark, style) = match on {
        true => (
            " ▸ ",
            Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
        ),
        false => ("   ", Style::default().fg(t.text)),
    };
    let line = Line::from(vec![
        Span::styled(format!("{mark}{name:<22}"), style),
        Span::styled(" pane ", own.fg(each.text)),
        Span::styled("quiet ", own.fg(each.mute)),
        Span::styled(" new ", Style::default().fg(each.on_accent).bg(each.accent)),
        Span::styled(" ● ", own.fg(each.blocked)),
        Span::styled("◐ ", own.fg(each.working)),
        Span::styled("✓ ", own.fg(each.done)),
    ]);
    match on {
        true => line.style(Style::default().bg(t.accent_soft)),
        false => line,
    }
}
