//! What a double click on a line of output means to take. `Tokens.kt` in the client is this in
//! Kotlin, and `tests/fixtures/tokens.txt` holds the two to one answer.

use std::ops::Range;

const BORDERS: &str = "│┃║";
const OPENERS: &str = "\"'`([{<,;|";
const CLOSERS: &str = "\"'`)]}>,;:.!?|";
const JOINERS: &str = "_.@+~%/:-";
const PROMPTS: &str = "$%#>❯»λ✗";
const PROSE: usize = 4;
const SHORT_NUMBER: usize = 3;
const MODIFIERS: [&str; 10] = [
    "ctrl", "control", "shift", "alt", "opt", "option", "cmd", "command", "super", "meta",
];

/// Character ranges that nest, narrowest first. `best` is the one a press takes, and `offers` is
/// false for a word of a sentence, which nobody clicks to copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens {
    pub steps: Vec<Range<usize>>,
    pub best: usize,
    pub offers: bool,
}

pub fn at(line: &[char], at: usize) -> Option<Tokens> {
    if line
        .get(at)
        .is_none_or(|c| c.is_whitespace() || BORDERS.contains(*c))
    {
        return None;
    }
    let cell = cell(line, at);
    let run = run(line, at);
    let core = core(line, at);
    let url = url(line, at);
    let path = bracketed_path(&line[run.clone()]).then(|| run.clone());
    let best = url
        .clone()
        .or(path)
        .or_else(|| core.clone())
        .unwrap_or_else(|| run.clone());
    let quoted = quoted(line, at);
    let within = core.clone().unwrap_or_else(|| run.clone());
    let part = match url.is_none() && line[at] != ':' {
        true => around(line, at, &within, |c| c != ':'),
        false => within.clone(),
    };
    let mut others: Vec<Range<usize>> = [
        Some(around(line, at, &within, |c| c.is_alphanumeric() || c == '_')),
        Some(around(line, at, &part, |c| c != '/')),
        Some(part),
        core,
        Some(run),
        quoted.clone(),
        command(line, &cell),
        Some(cell),
    ]
    .into_iter()
    .flatten()
    .filter(|r| r.contains(&at))
    .collect();
    others.sort_by_key(Range::len);
    let holds = |outer: &Range<usize>, inner: &Range<usize>| {
        outer != inner && outer.start <= inner.start && inner.end <= outer.end
    };
    let mut steps = vec![best.clone()];
    for next in others.iter().rev() {
        if holds(&steps[0], next) {
            steps.insert(0, next.clone());
        }
    }
    let at_best = steps.len() - 1;
    for next in others {
        if holds(&next, &steps[steps.len() - 1]) {
            steps.push(next);
        }
    }
    Some(Tokens {
        steps,
        best: at_best,
        offers: url.is_some() || quoted.as_ref() == Some(&best) || worth_taking(line, &best),
    })
}

fn around(line: &[char], at: usize, within: &Range<usize>, holds: impl Fn(char) -> bool) -> Range<usize> {
    if !holds(line[at]) {
        return 0..0;
    }
    let mut from = at;
    while from > within.start && holds(line[from - 1]) {
        from -= 1;
    }
    let mut to = at + 1;
    while to < within.end && holds(line[to]) {
        to += 1;
    }
    from..to
}

fn trimmed(line: &[char], range: Range<usize>) -> Range<usize> {
    let Range { mut start, mut end } = range;
    while start < end && line[start].is_whitespace() {
        start += 1;
    }
    while end > start && line[end - 1].is_whitespace() {
        end -= 1;
    }
    start..end
}

/// A panel's row between the borders either side of the press.
fn cell(line: &[char], at: usize) -> Range<usize> {
    trimmed(line, around(line, at, &(0..line.len()), |c| !BORDERS.contains(c)))
}

fn run(line: &[char], at: usize) -> Range<usize> {
    let whole = around(line, at, &(0..line.len()), |c| {
        !c.is_whitespace() && !BORDERS.contains(c)
    });
    let Range { mut start, mut end } = whole;
    while start < at && OPENERS.contains(line[start]) {
        start += 1;
    }
    while end > at + 1 && CLOSERS.contains(line[end - 1]) && !closes(&line[start..end]) {
        end -= 1;
    }
    start..end
}

/// Whether the last bracket closes one inside the run, as `main()` and `[slug]` do.
fn closes(run: &[char]) -> bool {
    let close = run[run.len() - 1];
    let open = match close {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        _ => return false,
    };
    let count = |c| run.iter().filter(|r| **r == c).count();
    count(open) >= count(close)
}

/// An address, a path with its line, a hash, an image and its tag: letters, digits and what joins
/// them.
fn core(line: &[char], at: usize) -> Option<Range<usize>> {
    let Range { mut start, mut end } = around(line, at, &(0..line.len()), |c| {
        c.is_alphanumeric() || JOINERS.contains(c)
    });
    while end > start && matches!(line[end - 1], '.' | ':' | '-') {
        end -= 1;
    }
    if start < end && line[start] == ':' && line.get(start + 1) != Some(&':') {
        start += 1;
    }
    let core = start..end;
    (core.contains(&at) && line[core.clone()].iter().any(|c| c.is_alphanumeric())).then_some(core)
}

fn url(line: &[char], at: usize) -> Option<Range<usize>> {
    let ends = |c: char| c.is_whitespace() || "\"'`<>()[]{}".contains(c) || BORDERS.contains(c);
    (0..line.len().saturating_sub(3))
        .filter(|colon| line[*colon..].starts_with(&[':', '/', '/']))
        .find_map(|colon| {
            let mut start = colon;
            while start > 0 && (line[start - 1].is_alphanumeric() || matches!(line[start - 1], '+' | '-')) {
                start -= 1;
            }
            let mut end = colon + 3;
            while end < line.len() && !ends(line[end]) {
                end += 1;
            }
            while ".,;:!?".contains(line[end - 1]) {
                end -= 1;
            }
            (start < colon && end > colon + 3 && (start..end).contains(&at)).then_some(start..end)
        })
}

fn bracketed_path(run: &[char]) -> bool {
    run.contains(&'/')
        && run.iter().any(|c| matches!(c, '[' | '('))
        && run
            .iter()
            .all(|c| c.is_alphanumeric() || JOINERS.contains(*c) || "[]()$".contains(*c))
}

fn quoted(line: &[char], at: usize) -> Option<Range<usize>> {
    ['"', '\'', '`'].into_iter().find_map(|quote| {
        let mut open = None;
        for (i, _) in line.iter().enumerate().filter(|(_, c)| **c == quote) {
            match open {
                Some(from) => {
                    if (from + 1..i).contains(&at) {
                        return Some(from + 1..i);
                    }
                    open = None;
                }
                // An apostrophe is not an opening quote.
                None if i == 0 || !line[i - 1].is_alphanumeric() => open = Some(i),
                None => {}
            }
        }
        None
    })
}

fn command(line: &[char], cell: &Range<usize>) -> Option<Range<usize>> {
    (cell.start..cell.end.saturating_sub(1))
        .find(|&i| {
            PROMPTS.contains(line[i])
                && line[i + 1] == ' '
                && match (i > cell.start).then(|| line[i - 1]) {
                    None => true,
                    Some(before) if before.is_whitespace() => !matches!(line[i], '#' | '>' | '%'),
                    Some(before) => !before.is_ascii_digit(),
                }
        })
        .map(|i| trimmed(line, i + 1..cell.end))
}

fn worth_taking(line: &[char], best: &Range<usize>) -> bool {
    let text = &line[best.clone()];
    if text.iter().all(|c| c.is_ascii_digit()) {
        return text.len() >= SHORT_NUMBER;
    }
    text.iter().any(|c| c.is_alphanumeric())
        && !chord(text)
        && (!plain(text) || prose_around(line, best) < PROSE)
}

/// `shift+tab` in a program's hints is a key to press, not text to keep.
fn chord(text: &[char]) -> bool {
    let mut keys = text.split(|c| *c == '+');
    let first: String = keys.next().unwrap_or_default().iter().collect();
    let rest: Vec<&[char]> = keys.collect();
    MODIFIERS.contains(&first.to_lowercase().as_str())
        && !rest.is_empty()
        && rest.iter().all(|key| !key.is_empty())
}

fn plain(word: &[char]) -> bool {
    word.first().is_some_and(|c| c.is_alphabetic())
        && word.last().is_some_and(|c| c.is_alphabetic())
        && word
            .iter()
            .all(|c| c.is_alphabetic() || matches!(c, '\'' | '’' | '-'))
}

/// How many plain words stand in a row here with one space between them. A listing's columns stand
/// further apart.
fn prose_around(line: &[char], best: &Range<usize>) -> usize {
    let words: Vec<&[char]> = line.split(|c| *c == ' ').collect();
    let here = line[..best.start].iter().filter(|c| **c == ' ').count();
    let wraps = |c: &char| OPENERS.contains(*c) || CLOSERS.contains(*c);
    let is_plain = |word: &&[char]| {
        let from = word.iter().position(|c| !wraps(c)).unwrap_or(word.len());
        let to = word.iter().rposition(|c| !wraps(c)).map_or(from, |i| i + 1);
        plain(&word[from..to])
    };
    let before = words[..here].iter().rev().take_while(|w| is_plain(w)).count();
    let after = words[here + 1..].iter().take_while(|w| is_plain(w)).count();
    before + 1 + after
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_press_in_the_shared_fixture_takes_what_it_says() {
        let mut line = Vec::new();
        let mut wrong = Vec::new();
        let mut pressed = 0;
        for row in include_str!("../tests/fixtures/tokens.txt").lines() {
            if let Some(text) = row.strip_prefix("> ") {
                line = text.chars().collect();
                continue;
            }
            if row.is_empty() || row.starts_with('#') {
                continue;
            }
            let mut fields = row.split('\t');
            let press: Vec<char> = fields.next().unwrap().chars().collect();
            let (offers, best) = match fields.next().unwrap().strip_prefix('-') {
                Some(best) if !best.starts_with('-') => (false, best.to_string()),
                _ => (true, row.split('\t').nth(1).unwrap().to_string()),
            };
            let from = line
                .windows(press.len())
                .position(|w| w == press)
                .unwrap_or_else(|| panic!("{row}"));
            let got = at(&line, from).unwrap_or_else(|| panic!("nothing at {row}"));
            let said = |r: &Range<usize>| line[r.clone()].iter().collect::<String>();
            pressed += 1;
            if (said(&got.steps[got.best]), got.offers) != (best, offers) {
                wrong.push(format!(
                    "{row}\n   got {:?} offers {}",
                    said(&got.steps[got.best]),
                    got.offers
                ));
            }
            let steps = got.steps.iter().map(said).collect::<Vec<_>>().join(" | ");
            if fields.next().is_some_and(|want| want != steps) {
                wrong.push(format!("{row}\n   got {steps}"));
            }
        }
        assert!(pressed > 40, "{pressed}");
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_press_on_nothing_takes_nothing() {
        let line: Vec<char> = "a  │ b".chars().collect();
        for i in [1, 3, 9] {
            assert_eq!(at(&line, i), None, "{i}");
        }
    }
}
