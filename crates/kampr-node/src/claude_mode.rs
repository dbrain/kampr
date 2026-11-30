use kampr_core::conversation::control::{Control, ControlKind, ControlOption};
use kampr_core::provider::Input;
use kampr_core::registry::{PaneRegistry, Source};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

pub const CONTROL: &str = "mode";
pub const BYPASS: &str = "bypassPermissions";

/// A permission mode, what it is called, and what Claude's footer says while it is on (#710).
const MODES: [(&str, &str, &str); 6] = [
    ("default", "Manual", "manual mode on"),
    ("acceptEdits", "Accept edits", "accept edits on"),
    ("plan", "Plan", "plan mode on"),
    ("auto", "Auto", "auto mode on"),
    (BYPASS, "Bypass permissions", "bypass permissions on"),
    ("dontAsk", "Don't ask", "don't ask on"),
];
const STRICTEST_FIRST: [&str; 6] = ["plan", "dontAsk", "default", "acceptEdits", "auto", BYPASS];
/// The order shift+tab takes them in (#714). Bypass and auto are in it only where they are offered,
/// and nothing goes back to `dontAsk`, which is followed by `default`.
const CYCLE: [&str; 5] = ["default", "acceptEdits", "plan", BYPASS, "auto"];

pub enum Standing {
    Rest,
    Working,
    Asking,
}

const NEXT: &str = "\x1b[Z";
const ROWS: usize = 8;
const LOOK: Duration = Duration::from_millis(50);
const PATIENCE: Duration = Duration::from_secs(2);

/// The mode the footer under Claude's box says it is in.
pub fn shown<S: AsRef<str>>(rows: &[S]) -> Option<&'static str> {
    rows.iter()
        .map(|row| row.as_ref().trim())
        .filter(|row| !row.is_empty())
        .rev()
        .take(ROWS)
        .filter_map(|row| row.strip_prefix(['⏵', '⏸']))
        .find_map(|row| {
            let said = row.trim_start_matches('⏵').trim_start();
            MODES
                .iter()
                .find(|(.., footer)| said.starts_with(footer))
                .map(|(mode, ..)| *mode)
        })
}

/// What a terminal's Claude can be moved to. Bypass is in its cycle only where it was started with
/// it, and nothing else is ever offered that did not come off the footer.
pub fn control(mode: &str, bypass: bool) -> Control {
    let offered = |m: &str| match m {
        BYPASS => bypass || mode == BYPASS,
        "dontAsk" => mode == "dontAsk",
        _ => true,
    };
    Control {
        id: CONTROL.into(),
        label: "Permission mode".into(),
        kind: ControlKind::Choice,
        value: Some(Value::String(mode.into())),
        options: MODES
            .iter()
            .filter(|(m, ..)| offered(m))
            .map(|(m, label, _)| ControlOption {
                value: (*m).into(),
                label: (*label).into(),
                detail: None,
            })
            .collect(),
        group: Some("session".into()),
        confirm: None,
    }
}

/// A running turn acts in every mode it is moved through.
fn looser_on_the_way(start: &str, at: &str, to: &str, bypass: bool) -> Option<&'static str> {
    let rank = |mode: &str| STRICTEST_FIRST.iter().position(|m| *m == mode);
    let most = rank(start).max(rank(to));
    let at = CYCLE.iter().position(|m| *m == at);
    CYCLE
        .iter()
        .cycle()
        .skip(at.map_or(0, |at| at + 1))
        .take(CYCLE.len())
        .take_while(|m| **m != to)
        .find(|m| rank(m) > most && (bypass || **m != BYPASS))
        .copied()
}

/// Moves Claude to a mode the way its own keyboard does, one step of its cycle at a time, each read
/// off the footer before the next. `standing` is asked before every key what the pane is at, since a
/// dialog that opens on the way takes the key for its own.
pub async fn set(
    panes: &Arc<PaneRegistry>,
    local: &str,
    wanted: &str,
    bypass: bool,
    standing: impl Fn() -> Standing,
) -> Result<(), String> {
    let (wanted, label, _) = MODES
        .iter()
        .find(|(mode, ..)| *mode == wanted)
        .ok_or("that is not one of Claude's permission modes")?;
    let read = || panes.screen(local).and_then(|s| shown(&s.rows));
    let start = read().ok_or("Claude's permission mode is not on the screen to change")?;
    let mut at = start;
    let mut steps = 0;
    while at != *wanted {
        match standing() {
            Standing::Asking => return Err("answer what Claude is asking first".into()),
            Standing::Working => {
                if let Some(looser) = looser_on_the_way(start, at, wanted, bypass) {
                    return Err(format!(
                        "Claude passes through {} on the way, so this waits for the turn to end",
                        named(looser)
                    ));
                }
            }
            Standing::Rest => {}
        }
        let press = Input::Bytes(NEXT.as_bytes().to_vec());
        panes
            .write(local, press, Source::Reply)
            .await
            .map_err(|e| format!("{e:#}"))?;
        let deadline = tokio::time::Instant::now() + PATIENCE;
        at = loop {
            match read() {
                Some(now) if now != at => break now,
                _ if tokio::time::Instant::now() >= deadline => {
                    return Err(format!("Claude did not leave {}", named(at)));
                }
                _ => tokio::time::sleep(LOOK).await,
            }
        };
        steps += 1;
        // Nothing goes back to `dontAsk`, so a walk from it is never round to where it began.
        if at == start || steps > CYCLE.len() {
            return Err(format!("this Claude does not offer {label}"));
        }
    }
    Ok(())
}

fn named(mode: &str) -> &'static str {
    MODES
        .iter()
        .find(|(m, ..)| *m == mode)
        .map_or("its mode", |(_, label, _)| label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_is_moved_through_nothing_looser_than_where_it_starts_and_ends() {
        for (from, to, bypass, want) in [
            ("auto", "plan", true, None),
            ("auto", "default", true, None),
            ("default", "acceptEdits", true, None),
            ("acceptEdits", "plan", true, None),
            ("default", "auto", false, None),
            ("plan", "auto", false, None),
            ("dontAsk", "default", true, None),
            (BYPASS, "plan", true, None),
            ("auto", BYPASS, true, None),
            ("default", "auto", true, Some(BYPASS)),
            ("plan", "auto", true, Some(BYPASS)),
            ("default", "plan", false, Some("acceptEdits")),
            ("dontAsk", "plan", false, Some("default")),
            ("plan", "default", false, Some("auto")),
            ("plan", "acceptEdits", true, Some(BYPASS)),
            ("acceptEdits", "default", false, Some("auto")),
        ] {
            assert_eq!(
                looser_on_the_way(from, from, to, bypass),
                want,
                "{from} to {to}, {bypass}"
            );
        }
    }

    #[test]
    fn the_footer_says_the_mode_and_nothing_else_does() {
        for (rows, want) in [
            (
                vec!["❯ ", "────", "  ⏵⏵ auto mode on (shift+tab to cycle)"],
                Some("auto"),
            ),
            (
                vec!["  ⏵⏵ accept edits on · esc to interrupt"],
                Some("acceptEdits"),
            ),
            (
                vec!["  ⏸ plan mode on (shift+tab to cycle)", "", ""],
                Some("plan"),
            ),
            (vec!["  ⏸ manual mode on"], Some("default")),
            (
                vec!["  ⏵⏵ bypass permissions on (shift+tab to cycle)"],
                Some(BYPASS),
            ),
            (vec!["● I left plan mode on for you", "❯ "], None),
            (vec!["  ⏸ paused"], None),
        ] {
            assert_eq!(shown(&rows), want, "{rows:?}");
        }
    }
}
