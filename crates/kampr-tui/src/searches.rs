use kampr_client::SearchHit;
use std::time::{Duration, Instant};

/// How long typing has to stop before the nodes are asked, and the shortest query worth asking.
pub const PAUSE: Duration = Duration::from_millis(300);
pub const SHORTEST: usize = 3;

/// The goto box's In output section (docs/30 §3): one query asked of every node that searches,
/// once typing pauses, and only the answers to the query still in the box.
#[derive(Debug, Default)]
pub struct Outputs {
    typed: Option<(String, Instant)>,
    asked: Option<String>,
    generation: u64,
    waiting: usize,
    hits: Vec<(String, SearchHit)>,
    stopped: Vec<(String, String)>,
}

impl Outputs {
    /// The query the box holds now. A query changed since it was asked takes the answers with it.
    pub fn typed(&mut self, query: &str, now: Instant) {
        if self.typed.as_ref().is_none_or(|(text, _)| text != query) {
            self.typed = Some((query.to_string(), now));
        }
        if self.asked.as_deref().is_some_and(|asked| asked != query) {
            self.forget();
        }
    }

    /// The query to ask now and the generation its answers carry, once it has held still.
    pub fn due(&mut self, now: Instant) -> Option<(u64, String)> {
        let (text, at) = self.typed.as_ref()?;
        let text = text.trim();
        if now.duration_since(*at) < PAUSE || text.chars().count() < SHORTEST || self.asked.is_some() {
            return None;
        }
        self.asked = Some(self.typed.as_ref()?.0.clone());
        self.generation += 1;
        Some((self.generation, text.to_string()))
    }

    pub fn asking(&mut self, nodes: usize) {
        self.waiting = nodes;
    }

    pub fn answered(&mut self, generation: u64, node: &str, hits: Vec<SearchHit>, stopped: Option<String>) {
        if generation != self.generation || self.asked.is_none() {
            return;
        }
        self.waiting = self.waiting.saturating_sub(1);
        self.hits
            .extend(hits.into_iter().map(|hit| (node.to_string(), hit)));
        if let Some(why) = stopped {
            self.stopped.push((node.to_string(), why));
        }
    }

    pub fn hits(&self) -> &[(String, SearchHit)] {
        &self.hits
    }

    pub fn query(&self) -> Option<&str> {
        self.asked.as_deref().map(str::trim)
    }

    pub fn note(&self) -> Option<String> {
        let mut said: Vec<String> = self
            .stopped
            .iter()
            .map(|(node, why)| {
                format!(
                    "{node} stopped early ({})",
                    match why.as_str() {
                        "bytes" => "read its limit",
                        "timeout" => "out of time",
                        other => other,
                    }
                )
            })
            .collect();
        if self.waiting > 0 {
            said.insert(0, "searching output…".into());
        }
        (!said.is_empty()).then(|| said.join(" · "))
    }

    pub fn close(&mut self) {
        self.typed = None;
        self.forget();
    }

    fn forget(&mut self) {
        self.asked = None;
        self.waiting = 0;
        self.hits.clear();
        self.stopped.clear();
    }
}
