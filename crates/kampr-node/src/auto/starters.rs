//! Rules to begin one's own from (docs/38 §4). An empty machine is the person's to fill in.

use super::catalog::{ASKED, CHECKS, CLOSED_SESSION, FINISHED, OFFLINE, PUSHED};
use serde_json::{Value, json};

pub fn starters() -> Value {
    let review = "Review {url}. Tell me what you would raise, and post nothing to GitHub.";
    let again = "{url} has new commits since I reviewed it. Tell me what changed and whether it is right. Post nothing to GitHub.";
    let run = |text: &str| json!([{ "act": "run", "node": "", "args": ["claude", text] }]);
    let notify = json!([{ "act": "notify" }]);
    let is = |field: &str, value: &str| json!([{ "field": field, "is": "is", "value": value }]);
    json!([
        { "label": "Have an agent review what I'm asked to", "rule": {
            "name": "Review it", "on": [ASKED], "when": is("marked", "yes"), "do": run(review), "start": "tap" } },
        { "label": "Have an agent look again when there are new commits", "rule": {
            "name": "Look again", "on": [PUSHED], "do": run(again), "start": "tap", "wait": 600 } },
        { "label": "Tell me when checks fail on mine", "rule": {
            "name": "Checks failed", "on": [CHECKS], "when": is("checks", "fail"), "do": notify } },
        { "label": "Tell me when a command fails", "rule": {
            "name": "A command failed", "on": [FINISHED], "when": is("ok", "no"), "do": notify } },
        { "label": "Tell me when a machine has been gone for ten minutes", "rule": {
            "name": "A machine is gone", "on": [OFFLINE], "do": notify, "wait": 480 } },
        { "label": "Tell me when a session closes", "rule": {
            "name": "A session closed", "on": [CLOSED_SESSION], "do": notify } },
    ])
}

#[cfg(test)]
mod tests {
    use super::super::rule::{Act, Rule};
    use super::*;

    #[test]
    fn each_is_a_rule_once_its_machine_is_filled_in() {
        for starter in starters().as_array().unwrap() {
            let mut rule: Rule = serde_json::from_value(starter["rule"].clone()).unwrap();
            let empty = rule.check();
            let mut unfinished = false;
            for act in &mut rule.acts {
                if let Act::Run { node, .. } = act {
                    unfinished = true;
                    *node = "01A".into();
                }
            }
            assert_eq!(empty.is_err(), unfinished, "{starter}");
            assert_eq!(rule.check(), Ok(()), "{starter}");
        }
    }
}
