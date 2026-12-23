use super::encoding;
use super::load::SLICE;
use super::readings;
use super::wire::size;
use super::zip::Held;
use crate::syntax::{self, Fold, Lang, Scanner};
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

/// Past this much a file is better read where it is, or brought here whole.
const MOST: u64 = SLICE * 16;
const NUDGE: usize = 8;
/// A first line longer than this is JSON nobody laid out.
const MINIFIED: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Markdown,
    Json,
    Table(char),
}

impl Reading {
    fn of(path: &str, first: &str) -> Option<Self> {
        let ext = path.rsplit_once('.').map(|(_, ext)| ext.to_lowercase())?;
        match ext.as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "json" | "jsonc" | "json5" | "geojson" | "webmanifest" => Some(Self::Json),
            _ => readings::delimiter(path, first).map(Self::Table),
        }
    }

    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Markdown => ("rendered", "source"),
            Self::Json => ("laid out", "source"),
            Self::Table(_) => ("table", "source"),
        }
    }
}

#[derive(Default)]
struct Body {
    lines: Vec<String>,
    spans: Vec<Vec<syntax::Span>>,
    /// Lines that were drawn elsewhere, in place of `spans`.
    drawn: Vec<Line<'static>>,
    numbered: bool,
    heading: bool,
}

impl Body {
    fn code(text: &str, lang: Option<&'static Lang>, numbered: bool) -> Self {
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let spans = match lang.map(Scanner::new) {
            Some(mut scanner) => lines.iter().map(|line| scanner.line(line)).collect(),
            None => Vec::new(),
        };
        Self {
            lines,
            spans,
            numbered,
            ..Self::default()
        }
    }
}

pub struct TextView {
    pub path: String,
    bytes: Vec<u8>,
    total: u64,
    encoding: Option<&'static str>,
    reading: Option<Reading>,
    read: bool,
    body: Body,
    /// The width and theme markdown was laid out for.
    laid_for: Option<(usize, Theme)>,
    text: String,
    waiting: bool,
    wrap: bool,
    skip: usize,
    top: usize,
    sub: usize,
    jump: Option<usize>,
    find: String,
    room: usize,
    width: usize,
}

impl TextView {
    /// Nothing where the bytes are not text.
    pub fn new(path: &str, bytes: Vec<u8>, total: u64, line: Option<u32>) -> Option<Self> {
        let (text, encoding) = encoding::read(&bytes)?;
        let first = text.lines().next().unwrap_or_default();
        let reading = Reading::of(path, first);
        let read = match reading {
            Some(Reading::Json) => first.len() > MINIFIED,
            Some(_) => line.is_none(),
            None => false,
        };
        let mut view = Self {
            path: path.to_owned(),
            bytes,
            total,
            encoding,
            reading,
            read,
            body: Body::default(),
            laid_for: None,
            text,
            waiting: false,
            wrap: true,
            skip: 0,
            top: 0,
            sub: 0,
            jump: line.map(|line| line as usize),
            find: String::new(),
            room: 1,
            width: 80,
        };
        view.build();
        Some(view)
    }

    pub fn archive(path: &str, held: &[Held], total: u64) -> Self {
        let lines: Vec<String> = held
            .iter()
            .map(|h| match h.name.ends_with('/') {
                true => format!("{:>9}  {}", "", h.name),
                false => format!("{:>9}  {}", size(h.bytes), h.name),
            })
            .collect();
        let text = lines.join("\n");
        let mut view = Self::new(path, Vec::new(), 0, None).expect("no bytes are text");
        view.total = total;
        view.reading = None;
        view.read = false;
        view.body = Body::code(&text, None, false);
        view.text = text;
        view.encoding = Some("archive");
        view
    }

    fn build(&mut self) {
        self.laid_for = None;
        self.body = match self.reading.filter(|_| self.read) {
            None => Body::code(&self.text, syntax::of_name(&self.path), true),
            Some(Reading::Json) => Body::code(&readings::json(&self.text), syntax::of_tag("json"), true),
            Some(Reading::Table(delimiter)) => {
                let rows = readings::csv(&self.text, delimiter);
                Body {
                    lines: readings::table(&rows),
                    heading: true,
                    ..Body::default()
                }
            }
            Some(Reading::Markdown) => Body::default(),
        };
    }

    /// Markdown is laid out for a width, so it waits to be told one.
    fn lay(&mut self, width: usize, t: &Theme) {
        if !self.read || self.reading != Some(Reading::Markdown) || self.laid_for == Some((width, *t)) {
            return;
        }
        let drawn = crate::convo::page(&self.text, width as u16, t);
        self.body = Body {
            lines: drawn.iter().map(ToString::to_string).collect(),
            drawn,
            ..Body::default()
        };
        self.laid_for = Some((width, *t));
    }

    pub fn append(&mut self, start: u64, bytes: &[u8], total: u64) {
        self.waiting = false;
        if start != self.bytes.len() as u64 {
            return;
        }
        // A file cut short since is all here.
        self.total = if bytes.is_empty() { start } else { total };
        self.bytes.extend(bytes);
        if let Some((text, encoding)) = encoding::read(&self.bytes) {
            self.text = text;
            self.encoding = encoding;
            self.build();
        }
    }

    pub fn failed(&mut self) {
        self.waiting = false;
        self.total = self.bytes.len() as u64;
    }

    /// Where to read on from, once the end of what is here is nearly on screen.
    pub fn wants(&mut self) -> Option<u64> {
        let here = self.bytes.len() as u64;
        let near = self.top + self.room * 3 >= self.body.lines.len() || self.jump.is_some();
        if self.waiting || here == 0 || here >= self.total || here >= MOST || !near {
            return None;
        }
        self.waiting = true;
        Some(here)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn said(&self) -> String {
        let here = self.bytes.len() as u64;
        let mut said = match here > 0 && here < self.total {
            true => format!("{} of {}", size(here), size(self.total)),
            false => size(self.total),
        };
        let lines = self.text.lines().count();
        said.push_str(&match lines {
            1 => " · 1 line".to_owned(),
            n => format!(" · {n} lines"),
        });
        if here >= MOST && here < self.total {
            said.push_str(" · d saves all of it");
        }
        if let Some(encoding) = self.encoding {
            said.push_str(&format!(" · {encoding}"));
        }
        if let Some(reading) = self.reading {
            let (shown, source) = reading.words();
            said.push_str(&format!(" · {}", if self.read { shown } else { source }));
        }
        said
    }

    pub fn has_reading(&self) -> bool {
        self.reading.is_some()
    }

    fn wraps(&self) -> bool {
        self.wrap && !(self.read && matches!(self.reading, Some(Reading::Table(_))))
    }

    fn gutter(&self) -> usize {
        match self.body.numbered {
            true => self.body.lines.len().max(1).to_string().len().max(3) + 2,
            false => 1,
        }
    }

    fn rows(&self, at: usize, t: &Theme) -> Vec<Vec<Span<'static>>> {
        let base = Style::default();
        let text = self.body.lines[at].as_str();
        let runs: Vec<Span<'_>> = match self.body.drawn.get(at) {
            Some(line) => line
                .spans
                .iter()
                .map(|s| Span::styled(s.content.as_ref(), line.style.patch(s.style)))
                .collect(),
            None => {
                let bold = self.body.heading && at == 0;
                let base = if bold {
                    base.add_modifier(Modifier::BOLD)
                } else {
                    base
                };
                let spans = self.body.spans.get(at).map(Vec::as_slice).unwrap_or_default();
                syntax::paint(text, spans, base, t)
            }
        };
        let hits = syntax::found(text, &self.find);
        let runs = syntax::over(runs, &hits, Style::default().bg(t.accent).fg(t.on_accent));
        let fold = if self.wraps() {
            Fold::Wrap
        } else {
            Fold::From(self.skip)
        };
        syntax::flow(&runs, self.width.saturating_sub(self.gutter()), fold)
    }

    fn height(&self, at: usize, t: &Theme) -> usize {
        match self.wraps() {
            true => self.rows(at, t).len(),
            false => 1,
        }
    }

    pub fn scroll(&mut self, by: isize, t: &Theme) {
        for _ in 0..by.unsigned_abs() {
            if by > 0 {
                if self.at_end(t) {
                    return;
                }
                self.sub += 1;
                if self.sub >= self.height(self.top, t) {
                    self.top += 1;
                    self.sub = 0;
                }
            } else if self.sub > 0 {
                self.sub -= 1;
            } else if self.top > 0 {
                self.top -= 1;
                self.sub = self.height(self.top, t) - 1;
            }
        }
    }

    fn at_end(&self, t: &Theme) -> bool {
        let mut left = 0;
        for at in self.top..self.body.lines.len() {
            left += self.height(at, t) - if at == self.top { self.sub } else { 0 };
            if left > self.room {
                return false;
            }
        }
        true
    }

    fn end(&mut self, t: &Theme) {
        self.top = self.body.lines.len();
        self.sub = 0;
        self.scroll(-(self.room as isize), t);
    }

    pub fn go(&mut self, line: usize) {
        self.jump = Some(line.max(1));
        if self.read && self.reading.is_some() {
            self.read = false;
            self.build();
        }
    }

    /// How many lines have `text`, the first of them from here on brought to the top.
    pub fn find(&mut self, text: &str) -> usize {
        self.find = text.to_lowercase();
        let count = (0..self.body.lines.len()).filter(|&at| self.hit(at)).count();
        if count > 0 && !self.hit(self.top) {
            self.next(true);
        }
        count
    }

    fn hit(&self, at: usize) -> bool {
        self.body
            .lines
            .get(at)
            .is_some_and(|line| !syntax::found(line, &self.find).is_empty())
    }

    pub fn next(&mut self, forward: bool) {
        let count = self.body.lines.len();
        let found = (1..=count)
            .map(|by| match forward {
                true => (self.top + by) % count,
                false => (self.top + count - by) % count,
            })
            .find(|&at| self.hit(at));
        if let Some(at) = found {
            self.top = at;
            self.sub = 0;
        }
    }

    pub fn key(&mut self, key: KeyEvent, t: &Theme) -> bool {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return false;
        }
        let page = self.room.saturating_sub(2).max(1) as isize;
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.scroll(1, t),
            KeyCode::Up | KeyCode::Char('k') => self.scroll(-1, t),
            KeyCode::PageDown | KeyCode::Char(' ') => self.scroll(page, t),
            KeyCode::PageUp => self.scroll(-page, t),
            KeyCode::Home | KeyCode::Char('g') => (self.top, self.sub) = (0, 0),
            KeyCode::End | KeyCode::Char('G') => self.end(t),
            KeyCode::Char('n') => self.next(true),
            KeyCode::Char('N') => self.next(false),
            KeyCode::Char('w') => {
                self.wrap = !self.wrap;
                (self.skip, self.sub) = (0, 0);
            }
            KeyCode::Right if !self.wraps() => self.skip += NUDGE,
            KeyCode::Left if !self.wraps() => self.skip = self.skip.saturating_sub(NUDGE),
            KeyCode::Char('t') if self.reading.is_some() => {
                self.read = !self.read;
                (self.top, self.sub, self.skip) = (0, 0, 0);
                self.build();
            }
            _ => return false,
        }
        true
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer, t: &Theme) {
        self.room = usize::from(area.height).max(1);
        self.width = area.width.into();
        self.lay(self.width.saturating_sub(2), t);
        // A line not here yet is waited for while there is more to come.
        if let Some(line) = self.jump {
            let whole = self.bytes.len() as u64 >= self.total.min(MOST);
            if line <= self.body.lines.len() || whole {
                self.top = line.saturating_sub(1 + self.room / 3);
                self.sub = 0;
                self.jump = None;
                self.find.clear();
            }
        }
        if self.top >= self.body.lines.len() {
            self.end(t);
        }
        if self.body.lines.is_empty() {
            buf.set_line(
                area.x,
                area.y,
                &Line::styled("   empty", Style::default().fg(t.mute)),
                area.width,
            );
            return;
        }
        let digits = self.gutter().saturating_sub(2);
        let mut y = area.y;
        let mut skip = self.sub;
        for at in self.top..self.body.lines.len() {
            for (n, row) in self
                .rows(at, t)
                .into_iter()
                .enumerate()
                .skip(std::mem::take(&mut skip))
            {
                if y >= area.bottom() {
                    return;
                }
                let gutter = match (self.body.numbered, n) {
                    (true, 0) => format!("{:>digits$}  ", at + 1),
                    (true, _) => " ".repeat(digits + 2),
                    (false, _) => " ".into(),
                };
                let mut spans = vec![Span::styled(gutter, Style::default().fg(t.mute))];
                spans.extend(row);
                buf.set_line(area.x, y, &Line::from(spans), area.width);
                y += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::PHOSPHOR;

    const AREA: Rect = Rect::new(0, 0, 20, 4);

    fn draw(view: &mut TextView) -> Vec<String> {
        let mut buf = Buffer::empty(AREA);
        view.render(AREA, &mut buf, &PHOSPHOR);
        (0..AREA.height)
            .map(|y| {
                (0..AREA.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    fn open(path: &str, text: &str, line: Option<u32>) -> TextView {
        let mut view = TextView::new(path, text.into(), text.len() as u64, line).unwrap();
        draw(&mut view);
        view
    }

    fn press(view: &mut TextView, keys: &str) -> Vec<String> {
        for c in keys.chars() {
            assert!(view.key(KeyEvent::from(KeyCode::Char(c)), &PHOSPHOR), "{c}");
        }
        draw(view)
    }

    fn numbered(count: usize) -> String {
        (1..=count).map(|n| format!("line {n}\n")).collect()
    }

    #[test]
    fn a_long_line_wraps_under_itself_and_scrolls_a_row_at_a_time() {
        let mut view = open("a.txt", &format!("{}\nb\nc\nd\ne\n", "x".repeat(20)), None);
        assert_eq!(
            draw(&mut view),
            ["  1  xxxxxxxxxxxxxxx", "     xxxxx", "  2  b", "  3  c"]
        );
        assert_eq!(press(&mut view, "j")[0], "     xxxxx");
        assert_eq!(press(&mut view, "k")[0], "  1  xxxxxxxxxxxxxxx");
        assert_eq!(press(&mut view, "w")[1], "  2  b");
        assert_eq!(press(&mut view, "G"), ["  2  b", "  3  c", "  4  d", "  5  e"]);
        assert_eq!(press(&mut view, "j")[3], "  5  e");
    }

    #[test]
    fn a_line_is_jumped_to_and_a_word_is_found_round_the_end() {
        let mut view = open("a.txt", &numbered(50), Some(30));
        assert_eq!(draw(&mut view)[1], " 30  line 30");
        assert_eq!(view.find("LINE 4"), 11);
        assert_eq!(draw(&mut view)[0], " 40  line 40");
        assert_eq!(press(&mut view, "NN")[0].trim_end(), " 49  line 49");
        assert_eq!(press(&mut view, "n")[0], "  4  line 4");
        view.go(2);
        assert_eq!(draw(&mut view)[1], "  2  line 2");
    }

    #[test]
    fn a_file_is_read_on_as_its_end_comes_near() {
        let text = numbered(10);
        let mut view = TextView::new("a.txt", text.clone().into(), 200, None).unwrap();
        draw(&mut view);
        assert_eq!(view.wants(), Some(text.len() as u64));
        assert_eq!(view.wants(), None);
        view.append(text.len() as u64, b"more\n", text.len() as u64 + 5);
        assert_eq!(view.wants(), None);
        assert_eq!(press(&mut view, "G")[3], " 11  more");
    }

    #[test]
    fn what_can_be_read_another_way_says_so_and_goes_back_to_its_source() {
        let table: &[(&str, &str, &str, &str)] = &[
            ("a.csv", "n,v\nlong,1\n", " n    │ v", "  1  n,v"),
            ("a.md", "# Title\n", "Title", "  1  # Title"),
        ];
        for (path, text, read, source) in table {
            let mut view = open(path, text, None);
            assert!(draw(&mut view)[0].contains(read), "{:?}", draw(&mut view));
            assert_eq!(press(&mut view, "t")[0], *source);
        }
        let minified = format!("{{\"a\":\"{}\"}}", "x".repeat(300));
        assert_eq!(draw(&mut open("a.json", &minified, None))[0], "  1  {");
        assert_eq!(draw(&mut open("a.json", "{\"a\":1}", None))[0], "  1  {\"a\":1}");
    }
}
