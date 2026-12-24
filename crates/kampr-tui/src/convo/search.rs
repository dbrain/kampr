//! Searching the transcript, which is not the scrollback.
//!
//! `find` searches what herdr retains of what was *drawn* on a pane and answers in rows; this
//! searches what the harness *recorded* and answers in turns, which outlives any number of
//! `clear`s. The node is asked because a conversation opens on a page of the newest turns and
//! pages backwards only as the reader reaches the top — so a client searching what it holds is
//! searching that page, and cannot know by how much its count is short.

use crate::find::{Prompt, Typing};
use crate::popup;
use crate::theme::Theme;
use kampr_core::wire::ConvoMatch;
use ratatui::style::Style;
use ratatui::text::Line;

use super::clip;
use super::stamps::when;

#[derive(Debug, Default)]
pub struct Search {
    prompt: Option<Prompt>,
    result: Option<Result>,
    listed: bool,
}

#[derive(Debug)]
struct Result {
    pane: String,
    query: String,
    matches: Vec<ConvoMatch>,
    total: u32,
    at: usize,
    /// Whether the node answered. A search this client ran over the turns it holds says `so far`,
    /// because a count that covers the page the reader opened on must never read as though it
    /// covered the conversation.
    whole: bool,
    /// Nothing has come back yet, which is the one state silence cannot be told from.
    waiting: bool,
    /// Opened on a turn found from outside the conversation, which no page of has arrived.
    landing: bool,
}

pub enum Took {
    Ignored,
    Consumed,
    /// Run this over the pane's transcript.
    Search(String),
}

impl Search {
    pub fn open(&mut self) {
        self.prompt = Some(Prompt::new(false));
    }

    pub fn paste(&mut self, line: &str) -> bool {
        Prompt::paste(&mut self.prompt, line)
    }

    pub fn key(&mut self, key: crossterm::event::KeyEvent) -> Took {
        let Some(prompt) = self.prompt.as_mut() else {
            return Took::Ignored;
        };
        match prompt.key(key) {
            Typing::Changed => Took::Consumed,
            Typing::Cancelled => {
                self.prompt = None;
                Took::Consumed
            }
            Typing::Run(query) => {
                self.prompt = None;
                Took::Search(query)
            }
        }
    }

    /// The question is out and the answer is not in. The row says so rather than reading as a
    /// search that found nothing.
    pub fn asking(&mut self, pane: &str, query: &str) {
        self.result = Some(Result {
            pane: pane.into(),
            query: query.into(),
            matches: Vec::new(),
            total: 0,
            at: 0,
            whole: true,
            waiting: true,
            landing: false,
        });
    }

    /// Stands on a turn found from outside the conversation, before any of it is here.
    pub fn stand(&mut self, pane: &str, query: &str, hit: ConvoMatch) {
        self.result = Some(Result {
            pane: pane.into(),
            query: query.into(),
            matches: vec![hit],
            total: 1,
            at: 0,
            whole: true,
            waiting: false,
            landing: true,
        });
    }

    /// The words of a turn stood on and not yet gone to, once.
    pub fn landing(&mut self, pane: &str) -> Option<String> {
        let result = self.result.as_mut().filter(|r| r.pane == pane && r.landing)?;
        result.landing = false;
        Some(result.query.clone())
    }

    pub fn found(&mut self, pane: &str, query: &str, matches: Vec<ConvoMatch>, total: u32, whole: bool) {
        let stood = self
            .result
            .as_ref()
            .filter(|r| r.pane == pane && r.query == query && !r.waiting)
            .and_then(|r| r.matches.get(r.at));
        let at = match stood {
            None => 0,
            Some(stood) => match matches.iter().position(|hit| hit.turn == stood.turn) {
                Some(at) => at,
                // Words apart, or older than the ones listed: the turn that was opened stands.
                None => return,
            },
        };
        self.result = Some(Result {
            pane: pane.into(),
            query: query.into(),
            total,
            at,
            matches,
            whole,
            waiting: false,
            landing: false,
        });
    }

    pub fn close(&mut self) {
        self.prompt = None;
        self.result = None;
        self.listed = false;
    }

    /// The hits as a list, or as the one line again.
    pub fn list(&mut self) {
        self.listed = !self.listed;
    }

    /// The words standing over this pane, which its transcript lights.
    pub fn words(&self, pane: &str) -> Option<&str> {
        let result = self.result.as_ref().filter(|r| r.pane == pane && !r.waiting)?;
        Some(&result.query)
    }

    fn rows(result: &Result, width: usize, t: &Theme) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        for (n, hit) in result.matches.iter().enumerate() {
            let picked = n == result.at;
            let who = if hit.role == "user" { "you" } else { "agent" };
            let mut said = vec![who.to_string()];
            said.extend(hit.at.as_deref().and_then(when));
            if hit.hits > 1 {
                said.push(format!("{}×", hit.hits));
            }
            said.push(match hit.from_end {
                0 => "newest".to_string(),
                back => format!("{back} back"),
            });
            let mark = if picked { "▸ " } else { "  " };
            let ink = if picked { t.accent_hi } else { t.dim };
            lines.push(Line::styled(
                format!("{mark}{}", said.join(" · ")),
                Style::default().fg(ink),
            ));
            let text = clip(hit.text.trim(), width.saturating_sub(4));
            lines.push(Line::styled(format!("    {text}"), Style::default().fg(t.text)));
        }
        let counted = result.matches.len() as u32;
        let covers = match (result.whole, result.total > counted) {
            (true, true) => format!("the newest {counted} of {} found", result.total),
            (true, false) => "the whole transcript was searched".to_string(),
            (false, _) => "only the turns held here were searched".to_string(),
        };
        lines.push(Line::styled(covers, Style::default().fg(t.mute)));
        lines
    }

    /// Where the search is standing, without moving it.
    pub fn at(&self, pane: &str) -> Option<&ConvoMatch> {
        let result = self.result.as_ref().filter(|r| r.pane == pane)?;
        result.matches.get(result.at)
    }

    /// **`None` rather than a wrap-around when there is nothing to step.** A search that matched
    /// nothing and a search that has not come back yet both leave the operator pressing `n` at
    /// nothing, and the row is what tells them apart.
    pub fn step(&mut self, pane: &str, forward: bool) -> Option<&ConvoMatch> {
        let result = self.result.as_mut().filter(|r| r.pane == pane)?;
        let n = result.matches.len();
        if n == 0 {
            return None;
        }
        result.at = match forward {
            true => (result.at + 1) % n,
            false => (result.at + n - 1) % n,
        };
        result.matches.get(result.at)
    }

    /// The one row this surface has: the prompt while a query is being typed, the standing result
    /// after. `None` is a surface with nothing to say, which leaves the row to whatever else the
    /// chrome wanted it for.
    pub fn line(&self, pane: Option<&str>) -> Option<String> {
        if let Some(prompt) = &self.prompt {
            return Some(prompt.line());
        }
        let result = self.result.as_ref().filter(|r| Some(r.pane.as_str()) == pane)?;
        if result.waiting {
            return Some(format!("{} · searching the transcript…", result.query));
        }
        if result.matches.is_empty() {
            return Some(match result.whole {
                true => format!("{} · nothing in this transcript", result.query),
                false => format!("{} · nothing in the turns held here", result.query),
            });
        }
        // `total` is every matching turn the node counted; `matches` is the capped list it sent,
        // so a search of four hundred says four hundred and steps through the ones it has.
        let listed = result.matches.len();
        let of = match (result.whole, result.total as usize > listed) {
            (true, true) => format!("{} of {} (first {listed})", result.at + 1, result.total),
            (true, false) => format!("{} of {}", result.at + 1, result.total),
            (false, _) => format!("{} of {} so far", result.at + 1, result.total),
        };
        let text = result.matches[result.at].text.trim();
        Some(format!(
            "{} · {of} · n/N step · l list · esc done · {text}",
            result.query
        ))
    }

    pub fn render(
        &self,
        buf: &mut ratatui::buffer::Buffer,
        area: ratatui::layout::Rect,
        pane: Option<&str>,
        t: &Theme,
    ) {
        use ratatui::text::Span;
        use ratatui::widgets::{Clear, Paragraph, Widget};
        let Some(text) = self.line(pane) else { return };
        if area.height == 0 || area.width == 0 {
            return;
        }
        if let Some(result) = self
            .result
            .as_ref()
            .filter(|r| self.listed && Some(r.pane.as_str()) == pane && !r.matches.is_empty())
        {
            let over = ratatui::layout::Rect {
                height: area.height - 1,
                ..area
            };
            let rows = Self::rows(result, popup::inside(over).0, t);
            let keys = " n/N or ↑↓ step · l the line · enter done ";
            popup::draw(&result.query, keys, rows, result.at * 2 + 1, over, buf, t);
        }
        let row = ratatui::layout::Rect {
            x: area.x,
            y: area.y + area.height - 1,
            width: area.width,
            height: 1,
        };
        Clear.render(row, buf);
        Paragraph::new(Line::from(Span::styled(
            format!(" transcript · {text}"),
            Style::default().fg(t.accent).bg(t.accent_soft),
        )))
        .style(Style::default().bg(t.accent_soft))
        .render(row, buf);
    }
}
