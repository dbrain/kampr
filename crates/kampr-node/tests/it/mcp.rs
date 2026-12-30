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

pub(crate) struct Agent {
    pub(crate) mcp: RunningService<rmcp::RoleClient, ()>,
    peer: String,
    pub(crate) f: Fixture,
}

impl Agent {
    async fn start() -> Self {
        Self::over(Fixture::start().await).await
    }

    pub(crate) async fn over(f: Fixture) -> Self {
        let link = open(agent_session(&f).await).await.expect("a link to the hub");
        Self::serving(f, kampr_mcp::Kampr::new(link)).await
    }

    /// The peer keeps a finished run in the herd for `linger_secs` before it goes to history.
    async fn lingering(linger_secs: u64) -> Self {
        Self::over(Fixture::start_tweaked(|c| c.history.linger_secs = linger_secs).await).await
    }

    async fn serving(f: Fixture, kampr: kampr_mcp::Kampr) -> Self {
        Self {
            mcp: served(kampr).await,
            peer: f.herd.peer_id().to_string(),
            f,
        }
    }

    pub(crate) async fn call(&self, tool: &'static str, args: Value) -> (String, bool) {
        call(&self.mcp, tool, args).await
    }

    pub(crate) async fn ok(&self, tool: &'static str, args: Value) -> String {
        let (text, failed) = self.call(tool, args).await;
        assert!(!failed, "{tool} failed: {text}");
        text
    }

    /// Starts a shell with `command` as its first, and returns its session and the report.
    async fn shell(&self, command: &str) -> (String, String) {
        let said = self
            .ok(
                "kampr_run",
                json!({ "node": self.peer, "command": command, "shell": true, "wait_secs": 20 }),
            )
            .await;
        (session_of(&said), said)
    }

    async fn run(&self, command: &str) -> (String, String) {
        let said = self
            .ok(
                "kampr_run",
                json!({ "node": self.peer, "command": command, "wait_secs": 20 }),
            )
            .await;
        (session_of(&said), said)
    }
}

async fn served(kampr: kampr_mcp::Kampr) -> RunningService<rmcp::RoleClient, ()> {
    let (server, client) = tokio::io::duplex(1 << 16);
    tokio::spawn(async move {
        let served = kampr.serve(server).await?;
        served.waiting().await?;
        anyhow::Ok(())
    });
    ().serve(client).await.expect("an MCP client")
}

async fn agent_session(f: &Fixture) -> kampr_client::Session {
    agent_named(f, "attachment").await
}

/// Each name is a grant of its own.
async fn agent_named(f: &Fixture, name: &str) -> kampr_client::Session {
    kampr_client::Session {
        origin: f.herd.c.h.origin.clone(),
        token: f.herd.c.h.token_named(Role::Agent, name).await,
        gate: None,
        via: kampr_client::Via::Profile { name: "agent".into() },
    }
}

async fn open(session: kampr_client::Session) -> Result<Arc<kampr_mcp::Link>, String> {
    kampr_mcp::Link::open(session, "attachment".into(), Some("~/dev/kampr".into()))
        .await
        .map(Arc::new)
        .map_err(|e| format!("{e:#}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_whose_hub_is_not_paired_with_says_what_is_missing_and_how_to_reach_it() {
    let f = Fixture::start().await;
    let hub = kampr_client::HubOffer {
        name: "shed".into(),
        address: kampr_client::Address::parse("https://herd.example.com/_gate/s3cret"),
        config_dir: "/nowhere".into(),
    };
    let link = kampr_mcp::Link::open(agent_session(&f).await, "attachment".into(), None)
        .await
        .expect("a link")
        .beside(Some(hub));
    let agent = Agent::serving(f, kampr_mcp::Kampr::new(Arc::new(link))).await;
    let nodes = agent.ok("kampr_nodes", json!({})).await;
    let run = json!({ "node": "elsewhere", "command": "true" });
    let (refused, failed) = agent.call("kampr_run", run).await;
    assert!(failed, "{refused}");
    for said in [nodes, refused] {
        assert!(
            said.contains("Its hub is shed (https://herd.example.com)"),
            "{said}"
        );
        assert!(said.contains("kampr connect --code"), "{said}");
        assert!(!said.contains("s3cret"), "{said}");
    }

    let paired = Agent::start().await;
    let nodes = paired.ok("kampr_nodes", json!({})).await;
    assert!(!nodes.contains("kampr connect"), "{nodes}");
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

pub(crate) async fn call(
    mcp: &RunningService<rmcp::RoleClient, ()>,
    tool: &'static str,
    args: Value,
) -> (String, bool) {
    call_as(mcp.peer(), tool, args).await
}

pub(crate) async fn call_as(
    mcp: &rmcp::Peer<rmcp::RoleClient>,
    tool: &'static str,
    args: Value,
) -> (String, bool) {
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

    let stopped = a.ok("kampr_stop", json!({ "session": id })).await;
    assert!(!stopped.contains("already ended"), "{stopped}");
    let listed = a.ok("kampr_ls", json!({})).await;
    assert!(listed.contains(&id) && listed.contains("ended"), "{listed}");
}

/// docs/30: a finished run leaves the herd `linger_secs` after it exits, and everything an agent
/// reads of it is then read from the peer's history, by an agent that never watched it as well.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_has_left_the_herd_is_still_waited_on_read_listed_grepped_and_stopped() {
    let mut a = Agent::lingering(1).await;
    let (id, said) = a.run("echo left-the-herd; exit 4").await;
    assert!(said.contains("state: exited 4"), "{said}");
    tokio::time::sleep(Duration::from_millis(2500)).await;
    a.f.client
        .until("the run gone from the herd", |c| {
            c.panes_where(|p| p["id"] == id).is_none().then_some(())
        })
        .await;

    let waited = a.ok("kampr_wait", json!({ "session": id, "wait_secs": 5 })).await;
    assert!(waited.contains("state: exited 4"), "{waited}");
    assert!(waited.contains("ended"), "{waited}");
    assert!(waited.contains("left-the-herd"), "{waited}");

    let fresh = served(kampr_mcp::Kampr::new(
        open(agent_session(&a.f).await).await.expect("a second link"),
    ))
    .await;
    let (output, failed) = call(&fresh, "kampr_output", json!({ "session": id, "lines": 5 })).await;
    assert!(!failed && output.contains("left-the-herd"), "{output}");
    assert!(output.contains("state: exited 4"), "{output}");

    let (listed, failed) = call(&fresh, "kampr_ls", json!({})).await;
    assert!(!failed && listed.contains(&id), "{listed}");
    assert!(
        listed.contains("exited 4") && listed.contains("ended"),
        "{listed}"
    );

    let (found, failed) = call(&fresh, "kampr_grep", json!({ "pattern": "left-the-herd" })).await;
    assert!(!failed && found.contains(&id), "{found}");
    let (found, failed) = call(
        &fresh,
        "kampr_grep",
        json!({ "pattern": "left-the-herd", "session": id }),
    )
    .await;
    assert!(!failed && found.contains("left-the-herd"), "{found}");

    let (refused, failed) = call(&fresh, "kampr_send", json!({ "session": id, "text": "x" })).await;
    assert!(failed && refused.contains("ended"), "{refused}");

    let (stopped, failed) = call(&fresh, "kampr_stop", json!({ "session": id })).await;
    assert!(!failed && stopped.contains("already ended"), "{stopped}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_runs_tags_reach_its_pane() {
    let mut a = Agent::start().await;
    let said = a
        .ok(
            "kampr_run",
            json!({ "node": a.peer, "command": "echo tagged", "tags": ["deploy", "nightly"] }),
        )
        .await;
    let id = said
        .lines()
        .find_map(|l| l.strip_prefix("session "))
        .unwrap_or_else(|| panic!("no session in {said}"))
        .to_string();
    let pane =
        a.f.client
            .pane(&id, |p| p["tags"] == json!(["deploy", "nightly"]))
            .await;
    assert_eq!(pane["fleet"]["label"], "~/dev/kampr", "{pane}");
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
        gate: None,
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

fn session_of(said: &str) -> String {
    said.lines()
        .find_map(|l| l.strip_prefix("session "))
        .unwrap_or_else(|| panic!("no session in {said}"))
        .to_string()
}

/// The lines a report carries after its header.
fn printed(said: &str) -> Vec<&str> {
    said.split_once(" lines ---\n")
        .map_or_else(Vec::new, |(_, lines)| lines.lines().collect())
}

/// docs/28: \`in\` runs a command in a shell the agent started, which keeps its directory and
/// environment, reports each command's own exit status and output, and stays in the herd between
/// commands rather than leaving it \`linger_secs\` after one finishes.
#[tokio::test(flavor = "multi_thread")]
async fn a_shell_keeps_its_directory_and_environment_across_calls_and_reports_each_command() {
    let mut a = Agent::lingering(1).await;
    let dir = tempfile::tempdir().unwrap();
    let (id, said) = a
        .shell(&format!("cd {} && export KEPT=yes", dir.path().display()))
        .await;
    assert!(said.contains("state: exited 0"), "{said}");
    assert!(said.contains(&format!("in: {id}")), "{said}");

    tokio::time::sleep(Duration::from_millis(2500)).await;
    let said = a
        .ok(
            "kampr_run",
            json!({ "in": id, "command": "pwd; echo kept=$KEPT; false", "wait_secs": 20 }),
        )
        .await;
    assert!(said.contains("state: exited 1"), "{said}");
    let here = dir.path().display().to_string();
    assert_eq!(printed(&said), [here.as_str(), "kept=yes"], "{said}");

    let said = a
        .ok(
            "kampr_run",
            json!({ "in": id, "command": "echo again", "wait_secs": 20 }),
        )
        .await;
    assert!(said.contains("state: exited 0"), "{said}");
    assert_eq!(printed(&said), ["again"], "{said}");

    let shell = a.f.client.pane(&id, |p| p["fleet"]["state"] == "idle").await;
    assert_eq!(shell["fleet"]["label"], "~/dev/kampr", "{shell}");
    assert_eq!(shell["fleet"]["shell"]["exit_code"], 0, "{shell}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_that_is_still_running_something_refuses_the_next_command() {
    let a = Agent::start().await;
    let (id, _) = a.shell("true").await;
    let said = a
        .ok(
            "kampr_run",
            json!({ "in": id, "command": "sleep 30; echo late", "wait_secs": 1 }),
        )
        .await;
    assert!(said.contains("state: running"), "{said}");
    let (refused, failed) = a
        .call("kampr_run", json!({ "in": id, "command": "echo typed-over" }))
        .await;
    assert!(failed && refused.contains("busy"), "{refused}");
    let screen = a.ok("kampr_output", json!({ "session": id })).await;
    assert!(!screen.contains("typed-over"), "{screen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn another_grants_shell_is_refused_and_left_untouched() {
    let a = Agent::start().await;
    let (id, _) = a.shell("true").await;
    let other = served(kampr_mcp::Kampr::new(
        kampr_mcp::Link::open(agent_named(&a.f, "other").await, "other".into(), None)
            .await
            .map(Arc::new)
            .expect("a second grant's link"),
    ))
    .await;
    let (refused, failed) = call(
        &other,
        "kampr_run",
        json!({ "in": id, "command": "echo not-yours" }),
    )
    .await;
    assert!(
        failed && refused.contains("not one of this agent's shells"),
        "{refused}"
    );
    let screen = a.ok("kampr_output", json!({ "session": id })).await;
    assert!(!screen.contains("not-yours"), "{screen}");
}

/// The operator's view sizes an agent's live run as it sizes any session Kampr keeps, measured by
/// the run's own pty, and a release gives back the size it started at.
#[tokio::test(flavor = "multi_thread")]
async fn the_operators_view_sizes_an_agents_run_and_gives_the_size_back() {
    let mut a = Agent::start().await;
    let said = a
        .ok(
            "kampr_run",
            json!({
                "node": a.peer,
                "command": "trap 'echo size $(stty size)' WINCH; echo size $(stty size); while :; do sleep 0.1; done",
                "wait_secs": 2,
            }),
        )
        .await;
    let id = session_of(&said);
    assert!(said.contains("size 30 100"), "{said}");

    let held =
        a.f.client
            .manage(json!({ "op": "pane.size", "at": id, "cols": 120, "rows": 40, "mode": "match" }))
            .await;
    assert_eq!(held["ok"], true, "{held}");
    a.until_printed(&id, "size 40 120").await;
    let released =
        a.f.client
            .manage(json!({ "op": "pane.size", "at": id, "mode": "release", "lease": held["lease"] }))
            .await;
    assert_eq!(released["ok"], true, "{released}");
    a.until_printed(&id, "size 30 100\n").await;
    a.ok("kampr_stop", json!({ "session": id })).await;
}

impl Agent {
    /// Until the session's last line is \`last\`, or a test's patience runs out.
    async fn until_printed(&self, id: &str, last: &str) {
        let want = last.trim_end();
        for _ in 0..50 {
            let out = self
                .ok("kampr_output", json!({ "session": id, "lines": 1 }))
                .await;
            if printed(&out) == [want] {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("{id} never printed {want:?}");
    }
}
