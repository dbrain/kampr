use crate::wire::Wire;
use kampr_core::conversation::ask::Ask;
use kampr_core::conversation::{Command, InputState, Source, Update};
use kampr_core::wire::{ErrorCode, PendingKind, PendingOption, PendingSource, ServerMsg};
use kampr_journal::Turn;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

mod opening;

const COMMANDS: usize = 64;
pub const MATCHES: usize = 50;

/// What this node serves a pane's conversation from, and where it lives in the source's own
/// namespace.
pub struct ConversationRef {
    pub source: Arc<dyn Source>,
    pub pane: String,
    pub terminal: bool,
}

/// A conversation open for one watcher: the channel its commands go in and the task it runs in.
pub struct ConversationLink {
    commands: mpsc::Sender<Command>,
    task: JoinHandle<()>,
}

impl ConversationLink {
    pub fn stop(&self) {
        self.task.abort();
    }
}

impl Drop for ConversationLink {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One per socket, keyed by the pane the socket is watching: the conversation it has open.
#[derive(Default)]
pub struct Conversations(HashMap<String, ConversationLink>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandError {
    /// A conversation is open for the pane and its channel is full or closed.
    Busy,
    /// No conversation is open for the pane.
    Closed,
}

impl Conversations {
    /// Opens the source's conversation for the pane and runs it until the watch ends.
    pub async fn open(&mut self, convo: &ConversationRef, pane: &str, wire: &Arc<Wire>) {
        let conversation = match convo.source.open(&convo.pane).await {
            Ok(conversation) => conversation,
            Err(refusal) => {
                wire.error(ErrorCode::SessionUnavailable, &refusal.message, Some(pane));
                return;
            }
        };
        let (commands, received) = mpsc::channel(COMMANDS);
        let pane_key = pane.to_string();
        let wire = wire.clone();
        let pane = pane.to_string();
        let mut opening = opening::Opening::of(convo.terminal);
        let task = tokio::spawn(conversation.run(
            received,
            Box::new(move |update| {
                opening
                    .take(update)
                    .into_iter()
                    .all(|update| emit(&wire, &pane, update))
            }),
        ));
        self.0.insert(pane_key, ConversationLink { commands, task });
    }

    /// A verb the conversation takes, sent without waiting: the pane gets the refusal.
    pub fn command(&self, pane: &str, command: Command) -> Result<(), CommandError> {
        match self.0.get(pane) {
            Some(link) => link.commands.try_send(command).map_err(|_| CommandError::Busy),
            None => Err(CommandError::Closed),
        }
    }

    /// A message the composer sends, queued behind the conversation's own work.
    pub async fn send(&self, pane: &str, command: Command) -> Result<(), CommandError> {
        match self.0.get(pane) {
            Some(link) => link
                .commands
                .send(command)
                .await
                .map_err(|_| CommandError::Closed),
            None => Err(CommandError::Closed),
        }
    }

    pub fn take(&mut self, pane: &str) -> Option<ConversationLink> {
        self.0.remove(pane)
    }

    pub fn has(&self, pane: &str) -> bool {
        self.0.contains_key(pane)
    }

    pub fn drain(&mut self) -> impl Iterator<Item = ConversationLink> + '_ {
        self.0.drain().map(|link| link.1)
    }
}

fn send_turns(wire: &Wire, pane: &str, sub: Option<&str>, turns: Vec<Turn>) -> bool {
    ServerMsg::convo_turns(pane, sub, turns)
        .iter()
        .all(|message| wire.send(message))
}

fn emit(wire: &Wire, pane: &str, update: Update) -> bool {
    match update {
        Update::Page(page) => wire.send(&ServerMsg::convo(pane, page, true)),
        Update::Older(page) => wire.send(&ServerMsg::convo(pane, page, false)),
        Update::Turns(turns) => send_turns(wire, pane, None, turns),
        Update::Facets(facets) => wire.send(&ServerMsg::ConvoFacets {
            pane: pane.into(),
            facets,
        }),
        Update::Composer(line) => wire.send(&ServerMsg::ConvoComposer {
            pane: pane.into(),
            text: line.as_ref().map(|c| c.text.clone()).filter(|t| !t.is_empty()),
            clear: line.as_ref().and_then(|c| c.clear).map(str::to_string),
            caret: line.as_ref().map(|c| c.caret),
            keys: line.and_then(|c| c.keys),
        }),
        Update::Heard(text) => wire.send(&ServerMsg::ConvoHeard {
            pane: pane.into(),
            text,
        }),
        Update::ClaudeHooks(hooks) => wire.send(&ServerMsg::ClaudeHooks {
            pane: pane.into(),
            state: hooks.state,
            scope: hooks.scope,
            ask: hooks.ask,
            project: hooks.project,
        }),
        Update::Asks(asks) => wire.send(&pending(pane, &asks)),
        Update::Found { query, found } => wire.send(&crate::convo::found(pane, &query, found)),
        Update::Whole(slot, piece) => wire.send(&ServerMsg::convo_piece(pane, slot, piece)),
        Update::SubPage { id, page } => wire.send(&ServerMsg::convo_sub(pane, &id, page)),
        Update::SubTurns { id, turns } => send_turns(wire, pane, Some(&id), turns),
        Update::Abilities(abilities) => wire.send(&ServerMsg::ConvoAbilities {
            pane: pane.into(),
            abilities,
        }),
        Update::Live(live) => wire.send(&ServerMsg::ConvoLive {
            pane: pane.into(),
            live,
        }),
        Update::SubLive { id, live } => wire.send(&ServerMsg::ConvoSubLive {
            pane: pane.into(),
            sub: id,
            live,
        }),
        Update::Thought { sub, id, start, text } => wire.send(&ServerMsg::ConvoThought {
            pane: pane.into(),
            sub,
            id,
            start,
            text,
        }),
        Update::Tasks(tasks) => wire.send(&ServerMsg::ConvoTasks {
            pane: pane.into(),
            tasks,
        }),
        Update::TaskOutput {
            id,
            at,
            text,
            start,
            ended,
        } => wire.send(&ServerMsg::ConvoTask {
            pane: pane.into(),
            id,
            at,
            text,
            start,
            ended,
        }),
        Update::State(state) => wire.send(&ServerMsg::ConvoState {
            pane: pane.into(),
            state,
        }),
        Update::Trouble(trouble) => wire.send(&ServerMsg::ConvoTrouble {
            pane: pane.into(),
            trouble,
        }),
        Update::Session(facts) => wire.send(&ServerMsg::ConvoSession {
            pane: pane.into(),
            facts,
        }),
        Update::Controls(controls) => wire.send(&ServerMsg::ConvoControls {
            pane: pane.into(),
            controls,
        }),
        Update::Actions(actions) => wire.send(&ServerMsg::ConvoActions {
            pane: pane.into(),
            actions,
        }),
        Update::Limits(limits) => wire.send(&ServerMsg::ConvoLimits {
            pane: pane.into(),
            limits,
        }),
        Update::Context(context) => wire.send(&ServerMsg::ConvoContext {
            pane: pane.into(),
            context,
        }),
        Update::Suggested { kind, query, items } => wire.send(&ServerMsg::ConvoSuggested {
            pane: pane.into(),
            kind,
            query,
            items,
        }),
        Update::Acted { action, ok, text } => wire.send(&ServerMsg::ConvoActed {
            pane: pane.into(),
            action,
            ok,
            text,
        }),
        Update::Said {
            sub,
            msg_id,
            ok,
            text,
        } => wire.send(&ServerMsg::ConvoSaid {
            pane: pane.into(),
            sub,
            id: msg_id,
            ok,
            text,
        }),
        Update::Input { msg_id, state, text } => wire.send(&input(pane, msg_id, state, text)),
        Update::Missing(message) => wire.error(ErrorCode::NotFound, &message, Some(pane)),
        Update::Failed(message) => wire.error(ErrorCode::SessionUnavailable, &message, Some(pane)),
        // The seam's wider vocabulary has no wire frame until the wire learns it.
        _ => true,
    }
}

/// Takes down what a source left on a terminal that outlives it. The terminal's own conversation
/// only speaks when these change, so it never would.
pub(crate) fn withdraw(wire: &Wire, pane: &str) {
    for update in opening::blank() {
        emit(wire, pane, update);
    }
}

pub(crate) fn input(pane: &str, id: String, state: InputState, text: Option<String>) -> ServerMsg {
    ServerMsg::ConvoInput {
        pane: pane.into(),
        id,
        state,
        text,
    }
}

pub(crate) fn pending(pane: &str, asks: &[Ask]) -> ServerMsg {
    let ask = asks.first();
    ServerMsg::Pending {
        pane: pane.into(),
        question: ask.map(|ask| ask.question.clone()),
        header: ask.and_then(|ask| ask.header.clone()),
        multi: ask.is_some_and(|ask| ask.multi),
        context: ask.and_then(|ask| ask.context.clone()),
        id: ask.and_then(|ask| ask.id.clone()),
        kind: ask.map(|ask| PendingKind::of(ask.kind)),
        fields: ask.map(|ask| ask.fields.clone()).unwrap_or_default(),
        options: ask
            .map(|ask| {
                ask.options
                    .iter()
                    .map(|option| PendingOption {
                        key: option.key.clone(),
                        label: option.label.clone(),
                        detail: option.detail.clone(),
                        chosen: option.chosen,
                        text: option.text,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        source: PendingSource::Conversation,
    }
}

/// A pane with no herdr behind it: a native run or a muffit session, each kept by its own keeper.
pub fn session_pane(local: &str) -> bool {
    local.starts_with(kampr_native::PREFIX) || local.starts_with(kampr_muffit::PREFIX)
}

#[cfg(test)]
mod tests {
    use kampr_core::conversation::{Ask, AskAbility};

    // A socket cancelled rather than closed drops its conversations without stopping them.
    #[tokio::test]
    async fn a_dropped_conversation_ends() {
        let (commands, received) = tokio::sync::mpsc::channel(1);
        let (alive, mut ended) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _held = (received, alive);
            std::future::pending::<()>().await;
        });
        drop(super::ConversationLink { commands, task });
        tokio::time::timeout(std::time::Duration::from_secs(5), &mut ended)
            .await
            .expect("the conversation outlived its link")
            .expect_err("nothing is sent");
    }

    // The conversation seam answers its own questions — a headless Claude, Codex or muffit is
    // told the answer, never typed at — so its card must not say it came off a transcript.
    #[test]
    fn a_seam_question_names_the_conversation_as_its_source() {
        let ask = Ask {
            id: Some("q1".into()),
            kind: AskAbility::Permission,
            by: None,
            header: None,
            question: "Run it?".into(),
            multi: false,
            context: None,
            options: vec![],
            fields: vec![],
        };
        let frame = serde_json::to_value(super::pending("p", &[ask])).unwrap();
        assert_eq!(frame["source"], "conversation", "{frame}");
    }
}
