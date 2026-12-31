//! The wire is additive only: old clients are installed on real phones. Every message is built
//! here with every optional field present, reduced to the paths and JSON types it carries, and
//! compared with `tests/fixtures/wire-shapes.txt`. A path that disappears or changes type fails;
//! a new one passes and is written into the snapshot with `KAMPR_BLESS_WIRE=1`.

use kampr_core::conversation::AskField;
use kampr_core::provider::AgentStatus;
use kampr_core::wire::*;
use kampr_core::{ClientMsg, Question, ServerMsg};
use kampr_journal::carried::{Carried, Cut};
use kampr_journal::{
    Attachment, Block, CodeRole, EditKeys, Facets, Role as Speaker, ToolState, Turn, TurnKind,
};
use kampr_term::{CellAttrs, Color};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;

const SNAPSHOT: &str = "tests/fixtures/wire-shapes.txt";
const TAGS: &[&str] = &["t", "b", "shape"];

fn shapes(side: &str, message: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let tag = message["t"].as_str().expect("every message has a t");
    walk(&format!("{side} {tag} "), message, &mut out);
    out
}

fn walk(path: &str, value: &Value, out: &mut BTreeSet<String>) {
    let kind = match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    out.insert(format!("{path}: {kind}"));
    match value {
        Value::Array(items) => {
            for item in items {
                let tag = TAGS
                    .iter()
                    .find_map(|key| item[key].as_str().map(|v| format!("[{key}={v}]")))
                    .unwrap_or_else(|| "[]".to_string());
                walk(&format!("{path}{tag}"), item, out);
            }
        }
        Value::Object(fields) => {
            for (key, field) in fields {
                walk(&format!("{path}.{key}"), field, out);
            }
        }
        _ => {}
    }
}

fn runs() -> Vec<RowRuns> {
    vec![RowRuns {
        row: 0,
        runs: vec![Run {
            s: 1,
            x: "é".into(),
            l: Some(0),
            w: 2,
            m: vec!["\u{301}".into()],
        }],
    }]
}

fn cursor() -> Cursor {
    Cursor {
        col: 1,
        row: 2,
        visible: true,
    }
}

fn question(shape: Value) -> Question {
    serde_json::from_value(json!({
        "prompt": "Proceed?", "context": ["line"], "shape": shape, "inferred": true
    }))
    .expect("a question")
}

fn pane(question: Question) -> PaneEntry {
    PaneEntry {
        id: "n/w1:p1".into(),
        node_id: "n".into(),
        workspace_id: Some("n/w1".into()),
        tab_id: Some("n/w1:t1".into()),
        workspace: Some("w".into()),
        tab: Some("t".into()),
        cwd: Some("/".into()),
        label: Some("claude".into()),
        agent: Some("claude".into()),
        agent_status: AgentStatus::Working,
        cols: Some(80),
        rows: 24,
        scrollback_rows: 10,
        has_conversation: true,
        converses: true,
        watchers: Some(2),
        updated_at: Some("2026-01-01T00:00:00Z".into()),
        detail: Some("d".into()),
        fleet: Some(FleetEntry {
            cohort: "c".into(),
            grant: Some("Claude on dev".into()),
            command: "ls".into(),
            state: "waiting".into(),
            question: Some(question),
            exit_code: Some(1),
            signal: Some(9),
            quiet_seconds: Some(3),
            blind: true,
            started_unix: 1,
            label: Some("~/dev/kampr".into()),
            shell: Some(kampr_core::wire::FleetShell {
                prompts: 2,
                exit_code: Some(1),
            }),
        }),
        cmd: Some("claude".into()),
        argv: Some("claude --x".into()),
        title: Some("title".into()),
        provider: Some("native".into()),
        session_id: Some("01k".into()),
        on_desk: Some("w1:p3".into()),
        detached: Some(false),
        size_holder: Some("phone:pixel".into()),
        exited: Some(ExitEntry {
            code: Some(0),
            signal: Some(9),
        }),
        tile: Some(kampr_core::tile::Tile {
            group: "n/w1:t1".into(),
            path: vec![kampr_core::tile::Cut {
                split: kampr_core::tile::Split::Right,
                ratio: 600,
                second: true,
            }],
        }),
        container: Some("db".into()),
        program_error: true,
        program_msg: Some("API Error".into()),
        program: Some(vec![kampr_core::wire::ProgramEntry {
            id: "build/lint".into(),
            state: "working".into(),
            kind: Some("permission".into()),
            progress: Some(40),
            app: Some("ci".into()),
            title: Some("Lint".into()),
            msg: Some("linting".into()),
        }]),
        program_progress: Some(40),
        modes: Some(kampr_core::PaneModes {
            mouse: kampr_core::MouseTracking::Drag,
            mouse_sgr: true,
            alt_scroll: true,
            app_cursor: true,
            alt_screen: true,
        }),
        tags: vec!["deploy".into()],
        ports: Some(vec![5173]),
        ask: Some(kampr_core::wire::PaneAsk {
            id: "toolu_1".into(),
            kind: kampr_core::wire::PendingKind::Permission,
            text: "Bash: ls".into(),
            options: vec![kampr_core::wire::AskChoice {
                key: "1".into(),
                label: "Allow".into(),
                text: true,
            }],
        }),
        created_unix: Some(1),
    }
}

fn node() -> NodeEntry {
    NodeEntry {
        id: "n".into(),
        name: "n".into(),
        kind: "local".into(),
        online: true,
        reachable: Some(true),
        native: Some(true),
        muffit: Some(true),
        claude: Some(true),
        resume: Some(true),
        resumes: Some(1),
        fired: Vec::new(),
        herdr: Some(true),
        rtt_ms: Some(1.5),
        herdr_version: Some("0.9.1".into()),
        build: Some("0.1.0".into()),
        update: Some("0.1.1".into()),
        detail: Some("d".into()),
        docker: Some(true),
        containers: vec![ContainerEntry {
            id: "f49c".into(),
            name: "db".into(),
            image: "postgres:18.6".into(),
            state: "exited".into(),
            health: Some("unhealthy".into()),
            started_at: Some(1),
            finished_at: Some(2),
            exit_code: Some(137),
            oom: true,
            restarts: 3,
            crashes: 4,
            last_crash: Some(CrashEntry {
                at: 2,
                exit_code: 137,
                oom: true,
            }),
            project: Some("p".into()),
            service: Some("s".into()),
            ports: vec!["5432→5432/tcp".into()],
            child: Some("n-c-f49c".into()),
            adopt_error: Some("db no longer exists".into()),
        }],
        parent: Some("h".into()),
        via: Some("ssh".into()),
        order: Some(1),
        ops: vec!["native.move".into()],
        addrs: Some(vec!["192.168.1.6".into()]),
        ports: Some(vec![ListenPort {
            port: 5173,
            pid: Some(4242),
            command: Some("node".into()),
            web: Some(true),
        }]),
        tags: vec!["work".into()],
    }
}

fn option() -> PendingOption {
    PendingOption {
        key: "1".into(),
        label: "Yes".into(),
        detail: Some("d".into()),
        chosen: true,
        text: true,
    }
}

fn herd() -> (Vec<NodeEntry>, Vec<PaneEntry>) {
    let numbered = question(json!({ "shape": "numbered", "options": [option()] }));
    let confirm = question(json!({ "shape": "confirm", "options": [option()], "default_key": "y" }));
    (vec![node()], vec![pane(numbered), pane(confirm)])
}

fn block_at() -> kampr_core::conversation::BlockAt {
    kampr_core::conversation::BlockAt {
        sub: Some("s".into()),
        turn: "t".into(),
        block: 1,
        at: 1,
    }
}

fn carried() -> Vec<Carried> {
    let cut = Cut {
        block: 1,
        bytes: 1,
        shown: Some(1),
        added: Some(1),
        removed: Some(1),
    };
    let turns = turns().into_iter();
    turns
        .map(|turn| Carried {
            turn,
            cut: vec![cut.clone()],
        })
        .collect()
}

fn turns() -> Vec<Turn> {
    let attachment = Attachment {
        id: "a".into(),
        kind: "image".into(),
        mime: Some("image/png".into()),
        bytes: Some(1),
        name: Some("a.png".into()),
    };
    vec![Turn {
        id: "t".into(),
        role: Speaker::Assistant,
        at: Some("2026-01-01T00:00:00Z".into()),
        kind: Some(TurnKind::Compact),
        blocks: vec![
            Block::Md {
                text: "x".into(),
                att: Some(attachment),
            },
            Block::Code {
                lang: Some("rs".into()),
                text: "x".into(),
                role: Some(CodeRole::Output),
            },
            Block::Tool {
                name: "Bash".into(),
                summary: Some("ls".into()),
                lines: Some(1),
                state: ToolState::Done,
            },
            Block::Diff {
                path: Some("a.rs".into()),
                text: "+".into(),
            },
            Block::Sub {
                id: "s".into(),
                kind: Some("task".into()),
                title: Some("t".into()),
                depth: Some(1),
            },
        ],
    }]
}

fn facets() -> Facets {
    serde_json::from_value(json!({
        "title": { "text": "t", "source": "manual" },
        "timings": [{ "turn": "t", "duration_ms": 1, "messages": 1 }],
        "queued": [{ "text": "q", "at": "2026-01-01T00:00:00Z" }],
        "mode": { "mode": "plan", "permission": "default" },
        "model": "Opus 5.5",
        "compactions": [{ "at": "a", "trigger": "auto", "pre_tokens": 1, "post_tokens": 1, "dropped_tokens": 1 }],
        "running": [{ "call": "c", "kind": "k", "name": "n", "title": "t", "since": "s", "task": "a" }],
        "status": "working"
    }))
    .expect("facets")
}

fn server() -> Vec<ServerMsg> {
    let (nodes, panes) = herd();
    let pane = || "n/w1:p1".to_string();
    vec![
        ServerMsg::Hello(Hello {
            protocol: PROTOCOL,
            node_id: "n".into(),
            node_name: "n".into(),
            build: "0.1.0".into(),
            role: Role::Full,
            caps: Caps {
                push: true,
                scrollback: true,
                conversation: true,
            },
        }),
        ServerMsg::RoleChanged { role: Role::Readonly },
        ServerMsg::Herd {
            nodes: nodes.clone(),
            panes: panes.clone(),
        },
        ServerMsg::HerdPatch {
            added: HerdDelta {
                nodes: nodes.clone(),
                panes: panes.clone(),
            },
            changed: HerdDelta { nodes, panes },
            removed_ids: vec!["n/w1:p2".into()],
        },
        ServerMsg::Styles(Styles {
            from: 1,
            styles: vec![Style {
                fg: Color::Indexed(1),
                bg: Color::Rgb(1, 2, 3),
                attrs: CellAttrs {
                    bold: true,
                    dim: true,
                    italic: true,
                    underline: true,
                    blink: true,
                    reverse: true,
                    strike: true,
                    hidden: true,
                    ul: Color::Rgb(4, 5, 6),
                },
            }],
        }),
        ServerMsg::Find {
            pane: pane(),
            query: "q".into(),
            matches: vec![FindMatch {
                from_bottom: 1,
                col: 1,
                end_from_bottom: 1,
                end_col: 2,
                text: "q".into(),
            }],
            total: 1,
            current: Some(0),
        },
        ServerMsg::ConvoFind {
            pane: pane(),
            query: "q".into(),
            matches: vec![ConvoMatch {
                turn: "t".into(),
                role: "user".into(),
                at: Some("a".into()),
                from_end: 1,
                hits: 1,
                text: "q".into(),
            }],
            total: 1,
        },
        ServerMsg::GridReset {
            pane: pane(),
            cols: 80,
            rows: 24,
            rows_data: runs(),
            cursor: cursor(),
            links: vec!["https://example.com".into()],
            reflow: Some(kampr_core::Reflow::On),
        },
        ServerMsg::GridPatch {
            pane: pane(),
            rows: runs(),
            cursor: cursor(),
            links: vec!["https://example.com".into()],
        },
        ServerMsg::Scrollback {
            pane: pane(),
            from_top: 0,
            rows: runs(),
            total_rows: 1,
            complete: true,
            capped: false,
            era: 1,
        },
        ServerMsg::Convo {
            pane: pane(),
            cursor: Some("c".into()),
            more: true,
            fresh: true,
            sub: Some("s".into()),
            turns: carried(),
        },
        ServerMsg::ConvoTurn {
            pane: pane(),
            sub: Some("s".into()),
            turns: carried(),
        },
        ServerMsg::Pending {
            pane: pane(),
            question: Some("q".into()),
            options: vec![option()],
            source: PendingSource::Screen,
            header: Some("h".into()),
            multi: true,
            context: Some("c".into()),
            id: Some("toolu_1".into()),
            kind: Some(PendingKind::Form),
            fields: vec![AskField {
                name: "n".into(),
                title: Some("t".into()),
                detail: Some("d".into()),
                kind: "string".into(),
                required: true,
                choices: vec!["c".into()],
            }],
        },
        ServerMsg::ConvoHeard {
            pane: pane(),
            text: "t".into(),
        },
        ServerMsg::ClaudeHooks {
            pane: pane(),
            state: HooksState::Stale,
            scope: Some(HooksScope::Project),
            ask: true,
            project: Some("/p".into()),
        },
        ServerMsg::ConvoFacets {
            pane: pane(),
            facets: facets(),
        },
        ServerMsg::ConvoComposer {
            pane: pane(),
            text: Some("t".into()),
            clear: Some("\u{15}".into()),
            caret: Some(1),
            keys: Some(EditKeys {
                back: "\u{7f}",
                left: "\u{1b}[D",
                right: "\u{1b}[C",
                newline: "\u{1b}\r",
                images: true,
                paced: true,
            }),
        },
        ServerMsg::ConvoAbilities {
            pane: pane(),
            abilities: kampr_core::conversation::Abilities {
                input: BTreeSet::from([kampr_core::conversation::InputAbility::Images]),
                steer: BTreeSet::from([kampr_core::conversation::Steer::Interrupt]),
                asks: BTreeSet::from([kampr_core::conversation::AskAbility::Permission]),
                streams: BTreeSet::from([kampr_core::conversation::Stream::TaskOutput]),
                facts: BTreeSet::from([kampr_core::conversation::Fact::Billing]),
                lifecycle: BTreeSet::from([kampr_core::conversation::Lifecycle::End]),
            },
        },
        ServerMsg::ConvoLive {
            pane: pane(),
            live: kampr_core::conversation::Live {
                text: "t".into(),
                thinking: Some(1),
                thought: Some("live".into()),
                tools: vec![kampr_core::conversation::LiveTool {
                    id: "c1".into(),
                    tool: "bash".into(),
                    args: "{}".into(),
                    state: ToolState::Running,
                }],
            },
        },
        ServerMsg::ConvoSubLive {
            pane: pane(),
            sub: "s".into(),
            live: kampr_core::conversation::Live::default(),
        },
        ServerMsg::ConvoThought {
            pane: pane(),
            sub: Some("s".into()),
            id: "live".into(),
            start: true,
            text: "t".into(),
        },
        ServerMsg::ConvoPiece {
            pane: pane(),
            slot: block_at(),
            text: "t".into(),
            next: Some(1),
            gone: true,
        },
        ServerMsg::ConvoTasks {
            pane: pane(),
            tasks: vec![kampr_core::conversation::Task {
                id: "t1".into(),
                kind: "worker".into(),
                call: Some("c1".into()),
                parent: None,
                title: Some("Make the file".into()),
                since: Some("2026-10-14T09:00:00Z".into()),
                backgrounded: true,
                state: kampr_core::conversation::TaskState::Running,
            }],
        },
        ServerMsg::ConvoTask {
            pane: pane(),
            id: "t1".into(),
            at: 1,
            text: "out".into(),
            start: true,
            ended: Some(kampr_core::conversation::TaskEnd {
                ok: true,
                summary: Some("s".into()),
            }),
        },
        ServerMsg::ConvoState {
            pane: pane(),
            state: kampr_core::conversation::RunState::Running,
        },
        ServerMsg::ConvoTrouble {
            pane: pane(),
            trouble: Some(kampr_core::conversation::Trouble {
                kind: "api".into(),
                text: "rate limited".into(),
                status: "retrying".into(),
                retry: Some(kampr_core::conversation::Retry {
                    attempt: 1,
                    of: 3,
                    in_ms: 1000,
                }),
                fix: Some(kampr_core::conversation::Fix::Wait {
                    until: "2026-10-14T09:00:00Z".into(),
                }),
            }),
        },
        ServerMsg::ConvoSession {
            pane: pane(),
            facts: kampr_core::conversation::SessionFacts {
                id: "s1".into(),
                cwd: Some("/p".into()),
                title: Some("t".into()),
                model: Some("m".into()),
                mode: Some("plan".into()),
                version: Some("1".into()),
                account: Some("a".into()),
                billing: kampr_core::conversation::Billing {
                    provider: Some("p".into()),
                    key: Some("k".into()),
                    rate_limited: true,
                },
                started: Some("2026-10-14T09:00:00Z".into()),
            },
        },
        ServerMsg::ConvoControls {
            pane: pane(),
            controls: vec![kampr_core::conversation::Control {
                id: "model".into(),
                label: "Model".into(),
                kind: kampr_core::conversation::ControlKind::Choice,
                value: Some(json!("m")),
                options: vec![kampr_core::conversation::ControlOption {
                    value: "m".into(),
                    label: "M".into(),
                    detail: Some("d".into()),
                }],
                group: Some("g".into()),
                confirm: Some("c".into()),
            }],
        },
        ServerMsg::ConvoActions {
            pane: pane(),
            actions: vec![kampr_core::conversation::Action {
                id: "compact".into(),
                label: "Compact".into(),
                detail: Some("d".into()),
                args: vec![kampr_core::conversation::ArgSpec {
                    name: "n".into(),
                    label: "N".into(),
                    required: true,
                    options: vec!["o".into()],
                }],
                group: Some("g".into()),
                confirm: Some("c".into()),
            }],
        },
        ServerMsg::ConvoLimits {
            pane: pane(),
            limits: kampr_core::conversation::Limits {
                plan: Some("pro".into()),
                usage: Some(json!({})),
                resets_at: Some("2026-10-14T09:00:00Z".into()),
            },
        },
        ServerMsg::ConvoContext {
            pane: pane(),
            context: kampr_core::conversation::ContextUse { used: 1, total: 2 },
        },
        ServerMsg::ConvoSuggested {
            pane: pane(),
            kind: kampr_core::conversation::SuggestKind::Files,
            query: "q".into(),
            items: vec![kampr_core::conversation::Suggestion {
                id: "i".into(),
                label: "l".into(),
                detail: Some("d".into()),
            }],
        },
        ServerMsg::ConvoActed {
            pane: pane(),
            action: "a".into(),
            ok: true,
            text: Some("t".into()),
        },
        ServerMsg::ConvoSaid {
            pane: pane(),
            sub: "s".into(),
            id: "i".into(),
            ok: false,
            text: Some("t".into()),
        },
        ServerMsg::ConvoInput {
            pane: pane(),
            id: "i".into(),
            state: kampr_core::conversation::InputState::Queued,
            text: Some("t".into()),
        },
        ServerMsg::Error {
            code: ErrorCode::BadRequest,
            message: "m".into(),
            pane: Some(pane()),
            node: Some("n".into()),
            approval: Some("a".into()),
        },
        ServerMsg::Pasted {
            pane: pane(),
            id: Some("c1".into()),
            path: Some("/p".into()),
            text: Some("/p ".into()),
            refused: Some("r".into()),
        },
        ServerMsg::Clipboard {
            pane: pane(),
            text: Some("t".into()),
            bytes: 1,
        },
        ServerMsg::PasteMore { rid: 1, n: 1 },
        ServerMsg::PasteStop { rid: 1 },
        ServerMsg::Pong { n: 1 },
        ServerMsg::Approvals {
            items: vec![Approval {
                id: "a".into(),
                grant: "Claude on dev".into(),
                session: Some("~/dev/kampr".into()),
                action: "start".into(),
                node: "n".into(),
                cwd: Some("~/dev".into()),
                also: Some(kampr_core::wire::ApprovalPlace {
                    action: "read".into(),
                    node: "m".into(),
                    cwd: Some("~/dist".into()),
                }),
                pane: Some(pane()),
                summary: "cargo test".into(),
                state: ApprovalState::Pending,
                at: 1,
                expires_at: 2,
            }],
        },
    ]
}

fn client() -> Vec<ClientMsg> {
    let pane = || "n/w1:p1".to_string();
    vec![
        ClientMsg::Watch {
            pane: pane(),
            scrollback: true,
            conversation: true,
            reflow: Some(ReflowAsk { cols: 40 }),
        },
        ClientMsg::Unwatch { pane: pane() },
        ClientMsg::AnswerSubmit {
            pane: pane(),
            id: Some("toolu_1".into()),
        },
        ClientMsg::DoneRead {
            pane: pane(),
            at: Some("2026-10-14T09:00:00Z".into()),
        },
        ClientMsg::Input {
            pane: pane(),
            text: Some("t".into()),
            b64: Some("dA==".into()),
            keys: Some(vec!["Enter".into()]),
            typed: true,
            paste: true,
            from: Some("01J".into()),
            id: None,
            when: None,
        },
        ClientMsg::InputUnqueue {
            pane: pane(),
            id: "m1".into(),
        },
        ClientMsg::Paste {
            pane: pane(),
            b64: "dA==".into(),
            name: Some("a.png".into()),
            typed: false,
            id: Some("c1".into()),
        },
        ClientMsg::PasteOpen {
            rid: 1,
            pane: pane(),
            size: 4,
            name: Some("a.png".into()),
            typed: false,
            id: Some("c1".into()),
            from: Some("01J".into()),
        },
        ClientMsg::PasteChunk {
            rid: 1,
            b64: "dA==".into(),
        },
        ClientMsg::PasteStop { rid: 1 },
        ClientMsg::Answer {
            pane: pane(),
            key: "1".into(),
            id: Some("toolu_1".into()),
            text: Some("Mango".into()),
            reply: Some(kampr_core::conversation::Reply::Choose {
                answers: vec!["a".into()],
            }),
        },
        ClientMsg::ConvoLoad {
            pane: pane(),
            before: Some("t".into()),
        },
        ClientMsg::ConvoSub {
            pane: pane(),
            id: "s".into(),
            before: Some("t".into()),
        },
        ClientMsg::ConvoSay {
            pane: pane(),
            sub: "s".into(),
            text: "t".into(),
            id: "i".into(),
        },
        ClientMsg::ConvoFind {
            pane: pane(),
            query: "q".into(),
        },
        ClientMsg::ConvoSteer {
            pane: pane(),
            steer: kampr_core::conversation::Steer::Interrupt,
            text: Some("t".into()),
        },
        ClientMsg::ConvoSet {
            pane: pane(),
            control: "model".into(),
            value: json!("m"),
        },
        ClientMsg::ConvoAct {
            pane: pane(),
            action: "compact".into(),
            args: json!({}),
        },
        ClientMsg::ConvoFollow {
            pane: pane(),
            id: "t1".into(),
            from: 1,
        },
        ClientMsg::ConvoThink {
            pane: pane(),
            sub: Some("s".into()),
            id: "live".into(),
            open: true,
        },
        ClientMsg::ConvoWhole {
            pane: pane(),
            slot: block_at(),
        },
        ClientMsg::ConvoSuggest {
            pane: pane(),
            kind: kampr_core::conversation::SuggestKind::Files,
            query: "q".into(),
        },
        ClientMsg::Find {
            pane: pane(),
            query: "q".into(),
            backward: false,
            from: Some(1),
        },
        ClientMsg::Resync,
        ClientMsg::Ping { n: 1 },
        ClientMsg::Approve {
            id: "a".into(),
            decision: Decision::Always,
        },
    ]
}

fn current() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for message in server() {
        out.extend(shapes(
            "server",
            &serde_json::to_value(message).expect("serialises"),
        ));
    }
    for message in client() {
        let value = serde_json::to_value(&message).expect("serialises");
        let back: ClientMsg = serde_json::from_value(value.clone()).expect("a node reads it back");
        assert_eq!(serde_json::to_value(back).unwrap(), value, "{value}");
        out.extend(shapes("client", &value));
    }
    out
}

fn snapshot_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(SNAPSHOT)
}

fn snapshot() -> BTreeSet<String> {
    std::fs::read_to_string(snapshot_path())
        .expect("the snapshot")
        .lines()
        .map(str::to_string)
        .collect()
}

fn broken(before: &BTreeSet<String>, now: &BTreeSet<String>) -> Vec<String> {
    before.difference(now).cloned().collect()
}

fn tags_in(source: &str, enumeration: &str) -> BTreeSet<String> {
    let start = source
        .find(&format!("pub enum {enumeration} {{"))
        .expect("the enum");
    let body = &source[start..start + source[start..].find("\n}\n").expect("its end")];
    body.lines()
        .filter_map(|line| line.strip_prefix("    #[serde(rename = \""))
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_string)
        .collect()
}

#[test]
fn no_wire_field_is_removed_or_retyped() {
    let now = current();
    if std::env::var_os("KAMPR_BLESS_WIRE").is_some() {
        let mut text: Vec<&str> = now.iter().map(String::as_str).collect();
        text.push("");
        std::fs::write(snapshot_path(), text.join("\n")).expect("blessed");
        return;
    }
    let before = snapshot();
    let gone = broken(&before, &now);
    assert!(
        gone.is_empty(),
        "an old client depends on every one of these, and it is gone or changed type:\n{}",
        gone.join("\n")
    );
    let added = now.difference(&before).count();
    if added > 0 {
        eprintln!("{added} new wire paths: KAMPR_BLESS_WIRE=1 records them so they are guarded too");
    }
}

#[test]
fn every_message_type_has_a_sample() {
    let source = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/wire.rs"))
        .expect("wire.rs");
    let sampled = |side: &str| -> BTreeSet<String> {
        current()
            .iter()
            .filter_map(|line| line.strip_prefix(&format!("{side} ")))
            .filter_map(|rest| rest.split(' ').next())
            .map(str::to_string)
            .collect()
    };
    assert_eq!(sampled("server"), tags_in(&source, "ServerMsg"));
    assert_eq!(sampled("client"), tags_in(&source, "ClientMsg"));
}

#[test]
fn a_removed_or_retyped_field_breaks_and_an_added_one_does_not() {
    let before = shapes("server", &json!({ "t": "x", "a": 1, "b": "s" }));
    let retyped = shapes("server", &json!({ "t": "x", "a": "1", "b": "s" }));
    let removed = shapes("server", &json!({ "t": "x", "b": "s" }));
    let added = shapes("server", &json!({ "t": "x", "a": 1, "b": "s", "c": true }));
    assert_eq!(broken(&before, &retyped), vec!["server x .a: integer"]);
    assert_eq!(broken(&before, &removed), vec!["server x .a: integer"]);
    assert!(broken(&before, &added).is_empty());
}
