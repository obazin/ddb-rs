---
name: debug
description: Find a bug's cause before fixing it — reproduce it, prove a hypothesis with evidence, fix it under a test that failed first. Use for any bug, failing test, crash, hang or unexpected behaviour.
argument-hint: '<symptom or #issue>'
---

# /debug

The symptom is `$ARGUMENTS`: a description, a failing test or an issue number (`gh issue view <number> --comments`). Ask for one when empty.

Never change code to see whether the problem goes away. Each step below produces evidence; the fix comes last.

## 1. Reproduce

- Make the bug happen on demand, and write down the exact steps, input and environment: the database (its schema, the relation's names and values), the keys pressed, the terminal size, the duckdb CLI's version (`duckdb -version`).
- Prefer the smallest reproduction that runs alone, in this order: a unit test in the module concerned; a test in `tests/` on the fixture of `tests/support/mod.rs`, extended with the case (`tests/explorer.rs` drives keys and renders the screen offscreen); the explorer by hand, `cargo run -- <file.duckdb>`, on a database written for the case with `duckdb <file> -c '<sql>'`.
- What the CLI itself answers settles many questions: run the statement ddb-rs sends with the same flags, `duckdb -readonly -safe -no-init -json <file> -c '<sql>'`.
- A bug that cannot be reproduced is not fixed: report what was tried and what would be needed.

## 2. Gather evidence

- Read the error whole: the status line, DuckDB's message, a panic's backtrace (`RUST_BACKTRACE=1`, set by the dev shell). The terminal is restored before the error prints.
- Locate the layer the bug lives on (`.claude/rules/layers.md`): wrong SQL is `sql`'s or `catalog`'s; a wrong value from right JSON is `query_output`'s; right state drawn wrong is `ui`'s; a key doing the wrong thing is `application`'s; a hang or a stale result is `runner`'s or `duckdb_cli`'s.
- Read the code the failing path runs, from the key or the entry point down, before forming any opinion.
- Check what changed: `git log -p` on the files involved, and `git bisect` when the bug appeared between two known commits.

## 3. Prove one hypothesis at a time

- State the hypothesis as a cause and a prediction: "X happens because Y; if so, Z will show".
- Test the prediction without changing behaviour: a narrower test, an assertion, a statement run through the CLI by hand. The terminal is ratatui's while the explorer runs: never print to it, write to a file if a trace is needed.
- One hypothesis, one experiment. Remove temporary tracing once it has answered.
- After three hypotheses disproved, stop and report to the user: the reproduction, the evidence, the hypotheses ruled out.

## 4. Fix under a failing test

Follow `.claude/rules/testing.md`:

1. Write the test that reproduces the bug, and run it: it must fail, for the reason found in step 3.
2. Fix the cause, not the symptom: the smallest change that makes the test pass.
3. Run the test, then the gates of `.claude/rules/quality-gates.md` (`just check`).
4. Search for the same mistake elsewhere (ast-grep, `.claude/rules/code-search.md`) and fix each occurrence under its own test.
5. A fix to `src/duckdb_cli.rs`, `src/runner.rs`, `src/sql.rs`, `src/catalog.rs` or `src/query_output.rs` goes through the `duckdb-cli-reviewer` agent (`.claude/rules/read-only.md`).
6. Commit with a title saying what the fix changes (`.claude/rules/git.md`): `fix(sql): quote a sort column holding a double quote (#<number>)`.

## Forbidden

- Changing code before the cause is proved.
- Several changes at once, or retrying the same thing hoping for another outcome.
- Silencing the symptom: catching and ignoring the error, a `sleep` or a retry over a race, loosening an assertion, skipping or deleting a failing test.
- Leaving tracing or a temporary database behind.
