//! What a conversation's source declares beyond its turns (docs/21 Phase 2): kept per pane, drawn
//! as rows above the reply box, and asked by the keys before they offer anything. A piece the
//! source does not declare takes no row and answers no key, which is the web client's rule.

use super::output::Output;
use super::plain;
use crate::theme::Theme;
use kampr_client::Event;
use kampr_client::convo::{Abilities, Control, ConvoUpdate, Task, Trouble};
use kampr_core::conversation::{
    Action, ContextUse, Fact, InputAbility, Limits, SessionFacts, Steer, Suggestion,
};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::{HashMap, HashSet};

const FACTS: [Fact; 4] = [Fact::Account, Fact::Billing, Fact::Limits, Fact::Context];

#[derive(Debug, Default)]
pub struct Declared {
    panes: HashMap<String, Held>,
    /// Enters that went under an id and have not been answered.
    entered: HashSet<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Held {
    pub abilities: Abilities,
    pub tasks: Vec<Task>,
    pub output: HashMap<String, Output>,
    pub state: Option<String>,
    pub trouble: Option<Trouble>,
    pub session: Option<SessionFacts>,
    pub controls: Vec<Control>,
    pub actions: Vec<Action>,
    pub limits: Option<Limits>,
    pub context: Option<ContextUse>,
    pub suggested: Option<Suggested>,
    /// This client's own sends that went with an id, oldest first, until the harness hears them.
    pub queued: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct Suggested {
    pub kind: String,
    pub query: String,
    pub items: Vec<Suggestion>,
}

impl Held {
    pub fn running(&self) -> bool {
        self.state.as_deref() == Some("running")
    }

    pub fn works(&self, task: &str) -> bool {
        self.tasks.iter().any(|t| t.id == task && t.running())
    }

    pub fn can(&self, ability: InputAbility) -> bool {
        self.abilities.input(ability)
    }

    /// A source that declares no input at all is a terminal, which takes what is typed into it.
    pub fn attaches(&self) -> bool {
        self.abilities.input.is_empty() || self.can(InputAbility::Images) || self.can(InputAbility::Files)
    }

    pub fn stops(&self) -> bool {
        self.running() && self.abilities.steers(Steer::Interrupt)
    }

    /// A reply goes as one `input` carrying its own id wherever the source works a queue; a source
    /// that declares none keeps the text-then-return a terminal needs.
    pub fn queues(&self) -> bool {
        [
            InputAbility::QueueNext,
            InputAbility::SendNow,
            InputAbility::Unqueue,
        ]
        .into_iter()
        .any(|a| self.can(a))
    }

    pub fn has_session(&self) -> bool {
        self.facts_drawn()
            || !self.controls.is_empty()
            || !self.actions.is_empty()
            || !self.abilities.steer.is_empty()
    }

    fn facts_drawn(&self) -> bool {
        FACTS.into_iter().any(|f| self.abilities.fact(f))
    }

    pub fn facts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if let Some(model) = self.session.as_ref().and_then(|s| s.model.clone()) {
            parts.push(model);
        }
        if let Some(c) = self.context {
            parts.push(match c.total {
                0 => format!("context {}", tokens(c.used)),
                total => format!("context {}/{}", tokens(c.used), tokens(total)),
            });
        }
        if let Some(limits) = self.limits.as_ref().and_then(limits) {
            parts.push(limits);
        }
        if let Some(billing) = self.session.as_ref().and_then(billing) {
            parts.push(billing);
        }
        parts
    }

    /// The usage sheet's rows, each only where the source says it.
    pub fn usage(&self) -> Vec<(&'static str, String)> {
        let session = self.session.as_ref();
        let billing = session.map(|s| &s.billing);
        let limits = self.limits.as_ref();
        let used = match limits.and_then(|l| l.usage.as_ref()) {
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(serde_json::Value::Number(n)) => Some(format!("{n}%")),
            _ => None,
        };
        let context = self.context.map(|c| match c.total {
            0 => tokens(c.used),
            total => format!("{} of {}", tokens(c.used), tokens(total)),
        });
        let throttled = billing.is_some_and(|b| b.rate_limited);
        [
            (
                "limited",
                throttled.then(|| "the provider is rate-limiting it".to_string()),
            ),
            ("key", billing.and_then(|b| b.key.clone())),
            ("provider", billing.and_then(|b| b.provider.clone())),
            ("account", session.and_then(|s| s.account.clone())),
            ("plan", limits.and_then(|l| l.plan.clone())),
            ("used", used),
            (
                "resets",
                limits
                    .and_then(|l| l.resets_at.as_deref())
                    .map(|at| super::stamps::when(at).unwrap_or_else(|| at.to_string())),
            ),
            ("context", context),
        ]
        .into_iter()
        .filter_map(|(what, says)| Some((what, says?)))
        .collect()
    }

    /// The `/` or `@` word at the end of a draft, and the kind a source suggests for it.
    pub fn asking(&self, draft: &str) -> Option<(&'static str, String)> {
        if self.can(InputAbility::Slash)
            && let Some(rest) = draft.strip_prefix('/')
            && !rest.contains(char::is_whitespace)
        {
            return Some(("commands", rest.to_string()));
        }
        let (_, word) = draft
            .rsplit_once('@')
            .filter(|_| self.can(InputAbility::Mention))?;
        (!word.contains(char::is_whitespace)).then(|| ("files", word.to_string()))
    }

    /// What the draft becomes when the first suggestion is taken, while one matches it.
    pub fn complete(&self, draft: &str) -> Option<String> {
        let (kind, query) = self.asking(draft)?;
        let s = self
            .suggested
            .as_ref()
            .filter(|s| s.kind == kind && s.query == query)?;
        let first = s.items.first()?;
        Some(match kind {
            "commands" => format!("/{} ", first.label.trim_start_matches('/')),
            _ => format!("{}@{} ", &draft[..draft.rfind('@').unwrap_or_default()], first.id),
        })
    }
}

impl Declared {
    pub fn absorb(&mut self, event: &Event) {
        match event {
            Event::ConvoUpdate { pane, update } => self.apply(pane, update.clone()),
            Event::ConvoHeard { pane, text } => {
                if let Some(held) = self.panes.get_mut(pane)
                    && let Some(at) = held.queued.iter().position(|(_, t)| plain(t) == plain(text))
                {
                    held.queued.remove(at);
                }
            }
            Event::Disconnected { .. } => {
                self.entered.clear();
                for held in self.panes.values_mut() {
                    held.state = None;
                    held.trouble = None;
                    held.output.clear();
                    // An older node never says that a list it did not see change is empty. A
                    // worker is kept: its reply box stands on it and muffit always says its list.
                    held.tasks.retain(|t| t.kind == "worker");
                    held.suggested = None;
                    held.queued.clear();
                }
            }
            _ => {}
        }
    }

    fn apply(&mut self, pane: &str, update: ConvoUpdate) {
        let held = self.panes.entry(pane.to_string()).or_default();
        match update {
            ConvoUpdate::Abilities(a) => held.abilities = a,
            ConvoUpdate::Tasks(tasks) => held.tasks = tasks,
            ConvoUpdate::Task {
                id,
                at,
                text,
                start,
                ended,
            } => {
                let out = held.output.entry(id).or_default();
                if start {
                    out.restart(at);
                }
                out.push(&text);
                if ended.is_some() {
                    out.ended = ended;
                }
            }
            ConvoUpdate::State(state) => held.state = Some(state),
            ConvoUpdate::Trouble(trouble) => held.trouble = trouble,
            ConvoUpdate::Session(facts) => held.session = Some(facts),
            ConvoUpdate::Controls(c) => held.controls = c,
            ConvoUpdate::Actions(a) => held.actions = a,
            ConvoUpdate::Limits(l) => held.limits = Some(l),
            ConvoUpdate::Context(c) => held.context = Some(c),
            ConvoUpdate::Suggested { kind, query, items } => {
                held.suggested = Some(Suggested { kind, query, items })
            }
            ConvoUpdate::Live(_)
            | ConvoUpdate::SubLive { .. }
            | ConvoUpdate::Thought { .. }
            | ConvoUpdate::Piece(_)
            | ConvoUpdate::Acted { .. }
            | ConvoUpdate::Said { .. }
            | ConvoUpdate::Input { .. } => {}
        }
    }

    /// Whether an error about the pane answers a follow still waiting on its first word, which it
    /// then says of the output.
    pub fn refuse_follow(&mut self, pane: &str, task: &str, code: &str) -> bool {
        if !matches!(code, "not_found" | "unsupported" | "session_unavailable") {
            return false;
        }
        let held = self.panes.entry(pane.to_string()).or_default();
        held.output.entry(task.to_string()).or_default().refuse()
    }

    pub fn get(&self, pane: &str) -> Option<&Held> {
        self.panes.get(pane)
    }

    pub fn sent(&mut self, pane: &str, id: String, text: String) {
        self.panes
            .entry(pane.to_string())
            .or_default()
            .queued
            .push((id, text));
    }

    pub fn enter(&mut self, id: String) {
        self.entered.insert(id);
    }

    pub fn entered(&mut self, id: &str) -> bool {
        self.entered.remove(id)
    }

    pub fn newest(&self, pane: &str) -> Option<String> {
        self.panes.get(pane)?.queued.last().map(|(id, _)| id.clone())
    }

    /// The words of a message that waits no longer, if it was this client's.
    pub fn settled(&mut self, pane: &str, id: &str) -> Option<String> {
        let queued = &mut self.panes.get_mut(pane)?.queued;
        let at = queued.iter().position(|(held, _)| held == id)?;
        Some(queued.remove(at).1)
    }

    /// The rows above the reply box, top to bottom: trouble, what is
    /// running, the session's facts, and the suggestions for the word being typed. No `draft` is a
    /// box that is not the pane's, which the pane's own words and queue keys are no part of.
    pub fn lines(
        &self,
        pane: &str,
        draft: Option<&str>,
        width: u16,
        swap: Option<&str>,
        t: &Theme,
    ) -> Vec<Line<'static>> {
        let Some(held) = self.panes.get(pane) else {
            return Vec::new();
        };
        let room = width as usize;
        let mut lines = Vec::new();
        if let Some(trouble) = &held.trouble {
            lines.push(row(" ⚠ ", &trouble_text(trouble, swap), t.blocked, t, room));
        }
        let running: Vec<&Task> = held.tasks.iter().filter(|t| t.running()).collect();
        if !running.is_empty() {
            let names: Vec<String> = running.iter().map(|t| task_name(t)).collect();
            let text = format!("{} running · {} · alt+t", running.len(), names.join(" · "));
            lines.push(row(" ◐ ", &text, t.working, t, room));
        }
        if held.facts_drawn() {
            let mut parts = held.facts();
            if held.has_session() {
                parts.push("alt+s".into());
            }
            lines.push(row(" ≡ ", &parts.join(" · "), t.dim, t, room));
        }
        if let Some((kind, query)) = draft.and_then(|draft| held.asking(draft))
            && let Some(s) = held
                .suggested
                .as_ref()
                .filter(|s| s.kind == kind && s.query == query)
            && !s.items.is_empty()
        {
            let labels: Vec<&str> = s.items.iter().take(6).map(|i| i.label.as_str()).collect();
            lines.push(row(" tab ", &labels.join("  "), t.accent, t, room));
        }
        if held.stops() {
            let mut keys = vec!["alt+k stop"];
            if draft.is_some() && held.can(InputAbility::SendNow) {
                keys.push("alt+n send now");
            }
            if draft.is_some() && held.can(InputAbility::QueueNext) {
                keys.push("enter queues");
            }
            if draft.is_some() && held.can(InputAbility::Unqueue) && !held.queued.is_empty() {
                keys.push("alt+u take back");
            }
            lines.push(row(" ▶ ", &keys.join(" · "), t.mute, t, room));
        }
        lines
    }
}

pub fn task_name(task: &Task) -> String {
    let name = task
        .title
        .clone()
        .or_else(|| task.call.clone())
        .unwrap_or_else(|| task.id.clone());
    match task.backgrounded {
        true => format!("{name} · backgrounded"),
        false => name,
    }
}

fn trouble_text(trouble: &Trouble, swap: Option<&str>) -> String {
    let mut parts = vec![trouble.text.clone()];
    if let Some(r) = trouble.retry {
        parts.push(format!(
            "retry {} of {} in {}s",
            r.attempt,
            r.of,
            r.in_ms.div_ceil(1000)
        ));
    }
    if let Some(until) = trouble.until() {
        parts.push(format!("held until {until}"));
    }
    match trouble.fix() {
        Some("login") => parts.push(super::keyed("log in at the terminal", swap)),
        Some("billing") => parts.push("alt+s for options".into()),
        _ => {}
    }
    parts.join(" · ")
}

fn limits(l: &Limits) -> Option<String> {
    let mut parts: Vec<String> = l.plan.iter().cloned().collect();
    match &l.usage {
        Some(serde_json::Value::String(s)) => parts.push(s.clone()),
        Some(serde_json::Value::Number(n)) => parts.push(format!("{n}%")),
        _ => {}
    }
    if let Some(at) = &l.resets_at {
        let at = super::stamps::when(at).unwrap_or_else(|| at.clone());
        parts.push(format!("resets {at}"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

// Where the session runs is not news; a key paying for it, or the provider throttling it, is.
fn billing(s: &SessionFacts) -> Option<String> {
    let b = &s.billing;
    let key = b.key.as_ref().map(|k| format!("key {k}"));
    match b.rate_limited {
        false => key,
        true => Some(match key.or_else(|| b.provider.clone()) {
            Some(who) => format!("{who}, rate-limited"),
            None => "rate-limited".into(),
        }),
    }
}

pub(super) fn tokens(n: u64) -> String {
    match n {
        n if n >= 1000 => format!("{}k", n / 1000),
        n => n.to_string(),
    }
}

fn row(mark: &str, text: &str, ink: ratatui::style::Color, t: &Theme, room: usize) -> Line<'static> {
    let shown = super::clip(text, room.saturating_sub(mark.chars().count()));
    Line::from(vec![
        Span::styled(
            mark.to_string(),
            Style::default().fg(ink).add_modifier(Modifier::BOLD),
        ),
        Span::styled(shown, Style::default().fg(t.text)),
    ])
}
