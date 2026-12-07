//! The popups: the keys, and one row with every value in full.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use unicode_width::UnicodeWidthChar;

use super::panel;
use crate::application::{Application, Field, Popup};
use crate::format;
use crate::theme;

pub fn render(frame: &mut Frame, application: &Application) {
    match &application.popup {
        None => {}
        Some(Popup::Help) => render_help(frame),
        Some(Popup::Row {
            title,
            fields,
            scroll,
        }) => render_row(frame, title, fields, *scroll),
    }
}

/// A `width` × `height` area in the middle of the screen, inside its bounds.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width.saturating_sub(4));
    let height = height.min(area.height.saturating_sub(2));
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

const HELP: &[HelpSection] = &[
    (
        "Everywhere",
        &[
            ("1 2 3 4", "Data, Schema, Summary, SQL"),
            ("[ ]", "previous, next tab"),
            ("⇥ ⇧⇥", "next, previous panel"),
            ("F5", "run the SQL editor"),
            ("esc", "cancel what the view waits for"),
            ("?", "this help"),
            ("q  ^c", "quit"),
        ],
    ),
    (
        "Relations",
        &[
            ("↑↓ jk", "move; the relation loads when you stop"),
            ("/", "filter by name"),
            ("⏎ → l", "open in the main panel"),
        ],
    ),
    (
        "Grids",
        &[
            ("hjkl ←↓↑→", "move by cell"),
            ("g G  0 $", "first, last row; first, last column"),
            ("PgUp PgDn", "move by page"),
            ("⏎", "the row, every value in full"),
            ("s", "sort the column: up, down, off"),
            ("r", "read the rows again, or summarize again"),
        ],
    ),
    (
        "SQL",
        &[
            ("F5  ⌥⏎", "run; the last result shows"),
            ("esc", "leave the editor (or cancel the run)"),
            ("e", "back to the editor from the results"),
        ],
    ),
];

type HelpSection = (&'static str, &'static [(&'static str, &'static str)]);

fn section_lines(sections: &[HelpSection]) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (section, keys) in sections {
        lines.push(Line::styled(
            format!("  {section}"),
            Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
        ));
        for (key, action) in *keys {
            lines.push(Line::from(vec![
                Span::styled(format!("    {key:<11}"), theme::key()),
                Span::raw(*action),
            ]));
        }
        lines.push(Line::default());
    }
    lines
}

/// The key sections in two columns, so the help fits a small terminal.
fn render_help(frame: &mut Frame) {
    let (left, right) = HELP.split_at(2);
    let left = section_lines(left);
    let right = section_lines(right);
    let note = Line::styled(
        "  The file is open read-only, without file system access: nothing here can change it.",
        theme::faint(),
    );

    let height = left.len().max(right.len()) as u16 + 4;
    let area = centered(frame.area(), 112, height);
    frame.render_widget(Clear, area);
    let block = panel(true).title(Span::styled(" Keys ", theme::title(true)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [columns_area, note_area] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
    let [left_area, right_area] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
            .areas(columns_area.inner(Margin::new(0, 1)));
    frame.render_widget(Paragraph::new(left), left_area);
    frame.render_widget(Paragraph::new(right), right_area);
    frame.render_widget(Paragraph::new(note), note_area);
}

fn render_row(frame: &mut Frame, title: &str, fields: &[Field], scroll: u16) {
    let screen = frame.area();
    let width = (screen.width * 4 / 5).min(screen.width.saturating_sub(4));
    let inner_width = width.saturating_sub(2);

    let name_width = fields
        .iter()
        .map(|field| format::width(&field.name))
        .max()
        .unwrap_or(0)
        .min(28);
    let type_width = fields
        .iter()
        .map(|field| field.data_type.as_deref().map(format::width).unwrap_or(0))
        .max()
        .unwrap_or(0)
        .min(16);
    let indent = 2 + name_width + 2 + if type_width > 0 { type_width + 2 } else { 0 };
    let value_width = (inner_width as usize).saturating_sub(indent + 1).max(8);

    let mut lines = Vec::new();
    for field in fields {
        let value_style = if field.null {
            theme::null()
        } else {
            Style::new()
        };
        let mut value_lines = Vec::new();
        for text_line in field.value.split('\n') {
            value_lines.extend(wrap(text_line, value_width));
        }
        for (position, value_line) in value_lines.into_iter().enumerate() {
            let mut spans = Vec::new();
            if position == 0 {
                spans.push(Span::styled(
                    format!(
                        "  {:<name_width$}  ",
                        format::truncate(&field.name, name_width)
                    ),
                    theme::bold(),
                ));
                if type_width > 0 {
                    let data_type = field
                        .data_type
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase();
                    spans.push(Span::styled(
                        format!(
                            "{:<type_width$}  ",
                            format::truncate(&data_type, type_width)
                        ),
                        theme::faint(),
                    ));
                }
            } else {
                spans.push(Span::raw(" ".repeat(indent)));
            }
            spans.push(Span::styled(value_line, value_style));
            lines.push(Line::from(spans));
        }
    }
    // As tall as the row needs, up to four fifths of the screen; past that
    // it scrolls.
    let height = (lines.len() as u16 + 2).min(screen.height * 4 / 5);
    let area = centered(screen, width, height);
    frame.render_widget(Clear, area);
    let block = panel(true).title(Span::styled(format!(" {title} "), theme::title(true)));
    frame.render_widget(Paragraph::new(lines).block(block).scroll((scroll, 0)), area);
}

/// `text` cut into lines of at most `width` terminal columns.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for character in text.chars() {
        let character_width = character.width().unwrap_or(0);
        if used + character_width > width {
            lines.push(String::new());
            used = 0;
        }
        lines
            .last_mut()
            .expect("there is always a line")
            .push(character);
        used += character_width;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_cuts_at_the_width() {
        assert_eq!(wrap("abcdef", 4), ["abcd", "ef"]);
        assert_eq!(wrap("", 4), [""]);
        assert_eq!(wrap("日本語", 4), ["日本", "語"]);
    }
}
