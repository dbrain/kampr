//! `search.convos`: the turns that hold a query, from every conversation the index has.

use super::index::Talk;
use super::rank::{Query, age, now};
use super::{Found, Hit, PER_PLACE, Stop};
use crate::state::Node;
use kampr_journal::{Registry, Role, excerpt};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// What a conversation's title, a turn's words and its tool cards are worth against each other:
/// above what [`Query::quality`] tells apart within one of them.
const TITLED: u8 = 40;
const WORDS: u8 = 10;

struct Match<'a> {
    talk: &'a Arc<Talk>,
    /// `None` for a conversation found by a title nobody said in it.
    turn: Option<usize>,
    at: u64,
    quality: u8,
    text: &'a str,
    /// Where in `text` the match is.
    from: usize,
}

pub(super) async fn find(
    node: &Arc<Node>,
    query: Query,
    limit: usize,
    stop: Stop,
) -> Result<Found, tokio::task::JoinError> {
    node.searches.index.doze();
    let node = node.clone();
    tokio::task::spawn_blocking(move || {
        let journals = node.journals();
        let (talks, unread) = node.searches.index.talks(&journals, &stop);
        let (mut found, paths) = scan_all(&talks, &query, limit, &stop);
        found.unread = unread;
        if unread > 0 {
            found.stopped.get_or_insert("unread");
        }
        if paths.is_empty() {
            return found;
        }
        let live = live(&node);
        for (hit, path) in found.hits.iter_mut().zip(&paths) {
            let open = live.get(path);
            hit.ended = open.is_none();
            hit.pane = open.cloned().or_else(|| {
                let past = super::past::local_id(&journals, hit.agent.as_deref()?, path)?;
                Some(node.global_pane(&past))
            });
        }
        found.hits.retain(|hit| hit.pane.is_some());
        found
    })
    .await
}

/// Which pane is on which transcript now.
fn live(node: &Node) -> HashMap<PathBuf, String> {
    let herd = node.herd();
    herd.panes
        .iter()
        .filter(|pane| pane.has_conversation)
        .filter_map(|pane| {
            let (_, local) = node.resolve(&pane.id)?;
            let path = match kampr_claude::provider::session_of(&local) {
                Some(session) => headless(&node.journals(), session)?,
                None => crate::http::transcript_of(node, &pane.id)?,
            };
            Some((path, pane.id.clone()))
        })
        .collect()
}

fn headless(journals: &Registry, session: &str) -> Option<PathBuf> {
    let claude = journals.get("claude")?;
    claude
        .locate(&kampr_journal::SessionRef::id("claude", session))
        .ok()
}

pub(super) fn scan_all(
    talks: &[Arc<Talk>],
    query: &Query,
    limit: usize,
    stop: &Stop,
) -> (Found, Vec<PathBuf>) {
    let mut found = Found::default();
    let mut matches: Vec<Match<'_>> = Vec::new();
    // A resumed conversation can be copied into the transcript that carries it on.
    let mut seen: HashSet<(&str, Option<&str>, &str)> = HashSet::new();
    for talk in talks {
        if let Some(why) = stop.why() {
            found.stopped = Some(why);
            break;
        }
        let titled = query.quality(&talk.title);
        let opening = titled.and_then(|_| opening(talk));
        if let Some((quality, from)) = titled {
            matches.push(Match {
                talk,
                turn: opening,
                at: talk.written(),
                quality: TITLED + quality,
                text: &talk.title,
                from,
            });
        }
        for (index, said) in talk.said.iter().enumerate() {
            if opening == Some(index) {
                continue;
            }
            let (quality, text, from) = match (query.quality(&said.text), query.quality(&said.cards)) {
                (Some((quality, from)), _) => (WORDS + quality, &said.text, from),
                (None, Some((quality, from))) => (quality, &said.cards, from),
                (None, None) if query.across(&said.text, &said.cards) => (0, &said.text, 0),
                (None, None) => continue,
            };
            if !seen.insert((&said.turn, said.at.as_deref(), &said.text)) {
                continue;
            }
            matches.push(Match {
                talk,
                turn: Some(index),
                at: unix(said.at.as_deref()).unwrap_or(talk.written()),
                // The person's own words are what they remember a conversation by.
                quality: quality * 2 + u8::from(said.role == Role::User),
                text,
                from,
            });
        }
    }
    found.total = matches.len() as u64;
    let now = now();
    matches.sort_by_key(|m| (age(m.at, now), Reverse(m.quality), Reverse(m.at)));
    let mut from: HashMap<&Path, usize> = HashMap::new();
    let mut paths = Vec::new();
    for m in matches {
        if paths.len() == limit {
            break;
        }
        let mine = from.entry(&m.talk.path).or_default();
        if *mine == PER_PLACE {
            continue;
        }
        *mine += 1;
        let said = m.turn.map(|at| &m.talk.said[at]);
        paths.push(m.talk.path.clone());
        found.hits.push(Hit {
            turn: said.map(|s| s.turn.clone()),
            role: said.map(|s| s.role),
            agent: Some(m.talk.agent.clone()),
            cwd: m.talk.cwd.clone(),
            at: Some(m.at),
            line: excerpt(m.text, m.from),
            title: m.talk.title.clone(),
            ..Hit::default()
        });
    }
    (found, paths)
}

/// The turn a conversation got its title from, so a title is one hit and it opens there.
fn opening(talk: &Talk) -> Option<usize> {
    let title = talk.title.trim_end_matches('…').trim();
    talk.said
        .iter()
        .position(|said| said.role == Role::User && said.text.trim_start().starts_with(title))
}

fn unix(at: Option<&str>) -> Option<u64> {
    let at = OffsetDateTime::parse(at?, &Rfc3339).ok()?;
    u64::try_from(at.unix_timestamp()).ok()
}
