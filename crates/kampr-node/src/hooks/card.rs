mod ask;
mod elicit;
mod grant;
mod tool;

use crate::pending::Pending;
use kampr_core::wire::{PendingKind, PendingOption};
use serde_json::{Value, json};
use std::path::PathBuf;

const NO_WORDS: &str = "this answer takes no words";

#[derive(Debug)]
pub struct Card {
    kind: Kind,
    by: Option<String>,
}

#[derive(Debug)]
enum Kind {
    Tool(tool::Tool),
    Plan(tool::Plan),
    Ask(ask::Ask),
    Elicit(elicit::Elicit),
    Grant(grant::Grant),
}

pub enum Pressed {
    Moved,
    Decided(String),
}

impl Card {
    pub fn of(event: &Value) -> Option<Self> {
        let tool = event["tool_name"].as_str()?;
        let input = &event["tool_input"];
        let kind = match tool {
            "AskUserQuestion" => ask::Ask::of(input).map(Kind::Ask),
            "ExitPlanMode" => Some(Kind::Plan(tool::Plan::of(input))),
            _ => None,
        }
        .unwrap_or_else(|| Kind::Tool(tool::Tool::of(tool, event)));
        // A subagent's dialog is not drawn on the main screen (#636), so the card is all that
        // says whose request it is.
        let by = event["agent_type"]
            .as_str()
            .filter(|a| !a.trim().is_empty())
            .map(|a| format!("{a} subagent"));
        Some(Self { kind, by })
    }

    pub fn elicitation(event: &Value) -> Self {
        Self {
            kind: Kind::Elicit(elicit::Elicit::of(event)),
            by: None,
        }
    }

    pub fn grant(event: &Value) -> Self {
        Self {
            kind: Kind::Grant(grant::Grant::of(event)),
            by: None,
        }
    }

    pub fn grants(&self) -> bool {
        matches!(self.kind, Kind::Grant(_))
    }

    pub fn elicits(&self) -> bool {
        matches!(self.kind, Kind::Elicit(_))
    }

    /// Whether the pane's own Claude dialog is this card: a subagent's is drawn nowhere on it
    /// (#636), a form's end is told by ElicitationResult (#638), and a grant is Kampr's, not
    /// Claude's, so it stays until somebody answers it.
    pub fn tied(&self) -> bool {
        !self.subagent() && !matches!(self.kind, Kind::Elicit(_) | Kind::Grant(_))
    }

    /// What the main agent's turn moving on lets go: not a background subagent's request (#657),
    /// and not a grant, which `kampr mcp` asks as it starts, whatever the turn is doing.
    pub fn ends_with_turn(&self) -> bool {
        !self.subagent() && !matches!(self.kind, Kind::Grant(_))
    }

    pub fn subagent(&self) -> bool {
        self.by.is_some()
    }

    pub fn step(&self) -> Option<usize> {
        match &self.kind {
            Kind::Ask(ask) => ask.step(),
            _ => None,
        }
    }

    pub fn plans(&self) -> bool {
        matches!(self.kind, Kind::Plan(_))
    }

    pub fn plan_file(&self) -> Option<PathBuf> {
        match &self.kind {
            Kind::Plan(plan) => plan.file(),
            _ => None,
        }
    }

    /// A plan's answers are what Claude's dialog offers this session, which the request does not say.
    pub fn offers(&mut self, answers: Vec<kampr_claude::plan::Answer>) {
        if let Kind::Plan(plan) = &mut self.kind {
            plan.offers(answers);
        }
    }

    pub fn redrawn(&mut self, plan: String) -> bool {
        match &mut self.kind {
            Kind::Plan(card) => card.redrawn(plan),
            _ => false,
        }
    }

    pub fn view(&self) -> Pending {
        let mut view = match &self.kind {
            Kind::Tool(tool) => tool.view(),
            Kind::Plan(plan) => plan.view(),
            Kind::Ask(ask) => ask.view(),
            Kind::Elicit(elicit) => elicit.view(),
            Kind::Grant(grant) => grant.view(),
        };
        view.kind = Some(match &self.kind {
            Kind::Tool(_) => PendingKind::Permission,
            Kind::Plan(_) => PendingKind::Plan,
            Kind::Ask(_) => PendingKind::Question,
            Kind::Elicit(_) => PendingKind::Form,
            Kind::Grant(_) => PendingKind::Permission,
        });
        if let Some(by) = &self.by {
            view.header = Some(match view.header {
                Some(header) => format!("{header} · {by}"),
                None => by.clone(),
            });
        }
        view
    }

    pub fn press(&mut self, key: &str, text: Option<&str>) -> Result<Pressed, String> {
        let text = text.map(str::trim).filter(|t| !t.is_empty());
        match &mut self.kind {
            Kind::Tool(tool) => tool.press(key, text),
            Kind::Plan(plan) => plan.press(key, text),
            Kind::Ask(ask) => ask.press(key, text),
            Kind::Elicit(_) => Err(elicit::AT_THE_TERMINAL.into()),
            Kind::Grant(grant) => grant.press(key, text),
        }
    }

    pub fn submit(&mut self) -> Result<Pressed, String> {
        match &mut self.kind {
            Kind::Ask(ask) => ask.submit(),
            Kind::Elicit(_) => Err(elicit::AT_THE_TERMINAL.into()),
            _ => Err("this question takes one answer, and a press gives it".into()),
        }
    }
}

fn card(
    question: String,
    header: Option<String>,
    options: Vec<PendingOption>,
    context: Option<String>,
) -> Pending {
    Pending {
        question,
        options,
        header,
        multi: false,
        cursor: None,
        context,
        file: None,
        id: None,
        kind: None,
    }
}

fn decision(decision: Value) -> String {
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })
        .to_string()
}

fn option(key: &str, label: &str, detail: Option<&str>, chosen: bool) -> PendingOption {
    PendingOption {
        key: key.to_string(),
        label: label.to_string(),
        detail: detail.map(str::to_string),
        chosen,
        text: false,
    }
}

fn worded(key: &str, label: &str) -> PendingOption {
    PendingOption {
        text: true,
        ..option(key, label, None, false)
    }
}

fn not_an_answer(key: &str) -> String {
    format!("{key} is not one of this question's answers")
}

const PLAN_CHARS: usize = 20_000;

/// A plan as a card carries it, saying so where it does not carry all of it.
pub fn plan_text(text: &str) -> String {
    let left = text.chars().count().saturating_sub(PLAN_CHARS);
    match left {
        0 => text.to_string(),
        _ => format!(
            "{}\n\n*The plan goes on for {left} more characters.*",
            capped(text, PLAN_CHARS)
        ),
    }
}

fn capped(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_string(),
    }
}
