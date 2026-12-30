//! The page from top to bottom: each group with something in it, then what has been set.

use super::words::clean;
use kampr_client::{Pull, PullList};
use std::collections::HashSet;

const OPEN: [(&str, &str); 3] = [
    ("needs", "Needs you"),
    ("mine", "Yours"),
    ("changed", "Changed since you looked"),
];
const FOLDED: [(&str, &str); 3] = [
    ("team", "Your teams"),
    ("bots", "Bots"),
    ("old", "Older than 30 days"),
];
/// No group's name: a hub's are words.
const SET: &str = " set";

pub(super) enum Entry<'a> {
    Head {
        group: &'a str,
        title: String,
        count: usize,
        /// Absent on one that does not fold.
        open: Option<bool>,
    },
    Pull(&'a Pull),
    Unsent(u32),
    Set {
        name: &'a str,
        mode: &'a str,
    },
}

/// What the cursor can be on, by what it is and not by where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stop {
    Head(String),
    Pull { url: String, login: String },
    Set(String),
}

impl Entry<'_> {
    pub fn stop(&self) -> Option<Stop> {
        match self {
            Self::Head { group, open, .. } => open.map(|_| Stop::Head(group.to_string())),
            Self::Pull(pull) => Some(Stop::Pull {
                url: pull.url.clone(),
                login: pull.login.clone(),
            }),
            Self::Set { name, .. } => Some(Stop::Set(name.to_string())),
            Self::Unsent(_) => None,
        }
    }
}

pub(super) fn entries<'a>(list: &'a PullList, opened: &HashSet<String>, writes: bool) -> Vec<Entry<'a>> {
    let mut out = Vec::new();
    let known = |group: &str| OPEN.iter().chain(&FOLDED).any(|(name, _)| *name == group);
    let mut strange: Vec<&str> = Vec::new();
    for group in list.prs.iter().map(|p| &p.group).chain(list.more.keys()) {
        if !known(group) && !strange.contains(&group.as_str()) {
            strange.push(group);
        }
    }
    let open = OPEN.map(|(group, title)| (group, title.to_string(), false));
    let folded = FOLDED.map(|(group, title)| (group, title.to_string(), true));
    let strange = strange.into_iter().map(|group| match clean(group) {
        title if title.trim().is_empty() => (group, "Others".into(), false),
        title => (group, title, false),
    });
    for (group, title, folds) in open.into_iter().chain(folded).chain(strange) {
        let pulls: Vec<&Pull> = list.prs.iter().filter(|p| p.group == group).collect();
        let unsent = list.more.get(group).copied().unwrap_or_default();
        let count = pulls.len() + unsent as usize;
        if count == 0 {
            continue;
        }
        let open = !folds || opened.contains(group);
        out.push(Entry::Head {
            group,
            title,
            count,
            open: folds.then_some(open),
        });
        if open {
            out.extend(pulls.into_iter().map(Entry::Pull));
            out.extend((unsent > 0).then_some(Entry::Unsent(unsent)));
        }
    }
    if writes && !list.notify.is_empty() {
        let open = opened.contains(SET);
        out.push(Entry::Head {
            group: SET,
            title: "What you have set".into(),
            count: list.notify.len(),
            open: Some(open),
        });
        if open {
            let set = list.notify.iter();
            out.extend(set.map(|(name, mode)| Entry::Set { name, mode }));
        }
    }
    out
}
