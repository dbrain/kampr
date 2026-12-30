//! How a branch's pull request is drawn: a line over its changes, and a page of its own.

use super::pull::{Item, PullView, Standing};
use super::pull_message::{did, found, place};
use super::{Files, Seen};
use crate::pulls::cut;
use crate::sidebar::ago;
use crate::syntax::{Fold, flow};
use crate::theme::Theme;
use kampr_client::branch_pull::{BranchPull, PullSaid};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Good,
    Bad,
    Busy,
    Quiet,
}

impl Mood {
    pub fn hue(self, t: &Theme) -> Color {
        match self {
            Self::Good => t.done,
            Self::Bad => t.blocked,
            Self::Busy => t.working,
            Self::Quiet => t.dim,
        }
    }
}

/// What is said of it over the changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Github {
    Has {
        title: String,
        facts: Vec<(String, Mood)>,
    },
    /// Why nobody knows.
    Trouble(String),
}

fn facts(pull: &BranchPull) -> Vec<(String, Mood)> {
    let mut facts = Vec::new();
    if !matches!(pull.state.as_str(), "" | "open") {
        facts.push((pull.state.clone(), Mood::Quiet));
    }
    match pull.review.as_deref() {
        Some("approved") => facts.push(("approved".into(), Mood::Good)),
        Some("changes") => facts.push(("changes asked for".into(), Mood::Bad)),
        Some("required") => facts.push(("needs a review".into(), Mood::Quiet)),
        _ => {}
    }
    let more = pull.more.get("failing").map_or(0, |more| *more as usize);
    match pull.failing.len() + more {
        0 if pull.checks.as_deref() == Some("fail") => facts.push(("checks failing".into(), Mood::Bad)),
        0 => {}
        1 => facts.push(("1 check failing".into(), Mood::Bad)),
        n => facts.push((format!("{n} checks failing"), Mood::Bad)),
    }
    match pull.threads.iter().filter(|thread| !thread.resolved).count() {
        0 => {}
        n => facts.push((format!("{n} unresolved"), Mood::Bad)),
    }
    if pull.pending > 0 {
        facts.push((format!("{} running", pull.pending), Mood::Busy));
    }
    facts
}

fn who(said: &PullSaid) -> String {
    match said.bot {
        true => format!("{}, a bot", said.who),
        false => said.who.clone(),
    }
}

impl Standing {
    pub fn line(&self) -> Option<Github> {
        match (&self.pull, self.ask.trouble()) {
            (Some(pull), _) => Some(Github::Has {
                title: format!("#{} {}", pull.number, pull.title),
                facts: facts(pull),
            }),
            (None, Some(why)) => Some(Github::Trouble(format!("GitHub · {why}"))),
            (None, None) => None,
        }
    }

    /// The line under the page's name.
    pub fn said(&self, now: i64) -> String {
        let branch = &self.of.1;
        let asked = match (&self.pull, self.ask.trouble()) {
            (_, Some(why)) => format!("not answered · {why}"),
            (Some(pull), None) => format!("as GitHub had it {}", ago(pull.at, now)),
            (None, None) if self.ask.waiting() => "asking GitHub…".into(),
            (None, None) => "it has no pull request".into(),
        };
        format!("{branch} · {asked}")
    }
}

struct Rows<'a> {
    rows: Vec<(Option<usize>, Line<'static>)>,
    items: Vec<Item>,
    width: usize,
    t: &'a Theme,
}

impl Rows<'_> {
    fn blank(&mut self) {
        self.rows.push((None, Line::default()));
    }

    fn head(&mut self, title: &str, count: usize) {
        let bold = Style::default().fg(self.t.text).add_modifier(Modifier::BOLD);
        let count = Span::styled(format!("  {count}"), Style::default().fg(self.t.mute));
        self.rows.push((
            None,
            Line::from(vec![Span::styled(title.to_owned(), bold), count]),
        ));
    }

    fn at(&self, item: Item) -> Option<usize> {
        self.items.iter().position(|i| *i == item)
    }

    /// The first line of one that is picked or not.
    fn one(&mut self, item: Item, on: &Standing, name: &str, beside: &str) {
        let t = self.t;
        let (mark, hue) = match on.picked(item) {
            Some(true) => ("☑ ", t.done),
            Some(false) => ("☐ ", t.mute),
            None => ("", t.mute),
        };
        let name = cut(name, self.width.saturating_sub(2));
        let line = Line::from(vec![
            Span::styled(mark, Style::default().fg(hue)),
            Span::styled(name, Style::default().fg(t.accent).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {beside}"), Style::default().fg(t.mute)),
        ]);
        self.rows.push((self.at(item), line));
    }

    fn under(&mut self, item: Item, text: &str, hue: Color) {
        let at = self.at(item);
        let width = self.width.saturating_sub(3);
        for line in text.lines() {
            let run = [Span::styled(line, Style::default().fg(hue))];
            for row in flow(&run, width, Fold::Words) {
                let row = [vec![Span::raw("  ")], row].concat();
                self.rows.push((at, Line::from(row)));
            }
        }
    }

    fn labelled(&mut self, item: Item, label: &str, (said, hue): (String, Color)) {
        let run = [
            Span::styled(format!("{label}  "), Style::default().fg(self.t.accent)),
            Span::styled(said, Style::default().fg(hue)),
        ];
        let at = self.at(item);
        let rows = flow(&run, self.width, Fold::Words).into_iter();
        self.rows.extend(rows.map(|row| (at, Line::from(row))));
    }

    fn thread(&mut self, i: usize, pull: &BranchPull, on: &Standing) {
        let (item, thread) = (Item::Thread(i), &pull.threads[i]);
        let removed = (thread.side == "old").then_some("removed");
        let outdated = thread.outdated.then_some("outdated");
        let beside: Vec<&str> = removed.into_iter().chain(outdated).collect();
        self.one(item, on, &place(thread), &beside.join(" · "));
        for said in &thread.said {
            self.under(item, &format!("{}: {}", who(said), said.text), self.t.text);
        }
        self.blank();
    }

    fn more(&mut self, count: Option<&u32>) {
        if let Some(count) = count.filter(|count| **count > 0) {
            let said = format!("and {count} more on GitHub");
            let mute = Style::default().fg(self.t.mute);
            self.rows.push((None, Line::styled(said, mute)));
            self.blank();
        }
    }

    fn page(&mut self, pull: &BranchPull, on: &Standing, resolved: bool) {
        let t = self.t;
        let bold = Style::default().fg(t.text).add_modifier(Modifier::BOLD);
        let title = [Span::styled(format!("#{} {}", pull.number, pull.title), bold)];
        let title = flow(&title, self.width, Fold::Words).into_iter();
        self.rows.extend(title.map(|row| (None, Line::from(row))));
        let mut standing = vec![(format!("by {}", pull.author), Mood::Quiet)];
        standing.extend(facts(pull));
        if pull.passed > 0 {
            standing.push((format!("{} passed", pull.passed), Mood::Good));
        }
        let standing: Vec<Span> = standing
            .into_iter()
            .enumerate()
            .flat_map(|(i, (fact, mood))| {
                let dot = Span::styled(if i == 0 { "" } else { " · " }, Style::default().fg(t.mute));
                [dot, Span::styled(fact, Style::default().fg(mood.hue(t)))]
            })
            .collect();
        let standing = flow(&standing, self.width, Fold::Words).into_iter();
        self.rows.extend(standing.map(|row| (None, Line::from(row))));
        self.blank();
        if !pull.failing.is_empty() {
            self.head("Failing checks", pull.failing.len());
        }
        for (i, check) in pull.failing.iter().enumerate() {
            self.one(Item::Check(i), on, &check.name, "");
            self.under(Item::Check(i), &found(check), t.text);
            self.blank();
        }
        self.more(pull.more.get("failing"));
        let threads = self.items.clone().into_iter().filter_map(|item| match item {
            Item::Thread(i) => Some(i),
            _ => None,
        });
        let (settled, open): (Vec<usize>, Vec<usize>) = threads.partition(|i| pull.threads[*i].resolved);
        if !open.is_empty() {
            self.head("Unresolved", open.len());
        }
        open.into_iter().for_each(|i| self.thread(i, pull, on));
        self.more(pull.more.get("threads"));
        if !pull.said.is_empty() {
            self.head("Reviews", pull.said.len());
        }
        for (i, review) in pull.said.iter().enumerate() {
            let bot = if review.said.bot { "a bot" } else { "" };
            self.one(Item::Review(i), on, &did(review), bot);
            self.under(Item::Review(i), &review.said.text, t.text);
            self.blank();
        }
        self.more(pull.more.get("said"));
        if let Some(at) = self.at(Item::Resolved) {
            let count = pull.threads.iter().filter(|thread| thread.resolved).count();
            let fold = if resolved { "▾" } else { "▸" };
            let head = Span::styled(format!("{fold} Resolved"), bold);
            let count = Span::styled(format!("  {count}"), Style::default().fg(t.mute));
            self.rows.push((Some(at), Line::from(vec![head, count])));
            self.blank();
        }
        settled.into_iter().for_each(|i| self.thread(i, pull, on));
        let nothing = pull.failing.is_empty() && pull.threads.is_empty() && pull.said.is_empty();
        if nothing {
            let quiet = Style::default().fg(t.dim);
            let said = "Nobody has said anything of it, and no check has failed";
            self.rows.push((None, Line::styled(said, quiet)));
            self.blank();
        }
    }
}

impl Files {
    pub(super) fn draw_pull(&mut self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let agent = self.agent().map(|agent| agent.said());
        let on = &self.git.pulling.on;
        let Some(Seen::Pull(view)) = self.places.last_mut().map(|place| &mut place.seen) else {
            return;
        };
        if view.reading.is_some() {
            return draw_message(view, agent, area, buf, t);
        }
        let items = on.items(view.resolved);
        view.at = view.at.min(items.len() - 1);
        let mut rows = Rows {
            rows: Vec::new(),
            items,
            width: usize::from(area.width).saturating_sub(3),
            t,
        };
        if let Some(pull) = &on.pull {
            rows.page(pull, on, view.resolved);
        }
        let note = match on.note.lines().next() {
            None => ("m writes something after it".into(), t.mute),
            Some(first) if on.note.lines().count() > 1 => (format!("{first} …"), t.text),
            Some(first) => (first.to_owned(), t.text),
        };
        rows.labelled(Item::Note, "and", note);
        let to = match agent {
            Some(agent) => (agent, t.text),
            None => (
                "no agent is at work in this repository: a picks one".into(),
                t.mute,
            ),
        };
        rows.labelled(Item::Agent, "send to", to);
        let rows = rows.rows;
        let room = usize::from(area.height);
        let on = |row: &(Option<usize>, Line)| row.0 == Some(view.at);
        let first = rows.iter().position(on).unwrap_or(0);
        let last = rows.iter().rposition(on).unwrap_or(0);
        // What is over the first of them is only seen from it.
        let from = if view.at == 0 { 0 } else { view.top };
        view.top = crate::popup::shown(from, last, room).start.min(first);
        view.rows = rows.iter().skip(view.top).map(|(item, _)| *item).collect();
        for ((item, line), y) in rows.into_iter().skip(view.top).zip(area.y..area.bottom()) {
            let on = item == Some(view.at);
            let row = Rect { y, height: 1, ..area };
            buf.set_style(row, Style::default().bg(if on { t.raise } else { t.bg }));
            buf.set_string(
                area.x,
                y,
                if on { "▌" } else { " " },
                Style::default().fg(t.accent),
            );
            buf.set_line(area.x + 2, y, &line, area.width.saturating_sub(2));
        }
    }
}

/// All of it, as it goes.
fn draw_message(view: &mut PullView, agent: Option<String>, area: Rect, buf: &mut Buffer, t: &Theme) {
    let Some(reading) = view.reading.as_mut() else {
        return;
    };
    let to = match agent {
        Some(agent) => format!("This goes to {agent}"),
        None => "Nobody to send it to: esc, then a picks one".into(),
    };
    buf.set_stringn(
        area.x + 1,
        area.y,
        to,
        area.width.saturating_sub(2).into(),
        Style::default().fg(t.accent),
    );
    let width = usize::from(area.width).saturating_sub(4);
    let ink = Style::default().fg(t.text);
    let rows = reading.text.split('\n');
    let rows: Vec<Vec<Span>> = rows
        .flat_map(|line| flow(&[Span::styled(line, ink)], width, Fold::Words))
        .collect();
    let room = usize::from(area.height).saturating_sub(3).max(1);
    reading.top = reading.top.min(rows.len().saturating_sub(room));
    let below = rows.len().saturating_sub(reading.top + room);
    let shown = rows.into_iter().skip(reading.top).take(room);
    for (row, y) in shown.zip(area.y + 2..area.bottom()) {
        buf.set_line(area.x + 2, y, &Line::from(row), area.width.saturating_sub(4));
    }
    if below > 0 {
        let said = format!("{below} more below");
        buf.set_string(
            area.x + 1,
            area.bottom() - 1,
            said,
            Style::default().fg(t.accent_hi),
        );
    }
}
