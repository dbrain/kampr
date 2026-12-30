//! What happened to the pull requests a read found, as automations are told it (docs/38 §3).

use super::facts::{Act, Event, Pull, Search};
use super::rules::{Reader, Why, row, same, says, since};
use super::store::Level;
use crate::auto::catalog::{ASKED, CHECKS, CLOSED, DISMISSED, PUSHED, REPLIED};
use crate::auto::fact::{Fact, Fields, put, yes};

fn word(why: Why) -> &'static str {
    match why {
        Why::Approved => "approved",
        Why::Changes => "changes",
        _ => "replied",
    }
}

/// What it is, whatever has happened to it.
pub fn fields(pull: &Pull, reader: &Reader) -> Fields {
    let mut fields = Fields::new();
    let mut set = |name: &str, value: Option<&str>| put(&mut fields, name, value);
    set("repo", Some(&pull.repo));
    set("org", pull.repo.split('/').next());
    set("number", Some(&pull.number.to_string()));
    set("url", Some(&pull.url));
    set("title", Some(&pull.title));
    set("author", Some(&pull.author));
    set("author_is", Some(if pull.bot { "bot" } else { "person" }));
    set("login", Some(reader.login));
    set("state", Some(&pull.state));
    set("review", pull.review.as_deref());
    set("checks", pull.checks.as_deref());
    set("branch", pull.branch.as_deref());
    set("fork", pull.fork.and_then(yes));
    fields
}

pub fn title(pull: &Pull) -> String {
    let repo = pull.repo.rsplit('/').next().unwrap_or(&pull.repo);
    format!("{repo}#{} {}", pull.number, pull.title)
}

struct Happened<'a> {
    pull: &'a Pull,
    reader: &'a Reader<'a>,
    level: Level,
    machine: &'a str,
}

impl Happened<'_> {
    fn fact(&self, on: &str, which: &str, says: String, who: Option<&str>, at: i64) -> Fact {
        let (pull, reader) = (self.pull, self.reader);
        let mut fields = fields(pull, reader);
        put(&mut fields, "who", who);
        put(&mut fields, "machine", Some(self.machine));
        let marked = row(pull, reader, self.level, None).is_some_and(|row| row.loud && row.when == at);
        put(&mut fields, "marked", yes(marked));
        Fact {
            on: on.into(),
            key: format!("{on}:{}:{}:{which}", reader.login.to_lowercase(), pull.url),
            about: pull.url.clone(),
            says,
            title: title(pull),
            at,
            fields,
            url: Some(pull.url.clone()),
            pane: None,
            cohort: None,
        }
    }

    fn by(&self, on: &str, event: &Event, says: &str) -> Fact {
        let which = event.at.to_string();
        self.fact(
            on,
            &which,
            format!("{} {says}", event.who),
            Some(&event.who),
            event.at,
        )
    }
}

pub fn happened(pull: &Pull, reader: &Reader, level: Level, machine: &str) -> Vec<Fact> {
    let of = Happened {
        pull,
        reader,
        level,
        machine,
    };
    let mine = same(&pull.author, reader.login);
    let live = matches!(pull.state.as_str(), "open" | "draft");
    let mut facts = Vec::new();
    if mine {
        if let (_, Some((event, why))) = since(pull, reader.login, says)
            && live
        {
            let said = match why {
                Why::Approved => "approved it",
                Why::Changes => "asked for changes",
                _ => "replied",
            };
            let mut fact = of.by(REPLIED, event, said);
            put(&mut fact.fields, "how", Some(word(why)));
            facts.push(fact);
        }
        let settled = pull.checks.as_deref().filter(|checks| *checks != "pending");
        if let (true, Some(checks), Some(head)) = (live, settled, &pull.head) {
            let said = match checks {
                "pass" => "Checks passed",
                _ => "Checks failed",
            };
            facts.push(of.fact(
                CHECKS,
                &format!("{head}:{checks}"),
                said.into(),
                None,
                pull.updated,
            ));
        }
        return facts;
    }
    let asked = pull
        .events
        .iter()
        .rev()
        .find(|e| e.act == Act::Asked && e.of.as_deref().is_some_and(|of| same(of, reader.login)));
    if let Some(event) = asked.filter(|_| pull.state == "open" && pull.found.contains(&Search::Direct)) {
        facts.push(of.by(ASKED, event, "asked for your review"));
    }
    if let Some(event) = super::rules::undone(pull, reader.login).filter(|_| pull.state == "open") {
        facts.push(of.by(DISMISSED, event, "dismissed your review"));
    }
    if !pull.found.contains(&Search::Touched) {
        return facts;
    }
    let pushed = |act| (act == Act::Pushed).then_some(Why::Pushed);
    if let (true, Some((event, _))) = since(pull, reader.login, pushed)
        && live
    {
        let which = pull.head.clone().unwrap_or_else(|| event.at.to_string());
        let says = format!("{} pushed new commits", pull.author);
        facts.push(of.fact(PUSHED, &which, says, Some(&pull.author), event.at));
    }
    let over = |act| match act {
        Act::Merged => Some(Why::Merged),
        Act::Closed => Some(Why::Closed),
        _ => None,
    };
    if let (true, Some((event, why))) = since(pull, reader.login, over)
        && !live
    {
        let said = if why == Why::Merged {
            "merged it"
        } else {
            "closed it"
        };
        facts.push(of.by(CLOSED, event, said));
    }
    facts
}

#[cfg(test)]
mod tests;
