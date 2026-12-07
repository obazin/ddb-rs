#!/bin/sh
# PostToolUse hook (`.claude/settings.json`), after an Edit or a Write.
#
# For a `.rs` file: formats it with rustfmt, so the pre-commit format gate
# never fails on an agent's edit, then type-checks every target. A compile
# error goes back to the agent (exit 2, the tail of the output on standard
# error); warnings do not block here, Clippy reports them at the gates.
#
# The tools come from the dev shell. When the session was not started inside
# it, `direnv exec` loads it for the command.

file=$(jq -r '.tool_input.file_path // empty')
case "$file" in
    *.rs) ;;
    *) exit 0 ;;
esac

root="${CLAUDE_PROJECT_DIR:-.}"
cd "$root" || exit 0

in_shell() {
    if command -v cargo >/dev/null 2>&1; then
        "$@"
    elif command -v direnv >/dev/null 2>&1; then
        direnv exec "$root" "$@"
    else
        echo "after-rust-edit: neither cargo nor direnv on PATH; skipped" >&2
        return 0
    fi
}

in_shell rustfmt --edition 2024 "$file" 2>/dev/null

if ! output=$(in_shell cargo check --all-targets --quiet --message-format short 2>&1); then
    printf '%s\n' "$output" | grep -v '^direnv:' | tail -25 >&2
    exit 2
fi
