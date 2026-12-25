//! What an agent did while nobody was looking, off its transcript alone (docs/35): no model is asked.

mod lead;

use crate::model::{Block, CodeRole, Role, ToolState, Turn, TurnKind};
use lead::lead;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const FILES: usize = 40;
const LINKS: usize = 3;
const ASK: usize = 200;
/// How many nods back what was agreed to may be.
const NODS: usize = 6;
const INTERRUPTED: &str = "[Request interrupted by user";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Digest {
    /// The newest thing a person asked for, in one line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked: Option<String>,
    /// How many things they asked for in the window, with the one still being worked on as it opened.
    pub asks: u32,
    /// How the newest reply begins: what it came to, rather than what it ended on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub did: Option<String>,
    /// The turn `did` is out of, for a client that opens the conversation there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Touched>,
    /// Every file changed, where more than `files` lists.
    pub changed: u32,
    pub tools: u32,
    pub workers: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    /// Unix seconds: the first and the newest thing in the window.
    pub began: i64,
    pub ended: i64,
    /// Seconds between each ask and the last thing said to it.
    pub busy: i64,
    /// Whether the newest thing a person asked for has an answer in words.
    pub answered: bool,
    pub interrupted: bool,
    /// Whether a tool it started since has not come back.
    #[serde(skip)]
    pub running: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Touched {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Link {
    pub url: String,
    /// A pull or merge request, which leads.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pr: bool,
}

/// `None` where nothing was said or done after `since`.
pub fn digest(turns: &[Turn], since: i64) -> Option<Digest> {
    Trace::of(turns).since(since)
}

/// A transcript cut down to what [`Digest`] is made of, so that any window of it is told without
/// the transcript.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trace {
    /// Windows that open before this are not all here. `None` where nothing was dropped.
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<i64>,
    steps: Vec<Step>,
    /// What the newest ask came to: every window ends at the newest turn, so every one is told by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    asked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply: Option<Reply>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Step {
    at: i64,
    #[serde(skip_serializing_if = "What::is_work")]
    what: What,
    #[serde(skip_serializing_if = "is_none")]
    tools: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    running: bool,
    #[serde(skip_serializing_if = "is_none")]
    workers: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<Touched>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    prs: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum What {
    Ask,
    Interrupt,
    #[default]
    Work,
}

impl What {
    fn is_work(&self) -> bool {
        *self == Self::Work
    }
}

// Serde hands a predicate a reference whatever the type.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_none(count: &u32) -> bool {
    *count == 0
}

/// The newest reply in words to the newest ask, or to nobody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Reply {
    /// Which step it is in, while that step is held.
    step: Option<usize>,
    turn: String,
    did: Option<String>,
    links: Vec<String>,
}

impl Trace {
    pub fn of(turns: &[Turn]) -> Self {
        let turns = stamped(turns);
        let mut steps: Vec<Step> = Vec::new();
        let mut newest = None;
        let mut replied = None;
        for (index, (turn, at)) in turns.iter().enumerate() {
            let step = step(turn, *at);
            if step.what == What::Ask {
                (newest, replied) = (Some(index), None);
            }
            match steps.last_mut() {
                Some(last) if last.at == step.at && last.what.is_work() && step.what.is_work() => {
                    last.join(step)
                }
                _ => steps.push(step),
            }
            if turn.role == Role::Assistant && turn.blocks.iter().any(|b| words(b).is_some()) {
                replied = Some((*turn, steps.len() - 1));
            }
        }
        let asked = newest.and_then(|newest| {
            // "yes please" names nothing: what it agreed to was asked for before it.
            let asked = turns[..=newest].iter().rev().map(|(t, _)| *t).filter(|t| asks(t));
            let named = asked.clone().take(NODS).find(|t| !nod(said(t)));
            named.or(asked.clone().next()).map(|t| one_line(said(t), ASK))
        });
        Self {
            from: None,
            steps,
            asked,
            reply: replied.map(|(turn, step)| Reply::of(turn, step)),
        }
    }

    /// Whether a window opening at `since` is all here.
    pub fn covers(&self, since: i64) -> bool {
        self.from.is_none_or(|from| since >= from)
    }

    /// Forgets what no window opening at `from` or later needs, and the oldest past `most` steps.
    pub fn prune(&mut self, from: i64, most: usize) {
        self.forget(from);
        if let Some(over) = self.steps.len().checked_sub(most + 1) {
            self.forget(self.steps[over].at);
        }
    }

    fn forget(&mut self, from: i64) {
        if self.steps.first().is_none_or(|step| step.at > from) {
            return;
        }
        let first = self.first(from).unwrap_or(self.steps.len());
        let opening = match first < self.steps.len() {
            true => self.opening(first),
            false => first,
        };
        // The work between the two is in no window, and an interruption there is in every one.
        let mut index = 0;
        self.steps.retain(|step| {
            index += 1;
            index > first || (index > opening && !step.what.is_work())
        });
        let gone = index - self.steps.len();
        if let Some(reply) = &mut self.reply {
            reply.step = reply.step.filter(|step| *step >= first).map(|step| step - gone);
        }
        self.from = Some(from);
    }

    fn first(&self, since: i64) -> Option<usize> {
        self.steps.iter().position(|step| step.at > since)
    }

    /// What was being worked on as they left is what the window's first work was for.
    fn opening(&self, first: usize) -> usize {
        match self.steps[first].what {
            What::Ask => first,
            _ => self.steps[..first]
                .iter()
                .rposition(|step| step.what == What::Ask)
                .unwrap_or(first),
        }
    }

    /// `None` where nothing was said or done after `since`.
    pub fn since(&self, since: i64) -> Option<Digest> {
        let steps = &self.steps;
        let first = self.first(since)?;
        let opening = self.opening(first);
        let mut out = Digest {
            began: steps[first].at,
            ended: steps.last()?.at,
            asked: self.asked.clone(),
            ..Digest::default()
        };
        let mut files: BTreeMap<&str, Touched> = BTreeMap::new();
        let mut prs: Vec<&str> = Vec::new();
        let mut started: Option<i64> = None;
        let mut last = out.began;
        for (index, step) in steps.iter().enumerate().skip(opening) {
            match step.what {
                What::Interrupt => {
                    out.interrupted = true;
                    continue;
                }
                What::Ask => {
                    out.busy += last - started.unwrap_or(last);
                    last = step.at.max(since);
                    started = Some(last);
                    out.asks += 1;
                    out.interrupted = false;
                    out.running = false;
                    continue;
                }
                What::Work if index < first => continue,
                What::Work => {}
            }
            last = step.at;
            started.get_or_insert(step.at);
            out.tools += step.tools;
            out.workers += step.workers;
            out.running |= step.running;
            for file in &step.files {
                let entry = files.entry(&file.path).or_default();
                entry.added += file.added;
                entry.removed += file.removed;
            }
            prs.extend(step.prs.iter().map(String::as_str));
        }
        out.busy += last - started.unwrap_or(last);

        // One said to nobody is only in the windows its own step is in.
        let answers = |reply: &&Reply| out.asks > 0 || reply.step.is_some_and(|step| step >= first);
        let reply = self.reply.as_ref().filter(answers);
        out.links = link(&prs, reply.map(|r| r.links.as_slice()).unwrap_or_default());
        if let Some(reply) = reply {
            out.did = reply.did.clone();
            out.turn = Some(reply.turn.clone());
            out.answered = true;
        }
        out.changed = files.len() as u32;
        out.files = files
            .into_iter()
            .map(|(path, touched)| Touched {
                path: path.to_string(),
                ..touched
            })
            .collect();
        out.files.sort_by_key(|f| std::cmp::Reverse(f.added + f.removed));
        out.files.truncate(FILES);
        Some(out)
    }
}

impl Reply {
    fn of(turn: &Turn, step: usize) -> Self {
        let text: Vec<&str> = turn.blocks.iter().filter_map(words).collect();
        let text = text.join("\n\n");
        let mut links: Vec<String> = Vec::new();
        for url in urls(&text).filter(|u| !is_pr(u) && !is_local(u)) {
            if links.len() < LINKS && !links.iter().any(|l| l == url) {
                links.push(url.to_string());
            }
        }
        Self {
            step: Some(step),
            turn: turn.id.clone(),
            did: lead(&text),
            links,
        }
    }
}

impl Step {
    fn join(&mut self, other: Self) {
        self.tools += other.tools;
        self.workers += other.workers;
        self.running |= other.running;
        self.files.extend(other.files);
        self.prs.extend(other.prs);
    }
}

fn step(turn: &Turn, at: i64) -> Step {
    let mut out = Step {
        at,
        ..Step::default()
    };
    if turn.role == Role::User && said(turn).starts_with(INTERRUPTED) {
        out.what = What::Interrupt;
        return out;
    }
    if asks(turn) {
        out.what = What::Ask;
        return out;
    }
    for block in &turn.blocks {
        match block {
            Block::Tool { state, .. } => {
                out.tools += u32::from(*state != ToolState::Running);
                out.running |= *state == ToolState::Running;
            }
            Block::Sub { .. } => out.workers += 1,
            Block::Diff { path, text } if !scratch(path.as_deref()) => {
                let (added, removed) = tally(text);
                out.files.push(Touched {
                    path: path.clone().unwrap_or_default(),
                    added,
                    removed,
                });
            }
            Block::Code {
                text,
                role: Some(CodeRole::Output),
                ..
            } => {
                // A listing names many; the one a command just opened is on its own.
                if let [only] = urls(text).filter(|u| is_pr(u)).collect::<Vec<_>>()[..] {
                    out.prs.push(only.to_string());
                }
            }
            Block::Md { text, .. } => out.prs.extend(urls(text).filter(|u| is_pr(u)).map(String::from)),
            _ => {}
        }
    }
    out
}

fn link(prs: &[&str], others: &[String]) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    let prs = prs.iter().rev().map(|url| (*url, true));
    for (url, pr) in prs.chain(others.iter().map(|url| (url.as_str(), false))) {
        if out.len() < LINKS && !out.iter().any(|l| l.url == url) {
            out.push(Link {
                url: url.to_string(),
                pr,
            });
        }
    }
    out
}

/// A turn with no stamp of its own happened when the one before it did.
fn stamped(turns: &[Turn]) -> Vec<(&Turn, i64)> {
    let mut at = 0;
    turns
        .iter()
        .filter(|turn| turn.kind != Some(TurnKind::Compact) && !turn.blocks.is_empty())
        .map(|turn| {
            if let Some(stamp) = turn.at.as_deref().and_then(unix) {
                at = stamp;
            }
            (turn, at)
        })
        .collect()
}

pub fn unix(stamp: &str) -> Option<i64> {
    OffsetDateTime::parse(stamp, &Rfc3339)
        .ok()
        .map(OffsetDateTime::unix_timestamp)
}

fn words(block: &Block) -> Option<&str> {
    match block {
        Block::Md { text, att: None } if !text.trim().is_empty() => Some(text),
        _ => None,
    }
}

fn said(turn: &Turn) -> &str {
    turn.blocks.iter().find_map(words).unwrap_or_default().trim()
}

fn asks(turn: &Turn) -> bool {
    turn.role == Role::User && !said(turn).is_empty() && !said(turn).starts_with(INTERRUPTED)
}

fn nod(said: &str) -> bool {
    const WORDS: &str = " yes yeah yep yup y ok okay k sure please pls go ahead do it that this continue carry on thanks \
                         thank you cool great nice good sounds perfect lgtm proceed ta and both all of them then ";
    let mut words = said
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    said.len() < 60 && words.all(|w| w.len() < 2 || WORDS.contains(&format!(" {} ", w.to_lowercase())))
}

pub(crate) fn tally(patch: &str) -> (u32, u32) {
    let of = |sign: char, header: &str| {
        let lines = patch
            .lines()
            .filter(|l| l.starts_with(sign) && !l.starts_with(header));
        lines.count() as u32
    };
    (of('+', "+++ "), of('-', "--- "))
}

fn urls(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("http").filter_map(|(at, _)| {
        let rest = &text[at..];
        if !rest.starts_with("https://") && !rest.starts_with("http://") {
            return None;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || "<>\"`)]}|\\".contains(c))
            .unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_', '\'']);
        (url.len() > "https://".len()).then_some(url)
    })
}

fn is_pr(url: &str) -> bool {
    ["/pull/", "/merge_requests/", "/pull-requests/"]
        .iter()
        .any(|kind| {
            url.split_once(kind)
                .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn is_local(url: &str) -> bool {
    let host = url.split_once("://").map_or("", |(_, rest)| rest);
    ["localhost", "127.", "0.0.0.0", "[::1]"]
        .iter()
        .any(|local| host.starts_with(local))
}

/// Claude's own throwaway directory, which is nobody's work.
fn scratch(path: Option<&str>) -> bool {
    path.is_some_and(|p| p.starts_with("/tmp/claude-") || p.contains("/scratchpad/"))
}

fn one_line(text: &str, most: usize) -> String {
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    while let Some(after) = line
        .strip_prefix("[Image #")
        .and_then(|rest| rest.split_once(']'))
        .map(|(_, after)| after.trim_start())
        .filter(|after| !after.is_empty())
    {
        line = after.to_string();
    }
    lead::cut(&line, most)
}

#[cfg(test)]
mod tests;
