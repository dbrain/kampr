use crate::alert::Delivery;
use crate::theme::Theme;
use kampr_client::admin::Change;
use kampr_client::{Role, Session, State};
use kampr_core::wire::Decision;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::{Value, json};
use std::time::Duration;

/// What the rows are made of beyond what the panel asked for itself.
pub struct Seen<'a> {
    pub state: &'a State,
    pub session: &'a Session,
    pub now: i64,
    pub toast: (Delivery, Duration),
    pub theme: Theme,
    pub width: usize,
}

/// What this device may ask for. Before the node has greeted it that is not known to be less than
/// everything, and the node's own answer settles it.
pub(crate) fn role(state: &State) -> Role {
    match state.hello {
        Some(_) => state.role,
        None => Role::Full,
    }
}

impl Seen<'_> {
    pub fn full(&self) -> bool {
        role(self.state) == Role::Full
    }

    pub fn machine(&self, id: &str) -> String {
        self.state
            .herd
            .node(id)
            .map_or_else(|| id.to_string(), |node| node.name.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// A change, and what to say once the node has made it.
    Change(Change, String),
    Manage(Value),
    Approve(String, Decision),
    Mint(Role),
    InviteMachine,
    Copy(String),
    Tag(String),
    Qr,
    Unfold(String),
}

impl Act {
    pub(super) fn tags(node: &str, typed: &str) -> Self {
        Self::Manage(json!({ "op": "herd.tags", "node": node, "tags": crate::manage::words(typed) }))
    }
}

pub(super) struct Pick {
    pub key: char,
    pub word: &'static str,
    /// The question a pick that takes something away is asked under.
    pub sure: Option<String>,
    pub act: Act,
}

impl Pick {
    pub fn new(key: char, word: &'static str, act: Act) -> Self {
        Self {
            key,
            word,
            sure: None,
            act,
        }
    }

    pub fn sure(self, question: String) -> Self {
        Self {
            sure: Some(question),
            ..self
        }
    }
}

/// Lines that belong together, picked as one where there is something to do to them.
pub(super) struct Row {
    pub lines: Vec<Line<'static>>,
    pub picks: Vec<Pick>,
}

pub(super) fn picked(rows: &[Row]) -> impl Iterator<Item = &Row> {
    rows.iter().filter(|row| !row.picks.is_empty())
}

impl Row {
    pub fn text(lines: Vec<Line<'static>>) -> Self {
        Self {
            lines,
            picks: Vec::new(),
        }
    }

    pub fn picks(self, picks: Vec<Pick>) -> Self {
        Self { picks, ..self }
    }

    pub fn head(text: &str, seen: &Seen<'_>) -> Self {
        let style = Style::default()
            .fg(seen.theme.accent)
            .add_modifier(Modifier::BOLD);
        Self::text(vec![
            Line::default(),
            Line::from(Span::styled(text.to_string(), style)),
        ])
    }

    pub fn note(text: &str, seen: &Seen<'_>) -> Self {
        Self::text(wrapped(text, seen.theme.mute, seen))
    }

    pub fn warn(text: &str, seen: &Seen<'_>) -> Self {
        Self::text(wrapped(text, seen.theme.blocked, seen))
    }

    /// A name and what stands beside it, with the rest of what is known under it.
    pub fn named(name: &str, beside: &str, facts: &str, seen: &Seen<'_>) -> Self {
        let t = &seen.theme;
        let mut lines = vec![Line::from(vec![
            Span::styled(
                name.to_string(),
                Style::default().fg(t.text).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  {beside}"), Style::default().fg(t.accent)),
        ])];
        if !facts.is_empty() {
            lines.extend(wrapped(facts, t.dim, seen));
        }
        Self::text(lines)
    }

    pub fn fact(label: &str, value: &str, seen: &Seen<'_>) -> Self {
        let t = &seen.theme;
        let lines = crate::manage::wrap(value, seen.width.saturating_sub(LABEL + 1));
        Self::text(
            lines
                .into_iter()
                .enumerate()
                .map(|(i, line)| {
                    let label = if i == 0 { label } else { "" };
                    Line::from(vec![
                        Span::styled(format!("{label:<LABEL$} "), Style::default().fg(t.mute)),
                        Span::styled(line, Style::default().fg(t.text)),
                    ])
                })
                .collect(),
        )
    }

    /// Why a list is not here: still asked for, or refused.
    pub fn absent<T>(asked: &super::Asked<T>, seen: &Seen<'_>) -> Vec<Self> {
        match asked {
            super::Asked::Waiting => vec![Self::note("asking the node…", seen)],
            super::Asked::Refused(why) => vec![Self::warn(why, seen)],
            super::Asked::Here(_) => Vec::new(),
        }
    }
}

const LABEL: usize = 10;

pub(super) fn wrapped(text: &str, tone: Color, seen: &Seen<'_>) -> Vec<Line<'static>> {
    crate::manage::wrap(text, seen.width)
        .into_iter()
        .map(|line| Line::from(Span::styled(line, Style::default().fg(tone))))
        .collect()
}

pub(super) fn facts(parts: impl IntoIterator<Item = Option<String>>) -> String {
    let parts = parts.into_iter().flatten().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(" · ")
}

/// How long is left until `at`.
pub(super) fn left(at: i64, now: i64) -> String {
    match (at - now).max(0) {
        s if s < 3600 => format!("{}m", (s / 60).max(1)),
        s if s < 172_800 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86_400),
    }
}
