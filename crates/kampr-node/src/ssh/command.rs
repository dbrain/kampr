use crate::config::ssh::SshHost;

/// What the operator's own ssh config could set that a link nobody is sitting at must not have:
/// a prompt, a terminal, a forward, an agent, a shared connection that outlives this one.
const OPTIONS: [&str; 11] = [
    "BatchMode=yes",
    "ConnectTimeout=10",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=3",
    "ClearAllForwardings=yes",
    "ForwardAgent=no",
    "ForwardX11=no",
    "PermitLocalCommand=no",
    "RemoteCommand=none",
    "ControlMaster=no",
    "ControlPath=none",
];

/// `--` ends ssh's options ahead of the target and after it, since ssh reads options in both
/// places. The words after the target are joined by ssh for the far side's shell, and each is
/// either written here or held to what `SshHost::validate` allows.
pub fn argv(host: &SshHost, kampr: &[&str]) -> Vec<String> {
    let mut argv = vec![host.program.clone(), "-T".into()];
    for option in OPTIONS {
        argv.extend(["-o".into(), option.into()]);
    }
    argv.extend(["--".into(), host.target.clone(), host.path.clone()]);
    argv.extend(kampr.iter().map(|word| word.to_string()));
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_is_never_an_option_and_nothing_prompts_or_forwards() {
        let argv = argv(&SshHost::new("box", "dan@box"), &["hosted", "--check"]);
        assert_eq!(argv[..2], ["ssh", "-T"]);
        let end = argv.iter().position(|a| a == "--").unwrap();
        assert_eq!(argv[end + 1..], ["dan@box", "kampr", "hosted", "--check"]);
        for option in ["BatchMode=yes", "ForwardAgent=no", "ControlPath=none"] {
            let at = argv.iter().position(|a| a == option).unwrap();
            assert!(at < end && argv[at - 1] == "-o", "{option}");
        }
    }
}
