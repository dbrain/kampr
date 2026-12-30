//! A rule in a sentence, from the labels the hub gives everything.

use super::Around;
use crate::pulls::clean;
use kampr_client::{AutoAct, AutoField, AutoList, AutoQueued, AutoRule, AutoTrigger, AutoWhen, argv};

/// The ways a condition compares, as the wire has them and in words.
pub(super) const WAYS: [(&str, &str); 4] = [
    ("is", "is"),
    ("not", "is not"),
    ("has", "contains"),
    ("like", "is like"),
];

fn or<'a>(label: &'a str, name: &'a str) -> &'a str {
    if label.trim().is_empty() { name } else { label }
}

pub(super) fn trigger(list: &AutoList, name: &str) -> String {
    let known = list.triggers.iter().find(|t| t.name == name);
    clean(known.map_or(name, |t| or(&t.label, name)))
}

pub(super) fn kind(list: &AutoList, name: &str) -> String {
    let known = list.actions.iter().find(|a| a.name == name);
    clean(known.map_or(name, |a| or(&a.label, name)))
}

fn of<'a>(list: &'a AutoList, on: &[String]) -> Vec<&'a AutoTrigger> {
    let all = list.triggers.iter();
    all.filter(|t| on.is_empty() || on.contains(&t.name)).collect()
}

/// What these triggers can be narrowed by, and which of them do not carry it.
pub(super) fn fields<'a>(list: &'a AutoList, on: &[String]) -> Vec<(&'a AutoField, Vec<String>)> {
    let triggers = of(list, on);
    let mut out: Vec<(&AutoField, Vec<String>)> = Vec::new();
    for field in triggers.iter().flat_map(|t| &t.fields) {
        if out.iter().any(|(seen, _)| seen.name == field.name) {
            continue;
        }
        let without = triggers
            .iter()
            .filter(|t| t.fields.iter().all(|f| f.name != field.name));
        let without = without.map(|t| trigger(list, &t.name)).collect();
        out.push((field, without));
    }
    out
}

pub(super) fn field<'a>(list: &'a AutoList, on: &[String], name: &str) -> Option<&'a AutoField> {
    let own = of(list, on).into_iter().chain(&list.triggers);
    own.flat_map(|t| &t.fields).find(|f| f.name == name)
}

/// The `{field}`s to write in a command or a prompt, in words.
pub(super) fn filled(list: &AutoList, on: &[String]) -> String {
    let fields = fields(list, on);
    let has = |name: &&String| fields.iter().any(|(field, _)| field.name == **name);
    let names: Vec<String> = list
        .fills
        .iter()
        .filter(has)
        .map(|name| format!("{{{name}}}"))
        .collect();
    match names.is_empty() {
        true => String::new(),
        false => format!("filled in for you: {}", names.join(" ")),
    }
}

/// As it reads inside a sentence, unless it starts with a name such as CI.
fn lower(text: &str) -> String {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(first), second) if !second.is_some_and(char::is_uppercase) => {
            first.to_lowercase().chain(text.chars().skip(1)).collect()
        }
        _ => text.into(),
    }
}

pub(super) fn condition(list: &AutoList, on: &[String], when: &AutoWhen) -> String {
    let label = field(list, on, &when.field).map_or(when.field.as_str(), |f| or(&f.label, &f.name));
    let way = WAYS.iter().find(|(way, _)| *way == when.is);
    let any: Vec<&str> = when.value.split(',').map(str::trim).collect();
    let way = way.map_or(when.is.as_str(), |(_, said)| said);
    clean(&format!("{} {way} {}", lower(label), any.join(" or ")))
}

pub(super) fn span(seconds: u64) -> String {
    let (n, unit) = [(86_400, "day"), (3600, "hour"), (60, "minute")]
        .into_iter()
        .find(|(size, _)| seconds >= *size && seconds.is_multiple_of(*size))
        .map_or((seconds, "second"), |(size, unit)| (seconds / size, unit));
    match n {
        1 => format!("1 {unit}"),
        n => format!("{n} {unit}s"),
    }
}

pub(super) fn at_once(n: u32) -> String {
    match n {
        0 => "any number at once".into(),
        1 => "one after another".into(),
        n => format!("{n} at once"),
    }
}

/// What something in line waits for.
pub(super) fn holds(one: &AutoQueued, now: i64) -> String {
    match (one.why.as_str(), &one.on, one.due) {
        ("wait", _, Some(due)) => {
            let left = u64::try_from(due - now).unwrap_or_default().div_ceil(60).max(1) * 60;
            format!("in {}, if nothing more happens", span(left))
        }
        ("wait", ..) => "once it settles".into(),
        ("turn", ..) => "after the ones before it".into(),
        ("offline", Some(on), _) => format!("once {} is back", clean(on)),
        ("offline", ..) => "once its machine is back".into(),
        ("paused", ..) => "once automations go on again".into(),
        (other, ..) => clean(other),
    }
}

/// The same of one just let go ahead, which is answered with the word alone.
pub(crate) fn held(why: &str) -> String {
    let one = AutoQueued {
        why: why.into(),
        ..AutoQueued::default()
    };
    match why {
        "wait" | "turn" | "offline" | "paused" => format!("it goes {}", holds(&one, 0)),
        other => format!("in line · {}", clean(other)),
    }
}

pub(super) fn act(list: &AutoList, around: &Around, act: &AutoAct) -> String {
    match act.act.as_str() {
        "run" => {
            let cwd = match act.text("cwd") {
                "" => String::new(),
                cwd => format!(" in {cwd}"),
            };
            let machine = match act.text("node") {
                "" => "a machine you choose".into(),
                node => around.machine(node),
            };
            clean(&format!("run {} on {machine}{cwd}", argv::join(&act.args())))
        }
        "prompt" => clean(&format!(
            "prompt {}: {}",
            match act.text("pane") {
                "" => "an agent you choose".into(),
                pane => around.pane(pane),
            },
            act.text("text")
        )),
        other => lower(&kind(list, other)),
    }
}

pub(super) fn summary(list: &AutoList, around: &Around, rule: &AutoRule) -> String {
    let on: Vec<String> = rule.on.iter().map(|name| lower(&trigger(list, name))).collect();
    let when = rule.when.iter().map(|when| condition(list, &rule.on, when));
    let when: Vec<String> = when.collect();
    let acts: Vec<String> = rule.acts.iter().map(|a| act(list, around, a)).collect();
    let only = match when.is_empty() {
        true => String::new(),
        false => format!(", only if {}", when.join(" and ")),
    };
    format!("When {}{only}: {}", on.join(" or "), acts.join(", then "))
}

pub(super) fn start(rule: &AutoRule) -> String {
    match rule.start.as_str() {
        "auto" => "Start by itself".into(),
        "tap" => "Ask me first".into(),
        other => clean(other),
    }
}

/// Everything else that is set, where it is not what every rule has.
pub(super) fn terms(rule: &AutoRule) -> String {
    let start = (!rule.by_itself()).then(|| match rule.start.as_str() {
        "tap" => "asks you first".into(),
        other => clean(other),
    });
    let once = rule.once.then(|| "just once".to_string());
    let until = rule
        .until
        .map(|at| format!("until {}", crate::convo::stamps::day(at)));
    let wait = rule.wait.filter(|wait| *wait > 0);
    let wait = wait.map(|wait| format!("after {} of quiet", span(wait)));
    let together = rule.at_once.filter(|n| *n != 1).map(at_once);
    let most = rule.most.map(|most| format!("{most} a day at most"));
    let builtin = rule.builtin.then(|| "built in".to_string());
    let terms = [builtin, start, wait, together, once, until, most]
        .into_iter()
        .flatten();
    terms.collect::<Vec<_>>().join(" · ")
}

pub(super) fn outcome(outcome: &str) -> String {
    match outcome {
        "unknown" => "nobody knows if it worked".into(),
        "dismissed" => "not now".into(),
        other => clean(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_is_lowered_into_a_sentence_and_an_initialism_is_not() {
        for (label, said) in [
            ("You're asked", "you're asked"),
            ("CI failed", "CI failed"),
            ("A run ended", "a run ended"),
            ("", ""),
        ] {
            assert_eq!(lower(label), said);
        }
    }
}
