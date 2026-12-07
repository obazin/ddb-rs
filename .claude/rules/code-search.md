# Searching and changing code

## Mandatory

- Structural search and refactoring of Rust: `ast-grep run --lang rust -p '<pattern>'`. Quote `$` patterns in single quotes; `$X` is one node, `$$$X` a list; a pattern is one node.
- Definitions, references, renames, types: the LSP tool (rust-analyzer, from the pinned toolchain).
- Plain reads and exact edits: Read, Grep, Glob, Edit.

## Forbidden

- Hand-rolled `awk`, `sed` or `grep` to reason about code where ast-grep or the LSP answers.
