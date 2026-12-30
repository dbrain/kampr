//! `kampr` as a terminal client of its own herd: herdr's shape and herdr's habits, over the
//! mesh, across every node at once.
//!
//! The event loop and the renderer are one unit — the loop calls the renderer every tick — and
//! everything else is a module it dispatches into: [`manage`], [`mouse`], [`image`] and
//! [`convo`], all of them reached through [`app::App`].

pub mod admin;
pub mod alert;
pub mod app;
pub mod asking;
pub mod autos;
pub mod away;

pub mod convo;
pub mod copy;
pub mod diff;
pub mod docker;
pub mod field;
pub mod files;
pub mod filter;
mod find;
pub mod graphics;
pub mod headless;
pub mod host;
pub mod image;
pub mod input;
pub mod kept;
pub mod keymap;
pub mod keys;
pub mod kind;
pub mod layouts;
pub mod manage;
pub mod mosaic;
pub mod mouse;
pub mod muffit;
pub mod pairing;
pub mod picture;
pub mod popup;
pub mod prefs;
pub mod program;
pub mod pulls;
pub mod render;
mod replace;
pub mod resume;
pub mod review;
pub mod route;
pub mod searches;
pub mod sections;
pub mod sidebar;
pub mod sound;
pub mod switcher;
pub mod syntax;
pub mod theme;
pub mod theme_picker;
pub mod token;

use app::{App, Options};
use crossterm::event::{EnableBracketedPaste, Event as Term, EventStream, KeyEvent, KeyEventKind};
use futures_util::StreamExt;
use kampr_client::{Client, Resolved, Session};
use ratatui::backend::Backend;
use render::fit::{Chrome, Display, Tty};
use std::sync::Arc;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(250);

pub async fn run(resolved: Resolved) -> anyhow::Result<()> {
    run_with(resolved, Options::from_env()).await
}

/// The modes this client turned on, and therefore the only ones it may turn off.
///
/// **The loop has six ways out and the reset used to sit on one of them** — the clean quit. Every
/// other exit, including the ordinary one where the node restarts and the event channel closes,
/// left the terminal reporting the mouse: `[<0;12;5M` at every click, for the life of that shell.
/// `ratatui::restore` cannot help, because it can only undo what `ratatui::init` did and these
/// modes are ours.
///
/// So it is a guard rather than a call. `Drop` runs on the clean path, on `?`, and while a panic
/// unwinds; the hook in [`arm_hook`] covers a panic that aborts instead. It resets only what it
/// armed, because a terminal that was never put in mouse mode must not be taken out of one — an
/// operator who runs kampr inside something else keeps that thing's modes.
pub struct Restore {
    paste: bool,
    keys: bool,
    mouse: bool,
    /// Where the reset goes. Stdout in the binary; a test hands it a buffer, because the whole
    /// claim here is about what `Drop` does and a test that called `emit` itself would pass with
    /// `Drop` empty — which is the defect (#191).
    out: Box<dyn std::io::Write + Send>,
}

impl Default for Restore {
    fn default() -> Self {
        Self::to(Box::new(std::io::stdout()))
    }
}

impl Restore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn to(out: Box<dyn std::io::Write + Send>) -> Self {
        Self {
            paste: false,
            keys: false,
            mouse: false,
            out,
        }
    }

    pub fn arm_paste(&mut self) {
        self.paste = true;
    }

    /// Asks for each key whole (kitty's disambiguate and alternate keys; the rest ignore it).
    ///
    /// Without it alt+enter is an escape and a return that are a chord only while they arrive in one
    /// read, and ghostty's enter with any other modifier is a `CSI 27;n;13~` crossterm drops (#711).
    pub fn arm_keys(&mut self) {
        let _ = self.out.write_all(b"\x1b[>5u");
        let _ = self.out.flush();
        self.keys = true;
    }

    pub fn arm_mouse(&mut self) {
        self.mouse = true;
    }

    /// Written as bytes rather than through `execute!` so a test can read them back, and because
    /// `Drop` has nowhere to put an error.
    fn emit(&mut self) {
        if self.mouse {
            // The same five crossterm sets (#300), reset in the reverse order it sets them.
            let _ = self
                .out
                .write_all(b"\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l");
            self.mouse = false;
        }
        if self.paste {
            let _ = self.out.write_all(b"\x1b[?2004l");
            self.paste = false;
        }
        if self.keys {
            let _ = self.out.write_all(b"\x1b[<1u");
            self.keys = false;
        }
        let _ = self.out.flush();
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        self.emit();
    }
}

/// A panic mid-frame leaves the terminal in raw mode on the alt screen with the mouse reporting,
/// and the backtrace it is trying to print scrolls past unreadably. Chained rather than replaced,
/// so the operator still gets the panic message they need to report.
fn arm_hook() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            drop(Restore {
                paste: true,
                keys: true,
                mouse: true,
                out: Box::new(std::io::stdout()),
            });
            ratatui::restore();
            previous(info);
        }));
    });
}

pub async fn run_with(resolved: Resolved, options: Options) -> anyhow::Result<()> {
    arm_hook();
    let mut restore = Restore::new();
    let mut terminal = ratatui::init();
    crossterm::execute!(std::io::stdout(), EnableBracketedPaste)?;
    restore.arm_paste();
    // One prober, one batch, before the event stream owns the keyboard: a second reader on the
    // same tty would race it for the answer, and the cell size is an answer both the fit ladder
    // and the image renderer wanted (#291, #299).
    let mut tty = Tty::probe();
    restore.arm_keys();
    let config_dir = resolved.config_dir.clone();
    let mut route = resolved
        .local
        .map(|local| route::Route::new(resolved.session.clone(), local, config_dir.clone()));
    let (mut session, mut hub) = (resolved.session, resolved.hub);
    let result = loop {
        let images = image::Images::with(&session, tty.named(), image::caps_in(tty.answers()), tty.cell());
        let client = Arc::new(Client::start(session));
        let mut app = App::new(client.clone(), options, images);
        app.remember_in(config_dir.clone());
        if let Some(hub) = hub.take() {
            app.offer_hub(hub);
        }
        app.route(route.take());
        match drive(&mut terminal, client, app, &mut tty, &mut restore).await {
            Ok(Some((next, kept))) => {
                session = next;
                route = kept;
            }
            done => break done.map(|_| ()),
        }
    };
    drop(restore);
    ratatui::restore();
    result
}

async fn drive(
    terminal: &mut ratatui::DefaultTerminal,
    client: Arc<Client>,
    mut app: App,
    tty: &mut Tty,
    restore: &mut Restore,
) -> anyhow::Result<Option<(Session, Option<route::Route>)>> {
    // Unconditional, and it has to be: the tabs, the sidebar rows, the herd view and a prompt's
    // option chips are kampr's own chrome and are clickable whatever any pane is doing. Whether
    // a *pane* sees a report is a separate gate the operator holds, because #292 measured that
    // nothing on herdr's socket can answer it.
    let mousing = app.mouse.capture();
    if mousing {
        crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture)?;
        restore.arm_mouse();
    }
    let mut events = client.events();
    let mut keys = EventStream::new();
    let mut tick = tokio::time::interval(TICK);
    loop {
        // An image drawn inline is not in the buffer — its cells are `Skip` — so ratatui's diff
        // cannot repaint them and the pixels outlive the view that put them there.
        if app.wiping() {
            terminal.clear()?;
        }
        terminal.draw(|frame| app.draw(frame))?;
        for toast in app.toasts() {
            app.raise(&toast);
        }
        app.reflow_views();
        fit(&mut app, tty);
        if app.quitting() {
            app.release_graphics();
            return Ok(app.switching());
        }
        tokio::select! {
            key = keys.next() => match key {
                Some(Ok(Term::Key(key))) if key.kind != KeyEventKind::Release => {
                    app.present(app::unix_now());
                    press(terminal, &mut app, key)?;
                }
                Some(Ok(Term::Paste(data))) => app.paste(&data),
                Some(Ok(Term::Resize(_, _))) => app.rethink_fit(),
                Some(Ok(Term::Mouse(event))) => {
                    let role = client.state().role;
                    let click = app.mouse.hit(event, &app.layout, role);
                    app.present(app::unix_now());
                    app.clicked(click);
                }
                Some(Err(e)) => return Err(e.into()),
                None => return Ok(None),
                _ => {}
            },
            event = events.recv() => match event {
                Ok(event) => app.absorb(&event),
                // A consumer that lagged redraws from the state, which is authoritative.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => app.refocus(),
                Err(_) => return Ok(None),
            },
            _ = tick.tick() => {}
        }
    }
}

/// A key as the screen it is pressed on takes it: a terminal resized since the last frame is drawn
/// again first, so that no row it no longer shows is run.
pub fn press<B: Backend>(
    terminal: &mut ratatui::Terminal<B>,
    app: &mut App,
    key: KeyEvent,
) -> Result<(), B::Error> {
    if terminal.size()? != terminal.get_frame().area().as_size() {
        terminal.draw(|frame| app.draw(frame))?;
    }
    app.key(key);
    Ok(())
}

pub fn fit(app: &mut App, display: &mut dyn Display) {
    let Some(pane) = app.focused().map(str::to_string) else {
        app.match_view(None, 0, 0);
        return;
    };
    let Some(body) = app.layout.pane(&pane).map(|placed| placed.inner) else {
        return;
    };
    let Some((cols, rows)) = display.cells() else {
        return;
    };
    // The pane's own box, inside its border when it has one (#375). `chrome` is the rest of the terminal, which is
    // what a resize *request* has to ask for on top of the pane; the same two numbers the other
    // way round are what the pane would have to be for this window to show all of it.
    let (grid_cols, grid_rows) = (body.width, body.height);
    let chrome = Chrome {
        cols: cols.saturating_sub(grid_cols),
        rows: rows.saturating_sub(grid_rows),
    };
    // **Before the ladder, and it decides what the ladder is allowed to do.** Holding the pane at
    // this window's size and asking the window to grow to the pane are the same argument had from
    // both ends, and running both is the ping-pong ADR 0013 exists to have thought about.
    app.match_view(Some(&pane), grid_cols, grid_rows);
    let Some(need) = app.need(&pane) else {
        return;
    };
    app.fit(display, need, chrome);
}

/// The clipboard, over OSC 52, so a copy works the same way through an ssh session as it does at
/// the desk and this crate needs no clipboard of its own.
pub fn osc52(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = write!(out, "\u{1b}]52;c;{}\u{7}", b64(text.as_bytes()));
    let _ = out.flush();
}

fn b64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = u32::from_be_bytes([0, b[0], b[1], b[2]]);
        for i in 0..4 {
            match i <= chunk.len() {
                true => out.push(ALPHABET[(n >> (18 - i * 6)) as usize & 0x3f] as char),
                false => out.push('='),
            }
        }
    }
    out
}

/// One block of [`help`]. `manage` marks a section whose binds a read-only device, or a node that
/// does not claim the capability, cannot use — absent rather than disabled, the same rule the
/// footer follows.
pub struct Section {
    pub title: &'static str,
    pub rows: &'static [(&'static str, &'static str)],
    pub manage: bool,
}

/// What `prefix+?` draws.
///
/// **Every row here is a bind this build actually routes**, apart from the last section, which is
/// labelled as commands rather than keys. It is grouped rather than flat because the flat version
/// was thirty rows of `prefix w · herd navigator (modal)` — true, and no use at all to somebody
/// who does not yet know that is how you walk the sidebar.
pub fn help(manage: bool) -> impl Iterator<Item = &'static Section> {
    SECTIONS.iter().filter(move |section| manage || !section.manage)
}

static SECTIONS: &[Section] = &[
    Section {
        title: "getting around",
        manage: false,
        rows: &[
            (
                "{direct-go-to}, or {go-to}",
                "go to any pane, or a container's panel: type a few letters, enter · empty is the last visited · 1-9 / alt+1-9 · click",
            ),
            (
                "filter terms in the box",
                "@machine #tag is:terminal is:docker is:agent is:waiting is:working agent:name, - to hide · focus on them, or always hide",
            ),
            (
                "in the sidebar: {focus-machine}",
                "only that machine in the sidebar, until cleared · f in its host menu too",
            ),
            (
                "{clear-focus}",
                "clear the focus · the line above the sidebar shows what is in force, a click on × takes one off",
            ),
            (
                "{commands}",
                "every command by name, with its keys · > in the box above too",
            ),
            (
                "{navigate-mode}",
                "walk the sidebar — up/down, enter opens, esc leaves",
            ),
            (
                "in the sidebar: {previous-list/next-list}",
                "a host's list: ›_ terminals · ▣ containers · ◉ background · click a tab too",
            ),
            (
                "in the sidebar: {new-session/make-on-host}",
                "a shell on that machine now / everything it can make · its + and … too",
            ),
            (
                "in the sidebar: {host-menu}",
                "a host's menu: its reach and ping, a new session · enter or a click on the host too",
            ),
            ("enter on +N stopped", "show or hide a host's stopped containers"),
            (
                "click sessions/machines",
                "every session by when you last looked at it, or each machine's; {toggle-order} in the sidebar",
            ),
            (
                "in the sidebar: {machine-up/machine-down}",
                "move a machine up or down, for every client of this hub",
            ),
            ("{herd}", "the herd: every node, every pane, blocked first"),
            ("{fleet}", "the fleet board: every run, needs-you first"),
            ("{fleet-run}", "run one command on every online node"),
            ("in either list", "up/down, enter opens, esc goes back"),
            (
                "on the fleet board",
                "n run · x stop, forget or drop · s keep a command · enter on a kept one runs it",
            ),
            (
                "in a host's menu",
                "b its files · p its ports and addresses · c Claude without a terminal · u a muffit session, where it has them · t its tags · a rules about it",
            ),
            (
                "{toggle-sidebar}",
                "show or hide the sidebar · ≡ on the first title; it fills a narrow screen",
            ),
            ("{next-pane/previous-pane}", "cycle the panes on screen"),
            ("{last-pane}", "back to the last pane"),
            (
                "{needs-you}",
                "the next pane that needs you, then what finished unread · first in an empty go-to box too",
            ),
            (
                "{away}",
                "what needs you, answered by the key it names, then what every agent did while you were away: enter opens it, d its diff, l its link, s a summary by a small Claude model · in the go-to box too",
            ),
            (
                "{pull-requests}",
                "the pull requests that concern you, where the node lists them: enter opens one, g goes to the session with its branch, s what its repository may say, a rules about it, r asks again · in the go-to box too",
            ),
            (
                "{automations}",
                "what is done when something happens, where the node keeps such rules: enter edits one, space switches it on or off, n makes one, from one ready made if you like, p pauses all · in the go-to box too",
            ),
            (
                "{previous-machine/next-machine}",
                "previous / next machine, at the pane last looked at there",
            ),
            (
                "{layouts}",
                "mosaics kept by name: save what is on screen, open, rename, delete · the last one is back on open",
            ),
            (
                "{theme}",
                "the colours, shown as you move over them · this terminal's own are among them",
            ),
            (
                "{focus-left/focus-down/focus-up/focus-right}",
                "focus the pane on that side",
            ),
            ("{previous-tab/next-tab}", "previous / next tab"),
            ("{switch-tab}", "switch to a tab by number"),
            ("{detach}", "detach"),
            (
                "{settings}",
                "settings: this node, devices, agents and their rules, pairing, machines, alerts",
            ),
            (
                "{pair-device}",
                "a code and its QR, to pair another device with the herd you are in",
            ),
            (
                "a toast",
                "what your automations say to tell you — [toast] in tui.toml, else herdr's [ui.toast]",
            ),
        ],
    },
    Section {
        title: "reading a pane",
        manage: false,
        rows: &[
            ("{pan-up/pan-down}", "scroll back through the ring"),
            ("{scroll-up/scroll-down}", "scroll a screen at a time"),
            ("{pan-left/pan-right}", "pan a grid wider than the window"),
            ("{pan-start/pan-end}", "pan to the row's edges"),
            ("{pan-reset}", "reset the pan and the scroll"),
            ("{copy}", "copy what a drag or copy mode selected"),
            ("{search}", "search this pane's scrollback"),
            ("{zoom-pane}", "zoom this pane to fill the mosaic"),
            (
                "{direct-toggle-view}, or {toggle-view}",
                "terminal ⇄ conversation, for an agent's pane · click it on its title",
            ),
            (
                "ctrl+v",
                "send the clipboard's picture to the pane's agent; dropping picture files does too · a reply box holds them",
            ),
            (
                "wheel",
                "scrolls what is under the pointer; a full-screen program gets it",
            ),
        ],
    },
    Section {
        title: "the conversation — {direct-toggle-view} opens one",
        manage: false,
        rows: &[
            ("type", "writes in the reply box; nothing reaches the agent yet"),
            ("enter", "sends what is in the box"),
            (
                "alt+enter",
                "a second line; a list or a quote goes on, and an empty item ends it",
            ),
            ("esc", "leaves a launched conversation, or clears the box"),
            ("up/down pgup/pgdn", "move the transcript, not the pane's ring"),
            (
                "{open-launched}",
                "read the conversation this agent launched — newest first",
            ),
            ("{copy}", "copy the code block you are looking at"),
            ("{copy-reply}", "copy the last message of the reply on screen"),
            ("{copy-exchange}", "copy a question with all that was said to it"),
            (
                "{copy-mode}, or alt+r",
                "read by key: j/k move, enter opens, y copies, esc done",
            ),
            (
                "click",
                "opens a fold, a thought, a link, a file, a picture or a recording",
            ),
            ("{fold-all}", "put every message away, or bring them back"),
            ("{toggle-wrap}", "wrap long code lines, or keep a row a line"),
            ("{pictures}", "the pictures in it, one at a time"),
            (
                "{play-pause/stop-sound}",
                "pause or stop the recording being played",
            ),
            ("{seek-back/seek-on}", "15 seconds back or on in it"),
            ("{usage}", "what is paying for the session, and what is left"),
            (
                "{search}",
                "search this transcript · n/N step · l lists · esc done",
            ),
            (
                "{take-desk-line}",
                "take the line left at the pane's own keyboard",
            ),
            (
                "1..9 on an empty box",
                "answers the question a blocked agent is asking; an answer marked … opens the box for its words",
            ),
            (
                "alt+o",
                "reads a question's whole context, such as a plan · esc comes back",
            ),
        ],
    },
    Section {
        title: "files, and what git says of them",
        manage: false,
        rows: &[
            ("{files}", "browse the folder this pane is in"),
            ("{changes}", "what has changed there, and its log"),
            ("{ports}", "what its machine is serving, opened in your browser"),
            ("click a path", "in a conversation, opens that file at its line"),
            (
                "in a folder",
                "/ filter, and names below it · enter open · backspace up · ~ home · . hidden · s sort · d save · u send a file there",
            ),
            (
                "in a file",
                "/ find · n/N next, last · : a line · w wrap · t rendered or source · c its changes · f its folder · y/Y copy path, text",
            ),
            (
                "in a diff",
                "s unified or side by side · n/p hunk · ]/[ file · z/Z fold · a staged or not · enter open the file · / find, then . and ,",
            ),
            (
                "",
                "e more around each change, then whole files · W whitespace ignored · t read, until it changes",
            ),
            (
                "in what has changed",
                "B all the branch has committed, as one diff · s stage · u unstage · x discard, a heading for all under it · c commit · b branches · P push · p pull · F fetch · O pull request",
            ),
            (
                "its pull request",
                "R what GitHub says of the branch: space picks a comment or a failing check, s reads the message whole and enter sends it to the agent, O on GitHub",
            ),
            (
                "parts of a diff",
                "S stage · U unstage · X discard the hunk, or the lines picked: v or a click picks one, v again or a drag picks more · h/l one side",
            ),
            (
                "review",
                "m a comment on the lines picked · M all of them: s sends them to the agent, a picks which, m a note on it all",
            ),
            (
                "in a box",
                "enter is done · alt+enter a new line · alt+a amend · alt+d draft · esc closes, and a commit's words are kept",
            ),
            ("esc, q", "back a step, close"),
        ],
    },
    Section {
        title: "two panes at once — any node, any host",
        manage: false,
        rows: &[
            ("in the sidebar: {pin-pane}", "put that pane beside this one"),
            ("{clear-mosaic}", "drop the mosaic back to this tab"),
            (
                "{resize-mode}",
                "resize mode — this screen's boxes, never the pane",
            ),
            (
                "drag a border",
                "resize the boxes either side; the sidebar's edge too",
            ),
        ],
    },
    Section {
        title: "copying, and links",
        manage: false,
        rows: &[
            ("{copy-mode}", "copy mode: a cursor, scrollback included"),
            ("v / V, then y", "select characters / lines, and copy"),
            ("drag", "select; the copy is the logical text, not the grid"),
            ("{open-link}", "open the link a click offered"),
            ("{toggle-mouse}", "let this pane have the mouse (off by default)"),
        ],
    },
    Section {
        title: "changing the herd",
        manage: true,
        rows: &[
            ("{new-tab}", "new tab"),
            ("{rename-tab}", "rename tab"),
            (
                "{split-right/split-down}",
                "split right / down — a kampr session starts another beside it",
            ),
            ("{close-pane}", "close pane"),
            ("{rename-pane}", "rename pane"),
            ("a pane's menu: #", "its tags, shown beside it in the sidebar"),
            ("{close-tab}", "close tab"),
            ("{new-workspace}", "new workspace"),
            ("{new-worktree}", "new worktree"),
            ("{rename-workspace}", "rename workspace"),
            ("{close-workspace}", "close workspace"),
        ],
    },
    Section {
        title: "the modal keymaps — no prefix while they are open",
        manage: false,
        rows: &[
            (
                "copy",
                "h/j/k/l w/b/e { } 0 ^ $ move · g/G top/bottom · ctrl+u/d half page · / ? search · v/space V select · y/enter copy · esc/q drop it, then leave",
            ),
            (
                "resize",
                "h/l width · j/k height · space tiled/side by side/stacked · esc done",
            ),
            (
                "sidebar",
                "{move-up/move-down} row · {open} open · {previous-list/next-list} host's list · {host-menu} host menu · {pin-pane} beside · {toggle-order} order · {switch-machine} machine · esc leaves",
            ),
            (
                "on a container",
                "{open} its panel · {container-shell} shell in (or click its +) · {container-restart} restart · {container-power} stop/start · {container-adopt} adopt/release",
            ),
            (
                "container panel",
                "1-5 h/l tabs · j/k pgup/pgdn scroll · ←/→ pan logs · g/G top/tail · s r x a · K kill · D remove · esc",
            ),
        ],
    },
    Section {
        title: "commands, not keys",
        manage: false,
        rows: &[
            ("kampr setup", "pair a device with this machine's herd"),
            (
                "kampr connect URL --code C",
                "open another machine's herd from here",
            ),
            (
                "kampr connect --code C",
                "pair with this machine's hub; kampr then opens the whole herd",
            ),
            (
                "kampr --local",
                "open only this machine's herd; it also stands in while the hub is unreachable",
            ),
            (
                "kampr doctor",
                "check everything that has to be true, and say what is not",
            ),
        ],
    },
];

/// The two facts every row above assumes, said once.
pub const HELP_HEAD: &str =
    "the prefix is {prefix} · {prefix} {prefix} sends a literal one · [keys] in tui.toml moves any of these";
