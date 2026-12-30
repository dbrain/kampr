//! Whether the box a reply was typed into took it: the lone Enter of a message that carries an id,
//! into a native pane an agent is in, checked against the screen before it goes and after.

use crate::sessions::SessionNode;
use crate::state::Node;
use crate::wake;
use kampr_core::conversation::InputState;
use kampr_core::provider::{AgentStatus, Input};
use kampr_core::registry::{SUBMIT_GAP, Source, Written};
use kampr_journal::ComposerReader;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio::sync::oneshot;
use tokio::time::Instant;

/// How long a box is watched for what an Enter did to it.
const ANSWER: Duration = Duration::from_secs(2);
/// A box is read between the bytes that draw it, and half drawn it is missing words it holds.
const SETTLE: Duration = Duration::from_millis(100);
/// The screen is read on its own changes; this is for a pane that ends.
const BACKSTOP: Duration = Duration::from_millis(250);

const ASKED: &str = "a question is up, so it was not submitted";

pub struct Submit {
    node: Arc<Node>,
    session: Arc<SessionNode>,
    tell: Tell,
    pane: String,
    local: String,
    agent: String,
    reader: Option<ComposerReader>,
}

/// Told once what became of the Enter, and why where it did not go.
pub type Tell = Box<dyn Fn(InputState, Option<String>) + Send + Sync>;

/// The Enter as it went, or did not.
struct Entered {
    /// How many writes the pane has had with this one, so a later count says it was typed over.
    writes: u64,
    before: Look,
    heard: Receiver<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
enum Look {
    Question,
    Box(String),
    Unread,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Verdict {
    Taken,
    Newline,
    Unclear,
}

impl Submit {
    pub fn of(
        node: &Arc<Node>,
        session: &Arc<SessionNode>,
        pane: &str,
        local: &str,
        tell: Tell,
    ) -> Option<Arc<Self>> {
        session.native_of(local)?;
        let agent = node.herd().pane(pane)?.agent.clone()?;
        Some(Arc::new(Self {
            reader: node.journals().composer(Some(&agent)),
            node: node.clone(),
            session: session.clone(),
            tell,
            pane: pane.to_string(),
            local: local.to_string(),
            agent,
        }))
    }

    /// Types `text` where the box is empty and nothing is being asked, which is looked at as the write's
    /// turn comes. Whether it was typed.
    pub async fn typed(self: &Arc<Self>, text: Input) -> anyhow::Result<bool> {
        let (went, typed) = oneshot::channel();
        let submit = self.clone();
        let registry = &self.session.registry;
        let written = registry.send_when(&self.local, text, Source::Reply, move |_| {
            let go = matches!(submit.look(), Look::Box(held) if held.trim().is_empty());
            let _ = went.send(go);
            go
        });
        match written.await {
            Written::Done(written) => written?,
            Written::Held(write) => write.await??,
        }
        Ok(typed.await.unwrap_or(false))
    }

    /// Writes the Enter in the pane's turn and leaves the watching to itself, so nothing typed
    /// after it waits for the answer.
    pub async fn send(self: Arc<Self>) -> Written {
        let (went, entered) = oneshot::channel();
        let submit = self.clone();
        let written = self
            .enter(move |writes| {
                let heard = submit.node.hooks.heard();
                let before = submit.look();
                let go = before != Look::Question;
                let _ = went.send(Entered {
                    writes: writes + u64::from(go),
                    before,
                    heard,
                });
                go
            })
            .await;
        tokio::spawn(async move {
            let Ok(entered) = entered.await else { return };
            let (state, why) = match entered.before {
                Look::Question => (InputState::Refused, Some(ASKED.to_string())),
                _ => (self.settled(entered).await, None),
            };
            (self.tell)(state, why);
        });
        written
    }

    async fn enter(&self, go: impl FnOnce(u64) -> bool + Send + 'static) -> Written {
        let enter = Input::Bytes(b"\r".to_vec());
        let registry = &self.session.registry;
        registry.send_when(&self.local, enter, Source::Reply, go).await
    }

    async fn settled(self: &Arc<Self>, entered: Entered) -> InputState {
        let Entered {
            mut writes,
            before,
            mut heard,
        } = entered;
        let Look::Box(sent) = before else {
            return InputState::Unconfirmed;
        };
        if sent.trim().is_empty() {
            return InputState::Unconfirmed;
        }
        let mut screen = wake::native_changes(&self.session, &self.local).screen;
        let mut deadline = Instant::now() + ANSWER;
        let mut standing = (Verdict::Unclear, Instant::now());
        let mut retried = false;
        loop {
            if let Some(rx) = &mut screen {
                rx.seen();
            }
            if self.session.registry.writes(&self.local) != writes {
                return InputState::Unconfirmed;
            }
            let now = Instant::now();
            let verdict = match self.look() {
                Look::Box(held) => judge(&sent, &held),
                _ => Verdict::Unclear,
            };
            if verdict != standing.0 {
                standing = (verdict, now);
            }
            let due = match verdict {
                Verdict::Taken => Some(standing.1 + SETTLE),
                Verdict::Newline if !retried => Some(standing.1 + SUBMIT_GAP),
                _ => None,
            };
            match verdict {
                Verdict::Taken if due <= Some(now) => return InputState::Submitted,
                Verdict::Newline if !retried && due <= Some(now) => {
                    retried = true;
                    if self.again(writes, &sent).await {
                        writes += 1;
                    }
                    deadline = Instant::now() + ANSWER;
                    continue;
                }
                _ if now >= deadline => return InputState::Unconfirmed,
                _ => {}
            }
            let until = (now + BACKSTOP)
                .min(deadline.max(now))
                .min(due.unwrap_or(deadline));
            tokio::select! {
                () = prompted(&mut heard, &self.pane, &sent) => return InputState::Submitted,
                () = wake::pulsed(&mut screen) => {}
                () = tokio::time::sleep_until(until) => {}
            }
        }
    }

    /// The one Enter that may follow the first, and only onto the same words with a newline under
    /// them and nothing typed since.
    async fn again(self: &Arc<Self>, writes: u64, sent: &str) -> bool {
        let (went, again) = oneshot::channel();
        let (submit, sent) = (self.clone(), sent.to_string());
        let written = self
            .enter(move |now| {
                let go = now == writes
                    && matches!(submit.look(), Look::Box(held) if judge(&sent, &held) == Verdict::Newline);
                let _ = went.send(go);
                go
            })
            .await;
        drop(written);
        again.await.unwrap_or(false)
    }

    /// A list in a reply reads as a numbered dialog, so a question is one only where the harness's
    /// own box says so: gone from the screen for Claude, unread and the pane blocked for the rest.
    fn look(&self) -> Look {
        let native = self.session.native_of(&self.local);
        let Some((screen, reader)) = native.and_then(|n| n.screen(&self.local)).zip(self.reader) else {
            return Look::Unread;
        };
        let rows: Vec<&str> = screen.rows.iter().map(String::as_str).collect();
        let held = reader(&rows, screen.caret, screen.frame);
        let asked = crate::pending::detect_for(Some(&self.agent), &screen.rows.join("\n")).is_some()
            && (self.agent == "claude" || (held.is_none() && self.blocked()));
        match held {
            _ if asked => Look::Question,
            Some(held) => Look::Box(held.text),
            None => Look::Unread,
        }
    }

    fn blocked(&self) -> bool {
        self.node
            .herd()
            .pane(&self.pane)
            .is_some_and(|pane| pane.agent_status == AgentStatus::Blocked)
    }
}

/// What an Enter did to a box that held `sent`. A box that still holds those words, or some of
/// them, has not been taken; nor has a line a popup was open for, whose Enter completes it.
fn judge(sent: &str, held: &str) -> Verdict {
    if held.trim().is_empty() {
        return Verdict::Taken;
    }
    if held.strip_suffix('\n') == Some(sent) {
        return Verdict::Newline;
    }
    let squeezed = |text: &str| text.split_whitespace().collect::<String>();
    let (sent_words, held_words) = (squeezed(sent), squeezed(held));
    let same = sent_words.starts_with(&held_words) || held_words.starts_with(&sent_words);
    let completes = sent.starts_with('/') || sent.split_whitespace().any(|word| word.starts_with('@'));
    match same || completes {
        true => Verdict::Unclear,
        false => Verdict::Taken,
    }
}

async fn prompted(heard: &mut Receiver<(String, String)>, pane: &str, sent: &str) {
    loop {
        match heard.recv().await {
            Ok((of, said)) if of == pane && said.split_whitespace().eq(sent.split_whitespace()) => return,
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => std::future::pending().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_box_that_let_the_words_go_was_taken() {
        for (sent, held, want) in [
            ("hello", "", Verdict::Taken),
            ("hello", "next", Verdict::Taken),
            ("hello", "hello\n", Verdict::Newline),
            ("hello", "hello", Verdict::Unclear),
            ("hello", "hello\n\n", Verdict::Unclear),
            ("hello", "hel", Verdict::Unclear),
            ("hello", "hel\nlo", Verdict::Unclear),
            ("hello", "hello\nnext", Verdict::Unclear),
            ("hel", "hello\n", Verdict::Unclear),
            ("/hlp", "/help ", Verdict::Unclear),
            ("see @main", "see @src/main.rs ", Verdict::Unclear),
            ("/help", "", Verdict::Taken),
        ] {
            assert_eq!(judge(sent, held), want, "{sent:?} then {held:?}");
        }
    }
}
