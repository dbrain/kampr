//! What of a branch's pull request goes to an agent, and the one message it goes as (docs/37 §8).

use crate::pulls::{clean, clean_lines};
use kampr_client::BranchPull;
use kampr_client::branch_pull::{PullCheck, PullReview, PullSaid, PullThread};

/// Nothing of it is drawn or sent as it came. Addresses are, and are looked at before they are opened.
pub fn cleaned(mut pull: BranchPull) -> BranchPull {
    let line = |text: &mut String| *text = clean(text).split_whitespace().collect::<Vec<_>>().join(" ");
    let lines = |text: &mut String| *text = clean_lines(text).trim_matches('\n').to_owned();
    [&mut pull.url, &mut pull.title, &mut pull.author, &mut pull.state]
        .into_iter()
        .for_each(line);
    for check in &mut pull.failing {
        line(&mut check.name);
        check.url.iter_mut().for_each(line);
        check.summary.iter_mut().for_each(lines);
        for note in &mut check.notes {
            line(&mut note.path);
            lines(&mut note.text);
        }
    }
    let one = |said: &mut PullSaid| {
        line(&mut said.who);
        lines(&mut said.text);
    };
    for thread in &mut pull.threads {
        line(&mut thread.path);
        thread.said.iter_mut().for_each(one);
    }
    for review in &mut pull.said {
        line(&mut review.how);
        one(&mut review.said);
    }
    pull
}

pub fn place(thread: &PullThread) -> String {
    match (thread.from, thread.line) {
        (Some(from), Some(line)) if from < line => format!("{}:{from}-{line}", thread.path),
        (_, Some(line)) => format!("{}:{line}", thread.path),
        (_, None) => thread.path.clone(),
    }
}

/// The place as the agent is told it, which cannot see that the line is one that went.
fn told(thread: &PullThread) -> String {
    let removed = match (thread.side.as_str(), thread.from, thread.line) {
        ("old", Some(from), Some(line)) if from < line => " (removed lines)",
        ("old", _, Some(_)) => " (removed line)",
        _ => "",
    };
    place(thread) + removed
}

pub fn did(review: &PullReview) -> String {
    let how = match review.how.as_str() {
        "changes" => "asked for changes",
        "approved" => "approved",
        "" | "commented" => "commented",
        other => other,
    };
    format!("{} {how}", review.said.who)
}

/// A check's own words: what it came to, and what it said of each line.
pub fn found(check: &PullCheck) -> String {
    let notes = check.notes.iter().map(|note| {
        let line = note.line.map(|line| line.to_string());
        let at = [Some(note.path.clone()), line].into_iter().flatten();
        let at = at.filter(|part| !part.is_empty()).collect::<Vec<_>>().join(":");
        let said = [at, note.text.clone()]
            .into_iter()
            .filter(|part| !part.is_empty());
        said.collect::<Vec<_>>().join(": ")
    });
    let summary = check.summary.iter().cloned();
    let said = summary.chain(notes).filter(|text| !text.is_empty());
    said.collect::<Vec<_>>().join("\n")
}

pub enum Thing<'a> {
    Thread(&'a PullThread),
    Review(&'a PullReview),
    Check(&'a PullCheck),
}

fn under(head: String, text: &str) -> String {
    let lines = text.lines().map(|line| format!("> {line}").trim_end().to_owned());
    std::iter::once(head).chain(lines).collect::<Vec<_>>().join("\n")
}

/// What it is and then what was said, or only what it is where nothing was.
fn quoted(head: String, text: &str) -> String {
    let stop = if text.is_empty() { '.' } else { ':' };
    under(format!("{head}{stop}"), text)
}

impl Thing<'_> {
    fn written(&self) -> String {
        match self {
            Self::Thread(thread) => {
                let verbs = std::iter::once(format!("{}, ", told(thread)))
                    .map(|place| (place, "wrote"))
                    .chain(std::iter::repeat((String::new(), "answered")));
                let said = thread.said.iter().zip(verbs);
                let said =
                    said.map(|(said, (at, verb))| quoted(format!("{at}{} {verb}", said.who), &said.text));
                said.collect::<Vec<_>>().join("\n\n")
            }
            Self::Review(review) => quoted(did(review), &review.said.text),
            Self::Check(check) => {
                let head = format!("The check \"{}\" failed", check.name);
                match &check.url {
                    Some(url) => under(format!("{head}: {url}"), &found(check)),
                    None => quoted(head, &found(check)),
                }
            }
        }
    }
}

pub fn message(pull: &BranchPull, things: &[Thing<'_>], note: &str) -> String {
    let many = match things.len() {
        1 => "1 thing".to_owned(),
        n => format!("{n} things"),
    };
    let head = format!("From pull request #{} ({}), {many}:", pull.number, pull.url);
    let things = (1..)
        .zip(things)
        .map(|(n, thing)| format!("{n}. {}", thing.written()));
    let note = Some(note.trim().to_owned()).filter(|note| !note.is_empty());
    std::iter::once(head)
        .chain(things)
        .chain(note)
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pull(value: serde_json::Value) -> BranchPull {
        cleaned(serde_json::from_value(value).expect("a pull request"))
    }

    #[test]
    fn a_thing_with_less_to_it_is_still_a_sentence() {
        let pull = pull(json!({ "number": 7, "url": "https://x/7",
            "threads": [{ "path": "a.rs", "from": 3, "said": [{ "who": "sam", "text": "one\n\ntwo\n" }] },
                        { "path": "a.rs", "from": 1, "line": 3, "side": "old", "said": [{ "who": "sam", "text": "y" }] },
                        { "path": "a.rs", "from": 3, "line": 3, "side": "old", "said": [{ "who": "sam", "text": "x" }] }],
            "said": [{ "who": "mo", "how": "approved" }, { "who": "mo", "how": "commented", "text": "ok" }],
            "failing": [{ "name": "lint", "notes": [{ "path": "b.rs", "text": "bad" }] },
                        { "name": "build", "url": "https://x/c" }] }));
        let threads = pull.threads.iter().map(Thing::Thread);
        let reviews = pull.said.iter().map(Thing::Review);
        let checks = pull.failing.iter().map(Thing::Check);
        let things: Vec<Thing> = threads.chain(reviews).chain(checks).collect();
        assert_eq!(
            message(&pull, &things, " \n"),
            "From pull request #7 (https://x/7), 7 things:\n\n\
             1. a.rs, sam wrote:\n> one\n>\n> two\n\n\
             2. a.rs:1-3 (removed lines), sam wrote:\n> y\n\n\
             3. a.rs:3 (removed line), sam wrote:\n> x\n\n\
             4. mo approved.\n\n\
             5. mo commented:\n> ok\n\n\
             6. The check \"lint\" failed:\n> b.rs: bad\n\n\
             7. The check \"build\" failed: https://x/c"
        );
    }
}
