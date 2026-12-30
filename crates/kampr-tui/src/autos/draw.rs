use super::editor::{Editor, Open, Slot};
use super::sheet::{self, Sheet};
use super::{Around, Autos, Stop, begins, words};
use crate::popup;
use crate::pulls::{clean, cut, heading, said};
use crate::sidebar::ago;
use crate::theme::Theme;
use kampr_client::{AutoDone, AutoList, AutoQueued, AutoRule, AutoStarter, AutoWaiting, AutoWould};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use std::ops::Range;

const INDENT: &str = "     ";
const LABEL: usize = 10;

/// The lines of a page, and which of them each thing the cursor stops on takes.
struct Page<'a> {
    lines: Vec<Line<'static>>,
    stops: Vec<Range<usize>>,
    at: usize,
    room: usize,
    /// Said at the foot as well where the top is out of sight.
    news: Option<String>,
    t: &'a Theme,
}

impl<'a> Page<'a> {
    fn new(at: usize, area: Rect, t: &'a Theme) -> Self {
        Self {
            lines: Vec::new(),
            stops: Vec::new(),
            at,
            room: popup::across(area),
            news: None,
            t,
        }
    }

    fn say(&mut self, text: &str, tone: Color) {
        self.lines.extend(said(&clean(text), tone, self.room));
    }

    fn tell(&mut self, text: &str, tone: Color) {
        self.say(text, tone);
        self.news = Some(clean(text));
    }

    fn head(&mut self, title: &str, count: usize) {
        self.lines.push(Line::default());
        self.lines.push(heading(title, count, None, false, self.t));
    }

    /// One that can be picked: a mark and a name, what stands beside it, and more under it.
    fn stop(&mut self, mark: (&str, Color), name: (&str, Color), beside: &str, under: &[(String, Color)]) {
        let t = self.t;
        let on = self.stops.len() == self.at;
        let ground = Style::default().bg(if on { t.accent_soft } else { t.bg });
        let from = self.lines.len();
        let room = self.room.saturating_sub(INDENT.len());
        let title = cut(&clean(name.0), room);
        let left = room.saturating_sub(Span::raw(title.as_str()).width() + 2);
        let mark = match mark.0 {
            "" => Span::raw(""),
            said => Span::styled(format!("{said} "), ground.fg(mark.1)),
        };
        self.lines.push(Line::from(vec![
            Span::styled(if on { " ▸ " } else { "   " }, ground.fg(t.accent_hi)),
            mark,
            Span::styled(title, ground.fg(name.1)),
            Span::styled(format!("  {}", cut(&clean(beside), left)), ground.fg(t.dim)),
        ]));
        for (text, tone) in under.iter().filter(|(text, _)| !text.trim().is_empty()) {
            let rows = crate::manage::wrap(&clean(text), room).into_iter();
            let style = Style::default().fg(*tone);
            self.lines
                .extend(rows.map(|row| Line::styled(format!("{INDENT}{row}"), style)));
        }
        self.stops.push(from..self.lines.len());
    }

    fn rule(&mut self, rule: &AutoRule, list: &AutoList, around: &Around) {
        let t = self.t;
        let (mark, tone) = match rule.enabled {
            true => (("☑", t.done), t.text),
            false => (("☐", t.mute), t.mute),
        };
        let under = [
            (words::summary(list, around, rule), t.dim),
            (words::terms(rule), t.mute),
        ];
        let off = if rule.enabled { "" } else { "off" };
        self.stop(mark, (&rule.name, tone), off, &under);
    }

    fn waiting(&mut self, one: &AutoWaiting, now: i64) {
        let t = self.t;
        let under = [
            (one.says.clone(), t.dim),
            (one.does.clone(), t.text),
            (format!("{} · {}", one.name, ago(one.at, now)), t.mute),
        ];
        self.stop(("●", t.blocked), (&one.title, t.accent), "", &under);
    }

    fn queued(&mut self, queued: &AutoQueued, now: i64) {
        let t = self.t;
        let one = &queued.one;
        let holds = words::holds(queued, now);
        let under = [
            (one.does.clone(), t.text),
            (
                format!("{holds} · {} · {}", one.name, ago(one.at, now)),
                t.working,
            ),
        ];
        self.stop(("◌", t.working), (&one.title, t.text), &one.says, &under);
    }

    fn starter(&mut self, starter: &AutoStarter, list: &AutoList, around: &Around) {
        let t = self.t;
        let under = [
            (words::summary(list, around, &starter.rule), t.dim),
            (words::terms(&starter.rule), t.mute),
        ];
        self.stop(("+", t.accent), (&starter.label, t.text), "", &under);
    }

    fn done(&mut self, one: &AutoDone, now: i64) {
        let t = self.t;
        let mark = match one.outcome.as_str() {
            "done" => ("✓", t.done),
            "failed" => ("✗", t.blocked),
            "unknown" => ("?", t.blocked),
            _ => ("·", t.mute),
        };
        let outcome = words::outcome(&one.outcome);
        let facts = [Some(outcome), one.why.clone(), Some(ago(one.at, now))];
        let facts: Vec<String> = facts.into_iter().flatten().filter(|f| !f.is_empty()).collect();
        self.stop(
            mark,
            (&one.name, t.text),
            &one.title,
            &[(facts.join(" · "), t.mute)],
        );
    }

    fn show(self, title: &str, keys: &str, area: Rect, buf: &mut Buffer) -> (Rect, Vec<Rect>) {
        let end = self.stops.get(self.at).map_or(0, |lines| lines.end - 1);
        let scrolled = popup::shown(0, end, area.height.saturating_sub(2).into()).start > 0;
        let keys = match self.news.filter(|_| scrolled) {
            Some(news) => format!(" {news} "),
            None => keys.to_string(),
        };
        let (page, top) = popup::page(title, &keys, self.lines, end, area, buf, self.t);
        (page, popup::blocks(page, top, self.stops))
    }
}

impl Autos {
    pub fn render(&self, around: &Around, area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
        let empty = AutoList::default();
        let list = self.list.as_ref().unwrap_or(&empty);
        match (&self.editor, &self.sheet) {
            (Some(editor), _) => editor.render(list, around, area, buf, t),
            (None, Some(sheet)) => sheet.render(list, around, area, buf, t),
            (None, None) => self.page(list, around, area, buf, t),
        }
    }

    fn page(
        &self,
        list: &AutoList,
        around: &Around,
        area: Rect,
        buf: &mut Buffer,
        t: &Theme,
    ) -> (Rect, Vec<Rect>) {
        let at = self.cursor(&self.stops(around));
        let mut page = Page::new(at, area, t);
        standing(&mut page, around, self.ask.trouble());
        if around.offered && !around.full {
            page.say(
                "This device only reads: a full one makes and changes them",
                t.mute,
            );
        }
        if self.list.is_none() {
            if self.ask.waiting() {
                page.say("asking…", t.mute);
            }
            return page.show("Automations", " r ask again · esc ", area, buf);
        }
        if list.paused {
            page.say("Paused: nothing runs but the built-in notifications", t.blocked);
        }
        if !list.waiting.is_empty() {
            page.head("Waiting for you", list.waiting.len());
        }
        list.waiting.iter().for_each(|one| page.waiting(one, around.now));
        if !list.queue.is_empty() {
            page.head("Coming up", list.queue.len());
        }
        list.queue.iter().for_each(|one| page.queued(one, around.now));
        let begins = begins(list, around);
        if !begins.is_empty() {
            page.head("Begin with one of these", begins.len());
        }
        begins.iter().for_each(|one| page.starter(one, list, around));
        page.head("Rules", list.rules.len());
        list.rules.iter().for_each(|rule| page.rule(rule, list, around));
        if !list.log.is_empty() {
            page.head("Lately", list.log.len());
        }
        list.log.iter().for_each(|one| page.done(one, around.now));
        let keys = self.page_keys(at, around);
        let drawn = page.show("Automations", &keys, area, buf);
        match &self.starting {
            Some(chooser) => chooser.render(area, buf, t),
            None => drawn,
        }
    }

    fn page_keys(&self, at: usize, around: &Around) -> String {
        let stops = self.stops(around);
        let stop = stops.get(at);
        let mut keys = Vec::new();
        match stop {
            Some(Stop::Done { .. }) => {
                let goes = self
                    .done(stop)
                    .is_some_and(|done| done.pane.is_some() || done.url.is_some());
                keys.extend(goes.then_some("↵ open"));
            }
            _ if !around.full => {}
            Some(Stop::Waiting(_)) => keys.extend(["↵ run", "x not now"]),
            Some(Stop::Queued(_)) => keys.extend(["↵ run now", "x drop it"]),
            Some(Stop::Starter(_)) => keys.push("↵ begin with it"),
            Some(Stop::Rule(_)) => {
                let Some(rule) = self.rule(stop) else {
                    return String::new();
                };
                keys.extend(["↵ edit", if rule.enabled { "space off" } else { "space on" }]);
                keys.extend(
                    (!rule.builtin).then_some(match self.sure.as_ref() == Some(&rule.id) {
                        true => "x again deletes it",
                        false => "x delete",
                    }),
                );
            }
            None => {}
        }
        if around.full {
            let paused = self.list.as_ref().is_some_and(|list| list.paused);
            keys.extend(["n new", if paused { "p go on" } else { "p pause all" }]);
        }
        keys.extend(["r ask again", "esc"]);
        format!(" {} ", keys.join(" · "))
    }
}

fn standing(page: &mut Page<'_>, around: &Around, trouble: Option<&str>) {
    let t = page.t;
    if !around.connected {
        page.say("not connected · it is asked for again once this is", t.blocked);
    } else if !around.offered {
        page.say("the node this is connected to keeps no automations", t.blocked);
    } else if let Some(why) = trouble {
        page.say(&format!("not answered · {why}"), t.blocked);
    }
    if let Some(note) = &around.note {
        page.tell(note, t.accent);
    }
}

impl Sheet {
    fn render(
        &self,
        list: &AutoList,
        around: &Around,
        area: Rect,
        buf: &mut Buffer,
        t: &Theme,
    ) -> (Rect, Vec<Rect>) {
        let stops = self.stops(list);
        let mut page = Page::new(self.at.min(stops.len().saturating_sub(1)), area, t);
        page.say(self.title(), t.text);
        standing(&mut page, around, self.ask.trouble());
        if self.about.is_none() && self.ask.waiting() {
            page.say("asking…", t.mute);
        }
        let rules = self.rules(list);
        if !rules.is_empty() {
            page.head("Rules it can start", rules.len());
        }
        rules.iter().for_each(|rule| page.rule(rule, list, around));
        if !rules.is_empty() {
            page.lines.push(Line::default());
        }
        for stop in &stops {
            let (name, note) = match stop {
                sheet::Stop::Rule(_) => continue,
                sheet::Stop::New => ("New rule about this", ""),
                sheet::Stop::Prompt { later: false } => ("Prompt an open agent about this now", ""),
                sheet::Stop::Prompt { later: true } => {
                    ("When it has new commits, prompt an agent", "just once")
                }
            };
            page.stop(("+", t.accent), (name, t.text), note, &[]);
        }
        let keys = match stops.get(page.at) {
            Some(sheet::Stop::Rule(_)) => " ↵ edit · g run now · r ask again · esc ",
            Some(_) => " ↵ choose · r ask again · esc ",
            None => " r ask again · esc ",
        };
        let drawn = page.show("Automate", keys, area, buf);
        match &self.quick {
            Some(quick) => quick.doing.render(area, buf, t),
            None => drawn,
        }
    }
}

impl Editor {
    fn render(
        &self,
        list: &AutoList,
        around: &Around,
        area: Rect,
        buf: &mut Buffer,
        t: &Theme,
    ) -> (Rect, Vec<Rect>) {
        let at = self.at.min(self.stops().len() - 1);
        let mut page = Page::new(at, area, t);
        if let Some(note) = &around.note {
            page.tell(note, t.accent);
        }
        match (&self.said, self.saving.is_some(), self.trying.is_some()) {
            (Some(said), ..) => page.tell(said, t.blocked),
            (None, true, _) => page.tell("saving…", t.mute),
            (None, false, true) => page.tell("trying it…", t.mute),
            _ => {}
        }
        if self.rule.builtin {
            page.say(
                &format!("{} · built in: narrow it here, or switch it off", self.rule.name),
                t.text,
            );
        }
        let mut last = "";
        for slot in self.slots() {
            let label = label(slot);
            if label != last && !page.lines.is_empty() {
                page.lines.push(Line::default());
            }
            self.row(
                slot,
                if label == last { "" } else { label },
                list,
                around,
                &mut page,
            );
            last = label;
        }
        let title = if self.rule.id.is_empty() {
            "New rule"
        } else {
            "Edit rule"
        };
        let keys = format!(" {}ctrl+t try it · ctrl+s save · esc ", self.keys());
        let drawn = page.show(title, &keys, area, buf);
        match &self.open {
            None => drawn,
            Some(Open::On(_, chooser) | Open::Act(chooser)) => chooser.render(area, buf, t),
            Some(Open::When(_, when)) => when.render(area, buf, t),
            Some(Open::Do(_, doing)) => doing.render(area, buf, t),
            Some(Open::Wait(chooser)) => chooser.render(area, buf, t),
            Some(Open::AtOnce(chooser)) => chooser.render(area, buf, t),
            Some(Open::Until(chooser)) => chooser.render(area, buf, t),
            Some(Open::Would(would)) => tried(would, around.now, area, buf, t),
        }
    }

    fn keys(&self) -> &'static str {
        match self.slot() {
            Slot::Name | Slot::Most => "",
            Slot::On(_) | Slot::When(_) | Slot::Do(_) => "↵ change · x remove · ",
            Slot::AddOn | Slot::AddWhen | Slot::AddDo => "↵ add · ",
            Slot::Start | Slot::Wait | Slot::AtOnce | Slot::Once | Slot::Until => "↵ change · ",
            Slot::Try | Slot::Save => "↵ do it · ",
        }
    }

    fn row(&self, slot: Slot, label: &str, list: &AutoList, around: &Around, page: &mut Page<'_>) {
        let t = page.t;
        let stops = self.changes(slot);
        let on = stops && page.stops.len() == page.at;
        let ground = Style::default().bg(if on { t.accent_soft } else { t.bg });
        let adds = matches!(slot, Slot::AddOn | Slot::AddWhen | Slot::AddDo);
        let tone = if adds || !stops { t.dim } else { t.text };
        let text = self.text(slot, on, list, around);
        let from = page.lines.len();
        let room = page.room.saturating_sub(LABEL + 5);
        for (i, line) in crate::resume::folded(&clean(&text), room).into_iter().enumerate() {
            let label = if i == 0 { label } else { "" };
            page.lines.push(Line::from(vec![
                Span::styled(if on && i == 0 { " ▸ " } else { "   " }, ground.fg(t.accent_hi)),
                Span::styled(
                    format!("{label:<LABEL$} "),
                    ground.fg(t.accent).add_modifier(Modifier::BOLD),
                ),
                Span::styled(line, ground.fg(tone)),
            ]));
        }
        if stops {
            page.stops.push(from..page.lines.len());
        }
    }

    fn text(&self, slot: Slot, on: bool, list: &AutoList, around: &Around) -> String {
        let typed = |field: &crate::field::Field, none: &str| match (on, field.is_empty()) {
            (true, _) => field.marked('▏'),
            (false, true) => none.into(),
            (false, false) => field.text().into(),
        };
        let rule = &self.rule;
        match slot {
            Slot::Name => typed(&self.name, "named after what starts it"),
            Slot::On(i) => words::trigger(list, &rule.on[i]),
            Slot::AddOn if rule.on.is_empty() => "+ what starts it".into(),
            Slot::AddOn => "+ or something else".into(),
            Slot::When(i) => words::condition(list, &rule.on, &rule.when[i]),
            Slot::AddWhen if rule.when.is_empty() => "+ any of them, unless you say".into(),
            Slot::AddWhen => "+ and something else".into(),
            Slot::Do(i) => words::act(list, around, &rule.acts[i]),
            Slot::AddDo if rule.acts.is_empty() => "+ what to do".into(),
            Slot::AddDo => "+ and then".into(),
            Slot::Start => words::start(rule),
            Slot::Wait => match rule.wait.filter(|wait| *wait > 0) {
                Some(wait) => format!("once nothing has changed for {}", words::span(wait)),
                None => "straight away".into(),
            },
            Slot::AtOnce => words::at_once(rule.at_once.unwrap_or(1)),
            Slot::Once => match rule.once {
                true => "just once, then it is gone".into(),
                false => "every time".into(),
            },
            Slot::Until => match rule.until {
                Some(at) => format!("until {}", crate::convo::stamps::day(at)),
                None => "never stops".into(),
            },
            Slot::Most => format!("{} a day at most", typed(&self.most, "20")),
            Slot::Try => "Try it on what happened lately".into(),
            Slot::Save => "Save".into(),
        }
    }
}

fn label(slot: Slot) -> &'static str {
    match slot {
        Slot::Name => "Name",
        Slot::On(_) | Slot::AddOn => "When",
        Slot::When(_) | Slot::AddWhen => "Only if",
        Slot::Do(_) | Slot::AddDo => "Do",
        Slot::Start | Slot::Wait | Slot::AtOnce | Slot::Most | Slot::Once | Slot::Until => "How",
        Slot::Try | Slot::Save => " ",
    }
}

fn tried(would: &[AutoWould], now: i64, area: Rect, buf: &mut Buffer, t: &Theme) -> (Rect, Vec<Rect>) {
    let room = popup::inside(area).0.saturating_sub(2);
    let mut lines = Vec::new();
    let mut say = |text: &str, tone: Color| lines.extend(said(&clean(text), tone, room));
    match would.is_empty() {
        true => say("Nothing that happened lately would have started it", t.text),
        false => say("Lately it would have done this. Nothing was run", t.mute),
    }
    for one in would {
        say(&format!("{} · {}", one.title, ago(one.at, now)), t.text);
        say(&format!("→ {}", one.does), t.dim);
    }
    let (rect, _) = popup::draw("Try it", " esc ", lines, 0, area, buf, t);
    (rect, Vec::new())
}
