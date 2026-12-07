# ddb-rs

A read-only DuckDB explorer for the terminal. Open a `.duckdb` file and browse its schemas, tables and views: page through the rows, read the columns, constraints, indexes and `CREATE` statement, summarize a table, or run your own SQL.

```sh
ddb-rs path/to/file.duckdb
```

## How it works

ddb-rs links no database library and calls no foreign code. Every query is one run of the `duckdb` CLI:

```sh
duckdb -readonly -safe -no-init -json <file> -c <sql>
```

- `-readonly` opens the file read-only: a statement that writes (`INSERT`, `CREATE`, `DROP`, …) is refused by DuckDB.
- `-safe` turns off file system access (`COPY … TO`, `ATTACH`, `read_csv`, installing extensions) and the dot commands that reach outside (`.shell`, `.output`), and locks the configuration so no statement turns them back on.
- `-no-init` skips `~/.duckdbrc`, which could change the output format.

A run starts in about ten milliseconds, even on a file of several gigabytes, and each query runs in its own process: moving to another table, or pressing `esc`, kills the query that is no longer wanted. The interface never waits on DuckDB.

A result is read a row at a time and only up to the row limit, and no row is read past 16 MiB as the CLI prints it, so what a result holds is bounded by the row limit times 16 MiB whatever the file holds. A longer row fails its query with a message saying so. Of DuckDB's error message, the first 64 KiB show.

DuckDB lets several read-only processes share a file, but not a file another process holds open for writing: ddb-rs then stops at start with DuckDB's message, which names the process holding the lock.

## The screen

- **Relations**, on the left: the tables (`▦`) and views (`◫`) grouped by schema, each with DuckDB's estimate of its rows. `/` filters them by name.
- **Data**: the rows, read 200 at a time as you scroll. `s` sorts by the selected column (up, down, off), `⏎` opens the row with every value in full.
- **Schema**: the columns with their type, nullability, default and comment; the constraints and indexes; the `CREATE` statement.
- **Summary**: DuckDB's `SUMMARIZE` (minimum, maximum, distinct values, nulls, average, quartiles per column), run on `⏎` because it reads every row.
- **SQL**: an editor and its result. `F5` (or `⌥⏎`) runs it; the result of the last statement shows, up to `--row-limit` rows.

`?` lists every key.

## Options

| Option | Default | Meaning |
| --- | --- | --- |
| `--duckdb <path>` | `duckdb` on the `PATH` (or `$DDB_DUCKDB`) | the CLI to run |
| `--row-limit <rows>` | 1000 | rows the SQL view keeps of one result |
| `--page-size <rows>` | 200 | rows the Data view reads at a time |

The CLI must be at least as recent as the DuckDB that wrote the file.

## Building

The dev shell (`direnv allow`, or `nix develop`) carries the Rust toolchain and the `duckdb` CLI:

```sh
cargo run -- path/to/file.duckdb
cargo test        # the integration tests run the duckdb CLI on a temporary database
nix build         # the package, its binary wrapped with the duckdb CLI on its PATH
```
