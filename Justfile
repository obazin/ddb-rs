# Recipes for ddb-rs. Run them inside the dev shell (direnv / nix develop):
# it carries the pinned toolchain, the duckdb CLI the tests run, and the
# audit's tools. `just --list` lists them.

# Open the explorer on a DuckDB file (options pass through: --row-limit, --page-size)
run file *ARGS:
    cargo run -- "{{ file }}" {{ ARGS }}

# Every gate a task passes before it is done (.claude/rules/quality-gates.md)
check: test clippy fmt-check doc-check

# Run the tests: unit tests, and the integration tests that drive the duckdb CLI
test:
    cargo test

# Clippy over every target, warnings denied (clippy.toml keeps process starts in duckdb_cli)
clippy:
    cargo clippy --all-targets -- -D warnings

# Format the Rust, TOML and Nix sources
fmt:
    cargo fmt --all
    RUST_LOG=warn taplo fmt $(git ls-files '*.toml')
    nixfmt $(git ls-files '*.nix')

# Check formatting without writing — what .githooks/pre-commit runs
fmt-check:
    cargo fmt --all --check
    RUST_LOG=warn taplo fmt --check $(git ls-files '*.toml')
    nixfmt --check $(git ls-files '*.nix')

# Fail on any rustdoc warning — a doc link pointing at something that isn't
# there. `--document-private-items` because the useful doc build of a binary is
# the one covering every module whole, and it checks strictly more links.
doc-check:
    RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --document-private-items

# Build the docs and open them
doc: doc-check
    cargo doc --no-deps --document-private-items --open

# Line coverage of the tests, as an HTML report opened in the browser
coverage:
    cargo llvm-cov --all-targets --open --ignore-filename-regex '(/tests/|/target/|/\.cargo/)'

# The deterministic audit: gates, coverage, size, complexity, duplication,
# rule checks and doc references, scored with fixed thresholds. Writes
# audit/<date>-audit.md and its JSON snapshot (docs/audit.md).
# `--skip-advisories` leaves out cargo audit (it needs the network).
audit *ARGS:
    python3 scripts/audit.py {{ ARGS }}

# The package as Nix builds it: tests through nextest, the binary wrapped with the duckdb CLI
build:
    nix build

# Nix's own checks: the build with its tests, Clippy, and rustfmt
nix-check:
    nix flake check
