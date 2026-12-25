//! docs/36 at this desk: rows that keep their places, visits, the line at the foot of the sidebar
//! and one title a pane.

use crate::filters::Desk;
use crate::shell::{Conn, node, pane};
use crossterm::event::{KeyCode, KeyModifiers};
use serde_json::{Value, json};

const DAY: i64 = 86_400;

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_secs() as i64
}

fn stamp(at: i64) -> String {
    let (days, rest) = (at.div_euclid(DAY), at.rem_euclid(DAY));
    let (z, h) = (days + 719_468, rest / 3600);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{h:02}:{:02}:{:02}Z",
        rest / 60 % 60,
        rest % 60
    )
}

fn agent(name: &str, status: &str, created: i64, changed: i64) -> Value {
    let mut entry = pane(&format!("01JNODE/w1:{name}"), "alpha", Some("claude"), status);
    entry["label"] = json!(name);
    entry["tab_id"] = json!(format!("01JNODE/w1:{name}-tab"));
    entry["created_unix"] = json!(created);
    entry["updated_at"] = json!(stamp(changed));
    entry
}

fn nodes() -> Value {
    json!([node("01JNODE", "comingclean", true)])
}

fn hello(conn: &Conn, role: &str, keeps: bool) {
    conn.send(json!({
        "t": "hello", "protocol": 1, "node_id": "01JNODE", "node_name": "comingclean",
        "build": "0.1.199", "role": role, "caps": { "manage": true, "herd.visits": keeps }
    }));
}

/// Four sessions, oldest yewst `oak`, `elm`, `ash`, `yew`, the last of them idle for days.
fn herd(elm: &str) -> Value {
    let at = now();
    json!([
        agent("ash", "idle", at - 2 * DAY, at - 60),
        agent("elm", elm, at - 3 * DAY, at - 30),
        agent("yew", "idle", at - DAY, at - 9 * DAY),
        agent("oak", "working", at - 4 * DAY, at - 60),
    ])
}

fn send_herd(desk: &Desk, panes: Value) {
    desk.conn
        .send(json!({ "t": "herd", "nodes": nodes(), "panes": panes }));
}

fn places(desk: &mut Desk) -> Vec<String> {
    let names = ["oak", "elm", "ash", "yew", "Gone quiet"];
    desk.sidebar()
        .lines()
        .rev()
        .skip(1)
        .filter_map(|line| names.iter().find(|name| line.contains(*name)))
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

fn mark_of(desk: &mut Desk, name: &str) -> String {
    let sidebar = desk.sidebar();
    let row = sidebar.lines().find(|l| l.contains(name)).expect("its row");
    row.chars().take(3).collect()
}

async fn listed(desk: &mut Desk, name: &str) {
    for _ in 0..200 {
        desk.absorb();
        if desk.sidebar().contains(name) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("{name} is not listed:\n{}", desk.sidebar());
}

async fn visited(desk: &mut Desk) -> Vec<String> {
    desk.ops()
        .await
        .iter()
        .filter(|op| op["op"] == "herd.visit")
        .map(|op| op["at"].as_str().unwrap().rsplit(':').next().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_change_of_status_changes_a_sessions_mark_and_never_its_place() {
    let mut desk = Desk::start(nodes(), herd("idle"), None).await;
    let before = places(&mut desk);
    assert_eq!(before.len(), 4, "{}", desk.sidebar());
    assert_eq!(before.last().unwrap(), "Gone quiet", "{}", desk.sidebar());
    let mark = mark_of(&mut desk, "elm");
    for status in ["working", "blocked", "done", "idle"] {
        send_herd(&desk, herd(status));
        desk.heard_herd().await;
        assert_eq!(places(&mut desk), before, "{status}:\n{}", desk.sidebar());
        assert_eq!(mark_of(&mut desk, "elm") == mark, status == "idle", "{status}");
    }
}

#[tokio::test]
async fn a_title_starts_with_the_session_and_its_tabs_come_after() {
    let mut desk = Desk::start(nodes(), herd("idle"), None).await;
    desk.click(" ash");
    desk.screen();
    let tabs = desk.app.layout.tabs.clone();
    assert!(tabs.len() > 1, "{}", desk.screen());
    let title = desk.screen().lines().next().unwrap().to_string();
    let name = title.find("ash").expect("the session's name");
    let name = title[..name].chars().count() as u16;
    assert!(tabs.iter().all(|(_, rect)| rect.x > name), "{title}");
}

#[tokio::test]
async fn the_quiet_ones_are_a_count_until_a_click_and_the_view_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desk::start(nodes(), herd("idle"), Some(dir.path())).await;
    assert!(!desk.sidebar().contains("yew"), "{}", desk.sidebar());
    desk.click("Gone quiet");
    assert!(desk.sidebar().contains("yew"), "{}", desk.sidebar());
    desk.click("Gone quiet");
    assert!(!desk.sidebar().contains("yew"), "{}", desk.sidebar());

    assert!(!desk.sidebar().contains("◆ comingclean"), "{}", desk.sidebar());
    desk.click("machines");
    assert!(desk.sidebar().contains("◆ comingclean"), "{}", desk.sidebar());
    desk.reopen(dir.path());
    assert!(desk.sidebar().contains("◆ comingclean"), "{}", desk.sidebar());
}

#[tokio::test]
async fn opening_leaving_and_detaching_are_visits_where_the_hub_keeps_them() {
    for (role, keeps, want) in [
        ("full", true, vec!["yewst", "ash", "ash"]),
        ("full", false, vec![]),
        ("readonly", true, vec![]),
    ] {
        let mut desk = Desk::start(nodes(), herd("idle"), None).await;
        hello(&desk.conn, role, keeps);
        send_herd(&desk, herd("idle"));
        desk.heard_herd().await;
        let yewst = desk
            .app
            .focused()
            .unwrap()
            .rsplit(':')
            .next()
            .unwrap()
            .to_string();
        assert_ne!(yewst, "ash");
        visited(&mut desk).await;
        desk.click(" ash");
        desk.prefix('q');
        let want: Vec<&str> = want
            .into_iter()
            .map(|w| if w == "yewst" { yewst.as_str() } else { w })
            .collect();
        assert_eq!(visited(&mut desk).await, want, "{role}, kept: {keeps}");
    }
}

#[tokio::test]
async fn a_visit_on_another_device_makes_a_regular_of_it_here() {
    let mut desk = Desk::start(nodes(), herd("idle"), None).await;
    hello(&desk.conn, "full", true);
    send_herd(&desk, herd("idle"));
    desk.conn
        .send(json!({ "t": "visits", "at": { "01JNODE/w1:yew": now() } }));
    listed(&mut desk, "yew").await;
    assert_eq!(places(&mut desk)[..2], ["oak", "yew"], "{}", desk.sidebar());
}

#[tokio::test]
async fn a_night_away_and_a_session_opened_after_it_leave_the_regulars_as_they_were() {
    let night = now() - 10 * 3600;
    let names = ["oak", "elm", "ash", "yew"];
    let all = |at: i64| -> serde_json::Map<String, Value> {
        let told = names.iter().map(|n| (format!("01JNODE/w1:{n}"), json!(at)));
        told.collect()
    };
    let regulars = |desk: &mut Desk, how: &str| {
        assert_eq!(places(desk), names, "{how}:\n{}", desk.sidebar());
        assert!(
            !desk.sidebar().contains("Moved since"),
            "{how}:\n{}",
            desk.sidebar()
        );
    };

    // The first session opens before the hub has said when anything was last looked at.
    let mut desk = Desk::start(nodes(), herd("idle"), None).await;
    hello(&desk.conn, "full", true);
    send_herd(&desk, herd("idle"));
    desk.conn
        .send(json!({ "t": "visits", "at": all(night), "rests": [] }));
    listed(&mut desk, "yew").await;
    regulars(&mut desk, "kept by the hub");
    desk.click(" ash");
    regulars(&mut desk, "and one more opened");

    let dir = tempfile::tempdir().unwrap();
    let mut desk = Desk::start(nodes(), herd("idle"), Some(dir.path())).await;
    let kept = std::fs::read_to_string(dir.path().join("tui.toml")).unwrap();
    let origin = kept.lines().find(|l| l.starts_with("[visited.")).unwrap();
    let lines: String = all(night)
        .iter()
        .map(|(id, at)| format!("{id:?} = {at}\n"))
        .collect();
    std::fs::write(dir.path().join("tui.toml"), format!("{origin}\n{lines}")).unwrap();
    desk.reopen(dir.path());
    desk.click(" ash");
    regulars(&mut desk, "kept by the device");
}

#[tokio::test]
async fn the_foot_of_the_sidebar_says_the_newest_change_and_opens_what_happened() {
    let mut desk = Desk::start(nodes(), herd("blocked"), None).await;
    let foot = |desk: &mut Desk| desk.sidebar().lines().last().unwrap().to_string();
    desk.click(" oak");
    assert!(foot(&mut desk).contains("elm needs you"), "{}", desk.sidebar());
    desk.click("elm needs you");
    let page = desk.screen();
    assert!(page.contains("What happened"), "{page}");
    assert!(
        desk.sidebar().contains("oak"),
        "beside the list, not over it:\n{page}"
    );
}

#[tokio::test]
async fn a_program_that_is_no_known_agent_is_heard_when_it_asks() {
    let mut entries = herd("idle");
    let asker = entries.as_array_mut().unwrap().iter_mut();
    for entry in asker.filter(|e| e["label"] == "elm") {
        entry["agent"] = Value::Null;
        entry["agent_status"] = json!("blocked");
    }
    let mut desk = Desk::start(nodes(), entries, None).await;
    desk.click(" oak");
    let foot = desk.sidebar().lines().last().unwrap().to_string();
    assert!(foot.contains("elm · bash needs you"), "{}", desk.sidebar());
    desk.click("bash needs you");
    let page = desk.screen();
    assert!(
        page.lines()
            .any(|l| l.contains("▸ elm") && l.trim_end().ends_with("· needs you")),
        "{page}"
    );
}

#[tokio::test]
async fn an_agents_approval_is_answered_from_what_happened() {
    let mut desk = Desk::start(nodes(), herd("idle"), None).await;
    desk.conn.send(json!({ "t": "approvals", "items": [
        { "id": "01JWAIT", "grant": "Claude on dev", "session": "~/dev/kampr", "action": "start",
          "node": "01JNODE", "cwd": "~/dev", "summary": "cargo test", "state": "pending",
          "at": now(), "expires_at": now() + 300 }
    ] }));
    desk.shows("asks").await;
    desk.prefix('B');
    let page = desk.screen();
    assert!(page.contains("cargo test"), "{page}");
    desk.conn.heard().await;
    desk.hit(KeyCode::Char('1'), KeyModifiers::NONE);
    let sent = desk.conn.heard().await;
    let want = json!({ "t": "approve", "id": "01JWAIT", "decision": "allow" });
    assert!(sent.contains(&want), "{sent:?}");
}
