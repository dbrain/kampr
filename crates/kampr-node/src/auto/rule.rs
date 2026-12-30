//! A rule: when these happen, if all of this holds, do that (docs/38 §4).

use super::catalog::{self, FILLS, FIRE, Trigger, standing};
use super::fact::Fact;
use serde::{Deserialize, Serialize};

const LONGEST: usize = 4000;
const LONGEST_VALUE: usize = 500;
const MOST_PARTS: usize = 32;
const MOST_A_DAY: u32 = 20;
const LONGEST_WAIT: u32 = 86_400;
const MOST_AT_ONCE: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Test {
    Is,
    Not,
    Has,
    Like,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cond {
    pub field: String,
    pub is: Test,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "lowercase")]
pub enum Act {
    Notify,
    Run {
        node: String,
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    Prompt {
        pane: String,
        text: String,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Start {
    Auto,
    /// Asked first, which is what a rule that does not say gets.
    #[default]
    Tap,
}

fn most() -> u32 {
    MOST_A_DAY
}

fn one() -> u32 {
    1
}

fn on() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub on: Vec<String>,
    #[serde(default)]
    pub when: Vec<Cond>,
    #[serde(rename = "do")]
    pub acts: Vec<Act>,
    #[serde(default = "on")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    #[serde(default)]
    pub start: Start,
    #[serde(default = "most")]
    pub most: u32,
    /// Seconds with nothing more of it before anything is done.
    #[serde(default)]
    pub wait: u32,
    /// How many of its runs may be going together, and 0 for any number.
    #[serde(default = "one")]
    pub at_once: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// The one thing it is for, as a fact names what it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

/// `*` stands for anything, and everything else for itself.
fn like(pattern: &str, value: &str) -> bool {
    let Some((head, rest)) = pattern.split_once('*') else {
        return pattern == value;
    };
    let Some(mut left) = value.strip_prefix(head) else {
        return false;
    };
    let mut parts: Vec<&str> = rest.split('*').collect();
    let tail = parts.pop().unwrap_or_default();
    for part in parts {
        match left.find(part) {
            Some(at) => left = &left[at + part.len()..],
            None => return false,
        }
    }
    left.ends_with(tail)
}

impl Act {
    /// The session it prompts.
    pub fn pane(&self) -> Option<&str> {
        match self {
            Self::Prompt { pane, .. } => Some(pane),
            _ => None,
        }
    }
}

impl Cond {
    fn wanted(&self) -> Vec<String> {
        let wanted = self.value.split(',').map(|v| v.trim().to_lowercase());
        wanted.filter(|v| !v.is_empty()).collect()
    }

    pub fn holds(&self, fact: &Fact) -> bool {
        let values: Vec<String> = fact
            .fields
            .get(&self.field)
            .map(|field| field.each().iter().map(|v| v.to_lowercase()).collect())
            .unwrap_or_default();
        let wanted = self.wanted();
        let any =
            |test: fn(&str, &str) -> bool| values.iter().any(|value| wanted.iter().any(|w| test(w, value)));
        match self.is {
            Test::Is => any(|w, v| w == v),
            Test::Not => !any(|w, v| w == v),
            Test::Has => any(|w, v| v.contains(w)),
            Test::Like => any(like),
        }
    }
}

impl Rule {
    /// Whether it does more than tell somebody.
    pub fn does(&self) -> bool {
        self.acts.iter().any(|act| *act != Act::Notify)
    }

    pub fn tells(&self) -> bool {
        self.acts.contains(&Act::Notify)
    }

    pub fn asks(&self) -> bool {
        self.does() && self.start == Start::Tap
    }

    /// Whether its notification is a place in the set of a standing trigger.
    pub fn keeps(&self, on: &str) -> bool {
        standing(on) && self.tells() && !self.once && !self.asks()
    }

    pub fn over(&self, now: i64) -> bool {
        self.until.is_some_and(|until| until <= now)
    }

    pub fn wants(&self, fact: &Fact) -> bool {
        self.on.contains(&fact.on)
            && self.about.as_ref().is_none_or(|about| *about == fact.about)
            && self.when.iter().all(|cond| cond.holds(fact))
    }

    /// Whether something of `source` could still set it off, by what is known of it now.
    pub fn may_want(&self, source: &str, fact: &Fact) -> bool {
        let of = |name: &String| Trigger::named(name).is_some_and(|t| t.source == source);
        self.on.iter().any(of)
            && self.about.as_ref().is_none_or(|about| *about == fact.about)
            && self
                .when
                .iter()
                .filter(|cond| fact.fields.contains_key(&cond.field) && !passing(&cond.field))
                .all(|cond| cond.holds(fact))
    }

    /// Whether what a rule started may set it off.
    pub fn chains(&self) -> bool {
        self.when.iter().any(|cond| cond.field == "rule")
    }

    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.chars().count() > 80 {
            return Err("a rule needs a name of up to 80 characters".into());
        }
        if self.on.is_empty() || self.on.len() > MOST_PARTS {
            return Err("a rule needs something that sets it off".into());
        }
        let mut triggers = Vec::new();
        for name in &self.on {
            triggers.push(Trigger::named(name).ok_or_else(|| format!("nothing here is called {name:?}"))?);
        }
        if self.acts.is_empty() || self.acts.len() > 8 || self.when.len() > MOST_PARTS {
            return Err("a rule does between one and eight things".into());
        }
        if self.wait > LONGEST_WAIT || self.at_once > MOST_AT_ONCE {
            return Err(format!(
                "it can wait up to a day, and do up to {MOST_AT_ONCE} at once"
            ));
        }
        if self.wait > 0 && !self.does() && self.on.iter().all(|on| self.keeps(on)) {
            return Err("those notifications show what is so now, so they cannot wait".into());
        }
        let fires = triggers.iter().any(|t| t.name == FIRE);
        for cond in &self.when {
            if !fires && !triggers.iter().any(|t| t.has(&cond.field)) {
                return Err(format!("none of those carry {:?}", cond.field));
            }
            if cond.wanted().is_empty() || cond.value.len() > LONGEST {
                return Err(format!("the condition on {:?} needs a value", cond.field));
            }
        }
        self.acts.iter().try_for_each(|act| {
            let (texts, target) = match act {
                Act::Notify => return Ok(()),
                Act::Run { node, args, cwd } => (args.iter().chain(cwd).collect::<Vec<_>>(), node),
                Act::Prompt { pane, text } => (vec![text], pane),
            };
            if target.is_empty() || texts.first().is_none_or(|t| t.trim().is_empty()) {
                return Err("say what to do, and where".into());
            }
            if texts.len() > 256 || texts.iter().map(|t| t.len()).sum::<usize>() > LONGEST {
                return Err("that is too long".into());
            }
            for name in texts.iter().flat_map(|text| holes(text)) {
                let known = catalog::TRIGGERS.iter().any(|t| t.has(name));
                if known && !FILLS.contains(&name) {
                    return Err(format!(
                        "{{{name}}} is somebody else's words, so it cannot go in there"
                    ));
                }
                if known && !triggers.iter().any(|t| t.has(name)) {
                    return Err(format!("none of those carry {{{name}}}"));
                }
            }
            Ok(())
        })
    }
}

/// Fields that say how a thing stands at the moment, which the next time it happens may differ.
fn passing(field: &str) -> bool {
    matches!(
        field,
        "state" | "review" | "checks" | "marked" | "who" | "how" | "title" | "ok" | "exit" | "rule"
    )
}

/// The `{names}` in a text. Braces around anything else are the text's own.
fn holes(text: &str) -> Vec<&str> {
    let named = |rest: &'_ str| rest.find('}').filter(|end| is_name(&rest[..*end]));
    let after = text.split('{').skip(1);
    after
        .filter_map(|rest| named(rest).map(|end| &rest[..end]))
        .collect()
}

pub fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A text with its fields filled in, for a command's argument or a prompt.
pub fn filled(text: &str, fact: &Fact) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let name = rest[1..]
            .find('}')
            .map(|end| &rest[1..=end])
            .filter(|n| is_name(n));
        let Some(name) = name else {
            out.push('{');
            rest = &rest[1..];
            continue;
        };
        let known = catalog::TRIGGERS.iter().any(|t| t.has(name));
        let given = fact.on == FIRE && !known;
        match fact.one(name).filter(|_| given || FILLS.contains(&name)) {
            Some(value) => {
                if value.chars().any(char::is_control) || value.len() > LONGEST_VALUE {
                    return Err(format!("its {name} is not one that can be passed on"));
                }
                if out.is_empty() && value.starts_with('-') {
                    return Err(format!(
                        "its {name} begins with a dash, which a command would read as an option"
                    ));
                }
                out.push_str(value);
            }
            None if known => return Err(format!("it has no {name}")),
            None => out.push_str(&rest[..name.len() + 2]),
        }
        rest = &rest[name.len() + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

fn builtin(id: &str, name: &str, on: &[&str], when: Vec<Cond>) -> Rule {
    Rule {
        id: id.into(),
        name: name.into(),
        on: on.iter().map(|on| on.to_string()).collect(),
        when,
        acts: vec![Act::Notify],
        enabled: true,
        builtin: true,
        start: Start::Auto,
        most: MOST_A_DAY,
        wait: 0,
        at_once: 1,
        once: false,
        until: None,
        about: None,
    }
}

pub fn builtins() -> Vec<Rule> {
    let marked = Cond {
        field: "marked".into(),
        is: Test::Is,
        value: "yes".into(),
    };
    vec![
        builtin("blocked", "An agent needs you", &[catalog::BLOCKED], vec![]),
        builtin("asks", "An agent asks permission", &[catalog::ASKS], vec![]),
        builtin("done", "An agent finished", &[catalog::DONE], vec![]),
        builtin(
            "adoption",
            "A container can't come back",
            &[catalog::ADOPTION],
            vec![],
        ),
        builtin(
            "prs",
            "Pull requests that need you",
            &[catalog::ASKED, catalog::DISMISSED, catalog::REPLIED],
            vec![marked],
        ),
    ]
}

#[cfg(test)]
mod tests;
