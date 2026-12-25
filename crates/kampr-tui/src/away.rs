//! docs/35 and docs/36 §4–5: what wants an answer, then what every agent did since this desk was last
//! looked at, one after another.

use crate::popup;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use kampr_client::{AwayAgent, AwaySummary, Managed};
use kampr_core::provider::AgentStatus;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Nobody at the keyboard for this long is somebody who was away.
const ABSENCE: i64 = 30 * 60;
/// How far back a desk with nothing remembered looks.
const FIRST: i64 = 8 * 3600;
/// How often the last key pressed is written down.
const NOTED: i64 = 60;
const HOURS: [i64; 3] = [1, 8, 24];
const FILES: usize = 5;
/// Prose wider than this is read across, not down.
const ROOM: usize = 100;

/// When this desk was last looked at, and when it was before the last long absence, by herd.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    seen: BTreeMap<String, i64>,
    since: BTreeMap<String, i64>,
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

/// What was last told of each herd, by its origin, so the page is drawn before anything is asked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Kept(BTreeMap<String, Vec<AwayAgent>>);

impl Kept {
    fn path(config_dir: &Path) -> PathBuf {
        config_dir.join("away.json")
    }

    /// Anything unreadable is as good as nothing kept: the machines are asked either way.
    pub fn load(config_dir: &Path) -> Self {
        std::fs::read(Self::path(config_dir))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, config_dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(config_dir)?;
        let path = Self::path(config_dir);
        crate::replace::whole(&path, &serde_json::to_string(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // It quotes what was said in every session.
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    pub fn of(&self, herd: &str) -> Vec<AwayAgent> {
        self.0.get(herd).cloned().unwrap_or_default()
    }

    pub fn keep(&mut self, herd: &str, agents: Vec<AwayAgent>) {
        self.0.insert(herd.into(), agents);
    }
}

/// An agent's approval (docs/28), as this page asks it.
pub struct Ask {
    pub id: String,
    pub asker: String,
    pub summary: String,
    pub place: String,
}

/// How one agent stands right now, whatever it was told to be doing.
pub struct Standing {
    pub agent: String,
    pub status: AgentStatus,
    /// What it is asking, and the keys that answer.
    pub question: Option<String>,
    pub options: Vec<(String, String)>,
}

pub enum Took {
    Stay,
    Back,
    Open(String),
    Changes { pane: String, dir: String },
    Link { pane: String, url: String },
    Summarise(String),
    Window,
    Decide { id: String, key: char },
    Answer { pane: String, key: char },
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
    asks: Vec<Ask>,
    agents: Vec<AwayAgent>,
    options: HashMap<String, Vec<(String, String)>>,
    waiting: usize,
    trouble: Vec<String>,
    asked: HashSet<String>,
    refused: HashMap<String, String>,
    /// Told of since this was opened, not kept from another time.
    fresh: HashSet<String>,
}

impl Away {
    pub fn new(left: i64, agents: Vec<AwayAgent>) -> Self {
        Self {
            left,
            hours: None,
            at: 0,
            asks: Vec::new(),
            agents,
            options: HashMap::new(),
            waiting: 0,
            trouble: Vec::new(),
            asked: HashSet::new(),
            refused: HashMap::new(),
            fresh: HashSet::new(),
        }
    }

    pub fn since(&self, now: i64) -> i64 {
        self.hours.map_or(self.left, |hours| now - hours * 3600)
    }

    pub fn asking(&mut self, machines: usize, unable: Vec<String>) {
        self.waiting = machines;
        self.trouble = unable
            .into_iter()
            .map(|name| format!("{name} runs a Kampr too old to say"))
            .collect();
    }

    /// One machine's answer, in place of what was last told of it.
    pub fn told(&mut self, node: &str, machine: &str, ack: Managed) {
        self.waiting = self.waiting.saturating_sub(1);
        if !ack.ok {
            let why = ack.message.unwrap_or_default();
            self.trouble.push(format!("{machine} did not say · {why}"));
            return;
        }
        let here = self.picked();
        self.agents
            .retain(|a| a.pane.split_once('/').is_none_or(|(on, _)| on != node));
        let told = ack.agents.unwrap_or_default();
        self.fresh.extend(told.iter().map(|a| a.pane.clone()));
        self.agents.extend(told);
        self.hold(here);
    }

    /// What is asked and how every agent stands as the herd has it now. `standing` leaves out a pane
    /// that has closed.
    pub fn live(&mut self, asks: Vec<Ask>, mut standing: HashMap<String, Standing>) {
        let here = self.picked();
        self.asks = asks;
        self.options.clear();
        self.agents.retain(|a| standing.contains_key(&a.pane));
        let known: HashSet<String> = self.agents.iter().map(|a| a.pane.clone()).collect();
        for (pane, now) in standing.iter().filter(|(pane, _)| !known.contains(*pane)) {
            if now.status == AgentStatus::Blocked {
                self.agents.push(AwayAgent {
                    pane: pane.clone(),
                    agent: now.agent.clone(),
                    state: "asking".into(),
                    ..AwayAgent::default()
                });
            }
        }
        for agent in &mut self.agents {
            let Some(now) = standing.remove(&agent.pane) else {
                continue;
            };
            match (now.status, agent.state.as_str()) {
                (AgentStatus::Blocked, _) => agent.state = "asking".into(),
                (AgentStatus::Working, "asking" | "finished" | "stopped") => agent.state = "working".into(),
                (_, "asking") if now.question.is_some() || self.fresh.contains(&agent.pane) => {}
                (AgentStatus::Working, _) | (_, "stuck" | "stopped" | "finished") => {}
                _ => agent.state = "finished".into(),
            }
            match agent.state == "asking" {
                true => agent.question = now.question.or(agent.question.take()),
                false => agent.question = None,
            }
            if !now.options.is_empty() {
                self.options.insert(agent.pane.clone(), now.options);
            }
        }
        self.hold(here);
    }

    pub fn agents(&self) -> &[AwayAgent] {
        &self.agents
    }

    pub fn settled(&self) -> bool {
        self.waiting == 0 && self.hours.is_none()
    }

    /// What the cursor is on, once it has been moved off the first: until then the first is wherever
    /// the newest question puts it.
    fn picked(&self) -> Option<String> {
        let at = self.at;
        // Something with keys to answer it stays under the cursor whatever arrives, so a key never
        // lands on a question that took its place.
        let answers = |a: &AwayAgent| self.options.contains_key(&a.pane);
        if at == 0 && self.asks.is_empty() && !self.agents.first().is_some_and(answers) {
            return None;
        }
        match self.asks.get(at) {
            Some(ask) => Some(ask.id.clone()),
            None => self.agents.get(at - self.asks.len()).map(|a| a.pane.clone()),
        }
    }

    fn hold(&mut self, here: Option<String>) {
        self.agents
            .sort_by(|a, b| a.rank().cmp(&b.rank()).then_with(|| a.pane.cmp(&b.pane)));
        let ids = self.asks.iter().map(|a| &a.id);
        let mut every = ids.chain(self.agents.iter().map(|a| &a.pane));
        self.at = here.and_then(|id| every.position(|one| *one == id)).unwrap_or(0);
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
        let last = (self.asks.len() + self.agents.len()).saturating_sub(1);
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
            KeyCode::Esc | KeyCode::Char('q') => return Took::Back,
            code => return self.about(code).unwrap_or(Took::Stay),
        }
        Took::Stay
    }

    fn about(&self, code: KeyCode) -> Option<Took> {
        if let Some(ask) = self.asks.get(self.at) {
            return match code {
                KeyCode::Char(key) => Some(Took::Decide {
                    id: ask.id.clone(),
                    key,
                }),
                _ => None,
            };
        }
        let agent = self.agent()?;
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
            KeyCode::Char(key) if self.options.contains_key(&pane) => Took::Answer { pane, key },
            _ => return None,
        })
    }

    fn agent(&self) -> Option<&AwayAgent> {
        self.agents.get(self.at.checked_sub(self.asks.len())?)
    }

    /// A click picks an agent, and one on the agent picked opens it.
    pub fn choose(&mut self, i: usize) -> Took {
        if i == self.at {
            return self.about(KeyCode::Enter).unwrap_or(Took::Stay);
        }
        self.at = i.min((self.asks.len() + self.agents.len()).saturating_sub(1));
        Took::Stay
    }

    pub fn render(
        &self,
        named: &HashMap<String, Named>,
        decides: bool,
        now: i64,
        area: Rect,
        buf: &mut Buffer,
        t: &Theme,
    ) -> (Rect, Vec<Rect>) {
        let room = popup::across(area).min(ROOM);
        let mut lines = Vec::new();
        let mut starts = Vec::new();
        for (i, ask) in self.asks.iter().enumerate() {
            starts.push(lines.len());
            lines.extend(asking(ask, decides, i == self.at, room, t));
            lines.push(Line::default());
        }
        for (i, agent) in self.agents.iter().enumerate() {
            starts.push(lines.len());
            let on = i + self.asks.len() == self.at;
            lines.extend(self.entry(agent, named.get(&agent.pane), on, room, t));
            lines.push(Line::default());
        }
        let quiet = |text: String| Line::from(Span::styled(format!(" {text}"), Style::default().fg(t.mute)));
        match (self.waiting, starts.is_empty()) {
            (0, true) => lines.push(quiet("nothing happened".into())),
            (0, false) => {
                lines.pop();
            }
            (n, _) => lines.push(quiet(format!("asking {n} more {}", plural(n, "machine")))),
        }
        lines.extend(self.trouble.iter().map(|why| quiet(why.clone())));
        let end = starts.get(self.at + 1).map_or(lines.len(), |next| next - 1);
        let title = match self.hours {
            None => format!(
                "What happened · the last {}, since you left",
                long(now - self.left)
            ),
            Some(hours) => format!("What happened · the last {hours}h"),
        };
        let picked = self.agent();
        let has = |on: bool, key: &'static str| if on { key } else { "" };
        let keys = format!(
            " {}{}{}{}{}w window · esc ",
            has(picked.is_some(), "↵ open · "),
            has(
                picked.is_none() && decides && !self.asks.is_empty(),
                "1 allow · 2 always · 3 deny · "
            ),
            has(picked.is_some_and(|a| a.repo.is_some()), "d diff · "),
            has(picked.is_some_and(|a| !a.links.is_empty()), "l link · "),
            has(
                picked.is_some_and(|a| named.get(&a.pane).is_some_and(|n| n.summarises)),
                "s summarise · "
            ),
        );
        let total = lines.len();
        let (page, top) = popup::page(&title, &keys, lines, end.saturating_sub(1), area, buf, t);
        let rows = popup::rects(page, top, total);
        let block = |i: usize| {
            let until = starts.get(i + 1).copied().unwrap_or(total);
            let shown = rows[starts[i]..until].iter().filter(|r| r.height > 0);
            shown.copied().reduce(|a, b| a.union(b)).unwrap_or_default()
        };
        (page, (0..starts.len()).map(block).collect())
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
        let ground = if on { t.accent_soft } else { t.bg };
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
        if let Some(options) = self.options.get(&agent.pane) {
            let chips: Vec<String> = options
                .iter()
                .map(|(key, label)| format!("[{key} {label}]"))
                .collect();
            say(&chips.join("  "), t.accent, 3);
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

fn asking(ask: &Ask, decides: bool, on: bool, room: usize, t: &Theme) -> Vec<Line<'static>> {
    let ground = if on { t.accent_soft } else { t.bg };
    let bold = Style::default().bg(ground).add_modifier(Modifier::BOLD);
    let right = format!("{} · asks you ", ask.place);
    let width = room.saturating_sub(right.chars().count() + 4);
    let asker = cut(&ask.asker, width);
    let mut out = vec![Line::from(vec![
        Span::styled(if on { " ▸ " } else { "   " }, bold.fg(t.accent_hi)),
        Span::styled(format!("{asker:<width$} "), bold.fg(t.text)),
        Span::styled(right, Style::default().bg(ground).fg(t.blocked)),
    ])];
    for line in crate::manage::wrap(&ask.summary, room.saturating_sub(5))
        .into_iter()
        .take(4)
    {
        out.push(Line::from(Span::styled(
            format!("   {line}"),
            Style::default().fg(t.text),
        )));
    }
    if decides {
        out.push(Line::from(Span::styled(
            "   [1 allow]  [2 always]  [3 deny]",
            Style::default().fg(t.accent),
        )));
    }
    out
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
