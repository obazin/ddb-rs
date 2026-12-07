//! A table of results on screen: its columns and their widths, its rows, the
//! selected cell, and the window of rows and columns that fits the screen.
//!
//! The Data, Summary and SQL views each own one. Widths are measured from the
//! header and the rows, capped so one long text does not push every other
//! column off screen; the full value is one keystroke away (the row popup).

use std::ops::Range;

use crate::catalog::RelationDetails;
use crate::format;
use crate::query_output::{Cell, ResultSet};

/// No column is wider than this; a wider value is cut with `…`.
pub const MAXIMUM_COLUMN_WIDTH: usize = 40;
const MINIMUM_COLUMN_WIDTH: usize = 4;
/// The gap between two columns.
pub const COLUMN_SPACING: usize = 1;
/// Widths are measured on this many rows at most.
const MEASURED_ROWS: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct GridColumn {
    pub name: String,
    /// The DuckDB type, when the catalog says it (the Data view).
    pub data_type: Option<String>,
    pub width: usize,
    /// Numbers read right-aligned.
    pub numeric: bool,
    pub primary_key: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Grid {
    pub columns: Vec<GridColumn>,
    pub rows: Vec<Vec<Cell>>,
    pub selected_row: usize,
    pub selected_column: usize,
    /// The first column on screen.
    pub column_offset: usize,
    /// The first row on screen.
    pub row_offset: usize,
}

impl Grid {
    pub fn new(column_names: Vec<String>, rows: Vec<Vec<Cell>>) -> Grid {
        let columns = column_names
            .into_iter()
            .map(|name| GridColumn {
                width: format::width(&name).max(MINIMUM_COLUMN_WIDTH),
                name,
                data_type: None,
                numeric: false,
                primary_key: false,
            })
            .collect();
        let mut grid = Grid {
            columns,
            rows,
            ..Grid::default()
        };
        grid.measure(0);
        grid.infer_numeric_columns();
        grid
    }

    pub fn from_result_set(result_set: &ResultSet) -> Grid {
        Grid::new(result_set.columns.clone(), result_set.rows.clone())
    }

    /// Adds the rows of a further page.
    pub fn append(&mut self, rows: Vec<Vec<Cell>>) {
        let first_new = self.rows.len();
        self.rows.extend(rows);
        self.measure(first_new);
    }

    /// Takes each column's type from the catalog: numeric types read
    /// right-aligned, and the header shows the type and the primary key.
    pub fn apply_details(&mut self, details: &RelationDetails) {
        for column in &mut self.columns {
            if let Some(catalog_column) = details.column(&column.name) {
                column.data_type = Some(catalog_column.data_type.clone());
                column.numeric = format::is_numeric_type(&catalog_column.data_type);
                column.primary_key = details.is_primary_key(&column.name);
                // The type line carries `◆ ` before the type on a key column.
                let marker = if column.primary_key { 2 } else { 0 };
                let type_width = format::width(&catalog_column.data_type) + marker;
                column.width = column.width.max(type_width.min(MAXIMUM_COLUMN_WIDTH));
            }
        }
    }

    /// Makes room in a column's header for the sort arrow (` ↑`), so the
    /// sorted column keeps its whole name.
    pub fn make_room_for_sort_mark(&mut self, column_name: &str) {
        if let Some(column) = self
            .columns
            .iter_mut()
            .find(|column| column.name == column_name)
        {
            column.width = column.width.max(format::width(&column.name) + 2);
        }
    }

    /// Widens the columns to fit rows from `first_row` on.
    fn measure(&mut self, first_row: usize) {
        let last_row = self.rows.len().min(first_row.max(MEASURED_ROWS));
        for row in self.rows.get(first_row..last_row).unwrap_or_default() {
            for (column, cell) in self.columns.iter_mut().zip(row) {
                let cell_width = format::width(&format::cell_line(cell)).min(MAXIMUM_COLUMN_WIDTH);
                column.width = column.width.max(cell_width);
            }
        }
    }

    /// Without a type from the catalog, a column whose values are all numbers
    /// (or NULL) reads right-aligned.
    fn infer_numeric_columns(&mut self) {
        for (index, column) in self.columns.iter_mut().enumerate() {
            let mut values = self
                .rows
                .iter()
                .filter_map(|row| row.get(index))
                .filter(|cell| **cell != Cell::Null);
            let first = values.next();
            column.numeric = first.is_some_and(|cell| matches!(cell, Cell::Number(_)))
                && values.all(|cell| matches!(cell, Cell::Number(_)));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn selected_cells(&self) -> Option<&[Cell]> {
        self.rows.get(self.selected_row).map(Vec::as_slice)
    }

    pub fn move_row(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        self.selected_row = self.selected_row.saturating_add_signed(delta).min(last);
    }

    pub fn move_column(&mut self, delta: isize) {
        if self.columns.is_empty() {
            return;
        }
        let last = self.columns.len() - 1;
        self.selected_column = self.selected_column.saturating_add_signed(delta).min(last);
    }

    pub fn first_row(&mut self) {
        self.selected_row = 0;
    }

    pub fn last_row(&mut self) {
        self.selected_row = self.rows.len().saturating_sub(1);
    }

    pub fn first_column(&mut self) {
        self.selected_column = 0;
    }

    pub fn last_column(&mut self) {
        self.selected_column = self.columns.len().saturating_sub(1);
    }

    /// The columns that fit in `available` terminal columns, scrolled so the
    /// selected one is among them.
    pub fn visible_columns(&mut self, available: usize) -> Range<usize> {
        if self.columns.is_empty() {
            return 0..0;
        }
        self.selected_column = self.selected_column.min(self.columns.len() - 1);
        self.column_offset = self.column_offset.min(self.selected_column);
        loop {
            let end = self.fitting_end(self.column_offset, available);
            if self.selected_column < end || self.column_offset == self.selected_column {
                return self.column_offset..end.max(self.column_offset + 1);
            }
            self.column_offset += 1;
        }
    }

    /// The end of the run of columns from `start` that fits in `available`.
    fn fitting_end(&self, start: usize, available: usize) -> usize {
        let mut used = 0;
        for (index, column) in self.columns.iter().enumerate().skip(start) {
            let needed = if index == start {
                column.width
            } else {
                column.width + COLUMN_SPACING
            };
            if used + needed > available && index > start {
                return index;
            }
            used += needed;
        }
        self.columns.len()
    }

    /// The rows that fit in `height` lines, scrolled so the selected one is
    /// among them.
    pub fn visible_rows(&mut self, height: usize) -> Range<usize> {
        if self.rows.is_empty() || height == 0 {
            return 0..0;
        }
        self.selected_row = self.selected_row.min(self.rows.len() - 1);
        if self.selected_row < self.row_offset {
            self.row_offset = self.selected_row;
        } else if self.selected_row >= self.row_offset + height {
            self.row_offset = self.selected_row + 1 - height;
        }
        self.row_offset..(self.row_offset + height).min(self.rows.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Column;

    fn number(text: &str) -> Cell {
        Cell::Number(text.into())
    }

    fn grid_of_widths(widths: &[usize]) -> Grid {
        let mut grid = Grid::new(
            widths.iter().map(|width| "x".repeat(*width)).collect(),
            vec![],
        );
        for (column, width) in grid.columns.iter_mut().zip(widths) {
            column.width = *width;
        }
        grid
    }

    #[test]
    fn widths_fit_the_header_and_the_values_up_to_the_cap() {
        let long = "y".repeat(100);
        let grid = Grid::new(
            vec!["id".into(), "text".into()],
            vec![vec![number("123456"), Cell::Text(long)]],
        );
        assert_eq!(grid.columns[0].width, 6);
        assert_eq!(grid.columns[1].width, MAXIMUM_COLUMN_WIDTH);
    }

    #[test]
    fn a_column_of_numbers_reads_right_aligned_without_a_type() {
        let grid = Grid::new(
            vec!["n".into(), "t".into()],
            vec![
                vec![number("1"), Cell::Text("a".into())],
                vec![Cell::Null, Cell::Text("b".into())],
            ],
        );
        assert!(grid.columns[0].numeric);
        assert!(!grid.columns[1].numeric);
    }

    #[test]
    fn catalog_types_mark_numbers_and_primary_keys() {
        let mut grid = Grid::new(vec!["id".into(), "price".into()], vec![]);
        let details = RelationDetails {
            columns: vec![
                Column {
                    name: "id".into(),
                    data_type: "INTEGER".into(),
                    nullable: false,
                    default: None,
                    comment: None,
                },
                Column {
                    name: "price".into(),
                    data_type: "DECIMAL(10,2)".into(),
                    nullable: true,
                    default: None,
                    comment: None,
                },
            ],
            constraints: vec![crate::catalog::Constraint {
                kind: "PRIMARY KEY".into(),
                text: "PRIMARY KEY(id)".into(),
                columns: vec!["id".into()],
            }],
            indexes: vec![],
        };
        grid.apply_details(&details);
        assert!(grid.columns[0].primary_key);
        assert!(grid.columns[1].numeric);
        assert_eq!(grid.columns[1].width, "DECIMAL(10,2)".len());
    }

    #[test]
    fn the_column_window_follows_the_selection() {
        let mut grid = grid_of_widths(&[10, 10, 10, 10]);
        assert_eq!(grid.visible_columns(21), 0..2);
        grid.selected_column = 3;
        assert_eq!(grid.visible_columns(21), 2..4);
        grid.selected_column = 0;
        assert_eq!(grid.visible_columns(21), 0..2);
    }

    #[test]
    fn a_column_wider_than_the_screen_still_shows() {
        let mut grid = grid_of_widths(&[50, 10]);
        assert_eq!(grid.visible_columns(20), 0..1);
        grid.selected_column = 1;
        assert_eq!(grid.visible_columns(20), 1..2);
    }

    #[test]
    fn the_row_window_follows_the_selection() {
        let mut grid = Grid::new(
            vec!["n".into()],
            (0..10)
                .map(|index| vec![number(&index.to_string())])
                .collect(),
        );
        assert_eq!(grid.visible_rows(3), 0..3);
        grid.selected_row = 5;
        assert_eq!(grid.visible_rows(3), 3..6);
        grid.move_row(-5);
        assert_eq!(grid.visible_rows(3), 0..3);
        grid.move_row(100);
        assert_eq!(grid.selected_row, 9);
    }

    #[test]
    fn a_sorted_column_has_room_for_its_arrow() {
        let mut grid = Grid::new(vec!["stock".into()], vec![vec![number("2600")]]);
        assert_eq!(grid.columns[0].width, 5);
        grid.make_room_for_sort_mark("stock");
        assert_eq!(grid.columns[0].width, 7);
    }

    #[test]
    fn appended_rows_widen_their_columns() {
        let mut grid = Grid::new(vec!["n".into()], vec![vec![number("1")]]);
        grid.append(vec![vec![number("1234567")]]);
        assert_eq!(grid.rows.len(), 2);
        assert_eq!(grid.columns[0].width, 7);
    }
}
