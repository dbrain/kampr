use crate::child::hosted::REFUSED;
use crate::child::{Ended, Explain, Refusal};
use crate::config::ssh::SshHost;

/// What another machine wrote is drawn in a herd, so only this much of it, with nothing a terminal
/// would act on.
const SAID: usize = 300;

#[derive(Debug, Clone)]
pub struct Ssh {
    target: String,
    path: String,
}

impl Ssh {
    pub fn new(host: &SshHost) -> Self {
        Self {
            target: host.target.clone(),
            path: host.path.clone(),
        }
    }
}

pub fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(SAID).collect()
}

fn settled(why: String) -> Option<Refusal> {
    Some(Refusal { why, settled: true })
}

impl Explain for Ssh {
    fn explain(&self, ended: &Ended) -> Option<Refusal> {
        let (target, path) = (&self.target, &self.path);
        let line = |part: &str| ended.stderr.iter().rev().find(|l| l.contains(part));
        if let Some(refused) = ended.stderr.iter().rev().find_map(|l| l.strip_prefix(REFUSED)) {
            return settled(plain(refused));
        }
        if line("REMOTE HOST IDENTIFICATION HAS CHANGED").is_some() {
            return settled(format!(
                "the host key of {target} has changed since this machine last met it; find out why, then `ssh-keygen -R` the old one and connect once by hand"
            ));
        }
        if line("Host key verification failed").is_some() {
            return settled(format!(
                "the host key of {target} is not known here; run `ssh {target}` once as the user this node runs as, and accept it"
            ));
        }
        if let Some(said) = line("Permission denied (") {
            return settled(format!(
                "{target} refused the login ({}); it needs a key that works with no prompt and without your shell's ssh agent",
                plain(said)
            ));
        }
        if line("unrecognized subcommand").is_some() {
            return settled(format!(
                "kampr on {target} is too old to be reached over ssh; update it there"
            ));
        }
        for part in ["hosted protocol", "mesh protocol"] {
            if ended.error.contains(part) {
                return settled(format!(
                    "kampr on {target} is a version this one cannot talk to ({}); update the older of the two",
                    plain(&ended.error)
                ));
            }
        }
        match ended.code {
            Some(127) => settled(format!(
                "there is no kampr at {path:?} on {target}; install it there, or say where it is with `kampr ssh add --path`"
            )),
            Some(126) => settled(format!("{path:?} on {target} could not be run")),
            Some(255) => Some(Refusal {
                why: match ended.stderr.last() {
                    Some(said) => format!("{target} was not reached: {}", plain(said)),
                    None => format!("{target} was not reached"),
                },
                settled: false,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(code: i32, stderr: &[&str], error: &str) -> Option<Refusal> {
        Ssh::new(&SshHost::new("box", "dan@box")).explain(&Ended {
            code: Some(code),
            stderr: stderr.iter().map(|s| s.to_string()).collect(),
            error: error.into(),
        })
    }

    #[test]
    fn each_way_ssh_ends_is_said_in_words_and_only_a_person_lifts_the_settled_ones() {
        for (code, stderr, error, part, settled) in [
            (
                255,
                "dan@box: Permission denied (publickey).",
                "",
                "refused the login",
                true,
            ),
            (
                255,
                "Host key verification failed.",
                "",
                "is not known here",
                true,
            ),
            (
                255,
                "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @",
                "",
                "has changed",
                true,
            ),
            (
                127,
                "zsh:1: command not found: kampr",
                "",
                "no kampr at \"kampr\" on dan@box",
                true,
            ),
            (
                126,
                "bash: kampr: Permission denied",
                "",
                "could not be run",
                true,
            ),
            (2, "error: unrecognized subcommand 'hosted'", "", "too old", true),
            (
                1,
                "kampr-refused: box already runs kampr",
                "",
                "box already runs kampr",
                true,
            ),
            (
                1,
                "",
                "kampr there speaks hosted protocol 2",
                "cannot talk to",
                true,
            ),
            (1, "", "this hub speaks mesh protocol 3", "cannot talk to", true),
            (
                255,
                "ssh: connect to host box port 22: No route to host",
                "",
                "No route to host",
                false,
            ),
        ] {
            let refusal = said(code, &["a banner", stderr], error).expect(part);
            assert!(refusal.why.contains(part), "{} for {stderr}", refusal.why);
            assert_eq!(refusal.settled, settled, "{stderr}");
        }
        assert_eq!(said(1, &["kampr: something else"], "the link ended"), None);
    }

    #[test]
    fn what_the_far_side_wrote_is_cut_short_and_carries_no_escapes() {
        let long = format!("{REFUSED}\u{1b}[31m{}", "x".repeat(4000));
        let why = said(1, &[&long], "").unwrap().why;
        assert!(why.len() <= SAID && !why.contains('\u{1b}'), "{why}");
    }
}
