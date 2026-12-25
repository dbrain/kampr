use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Area {
    #[default]
    Terminals,
    Containers,
    Background,
}

impl Area {
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Terminals => "›_",
            Self::Containers => "▣",
            Self::Background => "◉",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tab {
    pub area: Area,
    pub count: usize,
}

pub fn step(tabs: &[Tab], from: Area, by: i32) -> Option<Area> {
    let at = tabs.iter().position(|t| t.area == from)? as i32;
    let n = tabs.len() as i32;
    Some(tabs[(at + by).rem_euclid(n) as usize].area)
}

/// An area string a newer build wrote reads as the default rather than failing the whole file.
fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Area, D::Error> {
    let raw = String::deserialize(d)?;
    Ok(serde_json::from_value(serde_json::Value::String(raw)).unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Host {
    #[serde(deserialize_with = "lenient")]
    pub area: Area,
    pub stopped: bool,
    pub quiet: bool,
    pub resumes_folded: bool,
    /// The agents opened here (docs/28), each its grant and session label.
    pub agents: BTreeSet<String>,
}

fn agent_key(grant: &str, label: Option<&str>) -> String {
    format!("{grant}\u{1f}{}", label.unwrap_or_default())
}

/// Where the fold of every machine's quiet sessions is kept, beside the machines' own.
const EVERY: &str = "*";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Hosts(BTreeMap<String, Host>);

impl Hosts {
    pub fn area(&self, node: &str) -> Area {
        self.0.get(node).map(|h| h.area).unwrap_or_default()
    }

    pub fn show(&mut self, node: &str, area: Area) {
        self.0.entry(node.to_string()).or_default().area = area;
    }

    pub fn stopped(&self, node: &str) -> bool {
        self.0.get(node).is_some_and(|h| h.stopped)
    }

    pub fn flip_stopped(&mut self, node: &str) {
        let host = self.0.entry(node.to_string()).or_default();
        host.stopped = !host.stopped;
    }

    pub fn quiet_open(&self, node: Option<&str>) -> bool {
        self.0.get(node.unwrap_or(EVERY)).is_some_and(|h| h.quiet)
    }

    pub fn flip_quiet(&mut self, node: Option<&str>) {
        let host = self.0.entry(node.unwrap_or(EVERY).to_string()).or_default();
        host.quiet = !host.quiet;
    }

    pub fn agents_open(&self, node: &str, grant: &str, label: Option<&str>) -> bool {
        self.0
            .get(node)
            .is_some_and(|h| h.agents.contains(&agent_key(grant, label)))
    }

    pub fn flip_agents(&mut self, node: &str, grant: &str, label: Option<&str>) {
        let agents = &mut self.0.entry(node.to_string()).or_default().agents;
        let key = agent_key(grant, label);
        if !agents.remove(&key) {
            agents.insert(key);
        }
    }

    pub fn resumes_folded(&self, node: &str) -> bool {
        self.0.get(node).is_some_and(|h| h.resumes_folded)
    }

    pub fn flip_resumes(&mut self, node: &str) {
        let host = self.0.entry(node.to_string()).or_default();
        host.resumes_folded = !host.resumes_folded;
    }
}
