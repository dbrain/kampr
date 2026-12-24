use super::rows::{Pick, Row, Seen, facts, left, wrapped};
use super::{Act, Admin, Asked};
use kampr_client::admin::{AuditEntry, Change, Grant, GrantRule};
use kampr_core::wire::{Approval, Decision};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use serde_json::Value;

const RECENT: usize = 5;

const MODES: [(&str, char, &str, &str); 4] = [
    (
        "ask_new",
        'f',
        "ask for new places",
        "Asks the first time it runs in a folder on a machine, then remembers.",
    ),
    (
        "ask_each",
        'e',
        "ask every time",
        "Asks for every run, every keystroke into a pane it did not start, and every other change.",
    ),
    (
        "read_only",
        'v',
        "look only",
        "Reads the herd. Every change is refused, its own runs included.",
    ),
    (
        "yolo",
        'w',
        "allow everything",
        "Allowed without asking. Still recorded, and revocable from here.",
    ),
];

pub(super) fn rows(admin: &Admin, seen: &Seen<'_>) -> Vec<Row> {
    let mut rows: Vec<Row> = crate::app::outstanding(&seen.state.approvals, seen.now)
        .map(|approval| asking(approval, seen))
        .collect();
    let Some(grants) = admin.grants.here() else {
        rows.extend(Row::absent(&admin.grants, seen));
        return rows;
    };
    if grants.is_empty() {
        rows.push(Row::note("No agent has been granted this herd yet.", seen));
        rows.push(Row::note(
            "Install Kampr MCP into Claude from a machine's menu, or run this where the agent runs:",
            seen,
        ));
        rows.push(copied("claude mcp add --scope user kampr -- kampr mcp", seen));
    }
    for grant in grants {
        rows.extend(granted(admin, grant, seen));
    }
    rows
}

fn copied(command: &str, seen: &Seen<'_>) -> Row {
    Row::text(wrapped(command, seen.theme.text, seen)).picks(vec![Pick::new(
        'c',
        "copy the command",
        Act::Copy(command.into()),
    )])
}

fn asking(approval: &Approval, seen: &Seen<'_>) -> Row {
    let place = facts([Some(seen.machine(&approval.node)), approval.cwd.clone()]);
    let mut lines = wrapped(&approval.summary, seen.theme.text, seen);
    lines.insert(
        0,
        Line::from(vec![
            Span::styled("? ", Style::default().fg(seen.theme.blocked)),
            Span::styled(
                format!("{} asks to", approval.asker()),
                Style::default().fg(seen.theme.accent),
            ),
        ]),
    );
    lines.extend(wrapped(&place, seen.theme.dim, seen));
    if let Some(also) = &approval.also {
        let place = facts([Some(seen.machine(&also.node)), also.cwd.clone()]);
        lines.extend(wrapped(
            &format!("and {} {place}", also.action),
            seen.theme.dim,
            seen,
        ));
    }
    let answer = |key, word, decision| Pick::new(key, word, Act::Approve(approval.id.clone(), decision));
    Row::text(lines).picks(vec![
        answer('a', "allow", Decision::Allow),
        answer('A', "always", Decision::Always),
        answer('d', "deny", Decision::Deny),
    ])
}

fn granted(admin: &Admin, grant: &Grant, seen: &Seen<'_>) -> Vec<Row> {
    let device = admin
        .devices
        .here()
        .into_iter()
        .flatten()
        .find(|d| d.id == grant.device);
    let name = device.map_or(grant.device.as_str(), |d| d.name.as_str());
    let mode = MODES.iter().find(|(id, ..)| *id == grant.mode);
    let (word, means) = mode.map_or((grant.mode.as_str(), ""), |(_, _, word, means)| (*word, *means));

    let mut picks: Vec<Pick> = MODES
        .iter()
        .filter(|(id, ..)| *id != grant.mode)
        .map(|(id, key, word, _)| {
            let change = Change::GrantMode {
                device: grant.device.clone(),
                mode: (*id).into(),
            };
            let pick = Pick::new(*key, word, Act::Change(change, format!("{name}: {word}")));
            match *id {
                "yolo" => pick.sure(format!(
                    "Let {name} do anything on any machine here without asking?"
                )),
                _ => pick,
            }
        })
        .collect();
    let activity = admin.audit.get(&grant.device);
    let entries = activity.and_then(Asked::here).map_or(&[][..], Vec::as_slice);
    let whole = admin.unfolded.contains(&grant.device);
    if entries.len() > RECENT {
        let word = if whole { "less activity" } else { "all activity" };
        picks.push(Pick::new('m', word, Act::Unfold(grant.device.clone())));
    }
    let revoke = Act::Change(
        Change::RevokeDevice(grant.device.clone()),
        format!("{name} is revoked"),
    );
    picks.push(Pick::new('x', "revoke", revoke).sure(format!(
        "Revoke {name}? Its token stops working at once, and every call it makes is refused."
    )));

    let mut rows = vec![
        Row::text(vec![Line::default()]),
        Row::named(name, word, means, seen).picks(picks),
        label("Allowed for good", seen),
    ];
    if grant.rules.is_empty() {
        rows.push(Row::note("Nothing yet. Always on an ask adds one here.", seen));
    }
    rows.extend(grant.rules.iter().map(|rule| ruled(&grant.device, rule, seen)));
    rows.push(label("Recent", seen));
    match activity {
        Some(asked) => rows.extend(Row::absent(asked, seen)),
        None => rows.push(Row::note("asking the node…", seen)),
    }
    if matches!(activity, Some(Asked::Here(entries)) if entries.is_empty()) {
        rows.push(Row::note("Nothing done yet.", seen));
    }
    let shown = if whole { entries.len() } else { RECENT };
    rows.push(Row::text(
        entries.iter().take(shown).map(|entry| did(entry, seen)).collect(),
    ));
    rows
}

fn label(text: &str, seen: &Seen<'_>) -> Row {
    Row::text(wrapped(text, seen.theme.accent, seen))
}

fn ruled(device: &str, rule: &GrantRule, seen: &Seen<'_>) -> Row {
    let node = rule
        .node
        .as_deref()
        .map_or("any machine".into(), |id| seen.machine(id));
    let what = match rule.action.as_str() {
        "start" => format!("Run in {} on {node}", rule.cwd.as_deref().unwrap_or("~")),
        "input" => format!("Type into panes on {node}"),
        "manage" => format!("Change {} on {node}", rule.cwd.as_deref().unwrap_or("things")),
        "read" => format!("Read {} on {node}", rule.cwd.as_deref().unwrap_or("files")),
        "write" => format!("Write {} on {node}", rule.cwd.as_deref().unwrap_or("files")),
        other => format!("{other} on {node}"),
    };
    let lasts = rule
        .expires_at
        .map(|at| format!("for {} more", left(at, seen.now)));
    let change = Change::DropRule {
        device: device.into(),
        rule: rule.id.clone(),
    };
    Row::text(wrapped(&facts([Some(what), lasts]), seen.theme.text, seen)).picks(vec![Pick::new(
        'x',
        "remove",
        Act::Change(change, "it will ask again".into()),
    )])
}

fn did(entry: &AuditEntry, seen: &Seen<'_>) -> Line<'static> {
    let tone = match entry.action.as_str() {
        "refused" => seen.theme.blocked,
        _ => seen.theme.dim,
    };
    let text = facts([
        crate::convo::when(&entry.at),
        Some(entry.action.clone()),
        detail(&entry.detail).or_else(|| entry.pane.clone()),
    ]);
    Line::from(Span::styled(
        crate::sidebar::elide(&text, seen.width),
        Style::default().fg(tone),
    ))
}

fn detail(detail: &Value) -> Option<String> {
    match detail {
        Value::Null => None,
        Value::String(text) => Some(text.replace('\n', " ")),
        Value::Object(fields) => Some(
            fields
                .iter()
                .filter_map(|(key, value)| Some(format!("{key} {}", self::detail(value)?)))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        other => Some(other.to_string()),
    }
}
