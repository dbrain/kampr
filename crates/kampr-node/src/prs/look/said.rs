use super::{address, pages, words};
use crate::git::Github;
use crate::prs::facts::{review, unix, who};
use serde::Serialize;
use serde_json::{Value, json};

const THREADS: &str = "query($id:ID!,$after:String){node(id:$id){...on PullRequest{reviewThreads(first:50,after:$after){\
totalCount pageInfo{hasNextPage endCursor} nodes{id path line startLine diffSide subjectType isResolved isOutdated \
comments(first:50){nodes{state isMinimized body url createdAt author{__typename login}}}}}}}}";
const PAGES: usize = 4;
const MOST_THREADS: usize = 100;

/// Answering in a thread makes a review with no words, so those are asked for apart from the verdicts
/// they would crowd out.
const SAID: &str = "query($id:ID!){node(id:$id){...on PullRequest{reviewDecision \
verdicts:reviews(last:50,states:[APPROVED,CHANGES_REQUESTED]){totalCount \
nodes{state isMinimized body url submittedAt author{__typename login}}} \
remarks:reviews(last:100,states:[COMMENTED,DISMISSED]){\
nodes{state isMinimized body url submittedAt author{__typename login}}} \
comments(last:50){totalCount nodes{isMinimized body url createdAt author{__typename login}}}}}}";
const MOST_SAID: usize = 100;

#[derive(Debug, Serialize)]
pub struct Thread {
    id: String,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
    /// Its first line, where it is about more than one.
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<u64>,
    side: &'static str,
    resolved: bool,
    outdated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    said: Vec<Comment>,
}

#[derive(Debug, Serialize)]
struct Comment {
    who: String,
    bot: bool,
    when: i64,
    text: String,
}

#[derive(Debug, Serialize)]
pub struct Remark {
    #[serde(flatten)]
    comment: Comment,
    how: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

/// `None` is one somebody has hidden, or not sent yet, which only its author is shown.
fn comment(said: &Value, when: &str) -> Option<Comment> {
    if said["isMinimized"] == true || said["state"] == "PENDING" {
        return None;
    }
    let (who, bot) = who(&said["author"]);
    Some(Comment {
        who,
        bot,
        when: unix(&said[when])?,
        text: words(&said["body"]).unwrap_or_default(),
    })
}

fn thread(node: &Value) -> Option<Thread> {
    let comments = node["comments"]["nodes"].as_array()?;
    let said: Vec<Comment> = comments.iter().filter_map(|c| comment(c, "createdAt")).collect();
    if said.is_empty() {
        return None;
    }
    let line = node["line"].as_u64().filter(|_| node["subjectType"] != "FILE");
    Some(Thread {
        id: node["id"].as_str()?.to_string(),
        path: node["path"].as_str()?.to_string(),
        from: node["startLine"]
            .as_u64()
            .filter(|from| line.is_some_and(|line| *from != line)),
        line,
        side: if node["diffSide"] == "LEFT" { "old" } else { "new" },
        resolved: node["isResolved"] == true,
        outdated: node["isOutdated"] == true,
        url: comments.first().and_then(|first| address(&first["url"])),
        said,
    })
}

/// And how many were left out.
pub fn threads(github: &Github, id: &str) -> Result<(Vec<Thread>, usize), String> {
    let (first, nodes) = pages(github, THREADS, id, "/node/reviewThreads", PAGES)?;
    let all = first["node"]["reviewThreads"]["totalCount"]
        .as_u64()
        .unwrap_or_default() as usize;
    let unread = all.saturating_sub(nodes.len());
    let mut threads: Vec<Thread> = nodes.iter().filter_map(thread).collect();
    threads.sort_by(|a, b| (a.resolved, &a.path, a.line).cmp(&(b.resolved, &b.path, b.line)));
    let unsent = threads.len().saturating_sub(MOST_THREADS);
    threads.truncate(MOST_THREADS);
    Ok((threads, unread + unsent))
}

fn remark(said: &Value, when: &str) -> Option<Remark> {
    let how = match said["state"].as_str() {
        Some("APPROVED") => "approved",
        Some("CHANGES_REQUESTED") => "changes",
        _ => "commented",
    };
    let comment = comment(said, when)?;
    (how != "commented" || !comment.text.is_empty()).then(|| Remark {
        comment,
        how,
        url: address(&said["url"]),
    })
}

pub struct Said {
    pub review: Option<String>,
    pub remarks: Vec<Remark>,
    pub unsent: usize,
}

pub fn said(github: &Github, id: &str) -> Result<Said, String> {
    let answer = github.graphql(SAID, json!({ "id": id }))?;
    let node = &answer["node"];
    let (mut remarks, mut unsent) = (Vec::new(), 0);
    for (list, when) in [
        ("verdicts", "submittedAt"),
        ("remarks", "submittedAt"),
        ("comments", "createdAt"),
    ] {
        let of = &node[list];
        let nodes = of["nodes"]
            .as_array()
            .ok_or("GitHub no longer has that pull request")?;
        remarks.extend(nodes.iter().filter_map(|said| remark(said, when)));
        let all = of["totalCount"].as_u64().unwrap_or_default() as usize;
        unsent += all.saturating_sub(nodes.len());
    }
    remarks.sort_by_key(|remark| remark.comment.when);
    let older = remarks.len().saturating_sub(MOST_SAID);
    remarks.drain(..older);
    Ok(Said {
        review: review(node),
        remarks,
        unsent: unsent + older,
    })
}
