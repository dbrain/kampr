//! `kampr fire`: something a script says has happened, for the automations of whatever hub this
//! machine is in (docs/38 §3).

use super::Hooks;
use kampr_core::wire::FiredEntry;
use serde_json::Value;
use std::collections::BTreeMap;
use tokio::io::AsyncWriteExt;

pub const EVENT: &str = "KamprFire";
/// What the herd carries of them, for a hub whose link is down as one is fired.
const HELD: usize = 16;
const MOST_FIELDS: usize = 16;
const LONGEST: usize = 200;

fn entry(event: &Value) -> Result<FiredEntry, String> {
    let name = event["name"].as_str().unwrap_or_default();
    let named = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
    if name.is_empty() || name.len() > 64 || !name.bytes().all(named) {
        return Err("a name is up to 64 letters, digits, dots, dashes and underscores".into());
    }
    let mut fields = BTreeMap::new();
    for (field, value) in event["fields"].as_object().into_iter().flatten() {
        let value = value.as_str().unwrap_or_default();
        if !crate::auto::is_field(field) {
            return Err(format!(
                "{field:?} is not a field's name: lower case letters, digits and underscores"
            ));
        }
        if value.len() > LONGEST || value.chars().any(char::is_control) {
            return Err(format!(
                "{field} is more than {LONGEST} bytes, or more than one line"
            ));
        }
        fields.insert(field.clone(), value.to_string());
    }
    if fields.len() > MOST_FIELDS {
        return Err(format!("at most {MOST_FIELDS} fields"));
    }
    Ok(FiredEntry {
        id: ulid::Ulid::generate().to_string(),
        name: name.into(),
        at: kampr_auth::now(),
        fields,
    })
}

impl Hooks {
    pub fn fired(&self) -> Vec<FiredEntry> {
        self.state.lock().unwrap().fired.iter().cloned().collect()
    }

    pub(super) async fn fire(&self, event: &Value, mut stream: tokio::net::UnixStream) {
        let said = match entry(event) {
            Ok(entry) => {
                let mut state = self.state.lock().unwrap();
                state.fired.push_back(entry);
                if state.fired.len() > HELD {
                    state.fired.pop_front();
                }
                drop(state);
                self.bump();
                "ok".to_string()
            }
            Err(why) => why,
        };
        let _ = stream.write_all(said.as_bytes()).await;
    }
}
