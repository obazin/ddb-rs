---
paths:
    - 'src/**'
---

# The layers

`src/lib.rs` maps the modules; each has one job.

## Mandatory

- `application` holds the state and decides what each key does. It never draws.
- `ui` draws the state with ratatui. What it changes is drawing state only (a grid's scroll window, the editor's look), never what the explorer shows or what runs.
- `runner` runs the queries on their own threads, one slot per view, so the interface never waits on DuckDB; `application` polls it on each tick.
- `catalog` and `query_output` turn the CLI's JSON into types; `sql` writes the statements; `format` and `grid` turn values into text and columns without a ratatui widget.
- Every colour and every style comes from `theme`.
- Between `ratatui::init` and `ratatui::restore` (`src/main.rs`) the terminal belongs to ratatui: a message reaches the user through the status line, or once the terminal is restored.

## Forbidden

- `ui` naming `duckdb_cli` or `Runner`, or calling `submit` or `cancel`.
- `Frame` or a ratatui widget outside `src/ui/`.
- `Color::` outside `src/theme.rs`.
- `print!`, `println!`, `eprint!`, `eprintln!` or `dbg!` outside `src/main.rs`: they write over the screen.
- Waiting on a query in the event loop.
