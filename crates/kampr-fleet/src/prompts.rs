//! The prompts an agent's shell reports in its own log: the \`OSC 133 ; D ; <status>\` its
//! \`PROMPT_COMMAND\` prints before each one (\`Job::Interactive\`). A terminal draws nothing for it,
//! so the operator watching the shell sees an ordinary prompt.

use kampr_core::provider::ShellPrompts;

/// Longer than any \`133;D;<status>\`; a longer OSC is somebody else's and is skipped unread.
const LONGEST: usize = 32;

#[derive(Debug, Default)]
pub(crate) struct Prompts {
    seen: ShellPrompts,
    state: Scan,
    body: Vec<u8>,
    /// Nothing but the prompt itself has been written since the latest report, so the shell is
    /// still at it. A command typed there ends with Enter, which the tty echoes as a newline.
    at_prompt: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Scan {
    #[default]
    Text,
    Escape,
    Osc,
    OscEscape,
}

impl Prompts {
    pub fn push(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.state = match (self.state, b) {
                (Scan::Text, 0x1b) => Scan::Escape,
                (Scan::Text, b'\n') => {
                    self.at_prompt = false;
                    Scan::Text
                }
                (Scan::Text, _) => Scan::Text,
                (Scan::Escape, b']') => {
                    self.body.clear();
                    Scan::Osc
                }
                (Scan::Escape, 0x1b) => Scan::Escape,
                (Scan::Escape, _) => Scan::Text,
                (Scan::Osc, 0x07) => {
                    self.ended();
                    Scan::Text
                }
                (Scan::Osc, 0x1b) => Scan::OscEscape,
                (Scan::Osc, b) => {
                    if self.body.len() <= LONGEST {
                        self.body.push(b);
                    }
                    Scan::Osc
                }
                (Scan::OscEscape, b'\\') => {
                    self.ended();
                    Scan::Text
                }
                (Scan::OscEscape, b']') => {
                    self.body.clear();
                    Scan::Osc
                }
                (Scan::OscEscape, _) => Scan::Text,
            };
        }
    }

    fn ended(&mut self) {
        if self.body.len() > LONGEST {
            return;
        }
        let Ok(body) = std::str::from_utf8(&self.body) else {
            return;
        };
        let Some(rest) = body.strip_prefix("133;D") else {
            return;
        };
        self.seen.prompts += 1;
        self.seen.exit_code = rest.strip_prefix(';').and_then(|s| s.trim().parse().ok());
        self.at_prompt = true;
    }

    /// \`None\` until the first prompt, which is what makes a run a shell at all.
    pub fn seen(&self) -> Option<ShellPrompts> {
        (self.seen.prompts > 0).then_some(self.seen)
    }

    pub fn at_prompt(&self) -> bool {
        self.at_prompt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(chunks: &[&[u8]]) -> Prompts {
        let mut p = Prompts::default();
        for c in chunks {
            p.push(c);
        }
        p
    }

    #[test]
    fn each_report_is_one_prompt_with_the_status_before_it() {
        type Case<'a> = (&'a str, &'a [&'a [u8]], Option<(u32, Option<i32>)>, bool);
        let cases: &[Case] = &[
            ("nothing yet", &[b"booting\n"], None, false),
            (
                "the first prompt",
                &[b"\x1b]133;D;0\x07~ $ "],
                Some((1, Some(0))),
                true,
            ),
            (
                "a command and its end",
                &[b"\x1b]133;D;0\x07~ $ ", b"false\r\n\x1b]133;D;1\x07~ $ "],
                Some((2, Some(1))),
                true,
            ),
            (
                "typed and not yet ended",
                &[b"\x1b]133;D;0\x07~ $ ls\r\n"],
                Some((1, Some(0))),
                false,
            ),
            (
                "split across reads, ST-terminated",
                &[b"\x1b]13", b"3;D;7\x1b", b"\\~ $ "],
                Some((1, Some(7))),
                true,
            ),
            (
                "someone else's OSC",
                &[b"\x1b]0;title\x07\x1b]133;A\x07"],
                None,
                false,
            ),
            ("colour codes", &[b"\x1b[31mred\x1b[0m\n"], None, false),
            ("no status", &[b"\x1b]133;D\x07"], Some((1, None)), true),
        ];
        for (what, chunks, want, at) in cases {
            let p = read(chunks);
            assert_eq!(p.seen().map(|s| (s.prompts, s.exit_code)), *want, "{what}");
            assert_eq!(p.at_prompt(), *at, "{what}");
        }
    }
}
