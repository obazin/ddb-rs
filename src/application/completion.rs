//! What a finished query does to the state: each slot's result lands in the
//! view that asked for it, and the status line says how it went.
//!
//! [`Application::tick`] hands every completion the runner reports to
//! [`Application::apply`].

use std::time::Duration;

use super::{Application, Loadable, StatusKind};
use crate::catalog::RelationDetails;
use crate::duckdb_cli::QueryError;
use crate::format;
use crate::grid::Grid;
use crate::query_output::{QueryOutput, ResultSet};
use crate::runner::{Completion, Slot};

impl Application {
    pub(super) fn apply(&mut self, completion: Completion) {
        let Completion {
            slot,
            elapsed,
            result,
        } = completion;
        let output = match result {
            Ok(output) => output,
            Err(QueryError::Cancelled) => return,
            Err(error) => {
                self.apply_error(slot, error.to_string());
                return;
            }
        };
        match slot {
            Slot::Details => self.apply_details(&output),
            Slot::Count => self.apply_count(&output),
            Slot::Page => self.apply_page(output, elapsed),
            Slot::Summary => self.apply_summary(&output, elapsed),
            Slot::Query => self.apply_query(output, elapsed),
        }
    }

    fn apply_details(&mut self, output: &QueryOutput) {
        match RelationDetails::from_output(output) {
            Ok(details) => {
                if let Some(grid) = self.data.grid.as_mut() {
                    grid.apply_details(&details);
                }
                self.details = Loadable::Ready(details);
            }
            Err(message) => self.apply_error(Slot::Details, message),
        }
    }

    fn apply_count(&mut self, output: &QueryOutput) {
        let count = output
            .last()
            .and_then(|set| set.rows.first().and_then(|row| set.cell(row, "row_count")))
            .and_then(|cell| cell.as_unsigned());
        self.count = match count {
            Some(count) => Loadable::Ready(count),
            None => Loadable::Failed("no count".into()),
        };
    }

    /// A page of the Data view: the first replaces the grid, the next ones
    /// extend it.
    fn apply_page(&mut self, output: QueryOutput, elapsed: Duration) {
        let offset = self.data.loading_offset.take().unwrap_or(0);
        let set = output.result_sets.into_iter().last().unwrap_or_default();
        self.data.exhausted = set.rows.len() < self.settings.page_size;
        match (offset, self.data.grid.as_mut()) {
            (0, _) | (_, None) => self.data.grid = Some(self.first_page_grid(set)),
            (_, Some(grid)) => grid.append(set.rows),
        }
        let loaded = self.data.grid.as_ref().map_or(0, |grid| grid.rows.len());
        self.set_status(
            StatusKind::Information,
            format!(
                "{} rows loaded · {}",
                format::grouped_count(loaded as u64),
                format::duration(elapsed)
            ),
        );
    }

    /// The grid of a first page. An empty relation still shows its columns,
    /// named from the schema; the selected column survives a new sort.
    fn first_page_grid(&self, set: ResultSet) -> Grid {
        let mut grid = if set.columns.is_empty() {
            let names = self
                .details
                .ready()
                .map(|details| {
                    details
                        .columns
                        .iter()
                        .map(|column| column.name.clone())
                        .collect()
                })
                .unwrap_or_default();
            Grid::new(names, Vec::new())
        } else {
            Grid::new(set.columns, set.rows)
        };
        if let Some(details) = self.details.ready() {
            grid.apply_details(details);
        }
        if let Some(sort) = &self.data.sort {
            grid.make_room_for_sort_mark(&sort.column);
        }
        if let Some(previous) = self.data.grid.as_ref() {
            grid.selected_column = previous.selected_column;
        }
        grid
    }

    fn apply_summary(&mut self, output: &QueryOutput, elapsed: Duration) {
        let grid = output.last().map(Grid::from_result_set).unwrap_or_default();
        self.summary = Loadable::Ready(grid);
        self.set_status(
            StatusKind::Information,
            format!("summarized · {}", format::duration(elapsed)),
        );
    }

    fn apply_query(&mut self, output: QueryOutput, elapsed: Duration) {
        self.query.result_count = output.result_sets.len();
        self.query.truncated = output.truncated;
        self.query.elapsed = Some(elapsed);
        let grid = output.last().map(Grid::from_result_set).unwrap_or_default();
        let rows = format::grouped_count(grid.rows.len() as u64);
        self.query.result = Loadable::Ready(grid);
        let elapsed = format::duration(elapsed);
        let text = if output.result_sets.is_empty() {
            format!("ran · no result · {elapsed}")
        } else if output.truncated {
            format!("first {rows} rows · {elapsed}")
        } else {
            format!("{rows} rows · {elapsed}")
        };
        self.set_status(StatusKind::Information, text);
    }

    /// A failed query: its view shows the whole message, the status line its
    /// first line.
    fn apply_error(&mut self, slot: Slot, message: String) {
        let first_line = message.lines().next().unwrap_or_default().to_string();
        match slot {
            Slot::Details => self.details = Loadable::Failed(message),
            Slot::Count => self.count = Loadable::Failed(message),
            Slot::Page => {
                self.data.loading_offset = None;
                self.data.error = Some(message);
            }
            Slot::Summary => self.summary = Loadable::Failed(message),
            Slot::Query => self.query.result = Loadable::Failed(message),
        }
        self.set_status(StatusKind::Error, first_line);
    }
}
