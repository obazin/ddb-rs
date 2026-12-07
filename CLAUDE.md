# ddb-rs

A read-only DuckDB explorer for the terminal: a single Rust crate, a ratatui interface over the `duckdb` CLI, which it runs once per query with the file open read-only and without file system access. It links no database library. README.md describes what a user meets.

## Mandatory rules

The rules live in `.claude/rules/`, one file per topic, each stating what is mandatory and what is forbidden. Claude Code loads a rule without `paths` in every session, and a scoped rule when a file it covers is read or edited. Before planning or writing in an area, read the rule files this index lists for it: a scoped rule otherwise arrives only with the first edit. A task that breaks a rule is not done.

| Rule | Governs | Applies to |
| --- | --- | --- |
| [`read-only.md`](.claude/rules/read-only.md) | Every query through `DuckdbCli` and its read-only flags; quoting; bounded results; the reviewer | everywhere |
| [`quality-gates.md`](.claude/rules/quality-gates.md) | The checks a task passes before it is done; the pre-commit hook; the audit | everywhere |
| [`documentation.md`](.claude/rules/documentation.md) | Docs describe the present; README.md kept current; no hard wrap | everywhere |
| [`code-search.md`](.claude/rules/code-search.md) | ast-grep and the LSP over text search | everywhere |
| [`git.md`](.claude/rules/git.md) | Branches, commit titles, squashing, fast-forward merges | everywhere |
| [`layers.md`](.claude/rules/layers.md) | What `application`, `ui`, `runner`, `theme` and the parsing modules each own | `src/**` |
| [`testing.md`](.claude/rules/testing.md) | Test first; unit tests, CLI tests on the fixture, the explorer end to end; no weakened tests | `src/**`, `tests/**` |

## Workflows

Skills in `.claude/skills/`: `/implement-issue <#number>` takes an issue from branch to reviewed, tested commits; `/audit` runs the deterministic audit and an unscored review; `/debug <symptom>` finds a bug's cause before fixing it under a failing test. The `duckdb-cli-reviewer` agent (`.claude/agents/`) reviews the read-only boundary after it changes.

## Where the knowledge lives

| Document | What it holds |
| --- | --- |
| [`README.md`](README.md) | What the explorer does: how it runs the CLI, the views, the keys, the options |
| [`docs/audit.md`](docs/audit.md) | The deterministic audit (`just audit`) |
| [`audit/`](audit/) | Audit reports and decision records |

## Commands

Run everything inside the dev shell (`direnv` / `nix develop`): it carries the pinned toolchain, the `duckdb` CLI the tests run, and the audit's tools, and points git at `.githooks/`. `just --list` lists the recipes; `cargo run -- <file.duckdb>` runs the explorer.
