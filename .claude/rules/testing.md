---
paths:
    - 'src/**'
    - 'tests/**'
---

# Testing: test first

A test is written before the code it checks, and is seen failing first.

## Mandatory

- New or changed logic starts with a test that fails for the right reason, run and seen failing, then the smallest code that makes it pass.
- A bug fix starts with a test that reproduces the bug (`/debug`).
- A unit test goes in the module's `#[cfg(test)] mod tests`. A test that runs the duckdb CLI goes in `tests/`, on the temporary database of `tests/support/mod.rs` (`support::fixture()`), extended when it lacks the case.
- The explorer is tested end to end through `Application` and an offscreen `TestBackend` (`tests/explorer.rs`): keys in, state and screen out.
- A test is deterministic: no network, no file outside its temporary folder. A wait polls for the state it needs under a deadline, as `settle` does; a `sleep` never stands in for that state.

## Forbidden

- Writing logic before its test.
- Making a suite pass by deleting, skipping (`#[ignore]`) or weakening a test, unless the user agrees that the test is wrong.
- A test that passes without the code it checks: run it failing first.
