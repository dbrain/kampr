//! A transcript's turns as a reader takes them (`Exchange.kt`, `TurnView.kt`): what was asked, the
//! whole reply to it, and inside that each call with everything that came of it.

use super::whole::Cut;
use super::{Block, LIVE, OUTPUT, PLAN, Turn};

/// Under this a folded run would hide as many rows as it costs.
const RUN_MIN: usize = 3;

pub(super) enum Part<'a> {
    Prose(&'a str, Option<&'a Cut>),
    Attach(&'a str, &'a super::Att),
    Code(Option<&'a str>, &'a str, Option<&'a Cut>),
    Patch(Option<&'a str>, &'a str, Option<&'a Cut>),
    Launch(&'a Block),
    Thought {
        id: Option<&'a str>,
        tokens: u64,
        running: bool,
    },
    Plan {
        state: &'a str,
        text: &'a str,
        said: Option<&'a str>,
    },
    Call(Call<'a>),
}

pub(super) struct Call<'a> {
    pub name: &'a str,
    pub summary: Option<&'a str>,
    pub lines: Option<u32>,
    pub state: &'a str,
    pub detail: Vec<&'a Block>,
    pub launched: Option<&'a Block>,
    pub output: Option<&'a str>,
}

impl Call<'_> {
    pub fn verb(&self) -> &str {
        match self.state {
            "done" => verb(self.name).unwrap_or(self.name),
            _ => self.name,
        }
    }

    /// Lines its patches add and take away.
    pub fn tally(&self) -> (usize, usize) {
        self.detail
            .iter()
            .filter_map(|b| match b {
                Block::Diff { text, cut, .. } => Some(super::blocks::tally(text, cut.as_ref())),
                _ => None,
            })
            .fold((0, 0), |(a, r), (x, y)| (a + x, r + y))
    }

    /// What a copy of it takes: what it was given, then what came of it.
    pub fn source(&self) -> String {
        let given = self.detail.iter().filter_map(|b| match b {
            Block::Code { text, .. } | Block::Diff { text, .. } => Some(text.as_str()),
            _ => None,
        });
        let mut pieces: Vec<&str> = given.chain(self.output).collect();
        if pieces.is_empty() {
            pieces.extend(self.summary);
        }
        pieces
            .iter()
            .map(|p| p.trim_end_matches('\n'))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn holds(&self, needle: &str) -> bool {
        has(self.name, needle) || self.summary.is_some_and(|s| has(s, needle)) || self.hides(needle)
    }

    /// Whether what folding it puts away holds these words.
    pub fn hides(&self, needle: &str) -> bool {
        self.output.is_some_and(|o| has(o, needle))
            || self.detail.iter().any(|b| match b {
                Block::Code { text, .. } | Block::Diff { text, .. } => has(text, needle),
                _ => false,
            })
    }
}

pub(super) fn has(text: &str, needle: &str) -> bool {
    text.to_lowercase().contains(needle)
}

/// `ToolKind`'s words. A name this does not know is shown as it was given.
fn verb(name: &str) -> Option<&'static str> {
    let name: String = name
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '_' | '-'))
        .collect();
    Some(match name.as_str() {
        "read" | "readfile" | "notebookread" | "view" | "viewimage" => "Read",
        "edit" | "multiedit" | "editfile" | "applypatch" | "notebookedit" | "strreplace" => "Edited",
        "write" | "writefile" | "createfile" => "Wrote",
        "bash" | "shell" | "exec" | "execcommand" | "runcommand" | "terminal" => "Ran",
        "grep" | "glob" | "search" | "ls" | "listdir" | "find" => "Searched",
        "webfetch" | "websearch" | "fetch" => "Looked up",
        "enterplanmode" => "Started planning",
        "exitplanmode" => "Presented a plan",
        _ => return None,
    })
}

/// A call and the code, patch or launch that follows it are one thing to a reader.
pub(super) fn parts(turn: &Turn) -> Vec<Part<'_>> {
    let mut out = Vec::new();
    let mut blocks = turn.blocks.iter().peekable();
    while let Some(block) = blocks.next() {
        out.push(match block {
            Block::Tool {
                name,
                summary,
                lines,
                state,
            } => {
                let mut call = Call {
                    name,
                    summary: summary.as_deref(),
                    lines: *lines,
                    state,
                    detail: Vec::new(),
                    launched: None,
                    output: None,
                };
                let mut plan = None;
                while let Some(next) = blocks
                    .next_if(|b| matches!(b, Block::Code { .. } | Block::Diff { .. } | Block::Sub { .. }))
                {
                    match next {
                        Block::Code { text, role, .. } if role.as_deref() == Some(OUTPUT) => {
                            call.output.get_or_insert(text);
                        }
                        Block::Code { text, role, .. } if role.as_deref() == Some(PLAN) => plan = Some(text),
                        Block::Sub { .. } => {
                            call.launched.get_or_insert(next);
                        }
                        _ => call.detail.push(next),
                    }
                }
                match plan {
                    Some(text) => Part::Plan {
                        state,
                        text,
                        said: call.output,
                    },
                    None => Part::Call(call),
                }
            }
            Block::Md { text, att: None, cut } => Part::Prose(text, cut.as_ref()),
            Block::Md {
                text, att: Some(att), ..
            } => Part::Attach(text, att),
            Block::Code { text, role, cut, .. } if role.as_deref() == Some(PLAN) => {
                Part::Prose(text, cut.as_ref())
            }
            Block::Code {
                lang,
                text,
                role,
                cut,
            } => match role.as_deref() == Some(OUTPUT) {
                true => Part::Code(Some(OUTPUT), text, cut.as_ref()),
                false => Part::Code(lang.as_deref(), text, cut.as_ref()),
            },
            Block::Diff { path, text, cut } => Part::Patch(path.as_deref(), text, cut.as_ref()),
            Block::Sub { .. } => Part::Launch(block),
            Block::Think { id, tokens, running } => Part::Thought {
                id: id.as_deref(),
                tokens: *tokens,
                running: *running,
            },
            Block::Unknown => continue,
        });
    }
    out
}

/// One thing between two others: what was asked, or everything done about it.
pub(super) enum Said<'s, 't> {
    Ask(&'t Turn),
    Reply(&'s [&'t Turn]),
}

pub(super) fn exchange<'s, 't>(turns: &'s [&'t Turn]) -> Vec<Said<'s, 't>> {
    turns
        .chunk_by(|a, b| a.role != "user" && b.role != "user")
        .map(|chunk| match chunk {
            [ask] if ask.role == "user" => Said::Ask(ask),
            reply => Said::Reply(reply),
        })
        .collect()
}

/// Steps of a reply: a turn, or several in a row that did nothing but call.
pub(super) enum Step<'s, 't> {
    One(&'t Turn),
    Run(&'s [&'t Turn]),
}

pub(super) fn steps<'s, 't>(reply: &'s [&'t Turn]) -> Vec<Step<'s, 't>> {
    let calls: Vec<usize> = reply.iter().map(|t| calls_only(t)).collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < reply.len() {
        let end = at + calls[at..].iter().take_while(|n| **n > 0).count();
        match calls[at..end].iter().sum::<usize>() >= RUN_MIN {
            true => {
                out.push(Step::Run(&reply[at..end]));
                at = end;
            }
            false => {
                out.push(Step::One(reply[at]));
                at += 1;
            }
        }
    }
    out
}

/// How many calls a turn made, where it did nothing else: a turn that also spoke ends a run.
fn calls_only(turn: &Turn) -> usize {
    let parts = parts(turn);
    let mut calls = 0;
    for part in &parts {
        match part {
            Part::Call(_) => calls += 1,
            Part::Thought { .. } => {}
            _ => return 0,
        }
    }
    calls
}

/// What a part's fold is kept under.
pub(super) fn part_key(turn: &Turn, index: usize) -> String {
    format!("{}#{index}", turn.id)
}

pub(super) fn calls<'a>(turns: &[&'a Turn]) -> Vec<Call<'a>> {
    let parts = turns.iter().flat_map(|t| parts(t));
    parts
        .filter_map(|p| match p {
            Part::Call(call) => Some(call),
            _ => None,
        })
        .collect()
}

/// Whether a header is worth folding: more than one thing in it, or more than a couple of lines.
pub(super) fn foldable(turn: &Turn) -> bool {
    if turn.id == LIVE || turn.queued() {
        return false;
    }
    turn.summary() || parts(turn).len() > 1 || turn.text().matches('\n').count() >= 2
}

/// One line of a turn's own words, without markdown's punctuation.
pub(super) fn gist(turn: &Turn) -> String {
    if turn.summary() {
        return "the conversation before this, summarised".to_string();
    }
    let text = turn.text();
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    line.map(unmarked).unwrap_or_default()
}

/// A line of markdown as the words it says.
fn unmarked(line: &str) -> String {
    use pulldown_cmark::{Event, Parser};
    Parser::new(line)
        .filter_map(|event| match event {
            Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>()
        .concat()
}

pub(super) fn spoken(turn: &Turn) -> Vec<&str> {
    turn.blocks
        .iter()
        .filter_map(|b| match b {
            Block::Md { text, att: None, .. } if !text.trim().is_empty() => Some(text.trim()),
            _ => None,
        })
        .collect()
}

/// What a put-away reply says of itself: its first words, not its first call.
pub(super) fn reply_gist(reply: &[&Turn]) -> String {
    let first = reply.iter().find(|t| !spoken(t).is_empty()).or(reply.first());
    first.map(|t| gist(t)).unwrap_or_default()
}

/// The message a reply ended on, as the markdown it was written in: what came before it is the
/// agent's working, and so is a last check after it.
pub(super) fn last_message(reply: &[&Turn]) -> String {
    let last = reply.iter().rev().map(|t| spoken(t)).find(|s| !s.is_empty());
    last.unwrap_or_default().join("\n\n")
}

pub(super) fn many(n: usize, one: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {one}s"),
    }
}
