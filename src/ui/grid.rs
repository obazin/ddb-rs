//! Draws a [`Grid`]: a two-line header (name, then type) over striped rows,
//! values coloured by kind, the selected row and cell lit, a scrollbar, and a
//! line saying where the window is.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Cell as TableCell, Row, Scrollbar, ScrollbarOrientation, ScrollbarState, Table,
};

use super::render_centered;
use crate::format;
use crate::grid::{COLUMN_SPACING, Grid, GridColumn};
use crate::query_output::Cell;
use crate::sql::{Sort, SortDirection};
use crate::theme;

pub struct GridOptions<'a> {
    pub focused: bool,
    pub sort: Option<&'a Sort>,
    /// More rows can be read past the last one (the Data view's pages).
    pub more_rows: bool,
}

/// Draws `grid` in `area`, and gives the line saying which rows and columns
/// show, for the panel's bottom border.
pub fn render(
    frame: &mut Frame,
    area: Rect,
    grid: &mut Grid,
    options: &GridOptions,
) -> Line<'static> {
    if grid.columns.is_empty() {
        render_centered(
            frame,
            area,
            vec![Line::styled("no columns", theme::muted())],
        );
        return Line::default();
    }
    let [table_area, scrollbar_area] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    let typed = grid.columns.iter().any(|column| column.data_type.is_some());
    let header_height: u16 = if typed { 2 } else { 1 };
    let body_height = table_area.height.saturating_sub(header_height + 1) as usize;

    let columns = grid.visible_columns(table_area.width as usize);
    let rows = grid.visible_rows(body_height);

    let widths: Vec<Constraint> = grid.columns[columns.clone()]
        .iter()
        .map(|column| Constraint::Length(column.width as u16))
        .collect();

    let header_cells: Vec<TableCell> = columns
        .clone()
        .map(|index| {
            header_cell(
                &grid.columns[index],
                index == grid.selected_column,
                typed,
                options,
            )
        })
        .collect();
    let header = Row::new(header_cells)
        .height(header_height)
        .bottom_margin(1)
        .style(Style::new().bg(theme::SURFACE_RAISED));

    let body: Vec<Row> = rows
        .clone()
        .map(|row_index| body_row(grid, row_index, columns.clone(), options.focused))
        .collect();

    let table = Table::new(body, widths)
        .header(header)
        .column_spacing(COLUMN_SPACING as u16);
    frame.render_widget(table, table_area);

    if grid.is_empty() {
        let message_area = Rect {
            y: table_area.y + header_height + 1,
            height: table_area.height.saturating_sub(header_height + 1),
            ..table_area
        };
        render_centered(
            frame,
            message_area,
            vec![Line::styled("no rows", theme::muted())],
        );
    }

    if grid.rows.len() > body_height {
        let scrollbar_area = Rect {
            y: scrollbar_area.y + header_height + 1,
            height: scrollbar_area.height.saturating_sub(header_height + 1),
            ..scrollbar_area
        };
        render_scrollbar(frame, scrollbar_area, grid, body_height, options.focused);
    }

    position_line(
        grid,
        rows.start,
        rows.end,
        columns.start,
        columns.end,
        options.more_rows,
    )
}

/// One body row: its cells over the visible `columns`, striped, the selected
/// row lit, and its selected cell too while the grid has the focus.
fn body_row(
    grid: &Grid,
    row_index: usize,
    columns: std::ops::Range<usize>,
    focused: bool,
) -> Row<'static> {
    let selected_row = row_index == grid.selected_row;
    let cells: Vec<TableCell> = columns
        .map(|column_index| {
            let cell = grid.rows[row_index]
                .get(column_index)
                .unwrap_or(&Cell::Null);
            let selected = selected_row && column_index == grid.selected_column && focused;
            body_cell(cell, &grid.columns[column_index], selected)
        })
        .collect();
    let style = if selected_row {
        Style::new().bg(theme::SELECTION)
    } else if row_index % 2 == 1 {
        Style::new().bg(theme::STRIPE)
    } else {
        Style::new()
    };
    Row::new(cells).style(style)
}

/// The scrollbar beside the body, its thumb at the window's first row.
fn render_scrollbar(frame: &mut Frame, area: Rect, grid: &Grid, body_height: usize, focused: bool) {
    let mut state =
        ScrollbarState::new(grid.rows.len().saturating_sub(body_height)).position(grid.row_offset);
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(Some("│"))
        .track_style(theme::faint())
        .thumb_symbol("┃")
        .thumb_style(Style::new().fg(if focused { theme::ACCENT } else { theme::MUTED }));
    frame.render_stateful_widget(scrollbar, area, &mut state);
}

fn header_cell(
    column: &GridColumn,
    selected: bool,
    typed: bool,
    options: &GridOptions,
) -> TableCell<'static> {
    let sort_mark = match options.sort {
        Some(sort) if sort.column == column.name => match sort.direction {
            SortDirection::Ascending => " ↑",
            SortDirection::Descending => " ↓",
        },
        _ => "",
    };
    let name_style = if selected && options.focused {
        Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)
    } else {
        theme::bold()
    };
    let room = column.width.saturating_sub(format::width(sort_mark));
    let mut name_line = Line::from(vec![
        Span::styled(format::truncate(&column.name, room), name_style),
        Span::styled(
            sort_mark,
            Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
        ),
    ]);
    if column.numeric {
        name_line = name_line.right_aligned();
    }
    let mut lines = vec![name_line];
    if typed {
        let data_type = column.data_type.clone().unwrap_or_default();
        let key = if column.primary_key { "◆ " } else { "" };
        let mut type_line = Line::from(vec![
            Span::styled(key, Style::new().fg(theme::ACCENT)),
            Span::styled(
                format::truncate(
                    &data_type.to_lowercase(),
                    column.width.saturating_sub(format::width(key)),
                ),
                theme::faint(),
            ),
        ]);
        if column.numeric {
            type_line = type_line.right_aligned();
        }
        lines.push(type_line);
    }
    TableCell::from(lines)
}

fn body_cell(cell: &Cell, column: &GridColumn, selected: bool) -> TableCell<'static> {
    let text = format::truncate(&format::cell_line(cell), column.width);
    let style = match cell {
        Cell::Null => theme::null(),
        Cell::Number(_) => Style::new().fg(theme::NUMBER),
        Cell::Text(_) if column.numeric => Style::new().fg(theme::NUMBER),
        Cell::Boolean(_) => Style::new().fg(theme::BOOLEAN),
        Cell::Nested(_) => Style::new().fg(theme::NESTED),
        Cell::Text(_) => Style::new(),
    };
    let mut line = Line::from(text);
    if column.numeric || matches!(cell, Cell::Number(_)) {
        line = line.right_aligned();
    }
    let mut table_cell = TableCell::from(line).style(style);
    if selected {
        table_cell = table_cell.style(style.bg(theme::ACCENT_DEEP).add_modifier(Modifier::BOLD));
    }
    table_cell
}

/// `rows 1–42 of 1,234+ · columns 3–9 of 12`.
fn position_line(
    grid: &Grid,
    first_row: usize,
    end_row: usize,
    first_column: usize,
    end_column: usize,
    more_rows: bool,
) -> Line<'static> {
    let total_rows = format!(
        "{}{}",
        format::grouped_count(grid.rows.len() as u64),
        if more_rows { "+" } else { "" }
    );
    let rows = if grid.rows.is_empty() {
        "no rows".to_string()
    } else {
        format!(
            "row {} · {}–{} of {total_rows}",
            format::grouped_count(grid.selected_row as u64 + 1),
            format::grouped_count(first_row as u64 + 1),
            format::grouped_count(end_row as u64),
        )
    };
    let mut spans = vec![Span::styled(format!(" {rows}"), theme::muted())];
    if end_column - first_column < grid.columns.len() {
        let left = if first_column > 0 { "◀ " } else { "" };
        let right = if end_column < grid.columns.len() {
            " ▶"
        } else {
            ""
        };
        spans.push(Span::styled("  ·  ", theme::faint()));
        spans.push(Span::styled(
            format!(
                "{left}columns {}–{end_column} of {}{right}",
                first_column + 1,
                grid.columns.len()
            ),
            theme::muted(),
        ));
    }
    spans.push(Span::raw(" "));
    Line::from(spans)
}
