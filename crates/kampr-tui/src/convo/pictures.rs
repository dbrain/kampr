//! Pictures held for the next reply (docs/04 `paste`, `typed: false`). The node writes each one to a
//! file on the pane's own machine and says what the reply should carry for it; until the reply goes
//! it stands in the box as a label, where it was attached.

use kampr_client::Pasted;
use std::collections::HashMap;

const KEPT: usize = 32;

#[derive(Debug, Clone)]
struct Picture {
    id: String,
    label: String,
    /// What the node said to type for it, once it has the file.
    text: Option<String>,
}

#[derive(Debug, Default)]
pub struct Pictures {
    panes: HashMap<String, Vec<Picture>>,
    labelled: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Words(String),
    Picture(String),
}

impl Part {
    pub fn text(&self) -> &str {
        match self {
            Self::Words(text) | Self::Picture(text) => text,
        }
    }
}

impl Pictures {
    pub fn add(&mut self, pane: &str, id: &str, name: &str) -> String {
        self.labelled += 1;
        let name: String = name
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '[' | ']'))
            .take(40)
            .collect();
        let label = format!("[image {}: {name}]", self.labelled);
        let held = self.panes.entry(pane.to_string()).or_default();
        held.push(Picture {
            id: id.to_string(),
            label: label.clone(),
            text: None,
        });
        // A message taken back still names its pictures, so a sent one is not dropped at once.
        if held.len() > KEPT
            && let Some(at) = held.iter().position(|p| p.text.is_some())
        {
            held.remove(at);
        }
        label
    }

    /// The label and the reason, where the node would not take it. Through a hub another client's
    /// answer arrives here too, and its id is nobody's.
    pub fn answered(&mut self, answer: &Pasted) -> Option<(String, String)> {
        let held = self.panes.get_mut(&answer.pane)?;
        let at = held.iter().position(|p| Some(&p.id) == answer.id.as_ref())?;
        match (&answer.refused, &answer.text) {
            (Some(why), _) => Some((held.remove(at).label, why.clone())),
            (None, Some(text)) => {
                held[at].text = Some(text.trim_end().to_string());
                None
            }
            (None, None) => None,
        }
    }

    /// Every picture still on its way, which nothing will answer for now.
    pub fn lost(&mut self, pane: Option<&str>) -> Vec<(String, String)> {
        let mut lost = Vec::new();
        for (at, held) in &mut self.panes {
            if pane.is_some_and(|pane| pane != at) {
                continue;
            }
            held.retain(|p| {
                if p.text.is_none() {
                    lost.push((at.clone(), p.label.clone()));
                }
                p.text.is_some()
            });
        }
        lost
    }

    pub fn labels(&self, pane: &str) -> Vec<String> {
        self.panes
            .get(pane)
            .into_iter()
            .flatten()
            .map(|p| p.label.clone())
            .collect()
    }

    /// The reply with each label in it become what the node said for its file, or the label of one
    /// the node has not answered for yet.
    pub fn carry(&self, pane: &str, words: &str) -> Result<Vec<Part>, String> {
        let held = self.panes.get(pane).map(Vec::as_slice).unwrap_or_default();
        let mut pieces = Vec::new();
        let mut rest = words;
        while let Some((at, picture)) = held
            .iter()
            .filter_map(|p| Some((rest.find(&p.label)?, p)))
            .min_by_key(|(at, _)| *at)
        {
            let text = picture.text.clone().ok_or_else(|| picture.label.clone())?;
            if at > 0 {
                pieces.push(Part::Words(rest[..at].to_string()));
            }
            pieces.push(Part::Picture(text));
            rest = &rest[at + picture.label.len()..];
        }
        if !rest.is_empty() {
            pieces.push(Part::Words(rest.to_string()));
        }
        Ok(pieces)
    }
}

/// What a reply and a harness's record of it have in common: the words, without their pictures.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.to_ascii_lowercase().find("[image ") {
        out.push_str(&rest[..at]);
        match rest[at..].find(']') {
            Some(end) => {
                out.push(' ');
                rest = &rest[at + end + 1..];
            }
            None => {
                out.push_str(&rest[at..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
