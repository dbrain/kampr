use crate::gate::{Answers, Gate, Gated};
use crate::link::Link;
use crate::report;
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
Each command runs in a session on the machine you name, which keeps going if you stop waiting, \
keeps its output for kampr_output and kampr_grep, and shows up in the operator's Kampr app, where \
they can watch it or take it over. kampr_run waits for the command to finish or ask something; \
answer a question with kampr_send. A password prompt is never yours to answer: tell the operator. \
Remove sessions you no longer need with kampr_stop.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RunArgs {
    /// The machine to run on, by its name in the herd (see kampr_nodes).
    pub node: String,
    /// A line for a non-interactive shell: pipes, &&, quotes and globs mean what they mean there.
    pub command: String,
    /// The directory to run it in. Defaults to the machine's home directory.
    pub cwd: Option<String>,
    /// How long to wait for it to finish or ask something, in seconds (default 30, at most 600).
    /// A command still running then keeps running; kampr_wait waits again.
    pub wait_secs: Option<u64>,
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

    #[tool(description = "The machines in the herd, and whether each can be reached.")]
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
                .map(|n| {
                    let reach = if n.is_reachable() {
                        "reachable"
                    } else {
                        "unreachable"
                    };
                    let here = if n.kind == "local" {
                        ", this herd's own machine"
                    } else {
                        ""
                    };
                    format!("{} ({reach}{here})", n.name)
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }

    #[tool(
        description = "Run a command on a machine in the herd and wait for it to finish or ask \
        something. Returns the session id, its state and its last lines. The command keeps running \
        if the wait ends first."
    )]
    async fn kampr_run(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<RunArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let node = link.node(&args.node).map_err(text)?;
        let id = link
            .run(&node, &args.command, args.cwd.as_deref())
            .await
            .map_err(text)?;
        self.settled(&link, &id, args.wait_secs).await.map(done)
    }

    #[tool(
        description = "Wait for a session to finish or ask something, then return its state and \
        last lines."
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

    #[tool(description = "The last lines a session printed, scrollback included.")]
    async fn kampr_output(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<OutputArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let pane = link.pane(&args.session).map_err(text)?;
        let count = args.lines.unwrap_or(LINES_DEFAULT).clamp(1, LINES_MOST);
        let lines = link.lines(&pane.id, count).await;
        Ok(done(report::session(
            &link.node_name(&pane.node_id),
            &pane,
            &lines,
        )))
    }

    #[tool(
        description = "Search the whole output of one session, or of every session this agent \
        started, newest match first."
    )]
    async fn kampr_grep(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<GrepArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let sessions: Vec<String> = match &args.session {
            Some(id) => vec![link.pane(id).map_err(text)?.id],
            None => link.own().into_iter().map(|p| p.id).collect(),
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
        let pane = link.pane(&args.session).map_err(text)?;
        let mut typed = args.text;
        if args.enter.unwrap_or(true) {
            typed.push('\r');
        }
        link.input(&pane.id, &typed).await.map_err(text)?;
        Ok(done(format!("typed into {}", pane.id)))
    }

    #[tool(description = "The sessions this agent started, with how each stands.")]
    async fn kampr_ls(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        let own = link.own();
        if own.is_empty() {
            return Ok(done("this agent has no sessions".into()));
        }
        Ok(done(
            own.iter()
                .map(|p| {
                    let command = p.fleet.as_ref().map_or("", |f| f.command.as_str());
                    format!(
                        "{} on {}: {}\n  $ {command}",
                        p.id,
                        link.node_name(&p.node_id),
                        report::state(p)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }

    #[tool(description = "End a session if it is still running, and remove it from the herd.")]
    async fn kampr_stop(
        &self,
        ctx: RequestContext<RoleServer>,
        InputResponses(said): InputResponses,
        Parameters(args): Parameters<StopArgs>,
    ) -> Result<CallToolResponse, String> {
        let link = granted!(self, ctx, said);
        link.stop(&args.session).await.map_err(text)?;
        Ok(done(format!("{} is gone", args.session)))
    }

    async fn settled(&self, link: &Link, id: &str, wait_secs: Option<u64>) -> Result<String, String> {
        let within = Duration::from_secs(wait_secs.unwrap_or(WAIT_DEFAULT).min(WAIT_MOST));
        let pane = link.settle(id, within).await.map_err(text)?;
        let lines = link.lines(&pane.id, LINES_DEFAULT).await;
        Ok(report::session(&link.node_name(&pane.node_id), &pane, &lines))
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

fn done(text: String) -> CallToolResponse {
    CallToolResult::success(vec![ContentBlock::text(text)]).into()
}

fn text(e: anyhow::Error) -> String {
    format!("{e:#}")
}
