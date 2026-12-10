use crate::dirs::Dirs;
use crate::report::qr;
use anyhow::{Context, Result, bail};
use kampr_node::Config;
use std::path::{Path, PathBuf};

const GLOBAL_OPTIONS: &str = "{
\tservers {
\t\ttimeouts {
\t\t\tread_header 10s
\t\t}
\t}
}
";

const COMPOSE: &str = "services:
  caddy:
    env_file: .env
";

pub fn show(dirs: &Dirs, upstream: Option<String>) -> Result<()> {
    let config = Config::load(&dirs.config())?;
    let path = path(&dirs.config());
    let secret = match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text).with_context(|| format!("{} is not a gate secret", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => store(&path)?,
        Err(e) => return Err(e).context(path.display().to_string()),
    };
    let upstream = match upstream {
        Some(upstream) => upstream,
        None => default_upstream(&config)?,
    };
    let origin = config.origin();
    if !origin.starts_with("https://") {
        eprintln!(
            "kampr: {origin} is not https. The gate cookie is Secure, so a browser keeps it only over https."
        );
    }
    unlock(&origin, &secret);
    println!("At the very top of the Caddyfile, before any site (the header and body timeouts):");
    println!();
    println!("{GLOBAL_OPTIONS}");
    println!("The site. The secret is not in it: Caddy reads KAMPR_GATE from its environment.");
    println!();
    println!("{}", site(&origin, &upstream));
    if let Some(forward) = forward_origin(&origin) {
        println!(
            "The forward site, which serves forwarded ports at <port>-<machine>.{}:",
            forward.host
        );
        println!();
        println!("{}", forward_site(&forward.address, &upstream));
        println!(
            "Its names need a DNS-only wildcard record *.{} pointing where {} points, and Caddy",
            forward.host, forward.host
        );
        println!("needs a DNS challenge to get a wildcard certificate for them.");
        println!();
    }
    env_line(&secret);
    println!("And on the Caddy service in docker-compose.yml, then `docker compose up -d caddy`:");
    println!();
    println!("{COMPOSE}");
    println!("In this node's config.toml, under [server], the address Caddy connects from:");
    println!();
    println!("trust_proxy = [\"<LAN IP of the Caddy host>\"]");
    println!();
    println!("Mesh peers pass the unlock link to `kampr mesh join --gate`.");
    Ok(())
}

pub fn rotate(dirs: &Dirs) -> Result<()> {
    let config = Config::load(&dirs.config())?;
    let secret = store(&path(&dirs.config()))?;
    unlock(&config.origin(), &secret);
    env_line(&secret);
    println!("Then `docker compose up -d caddy`. A reload keeps the old secret: a container's");
    println!("environment is fixed when it starts. Every browser and phone, and every mesh peer,");
    println!("needs the new unlock link; the old one now opens nothing.");
    Ok(())
}

fn path(config_dir: &Path) -> PathBuf {
    config_dir.join("gate")
}

fn parse(text: &str) -> Result<String> {
    let secret = text.trim();
    if secret.len() != 64 || !secret.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("expected 64 hex digits; `kampr gate rotate` writes a new one");
    }
    Ok(secret.to_string())
}

fn store(path: &Path) -> Result<String> {
    let secret: String = kampr_auth::secret::random_bytes(32)?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if let Some(dir) = path.parent() {
        kampr_auth::private_dir(dir)?;
    }
    kampr_auth::files::touch_private(path)?;
    std::fs::write(path, format!("{secret}\n")).with_context(|| path.display().to_string())?;
    Ok(secret)
}

fn default_upstream(config: &Config) -> Result<String> {
    let bind = config.bind_addr().context("server.bind")?;
    if bind.ip().is_loopback() {
        eprintln!(
            "kampr: this node binds {bind}, which only a Caddy on this machine can reach. Pass --upstream for another."
        );
    }
    if !bind.ip().is_unspecified() {
        return Ok(bind.to_string());
    }
    match kampr_core::local_node::lan_address() {
        Some(ip) => Ok(std::net::SocketAddr::new(ip, bind.port()).to_string()),
        None => bail!("this node binds {bind} and has no LAN address to offer Caddy; pass --upstream"),
    }
}

fn unlock(origin: &str, secret: &str) {
    let link = format!("{origin}/_gate/{secret}");
    println!("Unlock link. Open it once in every browser and on every phone; it is the secret.");
    println!();
    println!("  {link}");
    println!();
    println!("{}", qr(&link));
}

fn env_line(secret: &str) {
    println!("In the .env beside docker-compose.yml:");
    println!();
    println!("KAMPR_GATE={secret}");
    println!();
}

struct Forward {
    host: String,
    address: String,
}

fn forward_origin(origin: &str) -> Option<Forward> {
    let url = url::Url::parse(origin).ok()?;
    let url::Host::Domain(host) = url.host()? else {
        return None;
    };
    if host == "localhost" {
        return None;
    }
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    Some(Forward {
        address: format!("{}://*.{host}{port}", url.scheme()),
        host: host.to_string(),
    })
}

fn site(origin: &str, upstream: &str) -> String {
    gated_site(origin, &format!("reverse_proxy {upstream}"))
}

fn forward_site(address: &str, upstream: &str) -> String {
    gated_site(
        address,
        &format!("reverse_proxy {upstream} {{\n\t\t\tflush_interval -1\n\t\t}}"),
    )
}

// The cookie is host-only, so /_gate/<secret>/<rest> unlocks and lands on /<rest>: a forward's
// link goes straight to its ticket. A rest starting with / or \ would redirect off-site.
fn gated_site(address: &str, proxy: &str) -> String {
    format!(
        r#"{address} {{
	@gate_unlock path_regexp gate ^/_gate/{{$KAMPR_GATE}}(?:/([^/\\].*)?)?$
	@gate_locked {{
		not header X-Kampr-Gate {{$KAMPR_GATE}}
		not header Cookie *kampr_gate={{$KAMPR_GATE}}*
	}}
	log_skip @gate_unlock
	route {{
		route @gate_unlock {{
			header Set-Cookie "kampr_gate={{$KAMPR_GATE}}; Path=/; Max-Age=31536000; Secure; HttpOnly; SameSite=Lax"
			rewrite /{{re.gate.1}}?{{query}}
			redir {{uri}} 303
		}}
		respond @gate_locked 404
		request_header -X-Kampr-Gate
		request_header Cookie `(^|;\s*)kampr_gate=[^;]*` ""
		request_header Cookie `^;\s*` ""
		{proxy}
	}}
}}
"#
    )
}
