//! The Data, Summary and SQL tabs.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::grid::{self, GridOptions};
use super::{panel, render_centered, render_error, render_waiting};
use crate::application::{Application, Focus, Loadable};
use crate::format;
use crate::runner::Slot;
use crate::theme;

/// The rows of the selected relation; gives the grid's position line.
pub fn render_data(
    frame: &mut Frame,
    area: Rect,
    application: &mut Application,
) -> Option<Line<'static>> {
    let Some(relation) = application.current_relation() else {
        render_centered(
            frame,
            area,
            vec![Line::styled(
                "This database has no tables or views.",
                theme::muted(),
            )],
        );
        return None;
    };
    let name = relation.name.display();
    if let Some(error) = &application.data.error {
        render_error(frame, area, error);
        return None;
    }
    let focused = application.focus == Focus::Main;
    let loading_more = application
        .data
        .loading_offset
        .is_some_and(|offset| offset > 0);
    let more_rows = !application.data.exhausted;
    let data = &mut application.data;
    let Some(grid) = data.grid.as_mut() else {
        render_waiting(
            frame,
            area,
            application,
            &format!("reading {name}"),
            Slot::Page,
        );
        return None;
    };
    let options = GridOptions {
        focused,
        sort: data.sort.as_ref(),
        more_rows,
    };
    let mut position = grid::render(frame, area, grid, &options);
    if loading_more {
        position.spans.insert(
            0,
            Span::styled(" reading more…", Style::new().fg(theme::ACCENT)),
        );
    }
    Some(position)
}

/// SUMMARIZE, on request.
pub fn render_summary(
    frame: &mut Frame,
    area: Rect,
    application: &mut Application,
) -> Option<Line<'static>> {
    let relation = application.current_relation()?;
    let name = relation.name.display();
    let estimate = relation
        .estimated_rows
        .map(|rows| format!(" (about {} rows)", format::grouped_count(rows)))
        .unwrap_or_default();
    let focused = application.focus == Focus::Main;
    match &mut application.summary {
        Loadable::Idle => {
            render_centered(frame, area, summary_invitation(name, &estimate));
            None
        }
        Loadable::Loading => {
            render_waiting(
                frame,
                area,
                application,
                &format!("summarizing {name}"),
                Slot::Summary,
            );
            None
        }
        Loadable::Failed(message) => {
            render_error(frame, area, message);
            None
        }
        Loadable::Ready(grid) => {
            let options = GridOptions {
                focused,
                sort: None,
                more_rows: false,
            };
            Some(grid::render(frame, area, grid, &options))
        }
    }
}

/// The editor over the result of its last run.
pub fn render_query(frame: &mut Frame, area: Rect, application: &mut Application) {
    let editor_lines = application.query.editor.lines().len() as u16;
    let editor_height = (editor_lines + 2).clamp(5, (area.height / 2).max(5));
    let [editor_area, results_area] =
        Layout::vertical([Constraint::Length(editor_height), Constraint::Fill(1)]).areas(area);

    render_editor(frame, editor_area, application);

    let results_focused = application.focus == Focus::Main;
    let summary = result_caption(application);
    let mut results_block = panel(results_focused)
        .title(Span::styled(" Results ", theme::title(results_focused)))
        .title(Line::styled(format!("{summary} "), theme::muted()).right_aligned());
    let inner = results_block.inner(results_area);

    match &mut application.query.result {
        Loadable::Idle => render_centered(
            frame,
            inner,
            vec![
                Line::styled(
                    "F5 runs the editor; the last result shows here.",
                    theme::muted(),
                ),
                Line::styled(
                    "The file is open read-only: a statement that writes is refused.",
                    theme::faint(),
                ),
            ],
        ),
        Loadable::Loading => render_waiting(frame, inner, application, "running", Slot::Query),
        Loadable::Failed(message) => render_error(frame, inner, message),
        Loadable::Ready(grid) if grid.columns.is_empty() => render_centered(
            frame,
            inner,
            vec![Line::styled(
                "The statement ran and returned no rows.",
                theme::muted(),
            )],
        ),
        Loadable::Ready(grid) => {
            let options = GridOptions {
                focused: results_focused,
                sort: None,
                more_rows: false,
            };
            let position = grid::render(frame, inner, grid, &options);
            results_block = results_block.title_bottom(position.right_aligned());
        }
    }
    frame.render_widget(results_block, results_area);
}

/// What the Summary tab shows before it runs: what SUMMARIZE reads, and how
/// to start it.
fn summary_invitation(name: String, estimate: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(vec![
            Span::styled(
                "SUMMARIZE ",
                Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(name, theme::bold()),
        ]),
        Line::default(),
        Line::styled(
            format!("Reads every row{estimate} for each column's minimum, maximum,"),
            theme::muted(),
        ),
        Line::styled(
            "distinct values, nulls, average, deviation and quartiles.",
            theme::muted(),
        ),
        Line::default(),
        Line::from(vec![
            Span::styled("⏎", theme::key()),
            Span::styled(" run    ", theme::muted()),
            Span::styled("esc", theme::key()),
            Span::styled(" cancels while it runs", theme::muted()),
        ]),
    ]
}

/// The SQL editor in its panel; its cursor shows while it has the focus.
fn render_editor(frame: &mut Frame, area: Rect, application: &mut Application) {
    let focused = application.focus == Focus::Editor;
    let block = panel(focused)
        .title(Span::styled(" SQL ", theme::title(focused)))
        .title(
            Line::from(vec![
                Span::styled(" F5", theme::key()),
                Span::styled(" run ", theme::muted()),
            ])
            .right_aligned(),
        );
    let editor = &mut application.query.editor;
    editor.set_block(block);
    editor.set_cursor_style(if focused {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        Style::new()
    });
    frame.render_widget(&*editor, area);
}

/// The results panel's caption: rows, time, and whether the row limit or a
/// later statement cut the result.
fn result_caption(application: &Application) -> String {
    let query = &application.query;
    let (Loadable::Ready(grid), Some(elapsed)) = (&query.result, query.elapsed) else {
        return String::new();
    };
    let mut text = format!(
        "{} rows · {}",
        format::grouped_count(grid.rows.len() as u64),
        format::duration(elapsed)
    );
    if query.truncated {
        text.push_str(&format!(
            " · stopped at {} rows",
            format::grouped_count(application.settings().row_limit as u64)
        ));
    }
    if query.result_count > 1 {
        text.push_str(&format!(" · last of {} results", query.result_count));
    }
    text
}
