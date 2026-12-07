# Quality gates

Every check runs locally, inside the dev shell (`direnv` / `nix develop`), which pins every tool.

## Mandatory

- Before a task is done: `just check` (`cargo test`, `cargo clippy --all-targets -- -D warnings`, `just fmt-check`, `just doc-check`).
- Every behaviour README.md describes still works.
- `.githooks/pre-commit` passes: the rule checks on the staged files, rustfmt, Clippy, rustdoc, taplo, nixfmt and shellcheck, each when a file it guards is staged.
- `just audit` gives the score (`docs/audit.md`); its figures are never edited by hand.

## Forbidden

- Committing with a failing gate.
- Silencing a lint with `allow` where the code can be fixed; an exception is an `#[expect(…, reason = "…")]` on the one item it covers.
