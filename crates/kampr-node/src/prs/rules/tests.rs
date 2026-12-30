use super::super::facts::{Event, Pull, Search};
use super::*;

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;
const ME: &str = "dana";

/// `who act[ of]`, a minute apart and ending an hour ago.
fn events(said: &[&str]) -> Vec<Event> {
    let began = NOW - 3600 - 60 * said.len() as i64;
    let event = |(at, said): (usize, &&str)| {
        let words: Vec<&str> = said.split(' ').collect();
        Event {
            who: words[0].into(),
            bot: words[0] == "copilot",
            act: serde_json::from_value(serde_json::json!(words[1])).expect("an act"),
            of: words.get(2).map(|of| of.to_string()),
            at: began + 60 * at as i64,
        }
    };
    said.iter().enumerate().map(event).collect()
}

fn pull(author: &str, found: &[Search], said: &[&str]) -> Pull {
    Pull {
        url: "https://github.com/work/klaxon/pull/1".into(),
        repo: "work/klaxon".into(),
        number: 1,
        title: "A change".into(),
        author: author.into(),
        bot: author == "copilot",
        state: "open".into(),
        updated: NOW - 3600,
        review: None,
        checks: None,
        branch: None,
        from: None,
        head: None,
        fork: None,
        asked: Vec::new(),
        events: events(said),
        found: found.to_vec(),
    }
}

fn judged(pull: &Pull, level: Level, seen: Option<i64>) -> Option<Row> {
    let reader = Reader {
        host: "github.com",
        login: ME,
        now: NOW,
    };
    row(pull, &reader, level, seen)
}

fn told(pull: &Pull) -> Option<(Group, Why, Option<String>, bool)> {
    judged(pull, Level::Named, None).map(|r| (r.group, r.why, r.who, r.loud))
}

#[test]
fn what_happened_to_a_pull_request_says_why_it_is_listed() {
    use Search::{Direct, Mine, Team, Touched};
    type Case<'a> = (
        &'a str,
        &'a str,
        &'a [Search],
        &'a [&'a str],
        Option<(Group, Why, Option<&'a str>, bool)>,
    );
    let cases: [Case; 18] = [
        (
            "asked by one's own hand",
            "sam",
            &[Direct],
            &["dana asked dana"],
            Some((Group::Needs, Why::Asked, None, false)),
        ),
        (
            "a comment on one's own",
            ME,
            &[Mine],
            &["dana pushed", "sam commented"],
            Some((Group::Mine, Why::Replied, Some("sam"), true)),
        ),
        (
            "one already answered",
            ME,
            &[Mine],
            &["sam changes", "dana commented"],
            Some((Group::Mine, Why::Waiting, None, false)),
        ),
        (
            "one already pushed to",
            ME,
            &[Mine],
            &["sam commented", "dana pushed"],
            Some((Group::Mine, Why::Waiting, None, false)),
        ),
        (
            "an approval",
            ME,
            &[Mine],
            &["dana pushed", "sam approved"],
            Some((Group::Mine, Why::Approved, Some("sam"), true)),
        ),
        (
            "a bot's review of one's own",
            ME,
            &[Mine],
            &["dana pushed", "copilot reviewed"],
            Some((Group::Mine, Why::Waiting, None, false)),
        ),
        (
            "asked by name",
            "sam",
            &[Direct, Team],
            &["sam pushed", "sam asked dana"],
            Some((Group::Needs, Why::Asked, Some("sam"), true)),
        ),
        (
            "asked by a bot",
            "copilot",
            &[Direct],
            &["copilot asked dana"],
            Some((Group::Bots, Why::Asked, Some("copilot"), false)),
        ),
        (
            "only a team asked",
            "sam",
            &[Team],
            &[],
            Some((Group::Team, Why::Team, Some("sam"), false)),
        ),
        (
            "a review a push dismissed",
            "sam",
            &[Touched],
            &["dana dismissed", "sam pushed", "sam undid dana"],
            Some((Group::Needs, Why::Dismissed, Some("sam"), true)),
        ),
        (
            "one given again since",
            "sam",
            &[Touched],
            &["dana dismissed", "sam pushed", "sam undid dana", "dana approved"],
            None,
        ),
        (
            "one its giver took back",
            "sam",
            &[Touched],
            &["dana dismissed", "dana undid dana"],
            None,
        ),
        (
            "a comment after an approval",
            "sam",
            &[Touched],
            &["dana approved", "sam commented"],
            Some((Group::Changed, Why::Replied, Some("sam"), false)),
        ),
        (
            "a push after a comment",
            "sam",
            &[Touched],
            &["dana commented", "sam pushed"],
            Some((Group::Changed, Why::Pushed, Some("sam"), false)),
        ),
        (
            "a push that carries one's own commits",
            "sam",
            &[Touched],
            &["dana commented", "dana pushed"],
            Some((Group::Changed, Why::Pushed, Some("sam"), false)),
        ),
        (
            "a bot after a comment",
            "sam",
            &[Touched],
            &["dana commented", "copilot commented"],
            None,
        ),
        (
            "nothing since",
            "sam",
            &[Touched],
            &["sam pushed", "dana approved"],
            None,
        ),
        (
            "one's own commits and nothing said",
            "sam",
            &[Direct],
            &["dana pushed"],
            Some((Group::Needs, Why::Asked, Some("sam"), true)),
        ),
    ];
    for (what, author, found, said, wanted) in cases {
        let wanted = wanted.map(|(group, why, who, loud)| (group, why, who.map(str::to_string), loud));
        assert_eq!(told(&pull(author, found, said)), wanted, "{what}");
    }
}

#[test]
fn what_is_approved_old_merged_or_drafted_is_quieter() {
    let asked = |change: fn(&mut Pull)| {
        let mut pull = pull("sam", &[Search::Direct], &["sam asked dana"]);
        change(&mut pull);
        told(&pull).map(|(group, _, _, loud)| (group, loud))
    };
    assert_eq!(asked(|_| {}), Some((Group::Needs, true)));
    assert_eq!(
        asked(|p| p.review = Some("approved".into())),
        Some((Group::Needs, false))
    );
    assert_eq!(asked(|p| p.updated = NOW - 31 * DAY), Some((Group::Old, false)));
    assert_eq!(asked(|p| p.state = "draft".into()), None);

    let mut merged = pull(
        "sam",
        &[Search::Touched],
        &["dana dismissed", "sam undid dana", "sam merged"],
    );
    merged.state = "merged".into();
    assert_eq!(
        told(&merged),
        Some((Group::Changed, Why::Merged, Some("sam".into()), false))
    );
    let mut long_over = merged.clone();
    long_over.events.iter_mut().for_each(|e| e.at -= 4 * DAY);
    assert_eq!(told(&long_over), None);
    let mut landed = pull(ME, &[Search::Mine], &["sam approved"]);
    landed.state = "merged".into();
    assert_eq!(told(&landed), None);
}

#[test]
fn a_setting_quiets_or_hides_and_a_look_lasts_until_something_happens() {
    let asked = pull("sam", &[Search::Direct], &["sam asked dana"]);
    let changed = pull("sam", &[Search::Touched], &["dana approved", "sam commented"]);
    let loud = |pull: &Pull, level, seen| judged(pull, level, seen).map(|r| r.loud);
    assert_eq!(loud(&asked, Level::List, None), Some(false));
    assert_eq!(loud(&asked, Level::Muted, None), None);
    assert_eq!(loud(&changed, Level::Muted, None), None);
    assert_eq!(loud(&asked, Level::Named, Some(NOW)), Some(false));
    assert_eq!(loud(&asked, Level::Named, Some(NOW - DAY)), Some(true));
    assert_eq!(loud(&changed, Level::Named, Some(NOW)), None);
    assert_eq!(loud(&changed, Level::Named, Some(NOW - DAY)), Some(false));
}

#[test]
fn others_asked_are_counted_without_the_reader_and_a_bot_is_a_line_of_its_own() {
    let mut asked = pull("sam", &[Search::Direct], &[]);
    asked.asked = ["Dana", "sam", "kim"].map(str::to_string).into();
    let row = judged(&asked, Level::Named, None).expect("a row");
    assert_eq!((row.others, row.when), (2, asked.updated));
    let mine = pull(ME, &[Search::Mine], &["sam commented", "copilot reviewed"]);
    let row = judged(&mine, Level::Named, None).expect("a row");
    assert_eq!((row.who.as_deref(), row.loud), (Some("sam"), true));
    assert_eq!(row.bot.expect("a bot").who, "copilot");
}

#[test]
fn a_pull_request_two_logins_read_is_one_row_and_the_loud_come_first() {
    let at = |url: &str, found: &[Search], said: &[&str]| {
        let mut pull = pull("sam", found, said);
        pull.url = url.into();
        judged(&pull, Level::Named, None).expect("a row")
    };
    let quiet = Row {
        loud: false,
        ..at("https://a", &[Search::Direct], &["sam asked dana"])
    };
    let rows = ordered(vec![
        at("https://t", &[Search::Team], &[]),
        quiet,
        at("https://b", &[Search::Team], &[]),
        at("https://b", &[Search::Direct], &["sam asked dana"]),
    ]);
    let order: Vec<(&str, Group)> = rows.iter().map(|r| (r.url.as_str(), r.group)).collect();
    assert_eq!(
        order,
        [
            ("https://b", Group::Needs),
            ("https://a", Group::Needs),
            ("https://t", Group::Team)
        ]
    );
}
