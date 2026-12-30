//! What a row says in words. Titles and names are strangers' text.

use crate::convo::stamps::day;
use kampr_client::{Pull, PullList};
use ratatui::text::Span;

/// Turns the text after it around, or is there and cannot be seen: what Unicode calls format characters,
/// private use and tags, as the app drops them too.
fn hides(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{e000}'..='\u{f8ff}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e0fff}')
}

/// Nothing that moves the cursor either.
pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !hides(*c))
        .collect()
}

/// The same of text with lines of its own.
pub(crate) fn clean_lines(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.split('\n').map(clean).collect::<Vec<_>>().join("\n")
}

/// Addresses and the names of settings are left as they came: they are sent back.
pub(super) fn cleaned(mut list: PullList) -> PullList {
    let tidy = |text: &mut String| *text = clean(text);
    for pull in &mut list.prs {
        for text in [
            &mut pull.host,
            &mut pull.repo,
            &mut pull.title,
            &mut pull.author,
            &mut pull.state,
            &mut pull.why,
        ] {
            tidy(text);
        }
        let more = [&mut pull.who, &mut pull.review, &mut pull.checks];
        more.into_iter().flatten().for_each(tidy);
        pull.bot.iter_mut().for_each(|bot| tidy(&mut bot.who));
    }
    for account in &mut list.accounts {
        tidy(&mut account.host);
        tidy(&mut account.login);
        account
            .blocked
            .iter_mut()
            .chain(&mut account.trouble)
            .for_each(tidy);
    }
    list
}

pub fn opens(url: &str) -> bool {
    url.starts_with("https://") && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub(super) fn name(pull: &Pull) -> String {
    let host = match pull.host.as_str() {
        "" | "github.com" => String::new(),
        host => format!("{host}/"),
    };
    format!("{host}{}#{}", pull.repo, pull.number)
}

/// Why it is there, and when that was. A word this build does not know is said as it is.
pub(super) fn reason(pull: &Pull) -> Option<String> {
    let who = pull.who.as_deref().filter(|who| !who.is_empty());
    let by = |what: &str| match who {
        Some(who) => format!("{what} by {who}"),
        None => what.to_string(),
    };
    let did = |what: &str| format!("{} {what}", who.unwrap_or("somebody"));
    let why = match pull.why.as_str() {
        "dismissed" => "your review was dismissed".into(),
        "asked" if who.is_none() => match pull.others {
            0 => "you were asked".into(),
            1 => "you and 1 other were asked".into(),
            n => format!("you and {n} others were asked"),
        },
        "asked" => match pull.others {
            0 => did("asked you"),
            1 => did("asked you and 1 other"),
            n => did(&format!("asked you and {n} others")),
        },
        "team" => did("asked a team of yours"),
        "approved" => by("approved"),
        "changes" => did("asked for changes"),
        "replied" => did("commented after you"),
        "pushed" => did("pushed after you"),
        "merged" => by("merged"),
        "closed" => by("closed"),
        "waiting" => "waiting on others".into(),
        other => match who {
            Some(who) => format!("{other} · {who}"),
            None => other.to_string(),
        },
    };
    let when = pull.when.filter(|when| *when > 0).map(day);
    let said = [Some(why).filter(|why| !why.is_empty()), when];
    let said: Vec<String> = said.into_iter().flatten().collect();
    (!said.is_empty()).then(|| said.join(" · "))
}

/// How the reviews of one's own stand, unless the reason has just said it.
pub(super) fn review(pull: &Pull) -> Option<&str> {
    let review = pull
        .review
        .as_deref()
        .filter(|_| pull.author.eq_ignore_ascii_case(&pull.login))?;
    match review {
        said if said == pull.why => None,
        "approved" => Some("approved"),
        "changes" => Some("changes asked for"),
        "required" => Some("needs a review"),
        other => Some(other),
    }
}

pub(crate) fn cut(text: &str, room: usize) -> String {
    let cells = |c: char| Span::raw(c.encode_utf8(&mut [0; 4]) as &str).width();
    if text.chars().map(cells).sum::<usize>() <= room {
        return text.into();
    }
    let mut left = room.saturating_sub(1);
    let fits = |c: &char| {
        let fits = cells(*c) <= left;
        left = left.saturating_sub(cells(*c));
        fits
    };
    text.chars().take_while(fits).chain(['…']).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(why: &str, who: &str, others: u32) -> Pull {
        Pull {
            why: why.into(),
            who: Some(who.into()).filter(|w: &String| !w.is_empty()),
            others,
            ..Pull::default()
        }
    }

    #[test]
    fn a_reason_is_plain_words_and_one_it_does_not_know_is_the_word_itself() {
        for (why, who, others, said) in [
            ("dismissed", "SKKapalavai", 0, "your review was dismissed"),
            ("asked", "SKKapalavai", 6, "SKKapalavai asked you and 6 others"),
            ("asked", "SKKapalavai", 1, "SKKapalavai asked you and 1 other"),
            ("asked", "", 0, "you were asked"),
            ("asked", "", 6, "you and 6 others were asked"),
            ("team", "CpuID", 0, "CpuID asked a team of yours"),
            ("approved", "CpuID", 0, "approved by CpuID"),
            ("changes", "CpuID", 0, "CpuID asked for changes"),
            ("replied", "CpuID", 0, "CpuID commented after you"),
            ("pushed", "CpuID", 0, "CpuID pushed after you"),
            ("merged", "CpuID", 0, "merged by CpuID"),
            ("closed", "", 0, "closed"),
            ("waiting", "", 0, "waiting on others"),
            ("queued", "CpuID", 0, "queued · CpuID"),
        ] {
            assert_eq!(reason(&pull(why, who, others)).as_deref(), Some(said));
        }
        assert_eq!(reason(&Pull::default()), None);
    }

    #[test]
    fn only_a_web_address_over_tls_is_opened() {
        for (url, open) in [
            ("https://github.com/a/b/pull/1", true),
            ("http://github.com/a/b/pull/1", false),
            ("file:///etc/passwd", false),
            ("javascript:alert(1)", false),
            ("https://github.com/a\u{1b}[2J", false),
            ("", false),
        ] {
            assert_eq!(opens(url), open, "{url:?}");
        }
    }

    #[test]
    fn a_title_is_cut_by_the_cells_it_takes() {
        assert_eq!(cut("harbour", 7), "harbour");
        assert_eq!(cut("harbour", 6), "harbo…");
        assert_eq!(cut("港の地図", 5), "港の…");
    }
}
