//! A pull request as GitHub tells it: who did what to it, in order. What that means to whoever asked
//! is the hub's to say ([`super::rules`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Search {
    Mine,
    Direct,
    Touched,
    Team,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Act {
    Pushed,
    Commented,
    Approved,
    Changes,
    Reviewed,
    /// A review that stands dismissed, where it was given.
    Dismissed,
    /// The dismissing of `of`'s review.
    Undid,
    /// `of` asked by name.
    Asked,
    Merged,
    Closed,
    Reopened,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub who: String,
    #[serde(default)]
    pub bot: bool,
    pub act: Act,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pull {
    pub url: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    #[serde(default)]
    pub bot: bool,
    pub state: String,
    pub updated: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The repository its branch is in: a fork, or `repo` itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The commit it is at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<bool>,
    /// Asked by name, whoever is reading.
    #[serde(default)]
    pub asked: Vec<String>,
    #[serde(default)]
    pub events: Vec<Event>,
    pub found: Vec<Search>,
}

pub fn unix(at: &Value) -> Option<i64> {
    let at = OffsetDateTime::parse(at.as_str()?, &Rfc3339).ok()?;
    Some(at.unix_timestamp())
}

/// GraphQL leaves the `[bot]` off a bot's login, and says so in its type instead.
fn account(of: &Value) -> Option<(String, bool)> {
    let login = of["login"].as_str()?;
    let bot = of["__typename"] == "Bot" || login.ends_with("[bot]");
    Some((login.to_string(), bot))
}

/// Whoever wrote it, GitHub's ghost standing in for an account that is gone.
pub fn who(of: &Value) -> (String, bool) {
    account(of).unwrap_or_else(|| ("ghost".into(), false))
}

/// `open`, `draft`, `merged` or `closed`.
pub fn state(node: &Value) -> Option<&'static str> {
    Some(match (node["state"].as_str()?, node["isDraft"] == true) {
        ("OPEN", true) => "draft",
        ("OPEN", false) => "open",
        ("MERGED", _) => "merged",
        _ => "closed",
    })
}

pub fn review(node: &Value) -> Option<String> {
    let word = match node["reviewDecision"].as_str()? {
        "APPROVED" => "approved",
        "CHANGES_REQUESTED" => "changes",
        "REVIEW_REQUIRED" => "required",
        _ => return None,
    };
    Some(word.into())
}

/// Of the checks on its last commit, together.
pub fn checks(node: &Value) -> Option<String> {
    let rollup = &node["commits"]["nodes"][0]["commit"]["statusCheckRollup"];
    let word = match rollup["state"].as_str()? {
        "SUCCESS" => "pass",
        "FAILURE" | "ERROR" => "fail",
        "PENDING" | "EXPECTED" => "pending",
        _ => return None,
    };
    Some(word.into())
}

pub fn title(node: &Value) -> Option<String> {
    let title = node["title"].as_str()?.chars();
    Some(title.filter(|c| !c.is_control()).collect())
}

fn event(item: &Value, author: &str) -> Option<Event> {
    let mut of: Option<&str> = None;
    let (by, at, act) = match item["__typename"].as_str()? {
        "PullRequestCommit" => {
            let commit = &item["commit"];
            let who = commit["author"]["user"]["login"].as_str().unwrap_or(author);
            return Some(Event {
                who: who.to_string(),
                bot: who.ends_with("[bot]"),
                act: Act::Pushed,
                of: None,
                at: unix(&commit["committedDate"])?,
            });
        }
        "PullRequestReview" => {
            let act = match item["reviewState"].as_str()? {
                "APPROVED" => Act::Approved,
                "CHANGES_REQUESTED" => Act::Changes,
                "DISMISSED" => Act::Dismissed,
                "COMMENTED" => Act::Reviewed,
                // One still being written, which only its author is shown.
                _ => return None,
            };
            (&item["author"], &item["submittedAt"], act)
        }
        "IssueComment" => (&item["author"], &item["createdAt"], Act::Commented),
        "ReviewDismissedEvent" => {
            of = item["review"]["author"]["login"].as_str();
            (&item["actor"], &item["createdAt"], Act::Undid)
        }
        "ReviewRequestedEvent" => {
            of = Some(item["requestedReviewer"]["login"].as_str()?);
            (&item["actor"], &item["createdAt"], Act::Asked)
        }
        "HeadRefForcePushedEvent" => (&item["actor"], &item["createdAt"], Act::Pushed),
        "MergedEvent" => (&item["actor"], &item["createdAt"], Act::Merged),
        "ClosedEvent" => (&item["actor"], &item["createdAt"], Act::Closed),
        "ReopenedEvent" => (&item["actor"], &item["createdAt"], Act::Reopened),
        _ => return None,
    };
    let (who, bot) = who(by);
    Some(Event {
        who,
        bot,
        act,
        of: of.map(str::to_string),
        at: unix(at)?,
    })
}

/// Reviews put among the rest where they were given. The timeline's order stands over its dates, since
/// a commit's can be older than what came before it.
fn interleaved(mut timeline: Vec<Event>, reviews: Vec<Event>) -> Vec<Event> {
    let mut latest = i64::MIN;
    for event in &mut timeline {
        latest = latest.max(event.at);
        event.at = latest;
    }
    for review in reviews {
        let at = timeline.partition_point(|event| event.at <= review.at);
        timeline.insert(at, review);
    }
    timeline
}

pub fn pull(node: &Value, found: Search) -> Option<Pull> {
    let url = node["url"].as_str().filter(|url| url.starts_with("https://"))?;
    let (author, bot) = who(&node["author"]);
    let updated = unix(&node["updatedAt"])?;
    let state = state(node)?;
    let told = |list: &str| {
        let items = node[list]["nodes"].as_array().into_iter().flatten();
        items.filter_map(|item| event(item, &author)).collect::<Vec<_>>()
    };
    let mut events = interleaved(told("timelineItems"), told("reviews"));
    if state == "merged" {
        // GitHub follows every merge with a close.
        events.retain(|event| event.act != Act::Closed);
    }
    // A commit is dated when it was made, which can be long before it was pushed.
    if let Some(last) = events.last_mut().filter(|e| e.act == Act::Pushed) {
        last.at = last.at.max(updated);
    }
    let asked = node["reviewRequests"]["nodes"].as_array().into_iter().flatten();
    Some(Pull {
        url: url.to_string(),
        repo: node["repository"]["nameWithOwner"].as_str()?.to_string(),
        number: node["number"].as_u64()?,
        title: title(node)?,
        author,
        bot,
        state: state.into(),
        updated,
        review: review(node),
        checks: checks(node),
        branch: node["headRefName"].as_str().map(str::to_string),
        from: node["headRepository"]["nameWithOwner"]
            .as_str()
            .map(str::to_string),
        head: node["headRefOid"].as_str().map(str::to_string),
        fork: node["isCrossRepository"].as_bool(),
        asked: asked
            .filter_map(|r| r["requestedReviewer"]["login"].as_str())
            .map(str::to_string)
            .collect(),
        events,
        found: vec![found],
    })
}

/// The same pull request found by two searches is one, with what the fuller of them knew.
pub fn gathered(pulls: impl IntoIterator<Item = Pull>) -> Vec<Pull> {
    let mut all: Vec<Pull> = Vec::new();
    for pull in pulls {
        let Some(held) = all.iter_mut().find(|held| held.url == pull.url) else {
            all.push(pull);
            continue;
        };
        let mut found = held.found.clone();
        found.extend(pull.found.iter().filter(|f| !held.found.contains(f)));
        if pull.events.len() > held.events.len() {
            *held = pull;
        }
        held.found = found;
    }
    all
}
