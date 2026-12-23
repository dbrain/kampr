//! What a file says rather than how it is written: JSON laid out, a CSV as its table.

use ratatui::text::Span;

const INDENT: &str = "  ";
/// Indenting every level of a deliberately deep document would make this quadratic in its size.
const DEEPEST: usize = 32;
const STRUCTURE: &str = "{}[],:\"/";
const WIDEST: usize = 40;

/// Laid out token by token rather than parsed, so a document cut off by a slice comes out as far as
/// it goes.
pub fn json(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let (mut depth, mut at) = (0usize, 0);
    let (mut owed, mut opened, mut gap, mut spaced) = (false, false, false, false);
    while let Some(c) = text[at..].chars().next() {
        if c.is_whitespace() {
            gap = true;
            at += c.len_utf8();
            continue;
        }
        let rest = &text[at..];
        let closer = matches!(c, '}' | ']');
        if closer {
            depth = depth.saturating_sub(1);
            if !opened && !out.is_empty() {
                line(&mut out, depth);
            }
        } else if owed {
            line(&mut out, depth);
        } else if gap && spaced && (!STRUCTURE.contains(c) || c == '"' || rest.starts_with("/*")) {
            out.push(' ');
        }
        (owed, opened, gap, spaced) = (false, false, false, false);
        let taken = match c {
            '}' | ']' => 1,
            '{' | '[' => {
                depth += 1;
                (owed, opened) = (true, true);
                1
            }
            ',' => {
                owed = true;
                1
            }
            ':' => 1,
            '"' => {
                spaced = true;
                string(rest)
            }
            _ if rest.starts_with("//") => {
                owed = true;
                rest.find('\n').unwrap_or(rest.len())
            }
            _ if rest.starts_with("/*") => {
                spaced = true;
                rest[2..].find("*/").map_or(rest.len(), |end| end + 4)
            }
            _ => {
                spaced = true;
                rest.char_indices()
                    .skip(1)
                    .find(|(_, c)| c.is_whitespace() || STRUCTURE.contains(*c))
                    .map_or(rest.len(), |(end, _)| end)
            }
        };
        out.push_str(&rest[..taken]);
        if c == ':' {
            out.push(' ');
        }
        at += taken;
    }
    out
}

fn line(out: &mut String, depth: usize) {
    out.push('\n');
    out.push_str(&INDENT.repeat(depth.min(DEEPEST)));
}

fn string(rest: &str) -> usize {
    let mut escaped = false;
    for (at, c) in rest.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return at + 1,
            _ => {}
        }
    }
    rest.len()
}

/// `;` where a header uses more of it: some locales write it in a file still named `.csv`.
pub fn delimiter(name: &str, header: &str) -> Option<char> {
    match name.rsplit_once('.')?.1.to_lowercase().as_str() {
        "tsv" | "tab" => Some('\t'),
        "csv" => {
            let bare: String = header.split('"').step_by(2).collect();
            let count = |mark| bare.matches(mark).count();
            Some(if count(';') > count(',') { ';' } else { ',' })
        }
        _ => None,
    }
}

pub fn csv(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut fields: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            c if quoted => field.push(c),
            '"' if field.is_empty() => quoted = true,
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' if fields.is_empty() && field.is_empty() => {}
            '\n' => {
                fields.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut fields));
            }
            c if c == delimiter => fields.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    if !fields.is_empty() || !field.is_empty() {
        fields.push(field);
        rows.push(fields);
    }
    rows
}

/// Each row as one line, its columns under one another.
pub fn table(rows: &[Vec<String>]) -> Vec<String> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let cell = |row: &[String], at: usize| -> String {
        let said = row
            .get(at)
            .map(|s| s.replace(['\n', '\t'], " "))
            .unwrap_or_default();
        crate::sidebar::elide(&said, WIDEST)
    };
    let widths: Vec<usize> = (0..columns)
        .map(|at| {
            let cells = rows.iter().map(|row| Span::raw(cell(row, at)).width());
            cells.max().unwrap_or(0)
        })
        .collect();
    rows.iter()
        .map(|row| {
            let cells = widths.iter().enumerate().map(|(at, width)| {
                let said = cell(row, at);
                let pad = width - Span::raw(said.as_str()).width();
                format!("{said}{}", " ".repeat(pad))
            });
            cells.collect::<Vec<_>>().join(" │ ").trim_end().to_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_laid_out_as_far_as_it_goes() {
        let table = [
            (
                r#"{"a":[1,2],"b":{}}"#,
                "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {}\n}",
            ),
            (r#"{"a}":"x\",","#, "{\n  \"a}\": \"x\\\",\","),
            ("[tru", "[\n  tru"),
            ("{}\n{}", "{}{}"),
        ];
        for (text, laid) in table {
            assert_eq!(json(text), laid, "{text}");
        }
    }

    #[test]
    fn a_csv_is_read_with_its_quotes_and_its_own_separator() {
        assert_eq!(delimiter("a.csv", "a;b;\"c,d,e\""), Some(';'));
        assert_eq!(delimiter("a.CSV", "a,b"), Some(','));
        assert_eq!(delimiter("a.tsv", "a"), Some('\t'));
        assert_eq!(delimiter("a.txt", "a,b"), None);
        assert_eq!(
            csv("a,\"b\"\"c\nd\"\r\n\r\n1,", ','),
            [vec!["a", "b\"c\nd"], vec!["1", ""]]
        );
        assert_eq!(
            table(&csv("name,n\nlonger,10\n", ',')),
            ["name   │ n", "longer │ 10"]
        );
    }
}
