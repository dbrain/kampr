//! What a file's bytes are as text, or that they are none.

/// How far into a file its encoding is judged from.
const JUDGED: usize = 4096;

/// Windows-1252's 0x80–0x9F, the only part of it that is not Latin-1. NUL is a byte it leaves out.
const HIGH: [char; 32] = [
    '€', '\0', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\0', 'Ž', '\0', '\0', '‘', '’', '“',
    '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\0', 'ž', 'Ÿ',
];

/// The text, and the name of its encoding where that is not UTF-8.
pub fn read(bytes: &[u8]) -> Option<(String, Option<&'static str>)> {
    if let Some(rest) = bytes.strip_prefix(b"\xff\xfe") {
        return Some((wide(rest, u16::from_le_bytes), Some("UTF-16 LE")));
    }
    if let Some(rest) = bytes.strip_prefix(b"\xfe\xff") {
        return Some((wide(rest, u16::from_be_bytes), Some("UTF-16 BE")));
    }
    let judged = &bytes[..bytes.len().min(JUDGED)];
    if judged.contains(&0) {
        return unmarked_wide(bytes, judged);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => return Some((text.trim_start_matches('\u{feff}').to_owned(), None)),
        // A slice may end inside a character.
        Err(e) if e.error_len().is_none() => {
            let whole = String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned();
            return Some((whole, None));
        }
        Err(_) => {}
    }
    let undefined = |b: &u8| (0x80..0xa0).contains(b) && HIGH[usize::from(b - 0x80)] == '\0';
    if judged.iter().any(|b| control(char::from(*b)) || undefined(b)) {
        return None;
    }
    let text = bytes.iter().map(|b| match b {
        0x80..0xa0 => HIGH[usize::from(b - 0x80)],
        b => char::from(*b),
    });
    Some((text.collect(), Some("Windows-1252")))
}

/// Text that is mostly ASCII shows as a NUL in every other byte.
fn unmarked_wide(bytes: &[u8], judged: &[u8]) -> Option<(String, Option<&'static str>)> {
    let pairs = judged.len() / 2;
    let nuls = |at: usize| {
        judged
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|pair| pair[at] == 0)
            .count()
    };
    let (text, name) = if pairs > 0 && nuls(1) * 10 >= pairs * 4 && nuls(0) * 20 <= pairs {
        (wide(bytes, u16::from_le_bytes), "UTF-16 LE")
    } else if pairs > 0 && nuls(0) * 10 >= pairs * 4 && nuls(1) * 20 <= pairs {
        (wide(bytes, u16::from_be_bytes), "UTF-16 BE")
    } else {
        return None;
    };
    (!text.chars().take(pairs).any(control)).then_some((text, Some(name)))
}

fn wide(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|pair| unit(*pair));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or('\u{fffd}'))
        .collect()
}

/// Whatever a text file has no use for: not blanks, a form feed or the escape that colours a log.
fn control(c: char) -> bool {
    c < ' ' && !matches!(c, '\t' | '\n' | '\r' | '\x0c' | '\x1b')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_told_from_bytes_and_named_when_it_is_not_utf8() {
        type Read<'a> = Option<(&'a str, Option<&'a str>)>;
        let table: &[(&[u8], Read<'_>)] = &[
            (b"", Some(("", None))),
            ("\u{feff}été".as_bytes(), Some(("été", None))),
            (&"été".as_bytes()[..4], Some(("ét", None))),
            (b"\xff\xfea\0b\0", Some(("ab", Some("UTF-16 LE")))),
            (b"\0a\0b\0c", Some(("abc", Some("UTF-16 BE")))),
            (b"caf\xe9 \x80 x", Some(("café € x", Some("Windows-1252")))),
            (b"\x7fELF\x02\0\0\0\0\0\0\0", None),
            (b"\x01\xff\xfd", None),
        ];
        for (bytes, wanted) in table {
            let got = read(bytes);
            assert_eq!(got.as_ref().map(|(t, e)| (t.as_str(), *e)), *wanted, "{bytes:?}");
        }
    }
}
