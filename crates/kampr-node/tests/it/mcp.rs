//! `kampr mcp` over MCP itself, as an agent device on a hub, running things on the peer behind it
//! (docs/28 phase 1). No herdr anywhere: every session is a fleet run on the peer.

use crate::limits::Harness;
use crate::paste_mesh::Fixture;
use kampr_auth::Role;
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use serde_json::{Value, json};
use std::sync::Arc;

struct Agent {
    mcp: RunningService<rmcp::RoleClient, ()>,
    peer: String,
    f: Fixture,
}

impl Agent {
    async fn start() -> Self {
        let f = Fixture::start().await;
        let session = kampr_client::Session {
            origin: f.herd.c.h.origin.clone(),
            token: f.herd.c.h.token_for(Role::Agent).await,
            via: kampr_client::Via::Profile { name: "agent".into() },
        };
        let link = kampr_mcp::Link::open(session, "attachment".into(), Some("~/dev/kampr".into()))
            .await
            .expect("a link to the hub");
        let (server, client) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let served = kampr_mcp::Kampr::new(Arc::new(link)).serve(server).await?;
            served.waiting().await?;
            anyhow::Ok(())
        });
        let mcp = ().serve(client).await.expect("an MCP client");
        Self {
            mcp,
            peer: f.herd.peer_id().to_string(),
            f,
        }
    }

    async fn call(&self, tool: &'static str, args: Value) -> (String, bool) {
        call(&self.mcp, tool, args).await
    }

    async fn ok(&self, tool: &'static str, args: Value) -> String {
        let (text, failed) = self.call(tool, args).await;
        assert!(!failed, "{tool} failed: {text}");
        text
    }

    async fn run(&self, command: &str) -> (String, String) {
        let said = self
            .ok(
                "kampr_run",
                json!({ "node": self.peer, "command": command, "wait_secs": 20 }),
            )
            .await;
        let id = said
            .lines()
            .find_map(|l| l.strip_prefix("session "))
            .unwrap_or_else(|| panic!("no session in {said}"))
            .to_string();
        (id, said)
    }
}

async fn call(mcp: &RunningService<rmcp::RoleClient, ()>, tool: &'static str, args: Value) -> (String, bool) {
    let mut params = CallToolRequestParams::new(tool);
    if let Value::Object(args) = args {
        params = params.with_arguments(args);
    }
    let result = mcp.call_tool(params).await.expect("a tool result");
    let text = result
        .content
        .iter()
        .filter_map(|c| c.as_text())
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (text, result.is_error == Some(true))
}

/// docs/28 phase 2: a tool call the grant's mode sends to the operator waits for their answer.
async fn answered_by_the_operator(decision: &str) -> (String, bool) {
    let mut a = Agent::start().await;
    crate::approvals::mode(&a.f, "ask_each").await;
    let args = json!({ "node": a.peer, "command": "echo allowed", "wait_secs": 20 });
    let (mcp, f) = (&a.mcp, &mut a.f);
    let answer = async {
        let asked = f
            .client
            .until("an approval", |c| {
                let newest = c.others.iter().rev().find(|v| v["t"] == "approvals")?;
                newest["items"].get(0).cloned()
            })
            .await;
        assert_eq!(asked["session"], "~/dev/kampr", "{asked}");
        let id = asked["id"].as_str().expect("an id");
        f.client
            .send(json!({ "t": "approve", "id": id, "decision": decision }))
            .await;
    };
    tokio::join!(call(mcp, "kampr_run", args), answer).0
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_the_operator_must_allow_waits_for_them_and_then_runs() {
    let (said, failed) = answered_by_the_operator("allow").await;
    assert!(!failed, "{said}");
    assert!(said.contains("state: exited 0"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_the_operator_refuses_tells_the_agent_so() {
    let (said, failed) = answered_by_the_operator("deny").await;
    assert!(failed && said.contains("the operator said no"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_runs_answers_waits_on_and_greps_a_job_on_a_peer_through_the_hub() {
    let a = Agent::start().await;
    let nodes = a.ok("kampr_nodes", json!({})).await;
    assert_eq!(nodes.lines().count(), 2, "{nodes}");

    let (id, said) = a
        .run("echo started; printf 'name? '; read n; echo \"hello $n\"; exit 3")
        .await;
    assert!(said.contains("waiting for an answer at \"name?\""), "{said}");
    assert!(said.contains("started"), "{said}");

    a.ok("kampr_send", json!({ "session": id, "text": "bob" })).await;
    let ended = a
        .ok("kampr_wait", json!({ "session": id, "wait_secs": 20 }))
        .await;
    assert!(ended.contains("state: exited 3"), "{ended}");
    assert!(ended.contains("hello bob"), "{ended}");

    let output = a.ok("kampr_output", json!({ "session": id, "lines": 2 })).await;
    assert!(output.contains("hello bob"), "{output}");
    let (_, lines) = output.split_once("--- last 2 lines ---").expect("lines");
    assert_eq!(lines.trim(), "name? bob\nhello bob", "{output}");

    let found = a.ok("kampr_grep", json!({ "pattern": "hello bob" })).await;
    assert!(found.contains(&id) && found.contains("hello bob"), "{found}");

    let listed = a.ok("kampr_ls", json!({})).await;
    assert!(listed.contains(&id) && listed.contains("exited 3"), "{listed}");

    a.ok("kampr_stop", json!({ "session": id })).await;
    let listed = a.ok("kampr_ls", json!({})).await;
    assert_eq!(listed, "this agent has no sessions");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_prompt_is_handed_to_the_operator_and_never_typed_into() {
    let a = Agent::start().await;
    let (id, said) = a
        .run("stty -echo; printf 'Password: '; read p; echo; echo got:$p")
        .await;
    assert!(said.contains("Only a person may type it"), "{said}");
    let (refused, failed) = a
        .call("kampr_send", json!({ "session": id, "text": "hunter2" }))
        .await;
    assert!(failed, "{refused}");
    assert!(refused.contains("only a person may type"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_allowed_agent_is_enrolled_as_an_agent_device_and_remembered() {
    let h = Harness::start(|_| {}).await;
    let operator = kampr_client::Session {
        origin: h.origin.clone(),
        token: h.token(Role::Full).await,
        via: kampr_client::Via::Profile { name: "hub".into() },
    };
    let config = tempfile::tempdir().unwrap();
    let grant = kampr_mcp::enrol(config.path(), &operator, "Claude on dev", "ask_each")
        .await
        .expect("enrolled");
    let device = h
        .node
        .auth
        .authenticate(&grant.token, "test")
        .await
        .expect("a device");
    assert_eq!(
        (device.role, device.name.as_str()),
        (Role::Agent, "Claude on dev")
    );
    let policy = h.node.auth.store().grant_policy(&device.id).await.unwrap();
    assert_eq!(
        policy.mode,
        kampr_auth::grants::Mode::AskEach,
        "the mode the operator chose"
    );
    let saved = kampr_client::ClientConfig::load(config.path()).unwrap().agent;
    assert_eq!(saved.map(|a| a.token), Some(grant.token));
}

/// More than the 30 rows the screen holds: the rest comes from the session's scrollback.
#[tokio::test(flavor = "multi_thread")]
async fn output_reaches_past_the_screen_into_scrollback() {
    let a = Agent::start().await;
    let (id, _) = a.run("seq 1 200").await;
    let output = a.ok("kampr_output", json!({ "session": id, "lines": 150 })).await;
    let (_, lines) = output
        .split_once("--- last 150 lines ---")
        .unwrap_or_else(|| panic!("{output}"));
    let want: Vec<String> = (51..=200).map(|n| n.to_string()).collect();
    assert_eq!(lines.trim().lines().collect::<Vec<_>>(), want, "{output}");
}
