//! A graphics command's keys, as kitty's protocol document names them.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Control {
    pub action: u8,
    pub medium: u8,
    pub format: u32,
    pub compressed: bool,
    pub image: Option<u32>,
    pub number: Option<u32>,
    pub placement: Option<u32>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    pub width: u32,
    pub height: u32,
    pub size: Option<u64>,
    pub offset: u64,
    pub more: bool,
    pub quiet: u8,
    pub virtual_: bool,
    pub stay: bool,
    pub delete: u8,
    /// x, y, w, h: the part of the picture shown, in pixels.
    pub crop: [u32; 4],
}

/// The keys and the payload of one command; a key kitty would refuse makes the whole command
/// one it ignores, as an unparsable one is to kitty.
pub(crate) fn parse(body: &[u8]) -> Option<(Control, &[u8])> {
    let (keys, payload) = match body.iter().position(|&b| b == b';') {
        Some(at) => (&body[..at], &body[at + 1..]),
        None => (body, &[][..]),
    };
    let mut c = Control {
        action: b't',
        medium: b'd',
        format: 32,
        delete: b'a',
        ..Control::default()
    };
    for pair in std::str::from_utf8(keys)
        .ok()?
        .split(',')
        .filter(|p| !p.is_empty())
    {
        let (key, value) = pair.split_once('=')?;
        let byte = || value.bytes().next().filter(|_| value.len() == 1);
        let n = || value.parse::<u64>().ok();
        match key {
            "a" => c.action = byte()?,
            "t" => c.medium = byte()?,
            "f" => c.format = n()?.try_into().ok()?,
            "o" => c.compressed = byte()? == b'z',
            "i" => c.image = Some(n()?.try_into().ok()?),
            "I" => c.number = Some(n()?.try_into().ok()?),
            "p" => c.placement = Some(n()?.try_into().ok()?),
            "c" => c.cols = Some(n()?.try_into().ok()?),
            "r" => c.rows = Some(n()?.try_into().ok()?),
            "s" => c.width = n()?.try_into().ok()?,
            "v" => c.height = n()?.try_into().ok()?,
            "S" => c.size = Some(n()?),
            "O" => c.offset = n()?,
            "m" => c.more = n()? == 1,
            "q" => c.quiet = n()?.try_into().ok()?,
            "U" => c.virtual_ = n()? == 1,
            "C" => c.stay = n()? == 1,
            "d" => c.delete = byte()?,
            "x" => c.crop[0] = n()?.try_into().ok()?,
            "y" => c.crop[1] = n()?.try_into().ok()?,
            "w" => c.crop[2] = n()?.try_into().ok()?,
            "h" => c.crop[3] = n()?.try_into().ok()?,
            _ => {}
        }
    }
    Some((c, payload))
}

impl Control {
    /// kitty answers a command only when it names an image, and `q` silences the OK (1) or
    /// everything (2).
    pub fn reply(&self, image: Option<u32>, outcome: Result<(), &str>) -> Option<String> {
        let silent = match outcome {
            Ok(()) => self.quiet >= 1,
            Err(_) => self.quiet >= 2,
        };
        if silent || (self.image.is_none() && self.number.is_none()) {
            return None;
        }
        let mut keys = Vec::new();
        if let Some(image) = image.or(self.image) {
            keys.push(format!("i={image}"));
        }
        if let Some(number) = self.number {
            keys.push(format!("I={number}"));
        }
        if let Some(placement) = self.placement {
            keys.push(format!("p={placement}"));
        }
        Some(format!(
            "\x1b_G{};{}\x1b\\",
            keys.join(","),
            outcome.err().unwrap_or("OK")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_claude_code_sends() {
        let (c, payload) = parse(b"a=T,U=1,q=2,f=100,i=7763368,c=17,r=8,p=1,m=1;iVBO").unwrap();
        assert_eq!(payload, b"iVBO");
        assert_eq!(
            c,
            Control {
                action: b'T',
                medium: b'd',
                format: 100,
                image: Some(7_763_368),
                placement: Some(1),
                cols: Some(17),
                rows: Some(8),
                more: true,
                quiet: 2,
                virtual_: true,
                delete: b'a',
                ..Control::default()
            }
        );
        assert!(!parse(b"m=0,q=2").unwrap().0.more);
        assert_eq!(parse(b"a=q,i=x"), None);
    }

    type Case<'a> = (&'a [u8], Result<(), &'a str>, Option<&'a str>);

    #[test]
    fn answers_as_kitty_does() {
        let query = parse(b"i=31,s=1,v=1,a=q,t=d,f=24").unwrap().0;
        assert_eq!(query.reply(None, Ok(())).as_deref(), Some("\x1b_Gi=31;OK\x1b\\"));
        let cases: [Case; 5] = [
            (b"a=T,q=1,i=4", Ok(()), None),
            (
                b"a=T,q=1,i=4",
                Err("ENOENT:gone"),
                Some("\x1b_Gi=4;ENOENT:gone\x1b\\"),
            ),
            (b"a=T,q=2,i=4", Err("ENOENT:gone"), None),
            (b"a=T", Ok(()), None),
            (b"a=T,I=9,p=2", Ok(()), Some("\x1b_Gi=77,I=9,p=2;OK\x1b\\")),
        ];
        for (keys, outcome, want) in cases {
            let c = parse(keys).unwrap().0;
            let image = c.image.or(c.number.map(|_| 77));
            assert_eq!(
                c.reply(image, outcome).as_deref(),
                want,
                "{}",
                String::from_utf8_lossy(keys)
            );
        }
    }
}
