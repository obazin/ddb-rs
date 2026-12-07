//! The explorer's state and what each key does to it. Rendering lives in
//! [`crate::ui`]; this module never draws.
//!
//! The screen is a sidebar of relations and a main panel with four tabs:
//! Data (the rows, a page at a time), Schema (columns, constraints, indexes,
//! the `CREATE` statement), Summary (`SUMMARIZE`, on request: it reads every
//! row) and SQL (an editor and its results). Moving through the sidebar loads
//! the relation under the cursor once it rests there, so holding a key down
//! does not start a query per step.

mod completion;
mod keys;

use std::time::{Duration, Instant};

use ratatui::style::{Modifier, Style};
use ratatui_textarea::TextArea;

use crate::catalog::{
    Catalog, Relation, RelationDetails, RelationName, Startup, details_statement,
};
use crate::duckdb_cli::DuckdbCli;
use crate::grid::Grid;
use crate::runner::{Runner, Slot};
use crate::sql::{self, Sort};
use crate::theme;

/// How long the sidebar selection rests before its relation loads.
const SELECTION_REST: Duration = Duration::from_millis(120);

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
        let mut editor = editor(Vec::<String>::new());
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

    fn set_status(&mut self, kind: StatusKind, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            kind,
        });
    }
}

/// The SQL editor holding `lines`, in the explorer's look.
fn editor<Line: Into<String>>(lines: impl IntoIterator<Item = Line>) -> TextArea<'static> {
    let mut editor = TextArea::from(lines);
    editor.set_cursor_line_style(Style::new());
    editor.set_line_number_style(theme::faint());
    editor
}
