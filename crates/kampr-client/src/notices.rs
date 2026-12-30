//! A notification as `notices.watch` brings it (docs/16): the payload a push service would carry.

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Notice {
    /// Open: a node may have more kinds than this build knows.
    pub kind: String,
    pub title: String,
    pub body: String,
    /// Which notification this is: the next one of the same tag replaces it.
    pub tag: String,
    /// How many are in its set, and none takes it down.
    pub count: usize,
    pub alert: bool,
    pub pane: Option<String>,
    pub panes: Vec<NoticePane>,
    pub act: Option<NoticeAct>,
}

impl Default for Notice {
    fn default() -> Self {
        Self {
            kind: String::new(),
            title: String::new(),
            body: String::new(),
            tag: String::new(),
            count: 1,
            alert: true,
            pane: None,
            panes: Vec::new(),
            act: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NoticePane {
    pub pane: String,
}

/// What waits on a press before a rule does it (docs/38).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NoticeAct {
    pub id: String,
}
