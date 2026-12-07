use super::{Check, cert};
use kampr_auth::Tier;
use kampr_node::Config;
use std::path::Path;

pub fn checks(config: &Config) -> Vec<Check> {
    vec![bind(config), tier(config), tls(config)]
}

fn bind(config: &Config) -> Check {
    let addr = &config.server.bind;
    let Ok(parsed) = config.bind_addr() else {
        return Check::fail("bind", format!("server.bind {addr:?} is not host:port"))
            .fix("kampr init --bind 127.0.0.1:8790");
    };
    if !config.server.exposed() {
        return Check::ok(
            "bind",
            format!("{addr} — this machine only, so no phone on the LAN can reach it"),
        );
    }
    Check::warn(
        "bind",
        format!(
            "{addr} — reachable from every device on this network, and anything that pairs \
             there can type into every terminal on this host"
        ),
    )
    .fix(format!(
        "kampr init --bind 127.0.0.1:{}   (if that was not deliberate)",
        parsed.port()
    ))
}

/// What the origin makes possible, and — when something is impossible — why, in the terms the
/// operator would otherwise have to guess at from a missing button.
fn tier(config: &Config) -> Check {
    let origin = config.origin();
    let Ok(mut tier) = Tier::detect(&origin) else {
        return Check::fail("tier", format!("origin {origin:?} is not a usable URL"))
            .fix("set server.origin in config.toml to the one URL clients will use");
    };
    if !config.auth.rp_id.is_empty() {
        tier = tier.with_rp_id(&config.auth.rp_id);
    }
    let capabilities = format!(
        "tier {} at {origin} — passkeys {}, notifications {}, install to home screen {}",
        tier.tier,
        yes_no(tier.passkeys),
        yes_no(tier.push),
        yes_no(tier.installable),
    );
    if tier.passkeys {
        return Check::ok("tier", capabilities);
    }
    let why = if tier.secure_context {
        "A WebAuthn RP ID must be a registrable domain and this origin is not one, so the \
         passkey button cannot appear however the node is configured."
    } else {
        "This origin is neither HTTPS nor loopback, so it is not a secure context: no service \
         worker, no push, no install — and a WebAuthn RP ID must be a registrable domain, which \
         an IP address can never be."
    };
    let check = Check::new(
        "tier",
        if tier.secure_context {
            super::Status::Ok
        } else {
            super::Status::Warn
        },
        format!("{capabilities}. {why}"),
    );
    check.fix("point a hostname at this machine, give it a certificate, and set server.origin to it")
}

/// Own certificate, or a proxy in front. Behind a proxy that is not listed in `trust_proxy`, every
/// client arrives from the proxy's address, so one stranger's wrong guesses rate-limit them all.
fn tls(config: &Config) -> Check {
    if config.server.tls.enabled {
        return own_certificate(config);
    }
    let listed = &config.server.trust_proxy;
    if !listed.is_empty() {
        return Check::ok(
            "tls",
            format!(
                "no own certificate; X-Forwarded-For is believed only from {}",
                addresses(listed)
            ),
        );
    }
    if let Some(host) = config.server.public_origin() {
        return Check::warn(
            "tls",
            format!(
                "the origin names {host}, so a proxy is in front, but trust_proxy lists none: every \
                 client looks like the proxy, and one stranger's wrong guesses rate-limit them all"
            ),
        )
        .fix("set server.trust_proxy to the address the proxy connects from (the proxy check names it)");
    }
    if config.server.exposed() {
        return Check::warn(
            "tls",
            "no certificate and no proxy — every keystroke and every frame crosses this network \
             in the clear",
        )
        .fix("put a proxy with a certificate in front, or set server.tls in config.toml");
    }
    Check::ok(
        "tls",
        "no certificate, and none needed: nothing off this machine can reach the node",
    )
}

fn own_certificate(config: &Config) -> Check {
    let tls = &config.server.tls;
    for (label, path) in [("cert", &tls.cert), ("key", &tls.key)] {
        if path.is_empty() {
            return Check::fail(
                "tls",
                format!("server.tls.enabled is set but tls.{label} is empty"),
            )
            .fix("set server.tls.cert and server.tls.key in config.toml");
        }
        if !Path::new(path).exists() {
            return Check::fail("tls", format!("tls.{label} {path} does not exist"))
                .fix(format!("point server.tls.{label} at a readable PEM file"));
        }
    }
    if let Some(mode) = super::host::mode(Path::new(&tls.key)).filter(|m| m & 0o077 != 0) {
        return Check::fail(
            "tls",
            format!(
                "the private key {} is {:o}, readable beyond its owner",
                tls.key, mode
            ),
        )
        .fix(format!("chmod 600 {}", tls.key));
    }
    match cert::expiry(Path::new(&tls.cert)) {
        Err(e) => Check::fail("tls", format!("{} is not a usable certificate: {e}", tls.cert))
            .fix("replace it with the PEM certificate chain the proxy or CA issued"),
        Ok(days) if days < 0 => Check::fail("tls", format!("the certificate expired {} days ago", -days))
            .fix("renew it; browsers will refuse the origin until you do"),
        Ok(days) if days < 14 => Check::warn("tls", format!("the certificate expires in {days} days"))
            .fix("renew it before it does"),
        Ok(days) => Check::ok("tls", format!("own certificate, valid for another {days} days")),
    }
}

/// The address the node last saw a request bearing `X-Forwarded-For` connect from, which is the
/// proxy's as this host sees it — behind Docker or on another machine, rarely the one you'd guess.
pub fn proxied(config: &Config, state_dir: &Path) -> Option<Check> {
    let wanted = !config.server.trust_proxy.is_empty() || config.server.public_origin().is_some();
    let seen = std::fs::read_to_string(Config::proxied_from(state_dir))
        .ok()
        .and_then(|s| s.trim().parse::<std::net::IpAddr>().ok());
    let Some(seen) = seen else {
        return wanted.then(|| {
            Check::warn(
                "proxy",
                "no request bearing X-Forwarded-For has reached this node yet, so the proxy's \
                 address is unknown",
            )
            .fix(format!(
                "open {} through the proxy, then run kampr doctor again",
                config.origin()
            ))
        });
    };
    if config.server.trust_proxy.contains(&seen) {
        return Some(Check::ok(
            "proxy",
            format!("the last proxied request came from {seen}, which trust_proxy lists"),
        ));
    }
    Some(
        Check::warn(
            "proxy",
            format!(
                "the last request bearing X-Forwarded-For came from {seen}, which trust_proxy does \
                 not list, so the node keyed it on {seen} and ignored the header"
            ),
        )
        .fix(format!(
            "if {seen} is your proxy, set trust_proxy = [\"{seen}\"] under [server]"
        )),
    )
}

fn addresses(list: &[std::net::IpAddr]) -> String {
    list.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

#[cfg(test)]
mod tests {
    use super::super::Status;
    use super::*;

    fn config() -> Config {
        Config::bootstrap("x")
    }

    #[test]
    fn a_loopback_node_with_no_certificate_is_healthy() {
        let c = config();
        assert_eq!(bind(&c).status, Status::Ok);
        assert_eq!(tls(&c).status, Status::Ok);
        assert_eq!(tier(&c).status, Status::Ok, "loopback is a secure context");
    }

    #[test]
    fn an_ip_origin_says_passkeys_are_impossible_rather_than_missing() {
        let mut c = config();
        c.server.origin = "http://192.168.1.24:8790".into();
        let check = tier(&c);
        assert_eq!(check.status, Status::Warn);
        assert!(check.detail.contains("passkeys no"), "{}", check.detail);
        assert!(check.detail.contains("registrable domain"), "{}", check.detail);
    }

    #[test]
    fn a_hostname_with_a_certificate_is_tier_one_and_says_nothing_is_locked() {
        let mut c = config();
        c.server.origin = "https://kampr.example.com".into();
        let check = tier(&c);
        assert_eq!(check.status, Status::Ok);
        assert!(check.detail.contains("passkeys yes"), "{}", check.detail);
    }

    #[test]
    fn an_exposed_bind_is_a_warning_and_says_what_it_means() {
        let mut c = config();
        c.server.bind = "0.0.0.0:8790".into();
        let check = bind(&c);
        assert_eq!(check.status, Status::Warn);
        assert!(check.detail.contains("every terminal"), "{}", check.detail);
        assert!(check.fix.is_some());
    }

    /// Listing the proxy is what makes an open bind safe to trust it from: anyone else's header
    /// is ignored, so there is nothing left to forge.
    #[test]
    fn a_listed_proxy_is_healthy_whatever_the_bind() {
        let mut c = config();
        c.server.trust_proxy = vec!["192.168.1.6".parse().unwrap()];
        c.server.bind = "0.0.0.0:8790".into();
        let check = tls(&c);
        assert_eq!(check.status, Status::Ok, "{}", check.detail);
        assert!(check.detail.contains("192.168.1.6"), "{}", check.detail);
    }

    #[test]
    fn a_public_origin_with_no_proxy_listed_warns_that_every_client_shares_one_limit() {
        let mut c = config();
        c.server.origin = "https://kampr.example.com".into();
        let check = tls(&c);
        assert_eq!(check.status, Status::Warn, "{}", check.detail);
        assert!(check.detail.contains("trust_proxy"), "{}", check.detail);

        c.server.tls.enabled = true;
        assert_ne!(
            tls(&c).detail,
            check.detail,
            "a node with its own certificate has no proxy to list"
        );
    }

    #[test]
    fn the_proxy_check_names_the_address_the_node_last_saw_a_proxied_request_from() {
        let state = tempfile::tempdir().expect("a state dir");
        let mut c = config();
        assert!(
            proxied(&c, state.path()).is_none(),
            "no proxy, nothing seen: nothing to say"
        );

        c.server.origin = "https://kampr.example.com".into();
        let unseen = proxied(&c, state.path()).expect("a public origin wants a proxy");
        assert_eq!(unseen.status, Status::Warn, "{}", unseen.detail);

        std::fs::write(Config::proxied_from(state.path()), "192.168.1.6\n").unwrap();
        let unlisted = proxied(&c, state.path()).expect("a check");
        assert_eq!(unlisted.status, Status::Warn, "{}", unlisted.detail);
        assert!(unlisted.detail.contains("192.168.1.6"), "{}", unlisted.detail);
        assert!(
            unlisted
                .fix
                .as_deref()
                .is_some_and(|f| f.contains("trust_proxy = [\"192.168.1.6\"]")),
            "{:?}",
            unlisted.fix
        );

        c.server.trust_proxy = vec!["192.168.1.6".parse().unwrap()];
        let listed = proxied(&c, state.path()).expect("a check");
        assert_eq!(listed.status, Status::Ok, "{}", listed.detail);
    }

    #[test]
    fn a_certificate_that_is_not_there_is_a_failure_rather_than_a_surprise_at_boot() {
        let mut c = config();
        c.server.tls.enabled = true;
        c.server.tls.cert = "/nowhere/cert.pem".into();
        c.server.tls.key = "/nowhere/key.pem".into();
        let check = tls(&c);
        assert_eq!(check.status, Status::Fail);
        assert!(check.detail.contains("does not exist"), "{}", check.detail);
    }
}
