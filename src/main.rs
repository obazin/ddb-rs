//! `ddb-rs <file.duckdb>`: opens the explorer on a DuckDB file.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, bail};
use clap::Parser;
use ddb_rs::application::{Application, Settings};
use ddb_rs::catalog::{STARTUP_STATEMENT, Startup};
use ddb_rs::duckdb_cli::DuckdbCli;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

/// Browse the tables, schema and data of a DuckDB file, read-only.
///
/// Every query runs through the duckdb CLI with the file open read-only and
/// file system access turned off: nothing ddb-rs does can change the file.
#[derive(Debug, Parser)]
#[command(version)]
struct Arguments {
    /// The DuckDB file to open.
    database: PathBuf,

    /// The duckdb CLI to run.
    #[arg(long, env = "DDB_DUCKDB", default_value = "duckdb")]
    duckdb: PathBuf,

    /// Rows the SQL view keeps of one result.
    #[arg(long, default_value_t = 1000)]
    row_limit: usize,

    /// Rows the Data view reads at a time.
    #[arg(long, default_value_t = 200)]
    page_size: usize,
}

fn main() -> ExitCode {
    match run(Arguments::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ddb-rs: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Arguments) -> anyhow::Result<()> {
    if !arguments.database.is_file() {
        bail!("{} is not a file", arguments.database.display());
    }
    if arguments.row_limit == 0 || arguments.page_size == 0 {
        bail!("--row-limit and --page-size take a number above zero");
    }
    let cli = DuckdbCli::new(&arguments.duckdb, &arguments.database);
    // Read the catalog before taking over the terminal: a missing CLI, a file
    // that is not a DuckDB database or one another process holds open fails
    // here, with DuckDB's own message.
    let output = cli
        .run(STARTUP_STATEMENT, usize::MAX)
        .with_context(|| format!("cannot open {}", arguments.database.display()))?;
    let startup = Startup::from_output(&output).map_err(anyhow::Error::msg)?;
    let settings = Settings {
        row_limit: arguments.row_limit,
        page_size: arguments.page_size,
    };
    let mut application = Application::new(cli, startup, settings);

    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut application);
    ratatui::restore();
    application.shutdown();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, application: &mut Application) -> anyhow::Result<()> {
    while !application.should_quit {
        terminal.draw(|frame| ddb_rs::ui::render(frame, application))?;
        if event::poll(Duration::from_millis(50))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            application.handle_key(key);
        }
        application.tick();
    }
    Ok(())
}
