//! The session and tasks sheets (docs/27): what a source lists, as rows a keyboard can work.

use super::declared::{Held, task_name};
use crate::field::Field;
use crate::popup;
use crate::resume::folded;
use crate::sidebar::elide;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent};
use kampr_client::convo::Control;
use kampr_client::convo::word;
use kampr_core::conversation::{Steer, Stream};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::{Map, Value, json};

/// More of a task's output than any screen has rows for.
const OUTPUT_ROWS: usize = 200;

/// Steers that say nothing without words: a rename is a name, an aside is a question.
const WORDED: [Steer; 2] = [Steer::Rename, Steer::Aside];
/// Steers with a home of their own: stop is `alt+k`, and stopping a task is the tasks sheet's `x`.
const ELSEWHERE: [Steer; 2] = [Steer::Interrupt, Steer::StopTask];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Session,
    Tasks,
    Usage,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Set { control: String, value: Value },
    Act { action: String, args: Value },
    Steer { steer: String, text: Option<String> },
    Follow(String),
    Sub { id: String, head: String },
}

pub enum Took {
    Stay,
    Close,
    Do(Do),
}

#[derive(Debug, Clone)]
enum Row {
    Control(usize),
    Action(usize),
    Steer(String),
    Task(usize),
}

#[derive(Debug, Clone)]
enum Then {
    Set(usize),
    Arg {
        action: usize,
        index: usize,
        args: Map<String, Value>,
    },
    Steer(String),
}

#[derive(Debug, Clone)]
enum Stage {
    List,
    Choose { control: usize, at: usize },
    Line { prompt: String, buf: Field, then: Then },
    Confirm { sentence: String, then: Do },
    Output(String),
}

pub struct Sheet {
    pub pane: String,
    pub kind: Kind,
    at: usize,
    stage: Stage,
    acted: Option<String>,
    /// The words the list is narrowed to, and whether keys are writing them.
    narrow: Field,
    narrowing: bool,
    /// Lines of a task's output scrolled back from its end.
    back: usize,
}

impl Sheet {
    pub fn new(pane: &str, kind: Kind) -> Self {
        Self {
            pane: pane.to_string(),
            kind,
            at: 0,
            stage: Stage::List,
            acted: None,
            narrow: Field::default(),
            narrowing: false,
            back: 0,
        }
    }

    /// The task whose output is on screen.
    pub fn reading(&self) -> Option<&str> {
        match &self.stage {
            Stage::Output(id) => Some(id),
            _ => None,
        }
    }

    pub fn acted(&mut self, text: String) {
        self.acted = Some(text);
    }

    fn rows(&self, held: &Held) -> Vec<Row> {
        match self.kind {
            Kind::Session => {
                let mut rows: Vec<Row> = (0..held.controls.len()).map(Row::Control).collect();
                rows.extend((0..held.actions.len()).map(Row::Action));
                let elsewhere: Vec<String> = ELSEWHERE.into_iter().map(word).collect();
                rows.extend(
                    held.abilities
                        .steer
                        .iter()
                        .filter(|s| !elsewhere.contains(s))
                        .map(|s| Row::Steer(s.clone())),
                );
                let words = self.narrow.text().to_lowercase();
                rows.retain(|row| {
                    let (label, note) = row_text(row, held);
                    format!("{label} {note}").to_lowercase().contains(words.trim())
                });
                rows
            }
            Kind::Usage => Vec::new(),
            Kind::Tasks => (0..held.tasks.len()).map(Row::Task).collect(),
        }
    }

    pub fn key(&mut self, key: KeyEvent, held: &Held) -> Took {
        let stage = std::mem::replace(&mut self.stage, Stage::List);
        let (stage, took) = self.step(stage, key, held);
        self.stage = stage;
        took
    }

    fn step(&mut self, stage: Stage, key: KeyEvent, held: &Held) -> (Stage, Took) {
        match stage {
            Stage::List => self.list(key, held),
            Stage::Choose { control, at } => {
                let options = held.controls.get(control).map_or(0, |c| c.options.len());
                match key.code {
                    KeyCode::Esc => (Stage::List, Took::Stay),
                    KeyCode::Up => (
                        Stage::Choose {
                            control,
                            at: at.saturating_sub(1),
                        },
                        Took::Stay,
                    ),
                    KeyCode::Down => (
                        Stage::Choose {
                            control,
                            at: (at + 1).min(options.saturating_sub(1)),
                        },
                        Took::Stay,
                    ),
                    KeyCode::Enter => match held
                        .controls
                        .get(control)
                        .and_then(|c| c.options.get(at).map(|o| (c, o)))
                    {
                        Some((c, o)) => confirmed(c.confirm.clone(), set(c, json!(o.value))),
                        None => (Stage::List, Took::Stay),
                    },
                    _ => (Stage::Choose { control, at }, Took::Stay),
                }
            }
            Stage::Line {
                prompt,
                mut buf,
                then,
            } => match key.code {
                KeyCode::Esc => (Stage::List, Took::Stay),
                KeyCode::Enter => line_done(prompt, buf, then, held),
                _ => {
                    buf.key(key);
                    (Stage::Line { prompt, buf, then }, Took::Stay)
                }
            },
            Stage::Confirm { sentence, then } => match key.code {
                KeyCode::Enter | KeyCode::Char('y') => (Stage::List, Took::Do(then)),
                KeyCode::Esc | KeyCode::Char('n') => (Stage::List, Took::Stay),
                _ => (Stage::Confirm { sentence, then }, Took::Stay),
            },
            Stage::Output(id) => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => (Stage::List, Took::Stay),
                code => {
                    let last = held.output.get(&id).map_or(0, |out| out.lines.len());
                    self.back = match code {
                        KeyCode::Up | KeyCode::Char('k') => self.back + 1,
                        KeyCode::Down | KeyCode::Char('j') => self.back.saturating_sub(1),
                        KeyCode::PageUp => self.back + 15,
                        KeyCode::PageDown => self.back.saturating_sub(15),
                        KeyCode::Home | KeyCode::Char('g') => last,
                        KeyCode::End | KeyCode::Char('G') => 0,
                        _ => self.back,
                    }
                    .min(last);
                    (Stage::Output(id), Took::Stay)
                }
            },
        }
    }

    fn list(&mut self, key: KeyEvent, held: &Held) -> (Stage, Took) {
        if self.narrowing {
            match key.code {
                KeyCode::Esc => {
                    self.narrow.clear();
                    self.narrowing = false;
                }
                KeyCode::Up | KeyCode::Down | KeyCode::Enter => self.narrowing = false,
                _ => {
                    self.narrow.key(key);
                    self.at = 0;
                }
            }
            if !matches!(key.code, KeyCode::Enter) {
                return (Stage::List, Took::Stay);
            }
        }
        let rows = self.rows(held);
        self.at = self.at.min(rows.len().saturating_sub(1));
        match key.code {
            KeyCode::Esc if !self.narrow.is_empty() => {
                self.narrow.clear();
                (Stage::List, Took::Stay)
            }
            KeyCode::Esc | KeyCode::Char('q') => (Stage::List, Took::Close),
            KeyCode::Up | KeyCode::Char('k') => {
                self.at = self.at.saturating_sub(1);
                (Stage::List, Took::Stay)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.at = (self.at + 1).min(rows.len().saturating_sub(1));
                (Stage::List, Took::Stay)
            }
            KeyCode::Char('/') if self.kind == Kind::Session => {
                self.narrowing = true;
                (Stage::List, Took::Stay)
            }
            KeyCode::Char('x') => match rows.get(self.at) {
                Some(Row::Task(i)) if held.abilities.steers(Steer::StopTask) && held.tasks[*i].running() => (
                    Stage::List,
                    Took::Do(Do::Steer {
                        steer: word(Steer::StopTask),
                        text: Some(held.tasks[*i].id.clone()),
                    }),
                ),
                _ => (Stage::List, Took::Stay),
            },
            KeyCode::Enter => match rows.get(self.at) {
                Some(row) => self.open(row.clone(), held),
                None => (Stage::List, Took::Stay),
            },
            _ => (Stage::List, Took::Stay),
        }
    }

    fn open(&mut self, row: Row, held: &Held) -> (Stage, Took) {
        match row {
            Row::Control(i) => {
                let c = &held.controls[i];
                match c.kind.as_str() {
                    "choice" => {
                        let at = c
                            .options
                            .iter()
                            .position(|o| Some(json!(o.value)) == c.value)
                            .unwrap_or(0);
                        (Stage::Choose { control: i, at }, Took::Stay)
                    }
                    "toggle" => {
                        let on = c.value.as_ref().and_then(Value::as_bool).unwrap_or(false);
                        confirmed(c.confirm.clone(), set(c, json!(!on)))
                    }
                    _ => (
                        Stage::Line {
                            prompt: c.label.clone(),
                            buf: Field::from(shown(c.value.as_ref()).as_str()),
                            then: Then::Set(i),
                        },
                        Took::Stay,
                    ),
                }
            }
            Row::Action(i) => next_arg(i, 0, Map::new(), held),
            Row::Steer(steer) => match WORDED.into_iter().map(word).any(|w| w == steer) {
                true => (
                    Stage::Line {
                        prompt: steer.clone(),
                        buf: Field::default(),
                        then: Then::Steer(steer),
                    },
                    Took::Stay,
                ),
                false => (Stage::List, Took::Do(Do::Steer { steer, text: None })),
            },
            Row::Task(i) => {
                let task = &held.tasks[i];
                match task.kind.as_str() {
                    "agent" | "worker" => (
                        Stage::List,
                        Took::Do(Do::Sub {
                            id: task.id.clone(),
                            head: task_name(task),
                        }),
                    ),
                    _ => {
                        self.back = 0;
                        (
                            Stage::Output(task.id.clone()),
                            Took::Do(Do::Follow(task.id.clone())),
                        )
                    }
                }
            }
        }
    }

    pub fn render(&self, held: &Held, area: Rect, buf: &mut Buffer, t: &Theme) {
        let (width, _) = popup::inside(area);
        let mut lines = Vec::new();
        // The line to keep in sight.
        let mut at = 0;
        let dim = Style::default().fg(t.dim);
        if self.kind == Kind::Session {
            let facts = held.facts();
            if !facts.is_empty() {
                lines.extend(wrapped(&facts.join(" · "), width, dim));
                lines.push(Line::default());
            }
        }
        if self.kind == Kind::Usage {
            for (what, says) in held.usage() {
                lines.push(popup::labelled(what, says, t));
            }
        }
        if self.narrowing || !self.narrow.is_empty() {
            lines.push(popup::field("find", &self.narrow, self.narrowing, t));
        }
        match &self.stage {
            _ if self.kind == Kind::Usage => {}
            Stage::Output(id) => {
                let out = held.output.get(id).cloned().unwrap_or_default();
                if let Some(note) = out.note() {
                    lines.extend(wrapped(note, width, dim));
                }
                let end = out.lines.len() - self.back.min(out.lines.len());
                let shown = out.lines[end.saturating_sub(OUTPUT_ROWS)..end].iter();
                lines.extend(shown.flat_map(|l| folded(l, width)).map(Line::from));
                if self.back > 0 {
                    let more = format!("⟨ {} more lines below ⟩", self.back);
                    lines.push(Line::styled(more, dim));
                }
                if let Some(end) = &out.ended {
                    let word = if end.ok { "ended" } else { "failed" };
                    let why = end.summary.as_ref().map(|s| format!(": {s}")).unwrap_or_default();
                    let style = Style::default().fg(if end.ok { t.done } else { t.blocked });
                    lines.extend(wrapped(&format!("{word}{why}"), width, style));
                }
                if !held.abilities.stream(Stream::TaskOutput) {
                    lines.push(Line::from(Span::styled(
                        "this source does not stream task output",
                        dim,
                    )));
                }
                at = lines.len().saturating_sub(1);
            }
            stage => {
                for (i, row) in self.rows(held).iter().enumerate() {
                    let picked = i == self.at;
                    let mark = if picked { "▸ " } else { "  " };
                    let style = match picked {
                        true => Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
                        false => Style::default().fg(t.text),
                    };
                    if picked {
                        at = lines.len();
                    }
                    let (label, note) = row_text(row, held);
                    let label = elide(&format!("{mark}{label}"), width);
                    let room = width.saturating_sub(Span::raw(&label).width());
                    lines.push(Line::from(vec![
                        Span::styled(label, style),
                        Span::styled(elide(&format!("  {note}"), room), dim),
                    ]));
                    if picked
                        && let (
                            Stage::Choose {
                                control,
                                at: at_option,
                            },
                            Row::Control(i),
                        ) = (stage, row)
                        && control == i
                    {
                        for (n, o) in held.controls[*i].options.iter().enumerate() {
                            if n == *at_option {
                                at = lines.len();
                            }
                            let mark = if n == *at_option { "    ● " } else { "    ○ " };
                            let detail = o.detail.clone().map(|d| format!("  {d}")).unwrap_or_default();
                            lines.push(Line::from(vec![
                                Span::styled(format!("{mark}{}", o.label), Style::default().fg(t.text)),
                                Span::styled(detail, dim),
                            ]));
                        }
                    }
                }
                if self.rows(held).is_empty() {
                    lines.push(Line::from(Span::styled("nothing listed", dim)));
                }
                match stage {
                    Stage::Line { prompt, buf, .. } => {
                        lines.push(Line::default());
                        lines.push(Line::from(vec![
                            Span::styled(format!("{prompt}: "), Style::default().fg(t.accent)),
                            Span::styled(buf.marked('▏'), Style::default().fg(t.text)),
                        ]));
                    }
                    Stage::Confirm { sentence, .. } => {
                        lines.push(Line::default());
                        lines.extend(wrapped(sentence, width, Style::default().fg(t.working)));
                        lines.push(Line::from(Span::styled("y yes · n no", dim)));
                    }
                    _ => {}
                }
                if matches!(stage, Stage::Line { .. } | Stage::Confirm { .. }) {
                    at = lines.len() - 1;
                }
            }
        }
        if let Some(acted) = &self.acted {
            lines.push(Line::default());
            let style = Style::default().fg(t.done);
            lines.extend(acted.lines().flat_map(|said| wrapped(said, width, style)));
        }
        let (title, keys) = match (self.kind, &self.stage) {
            (Kind::Usage, _) => ("usage", " esc close "),
            (_, Stage::Output(_)) => ("output", " ↑↓ pgup pgdn scroll · esc back "),
            (Kind::Session, _) => ("session", " ↑↓ move · enter change or run · / find · esc close "),
            (Kind::Tasks, _) => ("tasks", " ↑↓ move · enter open · x stop · esc close "),
        };
        popup::draw(title, keys, lines, at, area, buf, t);
    }
}

fn wrapped(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    let lines = crate::manage::wrap(text, width);
    lines
        .into_iter()
        .map(|line| Line::from(Span::styled(line, style)))
        .collect()
}

fn row_text(row: &Row, held: &Held) -> (String, String) {
    match row {
        Row::Control(i) => {
            let c = &held.controls[*i];
            (c.label.clone(), current(c))
        }
        Row::Action(i) => {
            let a = &held.actions[*i];
            (a.label.clone(), a.detail.clone().unwrap_or_default())
        }
        Row::Steer(s) => (s.clone(), String::new()),
        Row::Task(i) => {
            let task = &held.tasks[*i];
            let mark = if task.running() { "◐" } else { "■" };
            let indent = if task.parent.is_some() { "  " } else { "" };
            (format!("{indent}{mark} {}", task_name(task)), task.kind.clone())
        }
    }
}

fn current(c: &Control) -> String {
    match c.kind.as_str() {
        "toggle" => match c.value.as_ref().and_then(Value::as_bool) {
            Some(true) => "on".into(),
            _ => "off".into(),
        },
        _ => c
            .options
            .iter()
            .find(|o| Some(json!(o.value)) == c.value)
            .map(|o| o.label.clone())
            .unwrap_or_else(|| shown(c.value.as_ref())),
    }
}

fn shown(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    }
}

fn set(c: &Control, value: Value) -> Do {
    Do::Set {
        control: c.id.clone(),
        value,
    }
}

fn confirmed(sentence: Option<String>, then: Do) -> (Stage, Took) {
    match sentence {
        Some(sentence) => (Stage::Confirm { sentence, then }, Took::Stay),
        None => (Stage::List, Took::Do(then)),
    }
}

fn next_arg(action: usize, index: usize, args: Map<String, Value>, held: &Held) -> (Stage, Took) {
    let a = &held.actions[action];
    match a.args.get(index) {
        Some(spec) => {
            let prompt = match spec.options.is_empty() {
                true => spec.label.clone(),
                false => format!("{} ({})", spec.label, spec.options.join(", ")),
            };
            (
                Stage::Line {
                    prompt,
                    buf: Field::default(),
                    then: Then::Arg { action, index, args },
                },
                Took::Stay,
            )
        }
        None => confirmed(
            a.confirm.clone(),
            Do::Act {
                action: a.id.clone(),
                args: Value::Object(args),
            },
        ),
    }
}

fn line_done(prompt: String, buf: Field, then: Then, held: &Held) -> (Stage, Took) {
    let text = buf.text().trim().to_string();
    match then {
        Then::Set(i) => {
            let c = &held.controls[i];
            let value = match (c.kind.as_str(), text.parse::<i64>()) {
                ("number", Ok(n)) => json!(n),
                _ => json!(text),
            };
            confirmed(c.confirm.clone(), set(c, value))
        }
        Then::Arg {
            action,
            index,
            mut args,
        } => {
            let spec = &held.actions[action].args[index];
            if text.is_empty() && spec.required {
                return (
                    Stage::Line {
                        prompt,
                        buf,
                        then: Then::Arg { action, index, args },
                    },
                    Took::Stay,
                );
            }
            if !text.is_empty() {
                args.insert(spec.name.clone(), json!(text));
            }
            next_arg(action, index + 1, args, held)
        }
        Then::Steer(steer) if text.is_empty() => (
            Stage::Line {
                prompt,
                buf,
                then: Then::Steer(steer),
            },
            Took::Stay,
        ),
        Then::Steer(steer) => (
            Stage::List,
            Took::Do(Do::Steer {
                steer,
                text: Some(text),
            }),
        ),
    }
}
