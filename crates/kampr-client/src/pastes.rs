//! The files on their way up one connection, a chunk at a time as the node asks for them. One with an
//! id is kept until the node answers it: until then the connection going is the only word there is.

use crate::frames::{Failure, Pasted};
use crate::{Event, client::Link};
use base64::Engine;
use kampr_core::paste::CHUNK_CHARS;
use serde_json::{Value, json};
use std::collections::HashMap;

const CUT_OFF: &str = "not sent, the connection to the node was lost";

struct Going {
    pane: String,
    id: Option<String>,
    b64: String,
    sent: usize,
}

#[derive(Default)]
pub(crate) struct Pastes {
    going: HashMap<u64, Going>,
    last: u64,
}

pub(crate) struct Paste<'a> {
    pub pane: &'a str,
    pub bytes: &'a [u8],
    pub name: &'a str,
    /// The answer's id, and that the node types nothing.
    pub quiet: Option<&'a str>,
}

impl Paste<'_> {
    fn frame(&self) -> (String, Value) {
        let b64 = base64::engine::general_purpose::STANDARD.encode(self.bytes);
        let mut frame = json!({ "t": "paste", "pane": self.pane, "name": self.name });
        if let Some(id) = self.quiet {
            frame["typed"] = json!(false);
            frame["id"] = json!(id);
        }
        (b64, frame)
    }

    pub(crate) fn whole(&self) -> Value {
        let (b64, mut frame) = self.frame();
        frame["b64"] = json!(b64);
        frame
    }
}

impl Pastes {
    pub(crate) fn open(&mut self, paste: &Paste<'_>) -> Value {
        let (b64, mut frame) = paste.frame();
        self.last += 1;
        frame["t"] = json!("paste.open");
        frame["rid"] = json!(self.last);
        frame["size"] = json!(b64.len());
        self.going.insert(
            self.last,
            Going {
                pane: paste.pane.to_string(),
                id: paste.quiet.map(str::to_string),
                b64,
                sent: 0,
            },
        );
        frame
    }

    pub(crate) fn heard(&mut self, message: &Value, link: &Link) {
        let Some(rid) = message["rid"].as_u64() else {
            return;
        };
        if message["t"] == "paste.stop" {
            self.going.remove(&rid);
            return;
        }
        let Some(file) = self.going.get_mut(&rid) else {
            return;
        };
        for _ in 0..message["n"].as_u64().unwrap_or_default() {
            let end = file.b64.len().min(file.sent + CHUNK_CHARS);
            if end == file.sent {
                break;
            }
            let chunk = &file.b64[file.sent..end];
            link.bulk(json!({ "t": "paste.chunk", "rid": rid, "b64": chunk }));
            file.sent = end;
        }
        if file.sent == file.b64.len() && file.id.is_none() {
            self.going.remove(&rid);
        }
    }

    pub(crate) fn answered(&mut self, id: &str) {
        self.going.retain(|_, file| file.id.as_deref() != Some(id));
    }

    /// What to say about the files that will not arrive, because their connection has gone.
    pub(crate) fn abandon(&mut self) -> Vec<Event> {
        self.going
            .drain()
            .map(|(_, file)| match file.id {
                Some(_) => Event::Pasted(Pasted {
                    pane: file.pane,
                    id: file.id,
                    refused: Some(CUT_OFF.into()),
                    ..Pasted::default()
                }),
                None => Event::Error(Failure {
                    code: "node_offline".into(),
                    message: CUT_OFF.into(),
                    pane: Some(file.pane),
                    node: None,
                    approval: None,
                }),
            })
            .collect()
    }
}
