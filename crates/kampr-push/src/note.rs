use serde::Serialize;

/// What a notification is about.
///
/// **Two kinds, two tags, two independent sets.** They are not folded into one notification
/// because they differ in the two things a notification is made of: urgency — a blocked agent is
/// a question waiting on a person, a finished one is news — and *what replaces what*. One tag
/// means the newest payload is the only thing on the screen, so a finished agent sharing the
/// blocked tag would take a live question off the phone. A second tag is a second slot, and each
/// slot carries the whole of its own set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Blocked,
    Done,
    /// A container a host adopted cannot come back. Not an agent, but the same set-not-edge
    /// shape: the set is every failing adoption, keyed `<host>/docker:<name>`.
    Adoption,
    /// An agent grant waiting on the operator (docs/28). Each entry's `pane` is the approval's
    /// id, which is what the notification's buttons answer.
    Approval,
    /// What a rule says (docs/38). No set and no slot: each has a tag, words and buttons of its own.
    Rule,
}

/// One tag per kind, so a second notification of the same kind **replaces** the first rather than
/// stacking — the batch already carries every pane of that kind, so a stack would be the same
/// information three times — while the other kind's slot is left alone.
pub const TAG_BLOCKED: &str = "kampr.blocked";
pub const TAG_DONE: &str = "kampr.done";
pub const TAG_ADOPTION: &str = "kampr.adoption";
pub const TAG_APPROVAL: &str = "kampr.approval";
pub const TAG_RULE: &str = "kampr.rule";

impl Kind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Blocked => TAG_BLOCKED,
            Self::Done => TAG_DONE,
            Self::Adoption => TAG_ADOPTION,
            Self::Approval => TAG_APPROVAL,
            Self::Rule => TAG_RULE,
        }
    }

    /// The payload version a client must have declared before this kind may be sent to it.
    ///
    /// `Blocked` asks for nothing, because every client that ever subscribed was built for it.
    /// `Done` asks for 3, because a client with one notification slot renders it as the
    /// blocked one — see the note on `VERSION`. `Adoption` asks for 4 for the same reason: an
    /// Android client before it reads an unknown kind as the blocked one. `Approval` asks for 5
    /// for the same reason, and because its buttons are what a v5 client added. `Rule` asks for 7,
    /// which is where a client learnt to keep a slot by its tag.
    pub fn min_payload_version(self) -> i64 {
        match self {
            Self::Blocked => 1,
            Self::Done => 3,
            Self::Adoption => 4,
            Self::Approval => 5,
            Self::Rule => 7,
        }
    }
}

/// One agent pane a notification is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Agent {
    /// The global pane id, which is also the deep link.
    pub pane: String,
    pub node: String,
    pub agent: Option<String>,
    /// Workspace or pane label — what a human calls this agent.
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The one line under the name, and what it says depends on the kind.
    ///
    /// **Blocked: the question itself.** Collie ships "which agent needs you" and makes you open
    /// the app to find out what it wants; the node already extracts this for the `pending`
    /// message, so withholding it here would be a choice rather than a limitation. It also earns
    /// its keep on Android, where the OS may hold the app long enough that a tap arrives before
    /// the tunnel is up — a body that says something useful is all there is until then.
    ///
    /// **Done: where it ran.** Deliberately *not* the agent's closing message: resolving that
    /// means locating and parsing the transcript, measured at 1.99 s on a 30.7 MB one (#409), and
    /// this runs inside a 900 ms collection window for every pane that finished at once. A
    /// working directory is already in the herd model, tells three simultaneous agents apart, and
    /// is not a guess.
    pub detail: Option<String>,
    /// The question it is blocked on, where the agent said what it was rather than a screen being
    /// read for it.
    #[serde(skip)]
    pub ask: Option<Ask>,
}

/// A question an agent put to this node through its own API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ask {
    /// Which question. An answer names it, so one given late decides nothing.
    pub id: String,
    /// What it may be answered with from the notification itself; empty where it has to be seen in
    /// the app first.
    pub options: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub key: String,
    pub label: String,
    /// Takes the operator's own words.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
}

impl Agent {
    /// The session's own name when it has one; otherwise its harness, then its label, then the
    /// raw id. A workspace label alone tells nothing apart: every pane opened from a home
    /// directory is in `~`.
    fn who(&self) -> String {
        if let Some(title) = &self.title {
            return title.clone();
        }
        match (&self.agent, &self.label) {
            (Some(agent), Some(label)) => format!("{agent} · {label}"),
            (Some(agent), None) => agent.clone(),
            (None, Some(label)) => label.clone(),
            (None, None) => self.pane.clone(),
        }
    }
}

impl Agent {
    /// A question the agent put itself is said as it was given; one read off a screen is one line.
    fn asked(&self, unknown: &str) -> String {
        match (&self.ask, &self.detail) {
            (Some(_), Some(question)) => question.clone(),
            (_, detail) => trim(detail.as_deref().unwrap_or(unknown)),
        }
    }
}

/// The payload a service worker receives. Versioned because a service worker outlives the page
/// that registered it and may be older than the node sending to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Notification {
    pub v: u32,
    pub kind: Kind,
    pub title: String,
    pub body: String,
    /// The tag for this notification's kind. A client keys its own slot on this rather than on
    /// `kind`, which is why a worker that has never heard of `done` still keeps the two apart.
    pub tag: String,
    pub count: usize,
    /// Where a tap goes. The single-pane case opens that pane; a batch opens the triage list.
    pub pane: Option<String>,
    pub panes: Vec<Agent>,
    /// Whether this is news. **A notification is a summary of now, not an edge**, so one is also
    /// sent when the outstanding set *shrinks* — and buzzing a phone to tell it there is less
    /// waiting is how the feature gets turned off. A client that does not know this field treats
    /// the payload as an ordinary notification, which is the old behaviour and is not wrong.
    pub alert: bool,
    /// The one approval an `approval` notification is about, which its Allow and Deny answer.
    /// Absent for a batch, which opens the list instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
    /// The one question a `blocked` or `approval` notification can be answered from. Its body is then the whole
    /// question, never a cut one. Absent for a batch, for a question read off a screen, and for one
    /// that needs more than a press; those open the app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<Ask>,
    /// Where a tap goes when there is no pane: a page of somebody else's, https only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// And when there is neither: one of the app's own screens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    /// Not `answer`, whose presses an older client sends somewhere else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub act: Option<Action>,
}

/// Something waiting to be allowed, and what a press may say of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Action {
    pub id: String,
    pub choices: Vec<Press>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Press {
    pub key: String,
    pub label: String,
}

impl Action {
    pub fn new(id: &str, choices: impl IntoIterator<Item = (String, String)>) -> Self {
        let press = |(key, label)| Press { key, label };
        Self {
            id: id.into(),
            choices: choices.into_iter().map(press).collect(),
        }
    }
}

/// What a rule has to say.
#[derive(Debug, Clone, Default)]
pub struct Told {
    pub tag: String,
    pub title: String,
    pub body: String,
    pub pane: Option<String>,
    pub url: Option<String>,
    pub screen: Option<String>,
    pub act: Option<Action>,
}

/// v2 added [`Notification::alert`] and `count: 0`. v3 added [`Kind`] and the second tag. v4
/// added [`Kind::Adoption`] and its tag. v5 added [`Kind::Approval`], its tag and
/// [`Notification::approval`]. v6 added [`Notification::answer`]; an older client ignores it and
/// opens the app, so no kind asks for 6. v7 added [`Kind::Rule`], whose tags are its own, and
/// [`Notification::url`], [`Notification::screen`] and [`Notification::act`].
///
/// **v3 is why a subscription records the payload version it can read.** A client older than it
/// posts every payload into its one blocked slot whatever the tag says, so a `done` sent to one
/// would overwrite a live question — the one degradation this feature may not cause. The gate is
/// in [`crate::Store::push_targets`](../../kampr_auth/struct.Store.html), not here: an old client
/// is never sent a `done` at all, rather than sent one it renders wrongly.
pub const VERSION: u32 = 7;

/// A body is a notification's whole content on a locked phone, and a question cut mid-word is
/// worse than a short one. Push services also cap the encrypted payload at 4096 bytes, which this
/// stays far inside.
const MAX_BODY: usize = 160;

/// A batch is one line per agent, and a shade that clips at a handful of lines shows the rest as
/// a count rather than a cut-off name.
const MAX_LINES: usize = 6;

impl Notification {
    pub fn told(told: Told) -> Self {
        let lines: Vec<String> = told.body.lines().take(MAX_LINES).map(trim).collect();
        Self {
            v: VERSION,
            kind: Kind::Rule,
            title: trim(&told.title),
            body: lines.join("\n"),
            tag: told.tag,
            count: 1,
            pane: told.pane,
            panes: Vec::new(),
            alert: true,
            approval: None,
            answer: None,
            url: told.url.filter(|url| url.starts_with("https://")),
            screen: told.screen,
            act: told.act,
        }
    }

    /// Takes down what was said under `tag`.
    pub fn untold(tag: String) -> Self {
        Self {
            count: 0,
            alert: false,
            ..Self::told(Told {
                tag,
                title: "Taken care of".into(),
                ..Told::default()
            })
        }
    }

    /// **One notification for however many panes changed together.** Three agents finishing a
    /// batch of edits at once is one event to a human, and three notifications racing each other
    /// is how a phone gets muted.
    pub fn batch(kind: Kind, panes: Vec<Agent>) -> Option<Self> {
        Self::build(kind, panes, true)
    }

    /// The same summary, without the buzz: what a device is sent when a pane it was told about
    /// left this kind's set. It names everything *still* outstanding for that device, so the one
    /// that left the shade goes and the rest stay named.
    ///
    /// Nothing outstanding is a notification too — the one that says so and carries `count: 0`,
    /// which is how a client is told to take the prompt down. `batch` returns `None` for an empty
    /// set because an empty *alert* is nothing; an empty *resync* is the whole point.
    pub fn resync(kind: Kind, panes: Vec<Agent>) -> Self {
        Self::build(kind, panes, false).unwrap_or_else(|| Self::clear(kind))
    }

    fn clear(kind: Kind) -> Self {
        let (title, body) = match kind {
            Kind::Blocked => ("Answered elsewhere", "Nothing is waiting on you now"),
            Kind::Done => ("Caught up", "Every finished agent has been seen"),
            Kind::Adoption => ("Adoptions recovered", "Every adopted container is back"),
            Kind::Approval => ("Answered", "No agent is waiting on you"),
            Kind::Rule => ("Taken care of", ""),
        };
        Self {
            v: VERSION,
            kind,
            title: title.to_string(),
            body: body.to_string(),
            tag: kind.tag().to_string(),
            count: 0,
            pane: None,
            panes: Vec::new(),
            alert: false,
            approval: None,
            answer: None,
            url: None,
            screen: None,
            act: None,
        }
    }

    fn build(kind: Kind, panes: Vec<Agent>, alert: bool) -> Option<Self> {
        let first = panes.first()?;
        let (title, body) = match (kind, panes.len()) {
            (Kind::Blocked, 1) => (
                format!("{} needs you", first.who()),
                first.asked("Waiting for an answer"),
            ),
            (Kind::Blocked, n) => (format!("{} need you", newest_and_count(&panes, n)), lines(&panes)),
            (Kind::Done, 1) => (
                format!("{} finished", first.who()),
                trim(
                    first
                        .detail
                        .as_deref()
                        .unwrap_or("It finished while you were away"),
                ),
            ),
            (Kind::Done, n) => (format!("{} finished", newest_and_count(&panes, n)), lines(&panes)),
            (Kind::Adoption, 1) => (
                format!("Adopting {} is failing", first.who()),
                trim(first.detail.as_deref().unwrap_or("It cannot come back")),
            ),
            (Kind::Adoption, n) => (
                format!("Adopting {} is failing", newest_and_count(&panes, n)),
                lines(&panes),
            ),
            (Kind::Approval, 1) => (
                format!("{} asks", first.who()),
                first.asked("An agent is waiting on you"),
            ),
            (Kind::Approval, n) => (format!("{} ask", newest_and_count(&panes, n)), lines(&panes)),
            (Kind::Rule, _) => return None,
        };
        let answer = match panes.len() {
            1 => first.ask.clone().filter(|ask| !ask.options.is_empty()),
            _ => None,
        };
        let (pane, approval) = match (panes.len(), kind) {
            (1, Kind::Approval) => (None, Some(first.pane.clone())),
            (1, Kind::Blocked | Kind::Done) => (Some(first.pane.clone()), None),
            _ => (None, None),
        };
        Some(Self {
            v: VERSION,
            kind,
            title,
            body,
            tag: kind.tag().to_string(),
            count: panes.len(),
            pane,
            approval,
            answer,
            // The payload is capped at 4096 bytes and the body already carries the question.
            panes: panes
                .into_iter()
                .map(|agent| Agent {
                    detail: agent.detail.as_deref().map(trim),
                    ..agent
                })
                .collect(),
            alert,
            url: None,
            screen: None,
            act: None,
        })
    }
}

fn newest_and_count(panes: &[Agent], n: usize) -> String {
    let newest = names(panes).swap_remove(0);
    match n - 1 {
        1 => format!("{newest} and 1 other"),
        rest => format!("{newest} and {rest} others"),
    }
}

fn lines(panes: &[Agent]) -> String {
    let mut lines: Vec<String> = names(panes)
        .into_iter()
        .zip(panes)
        .take(MAX_LINES)
        .map(|(who, p)| match &p.detail {
            Some(detail) => trim(&format!("{who} — {detail}")),
            None => trim(&who),
        })
        .collect();
    if panes.len() > MAX_LINES {
        lines.push(format!("and {} more", panes.len() - MAX_LINES));
    }
    lines.join("\n")
}

/// Two agents of the same harness in the same workspace render the same name, and a body that
/// says "claude · kampr — … · claude · kampr — …" names neither. Only the ambiguous ones get the
/// pane id appended; the rest stay readable.
fn names(panes: &[Agent]) -> Vec<String> {
    let plain: Vec<String> = panes.iter().map(Agent::who).collect();
    plain
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let ambiguous = plain.iter().enumerate().any(|(j, other)| j != i && other == name);
            match ambiguous {
                true => format!("{name} ({})", short(&panes[i].pane)),
                false => name.clone(),
            }
        })
        .collect()
}

/// The herdr-local half of a global pane id — `w3:p2`, not the node ULID in front of it.
fn short(pane: &str) -> &str {
    pane.rsplit('/').next().unwrap_or(pane)
}

/// Cuts at a word boundary, and only when there is one to cut at — a 200-character path with no
/// spaces is better truncated hard than left whole.
fn trim(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= MAX_BODY {
        return text;
    }
    let head: String = text.chars().take(MAX_BODY).collect();
    let cut = head
        .rfind(' ')
        .filter(|at| *at > MAX_BODY / 2)
        .unwrap_or(head.len());
    format!("{}…", head[..cut].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(pane: &str, harness: &str, detail: Option<&str>) -> Agent {
        Agent {
            pane: format!("01J/{pane}"),
            node: "01J".into(),
            agent: Some(harness.into()),
            label: Some("kampr".into()),
            title: None,
            detail: detail.map(str::to_string),
            ask: None,
        }
    }

    fn asked(pane: &str, question: &str, options: &[(&str, &str, bool)]) -> Agent {
        Agent {
            ask: Some(Ask {
                id: format!("ask-{pane}"),
                options: options
                    .iter()
                    .map(|(key, label, text)| Choice {
                        key: key.to_string(),
                        label: label.to_string(),
                        text: *text,
                    })
                    .collect(),
            }),
            ..agent(pane, "claude", Some(question))
        }
    }

    #[test]
    fn a_question_answered_in_place_is_said_whole_and_named() {
        let question = format!("Bash: {}", "cargo test ".repeat(40));
        let note = Notification::batch(
            Kind::Blocked,
            vec![asked(
                "w1:p1",
                &question,
                &[("1", "Allow", false), ("3", "Deny", false)],
            )],
        )
        .unwrap();
        assert_eq!(
            note.body, question,
            "what Allow would allow is all on the notification"
        );
        let sent = serde_json::to_value(&note).unwrap();
        assert_eq!(
            sent["answer"],
            serde_json::json!({
                "id": "ask-w1:p1",
                "options": [{ "key": "1", "label": "Allow" }, { "key": "3", "label": "Deny" }],
            })
        );
        assert!(sent["panes"][0].get("ask").is_none());
        assert!(sent["panes"][0]["detail"].as_str().unwrap().ends_with('…'));
    }

    #[test]
    fn only_a_lone_question_with_something_to_press_is_answered_in_place() {
        let allow = [("1", "Allow", false)];
        let two = vec![asked("w1:p1", "a?", &allow), asked("w2:p1", "b?", &allow)];
        for panes in [
            two,
            vec![asked("w1:p1", "a?", &[])],
            vec![agent("w1:p1", "claude", Some("a?"))],
        ] {
            assert_eq!(Notification::batch(Kind::Blocked, panes).unwrap().answer, None);
        }
        assert_eq!(Notification::resync(Kind::Blocked, Vec::new()).answer, None);
    }

    fn titled(pane: &str, title: &str, cwd: &str) -> Agent {
        Agent {
            title: Some(title.into()),
            label: Some("~".into()),
            ..agent(pane, "claude", Some(cwd))
        }
    }

    /// The report: three finished sessions read `claude · ~ — ~ · claude · robie — ~/dev/robie`,
    /// because every pane opened from a home directory has `~` for a workspace. The session's own
    /// name is what the operator calls it everywhere else, so it is what the shade calls it too.
    #[test]
    fn a_session_with_a_title_is_named_by_it() {
        let note = Notification::batch(
            Kind::Done,
            vec![titled("w1:p1", "Fix the push names", "~/dev/kampr")],
        )
        .unwrap();
        assert_eq!(note.title, "Fix the push names finished");
        assert_eq!(note.body, "~/dev/kampr");
    }

    /// "6 agents finished" says nothing worth opening the shade for. The collapsed notification is
    /// its title, so the title names the newest and counts the rest.
    #[test]
    fn a_batch_is_titled_by_its_first_agent_and_counts_the_rest() {
        let panes = vec![
            titled("w1:p1", "Fix the push names", "~"),
            titled("w2:p1", "Port the mesh", "~"),
            titled("w3:p1", "Tidy the docs", "~"),
        ];
        let done = Notification::batch(Kind::Done, panes.clone()).unwrap();
        assert_eq!(done.title, "Fix the push names and 2 others finished");
        let blocked = Notification::batch(Kind::Blocked, panes[..2].to_vec()).unwrap();
        assert_eq!(blocked.title, "Fix the push names and 1 other need you");
    }

    #[test]
    fn a_batch_names_one_agent_per_line() {
        let note = Notification::batch(
            Kind::Done,
            vec![
                titled("w1:p1", "Fix the push names", "~"),
                agent("w2:p1", "claude", Some("~/dev/robie")),
            ],
        )
        .unwrap();
        assert_eq!(note.body, "Fix the push names — ~\nclaude · kampr — ~/dev/robie");
    }

    #[test]
    fn a_batch_too_long_for_the_shade_says_how_many_it_left_out() {
        let panes: Vec<Agent> = (0..MAX_LINES + 3)
            .map(|i| titled(&format!("w{i}:p1"), &format!("Session {i}"), "~"))
            .collect();
        let note = Notification::batch(Kind::Done, panes).unwrap();
        let lines: Vec<&str> = note.body.lines().collect();
        assert_eq!(lines.len(), MAX_LINES + 1, "{}", note.body);
        assert_eq!(lines[MAX_LINES], "and 3 more");
        assert_eq!(note.count, MAX_LINES + 3);
    }

    /// The thing Collie's own architecture doc calls its known gap. The node already has the
    /// question — it publishes it as `pending` — so a notification that only says which agent is
    /// blocked is withholding what it has.
    #[test]
    fn one_blocked_agent_carries_its_question_in_the_body() {
        let note = Notification::batch(
            Kind::Blocked,
            vec![agent("w3:p2", "claude", Some("Do you want to make this edit?"))],
        )
        .unwrap();
        assert_eq!(note.title, "claude · kampr needs you");
        assert_eq!(note.body, "Do you want to make this edit?");
        assert_eq!(note.pane.as_deref(), Some("01J/w3:p2"));
        assert_eq!(note.count, 1);
    }

    #[test]
    fn an_agent_with_no_question_still_says_something_useful() {
        let note = Notification::batch(Kind::Blocked, vec![agent("w3:p2", "claude", None)]).unwrap();
        assert_eq!(note.body, "Waiting for an answer");
    }

    /// The other half of the feature: an agent that finished while nobody was looking is the
    /// operator's unread flag, and it says so in its own words rather than borrowing the blocked
    /// one's. Its body is where it ran, which is what tells three of them apart.
    #[test]
    fn one_finished_agent_says_it_finished_and_where() {
        let note =
            Notification::batch(Kind::Done, vec![agent("w3:p2", "claude", Some("~/dev/kampr"))]).unwrap();
        assert_eq!(note.title, "claude · kampr finished");
        assert_eq!(note.body, "~/dev/kampr");
        assert_eq!(note.pane.as_deref(), Some("01J/w3:p2"));
    }

    #[test]
    fn a_finished_agent_with_no_directory_still_says_something_useful() {
        let note = Notification::batch(Kind::Done, vec![agent("w3:p2", "claude", None)]).unwrap();
        assert_eq!(note.body, "It finished while you were away");
    }

    /// The whole reason the two kinds are not folded into one notification. One tag is one slot,
    /// so a finished agent arriving under the blocked tag would take a live question off the
    /// phone — and the question is the thing a person is actually needed for.
    #[test]
    fn a_finished_agent_never_lands_in_the_blocked_notifications_slot() {
        let blocked =
            Notification::batch(Kind::Blocked, vec![agent("w1:p1", "claude", Some("Proceed?"))]).unwrap();
        let done = Notification::batch(Kind::Done, vec![agent("w2:p1", "codex", None)]).unwrap();
        assert_ne!(
            blocked.tag, done.tag,
            "one tag is one slot: sharing it means the newer payload erases the older"
        );
        assert_eq!(blocked.tag, TAG_BLOCKED);
        assert_eq!(done.tag, TAG_DONE);
        assert_ne!(Notification::resync(Kind::Blocked, Vec::new()).tag, TAG_DONE);
        assert_ne!(Notification::resync(Kind::Done, Vec::new()).tag, TAG_BLOCKED);
    }

    /// Three agents blocking together is one event to a human. Racing three notifications at them
    /// is how the whole feature gets turned off.
    #[test]
    fn simultaneous_blocks_are_one_notification_naming_every_pane() {
        let note = Notification::batch(
            Kind::Blocked,
            vec![
                agent("w1:p1", "claude", Some("Run the tests?")),
                agent("w2:p1", "codex", Some("Apply the patch?")),
                agent("w3:p1", "claude", None),
            ],
        )
        .unwrap();
        assert_eq!(note.count, 3);
        assert_eq!(note.title, "claude · kampr (w1:p1) and 2 others need you");
        assert!(note.body.contains("Run the tests?"), "{}", note.body);
        assert!(note.body.contains("Apply the patch?"), "{}", note.body);
        assert_eq!(note.panes.len(), 3);
        assert_eq!(
            note.pane, None,
            "a batch opens the triage list, not one of its panes"
        );
    }

    #[test]
    fn simultaneous_finishes_are_one_notification_too() {
        let note = Notification::batch(
            Kind::Done,
            vec![
                agent("w1:p1", "claude", Some("~/dev/kampr")),
                agent("w2:p1", "codex", Some("~/dev/herdr")),
            ],
        )
        .unwrap();
        assert_eq!(note.title, "claude · kampr and 1 other finished");
        assert!(note.body.contains("~/dev/kampr"), "{}", note.body);
        assert!(note.body.contains("~/dev/herdr"), "{}", note.body);
        assert_eq!(note.pane, None);
    }

    /// Two claudes in one workspace are two different agents, and a body naming both the same way
    /// tells you nothing about which is which.
    #[test]
    fn identical_names_in_one_batch_are_disambiguated_by_pane() {
        let note = Notification::batch(
            Kind::Blocked,
            vec![
                agent("w1:p1", "claude", Some("Proceed?")),
                agent("w1:p3", "claude", Some("Proceed?")),
                agent("w2:p1", "codex", Some("Patch?")),
            ],
        )
        .unwrap();
        assert!(note.body.contains("(w1:p1)"), "{}", note.body);
        assert!(note.body.contains("(w1:p3)"), "{}", note.body);
        assert!(
            !note.body.contains("codex · kampr ("),
            "an unambiguous name stays readable: {}",
            note.body
        );
    }

    #[test]
    fn a_failing_adoption_names_the_container_says_why_and_opens_no_pane() {
        let failing = |name: &str, why: &str| Agent {
            ask: None,
            pane: format!("01J/docker:{name}"),
            node: "01J".into(),
            agent: None,
            label: Some(name.into()),
            title: None,
            detail: Some(why.into()),
        };
        let one = Notification::batch(Kind::Adoption, vec![failing("db", "db no longer exists")]).unwrap();
        assert_eq!(one.title, "Adopting db is failing");
        assert_eq!(one.body, "db no longer exists");
        assert_eq!((one.tag.as_str(), one.pane.as_ref()), (TAG_ADOPTION, None));
        assert_eq!(serde_json::to_value(&one).unwrap()["kind"], "adoption");
        assert!(one.alert);

        let two = Notification::batch(
            Kind::Adoption,
            vec![failing("db", "gone"), failing("web", "no space")],
        )
        .unwrap();
        assert_eq!(two.title, "Adopting db and 1 other is failing");
        assert!(two.body.contains("web — no space"), "{}", two.body);
    }

    /// An Android build before v4 reads a kind it does not know as the blocked one, so a failing
    /// adoption sent to it would take a live question off the phone.
    #[test]
    fn only_a_client_that_reads_v4_is_sent_an_adoption() {
        assert_eq!(Kind::Adoption.min_payload_version(), 4);
        assert_eq!(Kind::Done.min_payload_version(), 3);
        assert_eq!(Kind::Blocked.min_payload_version(), 1);
        let tags = [Kind::Blocked, Kind::Done, Kind::Adoption, Kind::Approval].map(Kind::tag);
        assert_eq!(tags, [TAG_BLOCKED, TAG_DONE, TAG_ADOPTION, TAG_APPROVAL]);
    }

    #[test]
    fn an_approval_names_itself_for_the_buttons_that_answer_it_and_only_v5_is_sent_one() {
        assert_eq!(Kind::Approval.min_payload_version(), 5);
        let asking = |id: &str, said: &str| Agent {
            ask: None,
            pane: id.into(),
            node: "pleader".into(),
            agent: Some("Claude on dev".into()),
            label: None,
            title: None,
            detail: Some(said.into()),
        };
        let one = Notification::batch(Kind::Approval, vec![asking("01A", "cargo test")]).unwrap();
        assert_eq!(
            (
                one.title.as_str(),
                one.body.as_str(),
                one.approval.as_deref(),
                one.pane.as_deref()
            ),
            ("Claude on dev asks", "cargo test", Some("01A"), None)
        );
        let two = Notification::batch(
            Kind::Approval,
            vec![asking("01A", "cargo test"), asking("01B", "make")],
        )
        .unwrap();
        assert_eq!((two.count, two.approval.as_deref()), (2, None));
        assert_eq!(serde_json::to_value(&one).unwrap()["kind"], "approval");
    }

    #[test]
    fn every_notification_of_one_kind_shares_that_kinds_tag() {
        let a = Notification::batch(Kind::Blocked, vec![agent("w1:p1", "claude", None)]).unwrap();
        let b = Notification::batch(Kind::Blocked, vec![agent("w2:p1", "codex", None)]).unwrap();
        assert_eq!(a.tag, b.tag);
    }

    #[test]
    fn nothing_blocked_is_no_notification_rather_than_an_empty_one() {
        assert!(Notification::batch(Kind::Blocked, Vec::new()).is_none());
        assert!(Notification::batch(Kind::Done, Vec::new()).is_none());
    }

    /// The gap this feature closes. A prompt answered at the desk left the phone showing it until
    /// somebody tapped it, because the node only ever sent rising edges. Nothing outstanding is a
    /// payload now, and `count: 0` is what tells a client to take the prompt down.
    #[test]
    fn nothing_outstanding_is_the_notification_that_takes_the_prompt_down() {
        for kind in [Kind::Blocked, Kind::Done, Kind::Adoption, Kind::Approval] {
            let clear = Notification::resync(kind, Vec::new());
            assert_eq!(clear.count, 0);
            assert!(clear.panes.is_empty());
            assert_eq!(clear.pane, None);
            assert!(!clear.alert);
            assert_eq!(clear.tag, kind.tag(), "it has to replace what it is clearing");
            assert!(
                !clear.title.is_empty() && !clear.body.is_empty(),
                "a worker older than v2 shows whatever arrives, so an empty title is a blank prompt"
            );
        }
    }

    /// Answering one of three must leave the other two named rather than clearing the lot — and
    /// must not buzz, because there is less waiting than there was.
    #[test]
    fn answering_one_of_three_resyncs_to_the_two_that_are_left_without_alerting() {
        let note = Notification::resync(
            Kind::Blocked,
            vec![
                agent("w2:p1", "codex", Some("Apply the patch?")),
                agent("w3:p1", "claude", None),
            ],
        );
        assert_eq!(note.count, 2);
        assert_eq!(note.title, "codex · kampr and 1 other need you");
        assert!(note.body.contains("Apply the patch?"), "{}", note.body);
        assert!(!note.alert);
    }

    /// The two constructors differ in exactly one field. A resync that shaped its body differently
    /// would make the shade flicker between two renderings of the same herd.
    #[test]
    fn a_resync_and_an_alert_render_the_same_herd_identically() {
        for kind in [Kind::Blocked, Kind::Done] {
            let panes = vec![agent("w1:p1", "claude", Some("Proceed?"))];
            let alerting = Notification::batch(kind, panes.clone()).unwrap();
            let quiet = Notification::resync(kind, panes);
            assert!(alerting.alert);
            assert!(!quiet.alert);
            assert_eq!(alerting.title, quiet.title);
            assert_eq!(alerting.body, quiet.body);
            assert_eq!(alerting.pane, quiet.pane);
        }
    }

    #[test]
    fn a_long_question_is_cut_at_a_word_and_a_long_unbroken_one_is_cut_anyway() {
        let wordy = "word ".repeat(80);
        let note = Notification::batch(Kind::Blocked, vec![agent("w1:p1", "claude", Some(&wordy))]).unwrap();
        assert!(note.body.chars().count() <= MAX_BODY + 1, "{}", note.body);
        assert!(note.body.ends_with('…'));
        assert!(!note.body.contains("  "), "newlines and runs collapse");

        let unbroken = "x".repeat(400);
        let hard =
            Notification::batch(Kind::Blocked, vec![agent("w1:p1", "claude", Some(&unbroken))]).unwrap();
        assert!(hard.body.chars().count() <= MAX_BODY + 1);
    }

    #[test]
    fn a_shell_pane_with_no_harness_is_still_nameable() {
        let note = Notification::batch(
            Kind::Blocked,
            vec![Agent {
                ask: None,
                pane: "01J/w1:p1".into(),
                node: "01J".into(),
                agent: None,
                label: None,
                title: None,
                detail: None,
            }],
        )
        .unwrap();
        assert_eq!(note.title, "01J/w1:p1 needs you");
    }

    /// The wire is read by clients that were written before this field existed, and `kind` is the
    /// field they have never heard of. It has to be a plain lowercase word rather than a tagged
    /// enum, because a payload is JSON a service worker reads with `note.kind`.
    #[test]
    fn the_kind_serialises_as_a_bare_word() {
        let note = Notification::batch(Kind::Done, vec![agent("w1:p1", "claude", None)]).unwrap();
        let json = serde_json::to_value(&note).unwrap();
        assert_eq!(json["kind"], "done");
        assert_eq!(json["v"], 7);
        assert_eq!(json["tag"], TAG_DONE);
    }
}
