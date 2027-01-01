//! What looking at a pane's process tree costs: a walk of every thread below it, so it is done once
//! where one answer does.

use super::*;

/// A Claude in a shell, drawing a line every 20 ms.
async fn busy_claude(h: &Harness, client: &mut Client) -> String {
    let claude = fake_claude(&h.work(), "busy");
    let script = std::fs::read_to_string(&claude).unwrap();
    let drawing = script.replace(
        "while :; do sleep 1; done",
        "n=0; while :; do n=$((n+1)); echo \"line $n\"; sleep 0.02; done",
    );
    assert_ne!(script, drawing);
    std::fs::write(&claude, drawing).unwrap();
    let home = h.home.as_ref().unwrap().path().display().to_string();
    let pane = client
        .create(
            &[
                "sh",
                "-c",
                &format!(
                    "{} {home} 65656565-6666-4666-8666-666666666666; :",
                    claude.display()
                ),
            ],
            json!({ "cwd": h.work().display().to_string() }),
        )
        .await;
    client
        .pane(&pane, |p| {
            p["agent"] == "claude" && p["has_conversation"] == json!(true)
        })
        .await;
    pane
}

fn walks(h: &Harness, pane: &str) -> u64 {
    let (session, local) = h.node.resolve(pane).expect("a local pane");
    session.native.as_ref().expect("a native provider").walks(&local)
}

async fn pump_for(client: &mut Client, long: Duration) {
    let until = tokio::time::Instant::now() + long;
    while let left = until.saturating_duration_since(tokio::time::Instant::now())
        && !left.is_zero()
    {
        client.pump(left).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watched_conversation_does_not_walk_its_pane_on_every_frame() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let pane = busy_claude(&h, &mut client).await;
    client
        .send(json!({ "t": "watch", "pane": pane, "conversation": true }))
        .await;
    client.reply("convo").await;
    pump_for(&mut client, Duration::from_secs(1)).await;

    let before = walks(&h, &pane);
    pump_for(&mut client, Duration::from_secs(4)).await;
    let walked = walks(&h, &pane) - before;
    assert!(
        (1..=12).contains(&walked),
        "{walked} walks in four seconds of drawing"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_herd_rebuild_walks_an_agents_pane_as_often_as_any_other() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let claude = busy_claude(&h, &mut client).await;
    let shell = client.create(&["cat"], json!({})).await;

    let before = (walks(&h, &claude), walks(&h, &shell));
    for n in 0..10 {
        let label = format!("name {n}");
        client
            .manage(json!({ "op": "rename", "at": shell, "label": label }))
            .await;
        client.pane(&shell, |p| p["label"] == label.as_str()).await;
    }
    let agents = walks(&h, &claude) - before.0;
    let others = walks(&h, &shell) - before.1;
    assert!(others >= 10, "{others} walks for ten rebuilds");
    assert!(
        agents.abs_diff(others) <= 2,
        "{agents} walks of the agent's pane and {others} of the other"
    );
}
