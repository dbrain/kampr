//! Which machines read for which login. The same login can be let in to different organisations on
//! different machines, so the fewest tokens that between them read them all are chosen.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A login on a machine, as `prs.logins` answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub id: String,
    pub host: String,
    pub login: String,
    #[serde(default)]
    pub orgs: Vec<String>,
    #[serde(default)]
    pub blocked: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
    /// The machine it is on, which the hub knows and the machine does not say.
    #[serde(skip)]
    pub node: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Account {
    pub host: String,
    pub login: String,
    pub node: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
}

#[derive(Debug, Default)]
pub struct Chosen {
    pub tokens: Vec<Token>,
    pub accounts: Vec<Account>,
}

fn account(token: &Token) -> Account {
    Account {
        host: token.host.clone(),
        login: token.login.clone(),
        node: token.node.clone(),
        blocked: Vec::new(),
        trouble: token.trouble.clone(),
    }
}

fn logins(tokens: &[Token]) -> BTreeMap<(String, String), Vec<&Token>> {
    let mut by: BTreeMap<_, Vec<&Token>> = BTreeMap::new();
    for token in tokens {
        let login = (token.host.to_lowercase(), token.login.to_lowercase());
        by.entry(login).or_default().push(token);
    }
    by
}

pub fn choose(tokens: &[Token]) -> Chosen {
    let mut chosen = Chosen::default();
    for held in logins(tokens).into_values() {
        let mut able: Vec<&Token> = held.iter().copied().filter(|t| t.trouble.is_none()).collect();
        if able.is_empty() {
            chosen.accounts.extend(held.first().copied().map(account));
            continue;
        }
        let readable: BTreeSet<&String> = able.iter().flat_map(|t| &t.orgs).collect();
        let blocked: BTreeSet<&String> = held.iter().flat_map(|t| &t.blocked).collect();
        let mut first = true;
        let mut left = readable.clone();
        while first || !left.is_empty() {
            let gains = |t: &Token| t.orgs.iter().filter(|org| left.contains(org)).count();
            // The first of equals, so the same machine is asked each time.
            let best = (0..able.len()).rev().max_by_key(|at| gains(able[*at]));
            let Some(best) = best else { break };
            let token = able.remove(best);
            left.retain(|org| !token.orgs.contains(org));
            let mut account = account(token);
            if first {
                account.blocked = blocked.difference(&readable).map(|org| (*org).clone()).collect();
            }
            first = false;
            chosen.tokens.push(token.clone());
            chosen.accounts.push(account);
        }
    }
    chosen
}

/// The tokens to try, in turn, for a repository of `owner`'s: those let in to it, then any that nothing
/// says cannot read it, since a public one needs no letting in.
pub fn readers(tokens: &[Token], host: &str, owner: &str) -> Result<Vec<Token>, String> {
    let owner = owner.to_lowercase();
    let on_host = |t: &&Token| t.host.eq_ignore_ascii_case(host);
    let held: Vec<&Token> = tokens.iter().filter(on_host).collect();
    let works = held.iter().filter(|t| t.trouble.is_none());
    let mut able: Vec<Token> = works
        .filter(|t| !t.blocked.contains(&owner))
        .map(|t| (*t).clone())
        .collect();
    if able.is_empty() {
        let shut = held.iter().find(|t| t.blocked.contains(&owner));
        let broken = held.iter().find_map(|t| t.trouble.as_deref());
        return Err(match (shut, broken) {
            (Some(token), _) => format!(
                "{owner} needs SSO on every machine logged in to {host} as {}",
                token.login
            ),
            (None, Some(why)) => format!("no login to {host} works: {why}"),
            (None, None) => format!("no machine is logged in to {host}"),
        });
    }
    let chosen = choose(tokens).tokens;
    able.sort_by_key(|t| {
        let let_in = t.orgs.contains(&owner) || t.login.eq_ignore_ascii_case(&owner);
        (!let_in, !chosen.contains(t))
    });
    Ok(able)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(node: &str, login: &str, orgs: &[&str], blocked: &[&str]) -> Token {
        let words = |of: &[&str]| of.iter().map(|w| w.to_string()).collect();
        Token {
            id: format!("github.com/{login}"),
            host: "github.com".into(),
            login: login.into(),
            orgs: words(orgs),
            blocked: words(blocked),
            trouble: None,
            node: node.into(),
        }
    }

    fn broken(node: &str, login: &str) -> Token {
        Token {
            trouble: Some("bad credentials".into()),
            ..token(node, login, &[], &[])
        }
    }

    #[test]
    fn the_fewest_machines_that_read_every_organisation_are_chosen() {
        type Case<'a> = (&'a str, Vec<Token>, &'a [&'a str], &'a [&'a str]);
        let cases: [Case; 6] = [
            (
                "the one let in to everything",
                vec![
                    token("laptop", "dana", &["iflix"], &["work"]),
                    token("sandbox", "dana", &["iflix", "work"], &[]),
                ],
                &["sandbox"],
                &[],
            ),
            (
                "two that each read what the other cannot",
                vec![
                    token("a", "dana", &["one"], &["two"]),
                    token("b", "Dana", &["two"], &["one"]),
                ],
                &["a", "b"],
                &[],
            ),
            (
                "one nobody was let in to",
                vec![
                    token("a", "dana", &["one"], &["work"]),
                    token("b", "dana", &["one"], &["work"]),
                ],
                &["a"],
                &["work"],
            ),
            (
                "no organisations at all",
                vec![token("a", "dana", &[], &[])],
                &["a"],
                &[],
            ),
            (
                "another login is another account",
                vec![
                    token("a", "dana", &["one"], &[]),
                    token("a", "side", &["one"], &[]),
                ],
                &["a", "a"],
                &[],
            ),
            (
                "a token that no longer works is passed over",
                vec![broken("a", "dana"), token("b", "dana", &["one"], &[])],
                &["b"],
                &[],
            ),
        ];
        for (what, tokens, nodes, blocked) in cases {
            let chosen = choose(&tokens);
            let read: Vec<&str> = chosen.tokens.iter().map(|t| t.node.as_str()).collect();
            assert_eq!(read, nodes, "{what}");
            let said: Vec<&String> = chosen.accounts.iter().flat_map(|a| &a.blocked).collect();
            assert_eq!(said, blocked, "{what}");
        }
    }

    #[test]
    fn a_repository_is_read_by_who_was_let_in_before_who_might_be_and_never_by_who_was_not() {
        let tokens = [
            broken("off", "dana"),
            token("shut", "dana", &["iflix"], &["work"]),
            token("other", "side", &["one"], &[]),
            token("small", "dana", &["work"], &[]),
            token("all", "dana", &["iflix", "work"], &[]),
        ];
        for (host, owner, wanted) in [
            ("GitHub.com", "Work", Ok(vec!["all", "small", "other"])),
            ("github.com", "side", Ok(vec!["other", "all", "shut", "small"])),
            (
                "git.example",
                "work",
                Err("no machine is logged in to git.example"),
            ),
        ] {
            let read = readers(&tokens, host, owner);
            let read = read.map(|tokens| tokens.into_iter().map(|t| t.node).collect::<Vec<_>>());
            let wanted = wanted.map(|nodes| nodes.into_iter().map(String::from).collect());
            assert_eq!(read, wanted.map_err(String::from), "{host}/{owner}");
        }
        let said = |tokens: &[Token]| readers(tokens, "github.com", "work").expect_err("nobody can");
        assert!(said(&tokens[..2]).contains("work needs SSO"));
        assert!(said(&tokens[..1]).contains("bad credentials"));
    }

    #[test]
    fn a_login_that_works_nowhere_is_said_and_not_read() {
        let chosen = choose(&[broken("a", "dana")]);
        assert!(chosen.tokens.is_empty());
        assert_eq!(chosen.accounts[0].trouble.as_deref(), Some("bad credentials"));
    }
}
