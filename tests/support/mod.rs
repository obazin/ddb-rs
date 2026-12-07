//! A DuckDB file to explore, written by the duckdb CLI on the PATH (the dev
//! shell's, or the one the Nix build provides), or the one `DDB_DUCKDB` names.

// Each test crate compiles this module apart and uses part of it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

pub fn duckdb_executable() -> PathBuf {
    std::env::var_os("DDB_DUCKDB").map_or_else(|| PathBuf::from("duckdb"), PathBuf::from)
}

/// A temporary folder holding `explore.duckdb`, removed on drop.
pub struct Fixture {
    folder: TempDir,
}

impl Fixture {
    pub fn path(&self) -> PathBuf {
        self.folder.path().join("explore.duckdb")
    }

    pub fn folder(&self) -> &Path {
        self.folder.path()
    }
}

const SCHEMA: &str = "
CREATE TABLE products(id INTEGER PRIMARY KEY, name VARCHAR NOT NULL, stock INTEGER, category VARCHAR DEFAULT 'none');
COMMENT ON TABLE products IS 'what the shop sells';
INSERT INTO products SELECT range, 'product ' || range, 2000 + range % 700, CASE WHEN range % 3 = 0 THEN NULL ELSE 'tools' END FROM range(1, 451);
CREATE INDEX products_stock ON products(stock);
CREATE SCHEMA archive;
CREATE TABLE archive.\"odd \"\"name\"\"\"(note VARCHAR, tags VARCHAR[], details STRUCT(a INTEGER, b VARCHAR));
INSERT INTO archive.\"odd \"\"name\"\"\" VALUES ('two\nlines', ['x', 'y'], {'a': 1, 'b': 'z'});
CREATE VIEW plentiful AS SELECT name, stock FROM products WHERE stock >= 2600;
";

pub fn fixture() -> Fixture {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let fixture = Fixture { folder };
    #[expect(
        clippy::disallowed_methods,
        reason = "the fixture writes its database, so it runs the CLI without the read-only flags"
    )]
    let status = Command::new(duckdb_executable())
        .arg(fixture.path())
        .arg("-c")
        .arg(SCHEMA)
        .status()
        .expect("the duckdb CLI runs: enter the dev shell, or set DDB_DUCKDB");
    assert!(status.success(), "the fixture database was written");
    fixture
}
