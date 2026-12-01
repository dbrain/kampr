use super::{Area, Hit, Tab, elide, len};
use crate::theme::Theme;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

pub(super) struct Heading<'a> {
    pub name: &'a str,
    pub serving: bool,
    pub local: bool,
    pub adopted: bool,
    pub makes: bool,
    pub tabs: &'a [Tab],
    pub area: Area,
}

const QUICK: &str = " + ";
const MAKE: &str = " … ";

fn count(n: usize) -> String {
    match n {
        0..=99 => format!("{n:<2}"),
        _ => "9+".into(),
    }
}

fn cells(tabs: &[Tab]) -> Vec<(Area, String)> {
    tabs.iter()
        .map(|tab| {
            let text = match tab.area {
                Area::Terminals => format!(" {} ", tab.area.glyph()),
                area => format!(" {} {}", area.glyph(), count(tab.count)),
            };
            (tab.area, text)
        })
        .collect()
}

fn right(cells: &[(Area, String)], makes: bool) -> u16 {
    let tabs: u16 = cells.iter().map(|(_, text)| len(text)).sum();
    let adds = match makes {
        true => len(QUICK) + len(MAKE),
        false => 0,
    };
    tabs + adds
}

/// Where each cell of the switch, and the two ways to add, sit on a heading drawn at `rect`, so a click lands on what the
/// frame drew.
pub(super) fn spots(node: &str, tabs: &[Tab], makes: bool, rect: Rect) -> Vec<(Hit, Rect)> {
    let cells = cells(tabs);
    let mut x = rect.x + rect.width.saturating_sub(right(&cells, makes));
    let mut out = Vec::new();
    for (area, text) in cells {
        out.push((
            Hit::Area {
                node: node.to_string(),
                area,
            },
            Rect {
                x,
                width: len(&text),
                ..rect
            },
        ));
        x += len(&text);
    }
    if makes {
        let node = || node.to_string();
        for (hit, text, back) in [
            (Hit::Quick { node: node() }, QUICK, len(QUICK) + len(MAKE)),
            (Hit::Make { node: node() }, MAKE, len(MAKE)),
        ] {
            out.push((
                hit,
                Rect {
                    x: rect.right().saturating_sub(back),
                    width: len(text),
                    ..rect
                },
            ));
        }
    }
    out
}

pub(super) fn line<'a>(h: Heading<'_>, t: &Theme, picked: bool, width: u16) -> Line<'a> {
    let band = Style::default().bg(if picked { t.accent_soft } else { t.surface });
    let mark = match (h.adopted, h.serving) {
        (true, _) => "▣",
        (false, true) => "◆",
        (false, false) => "◇",
    };
    let health = match h.serving {
        false => t.mute,
        true => t.done,
    };
    let cells = cells(h.tabs);
    let mark = format!(" {mark} ");
    let taken = len(&mark) + right(&cells, h.makes);
    let lead = elide(h.name, width.saturating_sub(taken + 1) as usize);
    let pad = width.saturating_sub(len(&lead) + taken) as usize;
    let name = match h.local {
        true => band.fg(t.accent),
        false => band.fg(t.text),
    };
    let mut spans = vec![
        Span::styled(mark, band.fg(health)),
        Span::styled(lead, name.add_modifier(Modifier::BOLD)),
        Span::styled(" ".repeat(pad), band),
    ];
    for (area, text) in cells {
        let style = match area == h.area {
            true => band.fg(t.text).add_modifier(Modifier::REVERSED | Modifier::BOLD),
            false => band.fg(t.dim),
        };
        spans.push(Span::styled(text, style));
    }
    if h.makes {
        spans.push(Span::styled(
            QUICK,
            band.fg(t.accent).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(MAKE, band.fg(t.dim)));
    }
    Line::from(spans).style(band)
}
