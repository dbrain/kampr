//! One short answer from a cheap model, with no session, no tools and no settings behind it, paid for
//! under the same guards as a headless turn (docs/34).

use std::process::Stdio;
use std::time::Duration;

use kampr_core::conversation::Refusal;
use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::billing::{OverageDecision, overage_decision, turn_key_source_ok};
use crate::config::Config;
use crate::launch::{self, LaunchError, Plan};
use crate::wire::Line;

const MODEL: &str = "haiku";
/// List price, which is what the flag counts whoever pays; a summary costs about a tenth of it.
const BUDGET_USD: &str = "0.05";
const WITHIN: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub text: String,
    pub model: String,
    /// At list price: under a plan it is what the usage was worth, not what was charged.
    pub usd: f64,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

/// `--setting-sources ""` keeps the operator's hooks, Kampr's own among them, from firing for a turn
/// nobody is watching.
fn argv(system: &str) -> [&str; 21] {
    [
        "-p",
        "--model",
        MODEL,
        "--effort",
        "low",
        "--output-format",
        "stream-json",
        "--verbose",
        "--tools",
        "",
        "--no-session-persistence",
        "--max-budget-usd",
        BUDGET_USD,
        "--strict-mcp-config",
        "--setting-sources",
        "",
        "--disable-slash-commands",
        "--permission-mode",
        "default",
        "--system-prompt",
        system,
    ]
}

pub(crate) async fn run(
    config: &Config,
    plan: &Plan,
    login: Vec<(String, String)>,
    system: &str,
    prompt: &str,
) -> Result<Summary, Refusal> {
    launch::mocked(plan).map_err(|e: LaunchError| Refusal::new(e.to_string()))?;
    let failed = |e: std::io::Error| Refusal::new(format!("Claude could not be asked: {e}"));
    let mut child = Command::new(&plan.binary)
        .args(argv(system))
        .env_clear()
        .envs(launch::env(plan, login))
        // No project's own CLAUDE.md is read from here.
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(failed)?;
    let mut stdin = child.stdin.take().expect("a piped stdin");
    let stdout = child.stdout.take().expect("a piped stdout");
    let asked = async {
        // One that refuses at once hangs up on the prompt; what it printed says why.
        let _ = stdin.write_all(prompt.as_bytes()).await;
        drop(stdin);
        answer(config, BufReader::new(stdout)).await
    };
    tokio::time::timeout(WITHIN, asked)
        .await
        .unwrap_or_else(|_| Err(Refusal::new("Claude took too long to answer")))
}

async fn answer(config: &Config, out: impl tokio::io::AsyncBufRead + Unpin) -> Result<Summary, Refusal> {
    let mut lines = out.lines();
    let mut model = MODEL.to_string();
    while let Ok(Some(line)) = lines.next_line().await {
        match Line::parse(&line) {
            Some(Line::Init(init)) => {
                if !turn_key_source_ok(config.billing, init.api_key_source.as_deref()) {
                    return Err(Refusal::new(
                        "a key would pay for this summary; the policy is plan-only",
                    ));
                }
                model = init.model.unwrap_or(model);
            }
            Some(Line::RateLimit(limit))
                if overage_decision(config.overage, limit.is_using_overage) != OverageDecision::Continue =>
            {
                return Err(Refusal::new(
                    "the plan's usage has run out, and a summary is not worth usage credits",
                ));
            }
            Some(Line::Result(result)) => {
                let text = result.result.unwrap_or_default().trim().to_string();
                if result.is_error || text.is_empty() {
                    let why = [Some(text), result.error, result.subtype];
                    let why = why.into_iter().flatten().find(|w| !w.is_empty());
                    return Err(Refusal::new(format!(
                        "Claude gave no summary: {}",
                        why.unwrap_or_default()
                    )));
                }
                let usage = result.usage;
                return Ok(Summary {
                    text,
                    model,
                    usd: result.total_cost_usd,
                    tokens_in: usage.input_tokens + usage.cache_creation_tokens + usage.cache_read_tokens,
                    tokens_out: usage.output_tokens,
                });
            }
            _ => {}
        }
    }
    Err(Refusal::new("Claude ended without answering"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Overage;

    const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.002,"result":" It fixed the tide tables. ","usage":{"input_tokens":900,"cache_read_input_tokens":100,"output_tokens":40}}"#;
    const OVERAGE: &str =
        r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","isUsingOverage":true}}"#;

    fn init(key: &str) -> String {
        format!(r#"{{"type":"system","subtype":"init","apiKeySource":"{key}","model":"claude-haiku-5-5"}}"#)
    }

    async fn said(config: &Config, lines: &[&str]) -> Result<Summary, String> {
        answer(config, lines.join("\n").as_bytes())
            .await
            .map_err(|r| r.message)
    }

    #[tokio::test]
    async fn an_answer_comes_with_what_it_cost() {
        let summary = said(&Config::default(), &[&init("none"), RESULT]).await.unwrap();
        assert_eq!(
            summary,
            Summary {
                text: "It fixed the tide tables.".into(),
                model: "claude-haiku-5-5".into(),
                usd: 0.002,
                tokens_in: 1000,
                tokens_out: 40,
            }
        );
    }

    #[tokio::test]
    async fn the_billing_guards_stand_in_front_of_it() {
        let plan = Config::default();
        let allowed = Config {
            overage: Overage::Allow,
            ..Config::default()
        };
        let free = init("none");
        for (config, lines, refused) in [
            (
                &plan,
                vec![init("ANTHROPIC_API_KEY"), RESULT.into()],
                Some("a key would pay"),
            ),
            (
                &plan,
                vec![free.clone(), OVERAGE.into(), RESULT.into()],
                Some("usage has run out"),
            ),
            (&allowed, vec![free.clone(), OVERAGE.into(), RESULT.into()], None),
            (&plan, vec![free], Some("without answering")),
        ] {
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            let got = said(config, &lines).await.err();
            match refused {
                Some(words) => assert!(got.as_deref().is_some_and(|m| m.contains(words)), "{got:?}"),
                None => assert_eq!(got, None),
            }
        }
    }

    #[tokio::test]
    async fn a_refusal_says_why() {
        let line = r#"{"type":"result","subtype":"error_max_budget_usd","is_error":true,"total_cost_usd":0.05,"usage":{}}"#;
        let why = said(&Config::default(), &[line]).await.unwrap_err();
        assert!(why.contains("error_max_budget_usd"), "{why}");
    }
}
