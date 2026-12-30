//! `kampr gate` against the real binary, and what it prints run in a real Caddy in front of a
//! stand-in node that echoes the request it was handed.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

struct Cli {
    config: PathBuf,
    state: PathBuf,
    dir: tempfile::TempDir,
}

impl Cli {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        Self {
            config: dir.path().join("config"),
            state: dir.path().join("state"),
            dir,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_kampr"))
            .args(args)
            .arg("--config-dir")
            .arg(&self.config)
            .arg("--state-dir")
            .arg(&self.state)
            .env("HERDR_SOCKET_PATH", self.dir.path().join("herdr.sock"))
            .stdin(Stdio::null())
            .output()
            .expect("kampr")
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "kampr {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn secret(&self) -> String {
        std::fs::read_to_string(self.config.join("gate"))
            .expect("the gate file")
            .trim()
            .to_string()
    }
}

/// The first block that opens at the start of a line with `opener`, through its closing brace.
fn block(text: &str, opener: &str) -> String {
    let start = text
        .lines()
        .position(|l| l.starts_with(opener) && l.trim_end().ends_with('{'))
        .unwrap_or_else(|| panic!("no block opening with {opener:?} in:\n{text}"));
    let mut out = Vec::new();
    for line in text.lines().skip(start) {
        out.push(line);
        if line == "}" {
            return out.join("\n") + "\n";
        }
    }
    panic!("unclosed block {opener:?} in:\n{text}");
}

#[test]
fn the_secret_is_kept_private_and_reused_until_it_is_rotated() {
    let cli = Cli::new();
    cli.ok(&["init", "--origin", "https://kampr.example.com"]);
    let first = cli.ok(&["gate", "--upstream", "192.168.1.10:8790"]);
    let secret = cli.secret();
    assert_eq!(secret.len(), 64, "{secret}");
    assert!(secret.chars().all(|c| c.is_ascii_hexdigit()), "{secret}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(cli.config.join("gate"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(
        first.contains(&format!("https://kampr.example.com/_gate/{secret}")),
        "{first}"
    );
    assert!(first.contains(&format!("KAMPR_GATE={secret}")), "{first}");
    assert!(first.contains("env_file"), "{first}");
    assert!(first.contains("trust_proxy = ["), "{first}");
    assert!(first.contains("read_header 10s"), "{first}");
    assert!(
        !first.contains("read_body"),
        "Caddy's read_body bounds the whole request, so it cuts every upload longer than it:\n{first}"
    );
    let site = block(&first, "https://kampr.example.com");
    assert!(
        site.contains("log_skip @gate_unlock"),
        "an access log would keep the unlock link, which is the secret:\n{site}"
    );
    assert!(
        !site.contains(&secret),
        "the site block is pasted into a Caddyfile:\n{site}"
    );
    assert!(site.contains("reverse_proxy 192.168.1.10:8790"), "{site}");
    let forward = block(&first, "https://*.kampr.example.com");
    assert!(
        forward.contains("log_skip @gate_unlock"),
        "an access log would keep the unlock link, which is the secret:\n{forward}"
    );
    assert!(!forward.contains(&secret), "{forward}");
    assert!(forward.contains("reverse_proxy 192.168.1.10:8790"), "{forward}");
    assert!(
        forward.contains("flush_interval -1"),
        "a dev server's event stream must not wait in Caddy's buffer:\n{forward}"
    );
    assert!(
        first.contains("DNS-only wildcard record *.kampr.example.com"),
        "{first}"
    );

    let again = cli.ok(&["gate", "--upstream", "192.168.1.10:8790"]);
    assert_eq!(cli.secret(), secret);
    assert!(again.contains(&format!("KAMPR_GATE={secret}")), "{again}");

    let rotated = cli.ok(&["gate", "rotate"]);
    let next = cli.secret();
    assert_ne!(next, secret);
    assert!(rotated.contains(&format!("KAMPR_GATE={next}")), "{rotated}");
    assert!(rotated.contains("docker compose up -d caddy"), "{rotated}");
    assert!(
        rotated.contains(&format!("https://kampr.example.com/_gate/{next}")),
        "{rotated}"
    );
}

enum Caddy {
    Binary,
    Image(String),
}

fn caddy() -> Option<Caddy> {
    if Command::new("caddy")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return Some(Caddy::Binary);
    }
    let images = Command::new("docker")
        .args(["image", "ls", "caddy", "--format", "{{.Repository}}:{{.Tag}}"])
        .output()
        .ok()?;
    let image = String::from_utf8_lossy(&images.stdout)
        .lines()
        .next()?
        .trim()
        .to_string();
    (!image.is_empty()).then_some(Caddy::Image(image))
}

fn caddy_command(
    caddy: &Caddy,
    dir: &Path,
    gate: Option<&str>,
    container: Option<&str>,
    args: &[&str],
) -> Command {
    match caddy {
        Caddy::Binary => {
            let mut c = Command::new("caddy");
            c.args(args)
                .current_dir(dir)
                .env("HOME", dir)
                .env("XDG_DATA_HOME", dir);
            match gate {
                Some(gate) => c.env("KAMPR_GATE", gate),
                None => c.env_remove("KAMPR_GATE"),
            };
            c
        }
        Caddy::Image(image) => {
            let mut c = Command::new("docker");
            c.args(["run", "--rm", "--network", "host", "-v"])
                .arg(format!("{}:/work", dir.display()))
                .args(["-w", "/work"]);
            if let Some(gate) = gate {
                c.arg("-e").arg(format!("KAMPR_GATE={gate}"));
            }
            if let Some(name) = container {
                c.arg(format!("--name={name}"));
            }
            c.arg(image).arg("caddy").args(args);
            c
        }
    }
}

#[test]
fn caddy_accepts_the_printed_caddyfile() {
    let Some(caddy) = caddy() else {
        eprintln!("skipped: no caddy on PATH and no caddy image in docker");
        return;
    };
    let cli = Cli::new();
    cli.ok(&["init", "--origin", "https://kampr.example.com"]);
    let out = cli.ok(&["gate", "--upstream", "192.168.1.10:8790"]);
    let caddyfile = block(&out, "{")
        + "\n"
        + &block(&out, "https://kampr.example.com")
        + "\n"
        + &block(&out, "https://*.kampr.example.com");
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("Caddyfile"), &caddyfile).expect("Caddyfile");
    let validated = caddy_command(
        &caddy,
        dir.path(),
        Some(&cli.secret()),
        None,
        &["validate", "--config", "Caddyfile", "--adapter", "caddyfile"],
    )
    .output()
    .expect("caddy validate");
    assert!(
        validated.status.success(),
        "{}\n{caddyfile}",
        String::from_utf8_lossy(&validated.stderr)
    );

    let unset = caddy_command(
        &caddy,
        dir.path(),
        None,
        None,
        &["validate", "--config", "Caddyfile", "--adapter", "caddyfile"],
    )
    .output()
    .expect("caddy validate");
    assert!(
        !unset.status.success(),
        "a Caddy with no KAMPR_GATE must refuse the site rather than gate on an empty secret"
    );
}

/// Answers every request with the request head it received, so a test can see what reached the
/// node.
fn echo_node() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{head}",
                    head.len()
                );
                let _ = reader.get_mut().write_all(reply.as_bytes());
            });
        }
    });
    port
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct Running(Child, Option<String>);

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(name) = &self.1 {
            let _ = Command::new("docker").args(["rm", "-f", name]).output();
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(caddy: &Caddy, dir: &Path, gate: &str, port: u16) -> Running {
    let name = matches!(caddy, Caddy::Image(_)).then(|| format!("kampr-gate-test-{port}"));
    let mut command = caddy_command(
        caddy,
        dir,
        Some(gate),
        name.as_deref(),
        &["run", "--config", "Caddyfile", "--adapter", "caddyfile"],
    );
    let child = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("caddy run");
    let running = Running(child, name);
    for _ in 0..200 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return running;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("caddy never listened on {port}");
}

fn get(port: u16, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    get_at(port, &format!("127.0.0.1:{port}"), path, headers)
}

fn get_at(port: u16, host: &str, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no status in {response:?}"));
    (status, response)
}

fn forwarded<'a>(response: &'a str, header: &str) -> Vec<&'a str> {
    let body = response.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    body.lines()
        .filter_map(|l| l.split_once(": "))
        .filter(|(name, _)| name.eq_ignore_ascii_case(header))
        .map(|(_, value)| value.trim_end())
        .collect()
}

#[test]
fn caddy_with_the_printed_config_lets_in_only_a_request_that_carries_the_gate() {
    let Some(caddy) = caddy() else {
        eprintln!("skipped: no caddy on PATH and no caddy image in docker");
        return;
    };
    let node = echo_node();
    let port = free_port();
    let origin = format!("http://127.0.0.1:{port}");
    let cli = Cli::new();
    cli.ok(&["init", "--origin", &origin]);
    let out = cli.ok(&["gate", "--upstream", &format!("127.0.0.1:{node}")]);
    assert!(
        !out.contains("*.127"),
        "an address has no subdomains to forward on:\n{out}"
    );
    let secret = cli.secret();
    let global = block(&out, "{").replacen("{\n", "{\n\tadmin off\n", 1);
    let caddyfile = global + "\n" + &block(&out, &origin);
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("Caddyfile"), &caddyfile).expect("Caddyfile");

    let _caddy = serve(&caddy, dir.path(), &secret, port);
    let cookie = format!("kampr_gate={secret}");

    let (status, _) = get(port, "/", &[]);
    assert_eq!(status, 404, "a stranger reaches nothing");
    let (status, _) = get(port, "/", &[("X-Kampr-Gate", "wrong")]);
    assert_eq!(status, 404);
    let (status, _) = get(port, "/", &[("Cookie", "kampr_gate=wrong")]);
    assert_eq!(status, 404);
    let (status, _) = get(port, "/_gate/wrong", &[]);
    assert_eq!(status, 404);

    let (status, response) = get(port, "/api/node", &[("X-Kampr-Gate", &secret)]);
    assert_eq!(status, 200, "{response}");
    assert!(response.contains("GET /api/node"), "{response}");
    assert!(forwarded(&response, "X-Kampr-Gate").is_empty(), "{response}");
    assert!(
        !response.contains(&secret),
        "the node never sees the secret:\n{response}"
    );

    for (sent, kept) in [
        (format!("a=1; {cookie}; b=2"), vec!["a=1; b=2"]),
        (format!("{cookie}; b=2"), vec!["b=2"]),
        (format!("a=1; {cookie}"), vec!["a=1"]),
        (cookie.clone(), vec![]),
    ] {
        let (status, response) = get(port, "/", &[("Cookie", &sent)]);
        assert_eq!(status, 200, "{sent}: {response}");
        assert!(
            !response.contains(&secret),
            "{sent} reached the node:\n{response}"
        );
        let cookies: Vec<_> = forwarded(&response, "Cookie")
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect();
        assert_eq!(cookies, kept, "{sent}");
    }

    assert_unlocks(port, &format!("127.0.0.1:{port}"), &secret);
}

fn assert_unlocks(port: u16, host: &str, secret: &str) {
    let set_cookie =
        format!("Set-Cookie: kampr_gate={secret}; Path=/; Max-Age=31536000; Secure; HttpOnly; SameSite=Lax");
    for (tail, location) in [
        ("", "/"),
        ("/", "/"),
        ("?a=1", "/?a=1"),
        ("/_kampr/open?t=abc&u=%2F", "/_kampr/open?t=abc&u=%2F"),
        ("/a%20b/c", "/a%20b/c"),
        ("//evil.example/x", "/evil.example/x"),
    ] {
        let (status, response) = get_at(port, host, &format!("/_gate/{secret}{tail}"), &[]);
        assert_eq!(status, 303, "{tail}: {response}");
        assert!(
            response.contains(&format!("Location: {location}\r\n")),
            "{tail} must land on {location}:\n{response}"
        );
        assert!(response.contains(&set_cookie), "{tail}: {response}");
    }
    let (status, _) = get_at(port, host, &format!("/_gate/{secret}/%5Cevil.example"), &[]);
    assert_eq!(
        status, 404,
        "a browser reads /\\host as //host, so that tail must not redirect"
    );
}

#[test]
fn caddy_with_the_printed_config_gates_a_forward_host_and_hands_its_host_to_the_node() {
    let Some(caddy) = caddy() else {
        eprintln!("skipped: no caddy on PATH and no caddy image in docker");
        return;
    };
    let node = echo_node();
    let port = free_port();
    let origin = format!("http://kampr.test:{port}");
    let cli = Cli::new();
    cli.ok(&["init", "--origin", &origin]);
    let out = cli.ok(&["gate", "--upstream", &format!("127.0.0.1:{node}")]);
    let secret = cli.secret();
    let global = block(&out, "{").replacen("{\n", "{\n\tadmin off\n", 1);
    let caddyfile =
        global + "\n" + &block(&out, &origin) + "\n" + &block(&out, &format!("http://*.kampr.test:{port}"));
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("Caddyfile"), &caddyfile).expect("Caddyfile");

    let _caddy = serve(&caddy, dir.path(), &secret, port);
    let host = format!("5173-threnody.kampr.test:{port}");

    let (status, _) = get_at(port, &host, "/", &[]);
    assert_eq!(status, 404, "a stranger reaches no forward");
    let (status, _) = get_at(port, &host, "/", &[("Cookie", "kampr_gate=wrong")]);
    assert_eq!(status, 404);

    let (status, response) = get_at(
        port,
        &host,
        "/src/main.ts",
        &[("Cookie", &format!("a=1; kampr_gate={secret}"))],
    );
    assert_eq!(status, 200, "{response}");
    assert_eq!(forwarded(&response, "Host"), vec![host.as_str()], "{response}");
    assert_eq!(forwarded(&response, "Cookie"), vec!["a=1"], "{response}");
    assert!(!response.contains(&secret), "{response}");

    let (status, response) = get_at(port, &host, "/", &[("X-Kampr-Gate", &secret)]);
    assert_eq!(status, 200, "{response}");
    assert!(forwarded(&response, "X-Kampr-Gate").is_empty(), "{response}");

    assert_unlocks(port, &host, &secret);
}

/// A node behind a gate: 404 to a request without the secret, and a refused code to one with it.
fn gated_node(secret: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let origin = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut head = Vec::new();
            for line in BufReader::new(&stream).lines() {
                let line = line.unwrap_or_default().to_lowercase();
                if line.is_empty() {
                    break;
                }
                head.push(line);
            }
            let through = head.iter().any(|line| line.ends_with(&format!(": {secret}")));
            let (status, body) = match through {
                true => ("401 Unauthorized", r#"{"error":"that code is not one of ours"}"#),
                false => ("404 Not Found", ""),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    origin
}

#[test]
fn connect_takes_the_gate_as_a_secret_or_an_unlock_link() {
    let cli = Cli::new();
    let origin = gated_node("s3cret");
    let link = format!("{origin}/_gate/s3cret");
    let stale = format!("{origin}/_gate/old");
    for (url, gate, through) in [
        (&origin, None, false),
        (&origin, Some("wrong"), false),
        (&origin, Some("s3cret"), true),
        (&origin, Some(link.as_str()), true),
        (&stale, Some("s3cret"), true),
    ] {
        let mut args = vec!["connect", url, "--code", "123456"];
        args.extend(gate.iter().flat_map(|gate| ["--gate", gate]));
        let out = cli.run(&args);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success(), "{args:?}: {said}");
        assert_eq!(said.contains("not one of ours"), through, "{args:?}: {said}");
        assert_eq!(said.contains("--gate"), !through, "{args:?}: {said}");
    }
}
