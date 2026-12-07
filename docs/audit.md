# The deterministic audit

## What it is

`just audit` (`scripts/audit.py`) measures the codebase with tools and scores it with fixed thresholds. It writes `audit/<date>-audit.md`, the report, and `audit/<date>-audit.json`, a snapshot the next run compares against. `/audit` runs it, then appends a review of what no command can check; that review never changes the score.

## Why

A score computed from findings an agent reads off the code varies with the reading. This score is a function of the tree and of the tools the dev shell pins, so two runs on the same commit give the same snapshot, and a change in the score is a change in the code.

## How it scores

Each metric is a number a command or a parser produces. It scores 10 at its good value or better and 0 at its bad value or worse, linearly in between. A dimension scores the mean of its metrics, and the total is the weighted sum of the five dimensions:

| Dimension | Weight | Metrics |
| --- | --- | --- |
| Correctness | 30 % | failing test suites; Clippy warnings; `unwrap`/`expect` per 10,000 lines of production Rust |
| Robustness | 25 % | rule-check violations; line coverage; failing consistency gates (Cargo.lock against Cargo.toml, shellcheck, README.md's options against `--help`) |
| Isolation | 20 % | share of production files over 400 code lines; share of functions over 60 code lines |
| Simplicity | 15 % | duplicated tokens; share of functions of cyclomatic complexity over 15 |
| Readability | 10 % | files rustfmt, taplo or nixfmt would change; rustdoc warnings; paths named in the docs that do not exist |

The good and bad values are the `METRICS` table at the top of the script, its single source. Changing a threshold or a weight changes what every later score means, so the report a change first applies to says so.

**The tools.** Tests and coverage: `cargo llvm-cov` over every target, reading profiles with rustc's own LLVM tools (built by `flake.nix` from the pinned channel), held to 80 % good and 40 % bad. Function length, cyclomatic complexity and duplication: lizard, through its Python API, over production code with its tests blanked; a duplicate is a block of at least 70 tokens found twice or more, identifiers and literals unified. Formatting: `cargo fmt`, `taplo fmt` and `nixfmt`, each in check mode. Rule checks: regular expressions over code with its comments blanked, the read-only flags of `src/duckdb_cli.rs`, the dependencies of `Cargo.toml`, and the index in CLAUDE.md against the frontmatter of each `.claude/rules/` file. `--rules-only [--files FILE…]` runs them alone, on the given files' sites, with any Python 3, and exits non-zero on a violation: `.githooks/pre-commit` runs it on every commit.

**What counts as production code.** Tracked `.rs` files under `src/`. Every `#[cfg(test)]` item is left out wherever it sits, and so is a file declared `#[cfg(test)] mod name;`. Sizes count code lines: comments and blank lines are left out, since the project asks for doc comments and they should cost nothing. Size and complexity are shares of all files or functions, so the codebase growing does not lower the score by itself.

**Outside the score.** Dependency advisories (`cargo audit`) depend on the day's advisory database, so the report lists them without scoring them; `--skip-advisories` leaves them out. The read-only boundary read adversarially, README.md against behaviour, the layers beyond what the searches see, and naming are what `/audit`'s review covers.

## Running it

Inside the dev shell, from a clean working tree when the report is meant to describe a commit (the report says when the tree was not clean):

```bash
just audit                    # writes audit/<date>-audit.md and .json
just audit --skip-advisories  # without the network
```

It writes nothing else in the repository: scratch files go to the system's temporary directory.
