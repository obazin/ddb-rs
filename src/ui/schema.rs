//! The Schema tab: the relation's columns, its constraints and indexes, and
//! the `CREATE` statement DuckDB keeps for it.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, TableState, Wrap};

use super::{render_error, render_waiting};
use crate::application::{Application, Focus, Loadable};
use crate::format;
use crate::runner::Slot;
use crate::theme;

pub fn render(frame: &mut Frame, area: Rect, application: &Application) {
    let Some(relation) = application.current_relation() else {
        return;
    };
    let details = match &application.details {
        Loadable::Ready(details) => details,
        Loadable::Failed(message) => {
            render_error(frame, area, message);
            return;
        }
        _ => {
            render_waiting(
                frame,
                area,
                application,
                "reading the schema",
                Slot::Details,
            );
            return;
        }
    };

    let mut notes: Vec<Line> = Vec::new();
    if let Some(comment) = &relation.comment {
        notes.push(Line::styled(
            format!("“{comment}”"),
            theme::muted().add_modifier(Modifier::ITALIC),
        ));
    }
    for constraint in &details.constraints {
        notes.push(Line::from(vec![
            Span::styled(
                format!("{:<12}", constraint.kind.to_lowercase()),
                Style::new().fg(theme::ACCENT),
            ),
            Span::raw(constraint.text.clone()),
        ]));
    }
    for index in &details.indexes {
        let kind = if index.unique {
            "unique index"
        } else {
            "index"
        };
        notes.push(Line::from(vec![
            Span::styled(format!("{kind:<12}"), Style::new().fg(theme::VIEW)),
            Span::styled(index.name.clone(), theme::bold()),
            Span::styled(
                index
                    .definition
                    .as_deref()
                    .map(|definition| format!("  {definition}"))
                    .unwrap_or_default(),
                theme::muted(),
            ),
        ]));
    }

    let definition = relation.definition.clone().unwrap_or_default();
    let definition_lines = highlight_sql(&definition);
    let definition_height = (definition_lines.len() as u16 + 2)
        .min(area.height / 3)
        .max(3);
    let notes_height = if notes.is_empty() {
        0
    } else {
        notes.len() as u16 + 1
    };
    let [columns_area, notes_area, definition_area] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(notes_height.min(area.height / 4)),
        Constraint::Length(definition_height),
    ])
    .areas(area);

    let name_width = details
        .columns
        .iter()
        .map(|column| format::width(&column.name))
        .max()
        .unwrap_or(4)
        .clamp(6, 32) as u16;
    let type_width = details
        .columns
        .iter()
        .map(|column| format::width(&column.data_type))
        .max()
        .unwrap_or(4)
        .clamp(4, 28) as u16;
    let header = Row::new(
        ["", "#", "column", "type", "null", "default", "comment"].map(|title| {
            Cell::from(Span::styled(
                title,
                theme::muted().add_modifier(Modifier::BOLD),
            ))
        }),
    )
    .style(Style::new().bg(theme::SURFACE_RAISED))
    .bottom_margin(1);
    let rows = details
        .columns
        .iter()
        .enumerate()
        .map(|(position, column)| {
            let key = if details.is_primary_key(&column.name) {
                "◆"
            } else {
                ""
            };
            let type_style = if format::is_numeric_type(&column.data_type) {
                Style::new().fg(theme::NUMBER)
            } else {
                Style::new().fg(theme::NESTED)
            };
            Row::new(vec![
                Cell::from(Span::styled(key, Style::new().fg(theme::ACCENT))),
                Cell::from(
                    Line::styled((position + 1).to_string(), theme::faint()).right_aligned(),
                ),
                Cell::from(Span::styled(column.name.clone(), theme::bold())),
                Cell::from(Span::styled(column.data_type.to_lowercase(), type_style)),
                Cell::from(if column.nullable {
                    Span::styled("yes", theme::faint())
                } else {
                    Span::styled("not null", Style::new().fg(theme::KEY))
                }),
                Cell::from(Span::styled(
                    column.default.clone().unwrap_or_default(),
                    theme::muted(),
                )),
                Cell::from(Span::styled(
                    column.comment.clone().unwrap_or_default(),
                    theme::muted().add_modifier(Modifier::ITALIC),
                )),
            ])
        });
    let table = Table::new(
        rows,
        [
            Constraint::Length(1),
            Constraint::Length(4),
            Constraint::Length(name_width),
            Constraint::Length(type_width),
            Constraint::Length(8),
            Constraint::Length(16),
            Constraint::Fill(1),
        ],
    )
    .header(header)
    .column_spacing(2)
    .row_highlight_style(if application.focus == Focus::Main {
        Style::new().bg(theme::SELECTION)
    } else {
        Style::new()
    });
    let mut state = TableState::default().with_selected(Some(application.schema_selected));
    frame.render_stateful_widget(table, columns_area, &mut state);

    if !notes.is_empty() {
        let block = ratatui::widgets::Block::new()
            .borders(ratatui::widgets::Borders::TOP)
            .border_style(theme::faint());
        frame.render_widget(Paragraph::new(notes).block(block), notes_area);
    }

    let block = ratatui::widgets::Block::new()
        .borders(ratatui::widgets::Borders::TOP)
        .border_style(theme::faint())
        .title(Span::styled(" definition ", theme::muted()));
    frame.render_widget(
        Paragraph::new(definition_lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        definition_area,
    );
}

const KEYWORDS: &[&str] = &[
    "CREATE",
    "TABLE",
    "VIEW",
    "AS",
    "SELECT",
    "FROM",
    "WHERE",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "OUTER",
    "ON",
    "GROUP",
    "BY",
    "ORDER",
    "HAVING",
    "LIMIT",
    "UNION",
    "ALL",
    "DISTINCT",
    "PRIMARY",
    "KEY",
    "FOREIGN",
    "REFERENCES",
    "UNIQUE",
    "NOT",
    "NULL",
    "DEFAULT",
    "CHECK",
    "AND",
    "OR",
    "IN",
    "IS",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "WITH",
    "INDEX",
    "CAST",
    "OVER",
    "PARTITION",
    "USING",
    "DESC",
    "ASC",
    "GENERATED",
    "ALWAYS",
    "VIRTUAL",
    "STORED",
    "COLLATE",
    "TEMPORARY",
    "OR",
    "REPLACE",
    "IF",
    "EXISTS",
];

/// A light SQL highlighter: keywords, string literals and numbers.
fn highlight_sql(sql: &str) -> Vec<Line<'static>> {
    sql.lines().map(highlight_line).collect()
}

fn highlight_line(line: &str) -> Line<'static> {
    let mut spans = Vec::new();
    let mut characters = line.char_indices().peekable();
    while let Some((start, character)) = characters.next() {
        if character == '\'' {
            let mut end = line.len();
            for (position, next) in characters.by_ref() {
                if next == '\'' {
                    end = position + 1;
                    break;
                }
            }
            spans.push(Span::styled(
                line[start..end].to_string(),
                Style::new().fg(theme::NESTED),
            ));
        } else if character.is_alphanumeric() || character == '_' {
            let mut end = start + character.len_utf8();
            while let Some((position, next)) = characters.peek().copied() {
                if next.is_alphanumeric() || next == '_' {
                    end = position + next.len_utf8();
                    characters.next();
                } else {
                    break;
                }
            }
            let word = &line[start..end];
            let style = if KEYWORDS.contains(&word.to_uppercase().as_str()) {
                Style::new().fg(theme::ACCENT)
            } else if word.chars().all(|digit| digit.is_ascii_digit()) {
                Style::new().fg(theme::NUMBER)
            } else {
                Style::new()
            };
            spans.push(Span::styled(word.to_string(), style));
        } else {
            spans.push(Span::raw(character.to_string()));
        }
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_strings_and_names_split_apart() {
        let line = highlight_line("CREATE TABLE t(name VARCHAR DEFAULT('x y'));");
        let words: Vec<String> = line
            .spans
            .iter()
            .map(|span| span.content.to_string())
            .collect();
        assert_eq!(
            words.concat(),
            "CREATE TABLE t(name VARCHAR DEFAULT('x y'));"
        );
        assert!(words.contains(&"'x y'".to_string()));
        let create = &line.spans[0];
        assert_eq!(create.style.fg, Some(theme::ACCENT));
    }
}
