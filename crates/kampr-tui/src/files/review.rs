//! The comments written on an agent's work: kept here, listed, and sent to it as one message.

use super::form::{About, Form};
use super::load::Which;
use super::picker::{Choice, Of as Picking, Picker};
use super::wire::join;
use super::{Ask, Files, Say, Seen};
use crate::diff::Span as Lines;
use crate::review::{Comment, Draft, Side};
use crate::syntax::{Fold, flow};
use crate::theme::Theme;
use crossterm::event::KeyCode;
use kampr_client::git::Reading;
use kampr_core::provider::AgentStatus;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

/// How many of a comment's lines are quoted in the list.
const QUOTED: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Comment(usize),
    Note,
    Agent,
}

#[derive(Default)]
pub struct ReviewView {
    at: usize,
    top: usize,
    /// The item each row on screen is of.
    rows: Vec<Option<usize>>,
}

pub(super) struct Agent {
    pane: String,
    name: String,
    detail: String,
    here: bool,
    /// In the top directory of it, rather than somewhere below.
    top: bool,
    asking: bool,
}

impl Agent {
    pub fn said(&self) -> String {
        format!("{} · {}", self.name, self.detail)
    }
}

fn items(draft: &Draft) -> Vec<Item> {
    let comments = (0..draft.comments.len()).map(Item::Comment);
    comments.chain([Item::Note, Item::Agent]).collect()
}

impl Files {
    pub(super) fn draft(&self) -> Draft {
        self.of().map(|of| self.git.reviews.of(&of)).unwrap_or_default()
    }

    fn change_draft(&mut self, with: impl FnOnce(&mut Draft)) {
        let Some(of) = self.of() else {
            return self.note("still reading the repository");
        };
        if let Err(why) = self.git.reviews.write(&of, with) {
            self.note(format!("not kept on this desk: {why}"));
        }
        self.tell_patches();
    }

    /// Lays what has been said and read over the diffs that are up.
    pub(super) fn tell_patches(&mut self) {
        let Some(of) = self.of() else { return };
        let draft = self.git.reviews.of(&of);
        for place in &mut self.places {
            let root = match &place.ask {
                Ask::Changes { root, .. } | Ask::Made { root, .. } => root,
                _ => continue,
            };
            let Seen::Patch(view) = &mut place.seen else {
                continue;
            };
            if *root != of.root {
                continue;
            }
            let paths = view.files().iter().map(|f| f.path.as_str()).enumerate();
            let read = paths
                .filter(|(i, path)| {
                    let patch = view.patch_of(*i).unwrap_or_default();
                    self.git.reviews.is_read(&of, path, patch)
                })
                .map(|(i, _)| i)
                .collect();
            view.told(read, draft.comments.clone());
        }
    }

    pub(super) fn tick_read(&mut self, file: usize, read: bool) {
        let Some(of) = self.of() else { return };
        let Some(Seen::Patch(view)) = self.places.last().map(|place| &place.seen) else {
            return;
        };
        let path = view.files()[file].path.clone();
        let patch = view.patch_of(file).unwrap_or_default().to_owned();
        if let Err(why) = self.git.reviews.tick(&of, &path, &patch, read) {
            self.note(format!("not kept on this desk: {why}"));
        }
    }

    pub(super) fn open_review(&mut self) {
        match self.root() {
            Some(root) if self.of().is_some() => self.go(Ask::Review(root)),
            _ => self.note("still reading the repository"),
        }
    }

    pub(super) fn comment_on(&mut self, lines: Lines) {
        let comment = Comment {
            path: lines.path,
            side: lines.side,
            first: lines.first,
            last: lines.last,
            text: lines.text,
            said: String::new(),
        };
        let title = format!("comment on {}", comment.place());
        self.git.form = Some(Form::new(
            About::Comment(comment),
            title,
            vec![("", String::new())],
        ));
    }

    pub(super) fn edit_comment(&mut self, at: usize) {
        let draft = self.draft();
        let Some(comment) = draft.comments.get(at) else {
            return;
        };
        let title = format!("comment on {}", comment.place());
        self.git.form = Some(Form::new(
            About::Edit(at),
            title,
            vec![("", comment.said.clone())],
        ));
    }

    fn edit_note(&mut self) {
        let note = self.draft().note;
        self.git.form = Some(Form::new(About::Note, "of all of it", vec![("", note)]));
    }

    pub(super) fn keep_comment(&mut self) {
        let Some(form) = self.git.form.take() else { return };
        let said = form.text(0);
        match form.about {
            About::Comment(_) if said.is_empty() => {}
            About::Comment(comment) => {
                self.change_draft(|draft| draft.comments.push(Comment { said, ..comment }))
            }
            About::Edit(at) if said.is_empty() => self.drop_comment(at),
            About::Edit(at) => self.change_draft(|draft| {
                if let Some(comment) = draft.comments.get_mut(at) {
                    comment.said = said;
                }
            }),
            About::Note => self.change_draft(|draft| draft.note = said),
            About::PullNote => self.keep_pull_note(said),
            About::Commit { .. } | About::Pr { .. } => {}
        }
        if let Some(Seen::Patch(view)) = self.view() {
            view.step_out();
        }
    }

    fn drop_comment(&mut self, at: usize) {
        self.change_draft(|draft| {
            if at < draft.comments.len() {
                draft.comments.remove(at);
            }
        });
    }

    /// The agents a review can go to, the one at work in this repository first.
    fn agents(&self) -> Vec<Agent> {
        let Some(root) = self.root() else {
            return Vec::new();
        };
        let state = self.git.client.state();
        let inside = |cwd: &str| {
            let rest = cwd.strip_prefix(root.trim_end_matches('/'));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let mut agents: Vec<Agent> = state
            .herd
            .panes
            .iter()
            .filter(|pane| pane.exited.is_none())
            .filter_map(|pane| {
                let agent = pane.agent.clone()?;
                let node = state.herd.node(&pane.node_id);
                let machine = node.map_or(pane.node_id.as_str(), |n| n.name.as_str());
                let title = pane.label.clone().or_else(|| pane.workspace.clone());
                let word = match pane.agent_status {
                    AgentStatus::Blocked => "asking something",
                    AgentStatus::Working => "working",
                    AgentStatus::Done => "done",
                    AgentStatus::Idle => "idle",
                    AgentStatus::Unknown => "",
                };
                let detail = [title.as_deref().unwrap_or_default(), machine, word];
                let detail: Vec<&str> = detail.into_iter().filter(|part| !part.is_empty()).collect();
                Some(Agent {
                    pane: pane.id.clone(),
                    name: agent,
                    detail: detail.join(" · "),
                    top: pane.cwd.as_deref() == Some(root.as_str()),
                    here: pane.node_id == self.node && pane.cwd.as_deref().is_some_and(inside),
                    asking: pane.agent_status == AgentStatus::Blocked,
                })
            })
            .collect();
        agents.sort_by_key(|agent| (!agent.here, !agent.top));
        agents
    }

    /// The one picked, or the only guess worth making: one that is at work here.
    pub(super) fn agent(&self) -> Option<Agent> {
        let picked = self.git.agent.as_deref();
        self.agents().into_iter().find(|agent| match picked {
            Some(pane) => agent.pane == pane,
            None => agent.here,
        })
    }

    pub(super) fn pick_agent(&mut self) {
        let choices: Vec<Choice> = self
            .agents()
            .into_iter()
            .map(|agent| Choice {
                id: agent.pane,
                label: agent.name,
                detail: match agent.here {
                    true => format!("{} · in this repository", agent.detail),
                    false => agent.detail,
                },
            })
            .collect();
        if choices.is_empty() {
            return self.note("no agent is running anywhere");
        }
        self.git.picker = Some(Picker::new(Picking::Agent, "send it to", choices));
    }

    fn send_review(&mut self) {
        let Some(of) = self.of() else { return };
        let draft = self.git.reviews.of(&of);
        if draft == Draft::default() {
            return self.note("nothing has been written yet");
        }
        if let Some(pane) = self.addressee() {
            let text = draft.message(&of.branch);
            self.says.push(Say::Review { pane, text });
        }
    }

    /// The pane it goes to, or nothing with what is in the way said.
    pub(super) fn addressee(&mut self) -> Option<String> {
        let Some(agent) = self.agent() else {
            self.pick_agent();
            return None;
        };
        if agent.asking {
            self.note(format!("{} is asking something: answer that first", agent.name));
            return None;
        }
        if !self.git.client.connected() {
            self.note("not connected, so it is kept here");
            return None;
        }
        Some(agent.pane)
    }

    /// The agent has it, so it is not this desk's any more.
    pub fn review_sent(&mut self) {
        if self.reads_message() {
            return self.message_sent();
        }
        self.change_draft(|draft| *draft = Draft::default());
        if matches!(self.here().map(|place| &place.ask), Some(Ask::Review(_))) {
            self.back();
        }
    }

    fn review_item(&self) -> Option<Item> {
        match self.here().map(|place| &place.seen) {
            Some(Seen::Review(view)) => items(&self.draft()).get(view.at).copied(),
            _ => None,
        }
    }

    pub(super) fn review_step(&mut self, by: isize) {
        let last = items(&self.draft()).len() - 1;
        if let Some(Seen::Review(view)) = self.view() {
            view.at = view.at.min(last).saturating_add_signed(by).min(last);
        }
    }

    pub(super) fn review_key(&mut self, code: KeyCode) {
        match (code, self.review_item()) {
            (KeyCode::Char('m'), _) => self.edit_note(),
            (KeyCode::Char('a'), _) => self.pick_agent(),
            (KeyCode::Char('s' | 'S'), _) => self.send_review(),
            (KeyCode::Char('e'), Some(Item::Comment(at))) => self.edit_comment(at),
            (KeyCode::Char('x' | 'X'), Some(Item::Comment(at))) => {
                self.drop_comment(at);
                self.review_step(0);
            }
            (KeyCode::Char('x' | 'X'), Some(Item::Note)) => self.change_draft(|draft| draft.note.clear()),
            (KeyCode::Enter, Some(item)) => self.review_open(item),
            (KeyCode::Char('e'), Some(item)) => self.review_open(item),
            _ => {}
        }
    }

    fn review_open(&mut self, item: Item) {
        match item {
            Item::Note => self.edit_note(),
            Item::Agent => self.pick_agent(),
            Item::Comment(at) => {
                let draft = self.draft();
                let Some((comment, root)) = draft.comments.get(at).cloned().zip(self.root()) else {
                    return;
                };
                let path = join(&root, &comment.path);
                let repo = self.known();
                let changed = repo.is_some_and(|r| {
                    let of = |c: &&kampr_client::git::Change| {
                        c.path == comment.path || c.orig.as_ref() == Some(&comment.path)
                    };
                    r.changes.iter().find(of).is_some_and(|c| c.staged != "?")
                });
                let reading = Reading::default();
                // What is not among the changes any more has been committed since, or was when it was read.
                let committed = repo.is_some_and(|r| super::repo::since(r).is_some());
                self.go(match (changed, committed) {
                    (true, _) => Ask::Changes {
                        root,
                        paths: vec![path],
                        which: Which::All,
                        reading,
                    },
                    (false, true) => Ask::Made {
                        root,
                        sha: None,
                        reading,
                    },
                    (false, false) => Ask::File {
                        path,
                        line: Some(comment.first),
                    },
                });
                if let Some(place) = self.places.last_mut() {
                    place.goal = Some(comment);
                }
            }
        }
    }

    pub(super) fn review_click(&mut self, row: u16) {
        let Some(Seen::Review(view)) = self.view() else {
            return;
        };
        let Some(Some(at)) = view.rows.get(usize::from(row)).copied() else {
            return;
        };
        view.at = at;
        if let Some(item) = self.review_item() {
            self.review_open(item);
        }
    }

    pub(super) fn draw_review(&mut self, area: Rect, buf: &mut Buffer, t: &Theme) {
        let draft = self.draft();
        let agent = self.agent();
        let width = usize::from(area.width);
        let Some(Seen::Review(view)) = self.view() else {
            return;
        };
        view.at = view.at.min(draft.comments.len() + 1);
        let mut rows: Vec<(Option<usize>, Line<'static>)> = Vec::new();
        let ink = |hue| Style::default().fg(hue);
        for (i, comment) in draft.comments.iter().enumerate() {
            let removed = if comment.side == Side::Old {
                "  removed"
            } else {
                ""
            };
            rows.push((
                Some(i),
                Line::from(vec![
                    Span::styled(comment.place(), ink(t.accent).add_modifier(Modifier::BOLD)),
                    Span::styled(removed, ink(t.blocked)),
                ]),
            ));
            let quoted = comment
                .text
                .lines()
                .take(QUOTED)
                .map(|line| (line, t.dim, Fold::From(0)));
            let more = comment.text.lines().count() > QUOTED;
            let more = more.then_some(("…", t.mute, Fold::From(0)));
            let said = comment.said.lines().map(|line| (line, t.text, Fold::Words));
            for (line, hue, fold) in quoted.chain(more).chain(said) {
                let run = Span::styled(line, ink(hue));
                let flowed = flow(&[run], width.saturating_sub(4), fold);
                rows.extend(flowed.into_iter().map(|row| (Some(i), Line::from(row))));
            }
            rows.push((None, Line::default()));
        }
        if draft.comments.is_empty() {
            rows.push((
                None,
                Line::styled("no comments: m on a line of a diff writes one", ink(t.mute)),
            ));
            rows.push((None, Line::default()));
        }
        let labelled = |label: &str, said: String, hue| {
            let run = [
                Span::styled(format!("{label}  "), ink(t.accent)),
                Span::styled(said, ink(hue)),
            ];
            flow(&run, width.saturating_sub(4), Fold::Words)
        };
        let count = draft.comments.len();
        let note = match draft.note.lines().next() {
            None => ("m writes one".to_owned(), t.mute),
            Some(first) if draft.note.lines().count() > 1 => (format!("{first} …"), t.text),
            Some(first) => (first.to_owned(), t.text),
        };
        let note = labelled("overall", note.0, note.1);
        rows.extend(note.into_iter().map(|row| (Some(count), Line::from(row))));
        let to = match agent {
            Some(agent) => (agent.said(), t.text),
            None => (
                "no agent is at work in this repository: a picks one".into(),
                t.mute,
            ),
        };
        let to = labelled("send to", to.0, to.1);
        rows.extend(to.into_iter().map(|row| (Some(count + 1), Line::from(row))));

        let room = usize::from(area.height);
        let on = |row: &(Option<usize>, Line)| row.0 == Some(view.at);
        let first = rows.iter().position(on).unwrap_or(0);
        let last = rows.iter().rposition(on).unwrap_or(0);
        view.top = crate::popup::shown(view.top, last, room).start.min(first);
        view.rows = rows.iter().skip(view.top).map(|(item, _)| *item).collect();
        for ((item, line), y) in rows.into_iter().skip(view.top).zip(area.y..area.bottom()) {
            let on = item == Some(view.at);
            let row = Rect { y, height: 1, ..area };
            buf.set_style(row, Style::default().bg(if on { t.raise } else { t.bg }));
            let caret = if on { "▌" } else { " " };
            buf.set_string(area.x, y, caret, ink(t.accent));
            buf.set_line(area.x + 2, y, &line, area.width.saturating_sub(2));
        }
    }
}
