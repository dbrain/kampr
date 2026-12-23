//! The app's themes (`Themes.kt`, `TerminalPalette.kt`), by the names `tui.toml` keeps. A skin is a
//! pane's own sixteen slots, one to a theme and never a light one (ADR 0009).

use super::{Skin, Theme, rgb};
use ratatui::style::Color;

pub struct Named {
    pub key: &'static str,
    pub name: &'static str,
    pub theme: Theme,
}

const fn named(key: &'static str, name: &'static str, theme: Theme) -> Named {
    Named { key, name, theme }
}

pub static THEMES: [Named; 9] = [
    named("phosphor-dark", "Phosphor · dark", PHOSPHOR),
    named("phosphor-light", "Phosphor · light", PHOSPHOR_LIGHT),
    named("soft-dark", "Soft · dark", SOFT_DARK),
    named("soft-light", "Soft · light", SOFT_LIGHT),
    named("warm-dark", "Warm · dark", WARM_DARK),
    named("warm-light", "Warm · light", WARM_LIGHT),
    named("brutalist-dark", "Brutalist · dark", BRUTALIST_DARK),
    named("brutalist-light", "Brutalist · light", BRUTALIST_LIGHT),
    named("terminal", "This terminal's own", TERMINAL),
];

pub fn theme(key: &str) -> Option<Theme> {
    THEMES.iter().find(|each| each.key == key).map(|each| each.theme)
}

/// Grounds no palette has. [`Theme::settle`] turns them into what a terminal's own colours do have: a
/// picked row in reverse video, and the row in hand in bold.
pub(super) const PICKED: Color = Color::Rgb(1, 2, 3);
pub(super) const HERE: Color = Color::Rgb(3, 2, 1);

/// The sixteen slots and the default pair the emulator is themed with, so nothing here is absolute.
pub const TERMINAL: Theme = Theme {
    bg: Color::Reset,
    bar: Color::Reset,
    surface: Color::Reset,
    raise: HERE,
    line: Color::DarkGray,
    text: Color::Reset,
    dim: Color::Reset,
    mute: Color::DarkGray,
    accent: Color::Cyan,
    accent_hi: Color::Cyan,
    on_accent: Color::Black,
    accent_soft: PICKED,
    blocked: Color::Red,
    blocked_bg: Color::Reset,
    working: Color::Yellow,
    idle: Color::DarkGray,
    done: Color::Green,
    skinned: false,
    skin: None,
};

pub const PHOSPHOR: Theme = Theme {
    bg: rgb(0x0A0B0A),
    bar: rgb(0x0C0E0C),
    surface: rgb(0x101210),
    raise: rgb(0x171A17),
    line: rgb(0x1D211D),
    text: rgb(0xCDD6CD),
    dim: rgb(0x8F998F),
    mute: rgb(0x7D8A7D),
    accent: rgb(0xF5C542),
    accent_hi: rgb(0xFFD968),
    on_accent: rgb(0x0A0B0A),
    accent_soft: rgb(0x16130A),
    blocked: rgb(0xFF5F56),
    blocked_bg: rgb(0x150D0C),
    working: rgb(0xF5C542),
    idle: rgb(0x7D8B7D),
    done: rgb(0x57C46B),
    skinned: false,
    skin: Some(&PHOSPHOR_SKIN),
};

pub const PHOSPHOR_LIGHT: Theme = Theme {
    bg: rgb(0xF3F5EF),
    bar: rgb(0xEAEEE4),
    surface: rgb(0xFBFCF8),
    raise: rgb(0xDDE3D3),
    line: rgb(0xCDD5C1),
    text: rgb(0x0F150D),
    dim: rgb(0x4C5548),
    mute: rgb(0x596252),
    accent: rgb(0x7A5400),
    accent_hi: rgb(0x5C3F00),
    on_accent: rgb(0xFFFFFF),
    accent_soft: rgb(0xF0E6C8),
    blocked: rgb(0xA82015),
    blocked_bg: rgb(0xF8E3E0),
    working: rgb(0x7A5400),
    idle: rgb(0x596253),
    done: rgb(0x1D5E2A),
    skinned: false,
    skin: Some(&PHOSPHOR_SKIN),
};

/// The app draws `accent_soft` here and in the light one as a wash over whatever is under it, and a cell
/// has nothing under it: these are the wash as an opaque ground.
pub const SOFT_DARK: Theme = Theme {
    bg: rgb(0x0E0F13),
    bar: rgb(0x12141A),
    surface: rgb(0x171A21),
    raise: rgb(0x22262F),
    line: rgb(0x1E2129),
    text: rgb(0xE8EAF0),
    dim: rgb(0x9DA2B0),
    mute: rgb(0x8B92A1),
    accent: rgb(0x6EA8FE),
    accent_hi: rgb(0x9CC4FF),
    on_accent: rgb(0x0E0F13),
    accent_soft: rgb(0x162030),
    blocked: rgb(0xFF6B6B),
    blocked_bg: rgb(0x2C1B20),
    working: rgb(0xFFC857),
    idle: rgb(0x8C92A3),
    done: rgb(0x58D68D),
    skinned: false,
    skin: Some(&SOFT_SKIN),
};

pub const SOFT_LIGHT: Theme = Theme {
    bg: rgb(0xF7F8FB),
    bar: rgb(0xEEF1F7),
    surface: rgb(0xFFFFFF),
    raise: rgb(0xE2E7F0),
    line: rgb(0xD8DEE9),
    text: rgb(0x12151B),
    dim: rgb(0x505665),
    mute: rgb(0x5C6272),
    accent: rgb(0x2560CC),
    accent_hi: rgb(0x17439A),
    on_accent: rgb(0xFFFFFF),
    accent_soft: rgb(0xDCE7FA),
    blocked: rgb(0xB8281F),
    blocked_bg: rgb(0xFBE4E1),
    working: rgb(0x8A5A00),
    idle: rgb(0x5A6377),
    done: rgb(0x0F6B45),
    skinned: false,
    skin: Some(&SOFT_SKIN),
};

pub const WARM_DARK: Theme = Theme {
    bg: rgb(0x12100E),
    bar: rgb(0x171412),
    surface: rgb(0x1A1714),
    raise: rgb(0x241F1B),
    line: rgb(0x221E1A),
    text: rgb(0xEFE7DC),
    dim: rgb(0xA49A90),
    mute: rgb(0x958B7E),
    accent: rgb(0xE0A458),
    accent_hi: rgb(0xF0BD7C),
    on_accent: rgb(0x12100E),
    accent_soft: rgb(0x211A12),
    blocked: rgb(0xE0685A),
    blocked_bg: rgb(0x2A1613),
    working: rgb(0xE0A458),
    idle: rgb(0x988A7B),
    done: rgb(0x7FB069),
    skinned: false,
    skin: Some(&WARM_SKIN),
};

pub const WARM_LIGHT: Theme = Theme {
    bg: rgb(0xFAF6EF),
    bar: rgb(0xF3ECDF),
    surface: rgb(0xFFFDF8),
    raise: rgb(0xEAE0CD),
    line: rgb(0xDED3BF),
    text: rgb(0x1C1610),
    dim: rgb(0x5C5144),
    mute: rgb(0x685E4F),
    accent: rgb(0x8F5210),
    accent_hi: rgb(0x6E3C06),
    on_accent: rgb(0xFFFDF8),
    accent_soft: rgb(0xF2E3CB),
    blocked: rgb(0xA83521),
    blocked_bg: rgb(0xF8E2DA),
    working: rgb(0x8F5210),
    idle: rgb(0x695D4A),
    done: rgb(0x3A6127),
    skinned: false,
    skin: Some(&WARM_SKIN),
};

/// The app marks a row here by its outline and gives it no ground of its own. A line of cells has no
/// outline, so in these two `raise` and `accent_soft` are ours.
pub const BRUTALIST_DARK: Theme = Theme {
    bg: rgb(0x000000),
    bar: rgb(0x000000),
    surface: rgb(0x000000),
    raise: rgb(0x262626),
    line: rgb(0xFFFFFF),
    text: rgb(0xFFFFFF),
    dim: rgb(0x8A8A8A),
    mute: rgb(0x7A7A7A),
    accent: rgb(0xFF2B1F),
    accent_hi: rgb(0xFF6A60),
    on_accent: rgb(0x000000),
    accent_soft: rgb(0x3D0A06),
    blocked: rgb(0xFF2B1F),
    blocked_bg: rgb(0x000000),
    working: rgb(0xFFFFFF),
    idle: rgb(0x7A7A7A),
    done: rgb(0xFFFFFF),
    skinned: false,
    skin: Some(&BRUTALIST_SKIN),
};

pub const BRUTALIST_LIGHT: Theme = Theme {
    bg: rgb(0xFFFFFF),
    bar: rgb(0xFFFFFF),
    surface: rgb(0xFFFFFF),
    raise: rgb(0xE6E6E6),
    line: rgb(0x000000),
    text: rgb(0x000000),
    dim: rgb(0x4A4A4A),
    mute: rgb(0x5E5E5E),
    accent: rgb(0xCC0A00),
    accent_hi: rgb(0x960700),
    on_accent: rgb(0xFFFFFF),
    accent_soft: rgb(0xFFDAD6),
    blocked: rgb(0xCC0A00),
    blocked_bg: rgb(0xFFFFFF),
    working: rgb(0x000000),
    idle: rgb(0x717171),
    done: rgb(0x000000),
    skinned: false,
    skin: Some(&BRUTALIST_SKIN),
};

static PHOSPHOR_SKIN: Skin = Skin {
    ground: rgb(0x050705),
    ink: rgb(0xC9D5C7),
    slots: [
        rgb(0x131A13),
        rgb(0xFF5F4A),
        rgb(0x57C46B),
        rgb(0xF5C542),
        rgb(0x58A6B8),
        rgb(0xD98BA0),
        rgb(0x7FE0C8),
        rgb(0xC4CFC2),
        rgb(0x6F7D6D),
        rgb(0xFF8A72),
        rgb(0x7FDC8E),
        rgb(0xFFD968),
        rgb(0x7FC8D8),
        rgb(0xEEADBE),
        rgb(0xA6F0DE),
        rgb(0xE9F0E7),
    ],
};

static SOFT_SKIN: Skin = Skin {
    ground: rgb(0x0B0D12),
    ink: rgb(0xDDE3EE),
    slots: [
        rgb(0x1B1F27),
        rgb(0xF2707A),
        rgb(0x5FD68F),
        rgb(0xE9C46A),
        rgb(0x7FB0FF),
        rgb(0xC79BE0),
        rgb(0x5FD2D2),
        rgb(0xC6CCD9),
        rgb(0x7C8496),
        rgb(0xFF8E96),
        rgb(0x86E9AB),
        rgb(0xF7D98C),
        rgb(0xA6C8FF),
        rgb(0xDDB8F0),
        rgb(0x8CE7E7),
        rgb(0xF2F5FA),
    ],
};

static WARM_SKIN: Skin = Skin {
    ground: rgb(0x15110D),
    ink: rgb(0xEEE4D5),
    slots: [
        rgb(0x241F1A),
        rgb(0xD9604E),
        rgb(0x7FB069),
        rgb(0xE0A458),
        rgb(0x7A93C4),
        rgb(0xC48AA8),
        rgb(0x79B8B0),
        rgb(0xD8CDBC),
        rgb(0x8A7D6D),
        rgb(0xF07A64),
        rgb(0x97C77F),
        rgb(0xF0BD7C),
        rgb(0x9AB0DA),
        rgb(0xDCA5C1),
        rgb(0x95D0C8),
        rgb(0xF6EFE3),
    ],
};

static BRUTALIST_SKIN: Skin = Skin {
    ground: rgb(0x000000),
    ink: rgb(0xFFFFFF),
    slots: [
        rgb(0x1A1A1A),
        rgb(0xFF2B1F),
        rgb(0x00E05A),
        rgb(0xFFE500),
        rgb(0x4D7CFF),
        rgb(0xFF3DDB),
        rgb(0x00E5E5),
        rgb(0xE6E6E6),
        rgb(0x8A8A8A),
        rgb(0xFF6A60),
        rgb(0x5CFF9E),
        rgb(0xFFF35C),
        rgb(0x8FAEFF),
        rgb(0xFF8AE8),
        rgb(0x6BFFFF),
        rgb(0xFFFFFF),
    ],
};
