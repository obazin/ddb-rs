# The read-only boundary

ddb-rs never changes the file it opens. That holds because it links no database library and every query is one run of the duckdb CLI, which `src/duckdb_cli.rs` starts with `-readonly -safe -no-init -json` (README.md, "How it works").

## Mandatory

- Every query goes through `DuckdbCli`: `start` for a query the interface may cancel (through the runner), `run` for the catalog read before the terminal is taken.
- The query's process keeps `-readonly`, `-safe` and `-no-init`, and its standard input stays closed.
- A name goes into SQL through `sql::quote_identifier` or `sql::qualified_name`, a text value through `sql::quote_literal`, even when it comes from the catalog.
- A result is read up to a row limit (`--row-limit`, `--page-size`), so memory stays bounded whatever the relation holds.
- A query no longer wanted is cancelled, which kills its process.
- After any edit to `src/duckdb_cli.rs`, `src/runner.rs`, `src/sql.rs`, `src/catalog.rs` or `src/query_output.rs`, run the `duckdb-cli-reviewer` agent.

## Forbidden

- `std::process::Command::new` outside `src/duckdb_cli.rs`: `clippy.toml` refuses it, and the test fixture that writes its database carries an `expect`.
- A database crate among the dependencies (`duckdb`, `rusqlite`, …), and `unsafe` code (`Cargo.toml` forbids it).
- An option, key or setting that turns a flag off, attaches another file or reaches the file system.
- Formatting a name or a value into SQL by hand.
