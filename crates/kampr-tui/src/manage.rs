//! W4 — the `manage` surface: the prompt, the confirmation and the notice around every op the
//! node already accepts.
//!
//! Three rules shape it and none of them are negotiable. **What a node does not claim is absent**
//! rather than disabled, which is what [`Manage::begin`] returning `None` is. **Nothing here
//! touches the herd** — the op goes out, the `herd.patch` comes back, and the node stays
//! authoritative in between. And a geometry-changing op **says what it will do to other people
//! before it does it**: a pane's size changing under somebody attached at the desk is announced
//! nowhere, which is what #298 measured with a cropped line and no error at either end.

use crate::field::Field;
use crate::keymap::Action;
use crate::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kampr_client::forward::Target as ForwardTo;
use kampr_client::{BookEntry, Caps, Event, Herd, Managed, NodeCaps, Role};
use kampr_core::deadline;
use kampr_core::wire::{ListenPort, NodeEntry, PaneEntry};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// How long the strip under the panes keeps saying what an op did. The same five-second-ish
/// window the status line's own notes use, stretched because a refusal is worth reading twice.
const NOTICE: Duration = Duration::from_secs(8);

/// How long an op is waited on before it may be asked again.
const ANSWERED: Duration = Duration::from_secs(15);
const WIDTH: u16 = 74;

/// What one bind opened. `op` is the body of a `manage` message — `{"op": "...", "at": "..."}` —
/// with the `t` and the `rid` left to the client; `None` is a prompt still collecting a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub title: String,
    pub op: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Nothing is open and this key is not ours.
    Idle,
    Consumed,
    Send(Value),
    /// A form of its own collects what this makes.
    Make(Making, String),
    Browse {
        node: String,
        ask: crate::files::Ask,
    },
    Port(ForwardTo),
    Copy(String),
    /// The rules about this pane.
    Automate(String),
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Making {
    Claude,
    Muffit,
}

/// What a right-click was over. herdr's own context menus are shaped by the thing under the
/// pointer — a pane's, a space's, a tab's — and Kampr mirrors that shape with the ops it already
/// sends rather than with a second menu system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Pane,
    Tab,
    Space,
}

/// What an empty answer means, which is not the same thing three times. A creation **omits** the
/// key, because omitting is what "let herdr name it" is: the schema types every one of these as
/// `["string","null"]` and not required, so a `null` would be accepted too — it would just be this
/// client asserting a name of nothing rather than declining to name one. A pane rename **nulls**
/// it, because `null` is the only way to clear a label. A tab or workspace rename **refuses** it
/// here rather than spending a round trip learning that herdr wants a string.
///
/// An earlier version of this comment claimed herdr 0.8.2 refuses a `null` where it wants a value.
/// **There is no probe row behind that and the schema contradicts it**; `kampr-node` has always
/// emitted `null` for these and #46 created a workspace through that path. Nothing depends on
/// which is true — omitting is correct either way — but the claim is gone rather than left to be
/// cited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Empty {
    Omit,
    Null,
    Refuse,
}

#[derive(Debug, Clone)]
struct Row {
    key: Option<char>,
    label: String,
    note: String,
    next: Next,
}

#[derive(Debug, Clone)]
enum Next {
    Send(Value),
    Confirm { lines: Vec<String>, op: Value },
    Ask(Ask),
    Pick { title: String, rows: Vec<Row> },
    Make(Making, String),
    Browse(String, crate::files::Ask),
    Port(ForwardTo),
    Copy(String),
    Automate(String),
}

#[derive(Debug, Clone)]
struct Ask {
    prompt: String,
    hint: String,
    op: Value,
    field: &'static str,
    empty: Empty,
}

#[derive(Debug, Clone)]
enum Stage {
    Pick { rows: Vec<Row>, at: usize, top: usize },
    Ask { ask: Ask, buf: Field },
    Confirm { lines: Vec<String>, op: Value },
}

#[derive(Debug, Clone)]
struct Modal {
    title: String,
    stage: Stage,
    /// The lines of it last drawn: none before it has been, or with no room to. What nobody has seen
    /// takes no key but esc.
    room: usize,
}

impl Modal {
    fn new(title: impl Into<String>, stage: Stage) -> Self {
        Self {
            title: title.into(),
            stage,
            room: 0,
        }
    }
}

enum Taken {
    Stay,
    Cancel,
    Next(Next),
}

/// What this window could show the focused pane at, and whether it is holding it there right now.
///
/// The menu needs both to offer the switch: a view too small to ask never offers it, and the row
/// reads "stop" rather than "start" when a hold is standing. Handed in from the fit ladder rather
/// than read off the node, because it is a fact about this terminal (ADR 0013).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Matched {
    pub cols: u16,
    pub rows: u16,
    pub on: bool,
}

#[derive(Debug, Default)]
pub struct Manage {
    open: Option<Modal>,
    matched: Matched,
    /// What the node said it can be *asked to make*, as opposed to what it can do. The kinds and
    /// the sessions both come from here rather than from a list compiled into this client.
    caps: NodeCaps,
    /// The op as it was sent, not just its name: a refusal that offers a second, wider op needs
    /// the target the first one named — see [`Manage::observe`] and the worktree group close.
    inflight: Option<(Value, Instant)>,
    outcome: Option<(String, Instant)>,
    /// herdr's own split tree, held opaque between a `layout.export` ack and a `layout.apply`.
    exported: Option<Value>,
    /// A Claude hand-over in flight: a `busy` refusal is a question, and its yes is this op again
    /// with `interrupt`. Kept apart from `inflight` because the `error` that follows a refusal
    /// may land before the ack does and take that.
    handing: Option<Value>,
    /// This device may make rules on the node it is connected to.
    automates: bool,
}

impl Manage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observing(&mut self, matched: Matched) {
        self.matched = matched;
    }

    /// A bind asked for an op. **`None` hides rather than disables**: a node that does not claim
    /// `manage`, a read-only device, or an op whose `tab_id` the pane entry does not carry.
    pub fn begin(
        &mut self,
        action: Action,
        herd: &Herd,
        pane: Option<&str>,
        caps: &Caps,
        role: Role,
    ) -> Option<Prompt> {
        // The live role, not the greeting's: a demotion lands mid-connection as `role` and every
        // op a `readonly` device sends is refused with `not_writer`.
        if !caps.manage || !role.writes() {
            return None;
        }
        self.automates = automates(caps, role);
        let entry = pane.and_then(|id| herd.pane(id));
        let next = self.plan(action, herd, entry)?;
        let title = title_of(action);
        match next {
            Next::Send(op) => Some(Prompt { title, op: Some(op) }),
            other => {
                self.open = Some(Modal::new(title.clone(), stage_of(other)));
                Some(Prompt { title, op: None })
            }
        }
    }

    /// The menu for whatever the pointer was over, **scoped to that thing and not to the
    /// focus**: a right-click on a pane the operator is not driving is a question about that
    /// pane, and answering it with the focused pane's ops is the wrong pane's shell closing.
    ///
    /// **Absent rather than empty**, the same rule [`Self::begin`] follows: a read-only device, a
    /// node that does not claim `manage`, or a target the herd cannot resolve opens nothing at
    /// all. There is no such thing here as a menu with everything greyed out.
    pub fn context(&mut self, target: Target, herd: &Herd, pane: &str, caps: &Caps, role: Role) {
        if !caps.manage || !role.writes() {
            return;
        }
        let Some(entry) = herd.pane(pane) else {
            return;
        };
        let rows = match target {
            Target::Pane => {
                let mut rows = claude_rows(herd, entry);
                rows.extend(pane_rows(entry, self.matched));
                rows.extend(file_rows(entry));
                rows.extend(port_rows(entry));
                rows.extend(tag_row(herd, entry));
                rows.extend(automates(caps, role).then(|| automate_row(entry)));
                rows.extend(kept_rows(herd, entry).into_iter().map(|row| Row {
                    key: row.key.filter(|k| *k != 'h'),
                    ..row
                }));
                rows.extend(arranging(herd, entry));
                rows
            }
            Target::Tab => tab_rows(entry),
            Target::Space => space_rows(entry),
        };
        if rows.is_empty() {
            return;
        }
        let title = match target {
            Target::Pane => "pane",
            Target::Tab => "tab",
            Target::Space => "space",
        }
        .to_string();
        self.open = Some(Modal::new(title.clone(), stage_of(Next::Pick { title, rows })));
    }

    /// What a machine serves, then where it is. Listing one opens nothing.
    pub fn list_ports(
        &mut self,
        node: &str,
        name: &str,
        ports: &[ListenPort],
        own: &[u16],
        addrs: &[String],
    ) {
        let mut rows: Vec<Row> = ports
            .iter()
            .map(|p| {
                let here = own.contains(&p.port).then_some("this pane");
                let said = [here, p.command.as_deref()];
                Row {
                    key: None,
                    label: format!(":{}", p.port),
                    note: said.into_iter().flatten().collect::<Vec<_>>().join(" · "),
                    next: Next::Port(ForwardTo::front_page(node, p.port)),
                }
            })
            .collect();
        rows.extend(addrs.iter().map(|addr| Row {
            key: None,
            label: addr.clone(),
            note: "copy this address".into(),
            next: Next::Copy(addr.clone()),
        }));
        let title = format!("ports on {name}");
        self.open = Some(Modal::new(title.clone(), stage_of(Next::Pick { title, rows })));
    }

    pub fn key(&mut self, key: KeyEvent) -> Progress {
        if self.open.is_none() {
            return Progress::Idle;
        }
        if key.code == KeyCode::Esc {
            self.open = None;
            return Progress::Cancelled;
        }
        match self.take(key) {
            Taken::Stay => Progress::Consumed,
            Taken::Cancel => {
                self.open = None;
                Progress::Cancelled
            }
            Taken::Next(Next::Send(op)) => self.fire(op),
            Taken::Next(Next::Make(making, node)) => {
                self.open = None;
                Progress::Make(making, node)
            }
            Taken::Next(Next::Browse(node, ask)) => {
                self.open = None;
                Progress::Browse { node, ask }
            }
            Taken::Next(Next::Port(target)) => {
                self.open = None;
                Progress::Port(target)
            }
            Taken::Next(Next::Automate(pane)) => {
                self.open = None;
                Progress::Automate(pane)
            }
            Taken::Next(Next::Copy(text)) => {
                self.open = None;
                Progress::Copy(text)
            }
            Taken::Next(next) => {
                let title = match &next {
                    Next::Pick { title, .. } => title.clone(),
                    _ => self.open.as_ref().map(|m| m.title.clone()).unwrap_or_default(),
                };
                self.open = Some(Modal::new(title, stage_of(next)));
                Progress::Consumed
            }
        }
    }

    pub fn paste(&mut self, line: &str) {
        if let Some(Stage::Ask { buf, .. }) = self.open.as_mut().map(|modal| &mut modal.stage) {
            buf.insert_str(line);
        }
    }

    pub fn active(&self) -> bool {
        self.open.is_some()
    }

    /// Shut a modal that is collecting an op this device may no longer send. A demotion lands
    /// mid-connection, and a prompt left open is a prompt whose op comes back `not_writer`.
    pub fn close(&mut self) {
        self.open = None;
    }

    pub fn footer(&self) -> Option<String> {
        let modal = self.open.as_ref()?;
        let head = modal.title.to_uppercase();
        Some(match &modal.stage {
            // The keys are down the popup's own left column; repeating nine of them here is a
            // footer that runs off the end of the terminal and says less.
            Stage::Pick { .. } => {
                format!("{head}  up/down choose · enter or its key do it · esc cancel")
            }
            Stage::Ask { .. } => {
                format!("{head}  type it · enter send · esc cancel")
            }
            Stage::Confirm { .. } => format!("{head}  enter do it · n / esc leave it alone"),
        })
    }

    /// The box it drew and the row each choice is on, for the pointer.
    pub fn render(&mut self, buf: &mut Buffer, area: Rect, theme: &Theme) -> Option<(Rect, Vec<Rect>)> {
        let modal = self.open.as_mut()?;
        modal.room = 0;
        (area.width >= 8 && area.height >= 3).then(|| popup(modal, buf, area, theme))
    }

    /// A click on a choice is that choice taken: the `i`th of those drawn.
    pub fn choose(&mut self, i: usize) -> Progress {
        let Some(Modal {
            stage: Stage::Pick { rows, at, top },
            ..
        }) = self.open.as_mut()
        else {
            return Progress::Idle;
        };
        if *top + i >= rows.len() {
            return Progress::Consumed;
        }
        *at = *top + i;
        self.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
    }

    /// Every `managed` ack nothing was awaiting, and every `error` frame. **`ok` on the ack, not
    /// its arrival**, is what a refusal is read from.
    pub fn observe(&mut self, event: &Event) {
        match event {
            Event::Caps(caps) => self.caps = caps.clone(),
            Event::Managed(ack) => self.ack(ack),
            // A refusal is acked *and* followed by an ordinary `error`, and the error is the half
            // that reaches here when the ack went to the op's own waiter. `stream_unavailable` is
            // the one code that is never a refusal — it is a pane's screen, not an op — so it must
            // not clear an op that is still outstanding.
            Event::Error(failure) if failure.code == "busy" && self.handing.is_some() => {
                self.inflight = None;
                self.ask_to_interrupt(&failure.message);
            }
            Event::Error(failure) if failure.code != "stream_unavailable" => {
                let Some((op, _)) = self.inflight.take() else {
                    return;
                };
                let name = op["op"].as_str().unwrap_or_default().to_string();
                let why = match failure.message.is_empty() {
                    true => failure.code.clone(),
                    false => failure.message.clone(),
                };
                // The one refusal that is a question rather than an outcome: herdr will not break
                // a worktree group up (#514), so the node counts what a group close would take and
                // hands it back. Re-asking is the operator's second press, and the count is the
                // node's sentence rather than one composed here — it is the node that can see the
                // herd.
                if failure.code == "workspace_group_close_required" {
                    self.open = Some(Modal::new(
                        "close workspace",
                        Stage::Confirm {
                            lines: vec![why, "Close the whole group?".into()],
                            op: group_close(&op),
                        },
                    ));
                    return;
                }
                if failure.code == WORKTREE_DIRTY {
                    self.ask_to_lose(&op, &why);
                    return;
                }
                self.note(format!("{name} was refused · {why}"));
            }
            _ => {}
        }
    }

    /// A worktree with something in it to lose is asked about again, in the node's own count.
    fn ask_to_lose(&mut self, op: &Value, why: &str) {
        let mut op = op.clone();
        op["force"] = json!(true);
        self.stage(
            "remove worktree",
            Next::Confirm {
                lines: vec![why.to_string(), "Remove it and lose them?".into()],
                op,
            },
        );
    }

    fn plan(&self, action: Action, herd: &Herd, entry: Option<&PaneEntry>) -> Option<Next> {
        use Action::*;
        let pane = entry.map(|e| e.id.as_str());
        // A pane id carries its workspace and **never its tab**, so a client without `tab_id`
        // cannot address `tab.rename`, `tab.close` or `tab.focus` at all.
        let tab = entry.and_then(|e| e.tab_id.as_deref());
        let workspace = entry.and_then(|e| e.workspace_id.as_deref());
        match action {
            NewWorkspace => Some(self.menu(herd, entry)),
            NewTab => workspace.map(|at| Next::Send(json!({ "op": "tab.create", "at": at }))),
            RenameTab => tab
                .filter(|_| entry.is_some_and(of_herdr))
                .map(|at| rename(at, "tab", entry.and_then(|e| e.tab.clone()), Empty::Refuse)),
            CloseTab => tab.map(|at| close(at, "tab")),
            RenameWorkspace => workspace.map(|at| {
                rename(
                    at,
                    "workspace",
                    entry.and_then(|e| e.workspace.clone()),
                    Empty::Refuse,
                )
            }),
            CloseWorkspace => workspace.map(|at| close(at, "workspace")),
            SplitVertical => entry.map(|at| split(at, "right")),
            SplitHorizontal => entry.map(|at| split(at, "down")),
            ClosePane => entry.map(|e| match crate::kind::muffit(e) {
                true => close(&e.id, "muffit session"),
                false => close(&e.id, "pane"),
            }),
            RenamePane => pane.map(|at| rename(at, "pane", entry.and_then(|e| e.label.clone()), Empty::Null)),
            NewWorktree => self.worktrees(herd, entry),
            FleetRun => Some(self.fleet_run(herd)),
            _ => None,
        }
    }

    /// One command, on every node that can be reached right now.
    ///
    /// The op leaves here **unexpanded** — one `fleet.run` with a `command` and no `node` — and
    /// `kampr_client::fleet::fan_out` turns it into one op per host at the moment it is sent. The
    /// count in the hint is therefore what the operator was told, and the expansion is what
    /// actually happens; they are read from the same herd one keystroke apart.
    fn fleet_run(&self, herd: &Herd) -> Next {
        Next::Ask(Ask {
            prompt: format!(
                "Run what on all {} nodes?",
                kampr_client::fleet::targets(herd).count()
            ),
            hint: "runs through each host's own shell — `&&`, `|`, `;`, quotes and globs all work".into(),
            op: json!({ "op": "fleet.run" }),
            field: "command",
            empty: Empty::Refuse,
        })
    }

    fn stage(&mut self, title: &str, next: Next) {
        self.open = Some(Modal::new(title, stage_of(next)));
    }

    pub fn run_kept(&mut self, entry: &BookEntry, herd: &Herd) {
        let mut op = json!({ "op": "fleet.run", "command": entry.command() });
        if let Some(cwd) = &entry.cwd {
            op["cwd"] = json!(cwd);
        }
        let lines = vec![
            format!(
                "Run it on all {} nodes?",
                kampr_client::fleet::targets(herd).count()
            ),
            match &entry.cwd {
                Some(cwd) => format!("{} · in {cwd}", entry.command()),
                None => entry.command(),
            },
        ];
        self.stage("fleet run", Next::Confirm { lines, op });
    }

    pub fn stop_run(&mut self, at: &str, command: &str, node: &str) {
        self.stage(
            "stop",
            Next::Confirm {
                lines: vec![format!("Stop it on {node}?"), command.to_string()],
                op: json!({ "op": "fleet.stop", "at": at }),
            },
        );
    }

    pub fn drop_kept(&mut self, entry: &BookEntry) {
        self.stage(
            "forget",
            Next::Confirm {
                lines: vec!["Forget this command?".into(), entry.command()],
                op: json!({ "op": "fleet.drop", "entry": entry.id }),
            },
        );
    }

    /// By entry where it is already in the book, so it cannot end up in both lists.
    pub fn keep(&mut self, entry: &BookEntry) {
        self.ask_label(
            &entry.command(),
            match entry.label {
                Some(_) => "What is it called now?",
                None => "Keep it under which name?",
            },
            json!({ "op": "fleet.save", "entry": entry.id }),
        );
    }

    pub fn keep_line(&mut self, command: &str) {
        self.ask_label(
            command,
            "Keep it under which name?",
            json!({ "op": "fleet.save", "args": [command] }),
        );
    }

    fn ask_label(&mut self, command: &str, prompt: &str, op: Value) {
        let hint = match kampr_core::secretish::secretish(&[command.to_string()]) {
            Some(word) => format!(
                "{command} — this looks like it carries a secret ({word}), and keeping it writes it down on the node"
            ),
            None => format!("{command} — enter with nothing typed keeps it unnamed"),
        };
        self.stage(
            "keep",
            Next::Ask(Ask {
                prompt: prompt.into(),
                hint,
                op,
                field: "label",
                empty: Empty::Omit,
            }),
        );
    }

    /// Everything the wire carries, in one list, because the keymap has eleven binds and the
    /// node accepts fourteen ops. The rows a node has not answered for are absent.
    ///
    /// Kampr's rows come first and keep the plain keys; herdr's are the extra, on the shifted key
    /// where a node offers both, and every op one makes names herdr, because a node sends an op
    /// with no target to Kampr.
    fn menu(&self, herd: &Herd, entry: Option<&PaneEntry>) -> Next {
        let mut rows: Vec<Row> = shell(herd, entry).into_iter().collect();
        rows.extend(native(herd, entry));
        rows.extend(makings(herd));
        // Keyless here: this menu's letters are already spoken for, and arrows reach them.
        rows.extend(
            entry
                .into_iter()
                .flat_map(|e| claude_rows(herd, e))
                .map(|row| Row { key: None, ..row }),
        );
        let kampr = kampr_nodes(herd);
        rows.extend(self.kampr_rows(herd, &kampr, entry));
        if let Some(at) = entry {
            rows.push(Row {
                key: Some('s'),
                label: "split".into(),
                note: "divide this pane in two".into(),
                next: Next::Pick {
                    title: "split".into(),
                    rows: vec![
                        Row {
                            key: Some('r'),
                            label: "right".into(),
                            note: "side by side".into(),
                            next: split(at, "right"),
                        },
                        Row {
                            key: Some('d'),
                            label: "down".into(),
                            note: "one above the other".into(),
                            next: split(at, "down"),
                        },
                    ],
                },
            });
        }
        rows.extend(self.herdr_rows(herd, entry));
        if let Some(row) = self.layouts(entry) {
            rows.push(row);
        }
        if let Some(at) = entry.filter(|e| of_herdr(e)).map(|e| e.id.as_str()) {
            rows.push(Row {
                key: Some('f'),
                label: "focus".into(),
                note: "put this pane in front at the desk".into(),
                next: Next::Send(json!({ "op": "focus", "at": at })),
            });
            rows.push(Row {
                key: Some('z'),
                label: "zoom".into(),
                note: "give this pane the tab, at the desk".into(),
                next: zoom(at),
            });
        }
        if let Some(at) = entry.map(|e| e.id.as_str()) {
            rows.push(Row {
                key: Some('r'),
                label: "size".into(),
                note: "give this pane a real width, if it was born tiny".into(),
                next: size_menu(at, self.matched),
            });
        }
        rows.extend(entry.into_iter().flat_map(|e| arranging(herd, e)));
        rows.extend(entry.filter(|_| self.automates).map(|e| Row {
            key: None,
            ..automate_row(e)
        }));
        Next::Pick {
            title: "manage".into(),
            rows,
        }
    }

    fn herdr_rows(&self, herd: &Herd, entry: Option<&PaneEntry>) -> Vec<Row> {
        let mut rows = Vec::new();
        let extra = |c: char| match kampr_nodes(herd).is_empty() {
            true => c,
            false => c.to_ascii_uppercase(),
        };
        let nodes = reachable(herd);
        if !nodes.is_empty() {
            rows.push(Row {
                key: Some(extra('w')),
                label: "herdr workspace".into(),
                note: "a new herdr workspace on a machine".into(),
                next: on_a_node(&nodes, "new herdr workspace on", |node| {
                    Next::Ask(Ask {
                        prompt: format!("What is the herdr workspace on {node} called?"),
                        hint: "enter with nothing typed lets herdr name it".into(),
                        op: json!({ "op": "workspace.create", "node": node, "provider": "herdr" }),
                        field: "label",
                        empty: Empty::Omit,
                    })
                }),
            });
        }
        if let Some(at) = entry
            .filter(|e| of_herdr(e))
            .and_then(|e| e.workspace_id.as_deref())
        {
            rows.push(Row {
                key: Some(extra('t')),
                label: "herdr tab".into(),
                note: "a new tab in this herdr workspace".into(),
                next: Next::Ask(Ask {
                    prompt: "What is the tab called?".into(),
                    hint: "enter with nothing typed lets herdr name it".into(),
                    // `at` for tab.create is a WORKSPACE id; nodes take a tab id and derive it.
                    op: json!({ "op": "tab.create", "at": at, "provider": "herdr" }),
                    field: "label",
                    empty: Empty::Omit,
                }),
            });
        }
        if let Some(mut row) = self.agents(entry) {
            row.key = Some(extra('a'));
            rows.push(row);
        }
        if let Some(next) = self.worktrees(herd, entry) {
            rows.push(Row {
                key: Some(extra('g')),
                label: "herdr worktree".into(),
                note: "a git worktree in a herdr workspace, made or opened".into(),
                next,
            });
        }
        if let Some(row) = self.sessions(herd) {
            rows.push(row);
        }
        rows
    }

    /// Everything `node` can make, and nothing that acts on a pane: what its heading's `…` opens.
    /// `focused` is only where a worktree's repository is found, and only on that machine.
    pub fn make_on(
        &mut self,
        node: &str,
        herd: &Herd,
        focused: Option<&str>,
        caps: &Caps,
        role: Role,
    ) -> bool {
        if !caps.manage || !role.writes() {
            return false;
        }
        let Some(machine) = herd.node(node) else {
            return false;
        };
        let here = Herd {
            nodes: vec![machine.clone()],
            panes: herd.panes.iter().filter(|p| p.node_id == node).cloned().collect(),
            ..herd.clone()
        };
        let entry = focused.and_then(|id| here.pane(id));
        let mut rows: Vec<Row> = shell(&here, entry).into_iter().collect();
        rows.extend(native(&here, None));
        rows.extend(makings(&here));
        rows.extend(self.kampr_rows(&here, &kampr_nodes(&here), entry));
        rows.extend(self.herdr_rows(&here, entry));
        if rows.is_empty() {
            return false;
        }
        self.stage(
            &format!("new on {}", machine.name),
            Next::Pick {
                title: String::new(),
                rows,
            },
        );
        true
    }

    /// Workspaces, tabs, agents and worktrees as Kampr sessions. An op here names no provider: the
    /// node sends one with no target, or a Kampr target, to Kampr.
    fn kampr_rows(&self, herd: &Herd, nodes: &[&NodeEntry], entry: Option<&PaneEntry>) -> Vec<Row> {
        let mut rows = Vec::new();
        if nodes.is_empty() {
            return rows;
        }
        let kept = entry.filter(|e| e.provider.as_deref() == Some("native"));
        if let Some(row) = self.kampr_agents(nodes, kept) {
            rows.push(row);
        }
        rows.push(Row {
            key: Some('w'),
            label: "workspace".into(),
            note: "a new Kampr workspace, with a session in it".into(),
            next: on_a_node(nodes, "new workspace on", |node| {
                Next::Ask(Ask {
                    prompt: format!("What is the workspace on {node} called?"),
                    hint: "enter with nothing typed names it after its directory".into(),
                    op: json!({ "op": "workspace.create", "node": node }),
                    field: "label",
                    empty: Empty::Omit,
                })
            }),
        });
        if let Some(at) = kept.and_then(|e| e.workspace_id.as_deref()) {
            rows.push(Row {
                key: Some('t'),
                label: "tab".into(),
                note: "another session, as a new tab in this workspace".into(),
                next: Next::Ask(Ask {
                    prompt: "What runs in the new tab?".into(),
                    hint: "enter with nothing typed starts the login shell".into(),
                    op: json!({ "op": "tab.create", "at": at }),
                    field: "command",
                    empty: Empty::Omit,
                }),
            });
        }
        let home = entry
            .filter(|e| nodes.iter().any(|n| n.id == e.node_id))
            .map(|e| e.node_id.clone());
        let worktree = |node: &str| {
            let mut create = json!({ "op": "worktree.create", "node": node });
            match (kept, entry.and_then(|e| e.cwd.as_deref())) {
                (Some(kept), _) => create["at"] = json!(kept.id),
                (None, Some(cwd)) => create["cwd"] = json!(cwd),
                (None, None) => {}
            }
            let list = (takes(herd, node, "worktree.list")
                && (create["at"].is_string() || create["cwd"].is_string()))
            .then(|| {
                let mut list = create.clone();
                list["op"] = json!("worktree.list");
                listing(list)
            });
            Next::Pick {
                title: "worktree".into(),
                rows: list
                    .into_iter()
                    .chain([
                        Row {
                            key: Some('c'),
                            label: "create".into(),
                            note: "a new branch, and a session in it".into(),
                            next: Next::Ask(Ask {
                                prompt: format!("Which branch is the worktree on {node} for?"),
                                hint: "made from the repository this pane is in".into(),
                                op: create,
                                field: "branch",
                                empty: Empty::Refuse,
                            }),
                        },
                        Row {
                            key: Some('o'),
                            label: "open".into(),
                            note: "a worktree that is already on disk".into(),
                            next: Next::Ask(Ask {
                                prompt: format!("Which path on {node}?"),
                                hint: "the worktree's own directory, not the repository's".into(),
                                op: json!({ "op": "worktree.open", "node": node }),
                                field: "path",
                                empty: Empty::Refuse,
                            }),
                        },
                    ])
                    .collect(),
            }
        };
        rows.push(Row {
            key: Some('g'),
            label: "worktree".into(),
            note: match nodes.iter().any(|n| takes(herd, &n.id, "worktree.remove")) {
                true => "a git worktree, made, opened or removed".into(),
                false => "a git worktree, made or opened".into(),
            },
            next: match &home {
                Some(node) => worktree(node),
                None => on_a_node(nodes, "worktree on", worktree),
            },
        });
        rows
    }

    /// The harnesses the node can run as a Kampr session, where the focused one is.
    fn kampr_agents(&self, nodes: &[&NodeEntry], kept: Option<&PaneEntry>) -> Option<Row> {
        let node = self.caps.node.as_str();
        if self.caps.native_agents.is_empty() || !nodes.iter().any(|n| n.id == node) {
            return None;
        }
        let kept = kept.filter(|e| e.node_id == node);
        let rows = self
            .caps
            .native_agents
            .iter()
            .enumerate()
            .map(|(i, kind)| {
                let mut op = json!({ "op": "agent.start", "node": node, "kind": kind, "args": [] });
                // Where rather than the session: a node up to 0.1.165 splits whatever `at` names, and
                // reads a workspace with its node on as the name of a new one.
                if let Some(kept) = kept {
                    let workspace = kept.workspace_id.as_deref().and_then(|id| id.split_once('/'));
                    for (field, value) in [
                        ("cwd", kept.cwd.as_deref()),
                        ("workspace", workspace.map(|(_, id)| id)),
                    ] {
                        if let Some(value) = value {
                            op[field] = json!(value);
                        }
                    }
                }
                Row {
                    key: digit(i),
                    label: kind.clone(),
                    note: String::new(),
                    next: Next::Send(op),
                }
            })
            .collect();
        Some(Row {
            key: Some('a'),
            label: "agent".into(),
            note: match kept {
                Some(_) => "a harness, as a Kampr session in this one's directory".into(),
                None => "a harness, as a Kampr session".into(),
            },
            next: Next::Pick {
                title: "agent".into(),
                rows,
            },
        })
    }

    /// **The kinds are the node's**, and a peer's harnesses are its own — `caps` answers for one
    /// node, so offering its list against another node's pane would be a guess wearing an
    /// answer's clothes.
    fn agents(&self, entry: Option<&PaneEntry>) -> Option<Row> {
        let entry = entry.filter(|e| of_herdr(e))?;
        if self.caps.agent_kinds.is_empty() || entry.node_id != self.caps.node {
            return None;
        }
        let at = entry.id.as_str();
        let rows = self
            .caps
            .agent_kinds
            .iter()
            .enumerate()
            .map(|(i, kind)| Row {
                key: digit(i),
                label: kind.clone(),
                note: String::new(),
                next: Next::Send(
                    json!({ "op": "agent.start", "at": at, "kind": kind, "args": [], "provider": "herdr" }),
                ),
            })
            .collect();
        Some(Row {
            key: Some('a'),
            label: "herdr agent".into(),
            note: format!(
                "{} kinds this node's herdr named, in this pane",
                self.caps.agent_kinds.len()
            ),
            next: Next::Pick {
                title: "herdr agent".into(),
                rows,
            },
        })
    }

    /// A **stopped** session can be started and a running one stopped. Neither is offered as
    /// somewhere to put a workspace or a pane: a session that is running and not `served` never
    /// joins this herd, so anything made in it would be invisible here for ever.
    fn sessions(&self, herd: &Herd) -> Option<Row> {
        if self.caps.sessions.is_empty() || self.caps.node.is_empty() {
            return None;
        }
        if herd.nodes.iter().any(|n| n.id == self.caps.node && !herdr_on(n)) {
            return None;
        }
        let node = self.caps.node.as_str();
        let mut rows: Vec<Row> = self
            .caps
            .sessions
            .iter()
            .enumerate()
            .map(|(i, session)| {
                let name = session.name.as_str();
                let note = match (session.running, session.served) {
                    (true, true) => "running · served here".into(),
                    (true, false) => "running · not served here — never joins this herd".into(),
                    (false, _) => "stopped".to_string(),
                };
                let next = match session.running {
                    true => Next::Confirm {
                        lines: vec![
                            format!("Stop the named session {name}?"),
                            "A named session is its own herdr server: every pane in it goes with \
                             it, and it leaves the herd. The ack waits for the host to agree \
                             before it answers (#241), so what it says has already happened."
                                .into(),
                        ],
                        op: json!({ "op": "session.stop", "node": node, "name": name, "provider": "herdr" }),
                    },
                    false => Next::Send(
                        json!({ "op": "session.create", "node": node, "name": name, "provider": "herdr" }),
                    ),
                };
                Row {
                    key: digit(i),
                    label: name.to_string(),
                    note,
                    next,
                }
            })
            .collect();
        rows.push(Row {
            key: Some('+'),
            label: "new…".into(),
            note: "start a session this node has never had".into(),
            next: Next::Ask(Ask {
                prompt: "What is the new session called?".into(),
                hint: "letters, digits, dash and underscore — it reaches a command line".into(),
                op: json!({ "op": "session.create", "node": node, "provider": "herdr" }),
                field: "name",
                empty: Empty::Refuse,
            }),
        });
        Some(Row {
            key: Some('n'),
            label: "session".into(),
            note: format!("{} named on this node", self.caps.sessions.len()),
            next: Next::Pick {
                title: "session".into(),
                rows,
            },
        })
    }

    /// The tree is opaque to this client: an export is held exactly as it arrived, and
    /// `layout.apply` takes the whole reply or just its `root` — the node accepts either.
    fn layouts(&self, entry: Option<&PaneEntry>) -> Option<Row> {
        let entry = entry?;
        let at = entry.tab_id.as_deref()?;
        let herdr = of_herdr(entry);
        let named = |mut op: Value| {
            if herdr {
                op["provider"] = json!("herdr");
            }
            op
        };
        let mut rows = vec![Row {
            key: Some('e'),
            label: "export".into(),
            note: "hold this tab's split tree".into(),
            next: Next::Send(named(json!({ "op": "layout.export", "at": at }))),
        }];
        if let Some(layout) = &self.exported {
            rows.push(Row {
                key: Some('a'),
                label: "apply".into(),
                note: match herdr {
                    true => "put the held tree on this tab".into(),
                    false => "start the held tree as a new tab".into(),
                },
                next: Next::Confirm {
                    lines: match herdr {
                        true => vec![
                            format!("Lay {at} out as the held tree?"),
                            "Every pane in the tab is moved and resized, here and at the desk.".into(),
                        ],
                        false => vec![
                            "Start the held tree as a new tab?".into(),
                            "A session is started for every pane in it.".into(),
                        ],
                    },
                    op: named(json!({ "op": "layout.apply", "at": at, "layout": layout })),
                },
            });
        }
        Some(Row {
            key: Some('l'),
            label: "layout".into(),
            note: match self.exported.is_some() {
                true => "export, or apply the one held".into(),
                false => "export this tab's split tree".into(),
            },
            next: Next::Pick {
                title: "layout".into(),
                rows,
            },
        })
    }

    fn list_worktrees(&mut self, asked: &Value, found: Option<&Value>) {
        let trees: Vec<Tree> = found
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let repo = trees.iter().find(|t| t.main).map(|t| t.path.as_str());
        let rows: Vec<Row> = trees
            .iter()
            .enumerate()
            .map(|(i, tree)| Row {
                key: digit(i),
                label: tree.name(),
                note: tree.note(),
                next: tree.choices(asked, repo),
            })
            .collect();
        match rows.is_empty() {
            true => self.note("worktree.list · none here".into()),
            false => self.stage(
                "worktrees",
                Next::Pick {
                    title: String::new(),
                    rows,
                },
            ),
        }
    }

    fn worktrees(&self, herd: &Herd, entry: Option<&PaneEntry>) -> Option<Next> {
        let nodes = reachable(herd);
        if nodes.is_empty() {
            return None;
        }
        let listed = entry.filter(|e| of_herdr(e) && takes(herd, &e.node_id, "worktree.list"));
        Some(on_a_node(&nodes, "worktree on", |node| Next::Pick {
            title: "worktree".into(),
            rows: listed
                .filter(|e| e.node_id == node)
                .map(|e| {
                    listing(json!({ "op": "worktree.list", "node": node, "at": e.id, "provider": "herdr" }))
                })
                .into_iter()
                .chain([
                    Row {
                        key: Some('c'),
                        label: "create".into(),
                        note: "a new branch and a workspace on it".into(),
                        next: Next::Ask(Ask {
                            prompt: format!("Which branch is the worktree on {node} for?"),
                            hint: "herdr branches it off the repository's default base".into(),
                            op: json!({ "op": "worktree.create", "node": node, "provider": "herdr" }),
                            field: "branch",
                            empty: Empty::Refuse,
                        }),
                    },
                    Row {
                        key: Some('o'),
                        label: "open".into(),
                        note: "a worktree that is already on disk".into(),
                        next: Next::Ask(Ask {
                            prompt: format!("Which path on {node}?"),
                            hint: "the worktree's own directory, not the repository's".into(),
                            op: json!({ "op": "worktree.open", "node": node, "provider": "herdr" }),
                            field: "path",
                            empty: Empty::Refuse,
                        }),
                    },
                ])
                .collect(),
        }))
    }

    fn take(&mut self, key: KeyEvent) -> Taken {
        let Some(modal) = self.open.as_mut().filter(|modal| modal.room > 0) else {
            return Taken::Stay;
        };
        let room = modal.room;
        match &mut modal.stage {
            Stage::Pick { rows, at, top } => {
                if rows.is_empty() {
                    return Taken::Cancel;
                }
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        *at = at.checked_sub(1).unwrap_or(rows.len() - 1);
                        Taken::Stay
                    }
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                        *at = (*at + 1) % rows.len();
                        Taken::Stay
                    }
                    KeyCode::Enter => Taken::Next(rows[*at].next.clone()),
                    KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        match rows.iter().position(|r| r.key == Some(c)) {
                            Some(i) => {
                                let shown = crate::popup::shown(*top, *at, room).contains(&i);
                                *at = i;
                                match shown {
                                    true => Taken::Next(rows[i].next.clone()),
                                    false => Taken::Stay,
                                }
                            }
                            None => Taken::Stay,
                        }
                    }
                    _ => Taken::Stay,
                }
            }
            Stage::Ask { ask, buf } => match key.code {
                KeyCode::Enter if ask.field == TAGS => {
                    let mut op = ask.op.clone();
                    op[TAGS] = json!(words(buf.text()));
                    Taken::Next(Next::Send(op))
                }
                KeyCode::Enter => {
                    let text = buf.text().trim().to_string();
                    let mut op = ask.op.clone();
                    match (text.is_empty(), ask.empty) {
                        (true, Empty::Refuse) => return Taken::Stay,
                        (true, Empty::Omit) => {}
                        (true, Empty::Null) => op[ask.field] = Value::Null,
                        (false, _) => op[ask.field] = json!(text),
                    }
                    Taken::Next(Next::Send(op))
                }
                _ => {
                    buf.key(key);
                    Taken::Stay
                }
            },
            Stage::Confirm { op, .. } => match key.code {
                KeyCode::Enter | KeyCode::Char('y') => Taken::Next(Next::Send(op.clone())),
                KeyCode::Char('n') => Taken::Cancel,
                _ => Taken::Stay,
            },
        }
    }

    /// The op leaves and **nothing here changes**: the herd is the node's to move, and this
    /// client's own copy of it does not learn a thing until the `herd.patch` arrives.
    fn fire(&mut self, op: Value) -> Progress {
        if HANDOVERS.contains(&op["op"].as_str().unwrap_or_default()) {
            self.handing = Some(op.clone());
        }
        self.open = None;
        self.outcome = None;
        self.inflight = Some((op.clone(), Instant::now()));
        Progress::Send(op)
    }

    /// False while the same op is still unanswered, as it is when its key is held down.
    pub fn sent(&mut self, op: Value) -> bool {
        if self
            .inflight
            .as_ref()
            .is_some_and(|(out, at)| *out == op && at.elapsed() < waited(out, ANSWERED))
        {
            return false;
        }
        self.fire(op);
        true
    }

    /// An op this client refused before it ever reached a node, said the same way a node's own
    /// refusal is said.
    pub fn refused(&mut self, op: &str, why: &str) {
        self.inflight = None;
        self.outcome = Some((format!("{op}: {why}"), Instant::now()));
    }

    fn ack(&mut self, ack: &Managed) {
        let asked = self
            .inflight
            .take_if(|(op, _)| op["op"] == ack.op.as_str())
            .map(|(op, _)| op);
        if let Some(op) = &asked {
            match (ack.ok, ack.code.as_deref()) {
                (false, Some(WORKTREE_DIRTY)) => {
                    self.ask_to_lose(op, ack.message.as_deref().unwrap_or_default());
                    return;
                }
                (true, _) if ack.op == "worktree.list" => {
                    self.list_worktrees(op, ack.worktrees.as_ref());
                    return;
                }
                _ => {}
            }
        }
        if HANDOVERS.contains(&ack.op.as_str()) {
            match (ack.ok, ack.code.as_deref()) {
                (false, Some("busy")) => {
                    if self.handing.is_some() {
                        self.ask_to_interrupt(ack.message.as_deref().unwrap_or_default());
                    }
                    return;
                }
                _ => self.handing = None,
            }
        }
        if !ack.ok {
            let why = ack
                .message
                .clone()
                .filter(|m| !m.is_empty())
                .or_else(|| ack.code.clone())
                .unwrap_or_else(|| "refused, with nothing said".into());
            self.note(format!("{} was refused · {why}", ack.op));
            return;
        }
        // The pane at its new size is the answer.
        if ack.op == "pane.size" {
            return;
        }
        if ack.op == "layout.export" {
            match &ack.layout {
                Some(layout) => {
                    self.exported = Some(layout.clone());
                    self.note("layout.export · this tab's tree is held for layout.apply".into());
                }
                None => self.note("layout.export · the node acked without a layout".into()),
            }
            return;
        }
        // **A session's `id` is its bare name, not a node-qualified container id.** It names a
        // herdr server that joins the herd as a node of its own; treating it as a pane id
        // produced something shaped exactly like one that nothing can watch.
        let told = match (ack.op.starts_with("session."), &ack.id) {
            (true, Some(name)) => {
                self.session_settled(name, ack.op.as_str());
                format!("{} · the session {name} — it joins the herd as a node", ack.op)
            }
            _ if ack.op == "mcp.install" => match ack.installed {
                Some(false) => "Kampr MCP was already installed in Claude".to_string(),
                _ => "Kampr MCP installed into Claude".to_string(),
            },
            _ => format!("{} · done", ack.op),
        };
        self.note(told);
    }

    /// #241: a session ack is a promise the **host** already agrees — the node polls
    /// `herdr session list` before answering — so the cached answer may be moved on it. Nothing
    /// else here is ever moved ahead of the node.
    fn session_settled(&mut self, name: &str, op: &str) {
        let running = op == "session.create";
        match self.caps.sessions.iter_mut().find(|s| s.name == name) {
            Some(session) => session.running = running,
            None => self.caps.sessions.push(kampr_client::SessionCaps {
                name: name.to_string(),
                running,
                served: false,
            }),
        }
    }

    fn note(&mut self, text: String) {
        self.outcome = Some((text, Instant::now()));
    }

    /// The node's sentence is the question: it names what moving would stop.
    fn ask_to_interrupt(&mut self, why: &str) {
        let Some(mut op) = self.handing.take() else { return };
        op["interrupt"] = json!(true);
        let why = match why.is_empty() {
            true => "Claude is busy: moving it now stops what it is doing.".to_string(),
            false => why.to_string(),
        };
        self.open = Some(Modal::new(
            "Claude is busy",
            Stage::Confirm {
                lines: vec![why, "Stop it and move anyway?".into()],
                op,
            },
        ));
    }

    /// **Both halves, when both are true.** An op that is still outstanding is a fact about now,
    /// and letting the last outcome stand in front of it is how a client comes to look settled
    /// while it is still waiting on something.
    pub fn notice(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some((text, at)) = &self.outcome
            && at.elapsed() < NOTICE
        {
            parts.push(text.clone());
        }
        if let Some((op, at)) = &self.inflight
            && at.elapsed() < waited(op, NOTICE)
        {
            let name = op["op"].as_str().unwrap_or_default();
            parts.push(match deadline::of(name) {
                Some(_) => format!("{name} · still going"),
                None => format!("{name} sent"),
            });
        }
        match parts.is_empty() {
            true => None,
            false => Some(parts.join(" · ")),
        }
    }
}

fn popup(modal: &mut Modal, buf: &mut Buffer, area: Rect, t: &Theme) -> (Rect, Vec<Rect>) {
    let width = WIDTH.min(area.width);
    let mut lines = body(modal, width.saturating_sub(4) as usize, t);
    let height = (lines.len() as u16 + 2).min(area.height);
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    let room = height.saturating_sub(2) as usize;
    modal.room = room;
    let mut foot = String::new();
    let mut choices = Vec::new();
    if let Stage::Pick { rows, at, top } = &mut modal.stage {
        *top = crate::popup::shown(*top, *at, room).start;
        lines = lines.into_iter().skip(*top).take(room).collect();
        if rows.len() > room {
            foot = format!(
                " {} of {} · a key out of sight is shown first ",
                *at + 1,
                rows.len()
            );
        }
        choices.extend((0..lines.len() as u16).map(|i| Rect {
            x: rect.x + 1,
            y: rect.y + 1 + i,
            width: rect.width.saturating_sub(2),
            height: 1,
        }));
    }
    Clear.render(rect, buf);
    Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(t.accent))
                .title(Span::styled(
                    format!(" {} ", modal.title),
                    Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
                ))
                .title_bottom(Span::styled(foot, Style::default().fg(t.mute))),
        )
        .style(Style::default().bg(t.surface))
        .render(rect, buf);
    (rect, choices)
}

/// The sizes `pane.size` offers, and the only place in Kampr that reshapes a pane.
///
/// A menu rather than a typed number because these three are the ones worth having and every one
/// of them clears the node's floor — a pane keeps the size it is given, so an operator who can type
/// `40` into a prompt is an operator who can lock a pane at 40 columns for everybody.
///
/// The complement to `zoom` above rather than a replacement for it: `pane.zoom` moves the PTY only
/// when a client is attached and does nothing at all headless (#265), and this is the other half.
fn size_menu(at: &str, matched: Matched) -> Next {
    let rows = [(80, 24), (120, 40), (200, 50)]
        .into_iter()
        .map(|(cols, rows)| Row {
            key: None,
            label: format!("{cols}x{rows}"),
            note: String::new(),
            next: Next::Confirm {
                lines: vec![
                    format!("Resize {at} to {cols}x{rows}?"),
                    "Kampr claims the PTY to do it and hands it straight back. On a headless \
                     pane the size stays (#219); on one somebody has open at their desk it \
                     reverts the moment the claim is released (#19) and their screen is wrong \
                     while it is held (#298). The reply says which happened rather than assuming."
                        .into(),
                ],
                op: json!({ "op": "pane.size", "at": at, "cols": cols, "rows": rows }),
            },
        })
        .collect();
    let mut rows: Vec<Row> = rows;
    // **The standing intent, and its off switch** (ADR 0013). Offered only where it could be
    // granted: `pane.size`'s floor is 80x24 and a window below it would be refused anyway.
    if matched.cols >= MATCH_MIN_COLS && matched.rows >= MATCH_MIN_ROWS {
        rows.push(match matched.on {
            true => Row {
                key: Some('m'),
                label: "stop matching this window".into(),
                note: "let the pane go back to the size it was".into(),
                next: Next::Send(json!({ "op": "pane.size", "at": at, "mode": "release" })),
            },
            false => Row {
                key: Some('m'),
                label: format!("match this window · {}x{}", matched.cols, matched.rows),
                note: "hold the pane at this terminal's size for as long as it is open".into(),
                next: Next::Confirm {
                    lines: vec![
                        format!("Hold {at} at {}x{} while it is open?", matched.cols, matched.rows),
                        "Kampr keeps the PTY claimed for as long as you are looking at the pane, \
                         so the size sticks even on a pane somebody has open at their desk — and \
                         their screen is wrong the whole time (#298). Letting go puts the pane back \
                         to the size it is now, unless something else has moved it meanwhile."
                            .into(),
                    ],
                    op: json!({ "op": "pane.size", "at": at,
                                "cols": matched.cols, "rows": matched.rows, "mode": "match" }),
                },
            },
        });
    }
    Next::Pick {
        title: "pane size".into(),
        rows,
    }
}

/// The node's `manage::MIN_COLS`/`MIN_ROWS`, restated because this crate does not depend on it.
/// A window below this is never offered the switch and never claims: `pane.size` refuses it, and
/// an op that is always refused is a toast the operator cannot act on.
pub const MATCH_MIN_COLS: u16 = 80;
pub const MATCH_MIN_ROWS: u16 = 24;

/// herdr's own pane menu, in its order: rename, the two splits, zoom, close — with `focus` and
/// `size` from Kampr's own list because they are the two the pointer is the natural way to reach.
///
/// `Send right-clicks to pane` is not here and cannot be: it is this client's passthrough toggle,
/// which sends nothing and is `prefix m`. A pane that has it armed never opens this menu at all.
fn pane_rows(entry: &PaneEntry, matched: Matched) -> Vec<Row> {
    let at = entry.id.as_str();
    if crate::kind::muffit(entry) {
        return vec![Row {
            key: Some('c'),
            label: "close".into(),
            note: "stop this muffit session".into(),
            next: close(at, "muffit session"),
        }];
    }
    let herdr = of_herdr(entry);
    let rows = vec![
        Row {
            key: Some('r'),
            label: "rename".into(),
            note: "name it, or clear the name it has".into(),
            next: rename(at, "pane", entry.label.clone(), Empty::Null),
        },
        Row {
            key: Some('s'),
            label: "split right".into(),
            note: "side by side".into(),
            next: split(entry, "right"),
        },
        Row {
            key: Some('d'),
            label: "split down".into(),
            note: "one above the other".into(),
            next: split(entry, "down"),
        },
        Row {
            key: Some('f'),
            label: "focus".into(),
            note: "put this pane in front at the desk".into(),
            next: Next::Send(json!({ "op": "focus", "at": at })),
        },
        Row {
            key: Some('z'),
            label: "zoom".into(),
            note: "give this pane the tab, at the desk".into(),
            next: zoom(at),
        },
        Row {
            key: Some('w'),
            label: "size".into(),
            note: "give this pane a real width, if it was born tiny".into(),
            next: size_menu(at, matched),
        },
        Row {
            key: Some('c'),
            label: "close".into(),
            note: "end it, and whatever it is running".into(),
            next: close(at, "pane"),
        },
    ];
    let mut rows: Vec<Row> = rows
        .into_iter()
        .filter(|r| herdr || !matches!(r.label.as_str(), "focus" | "zoom"))
        .collect();
    rows.extend(programs(entry));
    rows
}

fn file_rows(entry: &PaneEntry) -> [Row; 2] {
    let dir = entry.cwd.clone().unwrap_or_else(|| "~".into());
    let row = |key, label: &str, note: &str, ask| Row {
        key: Some(key),
        label: label.into(),
        note: note.into(),
        next: Next::Browse(entry.node_id.clone(), ask),
    };
    use crate::files::Ask;
    [
        row('b', "files", "browse the folder it is in", Ask::Dir(dir.clone())),
        row('v', "changes", "what git says of that folder", Ask::Repo(dir)),
    ]
}

fn automates(caps: &Caps, role: Role) -> bool {
    caps.autos && role == Role::Full
}

fn automate_row(entry: &PaneEntry) -> Row {
    Row {
        key: Some('a'),
        label: "automate".into(),
        note: "rules about this session".into(),
        next: Next::Automate(entry.id.clone()),
    }
}

fn port_rows(entry: &PaneEntry) -> Vec<Row> {
    let ports = entry.ports.iter().flatten();
    ports
        .map(|port| Row {
            key: None,
            label: format!("open :{port}"),
            note: "what it is serving, in your browser".into(),
            next: Next::Port(ForwardTo::front_page(entry.node_id.clone(), *port)),
        })
        .collect()
}

const WORKTREE_DIRTY: &str = "worktree_dirty";

/// The one answer that is a list: `pane.tags` replaces them all, so nothing typed is none.
const TAGS: &str = "tags";

pub(crate) fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| word.trim_start_matches('#').to_lowercase())
        .filter(|word| !word.is_empty())
        .collect()
}

fn tag_row(herd: &Herd, entry: &PaneEntry) -> Option<Row> {
    let said: Vec<String> = entry.tags.iter().map(|tag| format!("#{tag}")).collect();
    takes(herd, &entry.node_id, "pane.tags").then(|| Row {
        key: Some('#'),
        label: "tags".into(),
        note: "words to find it by: #tag in the goto box".into(),
        next: Next::Ask(Ask {
            prompt: match said.is_empty() {
                true => "It has no tags. Tag it with what?".into(),
                false => format!("Tagged {}. Tag it with what instead?", said.join(" ")),
            },
            hint: "words split by spaces · enter with nothing typed takes them all off".into(),
            op: json!({ "op": "pane.tags", "at": entry.id }),
            field: TAGS,
            empty: Empty::Omit,
        }),
    })
}

/// How long an unanswered op is treated as under way: git works on a checkout far longer than
/// `usual`.
fn waited(op: &Value, usual: Duration) -> Duration {
    deadline::of(op["op"].as_str().unwrap_or_default()).unwrap_or_default() + usual
}

/// Whether a node takes an op that older ones have never heard of.
fn takes(herd: &Herd, node: &str, op: &str) -> bool {
    herd.node(node).is_some_and(|n| n.ops.iter().any(|o| o == op))
}

fn listing(op: Value) -> Row {
    Row {
        key: Some('l'),
        label: "list".into(),
        note: "this repository's worktrees, to open or remove".into(),
        next: Next::Send(op),
    }
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
struct Tree {
    path: String,
    branch: Option<String>,
    main: bool,
    dirty: bool,
    open: Option<String>,
    /// Its directory has been deleted and git still lists it.
    gone: bool,
    /// Commits made in it that no branch or tag has.
    commits: usize,
    /// What git ignores in it, in the node's words.
    ignored: Option<String>,
}

impl Tree {
    fn loose(&self) -> Option<String> {
        match self.commits {
            0 => None,
            1 => Some("1 commit on no branch".into()),
            n => Some(format!("{n} commits on no branch")),
        }
    }

    fn name(&self) -> String {
        self.branch
            .clone()
            .unwrap_or_else(|| crate::sidebar::short(&self.path).to_string())
    }

    fn note(&self) -> String {
        let loose = self.loose();
        [
            Some(self.path.as_str()),
            self.main.then_some("the repository itself"),
            self.gone.then_some("its directory is already gone"),
            self.dirty.then_some("changed"),
            loose.as_deref(),
            self.open.as_ref().map(|_| "open"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }

    /// `repo` is the main worktree, where git is asked about one that is gone.
    fn choices(&self, asked: &Value, repo: Option<&str>) -> Next {
        let op = |name: &str| {
            let mut op = json!({ "op": name, "node": asked["node"], "path": self.path });
            if asked["provider"].is_string() {
                op["provider"] = asked["provider"].clone();
            }
            op
        };
        let mut rows = Vec::new();
        if !self.gone {
            rows.push(Row {
                key: Some('o'),
                label: "open".into(),
                note: format!("a session in {}", self.path),
                next: Next::Send(op("worktree.open")),
            });
        }
        if !self.main && self.open.is_none() {
            let mut remove = op("worktree.remove");
            if let Some(repo) = repo {
                remove["cwd"] = json!(repo);
            }
            let note = match self.gone {
                true => "take it off git's list; the branch stays",
                false => "delete the directory; the branch stays",
            };
            let mut lines = vec![format!("Remove the worktree at {}?", self.path)];
            if self.gone {
                lines.push("Its directory is already gone; git's record of it goes too.".into());
            }
            if let Some(ignored) = &self.ignored {
                lines.push(format!("Also deletes ignored files: {ignored}"));
            }
            if self.branch.is_some() {
                lines.push("Its branch stays.".into());
            }
            rows.push(Row {
                key: Some('d'),
                label: "remove".into(),
                note: note.into(),
                next: Next::Confirm { lines, op: remove },
            });
        }
        Next::Pick {
            title: self.name(),
            rows,
        }
    }
}

/// Where a Kampr session stands among the others on its machine, and its screen emptied.
fn arranging(herd: &Herd, entry: &PaneEntry) -> Vec<Row> {
    let at = entry.id.as_str();
    let can = |op: &str| takes(herd, &entry.node_id, op);
    let row = |label: &str, note: &str, next: Next| Row {
        key: None,
        label: label.into(),
        note: note.into(),
        next,
    };
    let mut rows = Vec::new();
    if can("pane.clear") && crate::kind::has_terminal(entry) {
        rows.push(row(
            "clear",
            "empty its screen and scrollback, keeping the prompt",
            Next::Send(json!({ "op": "pane.clear", "at": at })),
        ));
    }
    if entry.provider.as_deref() != Some("native") {
        return rows;
    }
    let others: Vec<&PaneEntry> = herd
        .panes
        .iter()
        .filter(|p| {
            p.id != at
                && p.node_id == entry.node_id
                && p.provider.as_deref() == Some("native")
                && p.exited.is_none()
        })
        .collect();
    let pick = |title: &str, panes: Vec<&PaneEntry>, op: &dyn Fn(&str) -> Value| Next::Pick {
        title: title.into(),
        rows: panes
            .iter()
            .enumerate()
            .map(|(i, p)| Row {
                key: digit(i),
                label: crate::sidebar::name(p),
                note: p.cwd.clone().unwrap_or_default(),
                next: Next::Send(op(&p.id)),
            })
            .collect(),
    };
    let beside: Vec<&PaneEntry> = others
        .iter()
        .copied()
        .filter(|p| p.tab_id.is_none() || p.tab_id != entry.tab_id)
        .collect();
    let split: Vec<&PaneEntry> = others
        .iter()
        .copied()
        .filter(|p| p.tab_id.is_some() && p.tab_id == entry.tab_id)
        .collect();
    if can("native.move") && !beside.is_empty() {
        for (label, direction) in [("move right of", "right"), ("move below", "down")] {
            rows.push(row(
                label,
                "split it with another session",
                pick(
                    label,
                    beside.clone(),
                    &|id| json!({ "op": "native.move", "at": at, "beside": id, "direction": direction }),
                ),
            ));
        }
    }
    if can("native.swap") && !split.is_empty() {
        rows.push(row(
            "swap with",
            "trade places with a session in this split",
            pick(
                "swap with",
                split.clone(),
                &|id| json!({ "op": "native.swap", "at": at, "with": id }),
            ),
        ));
    }
    if can("native.move") && !split.is_empty() {
        rows.push(row(
            "unsplit",
            "take it out of its split",
            Next::Send(json!({ "op": "native.move", "at": at })),
        ));
    }
    if can("native.move") && entry.workspace_id.is_some() {
        rows.push(row(
            "leave",
            "take it out of its workspace",
            Next::Send(json!({ "op": "native.move", "at": at, "workspace": null })),
        ));
    }
    rows
}

const HANDOVERS: [&str; 2] = ["claude.to_terminal", "claude.from_terminal"];

/// The hand-overs docs/21 names: a headless Claude to a terminal and back, and its end.
fn claude_rows(herd: &Herd, entry: &PaneEntry) -> Vec<Row> {
    let at = entry.id.as_str();
    if crate::kind::headless(entry) {
        return vec![
            Row {
                key: Some('t'),
                label: "open in terminal".into(),
                note: "carry this conversation into a Kampr session running claude".into(),
                next: Next::Send(json!({ "op": "claude.to_terminal", "at": at })),
            },
            Row {
                key: Some('e'),
                label: "end".into(),
                note: "stop this Claude; the conversation stays resumable".into(),
                next: Next::Confirm {
                    lines: vec!["End this conversation? Claude stops and the pane leaves the herd.".into()],
                    op: json!({ "op": "claude.end", "at": at }),
                },
            },
        ];
    }
    let claude_on = herd.node(&entry.node_id).is_some_and(|n| n.claude == Some(true));
    match entry.provider.as_deref() == Some("native") && entry.agent.as_deref() == Some("claude") && claude_on
    {
        true => vec![Row {
            key: Some('h'),
            label: "continue without terminal".into(),
            note: "hang up this Claude and resume it headless".into(),
            next: Next::Send(json!({ "op": "claude.from_terminal", "at": at })),
        }],
        false => Vec::new(),
    }
}

/// OSC 7501's records under the pane (docs/24), to read: a row is a fact, not an op.
fn programs(entry: &PaneEntry) -> Option<Row> {
    let records = crate::program::records(entry);
    (!records.is_empty()).then(|| Row {
        key: Some('g'),
        label: "programs".into(),
        note: format!("{} reported over OSC 7501", records.len()),
        next: Next::Pick {
            title: "programs".into(),
            rows: records
                .into_iter()
                .map(|r| Row {
                    key: None,
                    label: format!("{}{}  ", "  ".repeat(r.depth), r.name),
                    note: r.note,
                    next: Next::Pick {
                        title: "programs".into(),
                        rows: Vec::new(),
                    },
                })
                .collect(),
        },
    })
}

/// A pane id carries its workspace and **never its tab**, so a pane whose entry has no `tab_id`
/// has no tab menu at all — absent, not empty.
fn tab_rows(entry: &PaneEntry) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Some(at) = entry.workspace_id.as_deref() {
        rows.push(Row {
            key: Some('t'),
            label: "new tab".into(),
            note: "another tab in this workspace".into(),
            next: Next::Ask(Ask {
                prompt: "What is the tab called?".into(),
                hint: match of_herdr(entry) {
                    true => "enter with nothing typed lets herdr name it".into(),
                    false => "enter with nothing typed numbers it".into(),
                },
                op: json!({ "op": "tab.create", "at": at }),
                field: "label",
                empty: Empty::Omit,
            }),
        });
    }
    let Some(at) = entry.tab_id.as_deref() else {
        return rows;
    };
    if of_herdr(entry) {
        rows.push(Row {
            key: Some('r'),
            label: "rename".into(),
            note: "a tab needs a name".into(),
            next: rename(at, "tab", entry.tab.clone(), Empty::Refuse),
        });
    }
    rows.push(Row {
        key: Some('c'),
        label: "close".into(),
        note: "every pane in it goes too".into(),
        next: close(at, "tab"),
    });
    rows
}

fn space_rows(entry: &PaneEntry) -> Vec<Row> {
    let Some(at) = entry.workspace_id.as_deref() else {
        return Vec::new();
    };
    vec![
        Row {
            key: Some('r'),
            label: "rename".into(),
            note: "a workspace needs a name".into(),
            next: rename(at, "workspace", entry.workspace.clone(), Empty::Refuse),
        },
        Row {
            key: Some('c'),
            label: "close".into(),
            note: "every tab and pane in it goes too".into(),
            next: close(at, "workspace"),
        },
    ]
}

fn zoom(at: &str) -> Next {
    Next::Confirm {
        lines: vec![
            format!("Zoom {at} at the desk?"),
            "herdr gives the pane the whole tab and hands it back on the next toggle. It is not \
             this client's own zoom: #265 measured the PTY going 84 to 171 columns under an \
             attached client, so a program in it is redrawn at a size it did not ask for."
                .into(),
            "It also clears the operator's unread marks for every pane in that tab. herdr routes \
             a zoom through focus before it decides whether the zoom changes anything, so even a \
             toggle that does nothing destroys `done` for the whole tab (#515)."
                .into(),
        ],
        op: json!({ "op": "pane.zoom", "at": at, "mode": "toggle" }),
    }
}

fn stage_of(next: Next) -> Stage {
    match next {
        Next::Pick { rows, .. } => Stage::Pick { rows, at: 0, top: 0 },
        // The buffer starts **empty** rather than seeded with the current name, because an empty
        // answer means something here: it clears a pane's label, and there is no other way back.
        Next::Ask(ask) => Stage::Ask {
            ask,
            buf: Field::default(),
        },
        Next::Confirm { lines, op } => Stage::Confirm { lines, op },
        // Both callers take `Send` before they reach this: an op with nothing left to collect is
        // fired rather than staged.
        Next::Send(op) => unreachable!("a bare send never becomes a stage: {op}"),
        Next::Make(making, _) => unreachable!("{making:?} has a form of its own"),
        Next::Browse(..) => unreachable!("the file browser is a screen of its own"),
        Next::Port(target) => unreachable!("{target:?} is opened, not asked about"),
        Next::Copy(text) => unreachable!("{text} is copied, not asked about"),
        Next::Automate(_) => unreachable!("rules have a page of their own"),
    }
}

fn body<'a>(modal: &Modal, width: usize, t: &Theme) -> Vec<Line<'a>> {
    match &modal.stage {
        Stage::Pick { rows, at, .. } => rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let on = i == *at;
                let mark = match on {
                    true => "\u{25b8}",
                    false => " ",
                };
                let key = row.key.map(|k| k.to_string()).unwrap_or_else(|| " ".into());
                Line::from(vec![
                    Span::styled(
                        format!(" {mark} {key}  "),
                        Style::default().fg(match on {
                            true => t.accent,
                            false => t.mute,
                        }),
                    ),
                    Span::styled(
                        format!("{:<12}", row.label),
                        Style::default()
                            .fg(match on {
                                true => t.accent_hi,
                                false => t.text,
                            })
                            .add_modifier(match on {
                                true => Modifier::BOLD,
                                false => Modifier::empty(),
                            }),
                    ),
                    Span::styled(row.note.clone(), Style::default().fg(t.dim)),
                ])
            })
            .collect(),
        Stage::Ask { ask, buf } => {
            let mut lines = vec![Line::from(Span::styled(
                format!(" {}", ask.prompt),
                Style::default().fg(t.text),
            ))];
            lines.push(Line::from(Span::styled(
                format!(" \u{276f} {}", buf.marked('▏')),
                Style::default().fg(t.accent_hi).add_modifier(Modifier::BOLD),
            )));
            for line in wrap(&ask.hint, width) {
                lines.push(Line::from(Span::styled(
                    format!(" {line}"),
                    Style::default().fg(t.dim),
                )));
            }
            lines
        }
        Stage::Confirm { lines, .. } => {
            let mut out = Vec::new();
            for (i, para) in lines.iter().enumerate() {
                if i > 0 {
                    out.push(Line::from(""));
                }
                let style = match i {
                    0 => Style::default().fg(t.text).add_modifier(Modifier::BOLD),
                    _ => Style::default().fg(t.dim),
                };
                for line in wrap(para, width) {
                    out.push(Line::from(Span::styled(format!(" {line}"), style)));
                }
            }
            out
        }
    }
}

/// A word longer than the line, a path or a `PATH=`, is broken across lines rather than cut.
pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines = Vec::new();
    let mut line = String::new();
    let pieces = text.split_whitespace().flat_map(|word| {
        let chars: Vec<char> = word.chars().collect();
        chars.chunks(width).map(String::from_iter).collect::<Vec<_>>()
    });
    for word in pieces {
        let word = word.as_str();
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn digit(i: usize) -> Option<char> {
    (i < 9).then(|| char::from(b'1' + i as u8))
}

/// The machines a `node`-scoped op may name are the herd's, **never `caps.sessions`**. A session
/// that is running and not served is not a node of this herd and never will be, so a workspace
/// made in one would be a workspace nothing here can reach.
///
/// An offline **local** node is still one of them: `online` there means only that its herdr is
/// stopped, the wire to it is the connection this client is already talking over, and a manage op
/// arriving at a node whose herdr is stopped starts it (#324, #325). Hiding the row would leave
/// the operator looking at a machine with nothing they can do to it — which is the whole of
/// visiting a host nobody has logged into for a month.
///
/// An offline **peer** is not: `online` false there can equally mean the mesh link is down, and
/// nothing in the herd tells the two apart.
fn reachable(herd: &Herd) -> Vec<&NodeEntry> {
    herd.ordered_nodes()
        .into_iter()
        .filter(|n| herdr_on(n) && (n.online || n.kind == "local"))
        .collect()
}

fn kampr_nodes(herd: &Herd) -> Vec<&NodeEntry> {
    herd.ordered_nodes()
        .into_iter()
        .filter(|n| n.is_reachable() && n.native == Some(true))
        .collect()
}

pub(crate) fn herdr_on(node: &NodeEntry) -> bool {
    node.herdr != Some(false)
}

fn of_herdr(entry: &PaneEntry) -> bool {
    entry.provider.is_none()
}

/// The session a machine's `+` makes: the login shell, with nothing decided.
pub fn quick(node: &NodeEntry) -> Value {
    match node.native {
        Some(true) => json!({ "op": "native.create", "node": node.id }),
        _ => json!({ "op": "workspace.create", "node": node.id }),
    }
}

/// The focused pane's machine, or the one this client connects through.
fn shell(herd: &Herd, entry: Option<&PaneEntry>) -> Option<Row> {
    let node = entry
        .and_then(|e| herd.node(&e.node_id))
        .or_else(|| herd.nodes.iter().find(|n| n.kind == "local"))
        .or_else(|| herd.ordered_nodes().first().copied())
        .filter(|n| n.is_reachable() && (n.native == Some(true) || herdr_on(n)))?;
    Some(Row {
        key: Some('+'),
        label: "shell".into(),
        note: format!("a shell on {}, now", node.name),
        next: Next::Send(quick(node)),
    })
}

fn native(herd: &Herd, entry: Option<&PaneEntry>) -> Vec<Row> {
    let mut rows = Vec::new();
    let nodes = kampr_nodes(herd);
    if !nodes.is_empty() {
        rows.push(Row {
            key: Some('p'),
            label: "kampr".into(),
            note: "a session Kampr keeps".into(),
            next: on_a_node(&nodes, "new kampr session on", |node| {
                Next::Ask(Ask {
                    prompt: format!("What runs in the new session on {node}?"),
                    hint: "enter with nothing typed starts the login shell".into(),
                    op: json!({ "op": "native.create", "node": node }),
                    field: "command",
                    empty: Empty::Omit,
                })
            }),
        });
    }
    rows.extend(entry.into_iter().flat_map(|e| kept_rows(herd, e)));
    rows
}

/// What a session Kampr keeps offers beside the ops every pane has.
fn kept_rows(herd: &Herd, entry: &PaneEntry) -> Vec<Row> {
    let mut rows = Vec::new();
    if entry.provider.as_deref() != Some("native") {
        return rows;
    }
    if entry.exited.is_some() {
        rows.push(Row {
            key: Some('x'),
            label: "forget".into(),
            note: "delete this ended session and its log".into(),
            next: Next::Send(json!({ "op": "native.forget", "at": entry.id })),
        });
    } else if entry.detached == Some(true) && herd.nodes.iter().any(|n| n.id == entry.node_id && herdr_on(n))
    {
        rows.push(Row {
            key: Some('h'),
            label: "on desk".into(),
            note: "open it in a herdr pane".into(),
            next: Next::Send(json!({ "op": "native.desk", "at": entry.id })),
        });
    }
    rows
}

/// A conversation with no terminal of its own in front of it.
fn makings(herd: &Herd) -> Vec<Row> {
    let row = |key, label: &str, note: &str, making, nodes: Vec<&NodeEntry>| {
        (!nodes.is_empty()).then(|| Row {
            key: Some(key),
            label: label.into(),
            note: note.into(),
            next: on_a_node(&nodes, "on which machine", |node| {
                Next::Make(making, node.to_string())
            }),
        })
    };
    let nodes = |serves: fn(&NodeEntry) -> Option<bool>| {
        herd.ordered_nodes()
            .into_iter()
            .filter(|n| n.is_reachable() && serves(n) == Some(true))
            .collect::<Vec<_>>()
    };
    [
        row(
            'c',
            "claude",
            "Claude without a terminal",
            Making::Claude,
            nodes(|n| n.claude),
        ),
        row(
            'u',
            "muffit",
            "a muffit session",
            Making::Muffit,
            nodes(|n| n.muffit),
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn on_a_node(nodes: &[&NodeEntry], what: &str, then: impl Fn(&str) -> Next) -> Next {
    if let [only] = nodes {
        return then(&only.id);
    }
    Next::Pick {
        title: what.to_string(),
        rows: nodes
            .iter()
            .enumerate()
            .map(|(i, node)| Row {
                key: digit(i),
                label: node.name.clone(),
                note: node.kind.clone(),
                next: then(&node.id),
            })
            .collect(),
    }
}

/// `rename` routes by the target's own type, and only a **pane's** label is nullable — herdr's
/// tab and workspace renames take a required string, so there is nothing to clear them to.
fn rename(at: &str, kind: &str, current: Option<String>, empty: Empty) -> Next {
    Next::Ask(Ask {
        prompt: match current {
            Some(now) => format!("This {kind} is called \"{now}\". Call it what?"),
            None => format!("This {kind} has no name. Call it what?"),
        },
        hint: match empty {
            Empty::Null => "enter with nothing typed clears the label".into(),
            _ => format!("a {kind} needs a name — enter with nothing typed does nothing"),
        },
        op: json!({ "op": "rename", "at": at }),
        field: "label",
        empty,
    })
}

/// The same close, widened to the group the node just counted.
fn group_close(refused: &Value) -> Value {
    let mut op = refused.clone();
    op["group"] = Value::Bool(true);
    op
}

fn close(at: &str, kind: &str) -> Next {
    Next::Confirm {
        lines: vec![
            format!("Close this {kind}?"),
            match kind {
                "muffit session" => "It stops, and whatever it is running stops with it.".into(),
                _ => format!("{at} — the shells in it end, and so does whatever they are running."),
            },
        ],
        op: json!({ "op": "close", "at": at }),
    }
}

/// **Say what a split will do before doing it.** It is not a violation of ADR 0002 — that
/// invariant is about the side effects of *viewing* — but a pane's geometry moving under somebody
/// else is announced nowhere, and #298 is what that costs: a desk drew a 50-column box around a
/// 70-column PTY and cropped a line mid-word, with no error at either end.
/// A native session splits by starting another beside it in the node's own tree, which reshapes
/// nobody's desk, so only herdr's split is asked about first.
fn split(entry: &PaneEntry, direction: &str) -> Next {
    let at = entry.id.as_str();
    if entry.provider.as_deref() == Some("native") {
        return Next::Send(json!({ "op": "pane.split", "at": at, "direction": direction, "cwd": entry.cwd }));
    }
    Next::Confirm {
        lines: vec![
            format!("Split {at} {direction}?"),
            "herdr re-lays out the whole tab, so every pane in it changes size — on this screen \
             and on anyone attached at the desk."
                .into(),
            "A program that has already drawn its box is not told. #298 measured that: a pane \
             reshaped under an attached client went on drawing the old one, and the line that \
             came back whole from the API appeared at the desk cropped."
                .into(),
        ],
        op: json!({ "op": "pane.split", "at": at, "direction": direction, "ratio": 0.5 }),
    }
}

fn title_of(action: Action) -> String {
    use Action::*;
    match action {
        NewWorkspace => "manage",
        NewTab => "tab",
        RenameTab => "rename tab",
        CloseTab => "close tab",
        RenameWorkspace => "rename workspace",
        CloseWorkspace => "close workspace",
        SplitVertical | SplitHorizontal => "split",
        ClosePane => "close pane",
        RenamePane => "rename pane",
        NewWorktree => "worktree",
        _ => "manage",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kampr_core::provider::PaneInfo;

    #[test]
    fn a_worktree_op_is_shown_under_way_and_not_sent_twice_until_it_is_answered() {
        for (op, under_way) in [("worktree.remove", true), ("pane.close", false)] {
            let op = json!({ "op": op });
            let Some(then) = Instant::now().checked_sub(Duration::from_secs(60)) else {
                return;
            };
            let mut manage = Manage {
                inflight: Some((op.clone(), then)),
                ..Manage::default()
            };
            assert_eq!(manage.notice().is_some(), under_way, "{op}");
            assert_eq!(manage.sent(op.clone()), !under_way, "{op}");
        }
    }

    /// Focus and zoom are herdr's desk; a session Kampr keeps has neither, and the node refuses
    /// both on one.
    #[test]
    fn a_kampr_sessions_pane_menu_offers_nothing_only_herdr_can_do() {
        let info = PaneInfo {
            pane_id: "n:s1".into(),
            ..PaneInfo::default()
        };
        let mut entry = PaneEntry::new("n", &info, false);
        let labels = |entry: &PaneEntry| -> Vec<String> {
            pane_rows(entry, Matched::default())
                .into_iter()
                .map(|r| r.label)
                .collect()
        };
        assert!(labels(&entry).contains(&"zoom".to_string()));
        entry.provider = Some("native".into());
        let kept = labels(&entry);
        assert!(!kept.iter().any(|l| l == "focus" || l == "zoom"), "{kept:?}");
        assert!(kept.iter().any(|l| l == "close"), "{kept:?}");
    }

    /// A Kampr tab's name is its number, so the node refuses a rename of one; the menu offers none.
    #[test]
    fn a_kampr_tab_offers_no_rename_and_says_nothing_of_herdr() {
        let info = PaneInfo {
            pane_id: "n:s1".into(),
            tab_id: Some("k:s1".into()),
            workspace_id: Some("kw:main".into()),
            ..PaneInfo::default()
        };
        let mut entry = PaneEntry::new("n", &info, false);
        entry.provider = Some("native".into());
        let rows = tab_rows(&entry);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert!(!labels.contains(&"rename"), "{labels:?}");
        assert!(labels.contains(&"close"), "{labels:?}");
        let said = format!("{:?}", rows.iter().map(|r| &r.next).collect::<Vec<_>>());
        assert!(!said.contains("herdr"), "{said}");
    }
}
