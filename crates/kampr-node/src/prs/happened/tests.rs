use super::*;
use crate::auto::fact::Field;

fn event(who: &str, act: Act, of: Option<&str>, at: i64) -> Event {
    Event {
        who: who.into(),
        bot: false,
        act,
        of: of.map(str::to_string),
        at,
    }
}

fn pull(author: &str, state: &str, found: &[Search], events: Vec<Event>) -> Pull {
    Pull {
        url: "https://x/1".into(),
        repo: "Work/klaxon".into(),
        number: 1,
        title: "A change".into(),
        author: author.into(),
        bot: false,
        state: state.into(),
        updated: 9,
        review: None,
        checks: None,
        branch: Some("fix".into()),
        from: None,
        head: Some("abc".into()),
        fork: Some(false),
        asked: vec![],
        events,
        found: found.to_vec(),
    }
}

fn told(pull: &Pull, level: Level) -> Vec<Fact> {
    let reader = Reader {
        host: "github.com",
        login: "dana",
        now: 10,
    };
    happened(pull, &reader, level, "box")
}

#[test]
fn each_thing_that_happens_is_told_as_itself() {
    use Search::{Direct, Mine, Team, Touched};
    let said = event("dana", Act::Commented, None, 1);
    let ask = event("sam", Act::Asked, Some("dana"), 2);
    let push = event("sam", Act::Pushed, None, 3);
    for (what, pull, want) in [
        (
            "asked by name",
            pull("sam", "open", &[Direct], vec![ask.clone()]),
            vec![ASKED],
        ),
        (
            "asked, and since closed",
            pull("sam", "closed", &[Direct], vec![ask]),
            vec![],
        ),
        ("only a team asked", pull("sam", "open", &[Team], vec![]), vec![]),
        (
            "pushed after a comment",
            pull("sam", "open", &[Touched], vec![said.clone(), push.clone()]),
            vec![PUSHED],
        ),
        (
            "pushed before it",
            pull("sam", "open", &[Touched], vec![push.clone(), said.clone()]),
            vec![],
        ),
        (
            "merged",
            pull(
                "sam",
                "merged",
                &[Touched],
                vec![said.clone(), push, event("sam", Act::Merged, None, 4)],
            ),
            vec![CLOSED],
        ),
        (
            "a review dismissed",
            pull(
                "sam",
                "open",
                &[Touched],
                vec![
                    event("dana", Act::Dismissed, None, 1),
                    event("sam", Act::Undid, Some("dana"), 2),
                ],
            ),
            vec![DISMISSED],
        ),
        (
            "a reply",
            pull("dana", "open", &[Mine], vec![event("sam", Act::Changes, None, 2)]),
            vec![REPLIED],
        ),
        (
            "one's own reply",
            pull("dana", "open", &[Mine], vec![said]),
            vec![],
        ),
        (
            "checks settled",
            Pull {
                checks: Some("fail".into()),
                ..pull("dana", "open", &[Mine], vec![])
            },
            vec![CHECKS],
        ),
        (
            "checks running",
            Pull {
                checks: Some("pending".into()),
                ..pull("dana", "open", &[Mine], vec![])
            },
            vec![],
        ),
    ] {
        let on: Vec<String> = told(&pull, Level::Named)
            .into_iter()
            .map(|fact| fact.on)
            .collect();
        assert_eq!(on, want, "{what}");
    }
}

#[test]
fn it_is_marked_as_the_list_would_mark_it_and_new_commits_are_new_each_time() {
    let ask = event("sam", Act::Asked, Some("dana"), 2);
    let mut asked = pull("sam", "open", &[Search::Direct], vec![ask]);
    let marked = |pull: &Pull, level| told(pull, level)[0].fields["marked"].clone();
    let yes = |is: &str| Field::One(is.into());
    assert_eq!(marked(&asked, Level::Named), yes("yes"));
    assert_eq!(marked(&asked, Level::List), yes("no"));
    asked.review = Some("approved".into());
    assert_eq!(marked(&asked, Level::Named), yes("no"));

    let said = event("dana", Act::Commented, None, 1);
    let mut pushed = pull(
        "sam",
        "open",
        &[Search::Touched],
        vec![said, event("sam", Act::Pushed, None, 3)],
    );
    let before = told(&pushed, Level::Named)[0].key.clone();
    pushed.updated = 99;
    assert_eq!(told(&pushed, Level::Named)[0].key, before);
    pushed.head = Some("def".into());
    assert_ne!(told(&pushed, Level::Named)[0].key, before);
}
