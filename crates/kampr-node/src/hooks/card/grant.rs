use super::{NO_WORDS, Pressed, card, not_an_answer, option};
use crate::pending::Pending;
use kampr_core::grant::{MODES, REACH, question};
use serde_json::{Value, json};

/// `kampr mcp` asking to be made an agent device (docs/28).
#[derive(Debug)]
pub struct Grant {
    question: String,
}

impl Grant {
    pub fn of(event: &Value) -> Self {
        Self {
            question: question(
                event["agent"].as_str(),
                event["cwd"].as_str(),
                event["host"].as_str(),
            ),
        }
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
