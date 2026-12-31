mod act;
mod admin;
mod approvals;
mod autos;
mod away;
mod board;
mod chrome;
mod copy;
mod declared;
mod docker;
mod files;
mod filters;
mod headless;
mod hidden;
mod history;
mod host;
mod layouts;
mod media;
mod notices;
mod overlay;
mod ports;
mod pulls;
mod read;
mod searches;
mod strip;
mod themes;
mod tiles;
mod visits;
mod waiting;
mod worker;

pub(crate) use approvals::outstanding;
pub use chrome::{Chips, Layout, Placed};
pub use media::SoundRow;

use crate::convo::Convo;
use crate::filter::Subject;
use crate::image::Images;
use crate::input::Router;
use crate::manage::Manage;
use crate::mouse::Mouse;
use crate::render::fit::{self, Chrome, Need, Rung};
use crate::sidebar;
use crate::theme::Theme;
use crossterm::event::KeyEvent;
use kampr_client::{Client, Event, Managed};
use kampr_core::provider::{AgentStatus, Reflow};
use kampr_core::registry::PaneUpdate;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// How long a note sits in the status line before the line goes back to saying what is true.
const NOTE_LIFETIME: std::time::Duration = std::time::Duration::from_secs(5);

/// Rows one notch of the wheel moves. Three is what a terminal's own scrollback does, and the
/// wheel is aiming at the same surface here.
const WHEEL: u16 = 3;

/// The node clamps a reflow to this; below it a box is a sliver, not something to read.
const REFLOW_MIN_COLS: u16 = 10;

/// The most panes kampr tiles by itself.
const MOSAIC_MOST: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub theme: Theme,
    /// herdr chose the **local** keymap for `--remote` and gave the reason: local muscle memory
    /// beats remote config, so this is `ctrl+b` and copies herdr's whole table (#289). The
    /// escape hatch is to move it: a prefix kampr does not claim reaches the pane's own program
    /// untouched, which is as close as a cell-grid client gets to running the node's keymap —
    /// herdr's config is not on the wire and #296 measured that a client cannot read it back.
    pub prefix: KeyEvent,
    /// Opens the switcher with no prefix, in front of the pane. `alt+g` because a shell's line
    /// editor needs every easy `ctrl` chord (the web's `ctrl+k` is kill-line); `None` leaves it to
    /// the pane.
    pub goto: Option<KeyEvent>,
    /// Whether rung 2 of the fit ladder may write `CSI 8;rows;cols t` at all.
    pub resize: bool,
    /// Whether a pane this client is looking at is held at this terminal's own size for as long as
    /// it is open (ADR 0013). On, because this client is a desk; the operator turns it off per
    /// pane from the size menu, or for the process with `KAMPR_TUI_MATCH=0`.
    pub match_view: bool,
    /// herdr's `[ui.toast]`: how an agent off screen that needs the operator is said, and after
    /// how long.
    pub toast: crate::alert::Delivery,
    pub toast_delay: std::time::Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            theme: crate::theme::PHOSPHOR,
            prefix: crate::keymap::HERDR_PREFIX,
            goto: Some(crate::keymap::GOTO),
            resize: true,
            match_view: true,
            toast: crate::alert::Delivery::Terminal,
            toast_delay: std::time::Duration::from_secs(1),
        }
    }
}

impl Options {
    /// `KAMPR_TUI_SKIN=1` paints the pane's own 16 slots with kampr's Phosphor terminal skin
    /// instead of passing them through as ordinary SGR; `KAMPR_TUI_RESIZE=0` turns rung 2 of the
    /// fit ladder off; `KAMPR_TUI_PREFIX=ctrl+a` moves the prefix off `ctrl+b`;
    /// `KAMPR_TUI_GOTO=ctrl+k` moves the switcher's own chord and `off` gives it to the pane.
    pub fn from_env() -> Self {
        let on = |name: &str, default: bool| {
            std::env::var(name)
                .map(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
                .unwrap_or(default)
        };
        let alerts = crate::alert::Alerts::from_env();
        Self {
            theme: crate::theme::PHOSPHOR.skinned(on("KAMPR_TUI_SKIN", false)),
            prefix: std::env::var("KAMPR_TUI_PREFIX")
                .ok()
                .and_then(|name| chord_named(&name))
                .unwrap_or(crate::keymap::HERDR_PREFIX),
            goto: match std::env::var("KAMPR_TUI_GOTO").as_deref() {
                Ok("off") => None,
                Ok(name) => Some(chord_named(name).unwrap_or(crate::keymap::GOTO)),
                Err(_) => Some(crate::keymap::GOTO),
            },
            resize: on("KAMPR_TUI_RESIZE", true),
            match_view: on("KAMPR_TUI_MATCH", true),
            toast: alerts.delivery,
            toast_delay: alerts.delay,
        }
    }
}

impl Options {
    /// `tui.toml`'s keys under what this process was told: an environment variable is the nearer.
    fn keys(&self, file: Option<&toml::Value>) -> crate::keys::Keymap {
        use crate::keys::Chord;
        let mut keys = crate::keys::Keymap::configured(file);
        if self.prefix != crate::keymap::HERDR_PREFIX {
            keys.prefix = Chord::of(self.prefix);
        }
        if self.goto != Some(crate::keymap::GOTO) {
            keys.goto = self.goto.map(Chord::of);
        }
        keys
    }
}

fn chord_named(name: &str) -> Option<KeyEvent> {
    let (modifier, rest) = name.split_once('+')?;
    let mut chars = rest.chars();
    let ch = chars.next().filter(|_| chars.next().is_none())?;
    let modifiers = match modifier {
        "ctrl" => crossterm::event::KeyModifiers::CONTROL,
        "alt" => crossterm::event::KeyModifiers::ALT,
        _ => return None,
    };
    Some(KeyEvent::new(crossterm::event::KeyCode::Char(ch), modifiers))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Terminal,
    Conversation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Panes,
    Herd,
    /// Fleet runs, grouped by the fan-out that produced them. A separate screen rather than a
    /// section of the herd, because a fleet run is not on anybody's desk and the question it
    /// answers — how did they all go, and which one needs me — is not the herd's question.
    Fleet,
}

/// A link on screen, and the machine its pane is on.
pub(super) struct Offered {
    url: String,
    node: Option<String>,
}

/// A pane, and the grid a window is asking to hold it at.
pub(super) type Claim = (String, u16, u16);

/// Whose op an ack answers. Nothing on the ack says so: `id` names what an op created and a resize
/// creates nothing.
pub(super) enum Asker {
    Operator,
    Claim(Claim),
    Release,
    /// One search of one node, for one generation of the goto box's query.
    Search {
        generation: u64,
        place: crate::searches::Place,
    },
    History {
        node: String,
    },
    Away {
        since: i64,
        node: String,
        machine: String,
    },
    Summary {
        pane: String,
    },
    Pulls(pulls::About),
    Autos(autos::About),
}

pub(super) struct Acked {
    pub ack: Managed,
    pub asker: Asker,
    /// The node an op was about, where its ack does not name one: `native.resumable`'s, and a
    /// `native.resume`'s that is one of several.
    pub about: Option<String>,
}

pub struct App {
    pub(super) client: Arc<Client>,
    pub options: Options,
    pub router: Router,
    pub manage: Manage,
    pub find: crate::find::Find,
    switcher: crate::switcher::Switcher,
    admin: Option<crate::admin::Admin>,
    admin_area: ratatui::layout::Rect,
    hushing: admin::Hushing,
    pictures: crate::picture::Reader,
    alerts: crate::alert::Alerts,
    /// `notices.watch` has been sent on this connection.
    watching_notices: bool,
    autos_waiting: usize,
    /// The transcript's own search, which is a different history from the one `find` asks about.
    search: crate::convo::Search,
    pub mouse: Mouse,
    pub images: Images,
    pub convo: Convo,
    pub composer: crate::convo::Composer,
    pub declared: crate::convo::Declared,
    pub graphics: crate::graphics::Graphics,
    sheet: Option<crate::convo::Sheet>,
    pub sounds: crate::sound::Sounds,
    viewer: Option<media::Viewer>,
    awaited: Option<media::Awaited>,
    new_claude: Option<crate::headless::NewClaude>,
    new_muffit: Option<crate::muffit::NewMuffit>,
    /// What each node kept to resume after a reboot, the nodes asked on this socket with the mark each
    /// had then, and the records spent from here, which an answer on its way may still list.
    resumes: HashMap<String, Vec<crate::resume::Record>>,
    asked_resumes: HashMap<String, Option<u32>>,
    spent_resumes: HashSet<String>,
    pub layout: Layout,
    focus: Option<String>,
    last: Option<String>,
    pans: HashMap<String, fit::Pan>,
    scrolls: HashMap<String, u16>,
    /// The surface height (ring + live grid) as each pane last drew. A scroll held above the
    /// tail is an anchor on a row, and the anchor outlives the surface only if the growth of the
    /// tail is added to the scroll, because a scroll measured from the tail moves with it.
    totals: HashMap<String, u16>,
    /// The ring, decoded once per `scrollback` message rather than once per frame. Text shaping
    /// is the whole cost of a frame and an allocation per frame in the draw path is a
    /// regression however much cleaner it reads.
    rings: HashMap<String, Vec<Vec<kampr_term::Cell>>>,
    hidden: hidden::Hidden,
    views: HashMap<String, View>,
    sidebar_open: bool,
    prefs: crate::prefs::Prefs,
    /// The filters [`Self::prefs`] keeps, read, and the focus held until it is cleared (docs/30 §2).
    standing: Vec<crate::filter::Clause>,
    held: Vec<crate::filter::Clause>,
    searches: crate::searches::Searches,
    /// This client's own goto box to the nodes it asks, among everybody else's behind the same hub.
    ask_id: String,
    /// `history.list` by node, while `is:ended` is in force, and whether it has been asked.
    ended: HashMap<String, Vec<kampr_client::HistoryEntry>>,
    listing: bool,
    /// Panes opened from the archive, by their title: read-only, and open though not in the herd.
    archived: HashMap<String, String>,
    /// Where [`Self::prefs`] is kept, once this client has been told: a test's `App` writes
    /// nothing.
    remembered: Option<std::path::PathBuf>,
    /// The hub this machine's node is a peer of, while this client has no device on it.
    pairing: Option<crate::pairing::Pairing>,
    /// The herd to open instead of this one, once this loop has ended.
    switch: Option<kampr_client::Session>,
    route: Option<crate::route::Route>,
    watch: crate::route::Watch,
    /// The operator's own scroll of the sidebar, which the navigator's cursor clamps rather than
    /// owns — a list taller than its box is unreachable otherwise, and it routinely is.
    sidebar_top: usize,
    pick: usize,
    screen: Screen,
    board: board::Board,
    /// When each session was last looked at, from any device or, without a hub that says, this one.
    visits: HashMap<String, i64>,
    rests: crate::sections::Rests,
    /// The hub has said what it keeps, on this connection.
    told_visits: bool,
    /// When the session being opened had been looked at before that.
    unread: Option<i64>,
    sections: crate::sections::Sections,
    zoomed: bool,
    /// Kampr's own mosaic, when the operator has assembled one: independent `observe` streams
    /// that may come from different sessions on different hosts. Empty means the focused pane's
    /// tab, which is the herdr-shaped default.
    pinned: Vec<String>,
    tiling: crate::mosaic::Tiling,
    /// The mosaic this desk was left showing, until the herd says which of its panes are there.
    resuming: Option<crate::layouts::Layout>,
    /// When the mosaic last changed, until it is kept.
    moved: Option<std::time::Instant>,
    overlay: Option<overlay::Overlay>,
    rung: Option<Rung>,
    fitted: Option<(Need, (u16, u16))>,
    note: String,
    noted: std::time::Instant,
    /// A **detected** URL, waiting for the operator to say so. Pane output is
    /// attacker-influenceable, so nothing here is navigated on a click.
    offered: Option<Offered>,
    port: Option<ports::Opening>,
    kept: crate::kept::Kept<Vec<kampr_client::AwayAgent>>,
    pulls: crate::pulls::Held,
    opener: fn(&str) -> bool,
    /// This terminal is at the far end of an ssh, where a browser would open for nobody.
    remote: bool,
    copying: Option<crate::copy::Cursor>,
    clipboard: Option<String>,
    watching: HashSet<String>,
    /// Finishes told to the node on this connection, so a node too old for `done.read` is not told
    /// again on every herd frame.
    told: HashSet<(String, Option<String>)>,
    /// The pane this client is holding at its own window's size, and the size it asked for.
    ///
    /// Set when the node *answers*, never when the ask goes out. A claim is `pane.size` and it can
    /// be refused — herdr allows one controller at a time and refuses the second outright (#21) —
    /// and a refusal remembered as a hold is a window that will never ask again, because the only
    /// thing that would make it ask is the size it believes it already got.
    matching: Option<Claim>,
    /// The claim this window has out and has not been answered about, so that a redraw a
    /// millisecond later does not ask a second time.
    asking: Option<Claim>,
    /// A claim the node refused [`MATCH_TRIES`] times. Kept until the window or the pane moves,
    /// because a claim that is being refused is a pane something else is holding, and asking every
    /// [`MATCH_SETTLE`] for ever is a hot loop against herdr rather than a recovery.
    declined: Option<(Claim, u8)>,
    /// A hold the node said somebody else took. Not asked for again until the window or the pane
    /// moves, because asking at once is two viewers taking the pane from each other for ever.
    lost: Option<Claim>,
    /// What the window most recently measured, and when it settled there. A drag is hundreds of
    /// sizes and each claim is a `herdr terminal session control` child, so the size has to hold
    /// still before it is asked for.
    settling: Option<((String, u16, u16), std::time::Instant)>,
    /// Panes the operator has turned matching off for, session-local. A pane is added by the
    /// release the size menu sends, which is a real op rather than a switch with no wire behind it.
    unmatched: HashSet<String>,
    /// A drawn image is not in the buffer — its cells are `Skip` — so ratatui's diff has nothing
    /// to repaint them from and the pixels outlive the view. Tearing one down asks for a wipe.
    wipe: bool,
    /// Every `manage` ack, carried back from the task that awaited it. A successful op produces
    /// no frame the surface can otherwise see, so its notice would age out instead of resolving.
    acked: UnboundedSender<Acked>,
    acks: UnboundedReceiver<Acked>,
    keybinds: bool,
    help_top: usize,
    detail: Option<crate::docker::Detail>,
    files: Option<crate::files::Files>,
    saves: Option<std::path::PathBuf>,
    /// Browsers that were closed with something still being saved or sent.
    stowed_files: Vec<crate::files::Files>,
    /// The `docker.watch` the node is pushing to this client, and the last rid handed out.
    docker_watched: Option<u64>,
    docker_rids: u64,
    host: Option<crate::host::HostMenu>,
    /// The machine just moved, which the navigator stays on when the herd comes back reordered.
    moving: Option<String>,
    opening: Option<(String, std::time::Instant)>,
    quit: bool,
}

impl App {
    pub fn new(client: Arc<Client>, options: Options, images: Images) -> Self {
        let (acked, acks) = unbounded_channel();
        Self {
            client,
            options,
            router: Router::with(options.keys(None)),
            manage: Manage::new(),
            find: crate::find::Find::default(),
            switcher: crate::switcher::Switcher::default(),
            admin: None,
            admin_area: ratatui::layout::Rect::default(),
            hushing: None,
            pictures: crate::picture::system(),
            alerts: crate::alert::Alerts::new(options.toast, options.toast_delay),
            watching_notices: false,
            autos_waiting: 0,
            search: crate::convo::Search::default(),
            mouse: Mouse::new(),
            images,
            convo: Convo::new(),
            composer: crate::convo::Composer::default(),
            declared: crate::convo::Declared::default(),
            graphics: crate::graphics::Graphics::default(),
            sheet: None,
            sounds: crate::sound::Sounds::system(),
            viewer: None,
            awaited: None,
            new_claude: None,
            new_muffit: None,
            resumes: HashMap::new(),
            asked_resumes: HashMap::new(),
            spent_resumes: HashSet::new(),
            layout: Layout::default(),
            focus: None,
            last: None,
            pans: HashMap::new(),
            scrolls: HashMap::new(),
            totals: HashMap::new(),
            rings: HashMap::new(),
            hidden: hidden::Hidden::default(),
            views: HashMap::new(),
            sidebar_open: true,
            prefs: crate::prefs::Prefs::default(),
            standing: Vec::new(),
            held: Vec::new(),
            searches: crate::searches::Searches::default(),
            ask_id: format!("{:x}-{:x}", std::process::id(), unix_now()),
            ended: HashMap::new(),
            listing: false,
            archived: HashMap::new(),
            remembered: None,
            pairing: None,
            switch: None,
            route: None,
            watch: crate::route::Watch::default(),
            sidebar_top: 0,
            pick: 1,
            screen: Screen::Panes,
            board: board::Board::default(),
            visits: HashMap::new(),
            rests: Default::default(),
            told_visits: false,
            unread: None,
            sections: crate::sections::Sections::default(),
            zoomed: false,
            pinned: Vec::new(),
            tiling: crate::mosaic::Tiling::default(),
            resuming: None,
            moved: None,
            overlay: None,
            rung: None,
            fitted: None,
            note: String::new(),
            noted: std::time::Instant::now(),
            offered: None,
            port: None,
            kept: crate::kept::Kept::new("away.json"),
            pulls: crate::pulls::Held::default(),
            opener: open_url,
            remote: crate::sound::over_ssh(),
            copying: None,
            clipboard: None,
            watching: HashSet::new(),
            told: HashSet::new(),
            matching: None,
            asking: None,
            declined: None,
            lost: None,
            settling: None,
            unmatched: HashSet::new(),
            wipe: false,
            acked,
            acks,
            keybinds: false,
            help_top: 0,
            detail: None,
            files: None,
            saves: None,
            stowed_files: Vec::new(),
            docker_watched: None,
            docker_rids: 0,
            host: None,
            moving: None,
            opening: None,
            quit: false,
        }
    }

    pub fn read_pictures_with(&mut self, reader: crate::picture::Reader) {
        self.pictures = reader;
    }

    pub fn client(&self) -> &Arc<Client> {
        &self.client
    }

    pub fn quitting(&self) -> bool {
        self.quit
    }

    pub fn remember_in(&mut self, config_dir: std::path::PathBuf) {
        self.prefs = crate::prefs::Prefs::load(&config_dir);
        self.kept.load(&config_dir);
        self.pulls.load(&config_dir);
        self.read_standing();
        self.read_focus();
        self.read_theme();
        if self.client.state().connected {
            self.adopt_visits();
        }
        self.resuming = self.prefs.mosaic.get(&self.origin()).cloned();
        self.router = Router::with(self.options.keys(self.prefs.keys.as_ref()));
        self.convo.launch_keys = self.router.keys.keys("open-launched");
        self.convo.swap_keys = self.router.keys.swapping();
        let unread = self.prefs.problems.iter().map(|why| format!("tui.toml · {why}"));
        let keys = &self.router.keys.problems;
        let keys = keys.iter().map(|why| format!("tui.toml [keys] · {why}"));
        let problems: Vec<String> = unread.chain(keys).collect();
        if let Some(first) = problems.first() {
            let more = match problems.len() {
                1 => String::new(),
                n => format!(" · {} more in the help", n - 1),
            };
            self.note(format!("{first}{more}"));
        }
        if let Some(mine) = self.prefs.toast {
            self.alerts.adopt(mine);
        }
        self.remembered = Some(config_dir);
    }

    fn keep_prefs(&mut self) {
        if let Some(dir) = &self.remembered
            && let Err(e) = self.prefs.save(dir)
        {
            self.note(format!("could not remember that · {e}"));
        }
    }

    pub fn list(&mut self, listing: sidebar::Listing) {
        self.prefs.list = listing;
        self.keep_prefs();
    }

    fn origin(&self) -> String {
        self.client.session().origin.clone()
    }

    pub fn recent(&self) -> Vec<String> {
        self.prefs.recent(&self.origin()).to_vec()
    }

    pub fn offer_hub(&mut self, hub: kampr_client::HubOffer) {
        self.pairing = Some(crate::pairing::Pairing::new(hub));
    }

    /// The herd to open next, once this loop is over, and the route it is on.
    pub fn switching(&mut self) -> Option<(kampr_client::Session, Option<crate::route::Route>)> {
        self.switch.take().map(|next| (next, self.route.take()))
    }

    pub fn route(&mut self, route: Option<crate::route::Route>) {
        if let Some(route) = route.as_ref().filter(|route| route.refused) {
            self.offer_hub(route.offer());
            self.note(format!(
                "{} no longer accepts this device — pair again",
                route.hub_name()
            ));
        } else if let Some(route) = route.as_ref().filter(|route| !route.on_hub()) {
            self.note(format!(
                "{} is unreachable — showing this machine",
                route.hub_name()
            ));
        }
        self.route = route;
    }

    fn go(&mut self, next: kampr_client::Session) {
        self.switch = Some(next);
        self.quit = true;
    }

    pub(super) fn follow_route(&mut self) {
        let connected = self.client.connected();
        let Some(route) = self.route.as_mut() else {
            return;
        };
        if let crate::route::Step::Go(next) = self.watch.step(route, connected) {
            self.go(next);
        }
    }

    /// A token the node turned away. Behind a hub, this machine's herd is what is left, and the
    /// hub is offered for pairing again; anywhere else the offer is made where the operator is.
    fn refused(&mut self, origin: &str) {
        if let Some(route) = self.route.as_mut().filter(|route| route.on_hub()) {
            route.refused = true;
            let local = route.fall_back();
            self.go(local);
            return;
        }
        if self.pairing.is_some() {
            return;
        }
        let session = self.client.session().clone();
        match (&session.via, &self.remembered) {
            (kampr_client::Via::Profile { name }, Some(config_dir)) => {
                self.offer_hub(kampr_client::HubOffer {
                    name: name.clone(),
                    address: session.address(),
                    config_dir: config_dir.clone(),
                });
                self.note(format!("{name} no longer accepts this device — pair again"));
            }
            _ => self.note(format!(
                "{origin} no longer accepts this device — run kampr again"
            )),
        }
    }

    pub(super) fn hub_row(&self) -> Option<sidebar::Hub<'_>> {
        if let Some(pairing) = &self.pairing {
            return Some(sidebar::Hub::Pair(pairing.hub().name.as_str()));
        }
        let route = self.route.as_ref().filter(|route| !route.on_hub())?;
        Some(sidebar::Hub::Away(match &route.hub.via {
            kampr_client::Via::Profile { name } => name.as_str(),
            kampr_client::Via::LocalNode { node_name, .. } => node_name.as_str(),
        }))
    }

    /// Every pane a click could open: with nothing typed the next one that needs the operator, so
    /// that enter alone goes there; then the ones last visited, the way tmux's last-session is
    /// one key, then the triage order so the rest of an empty query is the queue; then every
    /// container, whose pick opens its panel.
    pub(super) fn switch_items(&self) -> Vec<crate::switcher::Item> {
        if self.switcher.commanding() {
            return self
                .router
                .keys
                .commands()
                .filter(|(bind, ..)| {
                    use crate::keymap::{Action, Bind};
                    match bind {
                        Bind::Do(Action::Pulls) => self.lists_pulls(),
                        Bind::Do(Action::Automations) => self.offers_autos(),
                        _ => true,
                    }
                })
                .map(|(bind, name, keys)| crate::switcher::Item {
                    to: crate::switcher::Pick::Run(bind),
                    name: name.replace('-', " "),
                    place: keys,
                    mark: crate::switcher::Mark::Command,
                    hidden: false,
                })
                .collect();
        }
        let asked = crate::filter::parse(self.switcher.query());
        let in_force = self.in_force();
        let recent = self.recent();
        let next = match self.switcher.query().is_empty() {
            true => self.next_waiting(),
            false => None,
        };
        let state = self.client.state();
        let herd = &state.herd;
        let machine = |node: &str| {
            herd.node(node)
                .map_or(crate::filter::Machine::named(""), crate::filter::Machine::of)
        };
        let wanted = |subject: &Subject<'_>| {
            asked
                .as_ref()
                .is_none_or(|clauses| crate::filter::admits(clauses, subject))
        };
        let hidden = |subject: &Subject<'_>| !crate::filter::admits(&in_force, subject);
        let mut panes: Vec<&kampr_core::wire::PaneEntry> = next
            .iter()
            .chain(&recent)
            .filter(|pane| self.focus.as_deref() != Some(pane.as_str()))
            .filter_map(|pane| herd.pane(pane))
            .collect();
        panes.extend(sidebar::triage(herd));
        panes.extend(
            herd.panes
                .iter()
                .filter(|p| p.agent.is_none() && p.fleet.is_none()),
        );
        let mut seen = HashSet::new();
        panes.retain(|p| seen.insert(p.id.as_str()));
        let mut items = asked
            .as_deref()
            .map(|clauses| self.filter_offers(clauses))
            .unwrap_or_default();
        items.extend(
            panes
                .into_iter()
                .filter(|p| herd.node(&p.node_id).is_none_or(|n| n.is_serving()))
                .filter_map(|p| {
                    let node = machine(&p.node_id);
                    let subject = Subject::Pane {
                        entry: p,
                        machine: node,
                    };
                    wanted(&subject).then(|| crate::switcher::Item {
                        to: crate::switcher::Pick::Pane(p.id.clone()),
                        name: sidebar::row_name(p, false),
                        place: match p.workspace.as_deref().or(p.cwd.as_deref().map(sidebar::short)) {
                            Some(space) => format!("{space} · {}", node.name),
                            None => node.name.to_string(),
                        },
                        mark: crate::switcher::Mark::Agent(p.agent_status),
                        hidden: hidden(&subject),
                    })
                }),
        );
        if next.is_some()
            && let Some(first) = items.first_mut()
        {
            let why = match first.mark {
                crate::switcher::Mark::Agent(AgentStatus::Done) => "finished",
                _ => "needs you",
            };
            first.place = format!("{why} · {}", first.place);
        }
        for node in herd.ordered_nodes().into_iter().filter(|n| n.is_serving()) {
            let subject = Subject::Container {
                machine: crate::filter::Machine::of(node),
            };
            if !wanted(&subject) {
                continue;
            }
            for c in &node.containers {
                let compose: Vec<&str> = [c.project.as_deref(), c.service.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect();
                let mut place = vec![c.image.clone()];
                if !compose.is_empty() {
                    place.push(compose.join("/"));
                }
                place.push(node.name.clone());
                items.push(crate::switcher::Item {
                    to: crate::switcher::Pick::Container {
                        node: node.id.clone(),
                        id: c.id.clone(),
                    },
                    name: c.name.clone(),
                    place: place.join(" · "),
                    mark: crate::switcher::Mark::Container {
                        running: c.state == "running",
                    },
                    hidden: hidden(&subject),
                });
            }
        }
        drop(state);
        if asked.is_none() {
            match self.switcher.query().is_empty() && self.news().is_some() {
                true => items.insert(usize::from(next.is_some()).min(items.len()), self.away_item()),
                false => items.push(self.away_item()),
            }
            items.extend(self.lists_pulls().then(Self::pulls_item));
            items.extend(self.offers_autos().then(Self::autos_item));
            items.extend(self.found_items());
        }
        items
    }

    pub(super) fn open_pairing(&mut self) {
        if let Some(pairing) = self.pairing.as_mut() {
            pairing.open();
        }
    }

    pub(super) fn settle_pairing(&mut self) {
        let Some(pairing) = self.pairing.as_mut() else {
            return;
        };
        let config_dir = pairing.hub().config_dir.clone();
        match pairing.poll() {
            crate::pairing::Paired::Waiting => {}
            crate::pairing::Paired::Failed(why) => self.note(why),
            crate::pairing::Paired::Ready(hub) => {
                let here = self.client.session().clone();
                let next = match self.route.as_mut() {
                    Some(route) => route.paired(hub),
                    None if matches!(here.via, kampr_client::Via::LocalNode { .. }) => {
                        self.route = Some(crate::route::Route::new(hub.clone(), here, config_dir));
                        hub
                    }
                    None => hub,
                };
                self.pairing = None;
                self.go(next);
            }
        }
    }

    /// Everything the node said, routed to the surface that owns it.
    ///
    /// **`caps` is asked for on every greeting**, because the agent kinds and the named sessions
    /// arrive only in its answer and a menu that never got one hides those rows for the wrong
    /// reason. **`Disconnected` reaches the conversation**, because `pending` is published on a
    /// blocked-state edge: the node's first attempt at a pane that is still blocked carries
    /// nothing, so a question kept across a reconnect is answered into a pane with nothing
    /// matching to answer it.
    pub fn absorb(&mut self, event: &Event) {
        match event {
            Event::Prefs { greeting: true } => {
                self.adopt_prefs();
                self.adopt_visits();
                self.refocus();
                self.sync_watches();
                self.watch_alerts();
                self.ask_resumes();
                self.ask_hushed();
                self.follow_workers();
            }
            Event::Herd => {
                self.hidden.counted(&self.client.state().herd.panes);
                self.follow_moved();
                self.prune_mosaic();
                self.follow_sections();
                self.refocus();
                self.sync_watches();
                self.watch_alerts();
                self.ask_resumes();
            }
            Event::Visits => self.visits_told(),
            Event::Refused { origin } => self.refused(origin),
            Event::HoldLost { pane } => {
                if self.matching.as_ref().is_some_and(|(held, _, _)| held == pane) {
                    self.lost = self.matching.take();
                }
            }
            Event::Connected(_) => {
                self.client.request_caps();
                self.docker_reconnected();
            }
            Event::Disconnected { reason } => {
                // **The lease went with the socket** (ADR 0013 point 1): the node let it go and
                // put the pane back the moment this client stopped answering. Remembering it here
                // is what stopped the reconnect asking again — [`Self::matching_step`] declines a
                // target it believes it already holds — so a desk-sized window came back showing
                // the pane at its own geometry, with the strip saying it was held and the menu
                // offering to stop a hold nobody had.
                self.matching = None;
                self.told.clear();
                self.told_visits = false;
                self.asked_resumes.clear();
                self.spent_resumes.clear();
                self.asking = None;
                self.declined = None;
                self.settling = None;
                self.pulls_lost();
                self.autos_lost();
                self.notices_lost();
                self.note(reason.clone());
                self.convo.absorb(event);
                self.absorb_declared(event);
                self.settle_answers();
                self.unanswered(None);
                self.pictures_lost(None);
            }
            // Not a second greeting: only the write affordances move, and they are gated on the
            // live role rather than on the one the greeting carried. A modal collecting an op a
            // demoted device can no longer send is closed rather than left to be refused.
            Event::Role(role) => {
                if !role.writes() {
                    self.manage.close();
                    self.shut_files();
                }
                self.note(format!("this device is now {}", role.as_str()));
            }
            Event::Error(failure) if self.beside_the_point(failure) || self.refuses_follow(failure) => {}
            Event::Error(failure) => {
                self.note(failure.message.clone());
                self.manage.observe(event);
                if let (Some(pane), "not_writer" | "node_offline") =
                    (failure.pane.as_deref(), failure.code.as_str())
                {
                    self.unanswered(Some(pane));
                    self.pictures_lost(Some(pane));
                }
            }
            Event::Found {
                pane,
                query,
                matches,
                total,
                current,
            } => {
                self.find.found(pane, query, matches.clone(), *total, *current);
                // Landing on the first hit is the search: a result list nobody is taken to is a
                // notice, and `/` in every pager this borrows from moves the view.
                if let Some(from_bottom) = self.find.at(pane) {
                    self.show_match(pane, from_bottom);
                }
            }
            Event::Notice(note) => self.noticed(note),
            Event::Pasted(answer) => self.picture_answered(answer),
            Event::Copied(copied) => self.program_copied(copied),
            Event::Grid {
                pane,
                update: PaneUpdate::Reset { .. },
            } => self.graphics.reset(pane, &mut self.images),
            Event::Docker(frame) => self.docker_pushed(frame),
            Event::Managed(_) | Event::Caps(_) => self.manage.observe(event),
            Event::Scrollback { pane, .. } => self.absorb_ring(pane),
            Event::ConvoFound {
                pane,
                query,
                matches,
                total,
            } => {
                self.search.found(pane, query, matches.clone(), *total, true);
                self.aim_at_match(&pane.clone());
            }
            Event::ConvoUpdate { .. } => {
                self.convo.absorb(event);
                self.absorb_declared(event);
                self.ask_thoughts_again(event);
                self.rest_follows(event);
            }
            Event::ConvoHeard { .. } => self.absorb_declared(event),
            Event::Convo(_)
            | Event::ConvoTurn { .. }
            | Event::ConvoFacets { .. }
            | Event::ConvoComposer { .. }
            | Event::ClaudeHooks(_)
            | Event::Pending(_) => {
                self.convo.absorb(event);
                self.settle_answers();
                self.ask_thoughts_again(event);
                self.rest_follows(event);
                // **The walk to a hit is pages arriving one at a time.** A turn forty back is in
                // a page this client has never held, and asking for the next one only as the last
                // lands is what keeps the walk bounded by the transcript rather than by a loop.
                if let Event::Convo(page) = event
                    && let Some(before) = self.convo.walking(&page.pane)
                {
                    self.client.convo_load(&page.pane, Some(&before));
                }
                if let Event::Convo(page) = event {
                    self.stand_on_match(&page.pane);
                }
            }
            _ => {}
        }
    }

    fn on_screen(&self) -> Vec<String> {
        match self.screen {
            Screen::Panes if self.files.is_none() => self.mosaic(),
            _ => Vec::new(),
        }
    }

    /// The toasts that are due, said by the caller: the loop owns the terminal's output, and a test
    /// reads them here instead.
    pub fn toasts(&mut self) -> Vec<crate::alert::Toast> {
        let on_screen = self.on_screen();
        self.alerts.due(&on_screen)
    }

    pub fn raise(&self, toast: &crate::alert::Toast) {
        self.alerts.raise(toast);
    }

    /// What this client sent its own terminal for a program's pictures, freed on the way out.
    pub fn release_graphics(&mut self) {
        self.graphics.release();
        let _ = self.graphics.flush(&mut std::io::stdout().lock());
    }

    /// Whether the terminal has to be wiped before the next frame.
    pub fn wiping(&mut self) -> bool {
        std::mem::take(&mut self.wipe)
    }

    /// The pixels of a drawn image are not in the buffer, so a view that stops drawing one has to
    /// take them down itself.
    fn teardown(&mut self) {
        if self.images.drawn() == 0 && self.graphics.drawn() == 0 {
            return;
        }
        self.images.clear();
        self.graphics.clear();
        self.wipe = true;
    }

    /// The size this client is holding `pane` at, if it is holding it at all.
    pub fn matched(&self, pane: &str) -> Option<(u16, u16)> {
        self.matching
            .as_ref()
            .filter(|(held, _, _)| held == pane)
            .map(|(_, cols, rows)| (*cols, *rows))
    }

    pub fn rung(&self) -> Option<&Rung> {
        self.rung.as_ref()
    }

    fn settle_answers(&mut self) {
        let convo = &self.convo;
        self.composer.settle(|pane, answering| {
            convo.pending(pane).is_some_and(|p| {
                p.id == answering.id
                    && p.options
                        .iter()
                        .any(|o| (o.text || answering.form.is_some()) && o.key == answering.key)
            })
        });
    }

    pub fn note(&mut self, text: impl Into<String>) {
        self.note = text.into();
        self.noted = std::time::Instant::now();
    }

    /// The terminal changed shape, so whatever the ladder decided was decided about a window
    /// that is no longer there.
    pub fn rethink_fit(&mut self) {
        self.fitted = None;
    }

    pub fn clicked(&mut self, click: crate::mouse::Click) {
        use crate::mouse::Click;
        if self.admin_clicked(&click) {
            return;
        }
        match click {
            Click::None => {}
            Click::Focus(pane) => {
                self.focus(pane);
                self.open(Screen::Panes);
            }
            Click::Tab(tab) => self.open_tab(&tab),
            Click::Order => self.list(self.prefs.list.flip()),
            Click::Goto => self.open_goto(),
            Click::News => self.open_away(),
            Click::Automations => self.open_autos(),
            Click::Go(crate::switcher::Pick::Everywhere) => self.toggle_everywhere(),
            Click::Go(to) => {
                self.switcher.close();
                self.go_to(to);
            }
            Click::Dismiss => {
                self.overlay_dismiss();
                self.switcher.close();
                self.manage.close();
            }
            Click::Choose(i) if self.overlay.is_some() && !self.manage.active() => self.overlay_choose(i),
            Click::Choose(i) => {
                let went = self.manage.choose(i);
                self.manage_went(went);
            }
            Click::Pair => self.open_pairing(),
            Click::OpenHerd => self.open(Screen::Herd),
            Click::Drawer => self.toggle_sidebar(),
            Click::Swap => self.toggle_view(),
            Click::Kept(id) => self.run_kept(&id),
            Click::New => self.begin_manage(crate::keymap::Action::NewWorkspace),
            Click::Answer { pane, key, id } => self.press(&pane, &key, id),
            Click::Submit { pane, id } => self.submit(&pane, id.as_deref()),
            Click::Hooks { pane, act } => self.hooks(&pane, act),
            Click::Save { pane, id } => self.open_attachment(&pane, &id),
            Click::Touch { pane, spot } => {
                if self.focus.as_deref() != Some(pane.as_str()) {
                    self.focus(pane.clone());
                }
                self.touch(&pane, &spot);
            }
            Click::Sound(knob) => self.turn(knob),
            Click::Passthrough { pane, text } => {
                let modes = self.client.state().herd.pane(&pane).and_then(|e| e.modes);
                if crate::mouse::hears_reports(modes) {
                    self.client.typed(&pane, &text);
                }
            }
            Click::ArmedWheel { pane, up, cell, text } => {
                let modes = self.client.state().herd.pane(&pane).and_then(|e| e.modes);
                match crate::mouse::hears_reports(modes) {
                    true => {
                        self.client.typed(&pane, &text);
                    }
                    false => self.wheel(Some(pane), up, Some(cell)),
                }
            }
            Click::Wheel { pane, up, cell } => self.wheel(pane, up, cell),
            Click::Menu(menu) => self.context_menu(menu),
            Click::Divide { divider, to } => self.divide(divider, to),
            Click::Edge { width, done } => self.edge(width, done),
            Click::Sidebar(hit) => self.hit(hit),
            Click::Unfilter(term) => self.unfilter(term),
            Click::Port(node, port) => self.open_port(kampr_client::forward::Target::front_page(node, port)),
            Click::Files(col, row) => self.with_files(|files| files.click(col, row)),
            Click::FilesDrag(row) => self.with_files(|files| files.drag(row)),
            Click::FilesWheel(up) => self.with_files(|files| files.wheel(up)),
        }
    }

    /// The right button opened a menu about the thing under the pointer. **Silent when there is
    /// nothing to offer** — a read-only device, a node that does not claim `manage` — because a
    /// right-click is an exploratory gesture rather than an op the operator asked for, and a note
    /// on every stray one is noise the keyboard path is the right place for.
    fn context_menu(&mut self, menu: crate::mouse::Menu) {
        use crate::mouse::Menu;
        let state = self.client.state();
        let (target, pane) = match &menu {
            Menu::Pane(pane) => (crate::manage::Target::Pane, Some(pane.clone())),
            Menu::Space(pane) => (crate::manage::Target::Space, Some(pane.clone())),
            // The strip carries a tab id and the ops carry it too, but the entry a menu is built
            // from is a pane's: the tab's own name and its workspace are only ever read off one.
            Menu::Tab(tab) => (
                crate::manage::Target::Tab,
                state
                    .herd
                    .panes
                    .iter()
                    .find(|p| p.tab_id.as_deref() == Some(tab.as_str()))
                    .map(|p| p.id.clone()),
            ),
        };
        let Some(pane) = pane else { return };
        let caps = state.caps();
        self.manage.context(target, &state.herd, &pane, &caps, state.role);
    }

    /// The wheel over kampr's own surfaces. Whichever of the two a pane is showing moves; the
    /// other one does not, which is the same rule the keyboard already follows.
    fn wheel(&mut self, pane: Option<String>, up: bool, cell: Option<(u16, u16)>) {
        let Some(pane) = pane else {
            self.sidebar_top = match up {
                true => self.sidebar_top.saturating_sub(WHEEL as usize),
                false => self.sidebar_top.saturating_add(WHEEL as usize),
            };
            return;
        };
        if self.view(&pane) == View::Conversation
            && self.convo.has(&pane)
            && self.convo.wheel(&pane, up, WHEEL as usize)
        {
            self.teardown();
            if let Some(more) = up.then(|| self.convo.wheel_past(&pane)).flatten() {
                self.load(&pane, more);
            }
            return;
        }
        // Nothing above the viewport for kampr to move into: the program has the alternate screen
        // and herdr keeps no ring behind one (#387), so the notch is the program's. A ring under a
        // program that holds the screen is the shell from before it, and the notch is still its.
        let ringed = self.rings.get(&pane).is_some_and(|ring| !ring.is_empty());
        let sent = {
            let state = self.client.state();
            let entry = state.herd.pane(&pane);
            let agent = entry.and_then(|e| e.agent.as_deref());
            let cmd = entry.and_then(|e| e.cmd.as_deref());
            let modes = entry.and_then(|e| e.modes);
            let hidden = entry.is_some_and(|e| self.hidden.behind(e, std::time::Instant::now()));
            cell.filter(|_| !ringed || crate::mouse::beats_the_ring(agent, cmd, modes, hidden))
                .and_then(|cell| crate::mouse::handoff(agent, cmd, modes, up, cell, WHEEL))
        };
        if let Some(text) = sent
            && self.writes()
        {
            self.client.typed(&pane, &text);
            return;
        }
        if !ringed {
            return;
        }
        let at = self.scrolls.entry(pane).or_default();
        *at = match up {
            true => at.saturating_add(WHEEL),
            false => at.saturating_sub(WHEEL),
        };
    }

    pub(super) fn load(&mut self, pane: &str, more: crate::convo::More) {
        match more {
            crate::convo::More::Pane(before) => self.client.convo_load(pane, Some(&before)),
            crate::convo::More::Launched { id, before } => self.client.convo_sub(pane, &id, Some(&before)),
        };
    }

    /// Clamped by the draw, which is the only place that knows how tall the panel came out.
    pub(super) fn scroll_help(&mut self, by: i32) {
        self.help_top = self.help_top.saturating_add_signed(by as isize);
    }

    /// A machine's herdr going is news only over one of its own panes.
    fn beside_the_point(&self, failure: &kampr_client::Failure) -> bool {
        let Some(node) = failure.node.as_deref() else {
            return false;
        };
        let state = self.client.state();
        let on_it = self
            .focus
            .as_deref()
            .and_then(|pane| state.herd.pane(pane))
            .is_some_and(|pane| pane.node_id == node && pane.provider.is_none());
        failure.code == "herdr_unavailable" && failure.pane.is_none() && !on_it
    }

    /// The first sidebar row on screen: the operator's own scroll, clamped to the list and then to
    /// wherever the navigator's cursor is, so walking off the bottom of the box brings the box.
    pub(super) fn sidebar_view(&mut self, rows: usize, height: usize, selected: Option<usize>) -> usize {
        let last = rows.saturating_sub(height);
        let mut top = self.sidebar_top.min(last);
        if let Some(pick) = selected.filter(|pick| *pick < rows) {
            top = top.min(pick);
            top = top.max((pick + 1).saturating_sub(height));
        }
        self.sidebar_top = top;
        top
    }

    fn open(&mut self, screen: Screen) {
        self.shut_drawer();
        self.shut_files();
        if self.screen == screen {
            return;
        }
        self.teardown();
        self.screen = screen;
    }

    /// The bytes of an attachment this terminal will not draw, written where the operator can
    /// find them. Only a picture that has actually landed has anything to write.
    fn save(&mut self, pane: &str, id: &str) {
        let Some(name) = self
            .images
            .offer(pane, id)
            .filter(|offer| offer.ready)
            .map(|offer| offer.name.unwrap_or(id).to_string())
        else {
            self.note("nothing has landed for that attachment");
            return;
        };
        let to = downloads().join(sanitise(&name));
        match self.images.save(pane, id, &to) {
            Ok(()) => self.note(format!("saved {}", to.display())),
            Err(e) => self.note(format!("could not save it · {e}")),
        }
    }

    pub fn picked_row(&self) -> Option<usize> {
        (self.router.mode() == crate::keymap::Mode::Navigate)
            .then(|| self.pick.checked_sub(self.sidebar_top))
            .flatten()
    }

    pub fn focused(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    pub fn pinned(&self) -> &[String] {
        &self.pinned
    }

    fn writes(&self) -> bool {
        self.client.state().role.writes()
    }

    /// The per-pane view choice lives in `prefs`, so it follows the operator between machines.
    /// A pane with none opens on the **terminal**, whatever it is running.
    pub fn adopt_prefs(&mut self) {
        let stored: Vec<(String, String)> = {
            let state = self.client.state();
            state
                .prefs
                .iter()
                .filter_map(|(pane, blob)| Some((pane.clone(), blob.get("view")?.as_str()?.to_string())))
                .collect()
        };
        for (pane, view) in stored {
            let view = match view.as_str() {
                "conversation" => View::Conversation,
                _ => View::Terminal,
            };
            self.views.insert(pane, view);
        }
        let armed: Vec<String> = {
            let state = self.client.state();
            state
                .prefs
                .iter()
                .filter(|(_, blob)| blob.get("mouse").and_then(|m| m.as_bool()) == Some(true))
                .map(|(pane, _)| pane.clone())
                .collect()
        };
        for pane in armed {
            self.mouse.set_passthrough(&pane, true);
        }
    }

    /// **The terminal is what a terminal client opens on.** This used to open an agent pane on its
    /// conversation, which is what a phone wants and not what somebody who typed `kampr` into a
    /// shell does: a client that answers a terminal with a transcript is a worse herdr. The
    /// conversation is one keystroke away — `alt+v` — and the choice sticks per pane.
    pub fn view(&self, pane: &str) -> View {
        if !self.has_terminal(pane) {
            return View::Conversation;
        }
        // Its keys would go to a reply box nobody can see.
        if !self.converses(pane) {
            return View::Terminal;
        }
        self.views.get(pane).copied().unwrap_or(View::Terminal)
    }

    /// The **adapter** half, not the transcript half: a `claude` that opened a minute ago has no
    /// file on disk yet and is exactly the session somebody is about to talk to.
    pub(super) fn converses(&self, pane: &str) -> bool {
        self.convo.has(pane)
            || self
                .client
                .state()
                .herd
                .pane(pane)
                .is_some_and(|entry| entry.converses)
    }

    pub fn has_terminal(&self, pane: &str) -> bool {
        if kampr_client::history::is_past(pane) {
            return false;
        }
        self.client
            .state()
            .herd
            .pane(pane)
            .is_none_or(crate::kind::has_terminal)
    }

    /// The panes on screen: every pane of the focused pane's tab, which is kampr's own mosaic —
    /// a client-side arrangement of independent `observe` streams, not `manage`'s `pane.split`.
    pub fn mosaic(&self) -> Vec<String> {
        let Some(focus) = self.focus.clone() else {
            return Vec::new();
        };
        if self.zoomed {
            return vec![focus];
        }
        if self.pinned.contains(&focus) {
            return self.pinned.clone();
        }
        let state = self.client.state();
        let Some(entry) = state.herd.pane(&focus) else {
            return vec![focus];
        };
        if let Some(group) = entry.tile.as_ref().map(|t| t.group.clone()) {
            return state
                .herd
                .panes
                .iter()
                .filter(|p| p.tile.as_ref().is_some_and(|t| t.group == group))
                .map(|p| p.id.clone())
                .collect();
        }
        let tab = entry.tab_id.clone();
        match tab {
            Some(tab) => state
                .herd
                .panes
                .iter()
                .filter(|p| p.tab_id.as_deref() == Some(tab.as_str()))
                .map(|p| p.id.clone())
                .collect(),
            None => vec![focus],
        }
    }

    /// The panes drawn and how: a tree that holds every one of them is laid out as its keeper
    /// has it, and anything else — a pinned mosaic, a zoom, a tab from a node that sends no tree —
    /// is tiled by count, four at most.
    pub(super) fn shape(&self) -> (Vec<String>, crate::mosaic::Shape) {
        use crate::mosaic::Shape;
        let mut mosaic = self.mosaic();
        let tiles: Option<Vec<_>> = {
            let state = self.client.state();
            mosaic
                .iter()
                .map(|pane| state.herd.pane(pane).and_then(|p| p.tile.clone()))
                .collect()
        };
        if let Some(tiles) = tiles.filter(|t| t.len() > 1 && !self.zoomed && !self.pinning())
            && tiles.iter().all(|t| t.group == tiles[0].group)
        {
            let group = tiles[0].group.clone();
            let paths = tiles.into_iter().map(|t| t.path).collect();
            return (mosaic, Shape::Tree { group, paths });
        }
        mosaic.truncate(MOSAIC_MOST);
        let count = mosaic.len();
        (mosaic, Shape::Count(count))
    }

    /// Whether the operator's own mosaic is what is on screen. A pane outside it that is gone to
    /// is shown in its own tab, and the mosaic is there again on the way back to one of its panes.
    pub(super) fn pinning(&self) -> bool {
        !self.zoomed && self.focus.as_ref().is_some_and(|f| self.pinned.contains(f))
    }

    pub fn refocus(&mut self) {
        self.resume_mosaic();
        let alive = self
            .focus
            .as_ref()
            .is_some_and(|id| self.archived.contains_key(id) || self.client.state().herd.pane(id).is_some());
        if alive {
            return;
        }
        let recent = self.recent();
        let pick = {
            let state = self.client.state();
            let herd = &state.herd;
            recent
                .into_iter()
                .find(|pane| herd.pane(pane).is_some())
                .or_else(|| sidebar::triage(herd).first().map(|p| p.id.clone()))
                .or_else(|| {
                    herd.panes
                        .iter()
                        .find(|p| p.fleet.is_none())
                        .map(|p| p.id.clone())
                })
        };
        if let Some(pick) = pick {
            self.focus(pick);
        }
    }

    /// **A focus is a subscription change**, because [`Self::mosaic`] is the focused pane's tab.
    /// Nothing else was saying so: only the greeting and a `herd` frame restated the watches, and
    /// an agent pane hid it by churning its status until one arrived. A shell at its prompt makes
    /// no herd traffic at all and sat on "waiting for the first frame" for ever.
    ///
    /// Unconditional, including on the pane that is already focused, so a caller that moved the
    /// mosaic some other way — pinning a second pane beside this one — is covered by focusing into
    /// it rather than by remembering to say so twice.
    fn focus(&mut self, pane: String) {
        if let Some(title) = self.ended_title(&pane) {
            self.archived.insert(pane.clone(), title);
        }
        if self.focus.as_deref() != Some(pane.as_str()) {
            self.teardown();
            self.last = self.focus.take();
            let origin = self.origin();
            if self.prefs.viewed(&origin, &pane) {
                self.keep_prefs();
            }
            let last = self.last.clone();
            self.opened(last.as_deref(), &pane);
            self.focus = Some(pane);
            self.zoomed = false;
        }
        self.sync_watches();
    }

    /// A pane on the screen is a pane being read, so a finish in it is read. herdr's own `done` is
    /// left standing — clearing it takes a focus op, which is the operator's press at the desk —
    /// and the node is told instead, which is what takes it off every other device.
    fn read_on_screen(&mut self) {
        let on_screen = self.mosaic();
        let finished: Vec<(String, Option<String>)> = {
            let state = self.client.state();
            on_screen
                .into_iter()
                .filter_map(|pane| {
                    let entry = state.herd.pane(&pane)?;
                    (entry.agent_status == kampr_core::provider::AgentStatus::Done)
                        .then(|| (pane, entry.updated_at.clone()))
                })
                .collect()
        };
        for (pane, at) in finished {
            if self.told.insert((pane.clone(), at.clone())) {
                self.client.done_read(&pane, at.as_deref());
            }
        }
    }

    /// A watch is stated once and re-issued by the client on every reconnection, so this only
    /// has to say what has changed.
    pub fn sync_watches(&mut self) {
        let want: HashSet<String> = self.mosaic().into_iter().collect();
        let caps = self.client.state().caps();
        for pane in want.difference(&self.watching) {
            // One that went while nobody here watched was never taken back; the node says one that
            // still stands.
            self.convo.forget_question(pane);
            self.client.watch(pane, caps.scrollback, caps.conversation);
            self.hidden.opened(pane, std::time::Instant::now());
        }
        for pane in self.watching.difference(&want) {
            self.client.unwatch(pane);
        }
        self.watching = want;
        self.read_on_screen();
    }

    /// The size of the grid the node is sending for `pane`. The herd's `cols` is the PTY's, which is
    /// the grid's own unless the node is re-laying it at the width this client asked for; never the
    /// layout's rect, a width no row was ever wrapped at.
    pub fn need(&self, pane: &str) -> Option<Need> {
        let state = self.client.state();
        let (cols, rows) = state.pane(pane)?.geometry();
        let cols = match state.pane(pane)?.reflow() {
            Some(Reflow::On) => cols,
            _ => state.herd.pane(pane).and_then(|e| e.cols).unwrap_or(cols),
        };
        (cols > 0).then_some(Need { cols, rows })
    }

    /// docs/17 §3, by the phone's rule: a native shell wider than the box it is drawn in is re-laid
    /// at the box's width, rather than cropped and panned. Not an agent, which wraps its own lines
    /// at the PTY's width (#588), and not a pane this window holds at its own size, which is that
    /// size already. Called after every draw, since the box is only known once it is laid out; the
    /// client sends only a change.
    pub fn reflow_views(&mut self) {
        let mut wanted = Vec::new();
        for pane in &self.watching {
            let Some(inner) = self.layout.pane(pane).map(|placed| placed.inner) else {
                continue;
            };
            let focused = self.focus.as_deref() == Some(pane.as_str());
            let held = focused && self.matches(pane, inner.width, inner.height);
            let cols = {
                let state = self.client.state();
                state.herd.pane(pane).and_then(|entry| {
                    let native = entry.provider.as_deref() == Some("native") && entry.agent.is_none();
                    let narrower = entry.cols.is_some_and(|cols| inner.width < cols);
                    (native && narrower && !held && inner.width >= REFLOW_MIN_COLS).then_some(inner.width)
                })
            };
            wanted.push((pane.clone(), cols));
        }
        for (pane, cols) in wanted {
            self.client.reflow(&pane, cols);
        }
    }

    /// The fit ladder, climbed once per pane geometry and terminal size rather than per frame:
    /// rung 2 writes to the terminal, and writing it every tick would be a resize storm.
    pub fn fit(&mut self, display: &mut dyn fit::Display, need: Need, chrome: Chrome) {
        let Some(size) = display.cells() else { return };
        if self.fitted == Some((need, size)) {
            return;
        }
        self.fitted = Some((need, size));
        // **Not while this window is holding the pane at its own size, nor while it is waiting to
        // hear whether it got it.** The ladder's second rung asks the terminal to grow to the
        // pane; a matched pane is already the size of the terminal, so the two would take turns
        // for ever (ADR 0013). A claim is answered a round trip after it is sent, and a window
        // that treated that gap as "not holding anything" would climb the ladder inside it.
        let ask = self.options.resize && self.matching.is_none() && self.asking.is_none();
        let rung = fit::climb(display, need, chrome, ask);
        self.rung = Some(rung);
    }
}

/// Only what a terminal client has any business handing to a desktop opener. A harness declares
/// an OSC 8 URI, but so can anything else writing to that PTY, and `xdg-open` will happily give
/// an unknown scheme to whatever claims it.
pub fn navigable(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// **The gate lives here rather than at the call sites, because a call site forgot it.**
///
/// There were two ways in — a click, which checked the scheme, and `prefix o`, which did not — and
/// the unchecked one was the one the status line advertised. A pane declares its own OSC 8 URIs
/// and pane output is attacker-influenceable, so `file:///tmp/x.desktop` reached `xdg-open` on the
/// operator's own desktop for one keystroke the interface had just asked for. That is the
/// two-paths-one-gated shape #233 is named for, and the answer is one path.
pub fn open_url(url: &str) -> bool {
    if !navigable(url) {
        return false;
    }
    let opener = match cfg!(target_os = "macos") {
        true => "open",
        false => "xdg-open",
    };
    std::process::Command::new(opener)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

fn downloads() -> std::path::PathBuf {
    std::env::var_os("XDG_DOWNLOAD_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join("Downloads")))
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// The name rides on a transcript a harness wrote, so it names a file in one directory and never
/// a path.
fn sanitise(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(
            |c| match c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                true => c,
                false => '_',
            },
        )
        .collect();
    match cleaned.trim_matches('.').is_empty() {
        true => "attachment".to_string(),
        false => cleaned,
    }
}

pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
