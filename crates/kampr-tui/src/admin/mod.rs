//! The settings screen: this node, and who and what may use the herd it opens. One panel of
//! sections, each a list whose picked row offers what can be done to it.

mod agents;
mod alerts;
mod devices;
mod feed;
mod machines;
mod node;
mod pair;
mod qr;
mod rows;
mod view;

pub(crate) use feed::hushed;
pub(crate) use rows::role;
pub use rows::{Act, Seen};
pub use view::Drawn;
pub(crate) use view::width;

use crate::field::Field;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use feed::{Feeds, Got};
use kampr_client::admin::{AuditEntry, Change, Device, Grant, Mesh, MeshInvite, PushRule};
use kampr_client::{Minted, Role, Session};
use rows::Row;
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

const PAGE: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Node,
    Devices,
    Agents,
    Pair,
    Machines,
    Alerts,
}

impl Section {
    pub const ALL: [Self; 6] = [
        Self::Node,
        Self::Devices,
        Self::Agents,
        Self::Pair,
        Self::Machines,
        Self::Alerts,
    ];

    fn word(self) -> &'static str {
        match self {
            Self::Node => "This node",
            Self::Devices => "Devices",
            Self::Agents => "Agents",
            Self::Pair => "Pair",
            Self::Machines => "Machines",
            Self::Alerts => "Alerts",
        }
    }

    fn beside(self, by: isize) -> Self {
        let at = Self::ALL.iter().position(|s| *s == self).unwrap_or_default() as isize;
        Self::ALL[(at + by).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

/// Something asked of the node: not yet answered, refused with why, or here.
#[derive(Debug, Default)]
enum Asked<T> {
    #[default]
    Waiting,
    Refused(String),
    Here(T),
}

impl<T> Asked<T> {
    fn of(result: Result<T, String>) -> Self {
        match result {
            Ok(value) => Self::Here(value),
            Err(why) => Self::Refused(why),
        }
    }

    fn here(&self) -> Option<&T> {
        match self {
            Self::Here(value) => Some(value),
            _ => None,
        }
    }
}

struct Code<T> {
    minted: T,
    until: Instant,
}

impl<T> Code<T> {
    fn new(minted: T, seconds: u64) -> Self {
        Self {
            minted,
            until: Instant::now() + Duration::from_secs(seconds),
        }
    }

    fn left(&self) -> u64 {
        self.until.saturating_duration_since(Instant::now()).as_secs()
    }
}

/// What a key or a click asks of the app.
pub enum Took {
    Stay,
    Close,
    Do(Act),
}

/// A place in the panel a click lands on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Spot {
    Tab(Section),
    Row(usize),
    Key(char),
}

pub struct Admin {
    section: Section,
    at: usize,
    top: usize,
    /// Whether the picked row is brought into sight, which a scroll by hand lets go of.
    follow: bool,
    feeds: Feeds,
    devices: Asked<Vec<Device>>,
    grants: Asked<Vec<Grant>>,
    audit: BTreeMap<String, Asked<Vec<AuditEntry>>>,
    /// The grants whose whole activity is listed.
    unfolded: HashSet<String>,
    mesh: Asked<Mesh>,
    rules: Asked<Vec<PushRule>>,
    code: Option<Asked<Code<(Minted, Role)>>>,
    invite: Option<Asked<Code<MeshInvite>>>,
    sure: Option<(String, Act)>,
    tagging: Option<(String, Field)>,
    qr: bool,
    said: Option<Result<String, String>>,
    signed_out: bool,
    spots: Vec<Spot>,
    /// What the picked row was about when last drawn. A key is that row's, so one that finds another
    /// row there, because the list moved under it, does nothing.
    drawn: Option<Act>,
    /// Whether any of the picked row is on screen after a scroll by hand.
    in_sight: bool,
    bottom: usize,
}

impl Admin {
    pub fn open(session: &Session, section: Section, role: Role) -> Self {
        let mut admin = Self {
            section,
            at: 0,
            top: 0,
            follow: true,
            feeds: Feeds::new(session),
            devices: Asked::Waiting,
            grants: Asked::Waiting,
            audit: BTreeMap::new(),
            unfolded: HashSet::new(),
            mesh: Asked::Waiting,
            rules: Asked::Waiting,
            code: None,
            invite: None,
            sure: None,
            tagging: None,
            qr: false,
            said: None,
            signed_out: false,
            spots: Vec::new(),
            drawn: None,
            in_sight: true,
            bottom: 0,
        };
        admin.load(role);
        admin
    }

    fn show(&mut self, section: Section, role: Role) {
        self.section = section;
        (self.at, self.top, self.follow, self.drawn) = (0, 0, true, None);
        (self.sure, self.said) = (None, None);
        self.load(role);
    }

    /// Asks again for what the section on screen lists.
    fn load(&mut self, role: Role) {
        let full = role == Role::Full;
        match self.section {
            Section::Devices if full => self.feeds.devices(),
            Section::Agents if full => {
                self.feeds.devices();
                self.feeds.grants();
            }
            Section::Machines if full => self.feeds.mesh(),
            Section::Alerts => self.feeds.rules(),
            _ => {}
        }
    }

    pub fn mint(&mut self, role: Role) {
        self.code = Some(Asked::Waiting);
        self.feeds.mint(role);
    }

    pub fn invite_machine(&mut self) {
        self.invite = Some(Asked::Waiting);
        self.feeds.invite();
    }

    pub fn change(&mut self, change: Change, done: String) {
        self.said = None;
        self.feeds.change(change, done);
    }

    pub fn show_qr(&mut self) {
        self.qr = true;
    }

    pub fn unfold(&mut self, grant: String) {
        if !self.unfolded.remove(&grant) {
            self.unfolded.insert(grant);
        }
    }

    pub fn tag(&mut self, node: String, tags: &[String]) {
        self.tagging = Some((node, Field::from(tags.join(" ").as_str())));
    }

    pub fn say(&mut self, what: String) {
        self.said = Some(Ok(what));
    }

    /// Whether the node has taken this device's token away, as asked.
    pub fn signed_out(&self) -> bool {
        self.signed_out
    }

    /// This device's mute rules, once the node has listed them.
    pub fn rules(&self) -> Option<&[PushRule]> {
        self.rules.here().map(Vec::as_slice)
    }

    pub fn settle(&mut self, role: Role) {
        while let Some(got) = self.feeds.next() {
            match got {
                Got::Devices(result) => self.devices = Asked::of(result),
                Got::Grants(result) => {
                    for grant in result.iter().flatten() {
                        self.feeds.audit(&grant.device);
                    }
                    self.grants = Asked::of(result);
                }
                Got::Audit(device, result) => {
                    self.audit.insert(device, Asked::of(result));
                }
                Got::Mesh(result) => self.mesh = Asked::of(result),
                Got::Rules(result) => self.rules = Asked::of(result),
                Got::Minted(role, result) => {
                    self.pick_last();
                    self.code = Some(Asked::of(result.map(|minted| {
                        let seconds = minted.expires_in;
                        Code::new((minted, role), seconds)
                    })));
                }
                Got::Invited(result) => {
                    self.pick_last();
                    self.invite = Some(Asked::of(result.map(|invite| {
                        let seconds = invite.expires_in;
                        Code::new(invite, seconds)
                    })));
                }
                Got::Changed(change, result) => {
                    self.signed_out |= change == Change::SignOut && result.is_ok();
                    self.said = Some(result);
                    self.load(role);
                }
            }
        }
    }

    /// A code just asked for is what the next key is about.
    fn pick_last(&mut self) {
        (self.at, self.follow, self.drawn) = (usize::MAX, true, None);
    }

    fn rows(&self, seen: &Seen<'_>) -> Vec<Row> {
        match self.section {
            Section::Node => node::rows(seen),
            Section::Pair => pair::rows(self, seen),
            Section::Alerts => alerts::rows(self, seen),
            Section::Machines => machines::rows(self, seen),
            _ if !seen.full() => vec![Row::note(
                "This device is read-only. Devices and agents are managed from a full device.",
                seen,
            )],
            Section::Devices => devices::rows(self, seen),
            Section::Agents => agents::rows(self, seen),
        }
    }

    pub fn key(&mut self, key: KeyEvent, seen: &Seen<'_>) -> Took {
        if self.qr {
            self.qr = false;
            return Took::Stay;
        }
        if let Some((node, field)) = self.tagging.as_mut() {
            match key.code {
                KeyCode::Esc => self.tagging = None,
                KeyCode::Enter => {
                    let act = Act::tags(node, field.text());
                    self.tagging = None;
                    return Took::Do(act);
                }
                _ => {
                    field.key(key);
                }
            }
            return Took::Stay;
        }
        if let Some((_, act)) = self.sure.take() {
            return match key.code {
                KeyCode::Char('y') => Took::Do(act),
                _ => Took::Stay,
            };
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return Took::Stay;
        }
        let role = role(seen.state);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return Took::Close,
            KeyCode::Char(c @ '1'..='6') => {
                self.show(Section::ALL[c as usize - '1' as usize], role);
            }
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                self.show(self.section.beside(1), role);
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                self.show(self.section.beside(-1), role);
            }
            KeyCode::Down | KeyCode::Char('j') => self.step(true, seen),
            KeyCode::Up | KeyCode::Char('k') => self.step(false, seen),
            KeyCode::PageDown => self.scroll(PAGE as isize),
            KeyCode::PageUp => self.scroll(-(PAGE as isize)),
            KeyCode::Char('r') => {
                self.said = None;
                self.load(role);
            }
            KeyCode::Enter => return self.press(None, seen),
            KeyCode::Char(c) => return self.press(Some(c), seen),
            _ => {}
        }
        Took::Stay
    }

    pub fn paste(&mut self, line: &str) {
        if let Some((_, field)) = self.tagging.as_mut() {
            field.insert_str(line);
        }
    }

    pub fn clicked(&mut self, spot: usize, seen: &Seen<'_>) -> Took {
        if self.qr {
            self.qr = false;
            return Took::Stay;
        }
        match self.spots.get(spot).copied() {
            Some(Spot::Tab(section)) => self.show(section, role(seen.state)),
            Some(Spot::Row(at)) => {
                (self.at, self.follow, self.drawn) = (at, true, None);
                (self.sure, self.said) = (None, None);
            }
            Some(Spot::Key(c)) => {
                return self.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE), seen);
            }
            None => {}
        }
        Took::Stay
    }

    pub fn wheel(&mut self, up: bool) {
        self.scroll(if up { -3 } else { 3 });
    }

    fn scroll(&mut self, by: isize) {
        self.follow = false;
        self.top = self.top.saturating_add_signed(by).min(self.bottom);
    }

    fn step(&mut self, down: bool, seen: &Seen<'_>) {
        (self.said, self.drawn) = (None, None);
        let last = rows::picked(&self.rows(seen)).count().saturating_sub(1);
        match down {
            true if self.at < last => (self.at, self.follow) = (self.at + 1, true),
            false if self.at > 0 => (self.at, self.follow) = (self.at.min(last) - 1, true),
            true => self.scroll(1),
            false => self.scroll(-1),
        }
    }

    /// The picked row's act for `key`, or its only one for enter. One that takes something away is asked
    /// about before it is done.
    fn press(&mut self, key: Option<char>, seen: &Seen<'_>) -> Took {
        let rows = self.rows(seen);
        let Some(row) = rows::picked(&rows).nth(self.at) else {
            return Took::Stay;
        };
        if self
            .drawn
            .as_ref()
            .is_some_and(|drawn| *drawn != row.picks[0].act)
        {
            return Took::Stay;
        }
        if !self.follow && !self.in_sight {
            self.follow = true;
            return Took::Stay;
        }
        let pick = match (key, row.picks.as_slice()) {
            (Some(key), picks) => picks.iter().find(|pick| pick.key == key),
            (None, [only]) => Some(only),
            (None, _) => None,
        };
        let Some(pick) = pick else {
            return Took::Stay;
        };
        self.said = None;
        match &pick.sure {
            Some(question) => {
                self.sure = Some((question.clone(), pick.act.clone()));
                Took::Stay
            }
            None => Took::Do(pick.act.clone()),
        }
    }
}
