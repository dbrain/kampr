//! What makes one hit worth reading before another: how recent it is first, by the day, week or
//! month it falls in, and within those how well it matches.

use kampr_journal::Needle;

const DAY: u64 = 86_400;

pub(crate) struct Query {
    pub text: String,
    phrase: Needle,
    words: Vec<Needle>,
}

impl Query {
    pub fn new(text: &str) -> Option<Self> {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(Self {
            phrase: Needle::new(&text)?,
            words: text.split(' ').filter_map(Needle::new).collect(),
            text,
        })
    }

    pub fn words(&self) -> impl Iterator<Item = &str> {
        self.text.split(' ')
    }

    /// How well `text` holds the query, and where to show it from: the phrase as whole words, the
    /// phrase, then every word somewhere.
    pub fn quality(&self, text: &str) -> Option<(u8, usize)> {
        if let Some(at) = self.phrase.first(text) {
            return Some(match self.phrase.first_whole(text) {
                Some(whole) => (3, whole),
                None => (2, at),
            });
        }
        if self.words.len() < 2 {
            return None;
        }
        let mut shown = None;
        for word in &self.words {
            let at = word.first(text)?;
            shown.get_or_insert(at);
        }
        shown.map(|at| (1, at))
    }

    /// Every word somewhere in the two together, for a turn that says one and runs the other.
    pub fn across(&self, text: &str, cards: &str) -> bool {
        self.words
            .iter()
            .all(|word| word.first(text).is_some() || word.first(cards).is_some())
    }
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// 0 for the last day, and one more for the last week, the last month and before that.
pub(crate) fn age(at: u64, now: u64) -> u8 {
    match now.saturating_sub(at) {
        s if s < DAY => 0,
        s if s < 7 * DAY => 1,
        s if s < 30 * DAY => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phrase_beats_scattered_words_and_a_whole_word_beats_part_of_one() {
        let query = Query::new("  Relay   drop ").unwrap();
        for (text, wanted) in [
            ("the relay drop is back", Some((3, 4))),
            ("relay drops frames", Some((2, 0))),
            ("drop what the relay sent", Some((1, 14))),
            ("the relay", None),
        ] {
            assert_eq!(query.quality(text), wanted, "{text}");
        }
        assert!(Query::new(" \t ").is_none());
        assert!(query.across("the relay", "Bash drop.sh"));
    }
}
