use super::dir::git_hue;
use super::wire::{Repo, RepoChange, git_word};
use crate::sidebar::{ago, elide};
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::load::Which;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Change(String, Which),
    /// Git has nothing to compare a file it does not know with.
    File(String),
    Commit(String),
    Every(Which),
}

enum Row {
    Head(String, Option<Which>),
    Change(usize, Which),
    Untracked(usize),
    Commit(usize),
    Blank,
}

pub struct RepoView {
    pub repo: Repo,
    rows: Vec<Row>,
    at: usize,
    top: usize,
}

impl RepoView {
    pub fn new(repo: Repo) -> Self {
        let mut rows = Vec::new();
        let sections = [
            (
                "staged",
                Which::Staged,
                RepoChange::is_staged as fn(&RepoChange) -> bool,
            ),
            ("not staged", Which::Unstaged, RepoChange::is_unstaged),
        ];
        let numbered = || repo.changes.iter().enumerate();
        for (word, which, wanted) in sections {
            let found: Vec<usize> = numbered()
                .filter(|(_, c)| !c.untracked() && wanted(c))
                .map(|(i, _)| i)
                .collect();
            if !found.is_empty() {
                rows.push(Row::Head(format!("{word} · {}", found.len()), Some(which)));
                rows.extend(found.into_iter().map(|i| Row::Change(i, which)));
                rows.push(Row::Blank);
            }
        }
        let new: Vec<usize> = numbered()
            .filter(|(_, c)| c.untracked())
            .map(|(i, _)| i)
            .collect();
        if !new.is_empty() {
            rows.push(Row::Head(format!("untracked · {}", new.len()), None));
            rows.extend(new.into_iter().map(Row::Untracked));
            rows.push(Row::Blank);
        }
        if repo.changes.is_empty() {
            rows.push(Row::Head(
                "nothing has changed since the last commit".into(),
                None,
            ));
            rows.push(Row::Blank);
        }
        if !repo.log.is_empty() {
            rows.push(Row::Head("log".into(), None));
            rows.extend((0..repo.log.len()).map(Row::Commit));
        }
        let mut view = Self {
            repo,
            rows,
            at: 0,
            top: 0,
        };
        view.step(0);
        view
    }

    fn stands(&self, at: usize) -> bool {
        !matches!(self.rows.get(at), None | Some(Row::Blank | Row::Head(_, None)))
    }

    pub fn step(&mut self, by: isize) {
        let last = self.rows.len().saturating_sub(1);
        let to = self.at.saturating_add_signed(by).min(last);
        let found = match by < 0 {
            true => (0..=to).rev().find(|&i| self.stands(i)),
            false => (to..self.rows.len()).find(|&i| self.stands(i)),
        };
        // Past the last row that can be picked there is only the way back.
        let back = || (0..self.rows.len()).rev().find(|&i| self.stands(i) && i <= to);
        self.at = found.or_else(back).unwrap_or(self.at);
        if by < 0 && self.at == (0..self.rows.len()).find(|&i| self.stands(i)).unwrap_or(0) {
            self.top = 0;
        }
    }

    pub fn picked(&self) -> Option<Pick> {
        Some(match self.rows.get(self.at)? {
            Row::Change(i, which) => Pick::Change(self.repo.changes[*i].abs.clone(), *which),
            Row::Untracked(i) => Pick::File(self.repo.changes[*i].abs.clone()),
            Row::Commit(i) => Pick::Commit(self.repo.log[*i].sha.clone()),
            Row::Head(_, Some(which)) => Pick::Every(*which),
            Row::Head(_, None) | Row::Blank => return None,
        })
    }

    pub fn pick_at(&mut self, row: u16) -> Option<Pick> {
        let at = self.top + usize::from(row);
        if !self.stands(at) {
            return None;
        }
        self.at = at;
        self.picked()
    }

    pub fn said(&self) -> String {
        let head = &self.repo.head;
        let mut said = head.said();
        if let Some(upstream) = &head.upstream {
            said.push_str(&format!(" · {upstream}"));
        }
        match self.repo.changes.len() {
            0 => said.push_str(" · clean"),
            n => said.push_str(&format!(" · {n} changed")),
        }
        said
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer, now: i64, t: &Theme) {
        let room = usize::from(area.height).max(1);
        let top = self.top.min(self.rows.len().saturating_sub(room));
        self.top = crate::popup::shown(top, self.at, room).start;
        let width = usize::from(area.width);
        for (i, y) in (self.top..self.rows.len()).zip(area.y..area.bottom()) {
            let on = i == self.at;
            let ground = Style::default().bg(if on { t.raise } else { t.bg });
            let caret = Span::styled(if on { "▌" } else { " " }, ground.fg(t.accent));
            let line = match &self.rows[i] {
                Row::Blank => continue,
                Row::Head(said, which) => {
                    let mut spans = vec![
                        caret,
                        Span::styled(said.clone(), ground.fg(t.accent).add_modifier(Modifier::BOLD)),
                    ];
                    if which.is_some() {
                        spans.push(Span::styled("  enter reads them all", ground.fg(t.mute)));
                    }
                    Line::from(spans)
                }
                Row::Change(at, which) => {
                    let change = &self.repo.changes[*at];
                    let letter = match which {
                        Which::Staged => &change.staged,
                        _ => &change.unstaged,
                    };
                    changed(caret, change, letter, width, ground, t)
                }
                Row::Untracked(at) => changed(caret, &self.repo.changes[*at], "?", width, ground, t),
                Row::Commit(at) => {
                    let commit = &self.repo.log[*at];
                    let tail = match width >= 70 {
                        true => format!("  {} · {}", elide(&commit.author, 18), ago(commit.when, now)),
                        false => format!("  {}", ago(commit.when, now)),
                    };
                    let tail_width = Span::raw(tail.as_str()).width();
                    let room = width.saturating_sub(commit.short.len() + tail_width + 5);
                    let subject = elide(&commit.subject, room);
                    let pad = room.saturating_sub(Span::raw(subject.as_str()).width());
                    Line::from(vec![
                        caret,
                        Span::styled(format!(" {} ", commit.short), ground.fg(t.accent)),
                        Span::styled(subject, ground.fg(t.text)),
                        Span::styled(" ".repeat(pad), ground),
                        Span::styled(tail, ground.fg(t.dim)),
                    ])
                }
            };
            let row = Rect { y, height: 1, ..area };
            buf.set_style(row, ground);
            buf.set_line(area.x, y, &line, area.width);
        }
    }
}

fn changed(
    caret: Span<'static>,
    change: &RepoChange,
    letter: &str,
    width: usize,
    ground: Style,
    t: &Theme,
) -> Line<'static> {
    let name = match &change.orig {
        Some(orig) => format!("{orig} → {}", change.path),
        None => change.path.clone(),
    };
    Line::from(vec![
        caret,
        Span::styled(format!(" {letter} "), ground.fg(git_hue(letter, t))),
        Span::styled(elide(&name, width.saturating_sub(16)), ground.fg(t.text)),
        Span::styled(format!("  {}", git_word(letter)), ground.fg(t.mute)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, staged: &str, unstaged: &str) -> RepoChange {
        RepoChange {
            path: path.into(),
            abs: format!("/r/{path}"),
            staged: staged.into(),
            unstaged: unstaged.into(),
            orig: None,
        }
    }

    #[test]
    fn a_file_staged_and_edited_again_is_in_both_lists() {
        let repo = Repo {
            changes: vec![
                change("both", "M", "M"),
                change("new", "?", "?"),
                change("added", "A", " "),
            ],
            ..Repo::default()
        };
        let mut view = RepoView::new(repo);
        let mut picks = Vec::new();
        for _ in 0..6 {
            picks.extend(view.picked());
            view.step(1);
        }
        assert_eq!(
            picks,
            [
                Pick::Every(Which::Staged),
                Pick::Change("/r/both".into(), Which::Staged),
                Pick::Change("/r/added".into(), Which::Staged),
                Pick::Every(Which::Unstaged),
                Pick::Change("/r/both".into(), Which::Unstaged),
                Pick::File("/r/new".into()),
            ]
        );
        view.step(1);
        assert_eq!(view.picked(), Some(Pick::File("/r/new".into())));
        view.step(-20);
        assert_eq!(view.picked(), Some(Pick::Every(Which::Staged)));
    }
}
