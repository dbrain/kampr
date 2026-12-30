//! "Automate" about one thing: the rules it could start, a new one, and a pull request's shortcuts.

use super::doing::Doing;
use super::words;
use super::{Around, Chose};
use crate::asking::Asking;
use crossterm::event::KeyEvent;
use kampr_client::{AutoAbout, AutoAct, AutoList, AutoRule, AutoWhen};
use std::time::Instant;

const PUSHED: &str = "pr.pushed";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stop {
    Rule(String),
    New,
    /// Prompt an agent about it now, or once it has new commits.
    Prompt {
        later: bool,
    },
}

pub(super) struct Quick {
    pub later: bool,
    pub doing: Doing,
    /// The rule it became, held until the hub has taken it so a refusal loses nothing typed.
    pub sent: Option<Instant>,
}

pub(super) struct Sheet {
    pub key: String,
    title: String,
    pub about: Option<AutoAbout>,
    pub ask: Asking,
    pub at: usize,
    pub quick: Option<Quick>,
}

impl Sheet {
    pub fn new(key: &str, title: &str) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            about: None,
            ask: Asking::default(),
            at: 0,
            quick: None,
        }
    }

    pub fn title(&self) -> &str {
        let told = self.about.as_ref().map(|about| about.title.as_str());
        told.filter(|title| !title.is_empty()).unwrap_or(&self.title)
    }

    pub fn rules<'a>(&self, list: &'a AutoList) -> Vec<&'a AutoRule> {
        let ids = self.about.iter().flat_map(|about| &about.rules);
        ids.filter_map(|id| list.rules.iter().find(|r| r.id == *id))
            .collect()
    }

    pub fn stops(&self, list: &AutoList) -> Vec<Stop> {
        let Some(about) = &self.about else {
            return Vec::new();
        };
        let mut stops: Vec<Stop> = self
            .rules(list)
            .iter()
            .map(|r| Stop::Rule(r.id.clone()))
            .collect();
        stops.push(Stop::New);
        let prompts = list.actions.iter().any(|a| a.name == "prompt");
        if about.source == "pr" && prompts {
            stops.push(Stop::Prompt { later: false });
            let pushed = list.triggers.iter().any(|t| t.name == PUSHED);
            stops.extend(pushed.then_some(Stop::Prompt { later: true }));
        }
        stops
    }

    pub fn prompt(&mut self, later: bool, list: &AutoList, around: &Around) {
        let mut act = AutoAct::new("prompt");
        let text = match later {
            true => "{url} has new commits. Review what changed.",
            false => "Look at {url}.",
        };
        act.set("text", text);
        let doing = Doing::new(act, around, words::filled(list, &self.on(later, list)));
        self.quick = doing.map(|doing| Quick {
            later,
            doing,
            sent: None,
        });
    }

    /// Done now, nothing starts it: it names the first thing that could, which every rule has to.
    fn on(&self, later: bool, list: &AutoList) -> Vec<String> {
        if later {
            return vec![PUSHED.into()];
        }
        let source = self.about.as_ref().map(|about| about.source.as_str());
        let first = list.triggers.iter().find(|t| Some(t.source.as_str()) == source);
        first.map(|t| t.name.clone()).into_iter().collect()
    }

    pub fn quick_key(&mut self, key: KeyEvent, list: &AutoList) -> Option<(bool, AutoRule)> {
        let chose = self.quick.as_mut()?.doing.key(key);
        self.quick_chose(chose, list)
    }

    pub fn quick_choose(&mut self, i: usize, list: &AutoList) -> Option<(bool, AutoRule)> {
        let chose = self.quick.as_mut()?.doing.choose(i);
        self.quick_chose(chose, list)
    }

    fn quick_chose(&mut self, chose: Chose<AutoAct>, list: &AutoList) -> Option<(bool, AutoRule)> {
        let quick = self.quick.as_ref()?;
        let (later, sent) = (quick.later, quick.sent.is_some());
        match chose {
            Chose::Back => self.quick = None,
            Chose::Took(act) if !sent => return Some((later, self.rule(later, act, list))),
            Chose::Took(_) | Chose::Stay => {}
        }
        None
    }

    fn rule(&self, later: bool, act: AutoAct, list: &AutoList) -> AutoRule {
        let named = match later {
            true => "New commits on",
            false => "Prompt about",
        };
        let url = self.about.as_ref().and_then(|about| about.values().remove("url"));
        let url = url.unwrap_or_else(|| self.key.clone());
        AutoRule {
            name: format!("{named} {}", crate::pulls::cut(self.title(), 60)),
            on: self.on(later, list),
            when: match later {
                true => vec![AutoWhen::new("url", "is", &url)],
                false => Vec::new(),
            },
            acts: vec![act],
            once: later,
            about: Some(self.key.clone()),
            ..AutoRule::default()
        }
    }
}
