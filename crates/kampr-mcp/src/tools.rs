use crate::gate::{Answers, Gate, Gated};
use crate::link::{Link, Stopped};
use crate::report;
use crate::run::Run;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::InputResponses;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResponse, CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

const WAIT_DEFAULT: u64 = 30;
const WAIT_MOST: u64 = 600;
const LINES_DEFAULT: usize = 40;
const LINES_MOST: usize = 2000;
const MATCHES_MOST: usize = 32;

const INSTRUCTIONS: &str = "Run commands on the machines in the operator's Kampr herd, without ssh. \
Each command runs in a session on the machine you name, which keeps going if you stop waiting \
and shows up in the operator's Kampr app, where they can watch it or take it over. kampr_run waits \
for the command to finish or ask something; answer a question with kampr_send. A password prompt \
is never yours to answer: tell the operator. Every kampr_run is a session the operator sees, so \
batch related steps into one command (cd ~/src/app && make && ./run-tests) rather than one call \
each. When later commands need what earlier ones left behind (a directory, an activated venv, \
exported variables), start a shell with shell: true and pass its session as in on the calls after; \
otherwise run one-off commands. A finished session leaves the herd for its machine's history a \
couple of minutes after it ends, and its output stays there for kampr_output and kampr_grep. Stop \
one you no longer need, a shell included, with kampr_stop. To move a file or a directory between \
machines use kampr_copy, not base64 through a terminal.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RunArgs {
    /// The machine to run on, by its name in the herd (see kampr_nodes). Not needed with `in`.
    pub node: Option<String>,
    /// A line for bash: pipes, &&, quotes and globs mean what they mean there. Put related steps in
    /// one line (cd dir && make && ./test) rather than one call each.
    pub command: String,
    /// The directory to run it in. Defaults to the machine's home directory.
    pub cwd: Option<String>,
    /// Run it in a new shell that stays at its prompt afterwards, so later calls can pass this
    /// session as `in` and keep the directory, environment and venv it leaves. Only when that state
    /// matters: a one-off is the default.
    pub shell: Option<bool>,
    /// A shell this agent started with `shell: true`, by its session id: the command is typed into
    /// it at its prompt. Refused while something is still running there.
    #[serde(rename = "in")]
    pub inside: Option<String>,
    /// How long to wait for it to finish or ask something, in seconds (default 30, at most 600).
    /// A command still running then keeps running; kampr_wait waits again.
    pub wait_secs: Option<u64>,
    /// Short words to file the session under in the operator's app: lowercase letters, digits,
    /// -, _ and ., at most 32 characters each.
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WaitArgs {
    /// A session id, as kampr_run or kampr_ls gave it.
    pub session: String,
    /// At most this long, in seconds (default 30, at most 600).
    pub wait_secs: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct OutputArgs {
    pub session: String,
    /// How many of the last lines to return (default 40, at most 2000).
    pub lines: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GrepArgs {
    /// Text to find. With no capital letter it matches either case.
    pub pattern: String,
    /// One session to search. Without it, every session this agent started is searched.
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SendArgs {
    pub session: String,
    /// What to type.
    pub text: String,
    /// Press Enter after it (default true).
    pub enter: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CopyArgs {
    /// What to copy: machine:path for a file or directory on a machine in the herd (see
    /// kampr_nodes), or a plain path for one on the machine you run on. ~ is that machine's home. A
    /// relative path is from the home of the machine it names, or from your own working directory.
    pub from: String,
    /// Where it goes, written the same way. This is the full path it will have; end it with / to
    /// put it in that directory under its own name. Missing directories are made.
    pub to: String,
    /// Replace what is already there (default false, which refuses and says what is in the way). A
    /// directory is merged into the one there: files in both are replaced, the others are left.
    pub overwrite: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StopArgs {
    pub session: String,
}

#[derive(Clone)]
pub struct Kampr {
    gate: Gate,
    tool_router: ToolRouter<Self>,
}

/// Every tool's first step: the call goes on with the agent's link, or comes back as the grant's
/// form for the client to show.
macro_rules! granted {
    ($self:ident, $ctx:ident, $said:ident) => {
        match $self.gate.link(&$ctx, $said.as_ref()).await? {
            Gated::Link(link) => link,
            Gated::Form(form) => return Ok((*form).into()),
        }
    };
}

#[tool_router]
impl Kampr {
    pub fn new(link: Arc<Link>) -> Self {
        Self {
            gate: Gate::open(link),
            tool_router: Self::tool_router(),
        }
    }

    /// Asks for the grant at once, so the operator's card is up before the first call needs it.
    /// `question` is what the agent's own terminal is asked while a call waits on the grant.
    pub fn asking<F, Fut>(question: &str, ask: F) -> Self
    where
        F: Fn(Answers) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Arc<Link>, String>> + Send + 'static,
    {
        Self {
            gate: Gate::asking(question, ask),
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "The machines in the herd: whether each can be reached, its IP addresses, \
        and the TCP ports listening on it (with the command behind each)."
    )]
    async fn kampr_nodes(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let nodes = link.nodes();
        Ok(done(
            nodes
                .iter()
                .map(crate::report::node)
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }

    #[tool(
        description = "Run a command on a machine in the herd and wait for it to finish or ask \
        something. Returns the session id, its state (with the exit code) and its last lines. The \
        command keeps running if the wait ends first. Batch related steps into one command. With \
        shell: true it runs in a new shell that stays open; pass that session as in to run later \
        commands in the same shell, where cd, venvs and exported variables persist."
    )]
    async fn kampr_run(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<RunArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let tags = args.tags.as_deref().unwrap_or_default();
        let id = match (&args.inside, args.shell.unwrap_or(false)) {
            (Some(_), true) => {
                return Err("shell starts a new shell and in names one already running: pass one".into());
            }
            (Some(_), false) if args.cwd.is_some() || !tags.is_empty() => {
                return Err(
                    "a shell keeps the directory and tags it started with; cd in the command instead".into(),
                );
            }
            (Some(id), false) => id.clone(),
            (None, shell) => {
                let named = args
                    .node
                    .as_deref()
                    .ok_or("kampr_run needs node, or in to run in a shell")?;
                let node = link.node(named).map_err(text)?;
                let cwd = args.cwd.as_deref();
                match shell {
                    true => link.shell(&node, cwd, tags).await.map_err(text)?,
                    false => {
                        let id = link.run(&node, &args.command, cwd, tags).await.map_err(text)?;
                        return self.settled(&link, &id, args.wait_secs).await.map(done);
                    }
                }
            }
        };
        let typed = link.type_in(&id, &args.command).await.map_err(text)?;
        let run = link
            .settle_in(&id, &typed, wait(args.wait_secs))
            .await
            .map_err(text)?;
        let finished = match &run {
            Run::Live(pane) => pane
                .fleet
                .as_ref()
                .and_then(|f| f.shell)
                .is_some_and(|s| s.prompts > typed.prompts()),
            Run::Ended(_) => false,
        };
        let lines = match finished {
            true => link.printed(&id, &typed).await,
            false => link.lines(&id, LINES_DEFAULT).await,
        };
        Ok(done(report::typed(
            &link.node_name(run.node_id()),
            &run,
            &args.command,
            finished,
            &lines,
        )))
    }

    #[tool(
        description = "Wait for a session to finish or ask something, then return its state and \
        last lines. A session that has already finished, in the herd or in its machine's history, \
        answers at once."
    )]
    async fn kampr_wait(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<WaitArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        self.settled(&link, &args.session, args.wait_secs).await.map(done)
    }

    #[tool(
        description = "The last lines a session printed, scrollback included, whether it is \
        running or has finished."
    )]
    async fn kampr_output(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<OutputArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let run = link.session(&args.session).await.map_err(text)?;
        let count = args.lines.unwrap_or(LINES_DEFAULT).clamp(1, LINES_MOST);
        let lines = link.lines(run.id(), count).await;
        Ok(done(report::session(
            &link.node_name(run.node_id()),
            &run,
            &lines,
        )))
    }

    #[tool(
        description = "Search the whole output of one session, or of every session this agent \
        started, running or finished, newest match first."
    )]
    async fn kampr_grep(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<GrepArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let sessions: Vec<String> = match &args.session {
            Some(id) => vec![link.session(id).await.map_err(text)?.id().to_string()],
            None => link.own().await.iter().map(|r| r.id().to_string()).collect(),
        };
        let mut out = Vec::new();
        for id in sessions {
            let (total, matches) = link.find(&id, &args.pattern).await.map_err(text)?;
            if total == 0 {
                continue;
            }
            out.push(format!("{id}: {total} matching lines"));
            out.extend(
                matches
                    .iter()
                    .take(MATCHES_MOST)
                    .map(|m| format!("  {}", m.text.trim_end())),
            );
        }
        Ok(done(match out.is_empty() {
            true => format!("nothing matched {:?}", args.pattern),
            false => out.join("\n"),
        }))
    }

    #[tool(
        description = "Type into a session, usually to answer what it is asking. Enter is pressed \
        after the text unless enter is false. Refused at a password prompt, which only a person may \
        answer."
    )]
    async fn kampr_send(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<SendArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let pane = match link.session(&args.session).await.map_err(text)? {
            Run::Live(pane) => *pane,
            Run::Ended(entry) => {
                return Err(format!(
                    "{} has ended and left the herd, so nothing can be typed into it",
                    entry.id
                ));
            }
        };
        let mut typed = args.text;
        if args.enter.unwrap_or(true) {
            typed.push('\r');
        }
        link.input(&pane.id, &typed).await.map_err(text)?;
        Ok(done(format!("typed into {}", pane.id)))
    }

    #[tool(
        description = "The sessions this agent started, with how each stands: the running ones \
        and the most recent finished ones, which say when they ended."
    )]
    async fn kampr_ls(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let own = link.own().await;
        if own.is_empty() {
            return Ok(done("this agent has no sessions".into()));
        }
        Ok(done(
            own.iter()
                .map(|r| {
                    format!(
                        "{} on {}: {}\n  $ {}",
                        r.id(),
                        link.node_name(r.node_id()),
                        report::state(r),
                        r.command()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }

    #[tool(
        description = "Copy a file or a whole directory between machines: from the one you run on \
        to one in the herd, back, or from one in the herd to another. Any size and any bytes. It \
        lands complete or not at all, with its hash checked, and keeps the executable bit. Returns \
        the final path and how many files and bytes were copied. Links that point out of a copied \
        directory, and sockets, pipes and devices in it, are left out and named."
    )]
    async fn kampr_copy(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<CopyArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let copying = crate::copy::copy(&link, &args.from, &args.to, args.overwrite.unwrap_or(false));
        tokio::select! {
            copied = copying => copied.map(done).map_err(text),
            () = ctx.ct.cancelled() => Err("the copy was called off".into()),
        }
    }

    #[tool(
        description = "End a session if it is still running, and remove it from the herd. Its \
        output stays in its machine's history for kampr_output and kampr_grep."
    )]
    async fn kampr_stop(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<StopArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let said = match link.stop(&args.session).await.map_err(text)? {
            Stopped::Now => format!(
                "{} is gone from the herd; its output stays searchable",
                args.session
            ),
            Stopped::AlreadyEnded => format!(
                "{} had already ended and left the herd; its output stays searchable",
                args.session
            ),
        };
        Ok(done(said))
    }

    async fn settled(&self, link: &Link, id: &str, wait_secs: Option<u64>) -> Result<String, String> {
        let run = link.settle(id, wait(wait_secs)).await.map_err(text)?;
        let lines = link.lines(run.id(), LINES_DEFAULT).await;
        Ok(report::session(&link.node_name(run.node_id()), &run, &lines))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Kampr {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("kampr", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

fn wait(secs: Option<u64>) -> Duration {
    Duration::from_secs(secs.unwrap_or(WAIT_DEFAULT).min(WAIT_MOST))
}

fn done(text: String) -> CallToolResponse {
    CallToolResult::success(vec![ContentBlock::text(text)]).into()
}

fn text(e: anyhow::Error) -> String {
    format!("{e:#}")
}
