use super::{NO_WORDS, Pressed, card, not_an_answer, option};
use crate::pending::Pending;
use serde_json::{Value, json};

const REACH: &str = "It will run commands, read their output and type into terminals on every machine in \
                     the herd, as anyone with this machine's Kampr can. Revoke it from Devices at any time.";

/// The grant's mode, chosen as it is allowed. Each key is a `kampr_auth::grants::Mode`.
const MODES: [(&str, &str, &str); 4] = [
    (
        "ask_new",
        "Ask for new places",
        "Asks the first time it runs in a folder on a machine",
    ),
    (
        "ask_each",
        "Ask every time",
        "Asks before every command and every keystroke",
    ),
    ("yolo", "Allow everything", "Never asks"),
    ("read_only", "Look only", "Sees the herd and changes nothing"),
];

/// `kampr mcp` asking to be made an agent device (docs/28).
#[derive(Debug)]
pub struct Grant {
    question: String,
}

impl Grant {
    pub fn of(event: &Value) -> Self {
        let named = |key: &str| event[key].as_str().map(str::trim).filter(|s| !s.is_empty());
        let agent = named("agent").unwrap_or("An agent");
        let question = match (named("cwd"), named("host")) {
            (Some(cwd), Some(host)) => format!("{agent} in {cwd} on {host} wants to reach your herd"),
            (Some(cwd), None) => format!("{agent} in {cwd} wants to reach your herd"),
            _ => format!("{agent} wants to reach your herd"),
        };
        Self { question }
    }

    pub fn view(&self) -> Pending {
        card(
            self.question.clone(),
            Some("Kampr for agents".into()),
            MODES
                .iter()
                .map(|(key, label, about)| option(key, label, Some(about), false))
                .chain([option("deny", "Deny", None, false)])
                .collect(),
            Some(REACH.into()),
        )
    }

    pub fn press(&self, key: &str, text: Option<&str>) -> Result<Pressed, String> {
        if text.is_some() {
            return Err(NO_WORDS.into());
        }
        match MODES.iter().any(|(mode, ..)| *mode == key) || key == "deny" {
            true => Ok(Pressed::Decided(json!({ "grant": key }).to_string())),
            false => Err(not_an_answer(key)),
        }
    }
}
