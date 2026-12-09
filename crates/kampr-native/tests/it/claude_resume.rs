//! Kampr's own records for a Claude it finds in a session (docs/25, "Harnesses we already know how
//! to resume"), through real keepers and a stand-in `claude` that writes what Claude writes.

use super::resume::{Root, stays_empty, until};
use kampr_core::provider::Provider as _;
use kampr_journal::{ClaudeAdapter, JournalAdapter as _, PaneProcess, TranscriptRoot};
use kampr_native::{Markers, NativeProvider, NewSession, PREFIX, ResumeMode};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// `~/.claude/sessions/<pid>.json` with `procStart` (field 22 of its stat, or `ps`'s `lstart` at UTC on
/// macOS), and a transcript unless
/// `NO_TRANSCRIPT`. With `ARGV` it also reports itself over `OSC 7577`. It runs until `QUIT` exists.
const CLAUDE: &str = r#"#!/bin/sh
d="$(dirname "$0")/../home/.claude"
mkdir -p "$d/sessions" "$d/projects/p"
[ -n "$NO_TRANSCRIPT" ] || : > "$d/projects/p/$SID.jsonl"
printf '{"pid":%s,"sessionId":"%s","cwd":"%s","procStart":"%s"}' $$ "$SID" "$PWD" \
  "$(cut -d' ' -f22 /proc/$$/stat 2>/dev/null || LC_ALL=C TZ=UTC ps -o lstart= -p $$)" > "$d/sessions/$$.json"
if [ -n "$ARGV" ]; then
  body="pid=$$:time=$(date +%s):argv=$ARGV"
  mac=$(printf '%s:%s' "$body" "$OSC7577_TOKEN" | sha256sum | cut -d' ' -f1)
  printf '\033]7577;%s:mac=%s\033\\' "$body" "$mac"
fi
printf '<%s>' "$@"; echo ready
while [ ! -e "${QUIT:-/nonexistent}" ]; do sleep 0.1; done
"#;

struct Claude {
    root: Root,
    home: PathBuf,
    bin: String,
    work: String,
}

impl Claude {
    fn new() -> Self {
        let root = Root::new();
        let home = root.state.path().join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let bin = root.state.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let bin = bin.join("claude");
        std::fs::write(&bin, CLAUDE).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let work = root.state.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        Self {
            root,
            home,
            bin: bin.display().to_string(),
            work: work.display().to_string(),
        }
    }

    fn provider(&self) -> NativeProvider {
        self.root
            .provider_with(ResumeMode::Ask, false, Some(markers(&self.home)))
    }

    async fn run(&self, provider: &NativeProvider, argv: &[&str], env: &[(&str, &str)]) -> String {
        let mut vars = vec![("CLAUDE".to_string(), self.bin.clone())];
        vars.extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let pane = provider
            .create(NewSession {
                argv: argv
                    .iter()
                    .map(|a| {
                        if *a == "CLAUDE" {
                            self.bin.clone()
                        } else {
                            a.to_string()
                        }
                    })
                    .collect(),
                cwd: Some(self.work.clone()),
                cols: 80,
                rows: 24,
                env: vars,
                ..NewSession::default()
            })
            .await
            .expect("a session");
        until("claude to start", || {
            provider.visible(&pane).filter(|s| s.contains("ready"))
        })
        .await;
        pane
    }

    fn dir(&self, pane: &str) -> kampr_keep::SessionDir {
        kampr_keep::SessionDir::at(self.root.sessions.path().join(pane.strip_prefix(PREFIX).unwrap()))
    }
}

fn markers(home: &Path) -> Markers {
    let claude = home.join(".claude");
    Arc::new(move |process: &PaneProcess| {
        ClaudeAdapter::new(TranscriptRoot::new(&claude).ok()?).marker(std::slice::from_ref(process))
    })
}

fn strings(argv: &serde_json::Value) -> Vec<String> {
    serde_json::from_value(argv.clone()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_comes_back_by_its_conversation_after_a_boot_with_the_flags_it_ran_with() {
    let claude = Claude::new();
    let first = claude.provider();
    let pane = claude
        .run(
            &first,
            &[
                "CLAUDE",
                "--dangerously-skip-permissions",
                "--model",
                "opus",
                "fix the test",
            ],
            &[("SID", "conv-1")],
        )
        .await;
    let owners = until("the saver to record it", || {
        Some(claude.root.owners(&pane)).filter(|o| !o.is_empty())
    })
    .await;
    let wanted = [
        &claude.bin,
        "--resume",
        "conv-1",
        "--dangerously-skip-permissions",
        "--model",
        "opus",
    ];
    assert_eq!(strings(&owners[0]["command"]["argv"]), wanted);
    assert_eq!(owners[0]["command"]["cwd"], claude.work.as_str());
    assert_eq!(owners[0]["kampr"], true);

    drop(first);
    kampr_testkit::stop_keepers(claude.root.sessions.path());
    std::fs::remove_dir_all(claude.dir(&pane).path()).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;

    let after = claude.provider();
    let listed = after.resumable();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].command.argv, wanted);
    let resumed = after.resume(&listed[0].id).await.expect("resumed");
    let mut seen = None;
    let resumed_ok = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            seen = after.visible(&resumed);
            if seen.as_deref().is_some_and(|s| {
                s.contains("<--resume><conv-1><--dangerously-skip-permissions><--model><opus>ready")
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        resumed_ok.is_ok(),
        "claude running the conversation again: {seen:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_resumed_after_its_keeper_crashed_takes_the_lost_panes_place() {
    let claude = Claude::new();
    let first = claude.provider();
    let pane = claude.run(&first, &["CLAUDE"], &[("SID", "conv-2")]).await;
    until("the record", || {
        Some(claude.root.owners(&pane)).filter(|o| !o.is_empty())
    })
    .await;
    let dir = claude.dir(&pane);
    drop(first);
    unsafe { libc::kill(dir.keeper().unwrap().keeper as i32, libc::SIGKILL) };
    until("the session to be lost", || (!dir.alive()).then_some(())).await;

    let after = claude.provider();
    let listed = after.resumable();
    assert_eq!(listed.len(), 1, "{listed:?}");
    let resumed = after.resume(&listed[0].id).await.expect("resumed");
    let panes: Vec<String> = after
        .list_panes()
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.pane_id)
        .collect();
    assert_eq!(panes, [resumed], "the lost pane stayed beside its resumed Claude");
    assert!(!dir.path().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_that_quits_takes_its_record_with_it_whether_or_not_a_node_saw_it_go() {
    for watched in [true, false] {
        let claude = Claude::new();
        let first = claude.provider();
        let quit = claude.root.state.path().join("quit").display().to_string();
        let pane = claude
            .run(
                &first,
                &["sh", "-c", "\"$CLAUDE\" --verbose; exec sleep 600"],
                &[("SID", "conv-3"), ("QUIT", &quit)],
            )
            .await;
        let owners = until("the record", || {
            Some(claude.root.owners(&pane)).filter(|o| !o.is_empty())
        })
        .await;
        let pid = owners[0]["pid"].as_i64().unwrap() as i32;
        if !watched {
            drop(first);
        }
        std::fs::write(&quit, b"").unwrap();
        until("claude to quit", || {
            (unsafe { libc::kill(pid, 0) } != 0).then_some(())
        })
        .await;
        let _later = (!watched).then(|| {
            let later = claude.provider();
            later.resumable();
            later
        });
        until(&format!("the record to go (a node watching: {watched})"), || {
            claude.root.owners(&pane).is_empty().then_some(())
        })
        .await;
        assert!(claude.dir(&pane).alive(), "the shell went with claude");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_could_not_come_back_by_its_conversation_is_not_recorded() {
    let claude = Claude::new();
    let provider = claude.provider();
    for (what, provider, argv, env, container, sid) in [
        (
            "a print run",
            &provider,
            vec!["CLAUDE", "-p", "hi"],
            vec![],
            None,
            "conv-4a",
        ),
        (
            "a conversation with no prompt yet",
            &provider,
            vec!["CLAUDE"],
            vec![("NO_TRANSCRIPT", "1")],
            None,
            "conv-4b",
        ),
        (
            "a shell into a container",
            &provider,
            vec!["CLAUDE"],
            vec![],
            Some("db"),
            "conv-4c",
        ),
    ] {
        let mut env = env;
        env.push(("SID", sid));
        let pane = match container {
            None => claude.run(provider, &argv, &env).await,
            Some(container) => {
                let pane = provider
                    .create(NewSession {
                        argv: vec![claude.bin.clone()],
                        cwd: Some(claude.work.clone()),
                        cols: 80,
                        rows: 24,
                        env: vec![("SID".to_string(), sid.to_string())],
                        container: Some(container.into()),
                        ..NewSession::default()
                    })
                    .await
                    .expect("a session");
                until("claude to start", || {
                    provider.visible(&pane).filter(|s| s.contains("ready"))
                })
                .await;
                pane
            }
        };
        provider.resumable();
        stays_empty(&claude.root, &pane, what).await;
    }
    drop(provider);
    let bare = claude.root.provider_with(ResumeMode::Ask, false, None);
    let pane = claude.run(&bare, &["CLAUDE"], &[("SID", "conv-4d")]).await;
    bare.resumable();
    stays_empty(&claude.root, &pane, "a node that reads no markers").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_that_reports_itself_is_kept_as_it_reported() {
    use base64::Engine as _;
    let claude = Claude::new();
    let provider = claude.provider();
    let argv = ["nvim", "-S", "s.vim"]
        .map(|a| base64::engine::general_purpose::STANDARD.encode(a))
        .join(",");
    let pane = claude
        .run(&provider, &["CLAUDE"], &[("SID", "conv-5"), ("ARGV", &argv)])
        .await;
    let owners = until("its own report", || {
        Some(claude.root.owners(&pane)).filter(|o| !o.is_empty())
    })
    .await;
    for _ in 0..2 {
        provider.resumable();
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let owners_now = claude.root.owners(&pane);
    assert_eq!(owners_now, owners, "Kampr's record replaced the program's own");
    assert_eq!(
        strings(&owners_now[0]["command"]["argv"]),
        ["nvim", "-S", "s.vim"]
    );
}
