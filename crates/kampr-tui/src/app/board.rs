//! The herd and fleet screens: a list of panes with a cursor. No pane is on screen under either, so
//! the keyboard is the list's.

use super::chrome::{Layout, rows_of};
use super::{App, Screen};
use crate::keymap::Action;
use crate::sidebar;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use kampr_client::BookEntry;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::PaneEntry;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Spot {
    Pane(String),
    /// A command in the fleet book.
    Kept(String),
    Approval(String),
}

type Entry = (Option<Spot>, Line<'static>);

#[derive(Debug, Default)]
pub(super) struct Board {
    spots: Vec<Spot>,
    at: usize,
    top: usize,
}

impl App {
    pub(super) fn board_key(&mut self, key: KeyEvent) {
        let last = self.board.spots.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.open(Screen::Panes),
            KeyCode::Up | KeyCode::Char('k') => self.board.at = self.board.at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.board.at = (self.board.at + 1).min(last),
            KeyCode::PageUp => self.board.at = self.board.at.saturating_sub(10),
            KeyCode::PageDown => self.board.at = (self.board.at + 10).min(last),
            KeyCode::Home => self.board.at = 0,
            KeyCode::End => self.board.at = last,
            KeyCode::Enter => match self.board.spots.get(self.board.at).cloned() {
                Some(Spot::Pane(pane)) => {
                    self.focus(pane);
                    self.open(Screen::Panes);
                }
                Some(Spot::Kept(id)) => self.run_kept(&id),
                Some(Spot::Approval(_)) | None => {}
            },
            KeyCode::Char(c) if self.screen == Screen::Herd => {
                if let (Some(Spot::Approval(id)), Some(decision)) = (
                    self.board.spots.get(self.board.at).cloned(),
                    super::approvals::decision(c),
                ) {
                    self.approve(&id, decision);
                }
            }
            KeyCode::Char(c) if self.screen == Screen::Fleet && self.manages() => self.fleet_key(c),
            _ => {}
        }
    }

    pub(super) fn manages(&self) -> bool {
        self.writes() && self.client.state().caps().manage
    }

    pub(super) fn run_kept(&mut self, id: &str) {
        if !self.manages() {
            self.note("this device is read-only");
            return;
        }
        let state = self.client.state();
        if let Some(entry) = state.book.entry(id) {
            self.manage.run_kept(entry, &state.herd);
        }
    }

    fn fleet_key(&mut self, c: char) {
        if c == 'n' {
            self.begin_manage(Action::FleetRun);
            return;
        }
        let Some(spot) = self.board.spots.get(self.board.at).cloned() else {
            return;
        };
        let state = self.client.state();
        match (c, spot) {
            ('x', Spot::Kept(id)) => {
                if let Some(entry) = state.book.entry(&id) {
                    self.manage.drop_kept(entry);
                }
            }
            ('s', Spot::Kept(id)) => {
                if let Some(entry) = state.book.entry(&id) {
                    self.manage.keep(entry);
                }
            }
            ('x', Spot::Pane(pane)) => {
                let Some(entry) = state.herd.pane(&pane) else {
                    return;
                };
                let Some(run) = &entry.fleet else { return };
                if run.state == "exited" {
                    drop(state);
                    let op = json!({ "op": "fleet.forget", "at": pane });
                    self.manage.sent(op.clone());
                    self.send_manage(op);
                    return;
                }
                let node = state.herd.node(&entry.node_id);
                let node = node.map_or(entry.node_id.as_str(), |n| n.name.as_str());
                self.manage.stop_run(&pane, &run.command, node);
            }
            // One already in the book is kept by its entry, so it is never in both lists.
            ('s', Spot::Pane(pane)) => {
                let Some(run) = state.herd.pane(&pane).and_then(|p| p.fleet.as_ref()) else {
                    return;
                };
                let known = state
                    .book
                    .saved
                    .iter()
                    .chain(&state.book.recent)
                    .find(|e| e.command() == run.command);
                match known {
                    Some(entry) => self.manage.keep(entry),
                    None => self.manage.keep_line(&run.command),
                }
            }
            _ => {}
        }
    }

    fn draw_board(&mut self, frame: &mut Frame, area: Rect, rows: Vec<Entry>, layout: &mut Layout) {
        let t = self.options.theme;
        self.board.spots = rows.iter().filter_map(|(pane, _)| pane.clone()).collect();
        self.board.at = self.board.at.min(self.board.spots.len().saturating_sub(1));
        let picked = rows
            .iter()
            .enumerate()
            .filter(|(_, (pane, _))| pane.is_some())
            .nth(self.board.at)
            .map(|(i, _)| i);
        let height = area.height as usize;
        let mut top = self.board.top.min(rows.len().saturating_sub(height));
        if let Some(i) = picked {
            // The first pane brings the heading above it back into view.
            top = top.min(if self.board.at == 0 { 0 } else { i });
            top = top.max((i + 1).saturating_sub(height));
        }
        self.board.top = top;
        let shown = rows.into_iter().enumerate().skip(top).take(height);
        let mut lines = Vec::new();
        for ((i, (pane, line)), rect) in shown.zip(rows_of(area, 0, height)) {
            match pane {
                Some(Spot::Pane(pane)) => layout.herd.push((pane, rect)),
                Some(Spot::Kept(id)) => layout.kept.push((id, rect)),
                Some(Spot::Approval(_)) | None => {}
            }
            lines.push(match picked == Some(i) {
                true => line.patch_style(Style::default().bg(t.accent_soft)),
                false => line,
            });
        }
        Paragraph::new(lines)
            .style(Style::default().bg(t.bg).fg(t.text))
            .render(area, frame.buffer_mut());
    }

    pub(super) fn draw_herd(&mut self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        let t = self.options.theme;
        let mut rows: Vec<Entry> = Vec::new();
        let answers = self.answers_approvals();
        {
            let state = self.client.state();
            for approval in super::approvals::outstanding(&state.approvals, super::unix_now()) {
                let node = state.herd.node(&approval.node);
                let node = node.map_or(approval.node.as_str(), |n| n.name.as_str());
                rows.push((
                    Some(Spot::Approval(approval.id.clone())),
                    super::approvals::line(approval, node, answers, &t),
                ));
            }
            for pane in sidebar::triage(&state.herd) {
                if pane.agent_status != AgentStatus::Blocked {
                    break;
                }
                let node = state.herd.node(&pane.node_id).map(|n| n.name.clone());
                rows.push((
                    Some(Spot::Pane(pane.id.clone())),
                    herd_line(pane, node, area.width, &t),
                ));
            }
            for group in state.herd.groups() {
                if !rows.is_empty() {
                    rows.push((None, Line::default()));
                }
                rows.push((
                    None,
                    Line::from(Span::styled(
                        format!(" ◆ {}", group.node.name),
                        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
                    )),
                ));
                for line in self.resume_lines(&group.node.id, area.width) {
                    rows.push((
                        None,
                        Line::from(Span::styled(line, Style::default().fg(t.working))),
                    ));
                }
                for pane in group.panes {
                    rows.push((
                        Some(Spot::Pane(pane.id.clone())),
                        herd_line(pane, None, area.width, &t),
                    ));
                }
            }
        }
        self.draw_board(frame, area, rows, layout);
    }

    /// The fleet board: one block per fan-out, its hosts under it, needs-you first.
    ///
    /// Rendered from the cohort model rather than from the pane list, so the ordering and the
    /// tallies are the client's one implementation of them and this is only their shape.
    pub(super) fn draw_fleet(&mut self, frame: &mut Frame, area: Rect, layout: &mut Layout) {
        let t = self.options.theme;
        let rows: Vec<Entry> = {
            let state = self.client.state();
            let cohorts = state.herd.cohorts();
            let mut rows: Vec<Entry> = Vec::new();
            if cohorts.is_empty() {
                rows.push((
                    None,
                    Line::from(Span::styled(
                        format!(
                            "  no fleet runs — {} runs one command on every online node",
                            self.router.keys.fill("{fleet-run}")
                        ),
                        Style::default().fg(t.mute),
                    )),
                ));
                rows.push((None, Line::from("")));
            }
            for cohort in cohorts {
                rows.push((None, cohort_header(&cohort, &t)));
                for pane in &cohort.panes {
                    let node = state
                        .herd
                        .node(&pane.node_id)
                        .map(|n| n.name.clone())
                        .unwrap_or_default();
                    rows.push((Some(Spot::Pane(pane.id.clone())), fleet_line(pane, &node, &t)));
                    if let Some(question) = pane.fleet.as_ref().and_then(|f| f.question.as_ref()) {
                        let others = kampr_client::fleet::matching(&state.herd, &pane.id)
                            .map(|m| m.others.len())
                            .unwrap_or(0);
                        rows.push((
                            Some(Spot::Pane(pane.id.clone())),
                            question_line(question, others, &t),
                        ));
                    }
                }
                rows.push((None, Line::from("")));
            }
            for (title, entries) in [("saved", &state.book.saved), ("recent", &state.book.recent)] {
                if entries.is_empty() {
                    continue;
                }
                rows.push((
                    None,
                    Line::from(Span::styled(
                        format!(" {title}"),
                        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
                    )),
                ));
                for entry in entries {
                    rows.push((Some(Spot::Kept(entry.id.clone())), kept_line(entry, &t)));
                }
                rows.push((None, Line::from("")));
            }
            rows
        };
        self.draw_board(frame, area, rows, layout);
    }
}

/// The command is always shown: a name that hid it would hide what is about to run.
fn kept_line(entry: &BookEntry, t: &Theme) -> Line<'static> {
    let mut spans = vec![Span::styled("  ▸ ", Style::default().fg(t.mute))];
    if let Some(label) = &entry.label {
        spans.push(Span::styled(format!("{label}  "), Style::default().fg(t.text)));
    }
    spans.push(Span::styled(entry.command(), Style::default().fg(t.dim)));
    if let Some(cwd) = &entry.cwd {
        spans.push(Span::styled(
            format!("  {}", kampr_core::naming::home_relative(cwd)),
            Style::default().fg(t.mute),
        ));
    }
    Line::from(spans)
}

/// `pacman -Syu · 2 need you · 1 running · 1 done · 1 failed`
fn cohort_header<'a>(cohort: &kampr_client::herd::Cohort<'_>, t: &Theme) -> Line<'a> {
    let mut spans = vec![Span::styled(
        format!(" {} ", cohort.command),
        Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
    )];
    let mut tally = |n: usize, word: &str, colour| {
        if n > 0 {
            spans.push(Span::styled(format!(" {n} {word}"), Style::default().fg(colour)));
        }
    };
    tally(cohort.waiting(), "need you", t.blocked);
    tally(cohort.running(), "running", t.working);
    tally(cohort.quiet(), "quiet", t.idle);
    tally(cohort.failed(), "failed", t.blocked);
    tally(cohort.succeeded(), "done", t.done);
    Line::from(spans)
}

/// One host's row. The right-hand column is the **answer to "how did it go"**, and for a run that
/// died it says so rather than showing a plausible code (probe #337 gets the real one).
fn fleet_line<'a>(pane: &PaneEntry, node: &str, t: &Theme) -> Line<'a> {
    let Some(fleet) = &pane.fleet else {
        return Line::from("");
    };
    let (glyph, word, colour) = match fleet.state.as_str() {
        "waiting" => ("●", "needs you".to_string(), t.blocked),
        "running" => ("◐", "running".to_string(), t.working),
        "quiet" => (
            "◌",
            match fleet.quiet_seconds {
                Some(s) => format!("quiet {s}s"),
                None => "quiet".to_string(),
            },
            t.idle,
        ),
        "idle" => ("○", "shell · idle".to_string(), t.idle),
        "exited" => match (fleet.exit_code, fleet.signal) {
            (Some(0), None) => ("✓", "done".to_string(), t.done),
            (_, Some(sig)) => ("✗", format!("killed · signal {sig}"), t.blocked),
            (Some(code), None) => ("✗", format!("failed · exit {code}"), t.blocked),
            (None, None) => ("✗", "ended · no status".to_string(), t.blocked),
        },
        other => ("·", other.to_string(), t.mute),
    };
    let detail = match (fleet.blind, pane.detail.as_deref()) {
        (true, _) => "state unreadable — run it under sudo".to_string(),
        (false, Some(d)) => d.to_string(),
        (false, None) => String::new(),
    };
    Line::from(vec![
        Span::styled(format!("  {glyph} "), Style::default().fg(colour)),
        Span::styled(format!("{node:<18} "), Style::default().fg(t.text)),
        Span::styled(format!("{word:<22}"), Style::default().fg(colour)),
        Span::styled(detail, Style::default().fg(t.mute)),
    ])
}

/// The question itself, under the host that is asking, with the choices it declared.
///
/// A `Free`, `Secret` or `Screen` question has no choices and gets none drawn — the operator opens
/// the pane and types. That is the fallback rung and it is deliberately the plain one.
fn question_line<'a>(question: &kampr_core::question::Question, others: usize, t: &Theme) -> Line<'a> {
    let said = if question.secret() {
        "(asking for a password)"
    } else if question.owns_the_screen() {
        "(this one has taken the whole screen)"
    } else {
        &question.prompt
    };
    let mut spans = vec![Span::styled(format!("      {said}"), Style::default().fg(t.text))];
    for option in question.options() {
        spans.push(Span::styled(
            format!("  [{}]", option.label),
            Style::default().fg(t.accent),
        ));
    }
    // Weaker evidence than the kernel's, and it says so rather than passing for a measurement
    // (probe #341).
    if question.inferred {
        spans.push(Span::styled(
            "  (looks like it is asking)",
            Style::default().fg(t.mute),
        ));
    }
    if others > 0 {
        spans.push(Span::styled(
            format!("  · {others} more asking the same"),
            Style::default().fg(t.mute),
        ));
    }
    Line::from(spans)
}

/// `node` names the machine where no heading above the row does.
fn herd_line(pane: &PaneEntry, node: Option<String>, width: u16, t: &Theme) -> Line<'static> {
    let space = pane
        .workspace
        .clone()
        .or_else(|| pane.cwd.as_deref().map(|cwd| sidebar::short(cwd).to_string()));
    let name = (width as usize / 2).clamp(16, 44);
    let place: Vec<String> = [node, space].into_iter().flatten().collect();
    Line::from(vec![
        Span::styled(
            format!("  {} ", sidebar::glyph(pane.agent_status)),
            Style::default().fg(t.status(pane.agent_status)),
        ),
        Span::styled(
            format!(
                "{:<name$}  ",
                sidebar::elide(&sidebar::row_name(pane, false), name)
            ),
            Style::default().fg(t.text),
        ),
        Span::styled(
            format!("{:<10}  ", pane.agent.as_deref().unwrap_or("shell")),
            Style::default().fg(t.dim),
        ),
        Span::styled(place.join(" · "), Style::default().fg(t.mute)),
    ])
}
