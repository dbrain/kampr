//! docs/37 through a hub: two machines with a `gh` each, one of them let in to an organisation the
//! other is not.

use crate::mesh_files::Herd;
use crate::native::Client;
use crate::paste_mesh::connect;
use kampr_auth::Role;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;

mod branch;
mod checkouts;
mod logins;
mod watch;

/// Answers as GitHub did on 2026-12-30: a search says nothing of an organisation the token was not
/// let in to, and only REST's list names it.
const GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/calls"
case "$1 $2" in
  "auth status") cat "$here/status" ;;
  "auth token")
    [ -z "$GITHUB_TOKEN" ] || exit 1
    echo "secret-of-$6" ;;
  api*)
    [ -f "$here/down" ] && { echo "HTTP 401: Bad credentials" >&2; exit 1; }
    [ "$GH_TOKEN" = secret-of-dana ] || { echo "HTTP 401: Bad credentials" >&2; exit 1; }
    case "$*" in *notifications*)
      feed=$(cat "$here/feed" 2>/dev/null)
      case "$*" in *"If-None-Match: $feed") echo "gh: HTTP 304" >&2; exit 1 ;; esac
      printf 'HTTP/2.0 200 OK\r\nEtag: %s\r\n\r\n[]' "$feed"; exit ;;
    esac
    case "$*" in *user/orgs*) printf 'iflix\nWork\n'; exit ;; esac
    body=$(cat)
    printf '%s\n' "$body" >> "$here/bodies"
    case "$body" in
      *organizations*) cat "$here/orgs" ;;
      *) [ -f "$here/heavy" ] && { echo "invalid character '<' looking for beginning of value" >&2; exit 1; } ;;
    esac
    case "$body" in
      *organizations*) ;;
      *headRefName:*)
        sleep "$(cat "$here/slow" 2>/dev/null || echo 0)"
        cat "$here/branch" 2>/dev/null && exit
        echo "gh: Could not resolve to a Repository with the name 'Work/klaxon'." >&2; exit 1 ;;
      *'"after":"more"'*reviewThreads*|*reviewThreads*'"after":"more"'*) cat "$here/threads2" ;;
      *reviewThreads*) cat "$here/threads" ;;
      *'"after":"more"'*contexts*StatusContext*|*contexts*StatusContext*'"after":"more"'*) cat "$here/checks2" ;;
      *contexts*StatusContext*) cat "$here/checks" ;;
      *annotations*) cat "$here/notes" ;;
      *remarks*) cat "$here/said" ;;
      *user-review-requested:@me*) cat "$here/direct" 2>/dev/null || echo "$NONE" ;;
      *reviewed-by:@me*) cat "$here/touched" 2>/dev/null || echo "$NONE" ;;
      *"is:open author:@me"*) cat "$here/mine" 2>/dev/null || echo "$NONE" ;;
      *" review-requested:@me"*) cat "$here/team" 2>/dev/null || echo "$NONE" ;;
      *) echo "$NONE" ;;
    esac ;;
esac
"#;

pub(crate) struct Machine {
    pub(crate) dir: tempfile::TempDir,
}

impl Machine {
    fn new(orgs: &[&str]) -> Self {
        let machine = Self {
            dir: tempfile::Builder::new()
                .prefix("kp")
                .tempdir_in("/tmp")
                .expect("a directory"),
        };
        machine.put("gh", GH);
        std::fs::set_permissions(machine.at("gh"), std::fs::Permissions::from_mode(0o755)).expect("a mode");
        let login = |source: &str| json!({ "state": "success", "host": "github.com", "login": "dana", "tokenSource": source });
        machine.put(
            "status",
            &json!({ "hosts": { "github.com": [login("/home/dana/.config/gh/hosts.yml")] } }).to_string(),
        );
        let nodes: Vec<Value> = orgs.iter().map(|org| json!({ "login": org })).collect();
        machine.put(
            "orgs",
            &json!({ "data": { "viewer": { "organizations": { "nodes": nodes } } } }).to_string(),
        );
        machine
    }

    pub(crate) fn at(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }

    pub(crate) fn put(&self, name: &str, text: &str) {
        std::fs::write(self.at(name), text).expect("a file");
    }

    pub(crate) fn finds(&self, search: &str, count: usize, pulls: &[Value]) {
        let said = json!({ "data": { "search": { "issueCount": count, "nodes": pulls } } });
        self.put(search, &said.to_string());
    }

    fn env(&self) -> Vec<(String, String)> {
        let path = std::env::var("PATH").expect("a PATH");
        let none = json!({ "data": { "search": { "issueCount": 0, "nodes": [] } } });
        [
            ("PATH", format!("{}:{path}", self.dir.path().display())),
            ("HOME", self.dir.path().display().to_string()),
            ("GITHUB_TOKEN", "the-environments-own".into()),
            ("NONE", none.to_string()),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .into()
    }

    fn searches(&self) -> usize {
        let calls = std::fs::read_to_string(self.at("calls")).unwrap_or_default();
        calls.lines().filter(|call| call.contains("graphql")).count()
    }
}

pub(crate) fn date(days_ago: i64) -> String {
    use time::format_description::well_known::Rfc3339;
    let at = time::OffsetDateTime::now_utc() - time::Duration::days(days_ago);
    at.format(&Rfc3339).expect("a date")
}

/// GitHub answers a review in a list of its own.
fn given(events: &Value, reviews: bool) -> Vec<Value> {
    let events = events.as_array().expect("events").iter();
    events
        .filter(|e| (e["__typename"] == "PullRequestReview") == reviews)
        .cloned()
        .collect()
}

pub(crate) fn pull(number: u64, author: &str, events: Value) -> Value {
    json!({
        "number": number, "title": "A\u{1b} change", "url": format!("https://github.com/Work/klaxon/pull/{number}"),
        "state": "OPEN", "isDraft": false, "updatedAt": date(1), "reviewDecision": "REVIEW_REQUIRED",
        "author": { "__typename": "User", "login": author }, "repository": { "nameWithOwner": "Work/klaxon" },
        "reviewRequests": { "nodes": [{ "requestedReviewer": { "login": "dana" } }, { "requestedReviewer": {} }, { "requestedReviewer": { "login": "kim" } }] },
        "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] },
        "reviews": { "nodes": given(&events, true) },
        "timelineItems": { "nodes": given(&events, false) },
    })
}

pub(crate) fn by(login: &str) -> Value {
    json!({ "__typename": "User", "login": login })
}

pub(crate) struct Desk {
    pub(crate) herd: Herd,
    pub(crate) hub: Machine,
    pub(crate) peer: Machine,
    pub(crate) client: Client,
    _keepers: kampr_testkit::Keepers,
}

impl Desk {
    pub(crate) async fn start() -> Self {
        Self::start_over(|out| out).await
    }

    /// `link` wraps the hub's writing half, which is what a test cuts.
    async fn start_over<O: kampr_mesh::Outgoing>(
        link: impl FnOnce(kampr_mesh::transport::Sender) -> O,
    ) -> Self {
        let (hub, peer) = (Machine::new(&["iflix"]), Machine::new(&["iflix", "Work"]));
        let (at_hub, at_peer) = (hub.env(), peer.env());
        let (socket, native) = (peer.at("hooks.sock"), peer.at("native"));
        let keepers = kampr_testkit::Keepers::under(native.clone());
        let herd = Herd::start_both(
            Role::Full,
            |config| config.git.env = Some(at_hub),
            |config| {
                config.git.env = Some(at_peer);
                config.hooks.socket = socket.display().to_string();
                config.native.keeper = kampr_testkit::keeper().display().to_string();
                config.native.launch = "detached".into();
                config.native.root = native.display().to_string();
            },
            link,
        )
        .await;
        let mut client = connect(&herd, Role::Full).await;
        let id = herd.peer_id();
        client
            .until("the peer's ops", |c| {
                let node = c.nodes.get(&id)?;
                let ops = node["ops"].as_array()?;
                ops.iter().any(|op| op == "prs.read").then_some(())
            })
            .await;
        Self {
            herd,
            hub,
            peer,
            client,
            _keepers: keepers,
        }
    }

    pub(crate) async fn op(&mut self, op: &str, more: Value) -> Value {
        let mut sent = more;
        sent["op"] = json!(op);
        sent["node"] = json!(self.herd.c.h.node.node_id());
        self.client.manage(sent).await
    }

    /// The one login each machine has.
    fn id(&self) -> &'static str {
        "github.com/dana#file"
    }

    pub(crate) async fn list(&mut self, mode: Option<&str>) -> Value {
        let ack = self.op("prs.list", json!({ "mode": mode })).await;
        assert_eq!(ack["ok"], true, "{ack}");
        ack["pulls"].clone()
    }
}

fn rows(pulls: &Value) -> Vec<(u64, &str, &str, bool)> {
    let rows = pulls["prs"].as_array().expect("rows").iter();
    rows.map(|r| {
        let word = |of: &str| r[of].as_str().unwrap_or_default();
        (
            r["number"].as_u64().unwrap_or_default(),
            word("group"),
            word("why"),
            r["loud"] == true,
        )
    })
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_lists_what_the_machine_that_was_let_in_can_see() {
    let mut desk = Desk::start().await;
    desk.peer.finds("direct", 1, &[pull(1, "sam", json!([]))]);
    desk.peer.finds(
        "mine",
        2,
        &[
            pull(
                2,
                "dana",
                json!([
                    { "__typename": "IssueComment", "createdAt": date(1), "author": by("sam") },
                ]),
            ),
            // Answered in the comment's own thread, which only the list of reviews has.
            pull(
                5,
                "dana",
                json!([
                    { "__typename": "IssueComment", "createdAt": date(3), "author": by("sam") },
                    { "__typename": "PullRequestReview", "reviewState": "COMMENTED", "submittedAt": date(2), "author": by("dana") },
                ]),
            ),
        ],
    );
    desk.peer.finds("touched", 1, &[pull(3, "sam", json!([
        { "__typename": "PullRequestReview", "reviewState": "DISMISSED", "submittedAt": date(3), "author": by("dana") },
        { "__typename": "PullRequestCommit", "commit": { "committedDate": date(2), "author": { "user": null } } },
        { "__typename": "ReviewDismissedEvent", "createdAt": date(2), "actor": by("sam"), "review": { "author": { "login": "dana" } } },
    ]))]);
    desk.peer.finds(
        "team",
        170,
        &[pull(1, "sam", json!([])), pull(4, "sam", json!([]))],
    );

    let pulls = desk.list(None).await;
    assert_eq!(
        rows(&pulls),
        [
            (1, "needs", "asked", true),
            (3, "needs", "dismissed", true),
            (2, "mine", "replied", true),
            (5, "mine", "waiting", false),
            (4, "team", "team", false)
        ],
        "{pulls}"
    );
    let first = &pulls["prs"][0];
    assert_eq!(
        (&first["others"], &first["checks"], &first["title"]),
        (&json!(1), &json!("fail"), &json!("A change"))
    );
    assert_eq!(pulls["more"], json!({ "team": 168 }), "{pulls}");
    let account = json!([{ "host": "github.com", "login": "dana", "node": desk.herd.peer_id() }]);
    assert_eq!(pulls["accounts"], account, "{pulls}");
    assert!(!pulls.to_string().contains("secret"), "{pulls}");
    assert_eq!(desk.hub.searches(), 1, "only asked who it is");

    let asked = desk.peer.searches();
    desk.list(None).await;
    assert_eq!(desk.peer.searches(), asked, "an answer this new is given again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setting_and_a_look_are_the_hubs_and_hold_for_every_device() {
    let mut desk = Desk::start().await;
    desk.peer.finds("direct", 1, &[pull(1, "sam", json!([]))]);
    desk.peer.finds("touched", 1, &[pull(3, "sam", json!([
        { "__typename": "PullRequestReview", "reviewState": "APPROVED", "submittedAt": date(3), "author": by("dana") },
        { "__typename": "MergedEvent", "createdAt": date(2), "actor": by("sam") },
    ]))]);
    assert_eq!(
        rows(&desk.list(None).await),
        [(1, "needs", "asked", true), (3, "changed", "merged", false)]
    );

    let url = "https://github.com/Work/klaxon/pull/3";
    assert_eq!(desk.op("prs.seen", json!({ "args": [url] })).await["ok"], true);
    assert_eq!(
        desk.op("prs.notify", json!({ "name": "Work", "mode": "list" }))
            .await["ok"],
        true
    );
    let mut reader = connect(&desk.herd, Role::Readonly).await;
    let hub = desk.herd.c.h.node.node_id().to_string();
    let said = reader.manage(json!({ "op": "prs.list", "node": hub })).await;
    assert_eq!(rows(&said["pulls"]), [(1, "needs", "asked", false)], "{said}");
    assert_eq!(said["pulls"]["notify"], json!({ "work": "list" }), "{said}");

    for (op, more) in [
        ("prs.seen", json!({ "args": [url] })),
        ("prs.notify", json!({ "name": "Work" })),
    ] {
        let mut sent = more;
        sent["op"] = json!(op);
        sent["node"] = json!(hub);
        let ack = reader.manage(sent).await;
        assert_eq!(
            (&ack["ok"], &ack["code"]),
            (&json!(false), &json!("not_writer")),
            "{ack}"
        );
    }
    for bad in [
        json!({ "name": "Work", "mode": "loud" }),
        json!({ "name": "a/b/c", "mode": "list" }),
    ] {
        assert_eq!(desk.op("prs.notify", bad).await["code"], "bad_request");
    }
    assert_eq!(
        desk.op("prs.notify", json!({ "name": "work/klaxon", "mode": "muted" }))
            .await["ok"],
        true
    );
    assert_eq!(rows(&desk.list(None).await), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_stops_reading_is_replaced_and_what_nobody_can_read_is_said() {
    let mut desk = Desk::start().await;
    desk.hub.finds("direct", 1, &[pull(7, "sam", json!([]))]);
    // Every question refused, and then only the searches.
    for fault in ["down", "heavy"] {
        assert_eq!(rows(&desk.list(Some("fresh")).await), [], "{fault}");
        desk.peer.put(fault, "");
        // Past the moment two who refresh together share.
        tokio::time::sleep(std::time::Duration::from_millis(5100)).await;
        let pulls = desk.list(Some("fresh")).await;
        assert_eq!(rows(&pulls), [(7, "needs", "asked", true)], "{fault}: {pulls}");
        let account = &pulls["accounts"][0];
        assert_eq!(account["node"], desk.herd.c.h.node.node_id(), "{fault}: {pulls}");
        assert_eq!(account["blocked"], json!(["work"]), "{fault}: {pulls}");
        std::fs::remove_file(desk.peer.at(fault)).expect("a mark");
        tokio::time::sleep(std::time::Duration::from_millis(5100)).await;
    }
}
