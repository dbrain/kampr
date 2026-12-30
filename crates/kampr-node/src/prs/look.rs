//! A branch's own pull request, and what is said about it (docs/37 §8). Each part is a question of
//! its own: together they are more than GitHub will answer (§1).

mod checks;
mod find;
mod said;

use crate::git::{Github, Tools};
use checks::Checks;
use find::Found;
use said::{Remark, Thread};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::thread;

/// Of one comment, one summary or one note.
const LONGEST: usize = 10_000;

#[derive(Debug, Serialize)]
pub struct Look {
    at: i64,
    #[serde(flatten)]
    pull: Found,
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<String>,
    #[serde(flatten)]
    checks: Checks,
    threads: Vec<Thread>,
    said: Vec<Remark>,
    /// How many of a list were not sent.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    more: BTreeMap<&'static str, usize>,
}

fn words(of: &Value) -> Option<String> {
    let said = of.as_str()?.trim();
    let mut kept: String = said
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(LONGEST)
        .collect();
    if said.chars().nth(LONGEST).is_some() {
        kept.push('…');
    }
    (!kept.is_empty()).then_some(kept)
}

fn address(of: &Value) -> Option<String> {
    let url = of.as_str()?;
    (url.starts_with("https://") || url.starts_with("http://")).then(|| url.to_string())
}

/// Every page there is of the list at `list` in a pull request, up to `most`, and the first answer whole.
fn pages(
    github: &Github,
    query: &str,
    id: &str,
    list: &str,
    most: usize,
) -> Result<(Value, Vec<Value>), String> {
    let (mut first, mut nodes, mut after) = (None, Vec::new(), Value::Null);
    for _ in 0..most {
        let said = github.graphql(query, json!({ "id": id, "after": after }))?;
        if said["node"].is_null() {
            return Err("GitHub no longer has that pull request".into());
        }
        let page = said.pointer(list).unwrap_or(&Value::Null);
        nodes.extend(page["nodes"].as_array().into_iter().flatten().cloned());
        let more = page["pageInfo"]["hasNextPage"] == true;
        after = page["pageInfo"]["endCursor"].clone();
        first.get_or_insert(said);
        if !more {
            break;
        }
    }
    Ok((first.unwrap_or_default(), nodes))
}

/// Blocking, for as long as GitHub takes. `args` are a login's id, `owner/name` and a branch.
pub fn look(tools: &Tools, args: &[String]) -> Result<Option<Look>, String> {
    let asked = match args {
        [id, repo, branch] if !branch.trim().is_empty() => repo
            .split_once('/')
            .filter(|(owner, name)| !owner.is_empty() && !name.is_empty() && !name.contains('/'))
            .map(|(owner, name)| (id, owner, name, branch)),
        _ => None,
    };
    let (id, owner, name, branch) =
        asked.ok_or("prs.look needs `args`: an id prs.logins gave, owner/name and a branch")?;
    let held = tools.github_logins()?;
    let login = held.iter().find(|login| login.id() == *id);
    let github = tools.github(login.ok_or("gh is no longer logged in")?)?;
    let Some(pull) = find::find(&github, owner, name, branch)? else {
        return Ok(None);
    };
    let ((checks, unsent), (threads, quieter), said) = thread::scope(|scope| {
        let checks = scope.spawn(|| checks::checks(&github, &pull.id));
        let threads = scope.spawn(|| said::threads(&github, &pull.id));
        let said = said::said(&github, &pull.id);
        let broke = |_| "reading GitHub broke off".to_string();
        Ok::<_, String>((
            checks.join().map_err(broke)??,
            threads.join().map_err(broke)??,
            said?,
        ))
    })?;
    let more = [("failing", unsent), ("threads", quieter), ("said", said.unsent)];
    Ok(Some(Look {
        at: kampr_auth::now(),
        pull,
        review: said.review,
        checks,
        threads,
        said: said.remarks,
        more: more.into_iter().filter(|(_, count)| *count > 0).collect(),
    }))
}
