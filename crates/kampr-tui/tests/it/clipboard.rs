//! What a program in a pane copied, put on this terminal's own clipboard (docs/34).

use crate::rebind::launched;
use crate::shell::{absorb_until, painted};
use kampr_client::Event;
use serde_json::json;

const PANE: &str = "01JNODE/w1:p1";

#[tokio::test]
async fn what_a_program_copies_lands_here_unless_this_desk_says_no() {
    for (config, first) in [("", Some("from claude")), ("clipboard = false\n", None)] {
        let (mut app, client, conn, _dir) = launched(config).await;
        let mut events = client.events();
        let copied = |e: &Event| matches!(e, Event::Copied(_));

        conn.send(json!({ "t": "clipboard", "pane": PANE, "text": "from claude", "bytes": 11 }));
        absorb_until(&mut app, &mut events, copied).await;
        assert_eq!(app.copied(), first, "{config}");
        assert_eq!(
            painted(&mut app, 100, 20).contains("copied from comingclean"),
            first.is_some()
        );

        conn.send(json!({ "t": "clipboard", "pane": PANE, "bytes": 3_000_000 }));
        absorb_until(&mut app, &mut events, copied).await;
        assert_eq!(app.copied(), first, "{config}");
        assert_eq!(
            painted(&mut app, 100, 20).contains("too much to send"),
            first.is_some()
        );
    }
}
