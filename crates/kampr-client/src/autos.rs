//! docs/38 as a client reads it: what can happen, the rules about it, and the ops that change them.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The `auto.list` answer. Every word in it is open to more than this build knows.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoList {
    pub paused: bool,
    pub triggers: Vec<AutoTrigger>,
    pub actions: Vec<AutoKind>,
    /// The fields a command or a prompt may be filled in with.
    pub fills: Vec<String>,
    pub rules: Vec<AutoRule>,
    pub waiting: Vec<AutoWaiting>,
    pub queue: Vec<AutoQueued>,
    /// Rules to begin a new one from.
    pub starters: Vec<AutoStarter>,
    pub log: Vec<AutoDone>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoTrigger {
    pub name: String,
    pub source: String,
    pub label: String,
    pub fields: Vec<AutoField>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoField {
    pub name: String,
    pub label: String,
    /// All it can be, where that is known.
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoKind {
    pub name: String,
    pub label: String,
}

/// Sent back whole, so what this build does not know of it is kept in `rest`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoRule {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    pub on: Vec<String>,
    pub when: Vec<AutoWhen>,
    #[serde(rename = "do")]
    pub acts: Vec<AutoAct>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    pub start: String,
    /// Seconds of quiet before it does anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<u64>,
    /// How many of its runs and prompts go together, and none for any number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_once: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Default for AutoRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            on: Vec::new(),
            when: Vec::new(),
            acts: Vec::new(),
            enabled: true,
            builtin: false,
            start: "auto".into(),
            wait: None,
            at_once: None,
            most: None,
            once: false,
            until: None,
            about: None,
            rest: Map::new(),
        }
    }
}

impl AutoRule {
    pub fn by_itself(&self) -> bool {
        self.start == "auto"
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoWhen {
    pub field: String,
    pub is: String,
    pub value: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl AutoWhen {
    pub fn new(field: &str, is: &str, value: &str) -> Self {
        Self {
            field: field.into(),
            is: is.into(),
            value: value.into(),
            rest: Map::new(),
        }
    }
}

/// What is done, and whatever that one is done with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoAct {
    pub act: String,
    #[serde(flatten)]
    pub with: Map<String, Value>,
}

impl AutoAct {
    pub fn new(act: &str) -> Self {
        Self {
            act: act.into(),
            with: Map::new(),
        }
    }

    pub fn text(&self, name: &str) -> &str {
        self.with.get(name).and_then(Value::as_str).unwrap_or_default()
    }

    pub fn args(&self) -> Vec<String> {
        let args = self.with.get("args").and_then(Value::as_array);
        let args = args.into_iter().flatten().filter_map(Value::as_str);
        args.map(str::to_string).collect()
    }

    pub fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.with.insert(name.into(), value.into());
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoWaiting {
    pub id: String,
    pub rule: String,
    pub name: String,
    /// What happened to it.
    pub says: String,
    pub title: String,
    pub at: i64,
    pub does: String,
    pub url: Option<String>,
}

/// What cannot go yet, and goes by itself once it can.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoQueued {
    #[serde(flatten)]
    pub one: AutoWaiting,
    pub why: String,
    /// The machine it is for, where that is what it waits on.
    pub on: Option<String>,
    pub due: Option<i64>,
}

/// A whole rule but for a machine or an agent left empty for whoever takes it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoStarter {
    pub label: String,
    pub rule: AutoRule,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoDone {
    pub at: i64,
    pub rule: String,
    pub name: String,
    pub title: String,
    pub outcome: String,
    pub why: Option<String>,
    pub pane: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoAbout {
    pub source: String,
    pub title: String,
    pub fields: BTreeMap<String, Value>,
    /// The ids of the rules that could be about it.
    pub rules: Vec<String>,
}

impl AutoAbout {
    /// Its fields as a condition compares them: a list is any of its members.
    pub fn values(&self) -> BTreeMap<String, String> {
        let text = |value: &Value| match value {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            Value::Array(all) => {
                let all: Vec<String> = all.iter().filter_map(Value::as_str).map(str::to_string).collect();
                Some(all.join(","))
            }
            other => Some(other.to_string()),
        };
        let values = self.fields.iter();
        values
            .filter_map(|(name, value)| Some((name.clone(), text(value).filter(|text| !text.is_empty())?)))
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AutoWould {
    pub title: String,
    pub at: i64,
    pub does: String,
}

pub fn list() -> Value {
    json!({ "op": "auto.list" })
}

pub fn about(key: &str) -> Value {
    json!({ "op": "auto.about", "key": key })
}

pub fn set(rule: &AutoRule) -> Value {
    json!({ "op": "auto.set", "rule": rule })
}

pub fn remove(id: &str) -> Value {
    json!({ "op": "auto.drop", "id": id })
}

pub fn pause(on: bool) -> Value {
    json!({ "op": "auto.pause", "mode": if on { "on" } else { "off" } })
}

pub fn would(rule: &AutoRule) -> Value {
    json!({ "op": "auto.try", "rule": rule })
}

pub fn now(id: &str, key: &str) -> Value {
    json!({ "op": "auto.now", "id": id, "key": key })
}

/// Does what an unsaved rule would, once.
pub fn now_with(rule: &AutoRule, key: &str) -> Value {
    json!({ "op": "auto.now", "rule": rule, "key": key })
}

pub fn run(id: &str) -> Value {
    json!({ "op": "auto.run", "id": id })
}

pub fn dismiss(id: &str) -> Value {
    json!({ "op": "auto.dismiss", "id": id })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_goes_back_with_everything_it_came_with() {
        let came = json!({ "id": "r", "name": "Review it", "on": ["pr.asked"], "enabled": false, "start": "tap",
            "when": [{ "field": "repo", "is": "near", "value": "klaxon", "within": 3 }],
            "do": [{ "act": "sing", "tune": { "key": "C" } }], "wait": 60, "at_once": 0, "most": 5, "once": true, "until": 9,
            "colour": "red" });
        let rule: AutoRule = serde_json::from_value(came.clone()).unwrap();
        assert_eq!(serde_json::to_value(&rule).unwrap(), came);
    }

    #[test]
    fn a_new_rule_has_no_id_and_says_only_what_was_set() {
        let rule = AutoRule {
            name: "n".into(),
            ..AutoRule::default()
        };
        assert_eq!(
            set(&rule),
            json!({ "op": "auto.set", "rule": { "name": "n", "on": [], "when": [], "do": [],
                                                "enabled": true, "start": "auto" } })
        );
    }

    #[test]
    fn a_things_fields_are_words_a_condition_can_hold() {
        let about = AutoAbout {
            fields: serde_json::from_value(
                json!({ "repo": "a/b", "number": 7, "tags": ["x", "y"], "who": null, "none": [] }),
            )
            .unwrap(),
            ..AutoAbout::default()
        };
        let want = [("number", "7"), ("repo", "a/b"), ("tags", "x,y")];
        let want = want.map(|(name, value)| (name.to_string(), value.to_string()));
        assert_eq!(about.values(), want.into());
    }
}
