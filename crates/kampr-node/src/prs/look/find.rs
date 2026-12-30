use crate::git::Github;
use crate::prs::facts::{state, title, unix, who};
use crate::prs::rules::same;
use serde::Serialize;
use serde_json::{Value, json};

const TOLD: &str = "nodes{id number title url state isDraft createdAt author{__typename login} \
headRepository{nameWithOwner} repository{nameWithOwner}}";

#[derive(Debug, Serialize)]
pub struct Found {
    #[serde(skip)]
    pub id: String,
    url: String,
    number: u64,
    title: String,
    author: String,
    state: &'static str,
}

fn found(node: &Value) -> Option<Found> {
    let url = node["url"].as_str().filter(|url| url.starts_with("https://"))?;
    Some(Found {
        id: node["id"].as_str()?.to_string(),
        url: url.to_string(),
        number: node["number"].as_u64()?,
        title: title(node)?,
        author: who(&node["author"]).0,
        state: state(node)?,
    })
}

/// The pull request `branch` of a repository is on: an open one before one that is over, one from the
/// repository itself before a fork's, then the newest.
pub fn find(github: &Github, owner: &str, name: &str, branch: &str) -> Result<Option<Found>, String> {
    let newest = "first:20,orderBy:{field:CREATED_AT,direction:DESC}";
    // A fork's are its parent's. The ref finds the branch's own among many forks' of the same name,
    // and the lists find one whose branch has been deleted.
    let query = format!(
        "query($owner:String!,$name:String!,$branch:String!,$ref:String!){{repository(owner:$owner,name:$name){{\
nameWithOwner defaultBranchRef{{name}} pullRequests(headRefName:$branch,{newest}){{{TOLD}}} \
parent{{nameWithOwner pullRequests(headRefName:$branch,{newest}){{{TOLD}}}}} \
ref(qualifiedName:$ref){{associatedPullRequests({newest}){{{TOLD}}}}}}}}}"
    );
    let asked = json!({
        "owner": owner, "name": name, "branch": branch, "ref": format!("refs/heads/{branch}"),
    });
    let said = github.graphql(&query, asked)?;
    let repo = &said["repository"];
    let full = repo["nameWithOwner"]
        .as_str()
        .ok_or("GitHub did not say which repository that is")?;
    let own = |node: &Value| {
        let from = node["headRepository"]["nameWithOwner"].as_str();
        from.is_some_and(|from| same(from, full))
    };
    // Every fork has a branch of this name, and what is on theirs is nothing to do with this one.
    let default = repo["defaultBranchRef"]["name"] == branch;
    let list = |of: &Value| of["nodes"].as_array().cloned().unwrap_or_default();
    let mut all = list(&repo["pullRequests"]);
    all.retain(|node| !default || own(node));
    let parent = &repo["parent"];
    all.extend(list(&parent["pullRequests"]).into_iter().filter(own));
    // A ref's are wherever they were opened, a stranger's copy pulling from this repository included.
    let upstream = parent["nameWithOwner"].as_str().unwrap_or(full);
    let here = |node: &Value| {
        let to = node["repository"]["nameWithOwner"].as_str();
        to.is_some_and(|to| same(to, full) || same(to, upstream))
    };
    let of_ref = list(&repo["ref"]["associatedPullRequests"]);
    all.extend(of_ref.into_iter().filter(|node| own(node) && here(node)));
    let best = all.iter().max_by_key(|node| {
        let open = node["state"] == "OPEN";
        (open, own(node), unix(&node["createdAt"]))
    });
    Ok(best.and_then(found))
}
