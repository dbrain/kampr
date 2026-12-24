//! `/api/copy/{ticket}`: the bytes of a copy `file.copy` allowed. HTTP for the reason an upload is:
//! they must not share a queue with the agent's terminal frames.

use super::ends::{Chunks, Sink, cut_off, open, pour};
use super::record::Record;
use super::tickets::{End, Plan};
use crate::http::{Authenticated, private_json, refuse};
use crate::session::agents::Asker;
use crate::state::Node;
use crate::upload_route::{drain, next};
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use futures_util::stream::unfold;
use kampr_copy::{Fault, Landed};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// How often a copy the agent sends nothing for says it is still going, so that a proxy in front of
/// the hub does not take a long one for a dead one.
const STILL_GOING: Duration = Duration::from_secs(5);

fn asker(auth: &Authenticated) -> Asker {
    Asker {
        device: auth.device.clone(),
        session: None,
        peer: auth.peer.clone(),
    }
}

fn begin(node: &Node, auth: &Authenticated, ticket: &str) -> Result<Plan, Response> {
    if let Some(refused) = auth.refused(node, "api.copy") {
        return Err(refused);
    }
    node.copies.begin(ticket, &auth.device.id).ok_or_else(|| {
        refuse(
            StatusCode::NOT_FOUND,
            "no copy is waiting on that ticket: ask for it again",
        )
    })
}

/// `GET`: a copy from a node to the agent's own machine, or, for a ticket whose copy broke off either
/// way, why it did: a body cut short cannot say.
pub(crate) async fn give(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(ticket): Path<String>,
) -> Response {
    if let Some(why) = node.copies.why(&ticket, &auth.device.id) {
        return refuse(StatusCode::CONFLICT, &why);
    }
    let plan = match begin(&node, &auth, &ticket) {
        Ok(plan) => plan,
        Err(refused) => return refused,
    };
    let (End::Node { id, name, at }, End::Agent) = (&plan.from, &plan.to) else {
        return refuse(StatusCode::BAD_REQUEST, "that copy is not to the agent's machine");
    };
    let asker = asker(&auth);
    let mut record = Record::new(node.clone(), asker.clone(), plan.said);
    let chunks = match open(&node, id, name, at).await {
        Ok(chunks) => chunks,
        Err(why) => {
            record.failed(&why);
            return refuse(StatusCode::CONFLICT, &why.0);
        }
    };
    let cut = Box::pin({
        let (node, asker) = (node.clone(), asker.clone());
        async move { cut_off(&node, &asker).await }
    });
    let body = unfold(Some((chunks, cut, record)), move |giving| {
        let (node, ticket, device) = (node.clone(), ticket.clone(), asker.device.id.clone());
        async move {
            let (mut chunks, mut cut, mut record) = giving?;
            let chunk = tokio::select! {
                chunk = chunks.next() => chunk,
                why = &mut cut => Some(Err(why)),
            };
            match chunk {
                None => {
                    record.done();
                    None
                }
                Some(Ok(chunk)) => Some((Ok(Bytes::from(chunk)), Some((chunks, cut, record)))),
                Some(Err(why)) => {
                    record.failed(&why);
                    node.copies.broke(&ticket, &device, why.0.clone());
                    Some((Err(std::io::Error::other(why)), None))
                }
            }
        }
    });
    ([(CONTENT_TYPE, crate::zipped::TAR)], Body::from_stream(body)).into_response()
}

/// `POST`: a copy onto a node, from the body or, for one between two nodes, from the other. The
/// answer is `copied` or `error` with a `200` once the copy has begun, because one between two
/// nodes starts answering before it is known which.
pub(crate) async fn take(
    State(node): State<Arc<Node>>,
    auth: Authenticated,
    Path(ticket): Path<String>,
    body: Body,
) -> Response {
    let mut body = body.into_data_stream();
    let plan = match begin(&node, &auth, &ticket) {
        Ok(plan) => plan,
        Err(refused) => {
            drain(&node, &mut body).await;
            return refused;
        }
    };
    let asker = asker(&auth);
    let record = Record::new(node.clone(), asker.clone(), plan.said.clone());
    match plan.from {
        End::Agent => {
            let sent = unfold(Some((node.clone(), body)), |from| async move {
                let (node, mut body) = from?;
                match next(&node, &mut body).await {
                    Ok(Some(chunk)) => Some((Ok(chunk.to_vec()), Some((node, body)))),
                    Ok(None) => None,
                    Err(_) => Some((
                        Err(Fault::new(
                            "the copy stopped arriving part way, so nothing was written",
                        )),
                        None,
                    )),
                }
            });
            private_json(carried(node, asker, record, ticket, plan, Some(Box::pin(sent))).await)
        }
        End::Node { .. } => {
            let work = Box::pin(carried(node, asker, record, ticket, plan, None));
            let answer = unfold(Some(work), |work| async move {
                let mut work = work?;
                let (said, left) = tokio::select! {
                    said = &mut work => (said.to_string(), None),
                    () = tokio::time::sleep(STILL_GOING) => (" ".to_string(), Some(work)),
                };
                Some((Ok::<_, std::io::Error>(Bytes::from(said)), left))
            });
            ([(CONTENT_TYPE, "application/json")], Body::from_stream(answer)).into_response()
        }
    }
}

async fn carried(
    node: Arc<Node>,
    asker: Asker,
    mut record: Record,
    ticket: String,
    plan: Plan,
    sent: Option<Chunks>,
) -> Value {
    let landed = tokio::select! {
        landed = carry(&node, plan, sent) => landed,
        why = cut_off(&node, &asker) => Err(why),
    };
    match landed {
        Ok(landed) => {
            record.landed(&landed);
            json!({ "copied": landed })
        }
        Err(why) => {
            record.failed(&why);
            node.copies.broke(&ticket, &asker.device.id, why.0.clone());
            json!({ "error": why.0 })
        }
    }
}

async fn carry(node: &Node, plan: Plan, sent: Option<Chunks>) -> Result<Landed, Fault> {
    let End::Node { id, name, at } = plan.to else {
        return Err(Fault::new("that copy is to the agent's machine"));
    };
    let from = match (plan.from, sent) {
        (End::Node { id, name, at }, _) => open(node, &id, &name, &at).await?,
        (End::Agent, Some(sent)) => sent,
        (End::Agent, None) => return Err(Fault::new("the agent sent nothing")),
    };
    let into = Sink::open(node, &id, &name, at).await?;
    pour(from, into).await
}
