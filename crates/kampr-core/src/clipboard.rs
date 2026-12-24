//! What a program in a pane copied, on its way to whoever is looking at the pane (docs/34).

use base64::Engine;

/// More than this is announced by its size alone.
pub const MAX: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub text: Option<String>,
    pub bytes: usize,
}

impl Clip {
    pub fn of(text: String) -> Option<Self> {
        let bytes = text.len();
        (bytes > 0).then(|| Self {
            text: (bytes <= MAX).then_some(text),
            bytes,
        })
    }

    /// An `OSC 52` write to the clipboard. A read (`?`) is never answered, a clear is not passed on,
    /// and a write to the primary selection alone is what a program makes of every mouse drag.
    pub fn from_osc52(selection: &[u8], data: &[u8]) -> Option<Self> {
        if data == b"?" || !(selection.is_empty() || selection.iter().any(|s| matches!(s, b'c' | b's'))) {
            return None;
        }
        let decoded = data.len() / 4 * 3;
        if decoded > MAX + 3 {
            return Some(Self {
                text: None,
                bytes: decoded,
            });
        }
        let data = data.trim_ascii();
        let data = &data[..data.iter().rposition(|b| *b != b'=').map_or(0, |at| at + 1)];
        let bytes = base64::engine::general_purpose::STANDARD_NO_PAD
            .decode(data)
            .ok()?;
        Self::of(String::from_utf8(bytes).ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(text: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .encode(text)
            .into_bytes()
    }

    #[test]
    fn only_a_write_to_the_clipboard_is_a_copy() {
        let copied = |sel: &str, data: &[u8]| Clip::from_osc52(sel.as_bytes(), data).and_then(|c| c.text);
        for sel in ["c", "s", "", "pc", "cs0"] {
            assert_eq!(
                copied(sel, &b64("héllo\n")).as_deref(),
                Some("héllo\n"),
                "{sel:?}"
            );
        }
        for sel in ["p", "q", "0", "7"] {
            assert_eq!(copied(sel, &b64("x")), None, "{sel:?}");
        }
        assert_eq!(copied("c", b"aGk").as_deref(), Some("hi"), "unpadded");
        for (why, data) in [
            ("a read", b"?".to_vec()),
            ("a clear", Vec::new()),
            ("not base64", b"!!!!".to_vec()),
            (
                "not text",
                base64::engine::general_purpose::STANDARD
                    .encode([0xff, 0xfe])
                    .into_bytes(),
            ),
        ] {
            assert_eq!(copied("c", &data), None, "{why}");
        }
    }

    #[test]
    fn a_copy_too_large_to_carry_says_how_large_it_was() {
        let whole = Clip::from_osc52(b"c", &b64(&"x".repeat(MAX))).unwrap();
        assert_eq!((whole.text.map(|t| t.len()), whole.bytes), (Some(MAX), MAX));
        for over in [MAX + 1, MAX * 3] {
            let clip = Clip::from_osc52(b"c", &b64(&"x".repeat(over))).unwrap();
            assert_eq!(clip.text, None);
            assert!(clip.bytes.abs_diff(over) < 3, "{}", clip.bytes);
        }
    }
}
