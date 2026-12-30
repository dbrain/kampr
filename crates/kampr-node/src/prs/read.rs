//! What this machine's own logins can see (docs/37 §2).

use super::choose::Token;
use super::facts::{Pull, Search, gathered, pull};
use crate::git::{Github, Login, Tools};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::thread;
use time::{Duration, OffsetDateTime};

const RECENT: Duration = Duration::days(14);
const PAGE: usize = 30;
const TEAM_PAGE: usize = 50;

const ORGS: &str = "{viewer{organizations(first:100){nodes{login}}}}";

const TOLD: &str = "number title url state isDraft updatedAt headRefName headRefOid isCrossRepository headRepository{nameWithOwner} \
author{__typename login} repository{nameWithOwner} \
reviewRequests(first:30){nodes{requestedReviewer{...on User{login}}}}";

/// What costs GitHub the most: fifty with these run into its ten seconds.
const STANDING: &str = "reviewDecision commits(last:1){nodes{commit{statusCheckRollup{state}}}}";

/// Reviews are asked for by themselves: the timeline leaves out one that only answers in threads.
const EVENTS: &str = "reviews(last:20){nodes{__typename submittedAt reviewState:state author{__typename login}}} \
timelineItems(last:40,itemTypes:[PULL_REQUEST_COMMIT,ISSUE_COMMENT,\
REVIEW_DISMISSED_EVENT,REVIEW_REQUESTED_EVENT,HEAD_REF_FORCE_PUSHED_EVENT,\
MERGED_EVENT,CLOSED_EVENT,REOPENED_EVENT]){nodes{__typename \
...on PullRequestCommit{commit{committedDate author{user{login}}}} \
...on IssueComment{createdAt author{__typename login}} \
...on ReviewDismissedEvent{createdAt actor{__typename login} review{author{login}}} \
...on ReviewRequestedEvent{createdAt actor{__typename login} requestedReviewer{...on User{login}}} \
...on HeadRefForcePushedEvent{createdAt actor{__typename login}} \
...on MergedEvent{createdAt actor{__typename login}} \
...on ClosedEvent{createdAt actor{__typename login}} \
...on ReopenedEvent{createdAt actor{__typename login}}}}";

/// What one login found.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Read {
    pub id: String,
    /// How many ask one of its teams and not it, whether or not they are in `prs`.
    pub team: usize,
    pub prs: Vec<Pull>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
}

impl Read {
    pub fn failed(&self) -> bool {
        self.trouble.is_some() && self.prs.is_empty()
    }
}

/// Blocking, for as long as GitHub takes.
pub fn logins(tools: &Tools) -> Result<Vec<Token>, String> {
    let held = tools.github_logins()?;
    Ok(thread::scope(|scope| {
        let asked: Vec<_> = held
            .iter()
            .map(|login| scope.spawn(|| token(tools, login)))
            .collect();
        asked.into_iter().filter_map(|asked| asked.join().ok()).collect()
    }))
}

/// GraphQL leaves out an organisation the token was not let in to, and REST does not.
fn token(tools: &Tools, login: &Login) -> Token {
    let mut token = Token {
        id: login.id(),
        host: login.host.clone(),
        login: login.login.clone(),
        trouble: login.trouble.clone(),
        ..Token::default()
    };
    if token.trouble.is_some() {
        return token;
    }
    let said = tools.github(login).and_then(|github| {
        let readable = github.graphql(ORGS, json!({}))?;
        // A token that may not list them still reads what it can.
        let all = github
            .lines("user/orgs?per_page=100", ".[].login")
            .unwrap_or_default();
        Ok((readable, all))
    });
    match said {
        Ok((readable, all)) => {
            let nodes = readable["viewer"]["organizations"]["nodes"].as_array();
            let named = nodes.into_iter().flatten().filter_map(|n| n["login"].as_str());
            token.orgs = named.map(str::to_lowercase).collect();
            token.blocked = all.iter().map(|org| org.to_lowercase()).collect();
            token.blocked.retain(|org| !token.orgs.contains(org));
        }
        Err(why) => token.trouble = Some(why),
    }
    token
}

/// Blocking. Logins this machine no longer has are answered with their trouble.
pub fn read(tools: &Tools, ids: &[String]) -> Result<Vec<Read>, String> {
    let held = tools.github_logins()?;
    Ok(thread::scope(|scope| {
        let asked: Vec<_> = ids
            .iter()
            .map(|id| {
                let login = held.iter().find(|login| login.id() == *id);
                scope.spawn(move || {
                    let read = match login {
                        Some(login) => tools.github(login).map(|github| searched(&github)),
                        None => Err("gh is no longer logged in".to_string()),
                    };
                    let read = read.unwrap_or_else(|why| Read {
                        trouble: Some(why),
                        ..Read::default()
                    });
                    Read {
                        id: id.clone(),
                        ..read
                    }
                })
            })
            .collect();
        asked.into_iter().filter_map(|asked| asked.join().ok()).collect()
    }))
}

/// How a login's notifications stand. No `etag` is a feed that has not moved, or one that could not
/// be read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct News {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
}

/// Blocking. Each of `asked` is the etag last given, or a dash, and then the login's id.
pub fn news(tools: &Tools, asked: &[String]) -> Result<Vec<News>, String> {
    let held = tools.github_logins()?;
    Ok(thread::scope(|scope| {
        let each = asked.iter().filter_map(|asked| asked.split_once(' '));
        let each: Vec<_> = each
            .map(|(etag, id)| {
                let login = held.iter().find(|login| login.id() == id);
                scope.spawn(move || News {
                    id: id.to_string(),
                    etag: login
                        .and_then(|login| tools.github(login).ok())
                        .and_then(|github| github.feed(Some(etag).filter(|etag| *etag != "-")).ok())
                        .flatten(),
                })
            })
            .collect();
        each.into_iter().filter_map(|asked| asked.join().ok()).collect()
    }))
}

struct Found {
    count: usize,
    pulls: Vec<Pull>,
}

fn search(github: &Github, wanted: &str, found: Search) -> Result<Found, String> {
    let (page, told) = match found {
        Search::Team => (TEAM_PAGE, TOLD.to_string()),
        _ => (PAGE, format!("{TOLD} {STANDING} {EVENTS}")),
    };
    let query = format!(
        "query($q:String!,$n:Int!){{search(type:ISSUE,first:$n,query:$q){{issueCount nodes{{...on PullRequest{{{told}}}}}}}}}"
    );
    let q = format!("is:pr archived:false sort:updated-desc {wanted}");
    let said = github.graphql(&query, json!({ "q": q, "n": page }))?;
    let said = &said["search"];
    let nodes = said["nodes"].as_array().ok_or("GitHub could not search")?;
    Ok(Found {
        count: said["issueCount"].as_u64().unwrap_or_default() as usize,
        pulls: nodes
            .iter()
            .filter_map(|node: &Value| pull(node, found))
            .collect(),
    })
}

fn searched(github: &Github) -> Read {
    let day = (OffsetDateTime::now_utc() - RECENT).date();
    let (year, month, day) = (day.year(), u8::from(day.month()), day.day());
    let touched = format!("-author:@me updated:>={year}-{month:02}-{day:02}");
    let wanted = [
        ("is:open author:@me".to_string(), Search::Mine),
        (
            "is:open draft:false user-review-requested:@me".to_string(),
            Search::Direct,
        ),
        (format!("{touched} commenter:@me"), Search::Touched),
        (format!("{touched} reviewed-by:@me"), Search::Touched),
        (
            "is:open draft:false review-requested:@me".to_string(),
            Search::Team,
        ),
    ];
    // One request each: together they are more than GitHub will answer for a large organisation.
    let all: Vec<Result<Found, String>> = thread::scope(|scope| {
        let asked: Vec<_> = wanted
            .iter()
            .map(|(q, found)| scope.spawn(move || search(github, q, *found)))
            .collect();
        asked
            .into_iter()
            .map(|a| a.join().unwrap_or_else(|_| Err("a search broke off".into())))
            .collect()
    });
    let count = |at: usize| all[at].as_ref().map_or(0, |found: &Found| found.count);
    let team = count(4).saturating_sub(count(1));
    let trouble = all.iter().find_map(|found| found.as_ref().err().cloned());
    Read {
        team,
        trouble,
        prs: gathered(all.into_iter().flatten().flat_map(|found| found.pulls)),
        ..Read::default()
    }
}
