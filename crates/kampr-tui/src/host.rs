use crate::theme::Theme;
use crate::{popup, resume};
use crossterm::event::{KeyCode, KeyEvent};
use kampr_core::wire::NodeEntry;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::cell::{Cell, RefCell};

pub enum Took {
    Stay,
    Close,
    /// A session there now.
    Quick,
    New,
    Claude,
    Muffit,
    Resume(String),
    ResumeAll,
    /// Asked to run a command that has not been on screen whole.
    Unread,
    Dismiss(String),
    DismissAll,
    /// Folds or unfolds what there is to resume.
    Fold,
    InstallMcp,
    FocusMachine,
    Tags,
    Files,
    Ports,
    Automate,
}

/// What a host offers beyond `New…`: a Claude with no terminal where the node runs headless
/// Claude, a muffit session where it serves a daemon's, and the programs it kept to resume after a reboot.
pub struct Offers<'a> {
    pub claude: bool,
    pub muffit: bool,
    pub mcp: bool,
    pub tags: bool,
    pub files: bool,
    pub ports: bool,
    pub autos: bool,
    pub records: &'a [resume::Record],
    pub folded: bool,
}

pub struct HostMenu {
    pub node: String,
    at: usize,
    /// The record last drawn with nothing of it cut, the only one `enter` runs.
    read: RefCell<Option<String>>,
    /// `R` or `X` was pressed, and the same again resumes or dismisses them all.
    sure: Option<char>,
    /// The key last pressed whose row was out of sight, brought into it in place of the record.
    look: Option<char>,
    /// The keys whose rows were last drawn.
    seen: RefCell<Vec<char>>,
    picked_seen: Cell<bool>,
}

pub fn reach(node: &NodeEntry) -> String {
    let mut parts = vec![match (node.is_serving(), node.kind.as_str()) {
        (false, _) => "offline".to_string(),
        (true, "local") => "this machine".to_string(),
        (true, kind) => format!("{kind} node"),
    }];
    if let Some(ms) = node.rtt_ms.filter(|_| node.is_serving()) {
        parts.push(format!("{ms:.0} ms ping"));
    }
    parts.extend(node.trouble().map(str::to_string));
    parts.join(" · ")
}

/// The rows that make something: the key, the word and the note.
fn entries(offers: &Offers<'_>) -> Vec<(char, &'static str, &'static str)> {
    [
        ('n', "New session", "a shell, now", true),
        ('N', "New…", "a command, an agent, a worktree", true),
        (
            'f',
            "Focus on this machine",
            "only it in the sidebar, until cleared",
            true,
        ),
        ('b', "Browse its files", "", offers.files),
        ('p', "Ports and addresses", "what it is serving", offers.ports),
        ('c', "Claude without a terminal", "", offers.claude),
        ('u', "muffit session", "", offers.muffit),
        (
            'i',
            "Install Kampr MCP into Claude",
            "lets Claude run things on the herd",
            offers.mcp,
        ),
        (
            't',
            "Tags",
            "words #tag finds it and its sessions by",
            offers.tags,
        ),
        ('a', "Automate", "rules about this machine", offers.autos),
    ]
    .into_iter()
    .filter(|(.., on)| *on)
    .map(|(key, what, note, _)| (key, what, note))
    .collect()
}

impl HostMenu {
    pub fn new(node: &str) -> Self {
        Self {
            node: node.into(),
            at: 0,
            read: RefCell::default(),
            sure: None,
            look: None,
            seen: RefCell::default(),
            picked_seen: Cell::new(false),
        }
    }

    pub fn key(&mut self, key: KeyEvent, offers: &Offers<'_>) -> Took {
        let shown = match offers.folded {
            true => &[],
            false => offers.records,
        };
        self.at = self.at.min(shown.len().saturating_sub(1));
        let picked = shown.get(self.at);
        let sure = std::mem::take(&mut self.sure);
        self.look = None;
        if let KeyCode::Char(c) = key.code
            && entries(offers).iter().any(|(key, ..)| *key == c)
            && !self.seen.borrow().contains(&c)
        {
            self.look = Some(c);
            return Took::Stay;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('.') | KeyCode::Char('m') => Took::Close,
            KeyCode::Char('n') => Took::Quick,
            KeyCode::Char('N') => Took::New,
            KeyCode::Char('f') => Took::FocusMachine,
            KeyCode::Char('b') if offers.files => Took::Files,
            KeyCode::Char('p') if offers.ports => Took::Ports,
            KeyCode::Char('c') if offers.claude => Took::Claude,
            KeyCode::Char('u') if offers.muffit => Took::Muffit,
            KeyCode::Char('i') if offers.mcp => Took::InstallMcp,
            KeyCode::Char('t') if offers.tags => Took::Tags,
            KeyCode::Char('a') if offers.autos => Took::Automate,
            KeyCode::Up => {
                self.at = self.at.saturating_sub(1);
                Took::Stay
            }
            KeyCode::Down => {
                self.at = (self.at + 1).min(shown.len().saturating_sub(1));
                Took::Stay
            }
            KeyCode::Enter | KeyCode::Char('x') if !self.picked_seen.get() => Took::Stay,
            KeyCode::Enter => match picked {
                Some(r) if r.shell || self.read.borrow().as_ref() == Some(&r.id) => {
                    Took::Resume(r.id.clone())
                }
                Some(_) => Took::Unread,
                None => Took::Stay,
            },
            KeyCode::Char('x') => picked.map_or(Took::Stay, |r| Took::Dismiss(r.id.clone())),
            KeyCode::Char('R') if sure == Some('R') => Took::ResumeAll,
            KeyCode::Char('X') if sure == Some('X') => Took::DismissAll,
            KeyCode::Char(c @ ('R' | 'X')) => {
                self.sure = (!shown.is_empty()).then_some(c);
                Took::Stay
            }
            KeyCode::Char('r') if !offers.records.is_empty() => Took::Fold,
            _ => Took::Stay,
        }
    }

    pub fn render(
        &self,
        node: Option<&NodeEntry>,
        offers: &Offers<'_>,
        area: Rect,
        buf: &mut Buffer,
        t: &Theme,
    ) {
        let name = node.map_or(self.node.as_str(), |n| n.name.as_str());
        let mut lines = vec![
            Line::from(Span::styled(
                node.map(reach).unwrap_or_else(|| "not in the herd".into()),
                Style::default().fg(t.dim),
            )),
            Line::default(),
        ];
        let first = lines.len();
        let entries = entries(offers);
        lines.extend(entries.iter().map(|(key, what, note)| {
            let mut spans = vec![
                Span::styled(
                    format!(" {key} "),
                    Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(*what, Style::default().fg(t.text)),
            ];
            if !note.is_empty() {
                spans.push(Span::styled(format!("  {note}"), Style::default().fg(t.mute)));
            }
            Line::from(spans)
        }));
        let keys = match offers.records {
            [] => " n new · N more · esc close ".to_string(),
            all if self.sure == Some('R') => format!(" R again resumes all {} ", all.len()),
            all if self.sure == Some('X') => format!(" X again dismisses all {} ", all.len()),
            _ if offers.folded => " r show · esc close ".to_string(),
            _ => " enter resume · R all · x dismiss · X all · r hide · esc close ".to_string(),
        };
        let (width, height) = popup::inside(area);
        let mut chosen = self.resumes(offers, width, height, &mut lines, t);
        if let Some(i) = entries.iter().position(|(key, ..)| Some(*key) == self.look) {
            chosen = first + i;
            lines[chosen] = std::mem::take(&mut lines[chosen]).style(Style::default().bg(t.accent_soft));
            *self.read.borrow_mut() = None;
        }
        self.picked_seen.set(self.look.is_none() && height > 0);
        let shown = popup::shown(0, chosen, height);
        let seen = entries
            .iter()
            .enumerate()
            .filter(|(i, _)| shown.contains(&(first + i)));
        *self.seen.borrow_mut() = seen.map(|(_, (key, ..))| *key).collect();
        popup::draw(name, &keys, lines, chosen, area, buf, t);
    }

    /// The line to keep in sight: the last of the picked record's, so that all of it is.
    fn resumes(
        &self,
        offers: &Offers<'_>,
        width: usize,
        height: usize,
        lines: &mut Vec<Line<'static>>,
        t: &Theme,
    ) -> usize {
        *self.read.borrow_mut() = None;
        let n = offers.records.len();
        if n == 0 {
            return 0;
        }
        lines.push(Line::default());
        let dim = Style::default().fg(t.dim);
        let mark = if offers.folded { "▸" } else { "▾" };
        lines.push(Line::from(Span::styled(
            format!("{mark} resume after reboot · {n}"),
            dim,
        )));
        if offers.folded {
            return 0;
        }
        let at = self.at.min(n - 1);
        let rows = resume::window(n, at);
        for i in rows.clone() {
            let line = offers.records[i].line(crate::app::unix_now());
            lines.push(Line::from(Span::styled(
                format!(
                    "{} {}",
                    if i == at { "▸" } else { " " },
                    crate::sidebar::elide(&line, width.saturating_sub(2))
                ),
                match i == at {
                    true => Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
                    false => Style::default().fg(t.text),
                },
            )));
        }
        if n > rows.len() {
            lines.push(Line::from(Span::styled(
                format!("  … {} more", n - rows.len()),
                Style::default().fg(t.mute),
            )));
        }
        let picked = &offers.records[at];
        let whole = picked.whole(width.saturating_sub(4));
        if whole.len() <= height {
            *self.read.borrow_mut() = Some(picked.id.clone());
        }
        lines.extend(
            whole
                .into_iter()
                .map(|line| Line::from(Span::styled(format!("    {line}"), dim))),
        );
        lines.len() - 1
    }
}
