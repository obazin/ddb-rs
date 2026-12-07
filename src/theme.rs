//! The palette and the styles built from it.
//!
//! Text keeps the terminal's own foreground and background; colour marks what
//! matters: the focused panel and the selection in duck yellow, values by
//! kind (numbers, booleans, nested values, NULL), errors in red.

use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Rgb(255, 201, 60);
pub const ACCENT_DEEP: Color = Color::Rgb(46, 40, 22);
pub const SURFACE: Color = Color::Rgb(30, 34, 46);
pub const SURFACE_RAISED: Color = Color::Rgb(40, 45, 60);
pub const BORDER: Color = Color::Rgb(67, 76, 94);
pub const MUTED: Color = Color::Rgb(123, 131, 148);
pub const FAINT: Color = Color::Rgb(84, 92, 110);
pub const SELECTION: Color = Color::Rgb(44, 50, 66);
pub const STRIPE: Color = Color::Rgb(26, 29, 38);
pub const NUMBER: Color = Color::Rgb(136, 192, 208);
pub const BOOLEAN: Color = Color::Rgb(180, 142, 173);
pub const NESTED: Color = Color::Rgb(163, 190, 140);
pub const NULL: Color = Color::Rgb(97, 110, 136);
pub const KEY: Color = Color::Rgb(235, 203, 139);
pub const ERROR: Color = Color::Rgb(232, 106, 115);
pub const SUCCESS: Color = Color::Rgb(163, 190, 140);
pub const VIEW: Color = Color::Rgb(129, 161, 193);

pub fn border(focused: bool) -> Style {
    if focused {
        Style::new().fg(ACCENT)
    } else {
        Style::new().fg(BORDER)
    }
}

pub fn title(focused: bool) -> Style {
    if focused {
        Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(MUTED).add_modifier(Modifier::BOLD)
    }
}

pub fn muted() -> Style {
    Style::new().fg(MUTED)
}

pub fn faint() -> Style {
    Style::new().fg(FAINT)
}

pub fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// A key name in the footer and the help.
pub fn key() -> Style {
    Style::new().fg(KEY).add_modifier(Modifier::BOLD)
}

pub fn error() -> Style {
    Style::new().fg(ERROR)
}

pub fn null() -> Style {
    Style::new().fg(NULL).add_modifier(Modifier::ITALIC)
}

/// A badge: dark text on a coloured background.
pub fn badge(background: Color) -> Style {
    Style::new()
        .fg(Color::Rgb(22, 24, 32))
        .bg(background)
        .add_modifier(Modifier::BOLD)
}
