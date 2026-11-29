use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// What a source can do, as the source says it: a control the client does not draw is an ability
/// the source does not declare.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Abilities {
    pub input: BTreeSet<InputAbility>,
    pub steer: BTreeSet<Steer>,
    pub asks: BTreeSet<AskAbility>,
    pub streams: BTreeSet<Stream>,
    pub facts: BTreeSet<Fact>,
    pub lifecycle: BTreeSet<Lifecycle>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputAbility {
    Images,
    Files,
    Slash,
    Mention,
    QueueNext,
    SendNow,
    Unqueue,
    Workers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Steer {
    Interrupt,
    Continue,
    Pause,
    Resume,
    Stop,
    Background,
    StopTask,
    Compact,
    Clear,
    Rewind,
    Fork,
    Rename,
    Aside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AskAbility {
    Permission,
    Always,
    EditInput,
    Question,
    FreeText,
    Plan,
    Form,
    Url,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stream {
    Text,
    ToolArgs,
    Thinking,
    TaskOutput,
    SubLive,
    Hooks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fact {
    Account,
    Billing,
    Limits,
    Context,
    Cost,
    Trouble,
    Mcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lifecycle {
    Create,
    Resume,
    End,
    ToTerminal,
    FromTerminal,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The client reads these words off the wire, and a word it spells another way is a control it
    /// never draws.
    #[test]
    fn the_client_spells_every_ability_it_reads_as_the_wire_does() {
        let client = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../client/shared/src/commonMain/kotlin/dev/kampr/shared/wire/Protocol.kt"
        ))
        .expect("the client's wire");
        let word = |ability: InputAbility| {
            serde_json::to_value(ability)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        };
        for ability in [
            InputAbility::Images,
            InputAbility::Files,
            InputAbility::Slash,
            InputAbility::Mention,
            InputAbility::QueueNext,
            InputAbility::SendNow,
            InputAbility::Unqueue,
            InputAbility::Workers,
        ] {
            let read = format!("\"{}\" in input", word(ability));
            assert!(client.contains(&read), "{read} is nowhere in Protocol.kt");
        }
    }
}
