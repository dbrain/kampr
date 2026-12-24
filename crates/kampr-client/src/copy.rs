//! The bytes of a `file.copy` the hub allowed, under the ticket it gave (docs/28).

use crate::http::Api;
use crate::pair::PairError;
use crate::resolve::Session;
use futures_util::{Stream, StreamExt, stream};
use reqwest::{Body, Method, Response};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a copy may go without a byte either way. The hub gives up on a stalled one itself in
/// about a minute, so this is for a hub that is no longer there to.
const STALLED: Duration = Duration::from_secs(300);
const LOOKED: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum CopyError {
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Unreachable(#[from] PairError),
    #[error("the connection to the hub was lost part way, so nothing was written")]
    Lost,
    #[error("nothing has moved for {STALLED:?}, so the copy was given up")]
    Stalled,
}

pub struct Copy {
    api: Api,
    path: String,
    moved: Arc<Mutex<Instant>>,
}

impl Copy {
    pub fn new(session: &Session, ticket: &str) -> Result<Self, CopyError> {
        Ok(Self {
            api: Api::unhurried(session)?,
            path: format!("/api/copy/{ticket}"),
            moved: Arc::new(Mutex::new(Instant::now())),
        })
    }

    /// Sends the copy's bytes, or nothing for one between two machines of the herd, and returns
    /// what was put in place. A chunk that is an error ends the body short.
    pub async fn send<E>(
        &self,
        chunks: Option<impl Stream<Item = Result<Vec<u8>, E>> + Send + 'static>,
    ) -> Result<Value, CopyError>
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        let moved = self.moved.clone();
        let body = chunks.map(|chunks| {
            Body::wrap_stream(chunks.inspect(move |_| *moved.lock().unwrap() = Instant::now()))
        });
        let work = async {
            let request = self.api.request(Method::POST, &self.path);
            let response = match self.api.send(request.body(body.unwrap_or_default())).await {
                Ok(response) => response,
                // A hub that gave up on the body closes the connection on it, and what it had to
                // say is lost with that.
                Err(e) => {
                    return Err(match self.why().await {
                        CopyError::Lost => e.into(),
                        why => why,
                    });
                }
            };
            let mut said = Vec::new();
            let mut answer = response.bytes_stream();
            while let Some(piece) = answer.next().await {
                said.extend_from_slice(&piece.map_err(|_| CopyError::Lost)?);
                self.touch();
            }
            let mut said: Value = serde_json::from_slice(&said).map_err(|_| CopyError::Lost)?;
            match said["error"].as_str() {
                Some(why) => Err(CopyError::Refused(why.to_string())),
                None => Ok(said["copied"].take()),
            }
        };
        tokio::select! {
            sent = work => sent,
            () = self.stalled() => Err(CopyError::Stalled),
        }
    }

    /// The bytes of a copy from the herd, ending with an error that says why if they break off.
    pub async fn fetch(self) -> Result<impl Stream<Item = Result<Vec<u8>, CopyError>> + Send, CopyError> {
        let response = tokio::select! {
            response = self.get() => response?,
            () = self.stalled() => return Err(CopyError::Stalled),
        };
        let body = Box::pin(response.bytes_stream());
        Ok(stream::unfold(Some((self, body)), |fetching| async move {
            let (copy, mut body) = fetching?;
            match tokio::time::timeout(STALLED, body.next()).await {
                Ok(None) => None,
                Ok(Some(Ok(chunk))) => Some((Ok(chunk.to_vec()), Some((copy, body)))),
                Ok(Some(Err(_))) => Some((Err(copy.why().await), None)),
                Err(_) => Some((Err(CopyError::Stalled), None)),
            }
        }))
    }

    async fn get(&self) -> Result<Response, CopyError> {
        let response = self.api.send(self.api.request(Method::GET, &self.path)).await?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        let said: Value = response.json().await.unwrap_or_default();
        Err(CopyError::Refused(match said["error"].as_str() {
            Some(why) => why.to_string(),
            None => format!("the hub answered {status}"),
        }))
    }

    /// A response cut short cannot say what cut it, and the hub remembers for whoever asks next.
    async fn why(&self) -> CopyError {
        match self.get().await {
            Err(why @ CopyError::Refused(_)) => why,
            _ => CopyError::Lost,
        }
    }

    fn touch(&self) {
        *self.moved.lock().unwrap() = Instant::now();
    }

    async fn stalled(&self) {
        while self.moved.lock().unwrap().elapsed() < STALLED {
            tokio::time::sleep(LOOKED).await;
        }
    }
}
