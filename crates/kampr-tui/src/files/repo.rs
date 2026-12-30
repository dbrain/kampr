use super::dir::git_hue;
use super::wire::{git_word, stands};
use crate::sidebar::{ago, elide};
use crate::theme::Theme;
use kampr_client::git::{Change, Repo};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::load::Which;
use super::pull_page::Github;

/// The cells kept beside a pull request's title for how it stands.
const FACTS: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Change(String, Which),
    /// Git has nothing to compare a file it does not know with.
    File(String),
    Commit(String),
    /// The branch's pull request.
    Github,
    /// Every commit since the branch was made.
    Branch,
    Every(Which),
}

/// Where git has a change. A file staged and then changed again is in two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Conflict,
    Staged,
    Unstaged,
    Untracked,
}

impl Section {
    const ALL: [Self; 4] = [Self::Conflict, Self::Staged, Self::Unstaged, Self::Untracked];

    fn word(self) -> &'static str {
        match self {
            Self::Conflict => "in conflict",
            Self::Staged => "staged",
            Self::Unstaged => "not staged",
            Self::Untracked => "untracked",
        }
    }

    fn holds(self, change: &Change) -> bool {
        let untracked = change.staged == "?";
        match self {
            Self::Conflict => change.conflict,
            Self::Untracked => untracked,
            _ if change.conflict || untracked => false,
            Self::Staged => stands(&change.staged),
            Self::Unstaged => stands(&change.unstaged),
        }
    }

    fn which(self) -> Option<Which> {
        match self {
            Self::Staged => Some(Which::Staged),
            Self::Unstaged => Some(Which::Unstaged),
            Self::Conflict | Self::Untracked => None,
        }
    }
}

/// What the branch is measured from, where it may have commits of its own since: one level with the branch
/// it is measured from has none.
pub fn since(repo: &Repo) -> Option<&str> {
    let level = repo.upstream == repo.base && repo.ahead == 0;
    repo.base.as_deref().filter(|_| !level)
}

pub fn staged(repo: &Repo) -> usize {
    repo.changes.iter().filter(|c| Section::Staged.holds(c)).count()
}

enum Row {
    Github,
    Said(String),
    Head(Section, usize),
    Change(usize, Section),
    Branch(String),
    Commit(usize),
    Blank,
}

pub struct RepoView {
    pub repo: Repo,
    rows: Vec<Row>,
    at: usize,
    top: usize,
    github: Option<Github>,
}

impl RepoView {
    pub fn new(repo: Repo) -> Self {
        let mut rows = Vec::new();
        if let Some(doing) = &repo.doing {
            rows.push(Row::Said(format!("a {doing} is under way here")));
            rows.push(Row::Blank);
        }
        for section in Section::ALL {
            let numbered = repo.changes.iter().enumerate();
            let found: Vec<usize> = numbered
                .filter(|(_, c)| section.holds(c))
                .map(|(i, _)| i)
                .collect();
            if !found.is_empty() {
                rows.push(Row::Head(section, found.len()));
                rows.extend(found.into_iter().map(|i| Row::Change(i, section)));
                rows.push(Row::Blank);
            }
        }
        if repo.changes.is_empty() {
            rows.push(Row::Said("nothing has changed since the last commit".into()));
            rows.push(Row::Blank);
        }
        if !repo.log.is_empty() {
            rows.push(Row::Said("log".into()));
            rows.extend(since(&repo).map(|base| Row::Branch(base.to_owned())));
            rows.extend((0..repo.log.len()).map(Row::Commit));
        }
        let mut view = Self {
            repo,
            rows,
            at: 0,
            top: 0,
            github: None,
        };
        view.step(0);
        view
    }

    /// Over everything else, with the cursor left on what it was on.
    pub fn github(&mut self, said: Option<Github>) {
        let had = self.github.is_some();
        match (had, said.is_some()) {
            (false, true) => {
                self.rows.splice(0..0, [Row::Github, Row::Blank]);
                self.at += 2;
            }
            (true, false) => {
                self.rows.drain(..2);
                self.at = self.at.saturating_sub(2);
            }
            _ => {}
        }
        self.github = said;
        self.step(0);
    }

    /// The same repository read again, with the cursor on what it was on. A file that has left its
    /// section leaves the cursor on the one that took its place, so a key can go down a list.
    pub fn again(&mut self, repo: Repo) {
        let was = match self.rows.get(self.at) {
            Some(Row::Change(i, section)) => Some((self.repo.changes[*i].path.clone(), *section)),
            _ => None,
        };
        let (at, top, github) = (self.at, self.top, self.github.take());
        *self = Self::new(repo);
        self.github(github);
        self.top = top;
        let same = was.as_ref().and_then(|(path, section)| {
            self.rows.iter().position(
                |row| matches!(row, Row::Change(i, s) if s == section && self.repo.changes[*i].path == *path),
            )
        });
        let last = was.and_then(|(_, section)| {
            let of = |row: &Row| matches!(row, Row::Change(_, s) if *s == section);
            self.rows.iter().rposition(of)
        });
        self.at = same.or(last.map(|last| last.min(at))).unwrap_or(at);
        self.step(0);
    }

    /// The files the cursor is on: one, or all of a section from its heading.
    pub fn chosen(&self) -> Option<(Section, Vec<&Change>)> {
        let of = |wanted: Section| {
            let changes = self.repo.changes.iter();
            changes.filter(|c| wanted.holds(c)).collect()
        };
        match self.rows.get(self.at)? {
            Row::Change(i, section) => Some((*section, vec![&self.repo.changes[*i]])),
            Row::Head(section, _) => Some((*section, of(*section))),
            _ => None,
        }
    }

    fn stands(&self, at: usize) -> bool {
        match self.rows.get(at) {
            None | Some(Row::Blank | Row::Said(_)) => false,
            Some(Row::Github) => matches!(self.github, Some(Github::Has { .. })),
            _ => true,
        }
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
            Row::Change(i, section) => {
                let path = self.repo.changes[*i].abs.clone();
                match section.which() {
                    Some(which) => Pick::Change(path, which),
                    None => Pick::File(path),
                }
            }
            Row::Commit(i) => Pick::Commit(self.repo.log[*i].sha.clone()),
            Row::Branch(_) => Pick::Branch,
            Row::Github => Pick::Github,
            Row::Head(section, _) => Pick::Every(section.which()?),
            Row::Said(_) | Row::Blank => return None,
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
        let repo = &self.repo;
        let mut said = super::wire::standing(&repo.branch, &repo.head, repo.ahead, repo.behind);
        if let Some(upstream) = &repo.upstream {
            said.push_str(&format!(" · {upstream}"));
        }
        match self.repo.changes.len() {
            0 => said.push_str(" · clean"),
            n => said.push_str(&format!(" · {n} changed")),
        }
        if let Some(pr) = &repo.pr {
            let state = if pr.draft { "draft" } else { &pr.state };
            said.push_str(&format!(" · #{} {state}", pr.number));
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
                Row::Github => match &self.github {
                    Some(said) => github(caret, said, width, ground, t),
                    None => continue,
                },
                Row::Said(said) => Line::from(vec![
                    caret,
                    Span::styled(said.clone(), ground.fg(t.accent).add_modifier(Modifier::BOLD)),
                ]),
                Row::Head(section, count) => {
                    let hue = match section {
                        Section::Conflict => t.blocked,
                        _ => t.accent,
                    };
                    let said = format!("{} · {count}", section.word());
                    let mut spans = vec![
                        caret,
                        Span::styled(said, ground.fg(hue).add_modifier(Modifier::BOLD)),
                    ];
                    if section.which().is_some() {
                        spans.push(Span::styled("  enter reads them all", ground.fg(t.mute)));
                    }
                    Line::from(spans)
                }
                Row::Change(at, section) => {
                    let change = &self.repo.changes[*at];
                    let letter = match section {
                        Section::Conflict => "U",
                        Section::Untracked => "?",
                        Section::Staged => &change.staged,
                        Section::Unstaged => &change.unstaged,
                    };
                    changed(caret, change, letter, width, ground, t)
                }
                Row::Branch(base) => Line::from(vec![
                    caret,
                    Span::styled(format!(" everything since {base}"), ground.fg(t.accent_hi)),
                    Span::styled("  as one diff", ground.fg(t.mute)),
                ]),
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

fn github(caret: Span<'static>, said: &Github, width: usize, ground: Style, t: &Theme) -> Line<'static> {
    let room = width.saturating_sub(2);
    let (title, facts) = match said {
        Github::Has { title, facts } => (title, facts),
        Github::Trouble(why) => {
            return Line::from(vec![
                caret,
                Span::styled(crate::pulls::cut(why, room), ground.fg(t.mute)),
            ]);
        }
    };
    let title = crate::pulls::cut(title, room.saturating_sub(FACTS).max(room / 3));
    let mut used = Span::raw(title.as_str()).width() + 1;
    let mut spans = vec![caret, Span::styled(format!(" {title}"), ground.fg(t.accent_hi))];
    for (i, (fact, mood)) in facts.iter().enumerate() {
        used += Span::raw(fact.as_str()).width() + 3;
        if used > room {
            break;
        }
        spans.push(Span::styled(if i == 0 { "  " } else { " · " }, ground.fg(t.mute)));
        spans.push(Span::styled(fact.clone(), ground.fg(mood.hue(t))));
    }
    Line::from(spans)
}

fn changed(
    caret: Span<'static>,
    change: &Change,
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

    fn change(path: &str, staged: &str, unstaged: &str) -> Change {
        Change {
            path: path.into(),
            abs: format!("/r/{path}"),
            staged: staged.into(),
            unstaged: unstaged.into(),
            ..Change::default()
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
        for _ in 0..7 {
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

    #[test]
    fn a_key_goes_down_a_list_as_each_file_leaves_it() {
        let named = |view: &RepoView| {
            let (section, changes) = view.chosen()?;
            Some((
                section,
                changes.iter().map(|c| c.path.clone()).collect::<Vec<_>>(),
            ))
        };
        let repo = |letters: [(&str, &str); 3]| Repo {
            changes: ["a", "b", "c"]
                .iter()
                .zip(letters)
                .map(|(path, (staged, unstaged))| change(path, staged, unstaged))
                .collect(),
            ..Repo::default()
        };
        let left = (" ", "M");
        let gone = ("M", " ");
        let mut view = RepoView::new(repo([left, left, left]));
        assert_eq!(
            named(&view),
            Some((Section::Unstaged, vec!["a".into(), "b".into(), "c".into()]))
        );
        view.step(2);
        assert_eq!(named(&view), Some((Section::Unstaged, vec!["b".into()])));
        view.again(repo([left, gone, left]));
        assert_eq!(named(&view).map(|(section, _)| section), Some(Section::Unstaged));
        view.again(repo([gone, gone, left]));
        assert_eq!(named(&view), Some((Section::Unstaged, vec!["c".into()])));
    }

    #[test]
    fn a_file_in_conflict_is_in_a_list_of_its_own() {
        let conflict = Change {
            conflict: true,
            ..change("both", "U", "U")
        };
        let repo = Repo {
            changes: vec![change("a", "M", " "), conflict],
            doing: Some("merge".into()),
            ..Repo::default()
        };
        let mut view = RepoView::new(repo);
        assert_eq!(view.chosen().map(|(section, _)| section), Some(Section::Conflict));
        view.step(1);
        assert_eq!(view.picked(), Some(Pick::File("/r/both".into())));
        assert_eq!(staged(&view.repo), 1);
    }
}
