use kampr_client::admin::{AuditEntry, Change, Device, Grant, Mesh, MeshInvite, PushRule};
use kampr_client::{Api, Minted, PairError, Role, Session};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const PATIENCE: Duration = Duration::from_secs(15);
const ACTIVITY: usize = 50;

pub(super) enum Got {
    Devices(Result<Vec<Device>, String>),
    Grants(Result<Vec<Grant>, String>),
    Audit(String, Result<Vec<AuditEntry>, String>),
    Mesh(Result<Mesh, String>),
    Rules(Result<Vec<PushRule>, String>),
    Minted(Role, Result<Minted, String>),
    Invited(Result<MeshInvite, String>),
    Changed(Change, Result<String, String>),
}

/// The node's routes, asked off the draw loop and answered into it.
pub(super) struct Feeds {
    session: Session,
    answer: UnboundedSender<Got>,
    answers: UnboundedReceiver<Got>,
}

/// The panel already names the node, so a refusal is only what the node said.
fn said(error: PairError) -> String {
    match error {
        PairError::Refused(_, why) => why,
        other => other.to_string(),
    }
}

pub(crate) async fn hushed(session: &Session) -> Result<Vec<PushRule>, PairError> {
    Api::new(session, PATIENCE)?.push_rules().await
}

impl Feeds {
    pub fn new(session: &Session) -> Self {
        let (answer, answers) = unbounded_channel();
        Self {
            session: session.clone(),
            answer,
            answers,
        }
    }

    pub fn next(&mut self) -> Option<Got> {
        self.answers.try_recv().ok()
    }

    fn ask(&self, asking: impl Future<Output = Got> + Send + 'static) {
        let answer = self.answer.clone();
        tokio::spawn(async move {
            let _ = answer.send(asking.await);
        });
    }

    fn api(&self) -> Result<Api, PairError> {
        Api::new(&self.session, PATIENCE)
    }

    pub fn devices(&self) {
        let api = self.api();
        self.ask(async move { Got::Devices(async { api?.devices().await }.await.map_err(said)) });
    }

    pub fn grants(&self) {
        let api = self.api();
        self.ask(async move { Got::Grants(async { api?.grants().await }.await.map_err(said)) });
    }

    pub fn audit(&self, device: &str) {
        let (api, device) = (self.api(), device.to_string());
        self.ask(async move {
            let asked = async { api?.audit(&device, ACTIVITY).await }.await;
            Got::Audit(device, asked.map_err(said))
        });
    }

    pub fn mesh(&self) {
        let api = self.api();
        self.ask(async move { Got::Mesh(async { api?.mesh().await }.await.map_err(said)) });
    }

    pub fn rules(&self) {
        let session = self.session.clone();
        self.ask(async move { Got::Rules(hushed(&session).await.map_err(said)) });
    }

    pub fn mint(&self, role: Role) {
        let session = self.session.clone();
        self.ask(async move { Got::Minted(role, kampr_client::mint(&session, role).await.map_err(said)) });
    }

    pub fn invite(&self) {
        let api = self.api();
        self.ask(async move { Got::Invited(async { api?.invite_machine().await }.await.map_err(said)) });
    }

    pub fn change(&self, change: Change, done: String) {
        let api = self.api();
        self.ask(async move {
            let asked = async { api?.change(&change).await }.await;
            Got::Changed(change, asked.map(|()| done).map_err(said))
        });
    }
}
