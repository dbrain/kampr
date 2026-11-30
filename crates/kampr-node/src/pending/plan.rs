use super::{Pending, Screen, is_rule, numbered, unbox, visible};
use crate::sessions::SessionNode;
use kampr_core::provider::Input;
use kampr_core::registry::Source;
use kampr_core::wire::{PendingKind, PendingOption};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;

const ASKS: &str = "Claude has written up a plan";
const FOOTER: &str = "to edit in";
const APPROVES: &str = "shift+tab to approve";
const APPROVE: &str = "Yes, with this feedback";
const ID: &str = "screen-plan-";
const SAY: &str = "Tell Claude what to change";
const EDGE: char = '╌';
pub const GONE: &str = "the plan is no longer on the screen to answer";
const LOOK: Duration = Duration::from_millis(50);
const PATIENCE: Duration = Duration::from_secs(4);

/// Claude's plan dialog, named as one: what the screen still shows of the plan, the file the rest
/// is in, and a last answer that takes words (#705).
pub(super) fn named(mut found: Pending, screen: &str) -> Pending {
    if !found.question.starts_with(ASKS) {
        return found;
    }
    for option in &mut found.options {
        option.detail = None;
    }
    let taught = screen.contains(APPROVES);
    if let Some(last) = found.options.last_mut().filter(|o| taught || o.label == SAY) {
        last.label = SAY.to_string();
        last.text = true;
    }
    if let Some(key) = found.options.len().checked_add(1).filter(|_| taught) {
        found.options.push(PendingOption {
            key: key.to_string(),
            label: APPROVE.to_string(),
            detail: None,
            chosen: false,
            text: true,
        });
    }
    found.header = Some("Plan".into());
    found.kind = Some(PendingKind::Plan);
    found.context = drawn(screen);
    found.file = file(screen);
    found
}

/// The plan itself where its file is this machine's to read, in place of what the screen drew of it.
pub fn filled(mut found: Pending, home: &Path) -> Pending {
    if found.kind != Some(PendingKind::Plan) {
        return found;
    }
    if let Some(text) = found.file.as_deref().and_then(|file| read(file, home)) {
        found.context = Some(text);
    }
    found.id = Some(id(&found));
    found
}

/// One plan's own id, so a press meant for it cannot approve the one Claude wrote after it. The
/// terminal may re-wrap the plan without changing it.
fn id(found: &Pending) -> String {
    let mut hash = std::hash::DefaultHasher::new();
    found.file.hash(&mut hash);
    squeezed(found.context.as_deref().unwrap_or_default()).hash(&mut hash);
    format!("{ID}{:016x}", hash.finish())
}

pub fn names(id: &str) -> bool {
    id.starts_with(ID)
}

/// Only out of Claude's own plans directory: the name came off a screen, and a program can draw
/// any path it likes there.
fn read(named: &str, home: &Path) -> Option<String> {
    let plans = home.join(".claude").join("plans").canonicalize().ok()?;
    let path = match named.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(named),
    };
    let path = path.canonicalize().ok().filter(|p| p.starts_with(&plans))?;
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| crate::hooks::plan_text(text))
}

/// The path under the options, which a narrow pane cuts anywhere (#705).
fn file(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let at = lines.iter().rposition(|l| l.contains(FOOTER))?;
    let footer: String = lines[at..].iter().map(|l| l.trim()).collect();
    let path = footer.split_once('·')?.1.trim_start();
    Some(format!("{}.md", path.split_once(".md")?.0))
}

/// What of the plan is on the screen, kept in its own columns. The edge above it has scrolled off
/// when the plan is taller than the pane.
fn drawn(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let edge = |l: &&str| l.trim().chars().count() > 8 && l.trim().chars().all(|c| c == EDGE);
    let end = lines.iter().rposition(edge)?;
    let top = lines[..end].iter().rposition(edge);
    let from = top.map_or(0, |top| top + 1);
    let text = lines[from..end].join("\n");
    if text.trim().is_empty() {
        return None;
    }
    let cut = match top {
        Some(_) => "",
        None => "…\n",
    };
    Some(format!("```\n{cut}{}\n```", text.trim_matches('\n')))
}

/// The answer's row: whether the cursor is on it, and everything drawn in it.
fn row(screen: &str, key: &str) -> Option<(bool, String)> {
    let lines: Vec<&str> = screen.lines().collect();
    let is = |l: &&str| numbered(&unbox(l)).is_some_and(|o| o.key == key);
    let at = lines.iter().rposition(is)?;
    let held: Vec<&str> = lines[at..]
        .iter()
        .take_while(|l| !l.trim_start().starts_with("shift+tab") && !is_rule(l) && !l.trim().is_empty())
        .copied()
        .collect();
    Some((lines[at].trim_start().starts_with('❯'), squeezed(&held.concat())))
}

fn squeezed(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The answer's row, and the key that submits what is typed in it: the plan is sent back with the
/// words, or approved with them by the answer Claude draws as a hint under that row (#709).
fn typed_in(screen: &str, key: &str) -> Option<(String, &'static str)> {
    if row(screen, key).is_some() {
        return Some((key.to_string(), "\r"));
    }
    let above = key.parse::<usize>().ok()?.checked_sub(1)?.to_string();
    row(screen, &above).map(|_| (above, "\x1b[Z"))
}

/// Answers the plan with words.
///
/// The three writes are three steps, each taken once the screen shows the one before: run together
/// the digit and the words are dropped and the Enter approves the plan (#706).
pub async fn say(session: &SessionNode, local: &str, key: &str, words: &str) -> Result<(), String> {
    let screen = Screen::of(session, local);
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let standing = visible(&screen, local).await.ok_or(GONE)?;
    let (key, submit) = typed_in(&standing, key).ok_or(GONE)?;
    let key = key.as_str();
    let (focused, held) = row(&standing, key).ok_or(GONE)?;
    if !held.ends_with(&squeezed(SAY)) {
        return Err("somebody is already typing an answer to this plan at the pane".into());
    }
    let write = async |bytes: &str| {
        session
            .registry
            .write(local, Input::Bytes(bytes.as_bytes().to_vec()), Source::Reply)
            .await
            .map_err(|e| e.to_string())
    };
    if !focused {
        write(key).await?;
        until(&screen, local, key, |focused, _| focused).await?;
    }
    write(&words).await?;
    let all = squeezed(&words);
    let tail: String = all.chars().skip(all.chars().count().saturating_sub(12)).collect();
    until(&screen, local, key, |focused, held| {
        focused && held.ends_with(&tail)
    })
    .await?;
    write(submit).await
}

async fn until(
    screen: &Screen,
    local: &str,
    key: &str,
    shows: impl Fn(bool, &str) -> bool,
) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while tokio::time::Instant::now() < deadline {
        let text = visible(screen, local).await.ok_or(GONE)?;
        let (focused, held) = row(&text, key).ok_or(GONE)?;
        if shows(focused, &held) {
            return Ok(());
        }
        tokio::time::sleep(LOOK).await;
    }
    Err("the plan's dialog did not take the words, so nothing was submitted".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("tests/fixtures/dialogs/{name}.txt")).expect("a captured dialog")
    }

    fn asked(screen: &str) -> Pending {
        super::super::detect_for(Some("claude"), screen).expect("a dialog")
    }

    #[test]
    fn the_plan_dialog_is_a_plan_with_its_answers_and_its_file() {
        for (name, file) in [
            (
                "claude-plan",
                "~/.claude/plans/make-a-plan-with-kind-gray-of-1948afd5-e1a7-421b-9e93-07593a3ed710.md",
            ),
            (
                "claude-plan-narrow",
                "~/.claude/plans/make-a-plan-with-indexed-sifakis-of-e18c68c0-aea5-4854-b7fe-b80c46ab9c7a.md",
            ),
        ] {
            let found = asked(&fixture(name));
            assert_eq!(found.kind, Some(PendingKind::Plan), "{name}");
            assert_eq!(found.header.as_deref(), Some("Plan"), "{name}");
            assert_eq!(
                found.question,
                "Claude has written up a plan and is ready to execute. Would you like to proceed?",
                "{name}"
            );
            let options: Vec<_> = found
                .options
                .iter()
                .map(|o| (o.key.as_str(), o.label.as_str(), o.text, o.detail.as_deref()))
                .collect();
            assert_eq!(
                options,
                [
                    ("1", "Yes, and use auto mode", false, None),
                    ("2", "Yes, manually approve edits", false, None),
                    ("3", SAY, true, None),
                    ("4", APPROVE, true, None),
                ],
                "{name}"
            );
            assert_eq!(found.file.as_deref(), Some(file), "{name}");
            let context = found.context.expect("the plan the screen draws");
            assert!(
                context.starts_with("```\n Plan: Add hello.txt"),
                "{name}: {context}"
            );
            assert!(
                !context.contains('╌') && !context.contains("Ready to code"),
                "{name}: {context}"
            );
        }
    }

    #[test]
    fn a_plan_taller_than_the_pane_says_its_top_is_missing() {
        let whole = fixture("claude-plan-narrow");
        let clipped = &whole[whole.find(" 2. Write the single").unwrap()..];
        let context = asked(clipped).context.expect("what is left of it");
        assert!(
            context.starts_with("```\n…\n 2. Write the single line"),
            "{context}"
        );
    }

    #[test]
    fn the_file_is_read_and_only_out_of_claudes_own_plans() {
        let home = tempfile::tempdir().unwrap();
        let plans = home.path().join(".claude/plans");
        std::fs::create_dir_all(&plans).unwrap();
        std::fs::write(plans.join("a.md"), "# The plan\n").unwrap();
        std::fs::write(home.path().join("secret.md"), "no").unwrap();
        std::os::unix::fs::symlink(home.path().join("secret.md"), plans.join("link.md")).unwrap();
        for (named, want) in [
            ("~/.claude/plans/a.md", Some("# The plan")),
            ("~/.claude/plans/../../secret.md", None),
            ("~/.claude/plans/link.md", None),
            ("~/secret.md", None),
            ("~/.claude/plans/gone.md", None),
        ] {
            assert_eq!(read(named, home.path()).as_deref(), want, "{named}");
        }
    }

    #[test]
    fn a_permission_dialog_is_not_a_plan() {
        let found = asked(&fixture("claude-single"));
        assert_eq!((found.kind, found.file, found.context), (None, None, None));
    }
}
