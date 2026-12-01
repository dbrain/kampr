//! Native sessions split from one another, kept as herdr keeps a tab: a tree of splits whose
//! leaves are sessions. Only ever a picture for clients to lay out — splitting starts a session
//! of its own, and nothing here sizes one.

use anyhow::{Context, Result};
use kampr_core::tile::{Cut, Split, Tile};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const FILE: &str = "layouts.json";
pub const TAB_PREFIX: &str = "k:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Node {
    Pane {
        pane: String,
    },
    Split {
        split: Split,
        ratio: u16,
        first: Box<Node>,
        second: Box<Node>,
    },
}

impl Node {
    pub(crate) fn renamed(self, old: &str, new: &str) -> Self {
        match self {
            Self::Pane { pane } if pane == old => Self::Pane { pane: new.into() },
            Self::Pane { .. } => self,
            Self::Split {
                split,
                ratio,
                first,
                second,
            } => Self::Split {
                split,
                ratio,
                first: Box::new(first.renamed(old, new)),
                second: Box::new(second.renamed(old, new)),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Group {
    group: String,
    root: Node,
}

#[derive(Debug, Default)]
pub(crate) struct Layouts {
    path: PathBuf,
    groups: Vec<Group>,
}

impl Layouts {
    /// A file nobody can read is no layout at all: each session stands alone, as before splits.
    pub(crate) fn load(root: &Path) -> Self {
        let path = root.join(FILE);
        let groups = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { path, groups }
    }

    fn save(&self) -> Result<()> {
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&self.groups)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path).with_context(|| format!("replacing {}", self.path.display()))
    }

    /// `new` takes the second half of `at`'s box, as a herdr split puts the new pane right of or
    /// below the one it split.
    pub(crate) fn split(&mut self, at: &str, new: &str, split: Split, ratio: u16) -> Result<()> {
        let fresh = |pane: &str| Node::Pane {
            pane: pane.to_string(),
        };
        let made = Node::Split {
            split,
            ratio,
            first: Box::new(fresh(at)),
            second: Box::new(fresh(new)),
        };
        match self.groups.iter_mut().find_map(|g| leaf(&mut g.root, at)) {
            Some(node) => *node = made,
            None => self.groups.push(Group {
                group: tab_of(at),
                root: made,
            }),
        }
        self.save()
    }

    pub(crate) fn split_up(&self, pane: &str) -> bool {
        self.groups.iter().any(|g| contains(&g.root, pane))
    }

    /// `pane` standing alone, its half closed up behind it.
    pub(crate) fn take(&mut self, pane: &str) -> Result<()> {
        self.remove(pane);
        self.save()
    }

    /// `pane` taken from wherever it is and put in the second half of `beside`'s box.
    pub(crate) fn place_beside(&mut self, pane: &str, beside: &str, split: Split, ratio: u16) -> Result<()> {
        self.remove(pane);
        self.split(beside, pane, split, ratio)
    }

    /// Each in the other's place; a session in no tree trades its standing alone.
    pub(crate) fn swap(&mut self, a: &str, b: &str) -> Result<()> {
        const HELD: &str = "";
        let put = |groups: &mut Vec<Group>, at: &str, pane: &str| {
            if let Some(node) = groups.iter_mut().find_map(|g| leaf(&mut g.root, at)) {
                *node = Node::Pane { pane: pane.into() };
            }
        };
        put(&mut self.groups, a, HELD);
        put(&mut self.groups, b, a);
        put(&mut self.groups, HELD, b);
        self.name_by_members();
        self.save()
    }

    fn remove(&mut self, pane: &str) {
        self.retain(&|here| here != pane);
        self.name_by_members();
    }

    fn retain(&mut self, keep: &dyn Fn(&str) -> bool) {
        self.groups = std::mem::take(&mut self.groups)
            .into_iter()
            .filter_map(|g| {
                let root = prune(g.root, keep)?;
                matches!(root, Node::Split { .. }).then_some(Group { root, ..g })
            })
            .collect();
    }

    /// A group is named for a session in it. Left with the name of one that is somewhere else, it
    /// shares that session's own tab, or the next group made from it.
    fn name_by_members(&mut self) {
        for group in &mut self.groups {
            if !leaves(&group.root).iter().any(|pane| tab_of(pane) == group.group) {
                group.group = tab_of(first(&group.root));
            }
        }
    }

    /// The tree `pane` stands in, if it is split from anything.
    pub(crate) fn around(&self, pane: &str) -> Option<Node> {
        self.groups
            .iter()
            .find(|g| contains(&g.root, pane))
            .map(|g| g.root.clone())
    }

    /// A tab as it stood before a boot or a crash took some of it: what is left of it, put back.
    /// Nothing is moved out of a tab it has since come to share with a session of another.
    pub(crate) fn put_back(&mut self, tab: Node, alive: &BTreeSet<String>) -> Result<()> {
        let Some(root) = prune(tab, &|pane| alive.contains(pane)) else {
            return Ok(());
        };
        let members = leaves(&root);
        let shared = self.groups.iter().map(|g| leaves(&g.root)).any(|have| {
            have.iter().any(|p| members.contains(p))
                && have.iter().any(|p| alive.contains(p) && !members.contains(p))
        });
        if shared || members.len() < 2 {
            return Ok(());
        }
        self.retain(&|here| !members.iter().any(|m| m == here));
        self.name_by_members();
        self.add(root).map(drop)
    }

    /// A tree of sessions already made, as a tab of its own named for its first.
    pub(crate) fn add(&mut self, root: Node) -> Result<String> {
        let group = tab_of(first(&root));
        if matches!(root, Node::Split { .. }) {
            self.groups.push(Group {
                group: group.clone(),
                root,
            });
            self.save()?;
        }
        Ok(group)
    }

    pub(crate) fn tree(&self, tab: &str) -> Option<Node> {
        if let Some(group) = self.groups.iter().find(|g| g.group == tab) {
            return Some(group.root.clone());
        }
        let pane = format!("{}{}", crate::PREFIX, tab.strip_prefix(TAB_PREFIX)?);
        let split = self.groups.iter().any(|g| contains(&g.root, &pane));
        (!split).then_some(Node::Pane { pane })
    }

    /// Drops every session not in `alive`, closing its split up behind it, and writes the file
    /// back only when that changed something. `alive` is read here, under the lock a split is made
    /// under: a list made before it does not have the session that was split in since.
    pub(crate) fn keep(&mut self, alive: impl FnOnce() -> Result<BTreeSet<String>>) -> Result<()> {
        if self.groups.is_empty() {
            return Ok(());
        }
        let alive = alive()?;
        let before = self.groups.clone();
        self.retain(&|pane| alive.contains(pane));
        match self.groups == before {
            true => Ok(()),
            false => self.save(),
        }
    }

    pub(crate) fn tiles(&self) -> HashMap<String, Tile> {
        let mut tiles = HashMap::new();
        for group in &self.groups {
            walk(&group.root, &group.group, &mut Vec::new(), &mut tiles);
        }
        tiles
    }
}

/// The tab a session stands in when nothing is split from it.
pub fn tab_of(pane: &str) -> String {
    format!("{TAB_PREFIX}{}", pane.trim_start_matches(crate::PREFIX))
}

fn first(node: &Node) -> &str {
    match node {
        Node::Pane { pane } => pane,
        Node::Split { first: half, .. } => first(half),
    }
}

fn contains(node: &Node, pane: &str) -> bool {
    match node {
        Node::Pane { pane: here } => here == pane,
        Node::Split { first, second, .. } => contains(first, pane) || contains(second, pane),
    }
}

fn leaf<'a>(node: &'a mut Node, pane: &str) -> Option<&'a mut Node> {
    match node {
        Node::Pane { pane: here } if here == pane => Some(node),
        Node::Pane { .. } => None,
        Node::Split { first, second, .. } => {
            if let Some(found) = leaf(first, pane) {
                return Some(found);
            }
            leaf(second, pane)
        }
    }
}

fn leaves(node: &Node) -> Vec<String> {
    let mut out = Vec::new();
    crate::structure::leaves_of(node, &mut out);
    out
}

fn prune(node: Node, keep: &dyn Fn(&str) -> bool) -> Option<Node> {
    match node {
        Node::Pane { ref pane } => keep(pane).then_some(node),
        Node::Split {
            split,
            ratio,
            first,
            second,
        } => match (prune(*first, keep), prune(*second, keep)) {
            (Some(first), Some(second)) => Some(Node::Split {
                split,
                ratio,
                first: Box::new(first),
                second: Box::new(second),
            }),
            (one, other) => one.or(other),
        },
    }
}

fn walk(node: &Node, group: &str, path: &mut Vec<Cut>, tiles: &mut HashMap<String, Tile>) {
    match node {
        Node::Pane { pane } => {
            tiles.insert(
                pane.clone(),
                Tile {
                    group: group.to_string(),
                    path: path.clone(),
                },
            );
        }
        Node::Split {
            split,
            ratio,
            first,
            second,
        } => {
            for (half, second_half) in [(first, false), (second, true)] {
                path.push(Cut {
                    split: *split,
                    ratio: *ratio,
                    second: second_half,
                });
                walk(half, group, path, tiles);
                path.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alive(panes: &[&str]) -> BTreeSet<String> {
        panes.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn splits_nest_survive_a_reload_and_close_up_behind_a_session_that_went() {
        let root = tempfile::tempdir().expect("a root");
        let mut layouts = Layouts::load(root.path());
        layouts.split("n:a", "n:b", Split::Right, 500).unwrap();
        layouts.split("n:b", "n:c", Split::Down, 500).unwrap();
        layouts.split("n:x", "n:y", Split::Down, 400).unwrap();

        let tiles = Layouts::load(root.path()).tiles();
        let c = &tiles["n:c"];
        assert_eq!(c.group, "k:a");
        assert_eq!(
            c.path,
            vec![
                Cut {
                    split: Split::Right,
                    ratio: 500,
                    second: true
                },
                Cut {
                    split: Split::Down,
                    ratio: 500,
                    second: true
                },
            ]
        );
        assert_eq!(tiles["n:y"].group, "k:x");

        layouts.keep(|| Ok(alive(&["n:a", "n:c", "n:x"]))).unwrap();
        let tiles = Layouts::load(root.path()).tiles();
        assert_eq!(
            tiles["n:c"].path,
            vec![Cut {
                split: Split::Right,
                ratio: 500,
                second: true
            }],
            "b's half went to c"
        );
        assert!(!tiles.contains_key("n:x"), "a group of one is no group");
    }
}
