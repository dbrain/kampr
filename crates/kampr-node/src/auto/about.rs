//! What a thing in front of somebody is to the rules: a pull request, a session, a machine or a
//! container (docs/38 §4).

use super::catalog::{ADOPTION, ASKED, DONE, OFFLINE};
use super::fact::{Fact, Field};
use super::herd::{container_id, of_container, of_machine, of_pane};
use crate::state::Node;

pub struct About {
    pub source: &'static str,
    /// It, as though something had happened to it.
    pub fact: Fact,
}

pub async fn about(node: &Node, key: &str) -> Option<About> {
    if key.starts_with("https://") {
        let (title, fields) = node.prs.about(node, key).await?;
        let fact = Fact {
            on: ASKED.into(),
            key: String::new(),
            about: key.into(),
            says: String::new(),
            title,
            at: kampr_auth::now(),
            fields,
            url: Some(key.into()),
            pane: None,
            cohort: None,
        };
        return Some(About { source: "pr", fact });
    }
    let herd = node.herd();
    if let Some(pane) = herd.pane(key) {
        return Some(About {
            source: "agent",
            fact: of_pane(DONE, &herd, pane),
        });
    }
    if let Some(machine) = herd.node(key) {
        return Some(About {
            source: "machine",
            fact: of_machine(OFFLINE, machine),
        });
    }
    let machine = herd.node(key.split('/').next()?)?;
    let container = machine
        .containers
        .iter()
        .find(|c| container_id(machine, c) == key)?;
    Some(About {
        source: "container",
        fact: of_container(ADOPTION, machine, container),
    })
}

impl About {
    /// As the first thing the rule listens for, so its actions can be done now.
    pub fn now(mut self, on: Option<&String>) -> Fact {
        if let Some(on) = on {
            self.fact.on.clone_from(on);
        }
        self.fact.fields.remove("marked");
        self.fact.says = "Asked for".into();
        self.fact
    }

    pub fn title(&self) -> String {
        match self.source {
            "machine" => self.fact.one("machine").unwrap_or_default().into(),
            "container" => self.fact.one("container").unwrap_or_default().into(),
            _ => self.fact.title.clone(),
        }
    }

    pub fn fields(&self) -> &std::collections::BTreeMap<String, Field> {
        &self.fact.fields
    }
}
