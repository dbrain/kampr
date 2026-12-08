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
use std::time::Duration;

struct Agent {
    mcp: RunningService<rmcp::RoleClient, ()>,
    peer: String,
    f: Fixture,
}

impl Agent {
    async fn start() -> Self {
        let f = Fixture::start().await;
        let link = open(agent_session(&f).await).await.expect("a link to the hub");
        Self::serving(f, kampr_mcp::Kampr::new(link)).await
    }

    async fn serving(f: Fixture, kampr: kampr_mcp::Kampr) -> Self {
        let (server, client) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let served = kampr.serve(server).await?;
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

async fn agent_session(f: &Fixture) -> kampr_client::Session {
    kampr_client::Session {
        origin: f.herd.c.h.origin.clone(),
        token: f.herd.c.h.token_for(Role::Agent).await,
        via: kampr_client::Via::Profile { name: "agent".into() },
    }
}

async fn open(session: kampr_client::Session) -> Result<Arc<kampr_mcp::Link>, String> {
    kampr_mcp::Link::open(session, "attachment".into(), Some("~/dev/kampr".into()))
        .await
        .map(Arc::new)
        .map_err(|e| format!("{e:#}"))
}

/// The grant is asked as `kampr mcp` starts, before any call, and an ask that came to nothing
/// (the card let go, the node restarting) is asked again by the next call rather than kept as
/// that agent's answer for as long as it runs.
#[tokio::test]
async fn a_grant_that_came_to_nothing_is_asked_again_by_the_next_call() {
    let f = Fixture::start().await;
    let session = agent_session(&f).await;
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = asked.clone();
    let kampr = kampr_mcp::Kampr::asking("Claude on dev wants to reach your herd", move |_| {
        let first = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
        let session = session.clone();
        async move {
            match first {
                true => Err("nobody could be asked".to_string()),
                false => open(session).await,
            }
        }
    });
    let agent = Agent::serving(f, kampr).await;

    // The first call may join the ask that fails or start the next one itself; the second never
    // sees the failure.
    agent.call("kampr_nodes", json!({})).await;
    agent.ok("kampr_nodes", json!({})).await;
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// The agent's own terminal asks too (docs/28): a call made while the grant is still pending comes
/// back as a form for the client to show, and the answer it brings back is the grant.
#[tokio::test]
async fn a_pending_grant_is_asked_in_the_agents_own_terminal_and_answered_there() {
    let f = Fixture::start().await;
    let session = agent_session(&f).await;
    let chosen = Arc::new(std::sync::Mutex::new(None::<String>));
    let seen = chosen.clone();
    let kampr = kampr_mcp::Kampr::asking("Claude on dev wants to reach your herd", move |answers| {
        let session = session.clone();
        let seen = seen.clone();
        async move {
            let mut answered = answers.subscribe();
            let mode = answered
                .wait_for(Option::is_some)
                .await
                .map_err(|e| e.to_string())?
                .clone()
                .unwrap_or_default();
            *seen.lock().unwrap() = Some(mode);
            open(session).await
        }
    });
    let (server, client) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move {
        kampr.serve(server).await?.waiting().await?;
        anyhow::Ok(())
    });
    let shows_forms = rmcp::model::ClientConfig::new(
        rmcp::model::ClientCapabilities::builder()
            .enable_elicitation()
            .build(),
        rmcp::model::Implementation::new("terminal", "0"),
    );
    let mcp = tokio::time::timeout(
        Duration::from_secs(20),
        rmcp::service::ClientServiceExt::serve_with_lifecycle(
            shows_forms,
            client,
            rmcp::service::ClientLifecycleMode::Discover {
                preferred_versions: vec![rmcp::model::ProtocolVersion::V_2026_07_28],
            },
        ),
    )
    .await
    .expect("connected in time")
    .expect("an MCP client");

    let asked = tokio::time::timeout(
        Duration::from_secs(20),
        mcp.call_tool_once(CallToolRequestParams::new("kampr_nodes")),
    )
    .await
    .expect("asked at once")
    .expect("a reply");
    let rmcp::model::CallToolResponse::InputRequired(form) = asked else {
        panic!("no form: {asked:?}");
    };
    let form = serde_json::to_value(&form).unwrap();
    let request = &form["inputRequests"]["grant"];
    assert_eq!(request["method"], "elicitation/create", "{form}");
    assert_eq!(
        request["params"]["message"], "Claude on dev wants to reach your herd",
        "{form}"
    );
    let offered: Vec<&str> = request["params"]["requestedSchema"]["properties"]["mode"]["oneOf"]
        .as_array()
        .unwrap_or_else(|| panic!("{form}"))
        .iter()
        .filter_map(|m| m["const"].as_str())
        .collect();
    assert_eq!(offered, ["ask_new", "ask_each", "yolo", "read_only"]);

    let mut answers = rmcp::model::InputResponses::new();
    answers.insert(
        "grant".into(),
        json!({ "action": "accept", "content": { "mode": "yolo" } }),
    );
    let mut again = CallToolRequestParams::new("kampr_nodes").with_input_responses(answers);
    again.request_state = form["requestState"].as_str().map(str::to_string);
    let answered = tokio::time::timeout(Duration::from_secs(20), mcp.call_tool_once(again))
        .await
        .expect("answered in time")
        .expect("a reply");
    let rmcp::model::CallToolResponse::Complete(done) = answered else {
        panic!("not answered: {answered:?}");
    };
    assert_ne!(done.is_error, Some(true), "{done:?}");
    assert_eq!(chosen.lock().unwrap().as_deref(), Some("yolo"));
    drop(f);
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
