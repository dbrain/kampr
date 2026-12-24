use kampr_client::{Managed, SearchHit};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long typing has to stop before the nodes are asked, and the shortest query worth asking.
pub const PAUSE: Duration = Duration::from_millis(300);
pub const SHORTEST: usize = 3;
/// How long a node still reading its conversations is left before it is asked again.
const AGAIN: Duration = Duration::from_secs(2);

/// What is searched, in the order it is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Convos,
    Files,
    Output,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Convos, Self::Files, Self::Output];

    pub fn op(self) -> &'static str {
        match self {
            Self::Convos => "search.convos",
            Self::Files => "search.files",
            Self::Output => "history.search",
        }
    }

    fn counted(self, n: u64) -> String {
        match self {
            Self::Convos => format!("{n} in conversations"),
            Self::Files => format!("{n} in files"),
            Self::Output => format!("{n} in output"),
        }
    }
}

/// One node asked for one kind.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub kind: Kind,
    pub node: String,
    pub name: String,
}

#[derive(Debug, Default)]
struct Answer {
    hits: Vec<SearchHit>,
    total: u64,
    stopped: Option<String>,
    unread: Option<(u32, Instant)>,
}

/// The goto box's searches (docs/30 §3, §5): one query asked of every node that searches, once
/// typing pauses, and only the answers to the query still in the box.
#[derive(Debug, Default)]
pub struct Searches {
    typed: Option<(String, Instant)>,
    asked: Option<String>,
    generation: u64,
    /// Conversations and files as well as output.
    everywhere: bool,
    waiting: usize,
    answers: HashMap<Place, Answer>,
}

impl Searches {
    pub fn everywhere(&self) -> bool {
        self.everywhere
    }

    pub fn search_everywhere(&mut self, on: bool) {
        if self.everywhere != on {
            self.everywhere = on;
            self.forget();
        }
    }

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

    pub fn asking(&mut self, places: usize) {
        self.waiting += places;
    }

    /// The nodes that answered before they had read everything, once they have had time to.
    pub fn again(&mut self, now: Instant) -> Vec<(u64, Place)> {
        let generation = self.generation;
        self.answers
            .iter_mut()
            .filter_map(|(place, answer)| {
                let (_, at) = answer.unread.as_ref()?;
                if now.duration_since(*at) < AGAIN {
                    return None;
                }
                answer.unread = None;
                Some((generation, place.clone()))
            })
            .collect()
    }

    pub fn answered(&mut self, generation: u64, place: Place, ack: Managed, now: Instant) {
        if generation != self.generation || self.asked.is_none() {
            return;
        }
        self.waiting = self.waiting.saturating_sub(1);
        // A node that refused, or could not be reached, takes nothing from what it said before.
        if !ack.ok {
            return;
        }
        let answer = Answer {
            hits: ack.hits.unwrap_or_default(),
            total: ack.total.unwrap_or_default(),
            stopped: ack.stopped.filter(|why| why != "unread"),
            unread: ack.unread.filter(|n| *n > 0).map(|n| (n, now)),
        };
        self.answers.insert(place, answer);
    }

    /// What was found, a kind at a time. Each node put its own best first, so the nodes' firsts
    /// come before any node's second, and the newer of two as good.
    pub fn hits(&self) -> Vec<(&Place, &SearchHit)> {
        let mut hits: Vec<(usize, &Place, &SearchHit)> = self
            .answers
            .iter()
            .flat_map(|(place, answer)| {
                answer
                    .hits
                    .iter()
                    .enumerate()
                    .map(move |(at, hit)| (at, place, hit))
            })
            .collect();
        hits.sort_by_key(|(at, place, hit)| (place.kind, *at, std::cmp::Reverse(hit.at), &place.name));
        hits.into_iter().map(|(_, place, hit)| (place, hit)).collect()
    }

    pub fn query(&self) -> Option<&str> {
        self.asked.as_deref().map(str::trim)
    }

    pub fn note(&self) -> Option<String> {
        let mut said = Vec::new();
        if self.waiting > 0 {
            said.push("searching…".to_string());
        }
        if self.everywhere && self.asked.is_some() {
            said.extend(Kind::ALL.into_iter().filter_map(|kind| {
                let mut of = self.answers.iter().filter(|(p, _)| p.kind == kind).peekable();
                of.peek()?;
                Some(kind.counted(of.map(|(_, a)| a.total).sum()))
            }));
        }
        let mut early: Vec<String> = Vec::new();
        for (place, answer) in &self.answers {
            if let Some((unread, _)) = answer.unread {
                early.push(format!("{} is still reading {unread} conversations", place.name));
            }
            if let Some(why) = &answer.stopped {
                let why = match why.as_str() {
                    "bytes" => "read its limit",
                    "timeout" => "out of time",
                    "matches" => "too many matches",
                    "repos" => "too many repositories",
                    other => other,
                };
                early.push(format!("{} stopped early ({why})", place.name));
            }
        }
        early.sort();
        early.dedup();
        said.extend(early);
        (!said.is_empty()).then(|| said.join(" · "))
    }

    pub fn close(&mut self) {
        self.typed = None;
        self.forget();
    }

    fn forget(&mut self) {
        self.asked = None;
        self.waiting = 0;
        self.answers.clear();
    }
}
