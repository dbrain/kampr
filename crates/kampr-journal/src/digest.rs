//! What an agent did while nobody was looking, off its transcript alone (docs/35): no model is asked.

mod lead;

use crate::model::{Block, CodeRole, Role, ToolState, Turn, TurnKind};
use lead::lead;
use serde::Serialize;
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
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
    let turns: Vec<(&Turn, i64)> = stamped(turns);
    let first = turns.iter().position(|(_, at)| *at > since)?;
    // What was being worked on as they left is what the window's first work was for.
    let opening = match asks(turns[first].0) {
        true => first,
        false => turns[..first].iter().rposition(|(t, _)| asks(t)).unwrap_or(first),
    };
    let mut out = Digest {
        began: turns[first].1,
        ended: turns.last()?.1,
        ..Digest::default()
    };
    let mut files: BTreeMap<&str, Touched> = BTreeMap::new();
    let mut prs: Vec<&str> = Vec::new();
    let mut newest = opening;
    let mut started: Option<i64> = None;
    let mut last = out.began;
    for (at, (turn, stamp)) in turns.iter().enumerate().skip(opening) {
        if turn.role == Role::User && said(turn).starts_with(INTERRUPTED) {
            out.interrupted = true;
            continue;
        }
        if asks(turn) {
            out.busy += last - started.unwrap_or(last);
            started = Some((*stamp).max(since));
            last = (*stamp).max(since);
            newest = at;
            out.asks += 1;
            out.interrupted = false;
            out.running = false;
            continue;
        }
        if at < first {
            continue;
        }
        last = *stamp;
        started.get_or_insert(*stamp);
        for block in &turn.blocks {
            match block {
                Block::Tool { state, .. } => {
                    out.tools += u32::from(*state != ToolState::Running);
                    out.running |= *state == ToolState::Running;
                }
                Block::Sub { .. } => out.workers += 1,
                Block::Diff { path, text } if !scratch(path.as_deref()) => {
                    let entry = files.entry(path.as_deref().unwrap_or_default()).or_default();
                    let (added, removed) = tally(text);
                    entry.added += added;
                    entry.removed += removed;
                }
                Block::Code {
                    text,
                    role: Some(CodeRole::Output),
                    ..
                } => {
                    // A listing names many; the one a command just opened is on its own.
                    if let [only] = urls(text).filter(|u| is_pr(u)).collect::<Vec<_>>()[..] {
                        prs.push(only);
                    }
                }
                Block::Md { text, .. } => prs.extend(urls(text).filter(|u| is_pr(u))),
                _ => {}
            }
        }
    }
    out.busy += last - started.unwrap_or(last);
    // "yes please" names nothing: what it agreed to was asked for before it.
    let asked = turns[..=newest].iter().rev().map(|(t, _)| *t).filter(|t| asks(t));
    let named = asked.clone().take(NODS).find(|t| !nod(said(t)));
    out.asked = named.or(asked.clone().next()).map(|t| one_line(said(t), ASK));

    let reply = turns[newest..]
        .iter()
        .skip(usize::from(asks(turns[newest].0)))
        .rev()
        .find(|(t, _)| t.role == Role::Assistant && t.blocks.iter().any(|b| words(b).is_some()));
    if let Some((turn, _)) = reply {
        let text: Vec<&str> = turn.blocks.iter().filter_map(words).collect();
        let text = text.join("\n\n");
        out.did = lead(&text);
        out.turn = Some(turn.id.clone());
        out.answered = true;
        let others = urls(&text).filter(|u| !is_pr(u) && !is_local(u));
        out.links = link(&prs, others);
    } else {
        out.links = link(&prs, std::iter::empty());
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

fn link<'a>(prs: &[&'a str], others: impl Iterator<Item = &'a str>) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    let prs = prs.iter().rev().map(|url| (*url, true));
    for (url, pr) in prs.chain(others.map(|url| (url, false))) {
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
