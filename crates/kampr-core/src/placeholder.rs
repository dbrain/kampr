//! kitty's Unicode placeholders (docs/32): a picture drawn as cells, so that it travels in the
//! cell model, scrolls with the text and needs nothing new on the wire.

pub const BASE: char = '\u{10EEEE}';

/// kitty's `rowcolumn-diacritics.txt`: the n-th mark is row, column or id byte n.
pub const DIACRITICS: [char; 297] = [
    '\u{305}',
    '\u{30d}',
    '\u{30e}',
    '\u{310}',
    '\u{312}',
    '\u{33d}',
    '\u{33e}',
    '\u{33f}',
    '\u{346}',
    '\u{34a}',
    '\u{34b}',
    '\u{34c}',
    '\u{350}',
    '\u{351}',
    '\u{352}',
    '\u{357}',
    '\u{35b}',
    '\u{363}',
    '\u{364}',
    '\u{365}',
    '\u{366}',
    '\u{367}',
    '\u{368}',
    '\u{369}',
    '\u{36a}',
    '\u{36b}',
    '\u{36c}',
    '\u{36d}',
    '\u{36e}',
    '\u{36f}',
    '\u{483}',
    '\u{484}',
    '\u{485}',
    '\u{486}',
    '\u{487}',
    '\u{592}',
    '\u{593}',
    '\u{594}',
    '\u{595}',
    '\u{597}',
    '\u{598}',
    '\u{599}',
    '\u{59c}',
    '\u{59d}',
    '\u{59e}',
    '\u{59f}',
    '\u{5a0}',
    '\u{5a1}',
    '\u{5a8}',
    '\u{5a9}',
    '\u{5ab}',
    '\u{5ac}',
    '\u{5af}',
    '\u{5c4}',
    '\u{610}',
    '\u{611}',
    '\u{612}',
    '\u{613}',
    '\u{614}',
    '\u{615}',
    '\u{616}',
    '\u{617}',
    '\u{657}',
    '\u{658}',
    '\u{659}',
    '\u{65a}',
    '\u{65b}',
    '\u{65d}',
    '\u{65e}',
    '\u{6d6}',
    '\u{6d7}',
    '\u{6d8}',
    '\u{6d9}',
    '\u{6da}',
    '\u{6db}',
    '\u{6dc}',
    '\u{6df}',
    '\u{6e0}',
    '\u{6e1}',
    '\u{6e2}',
    '\u{6e4}',
    '\u{6e7}',
    '\u{6e8}',
    '\u{6eb}',
    '\u{6ec}',
    '\u{730}',
    '\u{732}',
    '\u{733}',
    '\u{735}',
    '\u{736}',
    '\u{73a}',
    '\u{73d}',
    '\u{73f}',
    '\u{740}',
    '\u{741}',
    '\u{743}',
    '\u{745}',
    '\u{747}',
    '\u{749}',
    '\u{74a}',
    '\u{7eb}',
    '\u{7ec}',
    '\u{7ed}',
    '\u{7ee}',
    '\u{7ef}',
    '\u{7f0}',
    '\u{7f1}',
    '\u{7f3}',
    '\u{816}',
    '\u{817}',
    '\u{818}',
    '\u{819}',
    '\u{81b}',
    '\u{81c}',
    '\u{81d}',
    '\u{81e}',
    '\u{81f}',
    '\u{820}',
    '\u{821}',
    '\u{822}',
    '\u{823}',
    '\u{825}',
    '\u{826}',
    '\u{827}',
    '\u{829}',
    '\u{82a}',
    '\u{82b}',
    '\u{82c}',
    '\u{82d}',
    '\u{951}',
    '\u{953}',
    '\u{954}',
    '\u{f82}',
    '\u{f83}',
    '\u{f86}',
    '\u{f87}',
    '\u{135d}',
    '\u{135e}',
    '\u{135f}',
    '\u{17dd}',
    '\u{193a}',
    '\u{1a17}',
    '\u{1a75}',
    '\u{1a76}',
    '\u{1a77}',
    '\u{1a78}',
    '\u{1a79}',
    '\u{1a7a}',
    '\u{1a7b}',
    '\u{1a7c}',
    '\u{1b6b}',
    '\u{1b6d}',
    '\u{1b6e}',
    '\u{1b6f}',
    '\u{1b70}',
    '\u{1b71}',
    '\u{1b72}',
    '\u{1b73}',
    '\u{1cd0}',
    '\u{1cd1}',
    '\u{1cd2}',
    '\u{1cda}',
    '\u{1cdb}',
    '\u{1ce0}',
    '\u{1dc0}',
    '\u{1dc1}',
    '\u{1dc3}',
    '\u{1dc4}',
    '\u{1dc5}',
    '\u{1dc6}',
    '\u{1dc7}',
    '\u{1dc8}',
    '\u{1dc9}',
    '\u{1dcb}',
    '\u{1dcc}',
    '\u{1dd1}',
    '\u{1dd2}',
    '\u{1dd3}',
    '\u{1dd4}',
    '\u{1dd5}',
    '\u{1dd6}',
    '\u{1dd7}',
    '\u{1dd8}',
    '\u{1dd9}',
    '\u{1dda}',
    '\u{1ddb}',
    '\u{1ddc}',
    '\u{1ddd}',
    '\u{1dde}',
    '\u{1ddf}',
    '\u{1de0}',
    '\u{1de1}',
    '\u{1de2}',
    '\u{1de3}',
    '\u{1de4}',
    '\u{1de5}',
    '\u{1de6}',
    '\u{1dfe}',
    '\u{20d0}',
    '\u{20d1}',
    '\u{20d4}',
    '\u{20d5}',
    '\u{20d6}',
    '\u{20d7}',
    '\u{20db}',
    '\u{20dc}',
    '\u{20e1}',
    '\u{20e7}',
    '\u{20e9}',
    '\u{20f0}',
    '\u{2cef}',
    '\u{2cf0}',
    '\u{2cf1}',
    '\u{2de0}',
    '\u{2de1}',
    '\u{2de2}',
    '\u{2de3}',
    '\u{2de4}',
    '\u{2de5}',
    '\u{2de6}',
    '\u{2de7}',
    '\u{2de8}',
    '\u{2de9}',
    '\u{2dea}',
    '\u{2deb}',
    '\u{2dec}',
    '\u{2ded}',
    '\u{2dee}',
    '\u{2def}',
    '\u{2df0}',
    '\u{2df1}',
    '\u{2df2}',
    '\u{2df3}',
    '\u{2df4}',
    '\u{2df5}',
    '\u{2df6}',
    '\u{2df7}',
    '\u{2df8}',
    '\u{2df9}',
    '\u{2dfa}',
    '\u{2dfb}',
    '\u{2dfc}',
    '\u{2dfd}',
    '\u{2dfe}',
    '\u{2dff}',
    '\u{a66f}',
    '\u{a67c}',
    '\u{a67d}',
    '\u{a6f0}',
    '\u{a6f1}',
    '\u{a8e0}',
    '\u{a8e1}',
    '\u{a8e2}',
    '\u{a8e3}',
    '\u{a8e4}',
    '\u{a8e5}',
    '\u{a8e6}',
    '\u{a8e7}',
    '\u{a8e8}',
    '\u{a8e9}',
    '\u{a8ea}',
    '\u{a8eb}',
    '\u{a8ec}',
    '\u{a8ed}',
    '\u{a8ee}',
    '\u{a8ef}',
    '\u{a8f0}',
    '\u{a8f1}',
    '\u{aab0}',
    '\u{aab2}',
    '\u{aab3}',
    '\u{aab7}',
    '\u{aab8}',
    '\u{aabe}',
    '\u{aabf}',
    '\u{aac1}',
    '\u{fe20}',
    '\u{fe21}',
    '\u{fe22}',
    '\u{fe23}',
    '\u{fe24}',
    '\u{fe25}',
    '\u{fe26}',
    '\u{10a0f}',
    '\u{10a38}',
    '\u{1d185}',
    '\u{1d186}',
    '\u{1d187}',
    '\u{1d188}',
    '\u{1d189}',
    '\u{1d1aa}',
    '\u{1d1ab}',
    '\u{1d1ac}',
    '\u{1d1ad}',
    '\u{1d242}',
    '\u{1d243}',
    '\u{1d244}',
];

/// What a reader sees of `text`: each placeholder, marks and all, is the blank cell it takes.
pub fn spaced(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains(BASE) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == BASE {
            out.push(' ');
            while chars.next_if(|m| index(*m).is_some()).is_some() {}
        } else {
            out.push(c);
        }
    }
    out.into()
}

/// The attachment id a client fetches `image` by (docs/32).
pub fn attachment_id(image: u32) -> String {
    kampr_journal::Source::Graphic(image).encode()
}

/// Where one placeholder cell sits in its picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub image: u32,
    pub row: u16,
    pub col: u16,
}

pub fn index(mark: char) -> Option<u16> {
    DIACRITICS.binary_search(&mark).ok().map(|i| i as u16)
}

/// The id a 24-bit foreground names.
pub fn rgb_id(r: u8, g: u8, b: u8) -> u32 {
    u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

/// The foreground that names `image`, and the third diacritic its top byte needs.
pub fn ink(image: u32) -> ((u8, u8, u8), Option<char>) {
    let rgb = ((image >> 16) as u8, (image >> 8) as u8, image as u8);
    let high = (image >> 24) as usize;
    (rgb, (high > 0).then(|| DIACRITICS[high]))
}

/// The marks a cell at (`row`, `col`) of `image` carries; `None` past the table.
pub fn marks(image: u32, row: u16, col: u16) -> Option<String> {
    let row = *DIACRITICS.get(row as usize)?;
    let col = *DIACRITICS.get(col as usize)?;
    let mut marks = String::from_iter([row, col]);
    marks.extend(ink(image).1);
    Some(marks)
}

/// The cell `base`+`marks` with foreground id `fg`, read as kitty reads it: a missing column
/// continues `left`'s, a missing row takes `left`'s, when `left` is the same picture.
pub fn read(base: char, marks: &str, fg: u32, left: Option<Slot>) -> Option<Slot> {
    if base != BASE {
        return None;
    }
    let mut found = marks.chars().map(index);
    let row = found.next().flatten();
    let col = found.next().flatten();
    let high = found.next().flatten();
    let image = fg | high.map_or(0, |h| u32::from(h) << 24);
    let left = left.filter(|l| l.image == image && row.is_none_or(|r| r == l.row));
    match (row, col, left) {
        (Some(row), Some(col), _) => Some(Slot { image, row, col }),
        (row, None, Some(left)) => Some(Slot {
            image,
            row: row.unwrap_or(left.row),
            col: left.col + 1,
        }),
        (Some(row), None, None) => Some(Slot { image, row, col: 0 }),
        (None, _, _) => Some(Slot {
            image,
            row: 0,
            col: col.unwrap_or(0),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(row: u16, col: u16) -> String {
        marks(7_763_368, row, col).unwrap()
    }

    #[test]
    fn reads_what_claude_code_draws() {
        let (r, g, b) = ink(7_763_368).0;
        assert_eq!((r, g, b), (118, 117, 168));
        let fg = rgb_id(r, g, b);
        for (row, col) in [(0, 0), (0, 16), (7, 3), (296, 296)] {
            let slot = read(BASE, &marks(fg, row, col).unwrap(), fg, None).unwrap();
            assert_eq!(slot, Slot { image: fg, row, col });
        }
        assert_eq!(cell(0, 1), "\u{305}\u{30d}");
    }

    #[test]
    fn a_missing_mark_continues_the_cell_to_its_left() {
        let left = Slot {
            image: 5,
            row: 2,
            col: 3,
        };
        let row_only = DIACRITICS[2].to_string();
        let cases = [
            (
                "",
                Some(left),
                Some(Slot {
                    image: 5,
                    row: 2,
                    col: 4,
                }),
            ),
            (
                row_only.as_str(),
                Some(left),
                Some(Slot {
                    image: 5,
                    row: 2,
                    col: 4,
                }),
            ),
            (
                "",
                Some(Slot { image: 6, ..left }),
                Some(Slot {
                    image: 5,
                    row: 0,
                    col: 0,
                }),
            ),
            (
                row_only.as_str(),
                None,
                Some(Slot {
                    image: 5,
                    row: 2,
                    col: 0,
                }),
            ),
        ];
        for (marks, left, want) in cases {
            assert_eq!(read(BASE, marks, 5, left), want, "{marks:?} after {left:?}");
        }
        assert_eq!(read('x', "", 5, None), None);
    }

    #[test]
    fn a_third_mark_is_the_ids_top_byte() {
        let image = 0x0301_0203;
        let marks = marks(image, 1, 2).unwrap();
        let (r, g, b) = ink(image).0;
        assert_eq!(
            read(BASE, &marks, rgb_id(r, g, b), None),
            Some(Slot {
                image,
                row: 1,
                col: 2
            })
        );
    }
}
