//! What a new line in the reply box starts with, when the one it ends was an item of a list or a
//! quote: the web box keeps them going the same way.

use crate::field::Field;

/// The next line's opening, or `None` for a line that opens with nothing.
struct Opening<'a> {
    /// The whole of it as written, quote bars and indent included.
    written: &'a str,
    next: String,
}

/// Breaks the line at the caret. An item with nothing in it ends its list instead.
pub(super) fn new_line(field: &mut Field) {
    let before = field.before();
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = &before[start..];
    let fenced = before[..start]
        .lines()
        .filter(|l| l.trim_start().starts_with("```"))
        .count()
        % 2
        == 1;
    let opening = (!fenced).then(|| opening(line)).flatten();
    let rest_is_empty = field.text()[before.len()..].split('\n').next() == Some("");
    match opening {
        Some(o) if rest_is_empty && line[o.written.len()..].trim().is_empty() => {
            let (from, to) = (start, before.len());
            field.cut(from, to);
        }
        Some(o) => {
            let next = format!("\n{}", o.next);
            field.insert_str(&next);
        }
        None => field.insert('\n'),
    }
}

fn opening(line: &str) -> Option<Opening<'_>> {
    let blank = |s: &str| s.len() - s.trim_start_matches([' ', '\t']).len();
    let mut at = blank(line);
    let mut quoted = false;
    while line[at..].starts_with('>') {
        quoted = true;
        at += 1;
        at += blank(&line[at..]);
    }
    let lead = &line[..at];
    if let Some((marker, next)) = marker(&line[at..]) {
        let mut end = at + marker;
        let mut next = format!("{lead}{next}");
        let task = ["[ ] ", "[x] ", "[X] "]
            .iter()
            .any(|t| line[end..].starts_with(t));
        if task {
            end += 4;
            next.push_str("[ ] ");
        }
        return Some(Opening {
            written: &line[..end],
            next,
        });
    }
    quoted.then(|| Opening {
        written: lead,
        next: match lead.ends_with(' ') {
            true => lead.to_string(),
            false => format!("{lead} "),
        },
    })
}

/// How long a list marker with its spaces is, and the one after it.
fn marker(text: &str) -> Option<(usize, String)> {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let sign = text[digits..].chars().next()?;
    let listed = match digits {
        0 => matches!(sign, '-' | '*' | '+'),
        1..=9 => matches!(sign, '.' | ')'),
        _ => false,
    };
    if !listed {
        return None;
    }
    let body = &text[digits + 1..];
    let spaces = body.len() - body.trim_start_matches(' ').len();
    if spaces == 0 {
        return None;
    }
    let number = match digits {
        0 => String::new(),
        _ => (text[..digits].parse::<u64>().ok()? + 1).to_string(),
    };
    Some((
        digits + 1 + spaces,
        format!("{number}{sign}{}", " ".repeat(spaces)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> String {
        let (before, after) = text.split_once('|').expect("a caret");
        let mut field = Field::from(before);
        after.chars().for_each(|c| field.insert(c));
        after.chars().for_each(|_| field.step(false, &[]));
        new_line(&mut field);
        field.marked('|')
    }

    #[test]
    fn a_list_or_a_quote_goes_on_until_an_empty_item() {
        for (text, want) in [
            ("- one|", "- one\n- |"),
            ("  * one|", "  * one\n  * |"),
            ("1. one|", "1. one\n2. |"),
            ("9) one|", "9) one\n10) |"),
            ("- [x] one|", "- [x] one\n- [ ] |"),
            ("> said|", "> said\n> |"),
            ("> - said|", "> - said\n> - |"),
            ("- one two| three", "- one two\n- | three"),
            ("- one\n- |", "- one\n|"),
            ("1. one\n2. |", "1. one\n|"),
            ("- [ ] |", "|"),
            ("words|", "words\n|"),
            ("-dash|", "-dash\n|"),
            ("2025|", "2025\n|"),
            ("1.5 is a number|", "1.5 is a number\n|"),
            ("|- one", "\n|- one"),
            ("```\n- one|", "```\n- one\n|"),
            ("→ é|", "→ é\n|"),
        ] {
            assert_eq!(typed(text), want, "{text:?}");
        }
    }
}
