mod card;
mod fire;
mod install;
pub mod launch;
mod listen;
mod ordered;
mod route;

use crate::config::Config;
use crate::herd::HerdModel;
use crate::pending::Pending;
use crate::sessions::Sessions;
pub use card::plan_text;
use card::{Card, Pressed};
use kampr_core::provider::AgentStatus;
use kampr_core::wire::{FiredEntry, HooksScope, HooksState, PendingSource, ServerMsg};
use kampr_journal::claude::notified;
use route::{Proc, Routed};
use serde_json::{Value, json};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tokio::sync::{broadcast, oneshot, watch};
use tokio::task::JoinHandle;
use tracing::warn;

pub use install::command;

pub struct Hooks {
    socket: PathBuf,
    home: PathBuf,
    declined_at: PathBuf,
    asks: AtomicBool,
    sessions: Arc<Sessions>,
    herd: watch::Receiver<Arc<HerdModel>>,
    state: Mutex<State>,
    changed: watch::Sender<u64>,
    installs: watch::Sender<u64>,
    heard: broadcast::Sender<(String, String)>,
}

#[derive(Default)]
struct State {
    routes: HashMap<String, (String, Proc)>,
    hooked: HashMap<String, Proc>,
    asks: HashMap<String, VecDeque<Ask>>,
    live: HashMap<String, Live>,
    decided: HashMap<String, String>,
    recent: VecDeque<(std::time::Instant, u64)>,
    facts: HashMap<String, Facts>,
    fired: VecDeque<FiredEntry>,
    next: u64,
}

/// What a pane's hooks have said about its running turn, apart from its dialogs: the failure a
/// refused turn ended in, the tools in flight with their start times, the subagents it has
/// launched, and the shells Claude itself lists as still running.
#[derive(Default, Clone)]
pub struct Facts {
    pub failure: Option<Failure>,
    /// A tool in flight, by the call's own id, and when it started.
    pub tools: HashMap<String, SystemTime>,
    /// A tool that has come back, by the call's own id, and how it came back.
    pub tools_done: HashMap<String, bool>,
    pub subs: HashMap<String, Sub>,
    /// The running shells Claude's own `Stop` lists: its word for what is still going when a
    /// turn ends, against the list a reader would fold from the transcript.
    pub bg: Vec<Bg>,
}

/// The `error` a `StopFailure` hook carried (#652): the kind's word and the sentence it said.
#[derive(Clone, PartialEq, Eq)]
pub struct Failure {
    pub kind: String,
    pub text: String,
    pub at: SystemTime,
}

/// A subagent by the `agent_id` its hooks name: when it started, what kind of agent it is, and
/// when it stopped.
#[derive(Clone, PartialEq, Eq)]
pub struct Sub {
    pub kind: Option<String>,
    pub since: SystemTime,
    pub ended: Option<SystemTime>,
}

/// One of the tasks a `Stop`'s `background_tasks` lists: a shell, or what its `kind` says.
#[derive(Clone, PartialEq, Eq)]
pub struct Bg {
    pub id: String,
    pub kind: String,
    pub description: Option<String>,
    /// How it ended, once it has: a `Stop` lists what is running or about to be.
    pub over: Option<bool>,
}

const GONE: &str = "that question has already been answered";

/// Two hook entries for one event reach the node milliseconds apart (#713).
const TWICE: std::time::Duration = std::time::Duration::from_secs(1);

/// The socket of the machine's own node, the one with the default state directory.
pub const SOCKET: &str = "hooks.sock";

const PLAN_DRAWN: std::time::Duration = std::time::Duration::from_secs(1);
const PLAN_LOOK: std::time::Duration = std::time::Duration::from_secs(1);

struct Ask {
    id: u64,
    tool_use_id: Option<String>,
    card: Card,
    reply: oneshot::Sender<String>,
    tied: bool,
    blocked: bool,
}

impl Ask {
    fn key(&self) -> String {
        let base = match &self.tool_use_id {
            Some(tool) => tool.clone(),
            None => format!("hook-{}", self.id),
        };
        match self.card.step() {
            Some(step) => format!("{base}#{step}"),
            None => base,
        }
    }
}

struct Live {
    message: String,
    text: String,
}

impl Hooks {
    pub fn start(
        config: &Config,
        state_dir: &Path,
        sessions: Arc<Sessions>,
        herd: watch::Receiver<Arc<HerdModel>>,
    ) -> (Arc<Self>, Vec<JoinHandle<()>>) {
        let socket = socket(config, state_dir);
        let hooks = Self::new(config, state_dir, sessions, herd.clone(), socket);
        let mut tasks = vec![tokio::spawn(follow_herd(Arc::downgrade(&hooks), herd))];
        if !hooks.socket.as_os_str().is_empty() {
            match listen::bind(&hooks.socket) {
                Ok(listener) => tasks.push(tokio::spawn(listen::serve(Arc::downgrade(&hooks), listener))),
                Err(e) => {
                    listen::unserved(&hooks.socket, &e);
                    if e.kind() == std::io::ErrorKind::AddrInUse {
                        let (hooks, socket) = (Arc::downgrade(&hooks), hooks.socket.clone());
                        tasks.push(tokio::spawn(listen::serve_once_free(hooks, socket)));
                    }
                }
            }
        }
        (hooks, tasks)
    }

    pub fn new(
        config: &Config,
        state_dir: &Path,
        sessions: Arc<Sessions>,
        herd: watch::Receiver<Arc<HerdModel>>,
        socket: PathBuf,
    ) -> Arc<Self> {
        let declined_at = state_dir.join("claude-hooks.json");
        Arc::new(Self {
            home: config.journal_home(),
            asks: AtomicBool::new(!declined(&declined_at)),
            declined_at,
            sessions,
            herd,
            state: Mutex::new(State::default()),
            changed: watch::channel(0).0,
            installs: watch::channel(0).0,
            heard: broadcast::channel(64).0,
            socket,
        })
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    pub fn subscribe_installs(&self) -> watch::Receiver<u64> {
        self.installs.subscribe()
    }

    pub fn heard(&self) -> broadcast::Receiver<(String, String)> {
        self.heard.subscribe()
    }

    pub fn hooked(&self, pane: &str) -> bool {
        let claude = self.state.lock().unwrap().hooked.get(pane).cloned();
        claude.is_some_and(|c| c.alive())
    }

    pub fn question(&self, pane: &str) -> Option<Pending> {
        let state = self.state.lock().unwrap();
        let ask = state.asks.get(pane)?.front()?;
        let mut view = ask.card.view();
        view.id = Some(ask.key());
        Some(view)
    }

    /// Which question stands on each pane.
    pub fn standing(&self) -> HashMap<String, String> {
        let state = self.state.lock().unwrap();
        let shown = |(pane, queue): (&String, &VecDeque<Ask>)| Some((pane.clone(), queue.front()?.key()));
        state.asks.iter().filter_map(shown).collect()
    }

    pub fn decided(&self, pane: &str, id: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .decided
            .get(pane)
            .is_some_and(|d| d == id)
    }

    pub fn live(&self, pane: &str) -> Option<String> {
        self.state.lock().unwrap().live.get(pane).map(|l| l.text.clone())
    }

    /// What this pane's hooks have said about its running turn. A pane the hooks never spoke
    /// for answers nothing at all, and neither does one whose Claude has gone: a `SessionEnd` is
    /// not fired by a process that was killed.
    pub fn facts(&self, pane: &str) -> Option<Facts> {
        let facts = self.state.lock().unwrap().facts.get(pane).cloned()?;
        self.hooked(pane).then_some(facts)
    }

    pub fn answer(
        &self,
        pane: &str,
        key: &str,
        id: Option<&str>,
        text: Option<&str>,
    ) -> Option<Result<(), String>> {
        self.act(pane, id, |card| card.press(key, text))
    }

    pub fn submit(&self, pane: &str, id: Option<&str>) -> Option<Result<(), String>> {
        self.act(pane, id, Card::submit)
    }

    // An `id` is a press for one particular question; one that is not standing any more must
    // decide nothing, or a late press approves a request the operator never saw.
    fn act(
        &self,
        pane: &str,
        id: Option<&str>,
        how: impl FnOnce(&mut Card) -> Result<Pressed, String>,
    ) -> Option<Result<(), String>> {
        let mut state = self.state.lock().unwrap();
        let Some(queue) = state.asks.get_mut(pane).filter(|q| !q.is_empty()) else {
            return id.map(|_| Err(GONE.into()));
        };
        let head = queue.front_mut()?;
        let shown = head.key();
        if id.is_some_and(|id| id != shown) {
            return Some(Err(GONE.into()));
        }
        let outcome = match how(&mut head.card) {
            Err(why) => return Some(Err(why)),
            Ok(Pressed::Moved) => Ok(()),
            Ok(Pressed::Decided(reply)) => {
                if let Some(ask) = queue.pop_front() {
                    let _ = ask.reply.send(reply);
                }
                state.decided.insert(pane.to_string(), shown);
                Ok(())
            }
        };
        drop(state);
        self.bump();
        Some(outcome)
    }

    pub fn launch_settings(&self) -> Option<String> {
        if self.socket.as_os_str().is_empty() || !self.asks.load(Ordering::Relaxed) {
            return None;
        }
        Some(self.settings())
    }

    fn settings(&self) -> String {
        install::settings(&command())
    }

    pub fn frame(&self, pane: &str, project: Option<&Path>, claude: Option<u32>) -> ServerMsg {
        let hooks = self.seam_frame(project, claude);
        ServerMsg::ClaudeHooks {
            pane: pane.to_string(),
            state: hooks.state,
            scope: hooks.scope,
            ask: hooks.ask,
            project: hooks.project,
        }
    }

    pub fn seam_frame(
        &self,
        project: Option<&Path>,
        claude: Option<u32>,
    ) -> kampr_core::conversation::ClaudeHooks {
        let files = install::Files::new(&self.home, project);
        let (state, scope) = match files.status() {
            (HooksState::Absent, _)
                if claude.is_some_and(|pid| launch::started_with(pid, &self.settings())) =>
            {
                (HooksState::Current, None)
            }
            found => found,
        };
        kampr_core::conversation::ClaudeHooks {
            state,
            scope,
            ask: self.asks.load(Ordering::Relaxed),
            project: project.map(|p| p.display().to_string()),
        }
    }

    pub fn install(&self, project: Option<&Path>, mode: &str) -> Result<(), String> {
        let scope = match mode {
            "user" => HooksScope::User,
            "project" => HooksScope::Project,
            other => {
                return Err(format!(
                    "{other:?} is not a place hooks are installed: user or project"
                ));
            }
        };
        let files = install::Files::new(&self.home, project);
        let done = files.install(scope);
        self.installs.send_modify(|n| *n = n.wrapping_add(1));
        done
    }

    pub fn decline(&self) -> Result<(), String> {
        std::fs::write(&self.declined_at, json!({ "ask": false }).to_string())
            .map_err(|e| format!("{} could not be written: {e}", self.declined_at.display()))?;
        self.asks.store(false, Ordering::Relaxed);
        self.installs.send_modify(|n| *n = n.wrapping_add(1));
        Ok(())
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn ask(&self, pane: &str, event: &Value, card: Card) -> (u64, oneshot::Receiver<String>) {
        let (reply, answered) = oneshot::channel();
        let tied = card.tied();
        // Esc fires nothing (#626), so a request that arrives on a pane already blocked must be let
        // go when it stops being blocked, with no blocked edge of its own to see first.
        let blocked =
            tied && self.herd.borrow().pane(pane).map(|p| p.agent_status) == Some(AgentStatus::Blocked);
        let mut state = self.state.lock().unwrap();
        state.next += 1;
        let id = state.next;
        state.asks.entry(pane.to_string()).or_default().push_back(Ask {
            id,
            tool_use_id: event["tool_use_id"].as_str().map(str::to_string),
            card,
            reply,
            tied,
            blocked,
        });
        drop(state);
        self.bump();
        (id, answered)
    }

    /// What Claude's own dialog offers for a plan, read off it as it is drawn: which modes there are
    /// depends on how the session was started and on the account, and no hook is told (#708).
    async fn plan_answers(&self, pane: &str) -> Option<Vec<kampr_claude::plan::Answer>> {
        let session = self.sessions.route(pane)?;
        let local = session.local_pane(pane)?;
        let screen = crate::pending::Screen::of(&session, &local);
        let deadline = tokio::time::Instant::now() + PLAN_DRAWN;
        while tokio::time::Instant::now() < deadline {
            if let Some(found) = crate::pending::read(&screen, &local, Some("claude")).await
                && found.kind == Some(kampr_core::wire::PendingKind::Plan)
            {
                let labels = found.options.iter().map(|o| o.label.as_str());
                return Some(kampr_claude::plan::offered(labels));
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        None
    }

    /// Ctrl+g edits the standing plan's file at the desk, no second request says so, and what is
    /// approved is the file (#707). Never returns.
    async fn follow_plan(&self, pane: &str, id: u64, file: Option<PathBuf>) {
        let Some(file) = file else {
            return std::future::pending().await;
        };
        loop {
            tokio::time::sleep(PLAN_LOOK).await;
            let Ok(plan) = tokio::fs::read_to_string(&file).await else {
                continue;
            };
            if plan.trim().is_empty() {
                continue;
            }
            let moved = {
                let mut state = self.state.lock().unwrap();
                state
                    .asks
                    .get_mut(pane)
                    .and_then(|queue| queue.iter_mut().find(|ask| ask.id == id))
                    .is_some_and(|ask| ask.card.redrawn(plan))
            };
            if moved {
                self.bump();
            }
        }
    }

    fn release(&self, pane: &str, which: impl Fn(&Ask) -> bool) {
        let mut state = self.state.lock().unwrap();
        let Some(queue) = state.asks.get_mut(pane) else {
            return;
        };
        let before = queue.len();
        queue.retain(|ask| !which(ask));
        let moved = queue.len() != before;
        drop(state);
        if moved {
            self.bump();
        }
    }

    fn quiet(&self, pane: &str) {
        let had = self.state.lock().unwrap().live.remove(pane).is_some();
        if had {
            self.bump();
        }
    }

    fn fail(&self, pane: &str, kind: &str, text: &str) {
        let mut state = self.state.lock().unwrap();
        state.facts.entry(pane.to_string()).or_default().failure = Some(Failure {
            kind: kind.to_string(),
            text: text.to_string(),
            at: SystemTime::now(),
        });
        drop(state);
        self.bump();
    }

    fn tool_started(&self, pane: &str, event: &Value) {
        let Some(id) = event["tool_use_id"].as_str() else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        state
            .facts
            .entry(pane.to_string())
            .or_default()
            .tools
            .insert(id.to_string(), SystemTime::now());
        drop(state);
        self.bump();
    }

    fn tool_done(&self, pane: &str, tool_use_id: Option<&str>, ok: bool) {
        let Some(tool) = tool_use_id else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        let moved = state
            .facts
            .get_mut(pane)
            .and_then(|facts| facts.tools.remove(tool))
            .is_some();
        if let Some(facts) = state.facts.get_mut(pane) {
            facts.tools_done.insert(tool.to_string(), ok);
        }
        drop(state);
        if moved {
            self.bump();
        }
    }

    fn sub_started(&self, pane: &str, event: &Value) {
        let Some(id) = event["agent_id"].as_str() else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        state
            .facts
            .entry(pane.to_string())
            .or_default()
            .subs
            .entry(id.to_string())
            .or_insert_with(|| Sub {
                kind: event["agent_type"].as_str().map(str::to_string),
                since: SystemTime::now(),
                ended: None,
            });
        drop(state);
        self.bump();
    }

    fn sub_ended(&self, pane: &str, event: &Value) {
        let Some(id) = event["agent_id"].as_str() else {
            return;
        };
        let moved = self
            .state
            .lock()
            .unwrap()
            .facts
            .get_mut(pane)
            .and_then(|facts| facts.subs.get_mut(id))
            .map(|sub| {
                sub.ended = Some(SystemTime::now());
                true
            })
            .unwrap_or(false);
        if moved {
            self.bump();
        }
    }

    fn background(&self, pane: &str, event: &Value) {
        let tasks = event["background_tasks"].as_array().cloned().unwrap_or_default();
        let list: Vec<Bg> = tasks
            .iter()
            .filter_map(|t| {
                Some(Bg {
                    id: t["id"].as_str()?.to_string(),
                    kind: match t["type"].as_str() {
                        Some("subagent") => "agent".into(),
                        kind => kind.unwrap_or("shell").into(),
                    },
                    description: t["description"].as_str().map(str::to_string),
                    over: t["status"].as_str().and_then(notified::ended_well),
                })
            })
            .collect();
        let mut state = self.state.lock().unwrap();
        state.facts.entry(pane.to_string()).or_default().bg = list;
        drop(state);
        self.bump();
    }

    fn notified(&self, pane: &str, prompt: &str) {
        let over = notified::over(prompt);
        let mut state = self.state.lock().unwrap();
        let Some(facts) = state.facts.get_mut(pane).filter(|_| !over.is_empty()) else {
            return;
        };
        for (id, ok) in over {
            facts
                .bg
                .iter_mut()
                .filter(|bg| bg.id == id)
                .for_each(|bg| bg.over = Some(ok));
        }
        drop(state);
        self.bump();
    }

    fn asks_for_grant(&self, pane: &str) -> bool {
        let state = self.state.lock().unwrap();
        state
            .asks
            .get(pane)
            .is_some_and(|queue| queue.iter().any(|ask| ask.card.grants()))
    }

    fn forget_turn(&self, pane: &str) {
        let mut state = self.state.lock().unwrap();
        let facts = state.facts.get_mut(pane);
        if let Some(facts) = facts {
            facts.failure = None;
            facts.tools.clear();
            facts.tools_done.clear();
        }
        drop(state);
    }

    fn forget(&self, pane: &str) {
        let had = self.state.lock().unwrap().facts.remove(pane).is_some();
        if had {
            self.bump();
        }
    }

    fn display(&self, pane: &str, event: &Value) {
        let message = event["message_id"].as_str().unwrap_or_default();
        let delta = event["delta"].as_str().unwrap_or_default();
        let mut state = self.state.lock().unwrap();
        let live = state.live.entry(pane.to_string()).or_insert_with(|| Live {
            message: message.to_string(),
            text: String::new(),
        });
        if live.message != message {
            live.message = message.to_string();
            live.text.clear();
        }
        if !live.text.is_empty() && !delta.starts_with(char::is_whitespace) && !live.text.ends_with('\n') {
            live.text.push_str("\n\n");
        }
        live.text.push_str(delta);
        drop(state);
        self.bump();
    }

    async fn handle(self: Arc<Self>, pid: Option<u32>, event: Value, stream: tokio::net::UnixStream) {
        if event["hook_event_name"] == fire::EVENT {
            return self.fire(&event, stream).await;
        }
        let session = event["session_id"].as_str().map(str::to_string);
        let Some(pane) = self.clone().route(session.as_deref(), pid).await else {
            return;
        };
        let Some(said) = self.first_to_say(&pane, &event) else {
            return;
        };
        match event["hook_event_name"].as_str().unwrap_or_default() {
            "PermissionRequest" => {
                let Some(mut card) = Card::of(&event) else { return };
                if card.plans()
                    && !card.subagent()
                    && let Some(answers) = self.plan_answers(&pane).await
                {
                    card.offers(answers);
                }
                let file = card.plan_file();
                let (id, answered) = self.ask(&pane, &event, card);
                tokio::select! {
                    () = listen::hold(stream, answered) => {}
                    () = self.follow_plan(&pane, id, file) => {}
                }
                self.release(&pane, |ask| ask.id == id);
                self.state.lock().unwrap().recent.retain(|(_, s)| *s != said);
            }
            "KamprGrant" => {
                let (id, answered) = self.ask(&pane, &event, Card::grant(&event));
                listen::hold(stream, answered).await;
                self.release(&pane, |ask| ask.id == id);
                self.state.lock().unwrap().recent.retain(|(_, s)| *s != said);
            }
            // Claude draws no form until this hook returns (#637), so it is answered with nothing
            // at once and the form is the desk's (#638).
            // `kampr mcp` asks for its grant in the agent's terminal too (docs/28), and that form is
            // the grant card's own question.
            "Elicitation" if self.asks_for_grant(&pane) => {}
            "Elicitation" => drop(self.ask(&pane, &event, Card::elicitation(&event))),
            "ElicitationResult" => self.release(&pane, |ask| ask.card.elicits()),
            "PostToolUse" => {
                let tool = event["tool_use_id"].as_str();
                self.release(&pane, |ask| tool.is_some() && ask.tool_use_id.as_deref() == tool);
                self.tool_done(&pane, tool, true);
            }
            "PostToolUseFailure" | "PermissionDenied" => {
                let tool = event["tool_use_id"].as_str();
                self.release(&pane, |ask| tool.is_some() && ask.tool_use_id.as_deref() == tool);
                self.tool_done(&pane, tool, false);
            }
            // The main agent's turn ends, and a finished background task starts the next, while a
            // background subagent's request is still held (#657).
            "UserPromptSubmit" => {
                self.release(&pane, |ask| ask.card.ends_with_turn());
                self.quiet(&pane);
                self.forget_turn(&pane);
                if let Some(prompt) = event["prompt"].as_str() {
                    self.notified(&pane, prompt);
                    let _ = self.heard.send((pane, prompt.to_string()));
                }
            }
            "Stop" => {
                self.release(&pane, |ask| ask.card.ends_with_turn());
                self.quiet(&pane);
                self.forget_turn(&pane);
                self.background(&pane, &event);
            }
            "StopFailure" => {
                self.release(&pane, |ask| ask.card.ends_with_turn());
                self.quiet(&pane);
                let kind = event["error"].as_str().unwrap_or_default();
                let text = event["last_assistant_message"].as_str().unwrap_or_default();
                self.fail(&pane, kind, text);
            }
            "PreToolUse" => self.tool_started(&pane, &event),
            "SubagentStart" => self.sub_started(&pane, &event),
            "SubagentStop" => self.sub_ended(&pane, &event),
            "SessionEnd" => {
                self.release(&pane, |_| true);
                self.quiet(&pane);
                self.forget(&pane);
            }
            "MessageDisplay" => self.display(&pane, &event),
            _ => {}
        }
    }

    /// An entry in the settings and one on the command line both carry an event where their commands
    /// differ, word for word, and one that answers nothing leaves the other's answer to stand (#713).
    fn first_to_say(&self, pane: &str, event: &Value) -> Option<u64> {
        let mut hasher = DefaultHasher::new();
        (pane, event.to_string()).hash(&mut hasher);
        let said = hasher.finish();
        let mut state = self.state.lock().unwrap();
        state.recent.retain(|(at, _)| at.elapsed() < TWICE);
        if state.recent.iter().any(|(_, s)| *s == said) {
            return None;
        }
        state.recent.push_back((std::time::Instant::now(), said));
        Some(said)
    }

    async fn route(self: Arc<Self>, session: Option<&str>, pid: Option<u32>) -> Option<String> {
        let pid = pid?;
        let herd = self.herd.borrow().clone();
        let known = session.and_then(|s| self.state.lock().unwrap().routes.get(s).cloned());
        let sessions = self.sessions.clone();
        let Routed { pane, claude } = tokio::task::spawn_blocking(move || match known {
            Some((pane, claude)) if herd.pane(&pane).is_some() && claude.holds(pid) => {
                Some(Routed { pane, claude })
            }
            _ => route::pane_of(&sessions, &herd, pid),
        })
        .await
        .ok()??;
        let mut state = self.state.lock().unwrap();
        if let Some(session) = session {
            state
                .routes
                .insert(session.to_string(), (pane.clone(), claude.clone()));
        }
        let before = state.hooked.insert(pane.clone(), claude.clone());
        if before.is_some_and(|before| before != claude && !before.alive()) {
            state.facts.remove(&pane);
        }
        Some(pane)
    }
}

#[cfg(test)]
pub(crate) fn unserved() -> Arc<Hooks> {
    let mut config = Config::bootstrap("hooks");
    config.muffit.enabled = Some(false);
    config.docker.enabled = Some(false);
    config.herdr.socket = "/nowhere/kampr-hooks-test.sock".into();
    config.herdr.binary = "/nowhere/kampr-hooks-test-herdr".into();
    config.native.root = "/nowhere/native".into();
    let state = Path::new("/nowhere/state");
    let sessions = Sessions::open(&config, state);
    let herd = watch::channel(Arc::new(HerdModel::default())).1;
    Hooks::new(&config, state, sessions, herd, PathBuf::new())
}

#[cfg(test)]
impl Hooks {
    pub(crate) fn asking(&self, pane: &str, event: &Value) {
        let card = Card::of(event).expect("a request");
        drop(self.ask(pane, event, card));
    }

    pub(crate) fn granting(&self, pane: &str, event: &Value) {
        drop(self.ask(pane, event, Card::grant(event)));
    }
}

pub fn pending(pane: &str, asked: Option<Pending>) -> ServerMsg {
    crate::pending::frame(pane, asked, PendingSource::Hook)
}

// Every node a test suite starts is a node of this uid, and one of them must never take the
// socket the operator's own Claude sessions are pointed at.
/// Where the hook's socket lives: a configured path, or one under the private runtime directory
/// named by the state directory. The node serves it, and it is what it tells a launched pane to
/// dial back on — so it is computed once and shared rather than each asking its own.
pub fn socket(config: &Config, state_dir: &Path) -> PathBuf {
    match config.hooks.socket.trim() {
        "" => kampr_keep::runtime()
            .map(|dir| dir.join(socket_name(state_dir)))
            .unwrap_or_else(|e| {
                warn!(error = %e, "no private runtime directory, so Claude's hooks are not served");
                PathBuf::new()
            }),
        path => PathBuf::from(path),
    }
}

fn socket_name(state_dir: &Path) -> String {
    if state_dir == kampr_core::local_node::default_state_dir() {
        return SOCKET.into();
    }
    let hash = state_dir
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("hooks-{hash:016x}.sock")
}

fn declined(path: &Path) -> bool {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|v| v["ask"] == json!(false))
}

// Esc at the dialog fires no hook at all (#626), so the pane leaving `blocked` is the only word
// that a question answered at the desk has gone.
async fn follow_herd(hooks: std::sync::Weak<Hooks>, mut herd: watch::Receiver<Arc<HerdModel>>) {
    while herd.changed().await.is_ok() {
        let model = herd.borrow_and_update().clone();
        let Some(hooks) = hooks.upgrade() else { return };
        let mut state = hooks.state.lock().unwrap();
        let before: usize = state.asks.values().map(VecDeque::len).sum();
        for (pane, queue) in state.asks.iter_mut() {
            match model.pane(pane).map(|p| p.agent_status) {
                None => queue.clear(),
                Some(AgentStatus::Blocked) => queue
                    .iter_mut()
                    .filter(|ask| ask.tied)
                    .for_each(|ask| ask.blocked = true),
                Some(_) => queue.retain(|ask| !ask.blocked),
            }
        }
        state.asks.retain(|_, queue| !queue.is_empty());
        let after: usize = state.asks.values().map(VecDeque::len).sum();
        let gone: Vec<String> = state
            .hooked
            .keys()
            .filter(|pane| model.pane(pane).is_none())
            .cloned()
            .collect();
        for pane in &gone {
            state.live.remove(pane);
            state.decided.remove(pane);
            state.facts.remove(pane);
            state.hooked.remove(pane);
            state.routes.retain(|_, (routed, _)| routed != pane);
        }
        let moved = after != before || !gone.is_empty();
        drop(state);
        if moved {
            hooks.bump();
        }
    }
}
