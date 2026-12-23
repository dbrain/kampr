//! Styled words, and the rows they wrap onto with what each of them opens.

use super::Spot;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

/// A run of text in one style. A `\n` in it ends the row.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ink {
    pub text: String,
    pub style: Style,
    pub spot: Option<Spot>,
}

impl Ink {
    pub fn new(text: impl Into<String>, style: Style) -> Self {
        Self {
            text: text.into(),
            style,
            spot: None,
        }
    }
}

/// The columns of a row that open something.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Mark {
    pub from: u16,
    pub to: u16,
    pub spot: Spot,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Row {
    pub spans: Vec<Span<'static>>,
    pub marks: Vec<Mark>,
    pub width: usize,
}

pub(super) fn cols(text: &str) -> usize {
    Span::raw(text).width()
}

impl Row {
    pub fn starting(prefix: &str, style: Style) -> Self {
        let mut row = Self::default();
        row.push(prefix, style, None);
        row
    }

    pub fn push(&mut self, text: &str, style: Style, spot: Option<&Spot>) {
        if text.is_empty() {
            return;
        }
        let from = self.width as u16;
        self.width += cols(text);
        let to = self.width as u16;
        match self.spans.last_mut().filter(|s| s.style == style) {
            Some(last) => last.content.to_mut().push_str(text),
            None => self.spans.push(Span::styled(text.to_string(), style)),
        }
        let Some(spot) = spot else { return };
        match self.marks.last_mut().filter(|m| m.to == from && m.spot == *spot) {
            Some(last) => last.to = to,
            None => self.marks.push(Mark {
                from,
                to,
                spot: spot.clone(),
            }),
        }
    }

    pub fn append(&mut self, other: Row) {
        let by = self.width as u16;
        self.width += other.width;
        self.spans.extend(other.spans);
        self.marks.extend(other.marks.into_iter().map(|m| Mark {
            from: m.from + by,
            to: m.to + by,
            ..m
        }));
    }

    pub fn line(self) -> (Line<'static>, Vec<Mark>) {
        (Line::from(self.spans), self.marks)
    }
}

/// The characters of one word, which may change style part way: `**bold**,` is one word.
type Word<'a> = Vec<(&'a str, &'a Ink)>;

enum Token<'a> {
    Word(Word<'a>),
    Space(&'a Ink),
    Break,
}

fn tokens(inks: &[Ink]) -> Vec<Token<'_>> {
    let mut out: Vec<Token<'_>> = Vec::new();
    for ink in inks {
        let mut rest = ink.text.as_str();
        while let Some(first) = rest.chars().next() {
            let blank = first.is_whitespace();
            let end = rest
                .find(|c: char| c.is_whitespace() != blank)
                .unwrap_or(rest.len());
            let (piece, after) = rest.split_at(end);
            rest = after;
            match (blank, out.last_mut()) {
                (true, _) if piece.contains('\n') => {
                    out.extend(piece.matches('\n').map(|_| Token::Break));
                }
                (true, Some(Token::Word(_))) => out.push(Token::Space(ink)),
                (true, _) => {}
                (false, Some(Token::Word(word))) => word.push((piece, ink)),
                (false, _) => out.push(Token::Word(vec![(piece, ink)])),
            }
        }
    }
    out
}

/// Wrapped at words, and inside one only where it is longer than a whole row.
pub(super) fn wrap(inks: &[Ink], width: usize) -> Vec<Row> {
    let width = width.max(1);
    let mut rows = vec![Row::default()];
    let mut gap: Option<&Ink> = None;
    for token in tokens(inks) {
        match token {
            Token::Space(ink) => gap = Some(ink),
            Token::Break => {
                gap = None;
                rows.push(Row::default());
            }
            Token::Word(word) => {
                let size: usize = word.iter().map(|(text, _)| cols(text)).sum();
                let lead = usize::from(gap.is_some());
                let row = rows.last_mut().expect("there is always a row");
                if row.width > 0 && row.width + lead + size > width {
                    rows.push(Row::default());
                } else if let Some(ink) = gap.filter(|_| row.width > 0) {
                    row.push(" ", ink.style, ink.spot.as_ref());
                }
                gap = None;
                for (text, ink) in word {
                    for c in text.split_inclusive(|_: char| true) {
                        if rows
                            .last()
                            .is_some_and(|r| r.width > 0 && r.width + cols(c) > width)
                        {
                            rows.push(Row::default());
                        }
                        let row = rows.last_mut().expect("there is always a row");
                        row.push(c, ink.style, ink.spot.as_ref());
                    }
                }
            }
        }
    }
    while rows.len() > 1 && rows.last().is_some_and(|r| r.width == 0) {
        rows.pop();
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Modifier;

    fn text(row: &Row) -> String {
        row.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn a_word_that_changes_style_stays_one_word() {
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let inks = [
            Ink::new("the ", Style::default()),
            Ink::new("bold", bold),
            Ink::new(", and on", Style::default()),
        ];
        let rows: Vec<String> = wrap(&inks, 10).iter().map(text).collect();
        assert_eq!(rows, ["the bold,", "and on"]);
    }

    #[test]
    fn a_word_longer_than_a_row_is_cut_and_a_break_is_kept() {
        let inks = [Ink::new("abcdefgh\n漢字漢 x", Style::default())];
        let rows: Vec<String> = wrap(&inks, 5).iter().map(text).collect();
        assert_eq!(rows, ["abcde", "fgh", "漢字", "漢 x"]);
    }

    #[test]
    fn a_link_wrapped_onto_two_rows_opens_from_both() {
        let spot = Spot::Url("https://a.dev".into());
        let mut link = Ink::new("two words", Style::default());
        link.spot = Some(spot.clone());
        let rows = wrap(&[Ink::new("a ", Style::default()), link], 6);
        assert_eq!(
            rows[0].marks,
            [Mark {
                from: 2,
                to: 5,
                spot: spot.clone()
            }]
        );
        assert_eq!(rows[1].marks, [Mark { from: 0, to: 5, spot }]);
    }
}
