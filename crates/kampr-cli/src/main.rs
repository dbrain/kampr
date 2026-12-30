mod dirs;
mod doctor;
mod gate;
mod herdr_bin;
mod hook;
mod hosted;
mod init;
mod mesh;
mod native;
mod pairing;
mod peer_stdio;
mod recovery;
mod report;
mod resize;
mod restored;
mod service;
mod setup;
mod ssh;
mod update;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use dirs::Dirs;
use kampr_node::{Config, Node, http};
use report::Local;

#[derive(Debug, Parser)]
#[command(name = "kampr", version, about = "Remote access to your herd")]
struct Cli {
    /// No subcommand opens this machine's herd, exactly as bare `herdr` opens a session.
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    dirs: Dirs,
    /// Open this machine's own herd even when it is paired with its hub
    #[arg(long)]
    local: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Write config, generate this node's identity, and print a URL and a pairing code
    Init {
        #[command(flatten)]
        dirs: Dirs,
        #[arg(long)]
        name: Option<String>,
        /// `host:port`. Loopback by default; anything else is reachable from the network, and
        /// anything that pairs there can type into every terminal on this host.
        #[arg(long)]
        bind: Option<String>,
        /// The one URL clients will use. Set this before enrolling a passkey — a passkey is
        /// bound to an origin and does not survive a change of one.
        #[arg(long)]
        origin: Option<String>,
        /// Rewrite config.toml from defaults, carrying the identity, the bind, the origin, the
        /// proxy settings, `[mesh]` and `[[ssh]]` forward. It says what it keeps and what it resets.
        #[arg(long)]
        force: bool,
        /// Mint a new node identity as well. Every enrolled passkey and every mesh peer pinned to
        /// the old one stops working, so it is never implied by --force.
        #[arg(long)]
        new_identity: bool,
    },
    /// Save a herd on another machine, so a bare `kampr` opens it with no arguments
    Connect {
        #[command(flatten)]
        dirs: Dirs,
        /// The node's URL, as its `kampr setup` printed it, or the unlock link `kampr gate` prints
        /// for one behind a gate. Defaults to this machine's mesh hub
        url: Option<String>,
        /// A pairing code from that node's `kampr setup`
        #[arg(long)]
        code: String,
        /// The gate secret of a node behind `kampr gate`, or its unlock link
        #[arg(long)]
        gate: Option<String>,
        /// What to call this herd locally. Defaults to the host in the URL
        #[arg(long)]
        name: Option<String>,
        /// What that node calls this device. Defaults to `cli@<hostname>`
        #[arg(long)]
        device: Option<String>,
    },
    /// Run the node
    Serve {
        #[command(flatten)]
        dirs: Dirs,
        /// Serve the host that spawned this process over stdin and stdout, as its child node,
        /// with the identity it hands over in KAMPR_PEER_STDIO. Binds no port.
        #[arg(long)]
        peer_stdio: bool,
    },
    /// Pair devices, revoke them, and install the service; and report the tier ladder
    Setup {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// What this node is and whether it is reachable
    Status {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// Print the node's URL
    Url {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// Pair a device from the command line
    Pair {
        #[command(flatten)]
        dirs: Dirs,
        #[arg(long)]
        readonly: bool,
    },
    /// Get back in with the recovery code, when no paired device is left
    Recover {
        #[command(flatten)]
        dirs: Dirs,
        /// Issue a fresh code and retire the current one. For a paper record that was lost, or a
        /// node that predates recovery codes.
        #[arg(long)]
        new: bool,
        #[arg(long, default_value = "recovered")]
        name: String,
    },
    /// Check everything that has to be true for this node to work, and say what is not
    Doctor {
        #[command(flatten)]
        dirs: Dirs,
        #[arg(long)]
        json: bool,
    },
    /// Give a pane a real width, when it was born too small to use
    ///
    /// The only command that reshapes a pane. It claims the PTY, resizes, hands it straight back,
    /// and then measures — a headless pane keeps the new size, one with a desk attached does not.
    Resize {
        #[command(flatten)]
        dirs: Dirs,
        #[arg(long)]
        cols: u32,
        #[arg(long)]
        rows: u32,
        /// Defaults to the only pane, when there is only one.
        #[arg(long)]
        pane: Option<String>,
    },
    /// The outer lock for a node on the internet: a secret Caddy checks before anything reaches it
    Gate {
        #[command(flatten)]
        dirs: Dirs,
        /// The node's address as Caddy reaches it. Defaults to the bind, with this machine's LAN
        /// address for a wildcard
        #[arg(long)]
        upstream: Option<String>,
        #[command(subcommand)]
        action: Option<GateAction>,
    },
    /// Join hosts into one herd
    Mesh {
        #[command(subcommand)]
        action: MeshAction,
    },
    /// Run machines that have no hub to join, over your own ssh
    Ssh {
        #[command(subcommand)]
        action: SshAction,
    },
    /// Replace this binary with the latest release, verifying it first
    Update {
        #[command(flatten)]
        dirs: Dirs,
        /// Say what is available and install nothing
        #[arg(long)]
        check: bool,
        /// A release tag rather than the latest — for going back to one that worked
        #[arg(long)]
        version: Option<String>,
    },
    /// Install or remove the user service that keeps the node running
    Service {
        action: ServiceAction,
        #[command(flatten)]
        dirs: Dirs,
    },
    /// Start a session that outlives this terminal, and attach to it
    New {
        #[command(flatten)]
        dirs: Dirs,
        /// Print the session's id and leave it running unattached
        #[arg(short, long)]
        detached: bool,
        #[arg(long)]
        cwd: Option<std::path::PathBuf>,
        #[arg(long)]
        label: Option<String>,
        /// Defaults to the login shell
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// List this machine's sessions
    Ls {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// What would come back after a reboot: the Claude conversations and programs the node keeps
    Resume {
        #[command(subcommand)]
        action: ResumeAction,
    },
    /// Show a session in this terminal. Closing the terminal detaches; the session keeps running
    Attach {
        #[command(flatten)]
        dirs: Dirs,
        /// A session id, or any prefix of one that names a single session
        id: String,
        /// Set by the command herdr re-runs after a restart: an id the machine lost starts a shell
        /// instead of failing
        #[arg(long, hide = true)]
        restored: bool,
    },
    #[command(hide = true)]
    Keep { dir: std::path::PathBuf },
    #[command(hide = true)]
    Hook {
        #[arg(long)]
        socket: std::path::PathBuf,
    },
    /// Say that something has happened, for the automations on this machine's hub to act on
    Fire {
        /// What happened, as a rule's condition names it: `deploy-done`
        name: String,
        /// Fields a rule can filter on or put in a command: `env=prod`
        #[arg(value_name = "FIELD=VALUE")]
        fields: Vec<String>,
        /// The node's hooks socket
        #[arg(long, env = "KAMPR_HOOK_SOCKET", default_value = "default")]
        socket: std::path::PathBuf,
    },
    /// Serve the herd to an agent over MCP on stdio: `claude mcp add --scope user kampr -- kampr mcp`
    Mcp {
        #[command(flatten)]
        dirs: Dirs,
        /// Who the operator's card says is asking
        #[arg(long, default_value = "Claude")]
        agent: String,
        /// The node's hooks socket, which shows the operator the card that grants this agent
        #[arg(long, env = "KAMPR_HOOK_SOCKET", default_value = "default")]
        socket: std::path::PathBuf,
        /// What the operator's approvals call this agent [default: the directory it runs in]
        #[arg(long, env = "KAMPR_SESSION")]
        session: Option<String>,
    },
    /// What a hub runs on this machine over ssh
    #[command(hide = true)]
    Hosted {
        #[command(flatten)]
        dirs: Dirs,
        /// Say what would stand in the way, and change nothing
        #[arg(long)]
        check: bool,
    },
}

#[derive(Debug, Subcommand)]
enum SshAction {
    /// Add a machine. It needs kampr installed, and a login that asks nothing
    Add {
        #[command(flatten)]
        dirs: Dirs,
        /// `user@host`, or a `Host` from ~/.ssh/config
        target: String,
        /// What the herd calls it. Defaults to the host
        #[arg(long)]
        name: Option<String>,
        /// Where kampr is on that machine, when its login does not find it
        #[arg(long)]
        path: Option<String>,
        /// The ssh program to run here
        #[arg(long)]
        program: Option<String>,
    },
    /// The machines this node runs over ssh
    List {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// Stop running a machine. Its sessions stay there
    Remove {
        #[command(flatten)]
        dirs: Dirs,
        name: String,
    },
}

#[derive(Debug, Subcommand)]
enum ResumeAction {
    /// Every record, the sessions still running included
    Ls {
        #[command(flatten)]
        dirs: Dirs,
    },
}

#[derive(Debug, Subcommand)]
enum GateAction {
    /// Replace the secret. Every device has to open the new unlock link
    Rotate {
        #[command(flatten)]
        dirs: Dirs,
    },
}

#[derive(Debug, Subcommand)]
enum MeshAction {
    /// Print a single-use join code for another node, and this node's fingerprint
    Invite {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// Join a hub. Runs on the node that dials out, which is the one that need not be reachable
    Join {
        #[command(flatten)]
        dirs: Dirs,
        /// The hub's URL, as `kampr mesh invite` printed it
        #[arg(long)]
        hub: String,
        #[arg(long)]
        code: String,
        /// The hub fingerprint to confirm. Without it the key is pinned on trust at first sight
        #[arg(long)]
        fingerprint: Option<String>,
        #[arg(long)]
        name: Option<String>,
        /// The gate secret of a hub behind `kampr gate`, or its unlock link
        #[arg(long)]
        gate: Option<String>,
        /// Join over ws:// to an address that is not private
        #[arg(long)]
        insecure: bool,
    },
    /// Who may connect to this node, and which hubs it dials
    List {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// Cut a node off. Takes a name, node id, fingerprint or key
    Revoke {
        #[command(flatten)]
        dirs: Dirs,
        node: String,
    },
    /// Forget a node entirely, so it is not even listed as revoked
    Forget {
        #[command(flatten)]
        dirs: Dirs,
        node: String,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ServiceAction {
    Install,
    Uninstall,
    Status,
    /// Rewrite an installed launchd agent from this build's template and reload it
    Refresh,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.command.as_ref().is_some_and(Command::only_prints) {
        // Rust ignores SIGPIPE, so a listing piped into `head` panics on its next line instead of
        // stopping. Only here: a node or keeper must answer a closed socket or PTY with an error.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    // Before the runtime exists: a keeper is one thread that re-execs itself (docs/17 §1), and an
    // attach takes its terminal's signals for itself.
    match cli.command {
        Some(Command::Keep { dir }) => kampr_keep::serve(&dir),
        Some(Command::Hook { socket }) => {
            hook::run(&socket);
            Ok(())
        }
        Some(Command::Fire { name, fields, socket }) => hook::fire(&socket, &name, &fields),
        Some(Command::New {
            dirs,
            detached,
            cwd,
            label,
            command,
        }) => native::new(
            &dirs,
            native::New {
                detached,
                cwd,
                label,
                argv: command,
            },
        ),
        Some(Command::Ls { dirs }) => native::ls(&dirs),
        Some(Command::Resume {
            action: ResumeAction::Ls { dirs },
        }) => native::resume_ls(&dirs),
        Some(Command::Attach { dirs, id, restored }) => native::attach(&dirs, &id, restored),
        Some(Command::Serve {
            dirs,
            peer_stdio: true,
        }) => peer_stdio::run(&dirs),
        Some(Command::Hosted { dirs, check }) => hosted::run(&dirs, check),
        _ => run(cli),
    }
}

impl Command {
    fn only_prints(&self) -> bool {
        matches!(
            self,
            Command::Ls { .. }
                | Command::Resume { .. }
                | Command::Url { .. }
                | Command::Ssh {
                    action: SshAction::List { .. }
                }
                | Command::Mesh {
                    action: MeshAction::List { .. }
                }
        )
    }
}

#[tokio::main]
async fn run(cli: Cli) -> Result<()> {
    let Some(command) = cli.command else {
        return open(&cli.dirs, cli.local).await;
    };
    match command {
        Command::Init {
            dirs,
            name,
            bind,
            origin,
            force,
            new_identity,
        } => {
            init::run(
                &dirs.config(),
                &dirs.state(),
                init::Init {
                    node_name: name,
                    bind,
                    origin,
                    force,
                    new_identity,
                },
            )
            .await
        }
        Command::Connect {
            dirs,
            url,
            code,
            gate,
            name,
            device,
        } => {
            let hub = kampr_client::resolve::local_hub(&dirs.config(), dirs.state_override()).await;
            let (address, name) = match (url, hub) {
                (Some(url), Some(hub)) => (kampr_client::Address::parse(&url).or_gate(&hub.address), name),
                (Some(url), None) => (kampr_client::Address::parse(&url), name),
                (None, Some(hub)) => (hub.address, name.or(Some(hub.name))),
                (None, None) => anyhow::bail!(
                    "no URL given, and this machine's node is not a mesh peer with a hub to default to"
                ),
            };
            let paired = kampr_client::pair(
                &dirs.config(),
                &address.behind(gate.as_deref()),
                &code,
                name.as_deref(),
                device.as_deref(),
            )
            .await?;
            println!("paired with {} as {}", paired.origin, paired.device);
            println!("`kampr` with no arguments now opens {}", paired.name);
            Ok(())
        }
        Command::Serve { dirs, .. } => serve(&dirs).await,
        Command::Setup { dirs } => setup::run(&dirs.config(), dirs.state_override()).await,
        Command::Status { dirs } => status(&dirs).await,
        Command::Url { dirs } => {
            println!("{}", Config::load(&dirs.config())?.origin());
            Ok(())
        }
        Command::Pair { dirs, readonly } => {
            let local = Local::open(&dirs.config(), dirs.state_override()).await?;
            let role = if readonly {
                kampr_auth::Role::Readonly
            } else {
                kampr_auth::Role::Full
            };
            let pairing = pairing::create(&local, role).await?;
            println!("{}", pairing.code);
            pairing::arm(&local, &pairing).await
        }
        Command::Recover { dirs, new, name } => {
            let local = Local::open(&dirs.config(), dirs.state_override()).await?;
            if new {
                recovery::issue(&local).await
            } else {
                recovery::redeem(&local, &name).await
            }
        }
        Command::Doctor { dirs, json } => doctor::run(&dirs, json).await,
        Command::Resize {
            dirs,
            cols,
            rows,
            pane,
        } => resize::run(&dirs.config(), cols, rows, pane).await,
        Command::Gate {
            dirs,
            upstream,
            action,
        } => match action {
            None => gate::show(&dirs, upstream),
            Some(GateAction::Rotate { dirs }) => gate::rotate(&dirs),
        },
        Command::Mesh { action } => match action {
            MeshAction::Invite { dirs } => mesh::invite(&dirs.config(), dirs.state_override()).await,
            MeshAction::Join {
                dirs,
                hub,
                code,
                fingerprint,
                name,
                gate,
                insecure,
            } => {
                mesh::join(
                    &dirs.config(),
                    dirs.state_override(),
                    mesh::Join {
                        hub,
                        code,
                        expect: fingerprint,
                        name,
                        gate,
                        insecure,
                    },
                )
                .await
            }
            MeshAction::List { dirs } => mesh::list(&dirs.config(), dirs.state_override()).await,
            MeshAction::Revoke { dirs, node } => {
                mesh::revoke(&dirs.config(), dirs.state_override(), &node).await
            }
            MeshAction::Forget { dirs, node } => {
                mesh::forget(&dirs.config(), dirs.state_override(), &node).await
            }
        },
        Command::Ssh { action } => match action {
            SshAction::Add {
                dirs,
                target,
                name,
                path,
                program,
            } => {
                ssh::add(
                    &dirs.config(),
                    ssh::Add {
                        target,
                        name,
                        path,
                        program,
                    },
                )
                .await
            }
            SshAction::List { dirs } => ssh::list(&dirs.config()),
            SshAction::Remove { dirs, name } => {
                ssh::remove(&dirs.config(), dirs.state_override(), &name).await
            }
        },
        Command::Mcp {
            dirs,
            agent,
            socket,
            session,
        } => {
            let cwd = std::env::current_dir()?.display().to_string();
            let asking = kampr_mcp::Asking {
                socket: hook::named(&socket)?,
                agent,
                host: kampr_client::hostname(),
                session: session.unwrap_or_else(|| kampr_core::naming::home_relative(&cwd).into_owned()),
                cwd,
            };
            kampr_mcp::serve(dirs.config(), dirs.state_dir.clone(), asking).await
        }
        Command::Update { dirs, check, version } => {
            update::run(
                &dirs.config(),
                dirs.state_override(),
                update::Update { check, version },
            )
            .await
        }
        Command::Keep { .. }
        | Command::Hook { .. }
        | Command::Fire { .. }
        | Command::Hosted { .. }
        | Command::New { .. }
        | Command::Ls { .. }
        | Command::Resume { .. }
        | Command::Attach { .. } => {
            unreachable!("served before the runtime starts")
        }
        Command::Service { action, dirs } => match action {
            ServiceAction::Install => {
                // Loaded rather than guessed: `serve` resolves the state directory from the
                // config, so a unit that guessed the XDG default would supervise a node that
                // came up on an empty database and a fresh VAPID key.
                let mut config = Config::load(&dirs.config())?;
                // Before the unit is written, and whether or not writing it succeeds: a login
                // shell can find herdr and the manager the unit runs under cannot.
                let pin = herdr_bin::record(&mut config, &dirs.config())?;
                let installed = service::install(
                    &std::env::current_exe()?,
                    &dirs.config(),
                    &config.resolve_state_dir(dirs.state_override()),
                    std::env::var("HERDR_SOCKET_PATH").ok().as_deref(),
                )?;
                println!("installed {}", installed.path.display());
                match pin.found() {
                    true => println!("herdr     {}", pin.note()),
                    false => eprintln!("kampr: {}", pin.note()),
                }
                println!("start it with: {}", service::start_hint());
                if let Some(note) = installed.reboot.note() {
                    println!();
                    println!("{note}");
                }
                Ok(())
            }
            ServiceAction::Uninstall => {
                let state = Config::load(&dirs.config())
                    .map(|c| c.resolve_state_dir(dirs.state_override()))
                    .unwrap_or_else(|_| dirs.state());
                service::uninstall()?;
                println!("removed. Config and devices are kept at:");
                println!("  {}", dirs.config().display());
                println!("  {}", state.display());
                println!("Delete both to reset — every paired device loses access.");
                Ok(())
            }
            ServiceAction::Status => {
                println!("{}", service::status());
                Ok(())
            }
            ServiceAction::Refresh => {
                match service::refresh()? {
                    true => println!("refreshed dev.kampr.node from this build's template"),
                    false => println!("no launchd agent to refresh"),
                }
                Ok(())
            }
        },
    }
}

/// `kampr` with no arguments: find this machine's herd and open it.
///
/// The resolution ladder is [`kampr_client::resolve`]'s and the refusal at the bottom of it
/// prints how to pair rather than asking a question — a command that blocks on a prompt cannot be
/// run from a script, and there is nothing here for a person to type that a flag could not carry.
async fn open(dirs: &Dirs, local: bool) -> Result<()> {
    let resolved = match kampr_client::resolve(&dirs.config(), dirs.state_override(), local).await {
        Ok(resolved) => resolved,
        Err(e) => {
            eprintln!("kampr: {e}");
            std::process::exit(1);
        }
    };
    kampr_tui::run(resolved).await
}

async fn serve(dirs: &Dirs) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("KAMPR_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let config = Config::load(&dirs.config())?;
    let origin = config.origin();
    let state_dir = config.resolve_state_dir(dirs.state_override());
    let node = Node::start(config, &state_dir).await?;
    tracing::info!(
        node = %node.config.node_name,
        id = %node.config.node_id,
        %origin,
        tier = node.auth.tier().tier,
        "kampr node listening"
    );
    http::serve(node).await
}

async fn status(dirs: &Dirs) -> Result<()> {
    let local = Local::open(&dirs.config(), dirs.state_override()).await?;
    let url = local.config.origin();
    let devices = local.auth.devices().await?;
    let active = devices.iter().filter(|d| d.active(kampr_auth::now())).count();
    // From the cache the node's own once-a-day check writes, never a request: status has to
    // answer on a machine with no route out, and in the time it takes to read a file.
    let waiting = kampr_node::update::available(
        &local.config,
        &local.config.resolve_state_dir(dirs.state_override()),
    );
    match waiting {
        Some(available) => println!(
            "kampr {} — {available} available, take it with `kampr update`",
            kampr_node::BUILD
        ),
        None => println!("kampr {}", kampr_node::BUILD),
    }
    println!(
        "  node      {} ({})",
        local.config.node_name, local.config.node_id
    );
    println!("  url       {url}");
    println!("{}", report::bind_summary(&local.config));
    println!(
        "  reachable {}",
        if report::reachable(&url).await {
            "yes"
        } else {
            "no"
        }
    );
    println!("  service   {}", service::status());
    if let Some(identity) = &local.identity {
        println!("  identity  {}", identity.fingerprint());
    }
    println!("  devices   {active} paired, {} total", devices.len());
    println!("{}", report::tier_summary(local.auth.tier()));
    Ok(())
}
