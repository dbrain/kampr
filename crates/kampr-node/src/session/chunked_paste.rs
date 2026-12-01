//! A paste that arrives a chunk at a time, so nothing on the link waits behind the whole of it.
//!
//! The bytes are put together on the pane's own node and nowhere before it, unless the peer that
//! owns the pane takes only the single frame. What the same typist sends that pane after a typed
//! paste is held until the path has been typed, as it was when the whole file was one frame ahead
//! of it: overtaking it would put the path in the middle of what they typed next.

use super::Session;
use crate::paste::PasteError;
use crate::wire::Wire;
use kampr_core::paste::{CHUNK_CHARS, CHUNK_WINDOW};
use kampr_core::wire::{ClientMsg, ErrorCode, ServerMsg};
use kampr_journal::attach::MAX_BYTES;
use kampr_mesh::{PasteEvent, PasteEvents, RelayedPaste};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};
use tokio::time::Instant;

/// Pastes one socket may be filling memory with, one for each typist behind it; the rest wait to be
/// granted their first chunk.
const ARRIVING: usize = 4;
const WAITING: usize = 64;
const HELD_MESSAGES: usize = 1024;
const HELD_BYTES: usize = 1024 * 1024;

/// A pane, and which of the hub's clients is typing at it.
type Typist = (String, String);

pub(super) struct Opening {
    pub pane: String,
    pub size: usize,
    pub name: Option<String>,
    pub typed: bool,
    pub id: Option<String>,
    pub from: Option<String>,
}

struct Arriving {
    rid: u64,
    pane: String,
    size: usize,
    name: Option<String>,
    typed: bool,
    id: Option<String>,
    from: String,
    b64: String,
    /// `None` until it is granted its first chunk.
    credit: Option<u32>,
    heard: Instant,
}

impl Arriving {
    fn typist(&self) -> Typist {
        (self.pane.clone(), self.from.clone())
    }
}

/// The pastes going on to a peer, by their pane. Whichever of the session and the task that hears the
/// peer out takes one out is the one that says it is over. Only the session keeps them: a paste whose
/// socket has gone has to be dropped, which is what tells the peer.
type Relaying = HashMap<u64, (String, RelayedPaste)>;

enum Held {
    Paste(u64),
    Msg(ClientMsg),
}

#[derive(Default)]
pub(super) struct Pastes {
    arriving: Vec<Arriving>,
    relayed: Arc<Mutex<Relaying>>,
    held: HashMap<Typist, VecDeque<Held>>,
}

impl Pastes {
    fn take(&mut self, rid: u64) -> Option<Arriving> {
        let at = self.arriving.iter().position(|a| a.rid == rid)?;
        Some(self.arriving.remove(at))
    }

    /// The queue a message has to wait in, when there is one.
    fn behind(&self, msg: &ClientMsg, origin: &str) -> Option<Typist> {
        let typist = match msg {
            ClientMsg::Input { pane, from, .. } => (pane.clone(), from.clone().unwrap_or(origin.into())),
            ClientMsg::Paste {
                pane, typed: true, ..
            } => (pane.clone(), origin.to_string()),
            ClientMsg::InputUnqueue { pane, id } => {
                return self
                    .held
                    .iter()
                    .find(|((at, _), queue)| at == pane && queue.iter().any(|held| held.sends(id)))
                    .map(|(typist, _)| typist.clone());
            }
            _ => return None,
        };
        self.held.contains_key(&typist).then_some(typist)
    }

    fn full(&self, typist: &Typist, msg: &ClientMsg) -> bool {
        let queue = &self.held[typist];
        let bytes: usize = queue.iter().map(Held::bytes).sum();
        queue.len() >= HELD_MESSAGES || bytes + weight(msg) > HELD_BYTES
    }
}

impl Held {
    fn sends(&self, id: &str) -> bool {
        matches!(self, Self::Msg(ClientMsg::Input { id: Some(sent), .. }) if sent == id)
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Paste(_) => 0,
            Self::Msg(msg) => weight(msg),
        }
    }
}

fn weight(msg: &ClientMsg) -> usize {
    match msg {
        ClientMsg::Input { text, b64, keys, .. } => {
            let keys = keys.iter().flatten().map(String::len).sum::<usize>();
            text.as_ref().map_or(0, String::len) + b64.as_ref().map_or(0, String::len) + keys
        }
        ClientMsg::Paste { b64, .. } => b64.len(),
        _ => 0,
    }
}

fn stop(wire: &Wire, rid: u64) {
    wire.send(&ServerMsg::PasteStop { rid });
}

impl Session {
    pub(super) async fn open_paste(&mut self, rid: u64, opening: Opening) {
        let Opening {
            pane,
            size,
            name,
            typed,
            id,
            from,
        } = opening;
        if !self.may_write("paste", Some(&pane)) {
            return stop(&self.wire, rid);
        }
        if size == 0 {
            self.refuse_paste(&pane, id, typed, &PasteError::Empty.to_string());
            return stop(&self.wire, rid);
        }
        let from = from.unwrap_or_else(|| self.origin.clone());
        if self.node.resolve(&pane).is_none() && self.node.peers.can_chunk_pastes(&pane) {
            self.audit("paste", Some(&pane), Some(json!({ "peer": true })));
            let opened = opening_frame(&pane, size, name.as_deref(), typed, id.as_deref(), &from);
            match self.node.peers.open_paste(&pane, opened) {
                Ok((paste, events)) => {
                    let relayed = &self.pastes.relayed;
                    relayed.lock().unwrap().insert(rid, (pane, paste));
                    let heard = Arc::downgrade(relayed);
                    tokio::spawn(pass_on(events, self.wire.clone(), rid, heard));
                }
                Err(e) => {
                    self.wire.error(e.code(), &e.to_string(), Some(&pane));
                    stop(&self.wire, rid);
                }
            }
            return;
        }
        let why = if size as u64 / 4 * 3 > MAX_BYTES + 2 {
            Some("that is larger than this node will take")
        } else if self.pastes.arriving.len() >= WAITING {
            Some("too many files are on their way at once")
        } else {
            None
        };
        if let Some(why) = why {
            self.refuse_paste(&pane, id, typed, why);
            return stop(&self.wire, rid);
        }
        self.pastes.take(rid);
        let arriving = Arriving {
            rid,
            pane,
            size,
            name,
            typed,
            id,
            from,
            b64: String::new(),
            credit: None,
            heard: Instant::now(),
        };
        if typed {
            let queue = self.pastes.held.entry(arriving.typist()).or_default();
            queue.push_back(Held::Paste(rid));
        }
        self.pastes.arriving.push(arriving);
        self.grant_pastes();
    }

    /// `false` closes the socket.
    pub(super) async fn paste_chunk(&mut self, rid: u64, b64: &str) -> bool {
        if self.pass_chunk(rid, b64) {
            return true;
        }
        let Some(arriving) = self.pastes.arriving.iter_mut().find(|a| a.rid == rid) else {
            return true;
        };
        match &mut arriving.credit {
            Some(credit @ 1..) if arriving.b64.len() + b64.len() <= arriving.size => *credit -= 1,
            _ => {
                let over = self.pastes.take(rid).expect("found above");
                return self
                    .give_up(over, "the file was not sent as it was announced")
                    .await;
            }
        }
        arriving.b64.push_str(b64);
        arriving.heard = Instant::now();
        if arriving.b64.len() < arriving.size {
            *arriving.credit.get_or_insert(0) += 1;
            self.wire.send(&ServerMsg::PasteMore { rid, n: 1 });
            return true;
        }
        if !self.refresh().await {
            return false;
        }
        let whole = self.pastes.take(rid).expect("found above");
        self.paste(
            &whole.pane,
            &whole.b64,
            whole.name.as_deref(),
            whole.typed,
            whole.id.clone(),
        )
        .await;
        self.paste_over(whole.typist()).await;
        true
    }

    /// Whether `rid` is a paste going on to a peer.
    fn pass_chunk(&self, rid: u64, b64: &str) -> bool {
        let mut relayed = self.pastes.relayed.lock().unwrap();
        let Some((pane, paste)) = relayed.get_mut(&rid) else {
            return false;
        };
        let passed = paste.chunk(b64);
        if let Err(e) = &passed {
            self.wire.error(e.code(), &e.to_string(), Some(pane));
            stop(&self.wire, rid);
        }
        if passed.is_err() || paste.sent() {
            relayed.remove(&rid);
        }
        true
    }

    /// `false` closes the socket.
    pub(super) async fn paste_stopped(&mut self, rid: u64) -> bool {
        self.pastes.relayed.lock().unwrap().remove(&rid);
        if let Some(gone) = self.pastes.take(rid) {
            if !self.refresh().await {
                return false;
            }
            self.paste_over(gone.typist()).await;
        }
        true
    }

    pub(super) fn paste_due(&self) -> Option<Instant> {
        let idle = crate::upload::idle(&self.node);
        let granted = self.pastes.arriving.iter().filter(|a| a.credit.is_some());
        granted.map(|a| a.heard + idle).min()
    }

    /// `false` closes the socket.
    pub(super) async fn expire_pastes(&mut self) -> bool {
        let idle = crate::upload::idle(&self.node);
        let now = Instant::now();
        let stalled = |a: &Arriving| a.credit.is_some() && a.heard + idle <= now;
        while let Some(at) = self.pastes.arriving.iter().position(stalled) {
            let stalled = self.pastes.arriving.remove(at);
            if !self.give_up(stalled, "the rest of the file never arrived").await {
                return false;
            }
        }
        true
    }

    /// The message back when it need not wait for a paste, after making room for it when it would
    /// have had to wait behind too much.
    pub(super) async fn hold_behind_paste(&mut self, msg: ClientMsg) -> Option<ClientMsg> {
        while let Some(typist) = self.pastes.behind(&msg, &self.origin) {
            if !self.pastes.full(&typist, &msg) {
                let queue = self.pastes.held.entry(typist).or_default();
                queue.push_back(Held::Msg(msg));
                return None;
            }
            let first = self.pastes.held[&typist].iter().find_map(|held| match held {
                Held::Paste(rid) => Some(*rid),
                Held::Msg(_) => None,
            });
            let given_up = first.and_then(|rid| self.pastes.take(rid));
            match given_up {
                Some(paste) => {
                    if !self
                        .give_up(paste, "too much was typed while it was on its way")
                        .await
                    {
                        return None;
                    }
                }
                None => self.paste_over(typist).await,
            }
        }
        Some(msg)
    }

    async fn give_up(&mut self, paste: Arriving, why: &str) -> bool {
        let typist = paste.typist();
        self.refuse_paste(&paste.pane, paste.id, paste.typed, why);
        stop(&self.wire, paste.rid);
        if !self.refresh().await {
            return false;
        }
        self.paste_over(typist).await;
        true
    }

    async fn paste_over(&mut self, typist: Typist) {
        while let Some(queue) = self.pastes.held.get_mut(&typist) {
            match queue.pop_front() {
                Some(Held::Msg(msg)) => Box::pin(self.run_msg(msg)).await,
                Some(Held::Paste(rid)) if self.pastes.arriving.iter().any(|a| a.rid == rid) => {
                    queue.push_front(Held::Paste(rid));
                    break;
                }
                Some(Held::Paste(_)) => {}
                None => {
                    self.pastes.held.remove(&typist);
                }
            }
        }
        self.grant_pastes();
    }

    fn grant_pastes(&mut self) {
        let arriving = &mut self.pastes.arriving;
        for at in 0..arriving.len() {
            let granted = |a: &&Arriving| a.credit.is_some();
            let busy = arriving.iter().filter(granted).count() >= ARRIVING;
            let theirs = arriving
                .iter()
                .filter(granted)
                .any(|a| a.from == arriving[at].from);
            if busy || theirs || arriving[at].credit.is_some() {
                continue;
            }
            arriving[at].credit = Some(CHUNK_WINDOW);
            arriving[at].heard = Instant::now();
            self.wire.send(&ServerMsg::PasteMore {
                rid: arriving[at].rid,
                n: CHUNK_WINDOW,
            });
        }
    }

    pub(super) fn refuse_paste(&self, pane: &str, id: Option<String>, typed: bool, why: &str) {
        match typed && id.is_none() {
            true => self.wire.error(ErrorCode::BadRequest, why, Some(pane)),
            false => self.wire.send(&ServerMsg::Pasted {
                pane: pane.to_string(),
                id,
                path: None,
                text: None,
                refused: Some(why.to_string()),
            }),
        };
    }

    /// A paste for a peer's pane that reached this node as one frame, or was put together here.
    pub(super) fn relay_paste(
        &self,
        pane: &str,
        b64: &str,
        name: Option<&str>,
        typed: bool,
        id: Option<String>,
    ) {
        if !b64.is_ascii() || !self.node.peers.can_chunk_pastes(pane) {
            let mut relayed = json!({ "t": "paste", "pane": pane, "b64": b64, "name": name });
            if !typed {
                relayed["typed"] = Value::Bool(false);
            }
            if id.is_some() {
                relayed["id"] = json!(id);
            }
            return self.relay_to_peer(pane, relayed);
        }
        let opened = opening_frame(pane, b64.len(), name, typed, id.as_deref(), &self.origin);
        match self.node.peers.open_paste(pane, opened) {
            Ok((paste, events)) => {
                tokio::spawn(feed(
                    paste,
                    events,
                    b64.to_string(),
                    self.wire.clone(),
                    pane.to_string(),
                ));
            }
            Err(e) => {
                self.wire.error(e.code(), &e.to_string(), Some(pane));
            }
        }
    }
}

fn opening_frame(
    pane: &str,
    size: usize,
    name: Option<&str>,
    typed: bool,
    id: Option<&str>,
    from: &str,
) -> Value {
    json!({ "pane": pane, "size": size, "name": name, "typed": typed, "id": id, "from": from })
}

async fn pass_on(mut events: PasteEvents, wire: Arc<Wire>, rid: u64, heard: Weak<Mutex<Relaying>>) {
    let ended = loop {
        match events.next().await {
            Ok(Some(PasteEvent::More(n))) => {
                wire.send(&ServerMsg::PasteMore { rid, n });
            }
            Ok(Some(PasteEvent::Stop)) => break None,
            Ok(None) => return,
            Err(e) => break Some(e),
        }
    };
    let Some(relayed) = heard.upgrade() else { return };
    let Some((pane, _)) = relayed.lock().unwrap().remove(&rid) else {
        return;
    };
    if let Some(e) = ended {
        wire.error(e.code(), &e.to_string(), Some(&pane));
    }
    stop(&wire, rid);
}

async fn feed(mut paste: RelayedPaste, mut events: PasteEvents, b64: String, wire: Arc<Wire>, pane: String) {
    let mut rest = b64.as_str();
    while !paste.sent() {
        let fed = match events.next().await {
            Ok(Some(PasteEvent::More(n))) => (0..n).try_for_each(|_| {
                let (chunk, after) = rest.split_at(rest.len().min(CHUNK_CHARS));
                rest = after;
                match chunk.is_empty() {
                    true => Ok(()),
                    false => paste.chunk(chunk),
                }
            }),
            Ok(_) => return,
            Err(e) => Err(e),
        };
        if let Err(e) = fed {
            wire.error(e.code(), &e.to_string(), Some(&pane));
            return;
        }
    }
}
