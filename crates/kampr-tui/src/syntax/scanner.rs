use super::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Keyword,
    Text,
    Number,
    Comment,
    Punct,
    Call,
    Meta,
}

/// Byte offsets into the line it was scanned from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub token: Token,
}

/// Reads one line after another, remembering the comment or string a line left open.
#[derive(Debug, Clone)]
pub struct Scanner {
    lang: &'static Lang,
    open: Option<(&'static str, Token)>,
}

impl Scanner {
    pub fn new(lang: &'static Lang) -> Self {
        Self { lang, open: None }
    }

    pub fn line(&mut self, line: &str) -> Vec<Span> {
        let mut out = Vec::new();
        let mut at = 0;
        if let Some((close, token)) = self.open {
            at = self.until(line, 0, close, token);
            push(&mut out, 0, at, token);
        }
        while at < line.len() {
            let (end, token) = self.next(line, at);
            push(&mut out, at, end, token);
            at = end;
        }
        out
    }

    fn until(&mut self, line: &str, from: usize, close: &'static str, token: Token) -> usize {
        match closing(line, from, close, token == Token::Text) {
            Some(end) => {
                self.open = None;
                end
            }
            None => {
                self.open = Some((close, token));
                line.len()
            }
        }
    }

    fn next(&mut self, line: &str, at: usize) -> (usize, Token) {
        let lang = self.lang;
        let rest = &line[at..];
        let c = rest.chars().next().unwrap_or(' ');
        let before = line[..at].chars().next_back();
        if lang.comment.iter().any(|mark| opens(rest, mark, before)) {
            return (line.len(), Token::Comment);
        }
        if let Some((open, close)) = lang.block
            && rest.starts_with(open)
        {
            return (
                self.until(line, at + open.len(), close, Token::Comment),
                Token::Comment,
            );
        }
        if let Some(mark) = lang.long.iter().find(|mark| rest.starts_with(**mark)) {
            return (self.until(line, at + mark.len(), mark, Token::Text), Token::Text);
        }
        if lang.quotes.contains(c) {
            return match quoted(line, at, c, lang.chars) {
                Some(end) => (end, Token::Text),
                None => (at + 1, Token::Punct),
            };
        }
        if lang.meta == Some(c) {
            let skip = 1 + usize::from(rest[1..].starts_with('['));
            return (run(line, at + skip, |c| word(c) || c == '!'), Token::Meta);
        }
        if c.is_ascii_digit() {
            return (run(line, at, |c| word(c) || c == '.'), Token::Number);
        }
        if word(c) {
            let end = run(line, at, word);
            return (end, self.named(&line[at..end], line[end..].trim_start()));
        }
        let end = at + c.len_utf8();
        (
            end,
            if c.is_whitespace() {
                Token::Plain
            } else {
                Token::Punct
            },
        )
    }

    fn named(&self, word: &str, after: &str) -> Token {
        if self
            .lang
            .keywords
            .iter()
            .any(|set| set.split_whitespace().any(|k| k == word))
        {
            Token::Keyword
        } else if self.lang.constants.split_whitespace().any(|k| k == word) {
            Token::Number
        } else if after.starts_with('(') {
            Token::Call
        } else {
            Token::Plain
        }
    }
}

fn push(out: &mut Vec<Span>, start: usize, end: usize, token: Token) {
    if token == Token::Plain || end <= start {
        return;
    }
    match out.last_mut() {
        Some(last) if last.end == start && last.token == token => last.end = end,
        _ => out.push(Span { start, end, token }),
    }
}

/// A `#` inside a word is part of it: `$#`, `a#b`, `${x#y}`.
fn opens(rest: &str, mark: &str, before: Option<char>) -> bool {
    rest.starts_with(mark) && (mark != "#" || before.is_none_or(|c| c.is_whitespace() || ";)]},".contains(c)))
}

fn closing(line: &str, from: usize, close: &str, escapes: bool) -> Option<usize> {
    let mut at = from;
    while at < line.len() {
        let rest = &line[at..];
        if rest.starts_with(close) {
            return Some(at + close.len());
        }
        let mut chars = rest.chars();
        let c = chars.next()?;
        at += c.len_utf8();
        if escapes && c == '\\' {
            at += chars.next().map_or(0, char::len_utf8);
        }
    }
    None
}

/// Where `chars` says `'` quotes one character, anything longer is a lifetime.
fn quoted(line: &str, at: usize, quote: char, chars: bool) -> Option<usize> {
    let end = closing(line, at + 1, quote.encode_utf8(&mut [0; 4]), true)?;
    let inner = &line[at + 1..end - 1];
    (quote != '\'' || !chars || inner.starts_with('\\') || inner.chars().count() == 1).then_some(end)
}

fn run(line: &str, from: usize, keep: impl Fn(char) -> bool) -> usize {
    line[from..]
        .find(|c| !keep(c))
        .map_or(line.len(), |length| from + length)
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::of_tag;
    use Token::*;

    type Marked<'a> = (Token, &'a str);

    fn scan(tag: &str, code: &str) -> Vec<Vec<(Token, String)>> {
        let mut scanner = Scanner::new(of_tag(tag).unwrap());
        code.lines()
            .map(|line| {
                let spans = scanner.line(line);
                spans
                    .iter()
                    .map(|s| (s.token, line[s.start..s.end].to_owned()))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn each_language_marks_its_own_words() {
        let table: &[(&str, &str, &[Marked])] = &[
            (
                "rust",
                "let grid = Grid::new(74); // fits",
                &[
                    (Keyword, "let"),
                    (Call, "new"),
                    (Number, "74"),
                    (Comment, "// fits"),
                ],
            ),
            ("rust", "#[derive(Debug)]", &[(Meta, "#[derive")]),
            ("rust", "fn a<'a>(x: &'a str, c: char) { 'x' }", &[(Text, "'x'")]),
            ("ruby", "@x = 1 # why", &[(Meta, "@x"), (Comment, "# why")]),
            ("php", "return $x;", &[(Keyword, "return"), (Meta, "$x")]),
            (
                "lua",
                "local x -- why",
                &[(Keyword, "local"), (Comment, "-- why")],
            ),
            ("dockerfile", "FROM debian", &[(Keyword, "FROM")]),
            ("bash", "echo $# a#b # why", &[(Comment, "# why")]),
            ("json", r#"{"a": true}"#, &[(Text, "\"a\""), (Number, "true")]),
            (
                "sql",
                "select 'it' from t",
                &[(Keyword, "select"), (Text, "'it'"), (Keyword, "from")],
            ),
            ("yaml", "name: it's fine", &[(Punct, "'")]),
            ("python", "x = \"été\"", &[(Text, "\"été\"")]),
        ];
        for (tag, code, wanted) in table {
            let got = scan(tag, code).remove(0);
            for (token, text) in *wanted {
                assert!(
                    got.contains(&(*token, (*text).to_owned())),
                    "{tag} {code}: {token:?} {text} in {got:?}"
                );
            }
        }
    }

    #[test]
    fn a_lifetime_never_swallows_the_line() {
        let got = scan("rust", "fn a<'a>(x: &'a str) {").remove(0);
        assert!(got.iter().all(|(token, _)| *token != Text), "{got:?}");
    }

    #[test]
    fn what_a_line_leaves_open_the_next_one_continues() {
        let table: &[(&str, &str, Token)] = &[
            ("rust", "/* one\nlet two\nthree */ let", Comment),
            ("python", "\"\"\"one\nimport two\nthree\"\"\" import", Text),
            ("js", "`one\nlet two\nthree` let", Text),
            ("html", "<!-- one\n<b>two\nthree --> \"let\"", Comment),
        ];
        for (tag, code, token) in table {
            let got = scan(tag, code);
            assert_eq!(got[1].len(), 1, "{tag}: {got:?}");
            assert_eq!(got[1][0].0, *token, "{tag}: {got:?}");
            assert!(got[2].len() > 1, "{tag}: {got:?}");
        }
    }
}
