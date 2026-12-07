//! ddb-rs: a read-only DuckDB explorer for the terminal.
//!
//! It links no database library. Every query is a run of the duckdb CLI on
//! the opened file, read-only and without file system access
//! ([`duckdb_cli`]), whose JSON output [`query_output`] parses. [`catalog`]
//! reads what the database holds, [`runner`] keeps the queries off the
//! interface thread, [`application`] holds the state and the keys, and
//! [`ui`] draws it with ratatui.

pub mod application;
pub mod catalog;
pub mod duckdb_cli;
pub mod format;
pub mod grid;
pub mod query_output;
pub mod runner;
pub mod sql;
pub mod theme;
pub mod ui;
