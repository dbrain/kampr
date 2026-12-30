//! One time something happened, and what it can be filtered on (docs/38 §3).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Field {
    One(String),
    Many(Vec<String>),
}

impl Field {
    pub fn each(&self) -> &[String] {
        match self {
            Self::One(value) => std::slice::from_ref(value),
            Self::Many(values) => values,
        }
    }
}

pub type Fields = BTreeMap<String, Field>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub on: String,
    /// Which time: the same one is never acted on twice.
    pub key: String,
    /// The pane, machine, container or pull request it happened to.
    pub about: String,
    pub says: String,
    pub title: String,
    pub at: i64,
    pub fields: Fields,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// The cohort of the session it happened in, which may be gone by the time that is asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cohort: Option<String>,
}

impl Fact {
    pub fn one(&self, field: &str) -> Option<&str> {
        match self.fields.get(field)? {
            Field::One(value) => Some(value),
            Field::Many(_) => None,
        }
    }
}

pub fn put(fields: &mut Fields, name: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|v| !v.is_empty()) {
        fields.insert(name.into(), Field::One(value.into()));
    }
}

pub fn yes(is: bool) -> Option<&'static str> {
    Some(if is { "yes" } else { "no" })
}
