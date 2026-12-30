//! The herd's pull requests as one list (docs/37 §3): each machine is asked for what its logins
//! see, and only while somebody is looking.

use super::choose::{Account, Token, choose};
use super::facts::Search;
use super::happened::{self, happened};
use super::read::{News, Read};
use super::rules::{Group, Reader, Row, ordered, row};
use super::store::{Level, Store};
use super::{LOGINS, NEWS, READ};
use super::{checkouts::Checkouts, one::Held as Ones};
use crate::auto::fact::{Fact, Fields};
use crate::herd::HerdModel;
use crate::state::Node;
use futures_util::future::join_all;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;

const FRESH: Duration = Duration::from_secs(60);
/// Two who press refresh together are answered with one read.
pub(super) const JUST_NOW: Duration = Duration::from_secs(5);
const LOGINS_FOR: Duration = Duration::from_secs(30 * 60);
const LOGINS_JUST_NOW: Duration = Duration::from_secs(15);
/// A machine that did not say who it is logged in as.
const UNSAID_FOR: Duration = Duration::from_secs(5 * 60);
/// A laptop that went to sleep mid-link is not waited for as long as its op allows.
const ANSWERS_IN: Duration = Duration::from_secs(45);

/// The logins of one machine, or that it did not say.
struct Known {
    at: Instant,
    tokens: Option<Vec<Token>>,
}

struct Told {
    at: Instant,
    unix: i64,
    /// What was chosen from.
    tokens: Vec<Token>,
    reads: Vec<(Token, Read)>,
    accounts: Vec<Account>,
}

#[derive(Default)]
struct Held {
    told: Option<Told>,
    /// How each feed stood when it was last looked at.
    feeds: BTreeMap<(String, String), String>,
}

pub(crate) struct Board {
    pub store: Store,
    /// Apart from `held`, which is not let go while GitHub is read for the list.
    known: Mutex<BTreeMap<String, Known>>,
    held: Mutex<Held>,
    pub(super) ones: Ones,
    pub(super) checkouts: Checkouts,
    /// Moves each time GitHub has been read.
    reads: watch::Sender<u64>,
    /// Moves each time the list may read differently.
    pub(super) moved: watch::Sender<u64>,
    /// How many clients are showing it.
    pub(super) watched: watch::Sender<usize>,
}

#[derive(Serialize)]
pub(crate) struct Pulls {
    at: i64,
    pub(super) prs: Vec<Row>,
    more: BTreeMap<&'static str, usize>,
    accounts: Vec<Account>,
    notify: BTreeMap<String, Level>,
}

pub(super) async fn ask(node: &Node, machine: &str, op: Value) -> Result<Value, String> {
    let asked = async {
        match node.route(machine) {
            Some(_) => super::here(node.sessions.git().clone(), op).await,
            None => {
                let mut op = op;
                op["t"] = json!("manage");
                op["node"] = json!(machine);
                let ack = crate::session::managing::relayed(node, machine, op)
                    .await
                    .map_err(|(_, why)| why)?;
                match ack["ok"] == true {
                    true => Ok(ack),
                    false => Err(ack["message"].as_str().unwrap_or("it did not say").to_string()),
                }
            }
        }
    };
    tokio::time::timeout(ANSWERS_IN, asked)
        .await
        .unwrap_or_else(|_| Err("that machine did not answer in time".into()))
}

fn machines(node: &Node) -> Vec<String> {
    let herd = node.herd();
    let able = herd
        .nodes
        .iter()
        .filter(|n| n.is_reachable() && n.ops.iter().any(|op| op == READ));
    able.map(|n| n.id.clone()).collect()
}

async fn tokens(node: &Node, machine: &str) -> Option<Vec<Token>> {
    let said = ask(node, machine, json!({ "op": LOGINS })).await;
    let mut said = said
        .inspect_err(|why| tracing::debug!(machine, why, "a machine did not say who gh is logged in as"))
        .ok()?;
    let logins: Vec<Token> = serde_json::from_value(said["logins"].take()).ok()?;
    let here = |token| Token {
        node: machine.to_string(),
        ..token
    };
    Some(logins.into_iter().map(here).collect())
}

async fn read(node: &Node, tokens: Vec<Token>) -> Vec<(Token, Read)> {
    let mut by: BTreeMap<String, Vec<Token>> = BTreeMap::new();
    for token in tokens {
        by.entry(token.node.clone()).or_default().push(token);
    }
    let asked = by.into_iter().map(|(machine, tokens)| async move {
        let ids: Vec<&String> = tokens.iter().map(|t| &t.id).collect();
        let said = ask(node, &machine, json!({ "op": READ, "args": ids })).await;
        let said = said.and_then(|mut said| {
            serde_json::from_value::<Vec<Read>>(said["reads"].take()).map_err(|e| e.to_string())
        });
        let (mut reads, why) = match said {
            Ok(reads) => (reads, "it did not say".to_string()),
            Err(why) => (Vec::new(), why),
        };
        let told = tokens.into_iter().map(move |token| {
            let at = reads.iter().position(|read| read.id == token.id);
            let read = at.map(|at| reads.swap_remove(at)).unwrap_or_else(|| Read {
                id: token.id.clone(),
                trouble: Some(why.clone()),
                ..Read::default()
            });
            (token, read)
        });
        told.collect::<Vec<_>>()
    });
    join_all(asked).await.into_iter().flatten().collect()
}

fn is(a: &Token, b: &Token) -> bool {
    a.node == b.node && a.id == b.id
}

async fn told(node: &Node, given: Vec<Token>) -> Told {
    let mut tokens = given.clone();
    let mut chosen = choose(&tokens);
    let mut reads = read(node, chosen.tokens).await;
    let failed: Vec<(Token, Read)> = reads.iter().filter(|(_, read)| read.failed()).cloned().collect();
    if !failed.is_empty() {
        for (token, read) in &failed {
            if let Some(held) = tokens.iter_mut().find(|held| is(held, token)) {
                held.trouble = read.trouble.clone();
            }
        }
        chosen = choose(&tokens);
        reads.retain(|(token, _)| chosen.tokens.iter().any(|c| is(c, token)));
        let again = chosen
            .tokens
            .iter()
            .filter(|c| !reads.iter().any(|(token, _)| is(c, token)));
        let again: Vec<Token> = again.cloned().collect();
        reads.extend(read(node, again).await);
    }
    for (token, read) in &reads {
        let of = |a: &&mut Account| a.node == token.node && a.host == token.host && a.login == token.login;
        if let Some(account) = chosen.accounts.iter_mut().find(of) {
            account.trouble = account.trouble.take().or(read.trouble.clone());
        }
    }
    Told {
        at: Instant::now(),
        unix: kampr_auth::now(),
        tokens: given,
        reads,
        accounts: chosen.accounts,
    }
}

impl Board {
    pub fn open(state_dir: &Path) -> Self {
        Self {
            store: Store::open(state_dir),
            known: Mutex::default(),
            held: Mutex::default(),
            ones: Ones::default(),
            checkouts: Checkouts::default(),
            reads: watch::Sender::new(0),
            moved: watch::Sender::new(0),
            watched: watch::Sender::new(0),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.reads.subscribe()
    }

    pub fn watchers(&self) -> watch::Receiver<usize> {
        self.watched.subscribe()
    }

    pub fn is_able(&self, node: &Node) -> bool {
        !machines(node).is_empty()
    }

    /// Whether somebody has seen it as it stood at `at`.
    pub fn looked(&self, url: &str, at: i64) -> bool {
        self.store.seen(url).is_some_and(|seen| at <= seen)
    }

    /// Whether any chosen login's feed has moved since it was last asked, which costs GitHub's limit
    /// nothing where it has not.
    pub async fn has_news(&self, node: &Node) -> bool {
        let mut held = self.held.lock().await;
        let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (token, _) in held.told.iter().flat_map(|told| &told.reads) {
            by.entry(token.node.clone()).or_default().push(token.id.clone());
        }
        let feeds = &held.feeds;
        let asked = by.into_iter().map(|(machine, ids)| async move {
            let args = ids.iter().map(|id| {
                let etag = feeds.get(&(machine.clone(), id.clone()));
                format!("{} {id}", etag.map_or("-", String::as_str))
            });
            let args: Vec<String> = args.collect();
            let said = ask(node, &machine, json!({ "op": NEWS, "args": args })).await;
            let news = said.map(|mut said| serde_json::from_value::<Vec<News>>(said["news"].take()));
            (machine, news.ok().and_then(Result::ok).unwrap_or_default())
        });
        let mut moved = false;
        for (machine, news) in join_all(asked).await {
            for news in news {
                if let Some(etag) = news.etag {
                    let before = held.feeds.insert((machine.clone(), news.id), etag);
                    moved |= before.is_some();
                }
            }
        }
        moved
    }

    /// What has happened to everything last read, by the account that read it.
    pub async fn happened(&self, herd: &HerdModel) -> Vec<(String, Vec<Fact>)> {
        let held = self.held.lock().await;
        let reads = held.told.iter().flat_map(|told| &told.reads);
        let reads = reads.filter(|(_, read)| !read.failed());
        reads
            .map(|(token, read)| {
                let reader = Reader {
                    host: &token.host,
                    login: &token.login,
                    now: kampr_auth::now(),
                };
                let machine = herd.node(&token.node).map_or("", |n| n.name.as_str());
                let of = |pull| happened(pull, &reader, self.store.level(&pull.repo), machine);
                let account = format!("{}/{}", token.host, token.login).to_lowercase();
                (account, read.prs.iter().flat_map(of).collect())
            })
            .collect()
    }

    /// One pull request's own words for itself.
    pub async fn about(&self, node: &Node, url: &str) -> Option<(String, Fields)> {
        self.list(node, false).await;
        let held = self.held.lock().await;
        let told = held.told.as_ref()?;
        let found = told
            .reads
            .iter()
            .find_map(|(token, read)| Some((token, read.prs.iter().find(|pull| pull.url == url)?)));
        let (token, pull) = found?;
        let reader = Reader {
            host: &token.host,
            login: &token.login,
            now: told.unix,
        };
        Some((happened::title(pull), happened::fields(pull, &reader)))
    }

    /// Every login on every machine, each machine asked for its own now and then, or because somebody
    /// `pressed` refresh: they may have just logged in.
    pub(super) async fn tokens(&self, node: &Node, pressed: bool) -> Vec<Token> {
        let machines = machines(node);
        let mut known = self.known.lock().await;
        // One that goes and comes back is asked as if it were new.
        known.retain(|machine, _| machines.contains(machine));
        let stands = |known: &Known| {
            let for_ = match (pressed, &known.tokens) {
                (true, _) => LOGINS_JUST_NOW,
                (_, Some(_)) => LOGINS_FOR,
                (_, None) => UNSAID_FOR,
            };
            known.at.elapsed() < for_
        };
        let due = machines.iter().filter(|m| !known.get(*m).is_some_and(stands));
        let asked = due.map(|machine| async move {
            let tokens = tokens(node, machine).await;
            let at = Instant::now();
            (machine.clone(), Known { at, tokens })
        });
        let said = join_all(asked).await;
        known.extend(said);
        let all = known.values().flat_map(|known| known.tokens.iter().flatten());
        all.cloned().collect()
    }

    /// `fresh` reads GitHub again, as the logins last stood.
    pub async fn list(&self, node: &Node, fresh: bool) -> Pulls {
        self.within(node, if fresh { JUST_NOW } else { FRESH }).await
    }

    /// As it stands, however old. GitHub is read where nothing is held or the logins have changed.
    pub(super) async fn standing(&self, node: &Node) -> Pulls {
        self.within(node, Duration::MAX).await
    }

    /// Read again though it was only just read: the feed says it moved since.
    pub async fn reread(&self, node: &Node) {
        self.within(node, Duration::ZERO).await;
    }

    async fn within(&self, node: &Node, stands: Duration) -> Pulls {
        let mut held = self.held.lock().await;
        let tokens = self.tokens(node, false).await;
        let still = |t: &Told| t.tokens == tokens && t.at.elapsed() < stands;
        let told = match held.told.take().filter(still) {
            Some(told) => told,
            None => {
                let told = told(node, tokens).await;
                self.reads.send_modify(|n| *n = n.wrapping_add(1));
                self.stir();
                told
            }
        };
        let pulls = self.pulls(&told);
        held.told = Some(told);
        pulls
    }

    pub(super) fn stir(&self) {
        self.moved.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn pulls(&self, told: &Told) -> Pulls {
        let now = kampr_auth::now();
        let mut rows = Vec::new();
        let mut team = 0;
        for (token, read) in &told.reads {
            let reader = Reader {
                host: &token.host,
                login: &token.login,
                now,
            };
            let sent = read
                .prs
                .iter()
                .filter(|p| p.found.contains(&Search::Team) && !p.found.contains(&Search::Direct));
            team += read.team.saturating_sub(sent.count());
            rows.extend(read.prs.iter().filter_map(|pull| {
                row(
                    pull,
                    &reader,
                    self.store.level(&pull.repo),
                    self.store.seen(&pull.url),
                )
            }));
        }
        let rows = ordered(rows);
        let listed = rows.iter().any(|row| row.group == Group::Team);
        Pulls {
            at: told.unix,
            more: (listed && team > 0)
                .then_some(("team", team))
                .into_iter()
                .collect(),
            prs: rows,
            accounts: told.accounts.clone(),
            notify: self.store.notify(),
        }
    }
}
