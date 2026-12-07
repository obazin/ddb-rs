//! What each key does. [`Application::handle_key`] routes a key by what has
//! it — a popup, the editor, the sidebar's filter, then the focused panel —
//! and the main panel's keys by tab.

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui_textarea::CursorMove;

use super::{Application, Field, Focus, Loadable, Popup, Tab, editor};
use crate::format;
use crate::grid::Grid;
use crate::query_output::Cell;
use crate::sql::{self, Sort, SortDirection};

/// Rows left below the selection when the Data view asks for the next page.
const PAGE_LOOKAHEAD: usize = 20;
/// Rows a page key moves.
const PAGE_STEP: isize = 20;

impl Application {
    pub fn handle_key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('q')) {
            self.should_quit = true;
            return;
        }
        if self.popup.is_some() {
            self.handle_popup_key(key);
            return;
        }
        if self.focus == Focus::Editor {
            self.handle_editor_key(key);
            return;
        }
        if self.filtering {
            self.handle_filter_key(key);
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('?') => self.popup = Some(Popup::Help),
            KeyCode::Tab => self.cycle_focus(true),
            KeyCode::BackTab => self.cycle_focus(false),
            KeyCode::Char(digit @ '1'..='4') => {
                let position = digit as usize - '1' as usize;
                self.set_tab(Tab::ALL[position]);
            }
            KeyCode::Char(']') => {
                self.set_tab(Tab::ALL[(self.tab.position() + 1) % Tab::ALL.len()])
            }
            KeyCode::Char('[') => {
                self.set_tab(Tab::ALL[(self.tab.position() + Tab::ALL.len() - 1) % Tab::ALL.len()]);
            }
            KeyCode::F(5) => self.run_query_from_anywhere(),
            KeyCode::Esc => {
                if !self.cancel_visible() && self.focus == Focus::Sidebar && !self.filter.is_empty()
                {
                    self.set_filter(String::new());
                }
            }
            _ => match self.focus {
                Focus::Sidebar => self.handle_sidebar_key(key),
                Focus::Main => self.handle_main_key(key),
                Focus::Editor => {}
            },
        }
    }

    fn run_query_from_anywhere(&mut self) {
        if self.tab != Tab::Query {
            self.set_tab(Tab::Query);
        }
        self.run_query();
    }

    fn cycle_focus(&mut self, forward: bool) {
        let order: &[Focus] = if self.tab == Tab::Query {
            &[Focus::Sidebar, Focus::Editor, Focus::Main]
        } else {
            &[Focus::Sidebar, Focus::Main]
        };
        let position = order
            .iter()
            .position(|focus| *focus == self.focus)
            .unwrap_or(0);
        let next = if forward {
            (position + 1) % order.len()
        } else {
            (position + order.len() - 1) % order.len()
        };
        self.focus = order[next];
    }

    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
        if tab == Tab::Query {
            let empty = self
                .query
                .editor
                .lines()
                .iter()
                .all(|line| line.trim().is_empty());
            if empty && let Some(name) = self.current_name() {
                let mut sample = editor(sql::sample_statement(&name).lines());
                sample.move_cursor(CursorMove::Bottom);
                sample.move_cursor(CursorMove::End);
                self.query.editor = sample;
            }
            if self.focus == Focus::Main && !matches!(self.query.result, Loadable::Ready(_)) {
                self.focus = Focus::Editor;
            }
        } else if self.focus == Focus::Editor {
            self.focus = Focus::Main;
        }
    }

    fn handle_popup_key(&mut self, key: KeyEvent) {
        if matches!(
            key.code,
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter | KeyCode::Char('?')
        ) {
            self.popup = None;
            return;
        }
        if let Some(Popup::Row { scroll, .. }) = &mut self.popup {
            *scroll = match key.code {
                KeyCode::Char('j') | KeyCode::Down => scroll.saturating_add(1),
                KeyCode::Char('k') | KeyCode::Up => scroll.saturating_sub(1),
                KeyCode::PageDown => scroll.saturating_add(10),
                KeyCode::PageUp => scroll.saturating_sub(10),
                KeyCode::Char('g') | KeyCode::Home => 0,
                _ => *scroll,
            };
        }
    }

    fn handle_editor_key(&mut self, key: KeyEvent) {
        let alternate = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::F(5) => self.run_query(),
            KeyCode::Enter if alternate || key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.run_query()
            }
            KeyCode::Esc => {
                if !self.cancel_visible() {
                    self.focus = Focus::Main;
                }
            }
            KeyCode::Tab => self.cycle_focus(true),
            KeyCode::BackTab => self.cycle_focus(false),
            _ => {
                self.query.editor.input(key);
            }
        }
    }

    fn handle_filter_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.filtering = false;
                self.set_filter(String::new());
            }
            KeyCode::Enter => self.filtering = false,
            KeyCode::Backspace => {
                let mut filter = self.filter.clone();
                filter.pop();
                self.set_filter(filter);
            }
            KeyCode::Down => self.move_sidebar(1),
            KeyCode::Up => self.move_sidebar(-1),
            KeyCode::Char(character) => {
                let mut filter = self.filter.clone();
                filter.push(character);
                self.set_filter(filter);
            }
            _ => {}
        }
    }

    /// Changes the sidebar's filter, keeping the selected relation when it
    /// still shows.
    pub fn set_filter(&mut self, filter: String) {
        let selected = self.selected_relation_index();
        self.filter = filter;
        let needle = self.filter.to_lowercase();
        self.visible = self
            .catalog
            .relations
            .iter()
            .enumerate()
            .filter(|(_, relation)| {
                needle.is_empty() || relation.name.display().to_lowercase().contains(&needle)
            })
            .map(|(index, _)| index)
            .collect();
        self.sidebar_selected = selected
            .and_then(|selected| self.visible.iter().position(|index| *index == selected))
            .unwrap_or(0);
        self.selection_moved = Some(Instant::now());
    }

    fn move_sidebar(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let last = self.visible.len() - 1;
        self.sidebar_selected = self.sidebar_selected.saturating_add_signed(delta).min(last);
        self.selection_moved = Some(Instant::now());
    }

    fn handle_sidebar_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.move_sidebar(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_sidebar(-1),
            KeyCode::PageDown => self.move_sidebar(PAGE_STEP),
            KeyCode::PageUp => self.move_sidebar(-PAGE_STEP),
            KeyCode::Char('g') | KeyCode::Home => self.move_sidebar(isize::MIN / 2),
            KeyCode::Char('G') | KeyCode::End => self.move_sidebar(isize::MAX / 2),
            KeyCode::Char('/') => self.filtering = true,
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                self.selection_moved = None;
                self.load_selected();
                self.focus = if self.tab == Tab::Query {
                    Focus::Editor
                } else {
                    Focus::Main
                };
            }
            _ => {}
        }
    }

    fn handle_main_key(&mut self, key: KeyEvent) {
        match self.tab {
            Tab::Data => self.handle_data_key(key),
            Tab::Schema => self.handle_schema_key(key),
            Tab::Summary => self.handle_summary_key(key),
            Tab::Query => self.handle_results_key(key),
        }
    }

    fn handle_data_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('s') => self.cycle_sort(),
            KeyCode::Char('r') => self.reload_page(),
            KeyCode::Enter => self.open_row(Tab::Data),
            _ => {
                if let Some(grid) = self.data.grid.as_mut() {
                    navigate(grid, key);
                }
            }
        }
        self.load_more_if_near_end();
    }

    fn load_more_if_near_end(&mut self) {
        let Some(grid) = self.data.grid.as_ref() else {
            return;
        };
        let near_end = grid.selected_row + PAGE_LOOKAHEAD >= grid.rows.len();
        if near_end
            && !self.data.exhausted
            && self.data.loading_offset.is_none()
            && !grid.rows.is_empty()
        {
            let offset = grid.rows.len();
            self.request_page(offset);
        }
    }

    /// No order, then ascending, then descending, on the selected column.
    fn cycle_sort(&mut self) {
        let Some(column) = self
            .data
            .grid
            .as_ref()
            .and_then(|grid| grid.columns.get(grid.selected_column))
            .map(|column| column.name.clone())
        else {
            return;
        };
        self.data.sort = match self.data.sort.take() {
            Some(Sort {
                column: sorted,
                direction: SortDirection::Ascending,
            }) if sorted == column => Some(Sort {
                column,
                direction: SortDirection::Descending,
            }),
            Some(Sort {
                column: sorted,
                direction: SortDirection::Descending,
            }) if sorted == column => None,
            _ => Some(Sort {
                column,
                direction: SortDirection::Ascending,
            }),
        };
        if let Some(grid) = self.data.grid.as_mut() {
            grid.first_row();
        }
        self.reload_page();
    }

    fn handle_schema_key(&mut self, key: KeyEvent) {
        let count = self
            .details
            .ready()
            .map_or(0, |details| details.columns.len());
        if count == 0 {
            return;
        }
        let last = count - 1;
        self.schema_selected = match key.code {
            KeyCode::Char('j') | KeyCode::Down => (self.schema_selected + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => self.schema_selected.saturating_sub(1),
            KeyCode::PageDown => (self.schema_selected + PAGE_STEP as usize).min(last),
            KeyCode::PageUp => self.schema_selected.saturating_sub(PAGE_STEP as usize),
            KeyCode::Char('g') | KeyCode::Home => 0,
            KeyCode::Char('G') | KeyCode::End => last,
            _ => self.schema_selected,
        };
    }

    fn handle_summary_key(&mut self, key: KeyEvent) {
        let ready = matches!(self.summary, Loadable::Ready(_));
        match key.code {
            _ if self.summary.is_loading() => {}
            KeyCode::Enter if ready => self.open_row(Tab::Summary),
            KeyCode::Enter | KeyCode::Char('r') => self.run_summary(),
            _ => {
                if let Some(grid) = self.summary.ready_mut() {
                    navigate(grid, key);
                }
            }
        }
    }

    fn handle_results_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('e') | KeyCode::Char('i') => self.focus = Focus::Editor,
            KeyCode::Enter => self.open_row(Tab::Query),
            _ => {
                if let Some(grid) = self.query.result.ready_mut() {
                    navigate(grid, key);
                }
            }
        }
    }

    /// Opens the selected row of a tab's grid in the row popup.
    fn open_row(&mut self, tab: Tab) {
        let grid = match tab {
            Tab::Data => self.data.grid.as_ref(),
            Tab::Summary => self.summary.ready(),
            Tab::Query => self.query.result.ready(),
            Tab::Schema => None,
        };
        let Some(grid) = grid else { return };
        let Some(cells) = grid.selected_cells() else {
            return;
        };
        let fields = grid
            .columns
            .iter()
            .zip(cells)
            .map(|(column, cell)| Field {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                value: format::cell_full(cell),
                null: *cell == Cell::Null,
            })
            .collect();
        let source = match tab {
            Tab::Query => "query result".to_string(),
            _ => self
                .current_relation()
                .map(|relation| relation.name.display())
                .unwrap_or_default(),
        };
        self.popup = Some(Popup::Row {
            title: format!(
                "Row {} · {source}",
                format::grouped_count(grid.selected_row as u64 + 1)
            ),
            fields,
            scroll: 0,
        });
    }
}

/// The keys that move through a grid.
fn navigate(grid: &mut Grid, key: KeyEvent) {
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => grid.move_row(1),
        KeyCode::Char('k') | KeyCode::Up => grid.move_row(-1),
        KeyCode::Char('h') | KeyCode::Left => grid.move_column(-1),
        KeyCode::Char('l') | KeyCode::Right => grid.move_column(1),
        KeyCode::PageDown => grid.move_row(PAGE_STEP),
        KeyCode::PageUp => grid.move_row(-PAGE_STEP),
        KeyCode::Char('g') | KeyCode::Home => grid.first_row(),
        KeyCode::Char('G') | KeyCode::End => grid.last_row(),
        KeyCode::Char('0') => grid.first_column(),
        KeyCode::Char('$') => grid.last_column(),
        _ => {}
    }
}
