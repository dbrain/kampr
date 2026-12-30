//! The herd's pull requests as one list (docs/37 §3): each machine is asked for what its logins
//! see, and only while somebody is looking.

use super::choose::{Account, Token, choose};
use super::facts::Search;
use super::happened::{self, happened};
use super::read::{News, Read};
use super::rules::{Group, Reader, Row, ordered, row};
use super::store::{Level, Store};
use super::{LOGINS, NEWS, READ};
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
const JUST_NOW: Duration = Duration::from_secs(5);
const LOGINS_FOR: Duration = Duration::from_secs(30 * 60);
/// A laptop that went to sleep mid-link is not waited for as long as its op allows.
const ANSWERS_IN: Duration = Duration::from_secs(45);

struct Known {
    at: Instant,
    machines: Vec<String>,
    tokens: Vec<Token>,
}

struct Told {
    at: Instant,
    unix: i64,
    reads: Vec<(Token, Read)>,
    accounts: Vec<Account>,
}

#[derive(Default)]
struct Held {
    known: Option<Known>,
    told: Option<Told>,
    /// How each feed stood when it was last looked at.
    feeds: BTreeMap<(String, String), String>,
}

pub(crate) struct Board {
    pub store: Store,
    held: Mutex<Held>,
    /// Moves each time GitHub has been read.
    reads: watch::Sender<u64>,
}

#[derive(Serialize)]
pub(crate) struct Pulls {
    at: i64,
    prs: Vec<Row>,
    more: BTreeMap<&'static str, usize>,
    accounts: Vec<Account>,
    notify: BTreeMap<String, Level>,
}

async fn ask(node: &Node, machine: &str, op: Value) -> Result<Value, String> {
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

async fn tokens(node: &Node, machines: &[String]) -> Vec<Token> {
    let asked = machines.iter().map(|machine| async move {
        let said = ask(node, machine, json!({ "op": LOGINS })).await;
        let said = said
            .inspect_err(|why| tracing::debug!(machine, why, "a machine did not say who gh is logged in as"));
        let logins: Vec<Token> = said
            .ok()
            .and_then(|mut said| serde_json::from_value(said["logins"].take()).ok())
            .unwrap_or_default();
        logins.into_iter().map(|token| Token {
            node: machine.clone(),
            ..token
        })
    });
    join_all(asked).await.into_iter().flatten().collect()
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

async fn told(node: &Node, mut tokens: Vec<Token>) -> Told {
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
        reads,
        accounts: chosen.accounts,
    }
}

impl Board {
    pub fn open(state_dir: &Path) -> Self {
        Self {
            store: Store::open(state_dir),
            held: Mutex::default(),
            reads: watch::Sender::new(0),
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.reads.subscribe()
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

    pub async fn list(&self, node: &Node, fresh: bool) -> Pulls {
        let mut held = self.held.lock().await;
        let machines = machines(node);
        let stands = |at: Instant, for_: Duration| at.elapsed() < if fresh { JUST_NOW } else { for_ };
        let known = held
            .known
            .take()
            .filter(|k| k.machines == machines && stands(k.at, LOGINS_FOR));
        let same = known.is_some();
        let known = match known {
            Some(known) => known,
            None => Known {
                at: Instant::now(),
                tokens: tokens(node, &machines).await,
                machines,
            },
        };
        let told = match held.told.take().filter(|t| same && stands(t.at, FRESH)) {
            Some(told) => told,
            None => {
                let told = told(node, known.tokens.clone()).await;
                self.reads.send_modify(|n| *n = n.wrapping_add(1));
                told
            }
        };
        let pulls = self.pulls(&told);
        held.known = Some(known);
        held.told = Some(told);
        pulls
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
