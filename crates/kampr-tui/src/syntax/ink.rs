use super::{Span, Token};
use crate::theme::Theme;
use ratatui::style::{Color, Style};
use ratatui::text::Span as Text;

const CALL: Color = Color::Rgb(0x58, 0xA6, 0xB8);
const META: Color = Color::Rgb(0xD9, 0x8B, 0xA0);

pub fn ink(token: Token, theme: &Theme) -> Color {
    match token {
        Token::Plain => theme.text,
        Token::Keyword => theme.accent,
        Token::Text => theme.done,
        Token::Number => mix(theme.accent, theme.blocked, 45),
        Token::Comment => theme.mute,
        Token::Punct => theme.dim,
        Token::Call => mix(CALL, theme.text, 25),
        Token::Meta => mix(META, theme.text, 25),
    }
}

/// `percent` of `over` laid on `under`. Only absolute colours can be mixed, so a named one is
/// returned as it is.
pub fn mix(under: Color, over: Color, percent: u16) -> Color {
    let (Color::Rgb(ur, ug, ub), Color::Rgb(or, og, ob)) = (under, over) else {
        return under;
    };
    let blend = |u: u8, o: u8| ((u16::from(u) * (100 - percent) + u16::from(o) * percent) / 100) as u8;
    Color::Rgb(blend(ur, or), blend(ug, og), blend(ub, ob))
}

/// `line` as styled runs that together are all of it, each on `base` with its token's colour.
pub fn paint<'a>(line: &'a str, spans: &[Span], base: Style, theme: &Theme) -> Vec<Text<'a>> {
    let plain = base.fg(ink(Token::Plain, theme));
    let mut out = Vec::new();
    let mut at = 0;
    for span in spans {
        if span.start > at {
            out.push(Text::styled(&line[at..span.start], plain));
        }
        out.push(Text::styled(
            &line[span.start..span.end],
            base.fg(ink(span.token, theme)),
        ));
        at = span.end;
    }
    if at < line.len() {
        out.push(Text::styled(&line[at..], plain));
    }
    out
}
