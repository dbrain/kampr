use crate::link::Link;
use kampr_core::grant::MODES;
use rmcp::RoleServer;
use rmcp::model::{InputRequiredResult, InputResponses, ProtocolVersion};
use rmcp::service::RequestContext;
use serde_json::json;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// How long a call waits for the operator to answer the grant card: as long as an approval waits,
/// because both are a person finding their phone.
const GRANT_PATIENCE: Duration = crate::link::APPROVAL;
const FORM: &str = "grant";

type Granted = Option<Result<Arc<Link>, String>>;
/// The mode the operator chose in the agent's own terminal, taken by the ask it answers.
pub type Answers = Arc<watch::Sender<Option<String>>>;
type Ask =
    Arc<dyn Fn(Answers) -> Pin<Box<dyn Future<Output = Result<Arc<Link>, String>> + Send>> + Send + Sync>;

pub(crate) enum Gated {
    Link(Arc<Link>),
    /// The grant is still the operator's to give, and the client can show them a form for it.
    Form(Box<InputRequiredResult>),
}

/// The agent's way to the herd: a link once the operator has granted one, asked for on the node's
/// card from the moment `kampr mcp` starts and, while a call waits, in the agent's own terminal.
#[derive(Clone)]
pub(crate) struct Gate {
    granted: Arc<watch::Sender<Granted>>,
    answers: Answers,
    ask: Option<Ask>,
    question: String,
}

impl Gate {
    pub fn open(link: Arc<Link>) -> Self {
        Self {
            granted: Arc::new(watch::channel(Some(Ok(link))).0),
            answers: Arc::new(watch::channel(None).0),
            ask: None,
            question: String::new(),
        }
    }

    pub fn asking<F, Fut>(question: &str, ask: F) -> Self
    where
        F: Fn(Answers) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Arc<Link>, String>> + Send + 'static,
    {
        let gate = Self {
            granted: Arc::new(watch::channel(None).0),
            answers: Arc::new(watch::channel(None).0),
            ask: Some(Arc::new(move |answers| Box::pin(ask(answers)))),
            question: question.to_string(),
        };
        gate.ask_again();
        gate
    }

    fn ask_again(&self) {
        let Some(ask) = self.ask.clone() else { return };
        let granted = self.granted.clone();
        let answers = self.answers.clone();
        tokio::spawn(async move {
            granted.send_replace(Some(ask(answers).await));
        });
    }

    pub async fn link(
        &self,
        ctx: &RequestContext<RoleServer>,
        said: Option<&InputResponses>,
    ) -> Result<Gated, String> {
        let answer = said.and_then(|said| said.get(FORM));
        match answer.and_then(|a| a["action"].as_str()) {
            Some("accept") => {
                if let Some(mode) = answer.and_then(|a| a["content"]["mode"].as_str()) {
                    self.answers.send_replace(Some(mode.to_string()));
                }
            }
            Some("decline") => {
                self.answers.send_replace(Some("deny".into()));
            }
            _ => {}
        }
        // Only the call that clears a failed ask starts the next one, so calls made together ask once.
        let failed = self.granted.send_if_modified(|granted| {
            let failed = matches!(granted, Some(Err(_)));
            if failed {
                *granted = None;
            }
            failed
        });
        if failed {
            self.ask_again();
        }
        if answer.is_none() && self.granted.borrow().is_none() && shows_forms(ctx) {
            return Ok(Gated::Form(Box::new(self.form())));
        }
        let mut link = self.granted.subscribe();
        match tokio::time::timeout(GRANT_PATIENCE, link.wait_for(Option::is_some)).await {
            Ok(Ok(granted)) => granted
                .clone()
                .unwrap_or_else(|| Err("no grant".into()))
                .map(Gated::Link),
            _ => Err(
                "this agent is waiting for the operator to let it reach the herd: a card asking for \
                 it is on the terminal this agent runs in, in the Kampr app. Try again once it is \
                 answered."
                    .into(),
            ),
        }
    }

    fn form(&self) -> InputRequiredResult {
        let modes: Vec<_> = MODES
            .iter()
            .map(|(key, label, _)| json!({ "const": key, "title": label }))
            .collect();
        serde_json::from_value(json!({
            "resultType": "input_required",
            "inputRequests": { FORM: {
                "method": "elicitation/create",
                "params": {
                    "mode": "form",
                    "message": self.question,
                    "requestedSchema": {
                        "type": "object",
                        "properties": { "mode": { "type": "string", "title": "Allow it to", "oneOf": modes } },
                        "required": ["mode"],
                    },
                },
            }},
        }))
        .expect("a well-formed form")
    }
}

/// A form travels back in the call's own reply only from 2026-07-28, which forbids the server's own
/// requests the older ones used.
fn shows_forms(ctx: &RequestContext<RoleServer>) -> bool {
    ctx.protocol_version()
        .is_some_and(|v| v.as_str() >= ProtocolVersion::V_2026_07_28.as_str())
        && ctx.client_capabilities().is_some_and(|c| c.elicitation.is_some())
}
