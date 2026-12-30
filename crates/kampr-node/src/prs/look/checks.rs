use super::{address, pages, words};
use crate::git::Github;
use crate::prs::facts;
use serde::Serialize;
use serde_json::{Value, json};

const CHECKS: &str = "query($id:ID!,$after:String){node(id:$id){...on PullRequest{commits(last:1){nodes{commit{\
statusCheckRollup{state contexts(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{__typename \
...on CheckRun{id name status conclusion detailsUrl title summary startedAt \
checkSuite{workflowRun{event workflow{name}}}} \
...on StatusContext{context state targetUrl description}}}}}}}}}}";
const LIST: &str = "/node/commits/nodes/0/commit/statusCheckRollup/contexts";
const PAGES: usize = 5;

const NOTES: &str = "query($ids:[ID!]!){nodes(ids:$ids){...on CheckRun{id annotations(first:50){nodes{\
path location{start{line}} annotationLevel message title}}}}}";

const MOST_FAILING: usize = 30;
const MOST_NOTES: usize = 20;

#[derive(Debug, Serialize)]
pub struct Checks {
    /// Of them all together, as a row of the list has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    checks: Option<String>,
    passed: usize,
    pending: usize,
    failing: Vec<Failing>,
}

#[derive(Debug, Serialize)]
struct Failing {
    #[serde(skip)]
    id: Option<String>,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    notes: Vec<Note>,
}

#[derive(Debug, Serialize)]
struct Note {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
    text: String,
}

#[derive(PartialEq, Eq)]
enum Verdict {
    Passed,
    Pending,
    Failed,
    /// Skipped, or with no opinion.
    Neither,
}

fn verdict(check: &Value) -> Verdict {
    let said = match check["__typename"] == "StatusContext" {
        true => &check["state"],
        false if check["status"] != "COMPLETED" => return Verdict::Pending,
        false => &check["conclusion"],
    };
    match said.as_str() {
        Some("SUCCESS") => Verdict::Passed,
        Some("PENDING" | "EXPECTED") => Verdict::Pending,
        Some("NEUTRAL" | "SKIPPED" | "STALE") | None => Verdict::Neither,
        Some(_) => Verdict::Failed,
    }
}

fn is_rerun(a: &Value, b: &Value) -> bool {
    let run = |of: &Value| of["checkSuite"]["workflowRun"].clone();
    a["__typename"] == "CheckRun"
        && b["__typename"] == "CheckRun"
        && a["name"] == b["name"]
        && run(a) == run(b)
}

/// GitHub keeps every run of a check, and only the last one started counts.
fn latest(all: Vec<Value>) -> Vec<Value> {
    let mut kept: Vec<Value> = Vec::new();
    for check in all {
        match kept.iter_mut().find(|held| is_rerun(held, &check)) {
            // The dates are all one format and in UTC, so they compare as they are.
            Some(held) if held["startedAt"].as_str() < check["startedAt"].as_str() => *held = check,
            Some(_) => {}
            None => kept.push(check),
        }
    }
    kept
}

fn failing(check: &Value) -> Option<Failing> {
    if check["__typename"] == "StatusContext" {
        return Some(Failing {
            id: None,
            name: check["context"].as_str()?.to_string(),
            url: address(&check["targetUrl"]),
            summary: words(&check["description"]),
            notes: Vec::new(),
        });
    }
    let name = check["name"].as_str()?;
    let workflow = check["checkSuite"]["workflowRun"]["workflow"]["name"].as_str();
    Some(Failing {
        id: check["id"].as_str().map(str::to_string),
        name: workflow.map_or(name.to_string(), |workflow| format!("{workflow} / {name}")),
        url: address(&check["detailsUrl"]),
        summary: words(&check["title"]).or_else(|| words(&check["summary"])),
        notes: Vec::new(),
    })
}

fn note(said: &Value) -> Option<Note> {
    Some(Note {
        path: said["path"].as_str()?.to_string(),
        line: said["location"]["start"]["line"].as_u64(),
        text: words(&said["message"]).or_else(|| words(&said["title"]))?,
    })
}

fn annotate(github: &Github, failing: &mut [Failing]) -> Result<(), String> {
    let ids: Vec<&String> = failing.iter().filter_map(|f| f.id.as_ref()).collect();
    if ids.is_empty() {
        return Ok(());
    }
    let said = github.graphql(NOTES, json!({ "ids": ids }))?;
    for run in said["nodes"].as_array().into_iter().flatten() {
        let of = failing
            .iter_mut()
            .find(|f| f.id.is_some() && f.id.as_deref() == run["id"].as_str());
        let Some(of) = of else { continue };
        let notes = run["annotations"]["nodes"].as_array().into_iter().flatten();
        let notes = notes.filter(|note| note["annotationLevel"] == "FAILURE");
        of.notes = notes.filter_map(note).take(MOST_NOTES).collect();
    }
    Ok(())
}

/// And how many failing ones were left out.
pub fn checks(github: &Github, id: &str) -> Result<(Checks, usize), String> {
    let (first, all) = pages(github, CHECKS, id, LIST, PAGES)?;
    let all = latest(all);
    let count = |wanted: Verdict| all.iter().filter(|check| verdict(check) == wanted).count();
    let failed = all.iter().filter(|check| verdict(check) == Verdict::Failed);
    let mut failing: Vec<Failing> = failed.filter_map(failing).collect();
    let unsent = failing.len().saturating_sub(MOST_FAILING);
    failing.truncate(MOST_FAILING);
    // One that failed is worth knowing of without what it said.
    if let Err(why) = annotate(github, &mut failing) {
        tracing::debug!(why, "could not read the notes of the failing checks");
    }
    let checks = Checks {
        checks: facts::checks(&first["node"]),
        passed: count(Verdict::Passed),
        pending: count(Verdict::Pending),
        failing,
    };
    Ok((checks, unsent))
}
