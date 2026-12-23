//! What kampr's own chrome is painted with, and what a pane's cells are.

mod palettes;

use kampr_term::{Cell, Color as Ink};
pub use palettes::{Named, PHOSPHOR, TERMINAL, THEMES, theme};
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub bg: Color,
    pub bar: Color,
    pub surface: Color,
    pub raise: Color,
    pub line: Color,
    pub text: Color,
    pub dim: Color,
    pub mute: Color,
    pub accent: Color,
    pub accent_hi: Color,
    pub on_accent: Color,
    pub accent_soft: Color,
    pub blocked: Color,
    pub blocked_bg: Color,
    pub working: Color,
    pub idle: Color,
    pub done: Color,
    /// Whether the pane's own 16 slots are remapped to this theme's terminal skin. **Off by
    /// default**: in a real terminal the emulator already owns the ground and those slots, and
    /// the operator's goal is a herdr clone, so slots 0-15 and `Default` pass through as
    /// ordinary SGR. ADR 0009's actual concern — that absolute values stay absolute — is kept
    /// either way, because 16-255 and truecolour are never remapped.
    pub skinned: bool,
    skin: Option<&'static Skin>,
}

/// A pane's own ground, ink and sixteen slots.
#[derive(Debug, PartialEq, Eq)]
struct Skin {
    ground: Color,
    ink: Color,
    slots: [Color; 16],
}

const fn rgb(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// The classic SGR names, so a slot the operator has themed in their own emulator arrives as
/// `30`-`37`/`90`-`97` rather than as an absolute value this client picked.
const ANSI: [Color; 16] = [
    Color::Black,
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::Gray,
    Color::DarkGray,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::White,
];

impl Theme {
    pub fn skinned(self, skinned: bool) -> Self {
        Self { skinned, ..self }
    }

    /// The last thing done to a frame.
    pub fn settle(&self, buf: &mut Buffer) {
        if self.accent_soft != palettes::PICKED {
            return;
        }
        for cell in &mut buf.content {
            match cell.bg {
                palettes::PICKED => {
                    cell.bg = Color::Reset;
                    cell.fg = Color::Reset;
                    cell.modifier.toggle(Modifier::REVERSED);
                }
                palettes::HERE => {
                    cell.bg = Color::Reset;
                    cell.modifier.insert(Modifier::BOLD);
                }
                _ => {}
            }
        }
    }

    /// What a pane's own blank cell is painted on.
    pub fn ground(&self) -> Color {
        self.ink(Ink::Default, true)
    }

    fn ink(&self, ink: Ink, ground: bool) -> Color {
        match (ink, self.skin.filter(|_| self.skinned)) {
            (Ink::Default, None) => Color::Reset,
            (Ink::Default, Some(skin)) if ground => skin.ground,
            (Ink::Default, Some(skin)) => skin.ink,
            (Ink::Indexed(i), Some(skin)) if i < 16 => skin.slots[i as usize],
            (Ink::Indexed(i), None) if i < 16 => ANSI[i as usize],
            (Ink::Indexed(i), _) => Color::Indexed(i),
            (Ink::Rgb(r, g, b), _) => Color::Rgb(r, g, b),
        }
    }

    /// Reverse, dim and hidden ride as modifiers rather than being composited here: the
    /// operator's emulator does that itself, and doing it twice is what stops this being a clone.
    pub fn cell(&self, cell: &Cell) -> Style {
        let mut modifier = Modifier::empty();
        let a = cell.attrs;
        modifier.set(Modifier::BOLD, a.bold);
        modifier.set(Modifier::DIM, a.dim);
        modifier.set(Modifier::ITALIC, a.italic);
        modifier.set(Modifier::UNDERLINED, a.underline);
        modifier.set(Modifier::SLOW_BLINK, a.blink);
        modifier.set(Modifier::REVERSED, a.reverse);
        modifier.set(Modifier::CROSSED_OUT, a.strike);
        modifier.set(Modifier::HIDDEN, a.hidden);
        Style::default()
            .fg(self.ink(cell.fg, false))
            .bg(self.ink(cell.bg, true))
            .add_modifier(modifier)
    }

    pub fn status(&self, status: kampr_core::provider::AgentStatus) -> Color {
        use kampr_core::provider::AgentStatus::*;
        match status {
            Blocked => self.blocked,
            Working => self.working,
            Done => self.done,
            Idle => self.idle,
            Unknown => self.mute,
        }
    }
}
