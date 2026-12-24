//! An agent grant's policy (docs/28): a mode for what no rule covers, and rules that allow without
//! asking. Judged on the hub for every write an agent device makes, read fresh each time, so a mode
//! changed from the phone holds from the next request.

use crate::store::{Result, Store};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::path::{Component, Path};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Yolo,
    /// Asks the first time for a machine and directory, and remembers what was allowed.
    AskNew,
    AskEach,
    ReadOnly,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Yolo => "yolo",
            Self::AskNew => "ask_new",
            Self::AskEach => "ask_each",
            Self::ReadOnly => "read_only",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Yolo, Self::AskNew, Self::AskEach, Self::ReadOnly]
            .into_iter()
            .find(|m| m.as_str() == s)
    }
}

/// Reads and an agent's own runs are never judged: the first are always allowed, the second are
/// the agent's to do with as it likes, short of `read_only`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// A command started on a node.
    Start,
    /// Typing into a session somebody else started.
    Input,
    /// Any other change to the herd: closing, splitting, creating what is not a run.
    Manage,
    /// A file or directory copied off a node. Reading one is judged where watching a pane is not:
    /// what a pane shows was put there to be seen.
    Read,
    /// A file or directory copied onto a node.
    Write,
}

impl Action {
    const ALL: [Self; 5] = [Self::Start, Self::Input, Self::Manage, Self::Read, Self::Write];

    /// Whether a rule for it is about a path rather than the whole of its node.
    pub fn in_a_place(self) -> bool {
        matches!(self, Self::Start | Self::Read | Self::Write)
    }
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Input => "input",
            Self::Manage => "manage",
            Self::Read => "read",
            Self::Write => "write",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub action: Action,
    /// A node id; `None` is every node.
    pub node: Option<String>,
    /// A directory a start may be under, the path a copy may be at or under, or the repository a
    /// git op may write to; `None` is anywhere. `~` is the node's home, which is where a start
    /// that names no directory runs.
    pub cwd: Option<String>,
    pub expires_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub mode: Mode,
    pub rules: Vec<Rule>,
}

/// What an agent is trying to do, as the hub sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub action: Action,
    pub node: String,
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Ask,
    Refuse,
}

impl Policy {
    pub fn judge(&self, asked: &Asked, now: i64) -> Verdict {
        if self.mode == Mode::ReadOnly {
            return Verdict::Refuse;
        }
        if self.rules.iter().any(|r| r.covers(asked, now)) {
            return Verdict::Allow;
        }
        match self.mode {
            Mode::Yolo => Verdict::Allow,
            _ => Verdict::Ask,
        }
    }
}

impl Rule {
    fn covers(&self, asked: &Asked, now: i64) -> bool {
        self.action == asked.action
            && self.expires_at.is_none_or(|at| at > now)
            && self.node.as_ref().is_none_or(|n| *n == asked.node)
            && self
                .cwd
                .as_deref()
                .is_none_or(|root| under(asked.cwd.as_deref().unwrap_or("~"), root))
    }
}

/// By whole components, so `~/dev/kob` does not cover `~/dev/kobweb`. A path with a `..` in it is
/// under nothing: where it leads is the node's to know.
fn under(cwd: &str, root: &str) -> bool {
    let cwd = Path::new(cwd);
    let climbs = cwd.components().any(|part| part == Component::ParentDir);
    !climbs && cwd.starts_with(Path::new(root))
}

impl Store {
    pub async fn grant_policy(&self, device_id: &str) -> Result<Policy> {
        let mode = sqlx::query("SELECT mode FROM grant_policies WHERE device_id = ?")
            .bind(device_id)
            .fetch_optional(self.pool())
            .await?
            // A mode this build cannot read is the strictest one, as an unreadable role is
            // read-only (docs/08 §7.6).
            .map_or(Mode::Yolo, |r| {
                Mode::parse(&r.get::<String, _>("mode")).unwrap_or(Mode::ReadOnly)
            });
        let rules = sqlx::query(
            "SELECT id, action, node, cwd, expires_at, created_at FROM grant_rules
             WHERE device_id = ? ORDER BY created_at",
        )
        .bind(device_id)
        .fetch_all(self.pool())
        .await?
        .into_iter()
        .filter_map(|r| {
            Some(Rule {
                id: r.get("id"),
                action: Action::parse(&r.get::<String, _>("action"))?,
                node: r.get("node"),
                cwd: r.get("cwd"),
                expires_at: r.get("expires_at"),
                created_at: r.get("created_at"),
            })
        })
        .collect();
        Ok(Policy { mode, rules })
    }

    pub async fn set_grant_mode(&self, device_id: &str, mode: Mode, now: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO grant_policies (device_id, mode, updated_at) VALUES (?, ?, ?)
             ON CONFLICT(device_id) DO UPDATE SET mode = excluded.mode, updated_at = excluded.updated_at",
        )
        .bind(device_id)
        .bind(mode.as_str())
        .bind(now)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn add_grant_rule(&self, device_id: &str, rule: &Rule) -> Result<()> {
        sqlx::query(
            "INSERT INTO grant_rules (id, device_id, action, node, cwd, expires_at, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&rule.id)
        .bind(device_id)
        .bind(rule.action.as_str())
        .bind(&rule.node)
        .bind(&rule.cwd)
        .bind(rule.expires_at)
        .bind(rule.created_at)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn remove_grant_rule(&self, device_id: &str, rule_id: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM grant_rules WHERE device_id = ? AND id = ?")
            .bind(device_id)
            .bind(rule_id)
            .execute(self.pool())
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Role;

    const NOW: i64 = 1_800_000_000;

    fn rule(action: Action, node: Option<&str>, cwd: Option<&str>, expires_at: Option<i64>) -> Rule {
        Rule {
            id: "r".into(),
            action,
            node: node.map(str::to_string),
            cwd: cwd.map(str::to_string),
            expires_at,
            created_at: NOW,
        }
    }

    fn start(node: &str, cwd: Option<&str>) -> Asked {
        Asked {
            action: Action::Start,
            node: node.into(),
            cwd: cwd.map(str::to_string),
        }
    }

    #[test]
    fn each_mode_answers_what_no_rule_covers() {
        let asked = start("n1", Some("~/dev"));
        let judged = |mode| Policy { mode, rules: vec![] }.judge(&asked, NOW);
        assert_eq!(judged(Mode::Yolo), Verdict::Allow);
        assert_eq!(judged(Mode::AskNew), Verdict::Ask);
        assert_eq!(judged(Mode::AskEach), Verdict::Ask);
        assert_eq!(judged(Mode::ReadOnly), Verdict::Refuse);
    }

    #[test]
    fn a_rule_allows_its_action_on_its_node_under_its_directory_until_it_lapses() {
        let policy = |r| Policy {
            mode: Mode::AskEach,
            rules: vec![r],
        };
        let kob = policy(rule(Action::Start, Some("n1"), Some("~/dev/kob"), None));
        assert_eq!(
            kob.judge(&start("n1", Some("~/dev/kob/src")), NOW),
            Verdict::Allow
        );
        assert_eq!(kob.judge(&start("n1", Some("~/dev/kobweb")), NOW), Verdict::Ask);
        assert_eq!(kob.judge(&start("n2", Some("~/dev/kob")), NOW), Verdict::Ask);
        assert_eq!(kob.judge(&start("n1", None), NOW), Verdict::Ask);
        for out in ["~/dev/kob/..", "~/dev/kob/../../.ssh", "~/dev/kob/src/../.."] {
            assert_eq!(kob.judge(&start("n1", Some(out)), NOW), Verdict::Ask, "{out}");
        }

        let home = policy(rule(Action::Start, None, Some("~"), None));
        assert_eq!(home.judge(&start("n9", None), NOW), Verdict::Allow);

        let lapsed = policy(rule(Action::Start, None, None, Some(NOW)));
        assert_eq!(lapsed.judge(&start("n1", None), NOW), Verdict::Ask);

        let typing = policy(rule(Action::Input, Some("n1"), None, None));
        assert_eq!(typing.judge(&start("n1", None), NOW), Verdict::Ask);
    }

    #[test]
    fn read_only_is_not_undone_by_a_rule() {
        let policy = Policy {
            mode: Mode::ReadOnly,
            rules: vec![rule(Action::Start, None, None, None)],
        };
        assert_eq!(policy.judge(&start("n1", None), NOW), Verdict::Refuse);
    }

    #[tokio::test]
    async fn a_policy_round_trips_and_a_device_without_one_is_yolo() {
        let store = Store::open_memory().await.unwrap();
        let device = store
            .create_device("Claude on dev", Role::Agent, NOW, None, None, None)
            .await
            .unwrap();
        assert_eq!(store.grant_policy(&device.id).await.unwrap(), Policy::default());

        store.set_grant_mode(&device.id, Mode::AskNew, NOW).await.unwrap();
        let kept = rule(Action::Start, Some("n1"), Some("~/dev"), Some(NOW + 60));
        store.add_grant_rule(&device.id, &kept).await.unwrap();
        let policy = store.grant_policy(&device.id).await.unwrap();
        assert_eq!(
            policy,
            Policy {
                mode: Mode::AskNew,
                rules: vec![kept]
            }
        );

        assert!(store.remove_grant_rule(&device.id, "r").await.unwrap());
        assert!(!store.remove_grant_rule(&device.id, "r").await.unwrap());
    }
}
