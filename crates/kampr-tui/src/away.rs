//! docs/34: what every agent did since this desk was last looked at, one after another.

use crate::popup;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use kampr_client::{AwayAgent, AwaySummary, Managed};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Nobody at the keyboard for this long is somebody who was away.
const ABSENCE: i64 = 30 * 60;
/// How far back a desk with nothing remembered looks.
const FIRST: i64 = 8 * 3600;
/// How often the last key pressed is written down.
const NOTED: i64 = 60;
const HOURS: [i64; 3] = [1, 8, 24];
const FILES: usize = 5;

/// When this desk was last looked at, and when it was before the last long absence, by herd.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    seen: BTreeMap<String, i64>,
    since: BTreeMap<String, i64>,
    pub offer: bool,
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            seen: BTreeMap::new(),
            since: BTreeMap::new(),
            offer: true,
        }
    }
}

pub struct Looked {
    /// They had been away, since this.
    pub back: Option<i64>,
    pub keep: bool,
}

impl Seen {
    pub fn look(&mut self, herd: &str, now: i64) -> Looked {
        let last = self.seen.get(herd).copied();
        let back = last.filter(|last| now - last >= ABSENCE);
        if let Some(since) = back {
            self.since.insert(herd.into(), since);
        }
        let keep = last.is_none_or(|last| now - last >= NOTED);
        if keep {
            self.seen.insert(herd.into(), now);
        }
        Looked { back, keep }
    }

    pub fn since(&self, herd: &str, now: i64) -> i64 {
        self.since.get(herd).copied().unwrap_or(now - FIRST)
    }
}

pub enum Took {
    Stay,
    Back,
    Open(String),
    Changes { pane: String, dir: String },
    Link { pane: String, url: String },
    Summarise(String),
    Window,
    Offer,
}

/// Where a pane is, as the herd names it.
pub struct Named {
    pub title: String,
    pub machine: String,
    pub summarises: bool,
}

pub struct Away {
    pub left: i64,
    /// Hours back from now, in place of since they left.
    hours: Option<i64>,
    at: usize,
    agents: Vec<AwayAgent>,
    waiting: usize,
    trouble: Vec<String>,
    asked: HashSet<String>,
    refused: HashMap<String, String>,
}

impl Away {
    pub fn new(left: i64) -> Self {
        Self {
            left,
            hours: None,
            at: 0,
            agents: Vec::new(),
            waiting: 0,
            trouble: Vec::new(),
            asked: HashSet::new(),
            refused: HashMap::new(),
        }
    }

    pub fn since(&self, now: i64) -> i64 {
        self.hours.map_or(self.left, |hours| now - hours * 3600)
    }

    pub fn asking(&mut self, machines: usize, unable: Vec<String>) {
        self.agents.clear();
        self.at = 0;
        self.waiting = machines;
        self.trouble = unable
            .into_iter()
            .map(|name| format!("{name} runs a Kampr too old to say"))
            .collect();
    }

    pub fn told(&mut self, machine: &str, ack: Managed) {
        self.waiting = self.waiting.saturating_sub(1);
        if !ack.ok {
            let why = ack.message.unwrap_or_default();
            self.trouble.push(format!("{machine} did not say · {why}"));
        }
        let here = self
            .agents
            .get(self.at)
            .map(|a| a.pane.clone())
            .filter(|_| self.at > 0);
        self.agents.extend(ack.agents.unwrap_or_default());
        self.agents.sort_by_key(AwayAgent::rank);
        self.at = here
            .and_then(|pane| self.agents.iter().position(|a| a.pane == pane))
            .unwrap_or(0);
    }

    pub fn summarising(&mut self, pane: &str) {
        self.refused.remove(pane);
        self.asked.insert(pane.into());
    }

    pub fn summarised(&mut self, pane: &str, ack: Managed) {
        self.asked.remove(pane);
        match ack.summary {
            Some(summary) => {
                if let Some(agent) = self.agents.iter_mut().find(|a| a.pane == pane) {
                    agent.summary = Some(summary);
                }
            }
            None => {
                self.refused.insert(pane.into(), ack.message.unwrap_or_default());
            }
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Took {
        let last = self.agents.len().saturating_sub(1);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.at = self.at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.at = (self.at + 1).min(last),
            KeyCode::Home => self.at = 0,
            KeyCode::End => self.at = last,
            KeyCode::Char('w') => {
                self.hours = match self.hours {
                    None => Some(HOURS[0]),
                    Some(now) => HOURS.into_iter().find(|h| *h > now),
                };
                return Took::Window;
            }
            KeyCode::Char('r') => return Took::Window,
            KeyCode::Char('o') => return Took::Offer,
            KeyCode::Esc | KeyCode::Char('q') => return Took::Back,
            code => return self.about(code).unwrap_or(Took::Stay),
        }
        Took::Stay
    }

    fn about(&self, code: KeyCode) -> Option<Took> {
        let agent = self.agents.get(self.at)?;
        let pane = agent.pane.clone();
        Some(match code {
            KeyCode::Enter => Took::Open(pane),
            KeyCode::Char('d') => Took::Changes {
                pane,
                dir: agent.repo.as_ref()?.root.clone(),
            },
            KeyCode::Char('l') => Took::Link {
                pane,
                url: agent.links.first()?.url.clone(),
            },
            KeyCode::Char('s') if !self.asked.contains(&pane) => Took::Summarise(pane),
            _ => return None,
        })
    }

    /// A click picks an agent, and one on the agent picked opens it.
    pub fn choose(&mut self, i: usize) -> Took {
        if i == self.at {
            return self.about(KeyCode::Enter).unwrap_or(Took::Stay);
        }
        self.at = i.min(self.agents.len().saturating_sub(1));
        Took::Stay
    }

    pub fn render(
        &self,
        named: &HashMap<String, Named>,
        offer: bool,
        now: i64,
        area: Rect,
        buf: &mut Buffer,
        t: &Theme,
    ) -> (Rect, Vec<Rect>) {
        let room = popup::inside(area).0;
        let mut lines = Vec::new();
        let mut starts = Vec::new();
        for (i, agent) in self.agents.iter().enumerate() {
            starts.push(lines.len());
            lines.extend(self.entry(agent, named.get(&agent.pane), i == self.at, room, t));
            lines.push(Line::default());
        }
        let quiet = |text: String| Line::from(Span::styled(format!(" {text}"), Style::default().fg(t.mute)));
        match (self.waiting, self.agents.is_empty()) {
            (0, true) => lines.push(quiet("no agent did anything".into())),
            (0, false) => {
                lines.pop();
            }
            (n, _) => lines.push(quiet(format!("asking {n} more {}", plural(n, "machine")))),
        }
        lines.extend(self.trouble.iter().map(|why| quiet(why.clone())));
        let end = starts.get(self.at + 1).map_or(lines.len(), |next| next - 1);
        let title = match self.hours {
            None => format!("while you were away · {}", long(now - self.left)),
            Some(hours) => format!("the last {hours}h"),
        };
        let picked = self.agents.get(self.at);
        let has = |on: bool, key: &'static str| if on { key } else { "" };
        let keys = format!(
            " ↵ open{}{}{} · w window · o offer {} · esc ",
            has(picked.is_some_and(|a| a.repo.is_some()), " · d diff"),
            has(picked.is_some_and(|a| !a.links.is_empty()), " · l link"),
            has(
                picked.is_some_and(|a| named.get(&a.pane).is_some_and(|n| n.summarises)),
                " · s summarise"
            ),
            if offer { "on" } else { "off" },
        );
        let total = lines.len();
        let (popup, top) = popup::draw(&title, &keys, lines, end.saturating_sub(1), area, buf, t);
        let rows = popup::rects(popup, top, total);
        let block = |i: usize| {
            let until = starts.get(i + 1).copied().unwrap_or(total);
            let shown = rows[starts[i]..until].iter().filter(|r| r.height > 0);
            shown.copied().reduce(|a, b| a.union(b)).unwrap_or_default()
        };
        (popup, (0..starts.len()).map(block).collect())
    }

    fn entry(
        &self,
        agent: &AwayAgent,
        named: Option<&Named>,
        on: bool,
        room: usize,
        t: &Theme,
    ) -> Vec<Line<'static>> {
        let (state, tone) = standing(agent, t);
        let title = named.map_or(agent.agent.as_str(), |n| n.title.as_str());
        let machine = named.map_or("", |n| n.machine.as_str());
        let right = match agent.busy {
            0..60 => format!("{machine} · {state} "),
            busy => format!("{machine} · {state} · worked {} ", long(busy)),
        };
        let width = room.saturating_sub(right.chars().count() + 4);
        let title = cut(title, width);
        let ground = if on { t.accent_soft } else { t.surface };
        let bold = Style::default().bg(ground).add_modifier(Modifier::BOLD);
        let mut out = vec![Line::from(vec![
            Span::styled(if on { " ▸ " } else { "   " }, bold.fg(t.accent_hi)),
            Span::styled(format!("{title:<width$} "), bold.fg(t.text)),
            Span::styled(right, Style::default().bg(ground).fg(tone)),
        ])];
        let mut say = |text: &str, tone: Color, most: usize| {
            let mut wrapped = crate::manage::wrap(text, room.saturating_sub(5));
            if wrapped.len() > most {
                wrapped.truncate(most);
                if let Some(last) = wrapped.last_mut() {
                    last.push('…');
                }
            }
            let line = |text| Line::from(Span::styled(format!("   {text}"), Style::default().fg(tone)));
            out.extend(wrapped.into_iter().map(line));
        };
        if let Some(asked) = &agent.asked {
            let more = match agent.asks {
                0 | 1 => String::new(),
                n => format!("  (+{} more)", n - 1),
            };
            say(&format!("“{asked}”{more}"), t.mute, 2);
        }
        match (&agent.summary, &agent.did) {
            (Some(summary), _) => {
                say(&summary.text, t.text, 8);
                say(&cost(summary), t.mute, 1);
            }
            (None, Some(did)) => say(did, t.text, 5),
            (None, None) => {}
        }
        if let Some(question) = &agent.question {
            say(&format!("asking · {question}"), t.blocked, 4);
        }
        if let Some(trouble) = &agent.trouble {
            say(trouble, t.blocked, 2);
        }
        let facts = facts(agent);
        if !facts.is_empty() {
            say(&facts, t.dim, 2);
        }
        for link in &agent.links {
            say(&link.url, if link.pr { t.accent } else { t.mute }, 1);
        }
        if on {
            for file in agent.files.iter().take(FILES) {
                say(
                    &format!("{} +{} −{}", file.path, file.added, file.removed),
                    t.mute,
                    1,
                );
            }
            let more = (agent.changed as usize).saturating_sub(FILES);
            if more > 0 {
                say(&format!("and {more} more"), t.mute, 1);
            }
        }
        if self.asked.contains(&agent.pane) {
            say("asking Claude, on that machine's plan…", t.accent, 1);
        } else if let Some(why) = self.refused.get(&agent.pane) {
            say(&format!("no summary · {why}"), t.blocked, 2);
        } else if on && agent.summary.is_none() && named.is_some_and(|n| n.summarises) {
            say(
                "s asks a small Claude model to sum it up, on that machine's plan",
                t.mute,
                1,
            );
        }
        out
    }
}

fn standing(agent: &AwayAgent, t: &Theme) -> (String, Color) {
    match agent.state.as_str() {
        "asking" => ("needs you".into(), t.blocked),
        "stuck" => match agent.quiet.filter(|_| agent.trouble.is_none()) {
            Some(quiet) => (format!("stuck? silent {}", long(quiet)), t.blocked),
            None => ("stuck".into(), t.blocked),
        },
        "working" => ("still working".into(), t.working),
        "finished" => ("finished".into(), t.done),
        other => (other.into(), t.idle),
    }
}

fn facts(agent: &AwayAgent) -> String {
    let mut out = Vec::new();
    if agent.changed > 0 {
        let count = |of: fn(&kampr_client::away::AwayFile) -> u32| agent.files.iter().map(of).sum::<u32>();
        let changed = agent.changed as usize;
        let (added, removed) = (count(|f| f.added), count(|f| f.removed));
        out.push(format!(
            "{changed} {} +{added} −{removed}",
            plural(changed, "file")
        ));
    }
    if let Some(repo) = &agent.repo {
        let branch = repo.branch.as_deref().unwrap_or("no branch");
        if repo.committed > 0 {
            let commits = plural(repo.committed, "commit");
            out.push(format!("{} {commits} on {branch}", repo.committed));
        }
        if repo.uncommitted > 0 && agent.changed > 0 {
            out.push(format!("{} uncommitted", repo.uncommitted));
        }
    }
    if agent.workers > 0 {
        out.push(format!(
            "{} {}",
            agent.workers,
            plural(agent.workers as usize, "worker")
        ));
    }
    out.join(" · ")
}

fn cost(summary: &AwaySummary) -> String {
    let tokens = summary.tokens_in + summary.tokens_out;
    format!(
        "{} · {tokens} tokens · ${:.4} at list price",
        summary.model, summary.usd
    )
}

fn plural(count: usize, one: &str) -> String {
    match count {
        1 => one.into(),
        _ => format!("{one}s"),
    }
}

fn cut(text: &str, most: usize) -> String {
    match text.chars().count() > most {
        true => text.chars().take(most.saturating_sub(1)).chain(['…']).collect(),
        false => text.into(),
    }
}

pub fn long(seconds: i64) -> String {
    match seconds.max(0) {
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
        s => format!("{}d {}h", s / 86_400, s % 86_400 / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coming_back_after_a_long_absence_opens_the_window_where_they_left() {
        let mut seen = Seen::default();
        let start = 1_000_000;
        assert_eq!(seen.since("herd", start), start - FIRST);
        assert!(seen.look("herd", start).keep);
        assert!(!seen.look("herd", start + 10).keep, "one write a minute");
        let soon = seen.look("herd", start + ABSENCE - 1);
        assert_eq!(soon.back, None);
        let left = start + ABSENCE - 1;
        assert_eq!(seen.look("herd", left + ABSENCE).back, Some(left));
        assert_eq!(seen.look("herd", left + ABSENCE + 60).back, None);
        assert_eq!(seen.since("herd", left + ABSENCE + 90), left);
        assert_eq!(seen.look("other", left).back, None, "each herd is its own");
    }
}
