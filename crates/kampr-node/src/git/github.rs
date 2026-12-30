//! `gh` asked as one of the logins it holds (docs/37).

use super::child;
use super::tools::Tools;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SLOWEST: Duration = Duration::from_secs(30);
/// `gh` takes the first of these that is set over any login it keeps.
const TOKENS: [&str; 4] = [
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
];

/// One login `gh` could be asked as.
#[derive(Debug, Clone)]
pub(crate) struct Login {
    pub host: String,
    pub login: String,
    pub source: String,
    pub trouble: Option<String>,
}

impl Login {
    pub fn id(&self) -> String {
        format!("{}/{}#{}", self.host, self.login, self.source)
    }

    fn is_ambient(&self) -> bool {
        TOKENS.contains(&self.source.as_str())
    }
}

/// `gh` as one login, for as many questions as there are.
pub(crate) struct Github<'a> {
    tools: &'a Tools,
    gh: PathBuf,
    host: String,
    token: Option<String>,
}

impl Tools {
    fn gh_said(
        &self,
        gh: &Path,
        token: Option<(&str, &str)>,
        keep: bool,
        args: &[&str],
        body: Option<&[u8]>,
    ) -> Result<String, String> {
        let mut command = self.command(gh, Path::new("/"));
        if !keep {
            for name in TOKENS {
                command.env_remove(name);
            }
        }
        if let Some((name, token)) = token {
            command.env(name, token);
        }
        command.args(args);
        let ran = child::run(command, body, SLOWEST);
        if ran.ok {
            return Ok(ran.out);
        }
        let said = ran.err.lines().map(str::trim).find(|line| !line.is_empty());
        // GitHub answers what it finds too heavy with a page, which `gh` cannot read.
        Err(match said {
            Some(said) if said.contains("invalid character '<'") => "GitHub could not answer that".into(),
            Some(said) => said.chars().take(300).collect(),
            None => "gh did not answer in time".into(),
        })
    }

    /// Every login `gh` has. Blocking.
    pub(crate) fn github_logins(&self) -> Result<Vec<Login>, String> {
        let gh = self.gh().ok_or("this machine has no gh")?;
        let mut command = self.command(&gh, Path::new("/"));
        command.args(["auth", "status", "--json", "hosts"]);
        // It fails when any login no longer works, and has said how each stands all the same.
        let ran = child::run(command, None, SLOWEST);
        if let Ok(said) = serde_json::from_str::<Value>(&ran.out) {
            return Ok(listed(&said));
        }
        if !ran.err.contains("--json") {
            return Err(ran.err.lines().next().unwrap_or("gh did not answer").to_string());
        }
        // A `gh` from before the flag, which can still say who it is.
        let login = self.gh_said(&gh, None, true, &["api", "user", "--jq", ".login"], None)?;
        Ok(vec![Login {
            host: "github.com".into(),
            login: login.trim().to_string(),
            source: "GH_TOKEN".into(),
            trouble: None,
        }])
    }

    pub(crate) fn github(&self, login: &Login) -> Result<Github<'_>, String> {
        let gh = self.gh().ok_or("this machine has no gh")?;
        let token = match login.is_ambient() {
            true => None,
            false => {
                let args = ["auth", "token", "--hostname", &login.host, "--user", &login.login];
                Some(self.gh_said(&gh, None, false, &args, None)?.trim().to_string())
            }
        };
        Ok(Github {
            tools: self,
            gh,
            host: login.host.clone(),
            token,
        })
    }
}

impl Github<'_> {
    fn asked(&self, args: &[&str], body: Option<&[u8]>) -> Result<String, String> {
        let name = match self.host == "github.com" || self.host.ends_with(".ghe.com") {
            true => "GH_TOKEN",
            false => "GH_ENTERPRISE_TOKEN",
        };
        let token = self.token.as_deref().map(|token| (name, token));
        let args = [&["api", "--hostname", &self.host], args].concat();
        self.tools.gh_said(&self.gh, token, token.is_none(), &args, body)
    }

    pub fn lines(&self, path: &str, jq: &str) -> Result<Vec<String>, String> {
        let said = self.asked(&["--paginate", path, "--jq", jq], None)?;
        Ok(said.lines().map(str::to_string).collect())
    }

    /// The etag of the login's notifications feed, or `None` where it still stands at `etag`. An answer of
    /// "not modified" is not counted against the limit; one to `If-Modified-Since` was.
    pub fn feed(&self, etag: Option<&str>) -> Result<Option<String>, String> {
        let header = etag.map(|etag| format!("If-None-Match: {etag}"));
        let mut args = vec!["-i", "notifications"];
        if let Some(header) = &header {
            args.extend(["-H", header]);
        }
        let said = match self.asked(&args, None) {
            Err(why) if why.contains("HTTP 304") => return Ok(None),
            said => said?,
        };
        let etag = said.lines().filter_map(|line| line.split_once(':'));
        let etag = etag
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("etag"));
        Ok(etag.map(|(_, etag)| etag.trim().to_string()))
    }

    pub fn graphql(&self, query: &str, variables: Value) -> Result<Value, String> {
        let body = serde_json::json!({ "query": query, "variables": variables }).to_string();
        let said = self.asked(&["graphql", "--input", "-"], Some(body.as_bytes()))?;
        let mut said: Value =
            serde_json::from_str(&said).map_err(|_| "GitHub answered with something else")?;
        Ok(said["data"].take())
    }
}

fn listed(said: &Value) -> Vec<Login> {
    let hosts = said["hosts"].as_object().into_iter().flatten();
    let mut logins: Vec<Login> = Vec::new();
    for (host, entry) in
        hosts.flat_map(|(host, all)| all.as_array().into_iter().flatten().map(move |e| (host, e)))
    {
        let source = match entry["tokenSource"].as_str() {
            Some(name) if TOKENS.contains(&name) => name,
            Some("keyring") => "keyring",
            _ => "file",
        };
        let works = entry["state"] == "success";
        let login = Login {
            host: host.clone(),
            login: entry["login"].as_str().unwrap_or_default().to_string(),
            source: source.into(),
            trouble: (!works).then(|| {
                let why = entry["error"].as_str().filter(|e| !e.is_empty());
                why.unwrap_or("gh is no longer logged in").to_string()
            }),
        };
        if !logins.iter().any(|held| held.id() == login.id()) {
            logins.push(login);
        }
    }
    logins
}
