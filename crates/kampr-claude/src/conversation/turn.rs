use kampr_core::conversation::facts::{Cost, RunState, Trouble};
use kampr_core::conversation::{Edge, LIVE_THOUGHT, Update, Words};
use kampr_journal::ToolState;
use serde_json::json;

use super::machine::Machine;
use super::{guards, transcript};
use crate::billing::{is_self_started, turn_key_source_ok};
use crate::wire::{self, Assistant, BlockStart, ContentBlock, Init, StreamEvent};

impl Machine {
    /// A turn's `system/init`: guard 4 reads how this turn is paid for, and the session facts
    /// the pane shows are refreshed from it.
    pub(super) fn turn_init(&mut self, init: Init) {
        if !turn_key_source_ok(self.settings.policy, init.api_key_source.as_deref()) {
            let source = init.api_key_source.as_deref().unwrap_or("a key");
            return self.end_session(guards::key_source_trouble(source));
        }
        if let Some(id) = &init.session_id {
            self.st.session_id.clone_from(id);
        }
        if init.model.is_some() {
            self.st.model.clone_from(&init.model);
        }
        if let Some(mode) = &init.permission_mode {
            self.st.moved_to(mode);
        }
        self.st.init = Some(init);
        self.publish_controls();
        self.publish_session();
    }

    pub(super) fn status(&mut self, status: wire::Status) {
        let mode_only = status.permission_mode_only();
        if let Some(mode) = status.permission_mode {
            self.st.moved_to(&mode);
            self.publish_controls();
            self.publish_session();
        }
        let run = match status.status.as_deref() {
            Some("requesting" | "compacting") => RunState::Running,
            Some(_) => RunState::Idle,
            None if mode_only => return,
            None => RunState::Idle,
        };
        self.st.run = run;
        self.say(Update::State(run));
    }

    pub(super) fn thinking(&mut self, tokens: u64) {
        self.st.edge.counted(tokens);
        self.say_edge();
    }

    pub(super) fn say_edge(&mut self) {
        if let Some(live) = self.st.edge.changed() {
            self.say(Update::Live(live));
        }
    }

    fn withdraw_edge(&mut self) {
        if let Some(live) = self.st.edge.clear() {
            self.say(Update::Live(live));
        }
    }

    /// Opens or closes the words of the thinking in progress. Claude keeps them to itself until it
    /// is asked for a summary, which starts with the next of them (#726).
    pub(super) fn think(&mut self, sub: Option<String>, id: String, open: bool) {
        let words = match (&sub, id.as_str()) {
            (None, LIVE_THOUGHT) => {
                let display = open.then_some("summarized");
                self.fire("set_max_thinking_tokens", json!({ "thinking_display": display }));
                self.st.edge.open(open)
            }
            (Some(sub), LIVE_THOUGHT) => {
                let edge = self.st.sub.as_mut().filter(|(id, _)| id == sub);
                edge.and_then(|(_, edge)| edge.open(open))
            }
            _ => open.then(Words::gone),
        };
        if let Some(words) = words {
            self.say_words(sub, id, words);
        }
    }

    fn say_words(&mut self, sub: Option<String>, id: String, words: Words) {
        self.say(Update::Thought {
            sub,
            id,
            start: words.start,
            text: words.text,
        });
    }

    pub(super) fn api_retry(&mut self, retry: wire::ApiRetry) {
        let trouble = Trouble {
            kind: "api".into(),
            text: retry.error.unwrap_or_else(|| "the api is retrying".into()),
            status: "retrying".into(),
            retry: Some(kampr_core::conversation::facts::Retry {
                attempt: retry.attempt.unwrap_or(1) as u32,
                of: retry.max_retries.unwrap_or(3) as u32,
                in_ms: retry.retry_delay_ms.unwrap_or(0),
            }),
            fix: None,
        };
        self.set_trouble(Some(trouble));
    }

    pub(super) fn set_trouble(&mut self, trouble: Option<Trouble>) {
        self.st.trouble.clone_from(&trouble);
        self.say(Update::Trouble(trouble));
    }

    pub(super) fn assistant(&mut self, a: Assistant) {
        // A subagent's message is filed under the subagent that wrote it (#650).
        if let Some(id) = a.parent_tool_use_id {
            return self.sub_edge(&[Some(id)], |edge| {
                edge.clear();
                finished(edge, &a.content);
                None
            });
        }
        finished(&mut self.st.edge, &a.content);
        self.st.edge.settle();
        self.say_edge();
        transcript::records(self);
        if a.is_api_error_message || a.error.is_some() {
            let text = a.error.unwrap_or_else(|| "an api error".into());
            self.set_trouble(Some(Trouble {
                kind: "api".into(),
                text,
                status: "error".into(),
                retry: None,
                fix: None,
            }));
        }
    }

    pub(super) fn stream_event(&mut self, event: StreamEvent) {
        let words = written(&mut self.st.edge, event);
        self.say_edge();
        if let Some(words) = words {
            self.say_words(None, LIVE_THOUGHT.into(), words);
        }
    }

    /// A subagent's live edge, filed under its name so nothing files a subagent's words as the
    /// parent's.
    pub(super) fn subagent_live(&mut self, live: wire::SubagentLive) {
        self.sub_edge(&[live.parent_tool_use_id, live.task_id], |edge| {
            written(edge, live.event)
        });
    }

    /// Only the subagent the pane has open is written to it.
    fn sub_edge(&mut self, names: &[Option<String>], write: impl FnOnce(&mut Edge) -> Option<Words>) {
        let Some((id, edge)) = self.st.sub.as_mut() else {
            return;
        };
        if !names.iter().flatten().any(|name| name == id) {
            return;
        }
        let words = write(edge);
        let live = edge.changed();
        let id = id.clone();
        if let Some(live) = live {
            self.say(Update::SubLive { id: id.clone(), live });
        }
        if let Some(words) = words {
            self.say_words(Some(id), LIVE_THOUGHT.into(), words);
        }
    }

    pub(super) fn result(&mut self, result: wire::ResultLine) {
        self.st.in_flight = None;
        transcript::records(self);
        self.withdraw_edge();
        // Guard 7: a turn nobody asked for is counted, and the cap ends the session.
        if is_self_started(result.origin.as_ref()) {
            self.st.unattended += 1;
        } else {
            self.st.unattended = 0;
        }
        let cost = Cost {
            usd: result.total_cost_usd,
            input_tokens: result.usage.input_tokens,
            output_tokens: result.usage.output_tokens,
        };
        self.st.cost = Some(cost);
        self.say(Update::Cost(cost));
        if self.st.unattended > 0 && self.st.unattended >= self.settings.unattended_cap {
            let (count, cap) = (self.st.unattended, self.settings.unattended_cap);
            return self.end_session(guards::unattended_trouble(count, cap));
        }
        if result.is_error {
            let text = result
                .error
                .or(result.terminal_reason)
                .unwrap_or_else(|| "the turn failed".into());
            self.set_trouble(Some(Trouble {
                kind: "api".into(),
                text,
                status: "error".into(),
                retry: None,
                fix: None,
            }));
        } else if self.st.trouble.as_ref().is_some_and(|t| t.kind == "api") {
            self.set_trouble(None);
        }
        // The turn changed what the window holds: the pane's bar follows it.
        self.fetch_context();
        self.st.run = RunState::Idle;
        self.say(Update::State(RunState::Idle));
    }
}

fn finished(edge: &mut Edge, blocks: &[ContentBlock]) {
    for block in blocks {
        match block {
            ContentBlock::Text { text } => edge.finished_text(text),
            ContentBlock::ToolUse { id, name, input } => {
                edge.tool(id, name, &input.to_string(), ToolState::Running)
            }
            ContentBlock::Thinking { .. } | ContentBlock::Other => {}
        }
    }
}

fn written(edge: &mut Edge, event: StreamEvent) -> Option<Words> {
    match event {
        StreamEvent::MessageStart => {
            edge.clear();
        }
        StreamEvent::TextDelta { text } => edge.text(&text),
        StreamEvent::ThinkingDelta { thinking } => return edge.think(&thinking),
        StreamEvent::InputJsonDelta { partial_json } => edge.more_args(&partial_json),
        StreamEvent::BlockStart { block, .. } => match block {
            BlockStart::ToolUse { id, name } => edge.tool(&id, &name, "", ToolState::Running),
            BlockStart::Thinking => return edge.think(""),
            BlockStart::Text | BlockStart::Other => {}
        },
        StreamEvent::MessageDelta { .. } | StreamEvent::Other => {}
    }
    None
}
