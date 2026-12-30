//! A typed command as the words it is run with. No shell reads it: spaces separate and quotes group,
//! which is all that is promised. Kept in step with `dev.kampr.shared.util.parseArgs`.

pub fn split(typed: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in typed.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// The line [`split`] makes these words of.
pub fn join(words: &[String]) -> String {
    words
        .iter()
        .map(|word| quoted(word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn quoted(word: &str) -> String {
    let splits = |c: char| c.is_whitespace() || c == '"' || c == '\'';
    if !word.is_empty() && !word.contains(splits) {
        return word.into();
    }
    if !word.contains('"') {
        return format!("\"{word}\"");
    }
    let parts = word.split('"').map(|part| match part {
        "" => String::new(),
        part => format!("\"{part}\""),
    });
    parts.collect::<Vec<_>>().join("'\"'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_line_becomes_the_words_it_is_run_with() {
        for (typed, words) in [
            ("", &[][..]),
            ("   ", &[]),
            ("  --model   opus  ", &["--model", "opus"]),
            ("--p \"be terse\"", &["--p", "be terse"]),
            ("--p 'be terse'", &["--p", "be terse"]),
            (r#"--x "a 'b' c""#, &["--x", "a 'b' c"]),
            ("echo ''", &["echo", ""]),
            ("a && rm -rf $HOME;b", &["a", "&&", "rm", "-rf", "$HOME;b"]),
            ("--x \"unclosed one", &["--x", "unclosed one"]),
        ] {
            assert_eq!(split(typed), words, "{typed}");
        }
    }

    #[test]
    fn words_are_read_back_from_the_line_they_are_shown_as() {
        for words in [
            &["llm-pr-review", "{url}"][..],
            &["echo", "two words", ""],
            &["it's", "say \"hi\"", "both ' and \" here", "\"", "\\"],
        ] {
            let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
            assert_eq!(split(&join(&words)), words, "{}", join(&words));
        }
    }
}
