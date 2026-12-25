mod area;
mod docker;
mod heading;

pub use area::{Area, Hosts, Tab, step};
pub use docker::{ago, phrase};

use crate::sections::{Heat, Sections};
use crate::theme::Theme;
use kampr_client::Herd;
use kampr_core::naming::{Fields, Template};
use kampr_core::provider::AgentStatus;
use kampr_core::wire::{ContainerEntry, PaneEntry};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};

/// The web's 296 dp in cells, and the line down its right edge.
pub const WIDTH: u16 = 38;
/// The most of a row a machine's name may take.
const PLACE: usize = 14;
/// The narrowest screen with room for the sidebar beside a pane.
pub const BESIDE: u16 = 80;

const DAY: i64 = 86_400;

/// The most of a row its pane's tags may take, so the name keeps the rest.
const TAGS: usize = 14;

const SWITCH: [Listing; 2] = [Listing::Sessions, Listing::Machines];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Listing {
    /// Every session once, by when it was last looked at (docs/36 §2).
    #[default]
    Sessions,
    /// The herd's own shape: machine, then workspace, then session.
    Machines,
}

impl Listing {
    pub fn flip(self) -> Self {
        match self {
            Self::Sessions => Self::Machines,
            Self::Machines => Self::Sessions,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Sessions => "sessions",
            Self::Machines => "machines",
        }
    }
}

/// The header's way into the go-to box, flush right.
pub const FIND: &str = " / ";

/// The columns the header's switch takes at the left edge of a sidebar `width` wide.
pub fn switch(width: u16) -> std::ops::Range<u16> {
    let words: u16 = SWITCH.iter().map(|l| l.word().len() as u16 + 2).sum();
    0..words.min(width)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Header(Listing),
    /// This machine's node is a mesh peer and this client has no device on its hub, so the herd on
    /// screen is one machine of several.
    Pair(String),
    /// The hub this client opens is not answering, and this machine's own herd is standing in.
    Away(String),
    Node {
        id: String,
        name: String,
        serving: bool,
        /// The machine this client connects through.
        local: bool,
        /// A node adopted into one of the host's containers, listed under that host.
        adopted: bool,
        /// Whether a session can be made here, and then the heading carries `+` and `…`.
        makes: bool,
        /// Empty when terminals are all the host has, and then no switch is drawn.
        tabs: Vec<Tab>,
        area: Area,
    },
    /// An offline node keeps its row: panes are not dropped for an outage (#70), so the pane
    /// count and the last-seen are what say the node exists and is unreachable.
    Absence(String),
    /// A workspace, and its tab where it has more than one.
    Workspace {
        name: String,
        pane: String,
    },
    Pane {
        name: String,
        status: AgentStatus,
        pane: String,
        /// The node, where the order has stopped saying it.
        place: Option<String>,
        /// The directory of a session in no workspace, drawn where the name leaves room for it.
        dir: Option<String>,
        /// A shell into the host's containers, in the terminals list: it carries the ▣.
        docker: bool,
        /// OSC 7501's failure or progress (docs/24).
        program: Option<String>,
        /// `#deploy #ci`, or empty.
        tags: String,
        heat: Heat,
        /// How long since it last changed.
        age: Option<String>,
    },
    /// One of the three sections' names.
    Section(&'static str),
    /// What nobody has looked at and has not moved, folded until opened: one machine's, or every
    /// machine's where `node` is none.
    Quiet {
        node: Option<String>,
        open: bool,
        count: usize,
    },
    Stopped {
        node: String,
        open: bool,
        count: usize,
    },
    /// One agent's runs on a machine (docs/28), folded until opened.
    Agents {
        node: String,
        grant: String,
        label: Option<String>,
        name: String,
        open: bool,
        running: usize,
        count: usize,
    },
    Project(String),
    Container {
        node: String,
        entry: Box<ContainerEntry>,
    },
    Note(String),
    Nested(Box<Row>),
    Blank,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hit {
    Host {
        node: String,
    },
    /// The heading's `+`: a session there, with nothing to decide.
    Quick {
        node: String,
    },
    /// The heading's `…`: everything that can be made there.
    Make {
        node: String,
    },
    Area {
        node: String,
        area: Area,
    },
    Quiet {
        node: Option<String>,
    },
    Stopped {
        node: String,
    },
    Agents {
        node: String,
        grant: String,
        label: Option<String>,
    },
    Container {
        node: String,
        id: String,
    },
    Shell {
        node: String,
        id: String,
    },
}

impl Row {
    pub fn pane(&self) -> Option<&str> {
        match self {
            Self::Workspace { pane, .. } | Self::Pane { pane, .. } => Some(pane),
            Self::Nested(inner) => inner.pane(),
            _ => None,
        }
    }

    fn innermost(&self) -> &Row {
        match self {
            Self::Nested(inner) => inner.innermost(),
            other => other,
        }
    }

    pub fn hit(&self) -> Option<Hit> {
        match self {
            Self::Node { id, .. } => Some(Hit::Host { node: id.clone() }),
            Self::Quiet { node, .. } => Some(Hit::Quiet { node: node.clone() }),
            Self::Stopped { node, .. } => Some(Hit::Stopped { node: node.clone() }),
            Self::Agents {
                node, grant, label, ..
            } => Some(Hit::Agents {
                node: node.clone(),
                grant: grant.clone(),
                label: label.clone(),
            }),
            Self::Container { node, entry } => Some(Hit::Container {
                node: node.clone(),
                id: entry.id.clone(),
            }),
            Self::Nested(inner) => inner.hit(),
            _ => None,
        }
    }

    pub fn selectable(&self) -> bool {
        self.pane().is_some() || self.hit().is_some() || matches!(self, Self::Pair(_))
    }

    /// A device that may not write is offered neither way to add.
    pub fn makes_nothing(&mut self) {
        match self {
            Self::Nested(inner) => inner.makes_nothing(),
            Self::Node { makes, .. } => *makes = false,
            _ => {}
        }
    }

    fn depth(&self) -> usize {
        match self {
            Self::Nested(inner) => 1 + inner.depth(),
            _ => 0,
        }
    }

    /// The parts of a row a click can land on apart from the row itself, at a row drawn at `rect`:
    /// a host's switch, and a running container's `+`.
    pub fn spots(&self, rect: Rect) -> Vec<(Hit, Rect)> {
        match self {
            Self::Nested(inner) => inner.spots(Rect {
                x: rect.x + 1,
                width: rect.width.saturating_sub(1),
                ..rect
            }),
            Self::Node { id, tabs, makes, .. } => heading::spots(id, tabs, *makes, rect),
            Self::Container { node, entry } if docker::shellable(entry) => vec![(
                Hit::Shell {
                    node: node.clone(),
                    id: entry.id.clone(),
                },
                Rect {
                    x: rect.right().saturating_sub(3),
                    width: rect.width.min(3),
                    ..rect
                },
            )],
            _ => Vec::new(),
        }
    }
}

/// The host a row sits under — the nearest heading above it no deeper than any row between — with
/// the lists that host offers, the one it is showing, and the heading's index.
pub fn host_of(rows: &[Row], at: usize) -> Option<(String, Vec<Tab>, Area, usize)> {
    let mut limit = rows.get(at)?.depth();
    for i in (0..=at).rev() {
        let row = &rows[i];
        if row.depth() > limit {
            continue;
        }
        limit = row.depth();
        if let Row::Node { id, tabs, area, .. } = row.innermost() {
            return Some((id.clone(), tabs.clone(), *area, i));
        }
    }
    None
}

pub fn glyph(status: AgentStatus) -> &'static str {
    match status {
        AgentStatus::Blocked => "━",
        AgentStatus::Working => "◐",
        AgentStatus::Done => "●",
        AgentStatus::Idle => "○",
        AgentStatus::Unknown => "·",
    }
}

/// At rest, the mark says how lately somebody looked instead of what it is doing.
fn mark(status: AgentStatus, heat: Heat) -> &'static str {
    match (status, heat) {
        (AgentStatus::Idle | AgentStatus::Unknown, Heat::Hot) => "●",
        (AgentStatus::Idle | AgentStatus::Unknown, Heat::Warm) => "○",
        (AgentStatus::Idle | AgentStatus::Unknown, Heat::Cold) => "·",
        _ => glyph(status),
    }
}

/// Herdr's own order, measured off its tab rollup: `blocked > done > working > idle >
/// unknown`. `done` outranks `working` because herdr only ever synthesises it for a pane
/// that went `working`→`idle` while **unfocused** — it is an unread marker, and a finished
/// turn nobody has seen wants the operator more than one still running does.
fn rank(status: AgentStatus) -> u8 {
    match status {
        AgentStatus::Blocked => 0,
        AgentStatus::Done => 1,
        AgentStatus::Working => 2,
        AgentStatus::Idle => 3,
        AgentStatus::Unknown => 4,
    }
}

fn clock(entry: &PaneEntry) -> Option<&str> {
    entry.updated_at.as_deref().and_then(|at| at.get(11..16))
}

/// When it last did anything: made, or moved since.
pub fn changed(entry: &PaneEntry) -> Option<i64> {
    let moved = entry.updated_at.as_deref().and_then(crate::convo::stamps::unix);
    moved.max(entry.created_unix)
}

fn age(entry: &PaneEntry, now: i64) -> Option<String> {
    Some(match (now - changed(entry)?).max(0) {
        s if s < 3600 => format!("{}m", s / 60),
        s if s < DAY => format!("{}h", s / 3600),
        s => format!("{}d", s / DAY),
    })
}

/// **The shared engine, not a fourth spelling of it.** This file used to fall back to the pane's
/// `tab`, which herdr numbers 1, 2, 3 — so every row in the sidebar was called `1` while the same
/// pane was named properly in the app. `kampr_core::naming` is what the node and the Compose
/// client already render, and the point of it being in `kampr-core` is that all three agree.
///
/// Parsed once and not per pane per frame: the rows are rebuilt on every draw, so a
/// `Template::default()` here would re-scan the template string a few hundred times a second for
/// an answer that cannot change.
pub fn name(entry: &PaneEntry) -> String {
    static DEFAULT: std::sync::OnceLock<Template> = std::sync::OnceLock::new();
    DEFAULT
        .get_or_init(Template::default)
        .render(&Fields::from_entry(entry))
}

/// The default template's two halves, apart: what the pane is called, and what it is running.
fn halves() -> &'static (Template, Template) {
    static HALVES: std::sync::OnceLock<(Template, Template)> = std::sync::OnceLock::new();
    HALVES.get_or_init(|| {
        let (head, tail) = kampr_core::naming::DEFAULT_TEMPLATE
            .split_once(" · ")
            .expect("the default template has two halves");
        (
            Template::parse(head).expect("the default template's first half parses"),
            Template::parse(tail).expect("the default template's second half parses"),
        )
    })
}

/// A sidebar row's name: the template's, less whatever the row's surroundings already say.
///
/// An agent's row drops `· claude`, because the status glyph already says it is an agent and thirty
/// columns are better spent on the title. Under its workspace's header (`grouped`), a pane named
/// only after that workspace drops the name, which the header is already saying.
pub fn row_name(entry: &PaneEntry, grouped: bool) -> String {
    let fields = Fields::from_entry(entry);
    let (head, tail) = halves();
    let named = head.render(&fields);
    let echoes = grouped && entry.workspace.as_deref() == Some(named.as_str());
    match (entry.agent.is_some(), echoes) {
        (_, true) => tail.render(&fields),
        (true, false) => named,
        (false, false) => name(entry),
    }
}

/// **Sorted by priority, not grouped**: blocked first, then what finished unwatched, then
/// what is still running, and the quiet below that — herdr's own rollup order.
/// Sorted **locally** — `agent.view.set` shapes herdr's own sidebar and leaves `agent.list`
/// alone, so a client cannot read back the view it set and must sort for itself either way
/// (#296).
pub fn triage(herd: &Herd) -> Vec<&PaneEntry> {
    let mut agents: Vec<&PaneEntry> = herd.panes.iter().filter(|p| p.agent.is_some()).collect();
    sort(&mut agents);
    agents
}

fn sort(panes: &mut [&PaneEntry]) {
    panes.sort_by(|a, b| {
        rank(a.agent_status)
            .cmp(&rank(b.agent_status))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[derive(Debug, Clone, Copy)]
pub enum Hub<'a> {
    Pair(&'a str),
    Away(&'a str),
}

/// The whole sidebar: the header and its switch, the hub this machine could be showing instead,
/// and the sessions in whichever view the switch says.
pub fn rows(
    herd: &Herd,
    listing: Listing,
    hub: Option<Hub<'_>>,
    hosts: &Hosts,
    now: i64,
    sections: &Sections,
) -> Vec<Row> {
    let mut rows = vec![Row::Header(listing)];
    match hub {
        Some(Hub::Pair(hub)) => rows.push(Row::Pair(hub.to_string())),
        Some(Hub::Away(hub)) => rows.push(Row::Away(hub.to_string())),
        None => {}
    }
    let look = docker::Look { hosts, now, sections };
    match listing {
        Listing::Machines => rows.extend(machines(herd, &look)),
        Listing::Sessions => rows.extend(sessions(herd, &look)),
    }
    rows
}

/// Grouped by node — the structural change from herdr's own sidebar, and the thing a herdr at one
/// desk structurally cannot draw.
fn machines(herd: &Herd, look: &docker::Look<'_>) -> Vec<Row> {
    let mut rows = Vec::new();
    for branch in docker::tree(herd.groups()) {
        if !rows.is_empty() {
            rows.push(Row::Blank);
        }
        host(&mut rows, &branch, look, false);
    }
    rows
}

fn host(rows: &mut Vec<Row>, branch: &docker::Branch<'_>, look: &docker::Look<'_>, adopted: bool) {
    let node = branch.group.node;
    let serving = node.is_serving();
    let tabs = match serving {
        true => docker::tabs(branch),
        false => Vec::new(),
    };
    let picked = look.hosts.area(&node.id);
    let area = match tabs.iter().any(|t| t.area == picked) {
        true => picked,
        false => Area::Terminals,
    };
    rows.push(Row::Node {
        id: node.id.clone(),
        name: node.name.clone(),
        serving,
        local: node.kind == "local",
        adopted,
        makes: node.is_reachable() && (node.native == Some(true) || crate::manage::herdr_on(node)),
        tabs: tabs.clone(),
        area,
    });
    if !serving {
        rows.push(Row::Absence(absence(&branch.group.panes)));
        if let Some(detail) = node.trouble() {
            rows.push(Row::Absence(detail.to_string()));
        }
        docker::strays(rows, branch, look, true);
        return;
    }
    match area {
        Area::Terminals => terminals(rows, branch, look, !tabs.is_empty()),
        Area::Containers => docker::containers(rows, branch, look),
        Area::Background => docker::background(rows, branch, look),
    }
    docker::strays(rows, branch, look, area == Area::Terminals);
}

fn terminals(rows: &mut Vec<Row>, branch: &docker::Branch<'_>, look: &docker::Look<'_>, switched: bool) {
    let node = branch.group.node;
    let terminals: Vec<&PaneEntry> = branch
        .group
        .panes
        .iter()
        .copied()
        .filter(|p| crate::kind::on_desk(p))
        .collect();
    let (mut live, remembered): (Vec<&PaneEntry>, Vec<&PaneEntry>) = terminals
        .into_iter()
        .partition(|p| node.online || !crate::manage::herdr_on(node) || p.provider.is_some());
    let quiet: Vec<&PaneEntry>;
    (quiet, live) = live
        .into_iter()
        .partition(|p| look.sections.quiet.contains(&p.id));
    if !remembered.is_empty() {
        rows.push(Row::Absence(absence(&remembered)));
    }
    let spaces = spaces(&live);
    let headed = spaces.len() > 1;
    for (heading, panes) in spaces {
        let heading = heading.filter(|_| headed);
        if let Some(name) = &heading {
            rows.push(Row::Workspace {
                name: name.clone(),
                pane: panes[0].id.clone(),
            });
        }
        for pane in panes {
            let spot = Spot {
                docker: docker::shell(node, pane),
                headed: heading.is_some(),
                dir: dir(pane),
                place: None,
            };
            push_pane(rows, pane, spot, look);
        }
    }
    fold(rows, Some(&node.id), &quiet, look, |pane| Spot {
        docker: docker::shell(node, pane),
        dir: dir(pane),
        ..Spot::default()
    });
    if switched && live.is_empty() && quiet.is_empty() && remembered.is_empty() {
        rows.push(Row::Note("no terminals here".into()));
    }
}

fn dir(pane: &PaneEntry) -> Option<String> {
    let cwd = pane.cwd.as_deref().filter(|_| pane.workspace.is_none())?;
    Some(short(cwd).to_string())
}

fn fold(
    rows: &mut Vec<Row>,
    node: Option<&str>,
    quiet: &[&PaneEntry],
    look: &docker::Look<'_>,
    spot: impl Fn(&PaneEntry) -> Spot,
) {
    if quiet.is_empty() {
        return;
    }
    let open = look.hosts.quiet_open(node);
    rows.push(Row::Quiet {
        node: node.map(str::to_string),
        open,
        count: quiet.len(),
    });
    for pane in quiet.iter().filter(|_| open) {
        push_pane(rows, pane, spot(pane), look);
    }
}

/// The Compose client's `spaces`: the sessions in no workspace first and under no heading, then a
/// heading per workspace, or per tab of one with several, by the oldest session each holds.
fn spaces<'a>(live: &[&'a PaneEntry]) -> Vec<(Option<String>, Vec<&'a PaneEntry>)> {
    let mut out: Vec<(Option<String>, Vec<&PaneEntry>)> = Vec::new();
    for pane in live.iter().copied() {
        let heading = pane.workspace.as_deref().map(|space| {
            let split = live
                .iter()
                .any(|p| p.workspace.as_deref() == Some(space) && p.tab_id != pane.tab_id);
            match pane.tab.as_deref().filter(|_| split) {
                Some(tab) => format!("{space} · {tab}"),
                None => space.to_string(),
            }
        });
        match out.iter_mut().find(|(had, _)| *had == heading) {
            Some((_, panes)) => panes.push(pane),
            None => out.push((heading, vec![pane])),
        }
    }
    out.sort_by_key(|(heading, _)| heading.is_some());
    out
}

#[derive(Default)]
struct Spot {
    place: Option<String>,
    dir: Option<String>,
    docker: bool,
    headed: bool,
}

/// The sessions the three sections are of: what a machine that is serving has open, less the runs a
/// board or an agent started.
pub fn listed(herd: &Herd) -> impl Iterator<Item = &PaneEntry> {
    herd.panes
        .iter()
        .filter(|p| p.fleet.is_none() && herd.node(&p.node_id).is_none_or(|n| n.is_serving()))
}

fn sessions(herd: &Herd, look: &docker::Look<'_>) -> Vec<Row> {
    // The machine is worth its columns only when there is more than one to tell apart.
    let several = herd.nodes.iter().filter(|n| n.is_serving()).count() > 1;
    let spot = |pane: &PaneEntry| Spot {
        place: herd
            .node(&pane.node_id)
            .filter(|_| several)
            .map(|n| n.name.clone()),
        ..Spot::default()
    };
    let here = |ids: &[String]| -> Vec<&PaneEntry> {
        let held = ids.iter().filter_map(|id| herd.pane(id));
        held.filter(|p| listed(herd).any(|l| l.id == p.id)).collect()
    };
    let mut rows = Vec::new();
    for (title, ids) in [
        ("Regulars", &look.sections.regulars),
        ("Moved since you looked", &look.sections.moved),
    ] {
        let panes = here(ids);
        if panes.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            rows.push(Row::Blank);
        }
        rows.push(Row::Section(title));
        for pane in panes {
            push_pane(&mut rows, pane, spot(pane), look);
        }
    }
    let quiet = here(&look.sections.quiet);
    if !rows.is_empty() && !quiet.is_empty() {
        rows.push(Row::Blank);
    }
    fold(&mut rows, None, &quiet, look, spot);
    rows
}

fn push_pane(rows: &mut Vec<Row>, pane: &PaneEntry, spot: Spot, look: &docker::Look<'_>) {
    let name = row_name(pane, spot.headed);
    rows.push(Row::Pane {
        dir: spot.dir.filter(|dir| !name.contains(dir.as_str())),
        name,
        status: pane.agent_status,
        pane: pane.id.clone(),
        place: spot.place,
        docker: spot.docker,
        program: crate::program::mark(pane),
        tags: pane
            .tags
            .iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>()
            .join(" "),
        heat: look.sections.heat(&pane.id),
        age: age(pane, look.now),
    });
}

fn absence(panes: &[&PaneEntry]) -> String {
    let seen = panes.iter().filter_map(|p| clock(p)).max().unwrap_or("—");
    let n = panes.len();
    let noun = if n == 1 { "pane" } else { "panes" };
    format!("{n} {noun} · seen {seen}")
}

pub(crate) fn short(path: &str) -> &str {
    path.rsplit('/').find(|p| !p.is_empty()).unwrap_or(path)
}

pub struct Sidebar<'a> {
    pub rows: &'a [Row],
    pub theme: &'a Theme,
    /// Where the navigator's cursor is, while it is open.
    pub selected: Option<usize>,
    /// Where the operator actually is. **Two different questions**, and the sidebar used to answer
    /// only the first — so outside the navigator nothing on it said which pane the frame was
    /// showing.
    pub focused: Option<&'a str>,
    pub top: usize,
}

impl Widget for Sidebar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let t = self.theme;
        let lines: Vec<Line> = self
            .rows
            .iter()
            .enumerate()
            .skip(self.top)
            .take(area.height as usize)
            .map(|(i, row)| {
                let picked = self.selected == Some(i);
                let here = matches!(row.innermost(), Row::Pane { .. }) && row.pane() == self.focused;
                line(row, t, picked, here, area.width)
            })
            .collect();
        Paragraph::new(lines)
            .style(Style::default().fg(t.text).bg(t.bar))
            .render(area, buf);
    }
}

/// Cut in the middle, never at the end. A sidebar cuts something on most rows, and
/// the tail is the half that tells `kampr · cargo test -p kampr-tui` from `-p kampr-core`.
pub(crate) fn elide(text: &str, width: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= width {
        return text.to_string();
    }
    if width <= 1 {
        return chars.into_iter().take(width).collect();
    }
    let keep = width - 1;
    let head = keep.div_ceil(2);
    let tail = keep - head;
    chars[..head]
        .iter()
        .chain(['…'].iter())
        .chain(chars[chars.len() - tail..].iter())
        .collect()
}

/// Cut at the end: a machine is recognised by how its name starts.
fn clip(text: &str, width: usize) -> String {
    match text.chars().count() > width {
        true => text.chars().take(width.saturating_sub(1)).chain(['…']).collect(),
        false => text.to_string(),
    }
}

fn len(text: &str) -> u16 {
    text.chars().count() as u16
}

/// `left` at the left edge and `right` flush right, with `left` cut to make room.
fn spread<'a>(
    left: (String, Style),
    right: Option<(String, Style)>,
    width: u16,
    fill: Style,
) -> Vec<Span<'a>> {
    let right_w = right.as_ref().map_or(0, |(text, _)| len(text));
    let room = width.saturating_sub(right_w + 1) as usize;
    let lead = elide(&left.0, room);
    let pad = width.saturating_sub(len(&lead) + right_w) as usize;
    let mut spans = vec![Span::styled(lead, left.1), Span::styled(" ".repeat(pad), fill)];
    if let Some((text, style)) = right {
        spans.push(Span::styled(text, style));
    }
    spans
}

fn line<'a>(row: &'a Row, t: &Theme, picked: bool, here: bool, width: u16) -> Line<'a> {
    let ground = match (picked, here) {
        (true, _) => t.accent_soft,
        (false, true) => t.raise,
        (false, false) => t.bar,
    };
    let base = Style::default().bg(ground);
    let lift = |style: Style| match picked {
        true => style.add_modifier(Modifier::BOLD),
        false => style,
    };
    match row {
        Row::Header(listing) => {
            let words = SWITCH.map(|each| {
                let style = match each == *listing {
                    true => base.fg(t.text).bg(t.raise).add_modifier(Modifier::BOLD),
                    false => base.fg(t.mute),
                };
                Span::styled(format!(" {} ", each.word()), style)
            });
            let mut spans = words.to_vec();
            let taken = switch(width).end + len(FIND);
            spans.push(Span::styled(
                " ".repeat(width.saturating_sub(taken) as usize),
                base,
            ));
            spans.push(Span::styled(FIND, base.fg(t.accent)));
            Line::from(spans).style(base)
        }
        Row::Pair(hub) => Line::from(Span::styled(
            elide(&format!(" ⇄ pair with {hub}"), width as usize),
            lift(base.fg(t.accent)),
        ))
        .style(base),
        Row::Away(hub) => Line::from(Span::styled(
            format!(
                " ⇄ {} unreachable",
                elide(hub, (width as usize).saturating_sub(16))
            ),
            base.fg(t.mute).add_modifier(Modifier::ITALIC),
        ))
        .style(base),
        Row::Node {
            name,
            serving,
            local,
            adopted,
            makes,
            tabs,
            area,
            ..
        } => heading::line(
            heading::Heading {
                name,
                serving: *serving,
                local: *local,
                adopted: *adopted,
                makes: *makes,
                tabs,
                area: *area,
            },
            t,
            picked,
            width,
        ),
        Row::Absence(text) => Line::from(Span::styled(
            format!(" {}", elide(text, width.saturating_sub(2) as usize)),
            base.fg(t.mute).add_modifier(Modifier::ITALIC),
        ))
        .style(base),
        Row::Section(title) => Line::from(Span::styled(
            format!(" {title}"),
            base.fg(t.mute).add_modifier(Modifier::BOLD),
        ))
        .style(base),
        Row::Quiet { open, count, .. } => Line::from(Span::styled(
            format!(" {} Gone quiet {count}", if *open { "▾" } else { "▸" }),
            lift(base.fg(t.mute)),
        ))
        .style(base),
        Row::Workspace { name, .. } => Line::from(Span::styled(
            format!(" {}", elide(name, width.saturating_sub(2) as usize)),
            lift(base.fg(t.mute)),
        ))
        .style(base),
        Row::Pane {
            name,
            status,
            place,
            dir,
            docker,
            program,
            tags,
            heat,
            age,
            ..
        } => {
            let quiet = matches!(status, AgentStatus::Idle | AgentStatus::Unknown);
            let body = match (here, quiet) {
                (true, _) => base.fg(t.accent_hi).add_modifier(Modifier::BOLD),
                (false, true) => lift(base.fg(t.dim)),
                (false, false) => base.fg(t.text).add_modifier(Modifier::BOLD),
            };
            let lead = if here { "▌" } else { " " };
            let mark = match program.as_deref() {
                Some("✗") => Span::styled("✗ ", base.fg(t.blocked).add_modifier(Modifier::BOLD)),
                _ => {
                    let colour = if quiet { t.idle } else { t.status(*status) };
                    Span::styled(format!("{} ", self::mark(*status, *heat)), base.fg(colour))
                }
            };
            let named = match program.as_deref().filter(|p| *p != "✗") {
                Some(progress) => format!("{name} {progress}"),
                None => name.clone(),
            };
            let room = width.saturating_sub(len(lead) + 2);
            let mut spans = vec![Span::styled(lead, base.fg(t.accent)), mark];
            let right = place
                .as_deref()
                .map(|p| format!("{} ", clip(p, PLACE)))
                .or_else(|| docker.then(|| "▣ ".to_string()))
                .or_else(|| {
                    dir.as_deref()
                        .map(|d| format!("{d} "))
                        .filter(|d| len(&named) + len(d) + 6 <= room)
                });
            let right = match (tags.is_empty(), right) {
                (true, right) => right,
                (false, None) => Some(format!("{} ", clip(tags, TAGS))),
                (false, Some(right)) => Some(format!("{} {right}", clip(tags, TAGS))),
            };
            let right = match (right, age) {
                (right, None) => right,
                (None, Some(age)) => Some(format!("{age:>3} ")),
                (Some(right), Some(age)) => Some(format!("{right}{age:>3} ")),
            };
            spans.extend(spread(
                (named, body),
                right.map(|mark| (mark, base.fg(t.mute))),
                room,
                base,
            ));
            Line::from(spans).style(base)
        }
        Row::Blank => Line::from(Span::styled(" ", base)).style(base),
        Row::Stopped { open, count, .. } => docker::stopped_line(*open, *count, t, base, lift(base), width),
        Row::Agents {
            name,
            open,
            running,
            count,
            ..
        } => docker::agents_line(name, *open, *running, *count, t, base, width),
        Row::Project(project) => Line::from(Span::styled(
            format!(" {}", elide(project, width.saturating_sub(2) as usize)),
            base.fg(t.mute).add_modifier(Modifier::BOLD),
        ))
        .style(base),
        Row::Container { entry, .. } => docker::container_line(entry, t, base, lift(base.fg(t.text)), width),
        Row::Note(text) => Line::from(Span::styled(
            format!("   {}", elide(text, width.saturating_sub(4) as usize)),
            base.fg(t.mute),
        ))
        .style(base),
        Row::Nested(inner) => {
            let mut nested = line(inner, t, picked, here, width.saturating_sub(1));
            nested
                .spans
                .insert(0, Span::styled("│", Style::default().fg(t.line).bg(t.bar)));
            nested
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kampr_core::provider::PaneInfo;

    fn pane(id: &str, agent_status: AgentStatus) -> PaneEntry {
        let info = PaneInfo {
            pane_id: id.to_string(),
            agent: Some("claude".into()),
            agent_status,
            ..PaneInfo::default()
        };
        PaneEntry::new("n", &info, false)
    }

    fn node(json: serde_json::Value) -> kampr_core::wire::NodeEntry {
        serde_json::from_value(json).unwrap()
    }

    const NO_HERDR: &str = "herdr socket /run/user/1000/herdr/default.sock: No such file";

    fn herd_on(node_entry: kampr_core::wire::NodeEntry) -> Herd {
        let mut native = pane("n:01ja", AgentStatus::Unknown);
        native.provider = Some("native".into());
        Herd {
            nodes: vec![node_entry],
            panes: vec![pane("w1:p1", AgentStatus::Idle), native],
            ..Herd::default()
        }
    }

    fn node_rows(herd: &Herd) -> Vec<Row> {
        rows(
            herd,
            Listing::Machines,
            None,
            &Hosts::default(),
            0,
            &Sections::default(),
        )
        .into_iter()
        .skip(1)
        .filter(|r| !matches!(r, Row::Workspace { .. }))
        .collect()
    }

    /// A machine with no herdr and native sessions is a machine serving its sessions. The herdr panes
    /// it still remembers are folded into one line rather than offered as live.
    #[test]
    fn a_machine_with_no_herdr_serving_native_sessions_reads_as_serving() {
        let herd = herd_on(node(serde_json::json!({
            "id": "n", "name": "shed", "kind": "peer", "online": false, "reachable": true,
            "native": true, "rtt_ms": 12.0, "detail": NO_HERDR,
        })));

        assert_eq!(
            node_rows(&herd),
            [
                Row::Node {
                    id: "n".into(),
                    name: "shed".into(),
                    serving: true,
                    local: false,
                    adopted: false,
                    makes: true,
                    tabs: vec![],
                    area: Area::Terminals,
                },
                Row::Absence("1 pane · seen —".into()),
                Row::Pane {
                    name: row_name(&herd.panes[1], false),
                    status: AgentStatus::Unknown,
                    pane: "n/n:01ja".into(),
                    place: None,
                    dir: None,
                    docker: false,
                    program: None,
                    tags: String::new(),
                    heat: Heat::Cold,
                    age: None,
                },
            ]
        );
    }

    #[test]
    fn a_herdr_only_machine_losing_herdr_is_offline_without_the_socket_error() {
        let herd = herd_on(node(serde_json::json!({
            "id": "n", "name": "coldbox", "kind": "peer", "online": false, "reachable": true,
            "rtt_ms": 12.0, "detail": NO_HERDR,
        })));

        assert_eq!(
            node_rows(&herd),
            [
                Row::Node {
                    id: "n".into(),
                    name: "coldbox".into(),
                    serving: false,
                    local: false,
                    adopted: false,
                    makes: true,
                    tabs: vec![],
                    area: Area::Terminals,
                },
                Row::Absence("2 panes · seen —".into()),
            ]
        );
    }

    /// Herdr rolls a tab up as `blocked > done > working > idle > unknown`, measured by driving
    /// two panes through every pair and reading `tab.get`. `done` is what a pane becomes when it
    /// finished while nobody was looking, so it is news and `working` is not — and a sidebar that
    /// disagrees with herdr's own attention queue sorts one herd two ways.
    #[test]
    fn a_pane_that_finished_unwatched_sits_above_one_that_is_still_working() {
        let herd = Herd {
            panes: vec![
                pane("w1:p1", AgentStatus::Working),
                pane("w1:p2", AgentStatus::Done),
                pane("w1:p3", AgentStatus::Blocked),
                pane("w1:p4", AgentStatus::Idle),
                pane("w1:p5", AgentStatus::Unknown),
            ],
            ..Herd::default()
        };

        let order: Vec<AgentStatus> = triage(&herd).iter().map(|p| p.agent_status).collect();

        assert_eq!(
            order,
            [
                AgentStatus::Blocked,
                AgentStatus::Done,
                AgentStatus::Working,
                AgentStatus::Idle,
                AgentStatus::Unknown,
            ]
        );
    }
}
