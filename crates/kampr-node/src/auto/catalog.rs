//! What can happen and what can be done, as clients are told it. A new trigger is a row here and
//! something that makes its facts.

use serde_json::{Value, json};

pub struct Trigger {
    pub name: &'static str,
    pub source: &'static str,
    label: &'static str,
    fields: &'static [&'static [Known]],
}

struct Known {
    name: &'static str,
    label: &'static str,
    values: &'static [&'static str],
}

const fn any(name: &'static str, label: &'static str) -> Known {
    Known {
        name,
        label,
        values: &[],
    }
}

const fn of(name: &'static str, label: &'static str, values: &'static [&'static str]) -> Known {
    Known { name, label, values }
}

const YES: &[&str] = &["yes", "no"];

const MACHINE: &[Known] = &[any("machine", "Machine"), any("machine_tags", "Machine's tags")];
const PANE: &[Known] = &[
    any("agent", "Agent"),
    any("workspace", "Workspace"),
    any("cwd", "Directory"),
    any("tags", "Tags"),
    any("title", "Title"),
    any("pane", "Session"),
    any("rule", "Started by the rule"),
];
const SESSION: &[Known] = &[
    of("kind", "Kind", &["terminal", "command"]),
    any("command", "Command"),
    any("started_by", "Started by the agent"),
];
const RUN: &[Known] = &[
    any("command", "Command"),
    of("ok", "Succeeded", YES),
    any("exit", "Exit code"),
    any("started_by", "Started by the agent"),
];
const CONTAINER: &[Known] = &[
    any("container", "Container"),
    any("image", "Image"),
    any("project", "Project"),
    any("service", "Service"),
];
const PULL: &[Known] = &[
    any("repo", "Repository"),
    any("org", "Organisation"),
    any("author", "Author"),
    of("author_is", "Author is", &["person", "bot"]),
    any("who", "Who did it"),
    any("title", "Title"),
    any("branch", "Branch"),
    of("fork", "From a fork", YES),
    of("state", "State", &["open", "draft", "merged", "closed"]),
    of("review", "Review", &["approved", "changes", "required"]),
    of("checks", "Checks", &["pass", "fail", "pending"]),
    of("marked", "Marked in the list", YES),
    any("login", "Your login"),
    any("number", "Number"),
    any("url", "Address"),
];
const ASK: &[Known] = &[
    any("agent", "Agent"),
    any("session", "Asked from"),
    of(
        "action",
        "Wants to",
        &["start", "input", "manage", "read", "write"],
    ),
    any("cwd", "Directory"),
    any("asks", "What it asks"),
];
const HOW: &[Known] = &[of("how", "How", &["approved", "changes", "replied"])];
const FIRED: &[Known] = &[any("name", "Name")];

pub const BLOCKED: &str = "agent.blocked";
pub const ASKS: &str = "agent.asks";
pub const DONE: &str = "agent.done";
pub const OPENED_SESSION: &str = "session.opened";
pub const CLOSED_SESSION: &str = "session.closed";
pub const FINISHED: &str = "run.finished";
pub const OFFLINE: &str = "machine.offline";
pub const ONLINE: &str = "machine.online";
pub const CRASHED: &str = "container.crashed";
pub const UNHEALTHY: &str = "container.unhealthy";
pub const ADOPTION: &str = "container.adoption";
pub const ASKED: &str = "pr.asked";
pub const DISMISSED: &str = "pr.dismissed";
pub const REPLIED: &str = "pr.replied";
pub const PUSHED: &str = "pr.pushed";
pub const CLOSED: &str = "pr.closed";
pub const CHECKS: &str = "pr.checks";
pub const FIRE: &str = "fired";

pub const TRIGGERS: &[Trigger] = &[
    Trigger {
        name: ASKS,
        source: "agent",
        label: "An agent asks permission",
        fields: &[ASK, MACHINE],
    },
    Trigger {
        name: BLOCKED,
        source: "agent",
        label: "An agent needs you",
        fields: &[MACHINE, PANE],
    },
    Trigger {
        name: DONE,
        source: "agent",
        label: "An agent finishes",
        fields: &[MACHINE, PANE],
    },
    Trigger {
        name: OPENED_SESSION,
        source: "agent",
        label: "A session opens",
        fields: &[SESSION, MACHINE, PANE],
    },
    Trigger {
        name: CLOSED_SESSION,
        source: "agent",
        label: "A session closes",
        fields: &[SESSION, MACHINE, PANE],
    },
    Trigger {
        name: FINISHED,
        source: "run",
        label: "A command ends",
        fields: &[RUN, MACHINE, PANE],
    },
    Trigger {
        name: ASKED,
        source: "pr",
        label: "You're asked for a review",
        fields: &[PULL, MACHINE],
    },
    Trigger {
        name: DISMISSED,
        source: "pr",
        label: "Your review is dismissed",
        fields: &[PULL, MACHINE],
    },
    Trigger {
        name: REPLIED,
        source: "pr",
        label: "Somebody replies on your pull request",
        fields: &[HOW, PULL, MACHINE],
    },
    Trigger {
        name: PUSHED,
        source: "pr",
        label: "Someone pushes to one you reviewed",
        fields: &[PULL, MACHINE],
    },
    Trigger {
        name: CLOSED,
        source: "pr",
        label: "One you worked on is merged or closed",
        fields: &[PULL, MACHINE],
    },
    Trigger {
        name: CHECKS,
        source: "pr",
        label: "Checks finish on your pull request",
        fields: &[PULL, MACHINE],
    },
    Trigger {
        name: OFFLINE,
        source: "machine",
        label: "A machine goes offline",
        fields: &[MACHINE],
    },
    Trigger {
        name: ONLINE,
        source: "machine",
        label: "A machine comes back",
        fields: &[MACHINE],
    },
    Trigger {
        name: CRASHED,
        source: "container",
        label: "A container crashes",
        fields: &[CONTAINER, MACHINE],
    },
    Trigger {
        name: UNHEALTHY,
        source: "container",
        label: "A container turns unhealthy",
        fields: &[CONTAINER, MACHINE],
    },
    Trigger {
        name: ADOPTION,
        source: "container",
        label: "A container can't come back",
        fields: &[CONTAINER, MACHINE],
    },
    Trigger {
        name: FIRE,
        source: "script",
        label: "A script says so (kampr fire)",
        fields: &[FIRED, MACHINE],
    },
];

impl Trigger {
    pub fn named(name: &str) -> Option<&'static Self> {
        TRIGGERS.iter().find(|t| t.name == name)
    }

    pub fn has(&self, field: &str) -> bool {
        self.fields.iter().copied().flatten().any(|f| f.name == field)
    }
}

/// What a phone shows of these is the set of them now (docs/16), so a rule decides who is in it.
pub fn standing(on: &str) -> bool {
    matches!(on, ASKS | BLOCKED | DONE | ADOPTION)
}

/// Fields that cannot carry a sentence, which are all that may go into a command or a prompt.
pub const FILLS: &[&str] = &[
    "url",
    "repo",
    "org",
    "number",
    "branch",
    "author",
    "who",
    "login",
    "machine",
    "pane",
    "container",
    "name",
    "exit",
    "cwd",
];

/// `given` are the fields scripts have been heard to give, which only they can name.
pub fn triggers(given: &[String]) -> Value {
    let field = |f: &Known| {
        let mut field = json!({ "name": f.name, "label": f.label });
        if !f.values.is_empty() {
            field["values"] = json!(f.values);
        }
        field
    };
    let told = TRIGGERS.iter().map(|t| {
        let mut fields: Vec<Value> = t.fields.iter().copied().flatten().map(field).collect();
        if t.name == FIRE {
            fields.extend(given.iter().map(|name| json!({ "name": name, "label": name })));
        }
        json!({ "name": t.name, "source": t.source, "label": t.label, "fields": fields })
    });
    told.collect()
}

pub fn actions() -> Value {
    json!([
        { "name": "notify", "label": "Notify me" },
        { "name": "run", "label": "Run a command" },
        { "name": "prompt", "label": "Prompt an agent" },
    ])
}
