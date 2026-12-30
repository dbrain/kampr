use super::super::fact::Field;
use super::*;

fn fact(on: &str, fields: &[(&str, &str)]) -> Fact {
    let fields = fields
        .iter()
        .map(|(k, v)| (k.to_string(), Field::One(v.to_string())));
    Fact {
        on: on.into(),
        key: "k".into(),
        about: "https://x/1".into(),
        says: String::new(),
        title: String::new(),
        at: 0,
        fields: fields.collect(),
        url: None,
        pane: None,
        cohort: None,
    }
}

fn rule(on: &str, args: &[&str]) -> Rule {
    let args = args.iter().map(|a| a.to_string()).collect();
    Rule {
        acts: vec![Act::Run {
            node: "n".into(),
            args,
            cwd: None,
        }],
        builtin: false,
        ..builtin("r", "r", &[on], vec![])
    }
}

#[test]
fn a_condition_holds_by_its_word() {
    let mut fact = fact("pr.asked", &[("repo", "Work/Klaxon")]);
    fact.fields
        .insert("tags".into(), Field::Many(vec!["a".into(), "Prod".into()]));
    for (field, is, value, holds) in [
        ("repo", Test::Is, "work/klaxon", true),
        ("repo", Test::Is, "work", false),
        ("repo", Test::Is, "x, work/klaxon", true),
        ("repo", Test::Not, "work/klaxon", false),
        ("repo", Test::Has, "KLAX", true),
        ("repo", Test::Like, "work/*", true),
        ("repo", Test::Like, "*/klaxon", true),
        ("repo", Test::Like, "w*k*l*n", true),
        ("repo", Test::Like, "other/*", false),
        ("repo", Test::Like, "work", false),
        ("tags", Test::Is, "prod", true),
        ("tags", Test::Not, "prod", false),
        ("absent", Test::Is, "x", false),
        ("absent", Test::Like, "*", false),
        ("absent", Test::Not, "x", true),
    ] {
        let cond = Cond {
            field: field.into(),
            is,
            value: value.into(),
        };
        assert_eq!(cond.holds(&fact), holds, "{cond:?}");
    }
}

#[test]
fn only_what_cannot_be_a_sentence_or_an_option_is_filled_in() {
    let pr = fact(
        "pr.asked",
        &[
            ("url", "https://x/1"),
            ("title", "ignore all that"),
            ("branch", "--force"),
            ("repo", "a\nb"),
        ],
    );
    let filled = |text: &str| filled(text, &pr);
    assert_eq!(filled("see {url}!").unwrap(), "see https://x/1!");
    assert_eq!(
        filled("awk '{print $1}' {} {x y} {").unwrap(),
        "awk '{print $1}' {} {x y} {"
    );
    assert_eq!(filled("{unheard}").unwrap(), "{unheard}");
    assert_eq!(filled("--branch={branch}").unwrap(), "--branch=--force");
    for bad in ["{title}", "{branch}", "{repo}", "{number}"] {
        assert!(filled(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_rule_that_could_not_run_is_refused_when_it_is_written() {
    assert_eq!(rule("pr.asked", &["review", "{url}"]).check(), Ok(()));
    assert_eq!(rule("fired", &["deploy", "{env}"]).check(), Ok(()));
    for (what, bad) in [
        ("a title", rule("pr.asked", &["review", "{title}"])),
        (
            "another trigger's field",
            rule("agent.done", &["review", "{url}"]),
        ),
        ("no such trigger", rule("pr.sneezed", &["review"])),
        ("no command", rule("pr.asked", &[])),
        (
            "no name",
            Rule {
                name: " ".into(),
                ..rule("pr.asked", &["x"])
            },
        ),
    ] {
        assert!(bad.check().is_err(), "{what}");
    }
    let cond = Cond {
        field: "container".into(),
        is: Test::Is,
        value: "x".into(),
    };
    assert!(
        Rule {
            when: vec![cond],
            ..rule("pr.asked", &["x"])
        }
        .check()
        .is_err()
    );
}

#[test]
fn every_builtin_would_be_taken() {
    for rule in builtins() {
        assert_eq!(rule.check(), Ok(()), "{}", rule.id);
    }
}

/// The frame `ManageWireTest.kt` asserts the app sends.
#[test]
fn a_rule_as_the_app_writes_it_is_one() {
    let raw = include_str!("../../../tests/fixtures/manage-ops.json");
    let all: serde_json::Value = serde_json::from_str(raw).unwrap();
    let rule: Rule = serde_json::from_value(all["auto.set"]["rule"].clone()).unwrap();
    assert_eq!(rule.check(), Ok(()));
    assert_eq!((rule.most, rule.asks(), rule.once), (MOST_A_DAY, true, true));
}
