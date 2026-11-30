/// One answer to a plan: its key, what it says, and the mode an approval leaves plan mode for (#635).
/// The one with no mode sends the plan back with words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub key: String,
    pub label: String,
    pub mode: Option<&'static str>,
}

const REVISE: &str = "No, tell Claude what to change";

/// The modes a plan is approved into, by the words Claude's own dialog offers them in (#708).
const MODES: [(&str, &str, &str); 4] = [
    (
        "bypass permissions",
        "Yes, and bypass permissions",
        "bypassPermissions",
    ),
    ("auto mode", "Yes, and use auto mode", "auto"),
    ("auto-accept edits", "Yes, auto-accept edits", "acceptEdits"),
    ("manually approve", "Yes, manually approve edits", "default"),
];

/// The answers where no dialog of Claude's says which it offers. Leaving for bypass is one of them
/// only in a session that was there before it planned.
pub fn answers(bypassing: bool) -> Vec<Answer> {
    numbered(
        MODES
            .iter()
            .filter(|(.., mode)| bypassing || *mode != "bypassPermissions")
            .map(|(_, label, mode)| (label.to_string(), Some(*mode)))
            .chain([(REVISE.to_string(), None)])
            .collect(),
    )
}

/// The answers of Claude's own dialog, which offers one mode beside the manual one: bypass where the
/// session may, else auto, else accepting edits (#708). Read off its labels; a row no hook can answer
/// — clearing the context, a cloud session — is left out.
pub fn offered<'a>(labels: impl Iterator<Item = &'a str>) -> Vec<Answer> {
    let rows = labels
        .filter_map(|label| {
            let said = label.to_lowercase();
            let (.., mode) = MODES.iter().find(|(words, ..)| said.contains(words))?;
            (!said.contains("clear context")).then(|| (label.to_string(), Some(*mode)))
        })
        .chain([(REVISE.to_string(), None)])
        .collect();
    numbered(rows)
}

pub fn named<'a>(answers: &'a [Answer], key: &str) -> Option<&'a Answer> {
    answers.iter().find(|a| a.key == key)
}

fn numbered(rows: Vec<(String, Option<&'static str>)>) -> Vec<Answer> {
    rows.into_iter()
        .enumerate()
        .map(|(i, (label, mode))| Answer {
            key: (i + 1).to_string(),
            label,
            mode,
        })
        .collect()
}
