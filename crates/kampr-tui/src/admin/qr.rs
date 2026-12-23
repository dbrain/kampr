use qrcode::{Color as Module, EcLevel, QrCode};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// Narrower than the four modules the standard asks for: a camera reads two, and four would put a
/// gated link's code past an 80x24 window.
const QUIET: usize = 2;

const DARK: Color = Color::Rgb(0, 0, 0);
const LIGHT: Color = Color::Rgb(255, 255, 255);

/// Two modules to a cell. Dark on white whatever the theme is, because many readers refuse the
/// reverse.
pub(super) fn lines(text: &str) -> Vec<Line<'static>> {
    let Ok(code) = QrCode::with_error_correction_level(text, EcLevel::L) else {
        return Vec::new();
    };
    let side = code.width();
    let whole = side + QUIET * 2;
    let modules = code.to_colors();
    let tone = |x: usize, y: usize| {
        let inside = (QUIET..QUIET + side).contains(&x) && (QUIET..QUIET + side).contains(&y);
        match inside && modules[(y - QUIET) * side + (x - QUIET)] == Module::Dark {
            true => DARK,
            false => LIGHT,
        }
    };
    (0..whole)
        .step_by(2)
        .map(|y| {
            Line::from_iter(
                (0..whole).map(|x| Span::styled("▀", Style::default().fg(tone(x, y)).bg(tone(x, y + 1)))),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gated_link_is_whole_in_the_smallest_window_and_every_module_is_drawn() {
        let secret = "a".repeat(43);
        let link = format!("https://kampr.example.com/_gate/{secret}#pair=ab12-cd34");
        let drawn = lines(&link);
        assert!(
            drawn.len() <= 24 && drawn[0].width() <= 80,
            "{} rows",
            drawn.len()
        );

        let code = QrCode::with_error_correction_level(&link, EcLevel::L).unwrap();
        let side = code.width();
        for (i, module) in code.to_colors().into_iter().enumerate() {
            let (x, y) = (i % side + QUIET, i / side + QUIET);
            let style = drawn[y / 2].spans[x].style;
            let shown = if y % 2 == 0 { style.fg } else { style.bg };
            let want = if module == Module::Dark { DARK } else { LIGHT };
            assert_eq!(shown, Some(want), "{x},{y}");
        }
        assert_eq!(drawn[0].spans[0].style.fg, Some(LIGHT), "a white edge all round");
    }
}
