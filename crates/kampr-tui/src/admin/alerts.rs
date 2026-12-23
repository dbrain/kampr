use super::rows::{Pick, Row, Seen, left};
use super::{Act, Admin};
use crate::alert::Delivery;
use kampr_client::admin::{ALL_PANES, Change, PushRule};

const SNOOZE_MINUTES: i64 = 60;

pub(super) fn rows(admin: &Admin, seen: &Seen<'_>) -> Vec<Row> {
    let (delivery, delay) = seen.toast;
    let after = format!(
        "{}s after an agent off screen needs you or finishes",
        delay.as_secs()
    );
    let how = match delivery {
        Delivery::Off => "off".to_string(),
        Delivery::Terminal => format!("through this terminal, {after}"),
        Delivery::System => format!("through this desktop, {after}"),
    };
    let mut rows = vec![
        Row::fact("toasts", &how, seen),
        Row::note(
            "[toast] in tui.toml sets how, and KAMPR_TUI_TOAST for one run. A mute here holds for this device's \
             toasts, wherever it runs.",
            seen,
        ),
        Row::note(
            "Push notifications go to phones and browsers only: each turns them on under its own Notifications, and \
             keeps its own mutes.",
            seen,
        ),
    ];
    let Some(rules) = admin.rules.here() else {
        rows.push(Row::text(vec![Default::default()]));
        rows.extend(Row::absent(&admin.rules, seen));
        return rows;
    };
    rows.push(Row::head("Quiet", seen));
    rows.push(quieted("Every agent", ALL_PANES, "", rules, seen));
    let agents = seen.state.herd.panes.iter().filter(|p| p.agent.is_some());
    rows.extend(agents.map(|pane| {
        quieted(
            &crate::sidebar::row_name(pane, false),
            &pane.id,
            &seen.machine(&pane.node_id),
            rules,
            seen,
        )
    }));
    rows
}

fn quieted(name: &str, id: &str, place: &str, rules: &[PushRule], seen: &Seen<'_>) -> Row {
    let rule = rules.iter().find(|r| r.pane_id == id && r.holds(seen.now));
    let ruled = |muted, snooze_until, done: String| {
        let rule = PushRule {
            pane_id: id.into(),
            muted,
            snooze_until,
        };
        Act::Change(Change::Push(rule), done)
    };
    let mute = Pick::new('m', "mute", ruled(true, None, format!("{name}: muted")));
    let until = seen.now + SNOOZE_MINUTES * 60;
    let snooze = Pick::new(
        's',
        "snooze an hour",
        ruled(false, Some(until), format!("{name}: snoozed for an hour")),
    );
    let loud = Pick::new('u', "unmute", ruled(false, None, format!("{name}: unmuted")));
    let (now, picks) = match rule {
        None => ("".to_string(), vec![mute, snooze]),
        Some(rule) if rule.muted => ("muted".into(), vec![loud]),
        Some(rule) => {
            let until = rule.snooze_until.unwrap_or_default();
            (
                format!("snoozed for {} more", left(until, seen.now)),
                vec![loud, mute],
            )
        }
    };
    Row::named(name, &now, place, seen).picks(picks)
}
