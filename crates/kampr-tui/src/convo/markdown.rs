//! Markdown. The node passes it through verbatim so that the client can render it — which is the
//! whole reason a table is still a table by the time it gets here.

use super::ink::{Ink, Row, cols, wrap};
use super::links::{Target, as_path, found, written};
use super::table::{Grid, table};
use super::{Laying, Piece, Spot, lay_code};
use crate::theme::Theme;
use pulldown_cmark::{CodeBlockKind, Event as Md, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;

struct Doc<'a> {
    at: &'a Laying<'a>,
    out: Vec<Piece>,
    inline: Vec<Ink>,
    bold: usize,
    italic: usize,
    strike: usize,
    heading: Option<HeadingLevel>,
    /// The links being written, and what each opens where this client opens it.
    links: Vec<Option<Spot>>,
    marker: Option<String>,
    lists: Vec<Option<u64>>,
    /// The columns each open list item stands its text at.
    items: Vec<usize>,
    quote: usize,
    fence: Option<(Option<String>, String)>,
    grid: Option<Grid>,
    /// Whether a hand typed it, whose line ends are meant.
    typed: bool,
}

impl Doc<'_> {
    fn style(&self) -> Style {
        let t = self.at.theme;
        let mut style = Style::default().fg(t.text);
        match self.heading {
            Some(HeadingLevel::H1) => {
                style = style
                    .fg(t.accent_hi)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
            }
            Some(HeadingLevel::H2) => style = style.fg(t.accent_hi).add_modifier(Modifier::BOLD),
            Some(_) => style = style.add_modifier(Modifier::BOLD),
            None => {}
        }
        if self.bold > 0 {
            style = style.add_modifier(Modifier::BOLD);
        }
        if self.italic > 0 {
            style = style.add_modifier(Modifier::ITALIC);
        }
        if self.strike > 0 {
            style = style.add_modifier(Modifier::CROSSED_OUT);
        }
        if !self.links.is_empty() {
            style = style.fg(t.accent).add_modifier(Modifier::UNDERLINED);
        }
        style
    }

    fn write(&mut self, text: &str) {
        if let Some((_, body)) = self.fence.as_mut() {
            body.push_str(text);
            return;
        }
        let style = self.style();
        if let Some(spot) = self.links.last().cloned() {
            self.push(text, style, spot);
            return;
        }
        let mut from = 0;
        for (at, target) in found(text) {
            let Some(spot) = self.spot(target) else { continue };
            self.push(&text[from..at.start], style, None);
            let link = style.fg(self.at.theme.accent).add_modifier(Modifier::UNDERLINED);
            self.push(&text[at.clone()], link, Some(spot));
            from = at.end;
        }
        self.push(&text[from..], style, None);
    }

    fn code(&mut self, text: &str) {
        let t = self.at.theme;
        let style = Style::default().fg(t.accent).bg(t.surface);
        let spot = match (self.links.last(), found(text).into_iter().next()) {
            (Some(link), _) => link.clone(),
            (None, Some((_, url @ Target::Url(_)))) => self.spot(url),
            _ => as_path(text, false).and_then(|path| self.spot(Target::Path(path))),
        };
        self.push(text, style, spot);
    }

    fn push(&mut self, text: &str, style: Style, spot: Option<Spot>) {
        if text.is_empty() {
            return;
        }
        let ink = Ink {
            text: text.chars().filter(|c| *c == '\n' || !c.is_control()).collect(),
            style,
            spot,
        };
        match self.grid.as_mut() {
            Some(grid) => grid.cell.push(ink),
            None => self.inline.push(ink),
        }
    }

    /// The node refuses a device that may not write a file by its path.
    fn spot(&self, target: Target) -> Option<Spot> {
        match target {
            Target::Url(url) => Some(Spot::Url(url)),
            Target::Path(path) => self.at.writes.then_some(Spot::Path(path)),
        }
    }

    fn flush(&mut self) {
        if self.inline.is_empty() {
            return;
        }
        let inks = std::mem::take(&mut self.inline);
        let quiet = Style::default().fg(self.at.theme.mute);
        let bars = format!("  {}", "│ ".repeat(self.quote));
        let inner: usize = self.items.iter().sum();
        let marker = self.marker.take();
        let own = marker.as_ref().and(self.items.last()).copied().unwrap_or(0);
        let first = format!("{bars}{}", " ".repeat(inner - own));
        let rest = format!("{bars}{}", " ".repeat(inner));
        let room = (self.at.width as usize).saturating_sub(cols(&rest)).max(8);
        for (i, row) in wrap(&inks, room).into_iter().enumerate() {
            let mut line = match (i, &marker) {
                (0, Some(marker)) => {
                    let mut line = Row::starting(&first, quiet);
                    line.push(marker, Style::default().fg(self.at.theme.dim), None);
                    line
                }
                _ => Row::starting(&rest, quiet),
            };
            line.append(row);
            self.out.push(Piece::row(line));
        }
    }

    /// Paragraphs stand apart; what is inside a list or a quote does not.
    fn apart(&mut self) {
        self.flush();
        if self.lists.is_empty() && self.quote == 0 && !self.out.is_empty() {
            self.out.push(Piece::blank());
        }
    }
}

/// A document on its own, with nothing to press in it.
pub fn page(text: &str, width: u16, theme: &Theme) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    Laying::bare(width, theme, |at| markdown(text, false, at, &mut out));
    out.into_iter()
        .filter_map(|piece| match piece {
            Piece::Line(line) | Piece::Marked { line, .. } | Piece::Image { marker: line, .. } => Some(line),
            Piece::Working { .. } => None,
        })
        .collect()
}

/// `typed` is a person's own words, whose line ends are kept.
pub(super) fn markdown(text: &str, typed: bool, at: &Laying<'_>, out: &mut Vec<Piece>) {
    let mut doc = Doc {
        at,
        out: Vec::new(),
        inline: Vec::new(),
        bold: 0,
        italic: 0,
        strike: 0,
        heading: None,
        links: Vec::new(),
        marker: None,
        lists: Vec::new(),
        items: Vec::new(),
        quote: 0,
        fence: None,
        grid: None,
        typed,
    };
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(text, options) {
        step(&mut doc, event);
    }
    doc.flush();
    out.append(&mut doc.out);
}

fn step(doc: &mut Doc<'_>, event: Md<'_>) {
    match event {
        Md::Start(tag) => start(doc, tag),
        Md::End(tag) => end(doc, tag),
        Md::Text(text) => doc.write(&text),
        Md::Html(text) | Md::InlineHtml(text)
            if text.trim_start().to_ascii_lowercase().starts_with("<br") =>
        {
            doc.write("\n");
        }
        Md::Html(text) | Md::InlineHtml(text) => doc.write(&text),
        Md::Code(text) => doc.code(&text),
        Md::SoftBreak if doc.typed => doc.write("\n"),
        Md::SoftBreak => doc.write(" "),
        Md::HardBreak => doc.write("\n"),
        Md::TaskListMarker(done) => {
            doc.marker = Some(if done { "☑ " } else { "☐ " }.to_string());
        }
        Md::Rule => {
            doc.apart();
            let width = (doc.at.width as usize).saturating_sub(4);
            let row = Row::starting(
                &format!("  {}", "─".repeat(width)),
                Style::default().fg(doc.at.theme.line),
            );
            doc.out.push(Piece::row(row));
        }
        _ => {}
    }
}

fn start(doc: &mut Doc<'_>, tag: Tag<'_>) {
    match tag {
        Tag::Paragraph | Tag::HtmlBlock => {
            if doc.marker.is_none() {
                doc.apart();
            }
        }
        Tag::Heading { level, .. } => {
            doc.apart();
            doc.heading = Some(level);
        }
        Tag::BlockQuote(_) => {
            doc.apart();
            doc.quote += 1;
        }
        Tag::List(first) => {
            doc.apart();
            doc.lists.push(first);
        }
        Tag::Item => {
            doc.flush();
            let marker = match doc.lists.last_mut() {
                Some(Some(n)) => {
                    let marker = format!("{n}. ");
                    *n += 1;
                    marker
                }
                _ => "• ".to_string(),
            };
            doc.items.push(cols(&marker));
            doc.marker = Some(marker);
        }
        Tag::CodeBlock(kind) => {
            doc.apart();
            let lang = match kind {
                CodeBlockKind::Fenced(name) if !name.is_empty() => Some(name.to_string()),
                _ => None,
            };
            doc.fence = Some((lang, String::new()));
        }
        Tag::Emphasis => doc.italic += 1,
        Tag::Strong => doc.bold += 1,
        Tag::Strikethrough => doc.strike += 1,
        Tag::Link { dest_url, .. } => {
            let spot = written(&dest_url).and_then(|target| doc.spot(target));
            doc.links.push(spot);
        }
        Tag::Image { dest_url, .. } => {
            let spot = written(&dest_url).and_then(|target| doc.spot(target));
            doc.links.push(spot);
            doc.write("[image: ");
        }
        Tag::Table(aligns) => {
            doc.apart();
            doc.grid = Some(Grid::new(aligns));
        }
        _ => {}
    }
}

fn end(doc: &mut Doc<'_>, tag: TagEnd) {
    match tag {
        TagEnd::Paragraph | TagEnd::HtmlBlock => doc.flush(),
        TagEnd::Heading(_) => {
            doc.flush();
            doc.heading = None;
        }
        TagEnd::BlockQuote(_) => {
            doc.flush();
            doc.quote = doc.quote.saturating_sub(1);
        }
        TagEnd::List(_) => {
            doc.lists.pop();
        }
        TagEnd::Item => {
            doc.flush();
            // An item with nothing in it is still an item.
            if let Some(marker) = doc.marker.take() {
                let inner: usize = doc.items.iter().rev().skip(1).sum();
                let lead = format!("  {}{}{marker}", "│ ".repeat(doc.quote), " ".repeat(inner));
                doc.out.push(Piece::row(Row::starting(
                    &lead,
                    Style::default().fg(doc.at.theme.dim),
                )));
            }
            doc.items.pop();
        }
        TagEnd::CodeBlock => {
            if let Some((lang, body)) = doc.fence.take() {
                lay_code(lang.as_deref(), &body, doc.at, &mut doc.out);
            }
        }
        TagEnd::Emphasis => doc.italic = doc.italic.saturating_sub(1),
        TagEnd::Strong => doc.bold = doc.bold.saturating_sub(1),
        TagEnd::Strikethrough => doc.strike = doc.strike.saturating_sub(1),
        TagEnd::Link => {
            doc.links.pop();
        }
        TagEnd::Image => {
            doc.write("]");
            doc.links.pop();
        }
        TagEnd::TableCell => {
            if let Some(grid) = doc.grid.as_mut() {
                grid.end_cell();
            }
        }
        TagEnd::TableHead | TagEnd::TableRow => {
            if let Some(grid) = doc.grid.as_mut() {
                grid.end_row(matches!(tag, TagEnd::TableHead));
            }
        }
        TagEnd::Table => {
            if let Some(grid) = doc.grid.take() {
                table(grid, doc.at, &mut doc.out);
            }
        }
        _ => {}
    }
}
