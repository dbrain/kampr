//! What a pull request is to the person whose login read it (docs/37 §3).

use super::facts::{Act, Event, Pull, Search};
use super::store::Level;
use serde::Serialize;

const OLD: i64 = 30 * 86_400;
/// How long one that is over is still news.
const OVER: i64 = 3 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Needs,
    Mine,
    Changed,
    Team,
    Bots,
    Old,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    Dismissed,
    Asked,
    Team,
    Approved,
    Changes,
    Replied,
    Pushed,
    Merged,
    Closed,
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bot {
    pub who: String,
    pub when: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub url: String,
    pub host: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    pub login: String,
    pub state: String,
    pub updated: i64,
    pub group: Group,
    pub why: Why,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    pub when: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub others: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot: Option<Bot>,
    pub loud: bool,
    /// The repository and branch it comes from.
    #[serde(skip)]
    pub head: Option<(String, String)>,
    /// The sessions with that branch checked out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub panes: Vec<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

pub struct Reader<'a> {
    pub host: &'a str,
    pub login: &'a str,
    pub now: i64,
}

struct Reason {
    group: Group,
    why: Why,
    who: Option<String>,
    when: i64,
    loud: bool,
}

impl Reason {
    fn from(group: Group, why: Why, event: &Event) -> Self {
        Self {
            group,
            why,
            who: Some(event.who.clone()),
            when: event.at,
            loud: false,
        }
    }
}

pub fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

pub fn says(act: Act) -> Option<Why> {
    Some(match act {
        Act::Approved => Why::Approved,
        Act::Changes => Why::Changes,
        Act::Commented | Act::Reviewed | Act::Dismissed => Why::Replied,
        _ => return None,
    })
}

fn happened(act: Act) -> Option<Why> {
    match act {
        Act::Pushed => Some(Why::Pushed),
        Act::Merged => Some(Why::Merged),
        Act::Closed => Some(Why::Closed),
        said => says(said),
    }
}

/// The newest thing a person did after `login` last did anything. On somebody else's pull request a
/// commit is no act of `login`'s, whoever wrote it: a branch rebased onto theirs carries it.
pub fn since<'a>(
    pull: &'a Pull,
    login: &str,
    tells: impl Fn(Act) -> Option<Why>,
) -> (bool, Option<(&'a Event, Why)>) {
    let own = same(&pull.author, login);
    let acted = |e: &Event| same(&e.who, login) && (own || e.act != Act::Pushed);
    let last = pull.events.iter().rposition(acted);
    let after = &pull.events[last.map_or(0, |at| at + 1)..];
    let news = after.iter().rev().filter(|e| !e.bot);
    let news = news.filter(|e| own || !same(&e.who, login) || e.act == Act::Pushed);
    (
        last.is_some(),
        news.filter_map(|e| Some((e, tells(e.act)?))).next(),
    )
}

fn mine(pull: &Pull, login: &str) -> Reason {
    if let (_, Some((event, why))) = since(pull, login, says) {
        return Reason {
            loud: true,
            ..Reason::from(Group::Mine, why, event)
        };
    }
    let standing = match pull.review.as_deref() {
        Some("approved") => Some((Act::Approved, Why::Approved)),
        Some("changes") => Some((Act::Changes, Why::Changes)),
        _ => None,
    };
    let given = standing.and_then(|(act, why)| Some((pull.events.iter().rev().find(|e| e.act == act)?, why)));
    match given {
        Some((event, why)) => Reason::from(Group::Mine, why, event),
        None => Reason {
            group: Group::Mine,
            why: Why::Waiting,
            who: None,
            when: pull.updated,
            loud: false,
        },
    }
}

/// The dismissing of `login`'s review by somebody else, while no other has been given.
pub fn undone<'a>(pull: &'a Pull, login: &str) -> Option<&'a Event> {
    let is_review = |act| matches!(act, Act::Approved | Act::Changes | Act::Dismissed);
    let mut reviews = pull.events.iter().rev();
    let last = reviews.find(|e| same(&e.who, login) && is_review(e.act))?;
    if last.act != Act::Dismissed {
        return None;
    }
    let of = |e: &&Event| e.act == Act::Undid && e.of.as_deref().is_some_and(|of| same(of, login));
    let undone = pull.events.iter().rev().find(of)?;
    (!same(&undone.who, login)).then_some(undone)
}

/// GitHub does not ask again for a review it dismissed, so nothing else would say so.
fn dismissed(pull: &Pull, login: &str) -> Option<Reason> {
    undone(pull, login).map(|event| Reason::from(Group::Needs, Why::Dismissed, event))
}

fn asked(pull: &Pull, login: &str) -> Reason {
    let named = |e: &&Event| e.act == Act::Asked && e.of.as_deref().is_some_and(|of| same(of, login));
    match pull.events.iter().rev().find(named) {
        // Marking somebody's branch ready asks its code owners, whoever did it being one of them.
        Some(event) if same(&event.who, login) => Reason {
            who: None,
            ..Reason::from(Group::Needs, Why::Asked, event)
        },
        Some(event) => Reason::from(Group::Needs, Why::Asked, event),
        None => Reason {
            group: Group::Needs,
            why: Why::Asked,
            who: Some(pull.author.clone()),
            when: pull.updated,
            loud: false,
        },
    }
}

fn reason(pull: &Pull, reader: &Reader) -> Option<Reason> {
    let login = reader.login;
    let found = |search| pull.found.contains(&search);
    if same(&pull.author, login) {
        return matches!(pull.state.as_str(), "open" | "draft").then(|| mine(pull, login));
    }
    let open = pull.state == "open";
    let direct = open && found(Search::Direct);
    let wanted = match dismissed(pull, login).filter(|_| open) {
        None if direct => Some(asked(pull, login)),
        dismissed => dismissed,
    };
    let old = pull.updated < reader.now - OLD;
    if let Some(wanted) = wanted {
        let group = match (old, pull.bot) {
            (true, _) => Group::Old,
            (_, true) => Group::Bots,
            _ => Group::Needs,
        };
        let loud =
            group == Group::Needs && wanted.who.is_some() && pull.review.as_deref() != Some("approved");
        return Some(Reason {
            group,
            loud,
            ..wanted
        });
    }
    if found(Search::Touched)
        && let (true, Some((event, why))) = since(pull, login, happened)
    {
        if !matches!(pull.state.as_str(), "open" | "draft") && event.at < reader.now - OVER {
            return None;
        }
        let mut reason = Reason::from(Group::Changed, why, event);
        if event.act == Act::Pushed && same(&event.who, login) {
            reason.who = Some(pull.author.clone());
        }
        return Some(reason);
    }
    (open && found(Search::Team)).then(|| Reason {
        group: if old { Group::Old } else { Group::Team },
        why: Why::Team,
        who: Some(pull.author.clone()),
        when: pull.updated,
        loud: false,
    })
}

/// `None` is a pull request with nothing to say to this reader. `seen` is when they last looked.
pub fn row(pull: &Pull, reader: &Reader, level: Level, seen: Option<i64>) -> Option<Row> {
    if level == Level::Muted {
        return None;
    }
    let reason = reason(pull, reader)?;
    let looked = seen.is_some_and(|seen| reason.when <= seen);
    if looked && reason.group == Group::Changed {
        return None;
    }
    let mine = reason.group == Group::Mine;
    let mut newest = pull.events.iter().rev();
    let bot = newest
        .find(|e| mine && e.bot && says(e.act).is_some())
        .map(|e| Bot {
            who: e.who.clone(),
            when: e.at,
        });
    let others = pull.asked.iter().filter(|who| !same(who, reader.login)).count();
    Some(Row {
        url: pull.url.clone(),
        host: reader.host.to_string(),
        repo: pull.repo.clone(),
        number: pull.number,
        title: pull.title.clone(),
        author: pull.author.clone(),
        login: reader.login.to_string(),
        state: pull.state.clone(),
        updated: pull.updated,
        group: reason.group,
        why: reason.why,
        who: reason.who,
        when: reason.when,
        others: if reason.why == Why::Asked { others } else { 0 },
        review: pull.review.clone(),
        checks: pull.checks.clone(),
        bot,
        loud: reason.loud && !looked && level == Level::Named,
        head: pull.from.clone().zip(pull.branch.clone()),
        panes: Vec::new(),
    })
}

/// One row to a pull request, however many logins read it, in the order to draw them.
pub fn ordered(rows: Vec<Row>) -> Vec<Row> {
    let mut kept: Vec<Row> = Vec::new();
    for row in rows {
        match kept.iter_mut().find(|held| held.url == row.url) {
            Some(held) if (row.group, !row.loud) < (held.group, !held.loud) => *held = row,
            Some(_) => {}
            None => kept.push(row),
        }
    }
    kept.sort_by_key(|row| (row.group, !row.loud, std::cmp::Reverse(row.when)));
    kept
}

#[cfg(test)]
mod tests;
