//! Pull requests watched with nobody looking (docs/38 §6).

use super::Engine;
use super::fact::Fact;
use crate::state::Node;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::time::Instant;

/// What GitHub asks to be left between two looks at a feed.
const LOOK: Duration = Duration::from_secs(60);
/// Checks that fail are in no feed.
const REGARDLESS: Duration = Duration::from_secs(600);
/// An organisation newly let in brings everything that ever happened there.
const NEWS_FOR: i64 = 3 * 86_400;

impl Engine {
    fn listens(&self) -> (bool, bool) {
        let now = kampr_auth::now();
        self.store.read(|kept| {
            let live = kept
                .rules
                .iter()
                .filter(|r| r.enabled && !r.over(now) && (r.builtin || !kept.paused));
            let of: Vec<_> = live
                .filter(|r| r.on.iter().any(|on| on.starts_with("pr.")))
                .collect();
            (!of.is_empty(), of.iter().any(|r| r.does()))
        })
    }

    /// Whether anybody would hear of it, or anything be done.
    async fn wanted(&self, node: &Node) -> bool {
        let (listens, does) = self.listens();
        listens && node.prs.is_able(node) && (does || node.push.heard(node.auth.store()).await)
    }

    fn read(self: &Arc<Self>, node: &Arc<Node>, read: Vec<(String, Vec<Fact>)>) {
        let now = kampr_auth::now();
        for (account, facts) in read {
            let keys: Vec<String> = facts.iter().map(|fact| fact.key.clone()).collect();
            let news = self.store.change(|kept| Ok(kept.news(&account, &keys, now)));
            let news = news.unwrap_or_else(|why| {
                tracing::error!(why, "news of pull requests was not acted on");
                Vec::new()
            });
            for fact in facts {
                if news.contains(&fact.key) && fact.at > now - NEWS_FOR {
                    self.happened(node, fact);
                }
            }
        }
    }
}

pub(crate) async fn follow(weak: Weak<Node>) {
    let Some((mut reads, mut rules)) = weak
        .upgrade()
        .map(|node| (node.prs.subscribe(), node.auto.subscribe()))
    else {
        return;
    };
    let mut asked: Option<Instant> = None;
    loop {
        tokio::select! {
            read = reads.changed() => {
                if read.is_err() { return }
                let Some(node) = weak.upgrade() else { return };
                asked = Some(Instant::now());
                let read = node.prs.happened(&node.herd()).await;
                node.auto.read(&node, read);
                continue;
            }
            moved = rules.changed() => if moved.is_err() { return },
            () = tokio::time::sleep(LOOK) => {}
        }
        let Some(node) = weak.upgrade() else { return };
        if !node.auto.wanted(&node).await {
            continue;
        }
        let due = asked.is_none_or(|at| at.elapsed() >= REGARDLESS);
        if due || node.prs.has_news(&node).await {
            asked = Some(Instant::now());
            node.prs.list(&node, true).await;
        }
    }
}
