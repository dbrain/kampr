//! The first sentence or two of a reply that say something, out of its Markdown.

/// Two lines on a phone, near enough.
const ROOM: usize = 260;
/// Shorter than this a sentence is an opener ("Done.") rather than an answer.
const THIN: usize = 24;

pub fn lead(text: &str) -> Option<String> {
    let parts = paragraphs(text);
    let mut said = String::new();
    let mut parts = parts.iter().peekable();
    while let Some(part) = parts.next() {
        match part {
            Part::Heading(title) => {
                // A heading is only worth its words over nothing better.
                if said.is_empty() && parts.peek().is_none() {
                    said.push_str(title);
                }
            }
            Part::Item(item) => {
                // A list under nothing, or under a line that opened it.
                let sep = match said.chars().last() {
                    None => "",
                    Some(':') => " ",
                    Some(_) => "; ",
                };
                let item = first(item).trim_end_matches(['.', ';']);
                if !said.is_empty() && said.chars().count() + item.chars().count() + 2 > ROOM {
                    break;
                }
                said.push_str(sep);
                said.push_str(item);
                if !matches!(parts.peek(), Some(Part::Item(_))) {
                    break;
                }
                continue;
            }
            Part::Prose(words) => {
                // What a line opened was a table or a block of code, which says nothing in a sentence.
                if let Some(short) = said.strip_suffix(':').and_then(|s| Some(s.rfind(". ")? + 1)) {
                    said.truncate(short);
                    break;
                }
                for sentence in sentences(words).filter(|s| !bare_link(s)) {
                    let length = said.chars().count();
                    if length > THIN && length + sentence.chars().count() > ROOM {
                        return Some(end(&said));
                    }
                    if !said.is_empty() {
                        said.push(' ');
                    }
                    said.push_str(sentence);
                }
            }
        }
        if said.chars().count() > THIN && !said.ends_with(':') {
            break;
        }
    }
    (!said.is_empty()).then(|| end(&said))
}

fn end(said: &str) -> String {
    let said = match said.strip_suffix(':').and_then(|s| s.rfind(". ")) {
        Some(stop) => &said[..=stop],
        None => said,
    };
    cut(said.trim_end_matches(':').trim(), ROOM)
}

/// At a word, with an ellipsis where something was left off.
pub fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let head: String = text.chars().take(most - 1).collect();
    let at = head
        .rfind(' ')
        .filter(|at| *at > head.len() / 2)
        .unwrap_or(head.len());
    format!("{}…", head[..at].trim_end_matches([',', ';', ':', ' ']))
}

enum Part {
    Heading(String),
    Prose(String),
    Item(String),
}

fn paragraphs(text: &str) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut fenced = false;
    let mut open = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            open = false;
            continue;
        }
        if fenced || line.is_empty() || line.starts_with('|') || rule(line) {
            open = false;
            continue;
        }
        if line.starts_with('#') {
            out.push(Part::Heading(plain(line.trim_start_matches('#'))));
            open = false;
            continue;
        }
        if let Some(item) = item(line) {
            out.push(Part::Item(plain(item)));
            open = true;
            continue;
        }
        let words = plain(line.trim_start_matches(['>', ' ']));
        match out.last_mut().filter(|_| open) {
            Some(Part::Prose(said) | Part::Item(said)) => {
                said.push(' ');
                said.push_str(&words);
            }
            _ if bold(line) => out.push(Part::Heading(words)),
            _ => {
                out.push(Part::Prose(words));
                open = true;
            }
        }
    }
    out
}

/// "PR: https://…", which is listed as a link and says nothing beside it.
fn bare_link(sentence: &str) -> bool {
    let words: Vec<&str> = sentence.split_whitespace().collect();
    words.len() <= 3 && words.last().is_some_and(|w| w.contains("://"))
}

/// A line that is one bold run is a heading by another name, unless it is a whole sentence.
fn bold(line: &str) -> bool {
    line.len() > 4
        && line.starts_with("**")
        && line.trim_end_matches(':').ends_with("**")
        && !line.trim_end_matches('*').ends_with(['.', '!', '?'])
        && line.matches("**").count() == 2
        && !line.contains(". ")
        && line.chars().count() < 60
}

fn rule(line: &str) -> bool {
    line.len() > 2 && line.chars().all(|c| "-*_=─━ ".contains(c))
}

fn item(line: &str) -> Option<&str> {
    let bullet = ["- ", "* ", "+ ", "• "].iter().find_map(|b| line.strip_prefix(b));
    let item = bullet.or_else(|| {
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        (1..=3).contains(&digits).then(|| {
            line[digits..]
                .strip_prefix(". ")
                .or(line[digits..].strip_prefix(") "))
        })?
    })?;
    let item = item.trim_start();
    Some(
        ["[x] ", "[ ] ", "[X] "]
            .iter()
            .find_map(|b| item.strip_prefix(b))
            .unwrap_or(item),
    )
}

/// Its words without the marks: a link by its text, emphasis and code by what they hold.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find('[') {
        let Some((words, after)) = rest[at + 1..]
            .split_once("](")
            .filter(|(words, _)| !words.contains(['[', ']']))
        else {
            out.push_str(&rest[..=at]);
            rest = &rest[at + 1..];
            continue;
        };
        let Some((_, after)) = after.split_once(')') else {
            break;
        };
        out.push_str(rest[..at].trim_end_matches('!'));
        out.push_str(words);
        rest = after;
    }
    out.push_str(rest);
    let out = out.replace("**", "").replace("__", "").replace('`', "");
    let out: Vec<&str> = out
        .split_whitespace()
        .map(|w| match w.strip_prefix('*') {
            Some(inner) if inner.contains(char::is_alphanumeric) => inner,
            _ => w,
        })
        .collect();
    out.join(" ")
}

fn first(text: &str) -> &str {
    sentences(text).next().unwrap_or(text)
}

/// Split where a stop is followed by a space and a new sentence, so `v1.2`, `e.g. this` and
/// `main.rs` stay whole.
fn sentences(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text.trim();
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = rest
            .match_indices(['.', '!', '?'])
            .map(|(at, stop)| at + stop.len())
            .find(|&at| {
                let after = &rest[at..];
                let next = after.trim_start().chars().next();
                after.starts_with(' ')
                    && next.is_some_and(|c| !c.is_lowercase())
                    && !["e.g.", "i.e.", "vs.", "etc.", "cf."]
                        .iter()
                        .any(|short| rest[..at].ends_with(short))
            })
            .unwrap_or(rest.len());
        let (sentence, after) = rest.split_at(end);
        rest = after.trim_start();
        Some(sentence)
    })
}
