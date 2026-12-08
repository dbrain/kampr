//! An agent's approvals (docs/28) on the herd board, answered by a full device.

use super::App;
use crate::theme::Theme;
use kampr_client::Role;
use kampr_core::wire::{Approval, ApprovalState, Decision};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

/// The node announces no lapse, so a pending one past its `expires_at` is taken as lapsed here.
pub(super) fn outstanding(approvals: &[Approval], now: i64) -> impl Iterator<Item = &Approval> {
    approvals
        .iter()
        .filter(move |a| a.state == ApprovalState::Pending && a.expires_at > now)
}

pub(super) fn line(approval: &Approval, node: &str, answers: bool, t: &Theme) -> Line<'static> {
    let mut spans = vec![
        Span::styled("  ? ", Style::default().fg(t.blocked)),
        Span::styled(format!("{}  ", approval.asker()), Style::default().fg(t.text)),
        Span::styled(approval.summary.clone(), Style::default().fg(t.accent)),
        Span::styled(format!("  {node}"), Style::default().fg(t.mute)),
    ];
    if let Some(cwd) = &approval.cwd {
        spans.push(Span::styled(format!(" · {cwd}"), Style::default().fg(t.mute)));
    }
    if answers {
        spans.extend(
            ["  [1 allow]", "  [2 always]", "  [3 deny]"]
                .map(|chip| Span::styled(chip, Style::default().fg(t.accent))),
        );
    }
    Line::from(spans)
}

pub(super) fn decision(key: char) -> Option<Decision> {
    match key {
        '1' => Some(Decision::Allow),
        '2' => Some(Decision::Always),
        '3' => Some(Decision::Deny),
        _ => None,
    }
}

impl App {
    pub(super) fn answers_approvals(&self) -> bool {
        self.client.state().role == Role::Full
    }

    pub(super) fn approve(&mut self, id: &str, decision: Decision) {
        if !self.answers_approvals() {
            self.note("this device is read-only");
            return;
        }
        if !self.client.approve(id, decision) {
            self.note("not delivered — the socket is down");
        }
    }
}
