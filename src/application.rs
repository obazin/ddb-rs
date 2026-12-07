//! The explorer's state and what each key does to it. Rendering lives in
//! [`crate::ui`]; this module never draws.
//!
//! The screen is a sidebar of relations and a main panel with four tabs:
//! Data (the rows, a page at a time), Schema (columns, constraints, indexes,
//! the `CREATE` statement), Summary (`SUMMARIZE`, on request: it reads every
//! row) and SQL (an editor and its results). Moving through the sidebar loads
//! the relation under the cursor once it rests there, so holding a key down
//! does not start a query per step.

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui_textarea::TextArea;

use crate::catalog::{
    Catalog, Relation, RelationDetails, RelationName, Startup, details_statement,
};
use crate::duckdb_cli::{DuckdbCli, QueryError};
use crate::format;
use crate::grid::Grid;
use crate::runner::{Completion, Runner, Slot};
use crate::sql::{self, Sort, SortDirection};
use crate::theme;

/// How long the sidebar selection rests before its relation loads.
const SELECTION_REST: Duration = Duration::from_millis(120);
/// Rows left below the selection when the Data view asks for the next page.
const PAGE_LOOKAHEAD: usize = 20;
/// Rows a page key moves.
const PAGE_STEP: isize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Main,
    /// The SQL view's editor.
    Editor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Data,
    Schema,
    Summary,
    Query,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Data, Tab::Schema, Tab::Summary, Tab::Query];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Data => "Data",
            Tab::Schema => "Schema",
            Tab::Summary => "Summary",
            Tab::Query => "SQL",
        }
    }

    fn position(self) -> usize {
        Tab::ALL.iter().position(|tab| *tab == self).unwrap_or(0)
    }
}

/// Something read in the background.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Loadable<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Loadable<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Loadable::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn ready_mut(&mut self) -> Option<&mut T> {
        match self {
            Loadable::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Loadable::Loading)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Rows the SQL view keeps of one result.
    pub row_limit: usize,
    /// Rows the Data view reads at a time.
    pub page_size: usize,
}

/// The Data view: the selected relation's rows, read a page at a time.
#[derive(Debug, Default)]
pub struct DataView {
    pub grid: Option<Grid>,
    pub sort: Option<Sort>,
    /// The last page was short: there are no more rows.
    pub exhausted: bool,
    /// The offset of the page being read.
    pub loading_offset: Option<usize>,
    pub error: Option<String>,
}

/// The SQL view: the editor and the result of its last run.
pub struct QueryView {
    pub editor: TextArea<'static>,
    pub result: Loadable<Grid>,
    /// The result holds only the first rows: the row limit stopped the run.
    pub truncated: bool,
    /// How many statements returned rows; the view shows the last result.
    pub result_count: usize,
    pub elapsed: Option<Duration>,
}

/// One row of the row popup.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub data_type: Option<String>,
    pub value: String,
    pub null: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Popup {
    Help,
    /// One row, every column in full.
    Row {
        title: String,
        fields: Vec<Field>,
        scroll: u16,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Information,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub text: String,
    pub kind: StatusKind,
}

pub struct Application {
    pub version: String,
    pub database_name: String,
    pub file_size: Option<u64>,
    pub catalog: Catalog,
    /// The sidebar's filter, and whether keys are typing into it.
    pub filter: String,
    pub filtering: bool,
    /// The relations the filter lets through, as indexes into the catalog.
    pub visible: Vec<usize>,
    /// The selected entry, as an index into `visible`.
    pub sidebar_selected: usize,
    /// The relation the views show, as an index into the catalog.
    pub current: Option<usize>,
    selection_moved: Option<Instant>,
    pub focus: Focus,
    pub tab: Tab,
    pub details: Loadable<RelationDetails>,
    pub count: Loadable<u64>,
    pub data: DataView,
    pub summary: Loadable<Grid>,
    /// The selected column in the Schema view.
    pub schema_selected: usize,
    pub query: QueryView,
    pub status: Option<Status>,
    pub popup: Option<Popup>,
    pub should_quit: bool,
    /// Counts ticks, for the spinner.
    pub tick_count: usize,
    runner: Runner,
    settings: Settings,
}

impl Application {
    pub fn new(cli: DuckdbCli, startup: Startup, settings: Settings) -> Application {
        let file_size = std::fs::metadata(cli.database())
            .ok()
            .map(|metadata| metadata.len());
        let mut editor = TextArea::default();
        editor.set_cursor_line_style(Style::new());
        editor.set_line_number_style(theme::faint());
        editor.set_placeholder_text("Write a query, then press F5 to run it");
        editor.set_placeholder_style(theme::faint().add_modifier(Modifier::ITALIC));
        let mut application = Application {
            version: startup.version,
            database_name: startup.database_name,
            file_size,
            visible: (0..startup.catalog.relations.len()).collect(),
            catalog: startup.catalog,
            filter: String::new(),
            filtering: false,
            sidebar_selected: 0,
            current: None,
            selection_moved: None,
            focus: Focus::Sidebar,
            tab: Tab::Data,
            details: Loadable::Idle,
            count: Loadable::Idle,
            data: DataView::default(),
            summary: Loadable::Idle,
            schema_selected: 0,
            query: QueryView {
                editor,
                result: Loadable::Idle,
                truncated: false,
                result_count: 0,
                elapsed: None,
            },
            status: None,
            popup: None,
            should_quit: false,
            tick_count: 0,
            runner: Runner::new(cli),
            settings,
        };
        application.load_selected();
        application
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn cli(&self) -> &DuckdbCli {
        self.runner.cli()
    }

    /// The relation the views show.
    pub fn current_relation(&self) -> Option<&Relation> {
        self.current
            .and_then(|index| self.catalog.relations.get(index))
    }

    /// The relation under the sidebar's cursor.
    pub fn selected_relation_index(&self) -> Option<usize> {
        self.visible.get(self.sidebar_selected).copied()
    }

    pub fn is_running(&self, slot: Slot) -> bool {
        self.runner.is_running(slot)
    }

    pub fn running_for(&self, slot: Slot) -> Option<Duration> {
        self.runner.running_for(slot)
    }

    pub fn any_running(&self) -> bool {
        self.runner.any_running()
    }

    /// Advances time: applies finished queries and loads a rested selection.
    pub fn tick(&mut self) {
        self.tick_count = self.tick_count.wrapping_add(1);
        for completion in self.runner.poll() {
            self.apply(completion);
        }
        if let Some(moved) = self.selection_moved
            && moved.elapsed() >= SELECTION_REST
        {
            self.selection_moved = None;
            self.load_selected();
        }
    }

    /// Stops every query, before quitting.
    pub fn shutdown(&mut self) {
        self.runner.cancel_all();
    }

    // ── Loading ─────────────────────────────────────────────────────────

    fn load_selected(&mut self) {
        let Some(index) = self.selected_relation_index() else {
            return;
        };
        if self.current == Some(index) {
            return;
        }
        self.current = Some(index);
        let name = self.catalog.relations[index].name.clone();
        self.details = Loadable::Loading;
        self.count = Loadable::Loading;
        self.summary = Loadable::Idle;
        self.runner.cancel(Slot::Summary);
        self.schema_selected = 0;
        self.data = DataView::default();
        self.runner
            .submit(Slot::Details, details_statement(&name), usize::MAX);
        self.runner
            .submit(Slot::Count, sql::count_statement(&name), usize::MAX);
        self.request_page(0);
    }

    fn current_name(&self) -> Option<RelationName> {
        self.current_relation()
            .map(|relation| relation.name.clone())
    }

    fn request_page(&mut self, offset: usize) {
        let Some(name) = self.current_name() else {
            return;
        };
        if offset > 0 && self.runner.is_running(Slot::Page) {
            return;
        }
        self.data.loading_offset = Some(offset);
        self.data.error = None;
        let statement = sql::page_statement(
            &name,
            self.data.sort.as_ref(),
            self.settings.page_size,
            offset,
        );
        self.runner.submit(Slot::Page, statement, usize::MAX);
    }

    fn reload_page(&mut self) {
        self.data.exhausted = false;
        self.request_page(0);
    }

    fn run_summary(&mut self) {
        let Some(name) = self.current_name() else {
            return;
        };
        self.summary = Loadable::Loading;
        self.runner
            .submit(Slot::Summary, sql::summarize_statement(&name), usize::MAX);
    }

    fn run_query(&mut self) {
        let statement = self.query.editor.lines().join("\n");
        if statement.trim().is_empty() {
            self.set_status(StatusKind::Error, "nothing to run: the editor is empty");
            return;
        }
        self.query.result = Loadable::Loading;
        self.query.truncated = false;
        self.runner
            .submit(Slot::Query, statement, self.settings.row_limit);
    }

    /// Cancels what the visible view is waiting for.
    fn cancel_visible(&mut self) -> bool {
        let slot = match self.tab {
            Tab::Data => Slot::Page,
            Tab::Schema => Slot::Details,
            Tab::Summary => Slot::Summary,
            Tab::Query => Slot::Query,
        };
        if !self.runner.is_running(slot) {
            return false;
        }
        self.runner.cancel(slot);
        match slot {
            Slot::Page => self.data.loading_offset = None,
            Slot::Details => self.details = Loadable::Failed("cancelled".into()),
            Slot::Summary => self.summary = Loadable::Idle,
            Slot::Query => self.query.result = Loadable::Failed("cancelled".into()),
            Slot::Count => {}
        }
        self.set_status(StatusKind::Information, "cancelled");
        true
    }

    fn apply(&mut self, completion: Completion) {
        let Completion {
            slot,
            elapsed,
            result,
        } = completion;
        let result = match result {
            Ok(output) => output,
            Err(QueryError::Cancelled) => return,
            Err(error) => {
                self.apply_error(slot, error.to_string());
                return;
            }
        };
        match slot {
            Slot::Details => match RelationDetails::from_output(&result) {
                Ok(details) => {
                    if let Some(grid) = self.data.grid.as_mut() {
                        grid.apply_details(&details);
                    }
                    self.details = Loadable::Ready(details);
                }
                Err(message) => self.apply_error(slot, message),
            },
            Slot::Count => {
                let count = result
                    .last()
                    .and_then(|set| set.rows.first().and_then(|row| set.cell(row, "row_count")))
                    .and_then(|cell| cell.as_unsigned());
                self.count = match count {
                    Some(count) => Loadable::Ready(count),
                    None => Loadable::Failed("no count".into()),
                };
            }
            Slot::Page => {
                let offset = self.data.loading_offset.take().unwrap_or(0);
                let set = result.result_sets.into_iter().last().unwrap_or_default();
                let fetched = set.rows.len();
                self.data.exhausted = fetched < self.settings.page_size;
                match (offset, self.data.grid.as_mut()) {
                    (0, _) | (_, None) => {
                        let previous_column =
                            self.data.grid.as_ref().map(|grid| grid.selected_column);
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
                        if let Some(column) = previous_column {
                            grid.selected_column = column;
                        }
                        self.data.grid = Some(grid);
                    }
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
            Slot::Summary => {
                let grid = result.last().map(Grid::from_result_set).unwrap_or_default();
                self.summary = Loadable::Ready(grid);
                self.set_status(
                    StatusKind::Information,
                    format!("summarized · {}", format::duration(elapsed)),
                );
            }
            Slot::Query => {
                self.query.result_count = result.result_sets.len();
                self.query.truncated = result.truncated;
                self.query.elapsed = Some(elapsed);
                let grid = result.last().map(Grid::from_result_set).unwrap_or_default();
                let rows = grid.rows.len();
                self.query.result = Loadable::Ready(grid);
                let text = if result.result_sets.is_empty() {
                    format!("ran · no result · {}", format::duration(elapsed))
                } else if result.truncated {
                    format!(
                        "first {} rows · {}",
                        format::grouped_count(rows as u64),
                        format::duration(elapsed)
                    )
                } else {
                    format!(
                        "{} rows · {}",
                        format::grouped_count(rows as u64),
                        format::duration(elapsed)
                    )
                };
                self.set_status(StatusKind::Information, text);
            }
        }
    }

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

    fn set_status(&mut self, kind: StatusKind, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            kind,
        });
    }

    // ── Keys ────────────────────────────────────────────────────────────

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
                let mut editor = TextArea::from(sql::sample_statement(&name).lines());
                editor.set_cursor_line_style(Style::new());
                editor.set_line_number_style(theme::faint());
                editor.move_cursor(ratatui_textarea::CursorMove::Bottom);
                editor.move_cursor(ratatui_textarea::CursorMove::End);
                self.query.editor = editor;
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
                null: *cell == crate::query_output::Cell::Null,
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
