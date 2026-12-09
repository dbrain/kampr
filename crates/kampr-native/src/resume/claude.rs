//! The command that brings back a Claude a session was running (docs/25, "Harnesses we already know
//! how to resume"): its conversation by id, with the flags that decide what it may do and where.

/// Carried as they were. Anything else is dropped with its value: a prompt would be sent again, and
/// `--resume`, `--continue`, `--session-id` or `--fork-session` would name another conversation.
const SWITCHES: &[&str] = &[
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--strict-mcp-config",
    "--ide",
    "--chrome",
    "--no-chrome",
    "--verbose",
];
const VALUED: &[&str] = &[
    "--permission-mode",
    "--model",
    "--fallback-model",
    "--settings",
    "--setting-sources",
    "--agent",
];
/// Variadic in Claude's own parser, which takes every word up to the next flag.
const LISTS: &[&str] = &[
    "--add-dir",
    "--mcp-config",
    "--plugin-dir",
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--disallowed-tools",
];

/// `None` for a print run, which has no conversation to come back to.
pub(crate) fn resume_argv(argv: &[String], session: &str) -> Option<Vec<String>> {
    let named = argv
        .iter()
        .take(2)
        .position(|a| stem(a) == kampr_journal::claude::AGENT);
    let (program, rest) = match named {
        Some(at) => (argv[at].clone(), &argv[at + 1..]),
        None => ("claude".to_string(), argv.get(1..).unwrap_or_default()),
    };
    let mut out = vec![program, "--resume".to_string(), session.to_string()];
    let mut args = rest.iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, _)) if flag.starts_with("--") => (flag, true),
            _ => (arg.as_str(), false),
        };
        if flag == "-p" || flag == "--print" {
            return None;
        }
        if SWITCHES.contains(&flag) {
            out.push(arg.clone());
        } else if VALUED.contains(&flag) {
            out.push(arg.clone());
            if !inline {
                out.extend(args.next().cloned());
            }
        } else if LISTS.contains(&flag) {
            out.push(arg.clone());
            while !inline && let Some(value) = args.next_if(|v| !v.starts_with('-')) {
                out.push(value.clone());
            }
        }
    }
    Some(out)
}

/// As `kampr_journal::process` matches a harness: Claude's installer links `claude` to
/// `versions/2.1.308`.
fn stem(arg: &str) -> &str {
    let base = arg.rsplit('/').next().unwrap_or(arg);
    base.split_once('.').map_or(base, |(stem, _)| stem)
}

#[cfg(test)]
mod tests {
    use super::resume_argv;

    fn words(line: &str) -> Vec<String> {
        line.split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn a_resume_names_the_conversation_and_keeps_only_the_flags_that_govern_it() {
        for (ran, resumed) in [
            ("claude", "claude --resume S"),
            (
                "claude --dangerously-skip-permissions",
                "claude --resume S --dangerously-skip-permissions",
            ),
            (
                "/home/u/.local/bin/claude --model opus fix-the-test",
                "/home/u/.local/bin/claude --resume S --model opus",
            ),
            (
                "claude --model=opus --permission-mode plan",
                "claude --resume S --model=opus --permission-mode plan",
            ),
            ("claude --resume OLD --verbose", "claude --resume S --verbose"),
            ("claude -r OLD", "claude --resume S"),
            ("claude --continue --fork-session", "claude --resume S"),
            ("claude --session-id OLD --ide", "claude --resume S --ide"),
            (
                "claude --add-dir /a /b --strict-mcp-config",
                "claude --resume S --add-dir /a /b --strict-mcp-config",
            ),
            ("claude --add-dir=/a prompt", "claude --resume S --add-dir=/a"),
            ("claude --system-prompt be-terse", "claude --resume S"),
            ("claude -- --verbose", "claude --resume S"),
            ("node /opt/claude/cli.js --verbose", "claude --resume S --verbose"),
            (
                "/bin/sh /tmp/bin/claude --verbose",
                "/tmp/bin/claude --resume S --verbose",
            ),
        ] {
            assert_eq!(resume_argv(&words(ran), "S"), Some(words(resumed)), "{ran}");
        }
    }

    #[test]
    fn a_print_run_has_nothing_to_resume() {
        for ran in ["claude -p hi", "claude --print hi", "claude --model opus -p"] {
            assert_eq!(resume_argv(&words(ran), "S"), None, "{ran}");
        }
    }
}
