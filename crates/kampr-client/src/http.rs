use crate::pair::PairError;
use crate::resolve::Session;
use kampr_mesh::dial::GATE_HEADER;
use reqwest::{Client, ClientBuilder, Method, RequestBuilder, Response};
use serde_json::Value;
use std::time::Duration;

const CONNECTED: Duration = Duration::from_secs(10);
const KEPT_ALIVE: Duration = Duration::from_secs(20);

/// A herd's address, and the secret of the gate in front of it when it has one. What every request
/// starts from: a gate answers 404 to anything that lacks the secret, whatever else it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub origin: String,
    pub gate: Option<String>,
}

impl Address {
    /// From the node's URL, or from the unlock link `kampr gate` prints.
    pub fn parse(input: &str) -> Self {
        let input = input.trim();
        let (origin, gate) = match input.split_once("/_gate/") {
            Some((origin, tail)) => (origin, tail.split('/').next().filter(|s| !s.is_empty())),
            None => (input, None),
        };
        Self {
            origin: origin.trim_end_matches('/').to_string(),
            gate: gate.map(str::to_string),
        }
    }

    /// With this gate, given as its secret or its unlock link, over any it already has.
    pub fn behind(mut self, gate: Option<&str>) -> Self {
        self.gate = gate.map(kampr_mesh::dial::gate_secret).or(self.gate);
        self
    }

    /// With the gate already known for the same herd, when this names none.
    pub fn or_gate(mut self, known: &Self) -> Self {
        if self.gate.is_none() && self.origin == known.origin.trim_end_matches('/') {
            self.gate.clone_from(&known.gate);
        }
        self
    }

    /// What another device is pointed at: the unlock link where there is a gate.
    pub fn link(&self) -> String {
        match &self.gate {
            Some(secret) => format!("{}/_gate/{secret}", self.origin),
            None => self.origin.clone(),
        }
    }
}

/// The HTTP routes of a herd, asked as one device.
#[derive(Debug, Clone)]
pub struct Api {
    client: Client,
    address: Address,
    token: Option<String>,
}

impl Api {
    pub fn new(session: &Session, timeout: Duration) -> Result<Self, PairError> {
        Ok(Self {
            token: Some(session.token.clone()),
            ..Self::unpaired(session.address(), timeout)?
        })
    }

    /// For bodies that take as long as they take, whose caller watches that they move.
    pub(crate) fn unhurried(session: &Session) -> Result<Self, PairError> {
        let builder = Client::builder()
            .connect_timeout(CONNECTED)
            .tcp_keepalive(KEPT_ALIVE);
        Ok(Self {
            token: Some(session.token.clone()),
            ..Self::over(session.address(), builder)?
        })
    }

    pub(crate) fn unpaired(address: Address, timeout: Duration) -> Result<Self, PairError> {
        Self::over(address, Client::builder().timeout(timeout))
    }

    fn over(address: Address, builder: ClientBuilder) -> Result<Self, PairError> {
        let client = builder
            .build()
            .map_err(|e| PairError::Unreachable(address.origin.clone(), e.to_string()))?;
        Ok(Self {
            client,
            address,
            token: None,
        })
    }

    pub fn origin(&self) -> &str {
        &self.address.origin
    }

    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.address.origin));
        if let Some(gate) = &self.address.gate {
            request = request.header(GATE_HEADER, gate);
        }
        match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    pub async fn send(&self, request: RequestBuilder) -> Result<Response, PairError> {
        request
            .send()
            .await
            .map_err(|e| PairError::Unreachable(self.address.origin.clone(), e.to_string()))
    }

    /// The JSON a route answers with, or what it said when it refused. A 404 that is not the
    /// node's own is a gate's, which says nothing at all.
    pub async fn json(&self, request: RequestBuilder) -> Result<Value, PairError> {
        let response = self.send(request).await?;
        let status = response.status();
        let body: Option<Value> = response.json().await.ok();
        if status.is_success() {
            return Ok(body.unwrap_or_default());
        }
        let origin = self.address.origin.clone();
        match body.as_ref().and_then(|b| b["error"].as_str()) {
            Some(said) => Err(PairError::Refused(origin, said.to_string())),
            None if status.as_u16() == 404 => Err(PairError::Gated(origin)),
            None => Err(PairError::Refused(origin, format!("it answered {status}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unlock_link_is_the_address_and_its_secret() {
        for (input, origin, gate) in [
            ("https://k.example.com/", "https://k.example.com", None),
            (
                " https://k.example.com/_gate/s3cret ",
                "https://k.example.com",
                Some("s3cret"),
            ),
            (
                "https://k.example.com/_gate/s3cret/herd",
                "https://k.example.com",
                Some("s3cret"),
            ),
            ("https://k.example.com/_gate/", "https://k.example.com", None),
        ] {
            let read = Address::parse(input);
            assert_eq!(
                (read.origin.as_str(), read.gate.as_deref()),
                (origin, gate),
                "{input}"
            );
        }
        let link = "https://k.example.com/_gate/s3cret";
        assert_eq!(Address::parse(link).link(), link);
    }
}
