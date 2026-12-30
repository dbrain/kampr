use super::Pulls;
use super::entries::{Entry, entries};
use super::settings::in_force;
use super::words::{clean, cut, name, reason, review};
use crate::convo::stamps::day;
use crate::popup;
use crate::sidebar::ago;
use crate::theme::Theme;
use kampr_client::{Pull, PullAccount, PullList};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::HashMap;

const INDENT: &str = "     ";
const LOGIN: &str =
    "On the machine to read them from, install GitHub's gh and run: gh auth login · then r asks again";
const SSO: &str = "On one of those machines run: gh auth refresh · and let the organisation in where the browser asks · then r asks again";

/// What the page is drawn among.
pub struct Around {
    pub connected: bool,
    /// The node connected to still answers `prs.list`.
    pub lists: bool,
    pub writes: bool,
    pub automates: bool,
    pub note: Option<String>,
    pub machines: HashMap<String, String>,
    /// What each session is called, and where it is.
    pub sessions: HashMap<String, String>,
    pub now: i64,
}

impl Around {
    /// The sessions with its branch checked out that this client knows.
    pub(super) fn open<'a>(&'a self, pull: &Pull) -> Vec<(&'a String, &'a String)> {
        let panes = pull.panes.iter();
        panes
            .filter_map(|pane| self.sessions.get_key_value(pane))
            .collect()
    }
}

pub(crate) fn said(text: &str, tone: Color, room: usize) -> Vec<Line<'static>> {
    let wrapped = crate::manage::wrap(text, room.saturating_sub(1)).into_iter();
    wrapped
        .map(|text| Line::from(Span::styled(format!(" {text}"), Style::default().fg(tone))))
        .collect()
}

impl Pulls {
    pub fn render(&self, around: &Around, area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        let room = popup::across(area);
        let mut lines = self.standing(around, room, t);
        let list = self.list.iter();
        let entries: Vec<Entry> = list.flat_map(|l| entries(l, &self.open, around.writes)).collect();
        let at = self.cursor(&entries.iter().filter_map(Entry::stop).collect::<Vec<_>>());
        let mut stops = Vec::new();
        let mut keys = String::new();
        for entry in &entries {
            let on = entry.stop().is_some() && stops.len() == at;
            let from = lines.len();
            match entry {
                Entry::Head {
                    title, count, open, ..
                } => {
                    lines.push(Line::default());
                    lines.push(heading(title, *count, *open, on, t));
                }
                Entry::Pull(pull) => lines.extend(self.row(pull, on, around, room, t)),
                Entry::Unsent(more) => lines.extend(said(&format!("    and {more} more"), t.mute, room)),
                Entry::Set { name, mode } => lines.push(set(name, mode, on, room, t)),
            }
            if on {
                keys = match entry {
                    Entry::Head { .. } => "↵ fold or open · ".into(),
                    Entry::Pull(pull) => {
                        let goes = !around.open(pull).is_empty();
                        let keys = [
                            Some("↵ open · "),
                            goes.then_some("g go to its session · "),
                            around.writes.then_some("s settings · "),
                            around.automates.then_some("a automate · "),
                        ];
                        keys.into_iter().flatten().collect()
                    }
                    _ => "↵ change · ".into(),
                };
            }
            if entry.stop().is_some() {
                let blank = usize::from(matches!(entry, Entry::Head { .. }));
                stops.push(from + blank..lines.len());
            }
        }
        let end = stops.get(at).map_or(0, |lines| lines.end - 1);
        let keys = format!(" {keys}r ask again · esc ");
        let (page, top) = popup::page("Pull requests", &keys, lines, end, area, buf, t);
        if let Some(settings) = &self.settings {
            return settings.render(area, buf, t);
        }
        if let Some(going) = &self.going {
            return going.render(area, buf, t);
        }
        (page, popup::blocks(page, top, stops))
    }

    /// How old it is, what went wrong, and which logins it is not the whole of.
    fn standing(&self, around: &Around, room: usize, t: &Theme) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        let mut say = |text: &str, tone: Color| out.extend(said(text, tone, room));
        let age = self.list.as_ref().map(|list| ago(list.at, around.now));
        match (&age, self.ask.waiting()) {
            (Some(age), true) => say(&format!("as GitHub had it {age} · asking again…"), t.mute),
            (Some(age), false) => say(&format!("as GitHub had it {age}"), t.mute),
            (None, true) => say("asking…", t.mute),
            (None, false) => {}
        }
        if !around.connected {
            say("not connected · it is asked for again once this is", t.blocked);
        } else if !around.lists {
            say(
                "the node this is connected to does not list pull requests",
                t.blocked,
            );
        } else if let Some(why) = self.ask.trouble() {
            say(&format!("not answered · {}", clean(why)), t.blocked);
        }
        if let Some(note) = &around.note {
            say(&clean(note), t.accent);
        }
        let Some(list) = &self.list else { return out };
        for account in &list.accounts {
            for line in troubles(account, &around.machines) {
                say(&line, t.blocked);
            }
        }
        if list.accounts.iter().any(|account| !account.blocked.is_empty()) {
            say(SSO, t.dim);
        }
        if let Some(why) = nothing(list) {
            say(why, t.text);
        }
        if list.accounts.is_empty() {
            say(LOGIN, t.dim);
        }
        out
    }

    fn row(&self, pull: &Pull, on: bool, around: &Around, room: usize, t: &Theme) -> Vec<Line<'static>> {
        let ground = Style::default().bg(if on { t.accent_soft } else { t.bg });
        let name = cut(&name(pull), room.saturating_sub(5));
        let left = room.saturating_sub(INDENT.len() + Span::raw(name.as_str()).width() + 2);
        let weight = match pull.loud {
            true => ground.add_modifier(Modifier::BOLD),
            false => ground,
        };
        let mut out = vec![Line::from(vec![
            Span::styled(if on { " ▸ " } else { "   " }, ground.fg(t.accent_hi)),
            Span::styled(if pull.loud { "● " } else { "  " }, ground.fg(t.blocked)),
            Span::styled(name, weight.fg(t.accent)),
            Span::styled(format!("  {}", cut(&pull.title, left)), weight.fg(t.text)),
        ])];
        out.extend(flow(facts(pull, t), room, t));
        let mut quiet = |text: &str| {
            let text = cut(text, room.saturating_sub(INDENT.len()));
            out.push(Line::from(Span::styled(
                format!("{INDENT}{text}"),
                Style::default().fg(t.mute),
            )));
        };
        if let Some(bot) = &pull.bot {
            let when = bot.when.map(|at| format!(" · {}", day(at))).unwrap_or_default();
            quiet(&format!("{}, a bot, commented{when}", bot.who));
        }
        match &around.open(pull)[..] {
            [] => {}
            [(_, name)] => quiet(&format!("open in {}", clean(name))),
            all => quiet(&format!("open in {} sessions", all.len())),
        }
        if let Some(list) = self.list.as_ref().filter(|_| on && around.writes) {
            quiet(&in_force(&pull.repo, &list.notify));
        }
        out
    }
}

fn nothing(list: &PullList) -> Option<&'static str> {
    if list.accounts.is_empty() {
        return Some("No machine in this herd has gh logged in");
    }
    let empty = list.prs.is_empty() && list.more.values().all(|more| *more == 0);
    empty.then_some("Nothing needs you, and nothing of yours is open")
}

fn troubles(account: &PullAccount, machines: &HashMap<String, String>) -> Vec<String> {
    let login = match account.host.as_str() {
        "" | "github.com" => account.login.clone(),
        host => format!("{} at {host}", account.login),
    };
    let blocked = account.blocked.iter();
    let mut out: Vec<String> = blocked
        .map(|name| format!("{name} needs SSO on every machine logged in as {login}"))
        .collect();
    if let Some(trouble) = &account.trouble {
        let machine = machines.get(&account.node).unwrap_or(&account.node);
        out.push(format!("{login} on {} · {trouble}", clean(machine)));
    }
    out
}

fn facts(pull: &Pull, t: &Theme) -> Vec<(String, Color)> {
    let mut out: Vec<(String, Color)> = reason(pull).map(|why| (why, t.dim)).into_iter().collect();
    match pull.checks.as_deref() {
        Some("fail") => out.push(("checks failing".into(), t.blocked)),
        Some("pending") => out.push(("checks running".into(), t.working)),
        _ => {}
    }
    if let Some(review) = review(pull) {
        let tone = match pull.review.as_deref() {
            Some("approved") => t.done,
            Some("changes") => t.blocked,
            _ => t.dim,
        };
        out.push((review.to_string(), tone));
    }
    if !["", "open", pull.why.as_str()].contains(&pull.state.as_str()) {
        out.push((pull.state.clone(), t.mute));
    }
    out
}

/// The facts on as few lines as hold them.
fn flow(facts: Vec<(String, Color)>, room: usize, t: &Theme) -> Vec<Line<'static>> {
    let room = room.saturating_sub(INDENT.len());
    let mut lines: Vec<(usize, Vec<Span<'static>>)> = Vec::new();
    for (fact, tone) in facts {
        let fact = Span::styled(cut(&fact, room), Style::default().fg(tone));
        match lines.last_mut() {
            Some((used, spans)) if *used + 3 + fact.width() <= room => {
                *used += 3 + fact.width();
                spans.extend([Span::styled(" · ", Style::default().fg(t.mute)), fact]);
            }
            _ => lines.push((fact.width(), vec![Span::raw(INDENT), fact])),
        }
    }
    lines.into_iter().map(|(_, spans)| Line::from(spans)).collect()
}

pub(crate) fn heading(title: &str, count: usize, open: Option<bool>, on: bool, t: &Theme) -> Line<'static> {
    let ground = Style::default().bg(if on { t.accent_soft } else { t.bg });
    let fold = match open {
        Some(true) => "▾ ",
        Some(false) => "▸ ",
        None => "",
    };
    Line::from(vec![
        Span::styled(
            format!(" {fold}{title}"),
            ground.fg(t.text).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {count} "), ground.fg(t.mute)),
    ])
}

fn set(name: &str, mode: &str, on: bool, room: usize, t: &Theme) -> Line<'static> {
    let ground = Style::default().bg(if on { t.accent_soft } else { t.bg });
    let mode = clean(mode);
    let left = room.saturating_sub(INDENT.len() + mode.chars().count() + 3);
    Line::from(vec![
        Span::styled(if on { " ▸   " } else { INDENT }, ground.fg(t.accent_hi)),
        Span::styled(cut(&clean(name), left), ground.fg(t.text)),
        Span::styled(format!(" · {mode}"), ground.fg(t.mute)),
    ])
}
