//! docs/36 §2: which of the three sections a session stands in, worked out from when each was last
//! looked at. The Compose client's `Sections.kt` is the same rule over the same fixture.

use std::cmp::Reverse;
use std::collections::HashMap;

const HOUR: i64 = 3600;
/// One stretch of work: everything visited in it stays a regular.
const STRETCH: i64 = 4 * HOUR;
/// How far before the newest visit anything is still current.
const WINDOW: i64 = 12 * HOUR;
/// How many regulars older visits may fill up to.
const REGULARS: usize = 8;
/// How many rests a device that keeps its own holds on to, as the hub does.
const RESTS: usize = 60;

/// Time in use: what passed while nobody was at any device does not count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rests(Vec<(i64, i64)>);

impl Rests {
    pub fn new(rests: Vec<(i64, i64)>) -> Self {
        Self(rests)
    }

    /// A visit at `now` after one at `last`, which ends a rest when it was long enough.
    pub fn visited(&mut self, last: Option<i64>, now: i64) {
        let Some(last) = last.filter(|last| now - last > STRETCH) else {
            return;
        };
        self.0.push((last, now));
        let spare = self.0.len().saturating_sub(RESTS);
        self.0.drain(..spare);
    }

    /// The hub's list, and after it any this device saw end that the hub has yet to tell.
    pub fn told(&mut self, hub: &[(i64, i64)]) {
        let known = hub.last().map_or(i64::MIN, |(_, to)| *to);
        let own = self.0.iter().filter(|(from, _)| *from >= known);
        self.0 = hub.iter().chain(own).copied().collect();
    }

    pub fn list(&self) -> &[(i64, i64)] {
        &self.0
    }

    fn used(&self, at: i64) -> i64 {
        let rested: i64 = self.0.iter().map(|(from, to)| (at.min(*to) - from).max(0)).sum();
        at - rested
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub created: i64,
    /// `None` from a node too old to say, and then it is not taken for one that went quiet.
    pub changed: Option<i64>,
    pub visited: Option<i64>,
    pub idle: bool,
}

/// How lately somebody looked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Heat {
    Hot,
    Warm,
    #[default]
    Cold,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sections {
    pub regulars: Vec<String>,
    pub moved: Vec<String>,
    pub quiet: Vec<String>,
    /// The newest visit to anything in time in use, which every window here is counted back from.
    latest: i64,
    rests: Rests,
    heat: HashMap<String, Heat>,
}

enum Into {
    Regulars,
    Moved,
    Quiet,
}

impl Sections {
    /// `held` is what stood in moved before, in the order it came in.
    pub fn of(sessions: &[Session], rests: &Rests, held: &[String]) -> Self {
        let latest = rests.used(latest(sessions));
        let mut recent: Vec<&Session> = sessions.iter().filter(|s| s.visited.is_some()).collect();
        recent.sort_by_key(|s| (Reverse(s.visited), s.created, &s.id));
        let regulars: Vec<&str> = recent
            .iter()
            .enumerate()
            .filter(|(i, s)| {
                let ago = latest - rests.used(s.visited.unwrap_or_default());
                ago <= STRETCH || (*i < REGULARS && ago <= WINDOW)
            })
            .map(|(_, s)| s.id.as_str())
            .collect();
        Self::split(sessions, held, (latest, rests), |s| {
            match regulars.contains(&s.id.as_str()) {
                true => Into::Regulars,
                false if s.moved(latest, rests) => Into::Moved,
                false => Into::Quiet,
            }
        })
    }

    /// The same sections as the herd moves under them. Regulars are as they were, one in moved stays
    /// there, and what has just moved joins the end of it.
    pub fn follow(&self, sessions: &[Session]) -> Self {
        Self::split(sessions, &self.moved, (self.latest, &self.rests), |s| {
            if self.regulars.contains(&s.id) {
                Into::Regulars
            } else if self.moved.contains(&s.id) || s.moved(self.latest, &self.rests) {
                Into::Moved
            } else {
                Into::Quiet
            }
        })
    }

    fn split(
        sessions: &[Session],
        held: &[String],
        (latest, rests): (i64, &Rests),
        into: impl Fn(&Session) -> Into,
    ) -> Self {
        let mut listed: Vec<&Session> = sessions.iter().collect();
        listed.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.id.cmp(&b.id)));
        let mut sections = Self {
            latest,
            rests: rests.clone(),
            ..Self::default()
        };
        for session in listed {
            let ago = session.visited.map(|at| latest - rests.used(at));
            sections.heat.insert(session.id.clone(), warmth(ago));
            match into(session) {
                Into::Regulars => sections.regulars.push(session.id.clone()),
                Into::Moved => sections.moved.push(session.id.clone()),
                Into::Quiet => sections.quiet.push(session.id.clone()),
            }
        }
        let place: HashMap<&str, usize> = held.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        sections
            .moved
            .sort_by_key(|id| place.get(id.as_str()).copied().unwrap_or(usize::MAX));
        sections
    }

    pub fn heat(&self, id: &str) -> Heat {
        self.heat.get(id).copied().unwrap_or_default()
    }
}

fn warmth(ago: Option<i64>) -> Heat {
    match ago {
        Some(ago) if ago <= STRETCH => Heat::Hot,
        Some(ago) if ago <= WINDOW => Heat::Warm,
        _ => Heat::Cold,
    }
}

impl Session {
    fn moved(&self, latest: i64, rests: &Rests) -> bool {
        !self.idle
            || self.changed.is_none_or(|changed| {
                changed > self.visited.unwrap_or(i64::MIN) && latest - rests.used(changed) <= WINDOW
            })
    }
}

fn latest(sessions: &[Session]) -> i64 {
    let visited = sessions.iter().filter_map(|s| s.visited).max();
    visited
        .or_else(|| sessions.iter().filter_map(|s| s.changed).max())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    const DAY: i64 = 24 * HOUR;

    #[derive(Deserialize)]
    struct Told {
        id: String,
        created: i64,
        changed: i64,
        visited: Option<i64>,
        status: String,
    }

    #[derive(Deserialize)]
    struct Case {
        name: String,
        rests: Vec<(i64, i64)>,
        sessions: Vec<Told>,
        held: Vec<String>,
        regulars: Vec<String>,
        moved: Vec<String>,
        quiet: Vec<String>,
    }

    fn sessions(told: &[Told]) -> Vec<Session> {
        told.iter()
            .map(|t| Session {
                id: t.id.clone(),
                created: t.created,
                changed: Some(t.changed),
                visited: t.visited,
                idle: t.status == "idle",
            })
            .collect()
    }

    fn session(id: &str, changed: i64, visited: Option<i64>, idle: bool) -> Session {
        Session {
            id: id.into(),
            created: 0,
            changed: Some(changed),
            visited,
            idle,
        }
    }

    #[test]
    fn every_case_the_clients_share() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/fixtures/sections.json")).expect("the cases");
        assert!(!cases.is_empty());
        let wrong: Vec<String> = cases
            .into_iter()
            .filter_map(|case| {
                let rests = Rests::new(case.rests);
                let got = Sections::of(&sessions(&case.sessions), &rests, &case.held);
                let got = (got.regulars, got.moved, got.quiet);
                let want = (case.regulars, case.moved, case.quiet);
                (got != want).then(|| format!("{}\n  got {got:?}\n want {want:?}", case.name))
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_rest_is_over_four_hours_and_the_hubs_own_list_takes_the_place_of_this_ones() {
        let mut rests = Rests::default();
        rests.visited(None, 100);
        rests.visited(Some(100), 100 + STRETCH);
        assert!(rests.list().is_empty());
        rests.visited(Some(100), 101 + STRETCH);
        assert_eq!(rests.list(), [(100, 101 + STRETCH)]);

        let hub = [(100, 103 + STRETCH)];
        rests.told(&[]);
        assert_eq!(
            rests.list(),
            [(100, 101 + STRETCH)],
            "the hub has not heard of it yet"
        );
        rests.told(&hub);
        assert_eq!(rests.list(), hub);
        for n in 1..70 {
            rests.visited(Some(n * DAY), n * DAY + DAY / 2);
        }
        assert_eq!(rests.list().len(), RESTS);
        assert_eq!(rests.list().last(), Some(&(69 * DAY, 69 * DAY + DAY / 2)));
    }

    #[test]
    fn a_herd_that_moves_adds_to_the_end_and_takes_nothing_out_of_its_place() {
        let day = 24 * HOUR;
        let mut herd = vec![
            session("a", day, Some(day), true),
            session("b", day - 60, Some(0), true),
            session("c", 0, Some(0), true),
        ];
        let before = Sections::of(&herd, &Rests::default(), &[]);
        assert_eq!(
            (&before.moved, &before.quiet),
            (&vec!["b".into()], &vec!["c".into()])
        );

        herd[1].visited = Some(day + 60);
        herd[2].idle = false;
        herd.push(session("0", day + 90, None, true));
        let after = before.follow(&herd);
        assert_eq!(after.regulars, ["a"]);
        assert_eq!(after.moved, ["b", "0", "c"], "read or not, b holds its place");
        assert!(after.quiet.is_empty());
    }

    #[test]
    fn a_node_too_old_to_say_when_has_nothing_gone_quiet() {
        let mut old = session("a", 0, None, true);
        old.changed = None;
        assert_eq!(Sections::of(&[old], &Rests::default(), &[]).moved, ["a"]);
    }
}
