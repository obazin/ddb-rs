#!/bin/sh
# PreToolUse hook (`.claude/settings.json`), before an Edit or a Write.
#
# Lock files are written by their tools, never by hand: `cargo update` or
# `cargo add` for Cargo.lock, `nix flake update` for flake.lock. A hand edit
# would pin a version no resolver chose, with a checksum nothing verified.

file=$(jq -r '.tool_input.file_path // empty')
case "$file" in
    *Cargo.lock | *flake.lock)
        printf '%s\n' '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"Do not edit lock files directly: use cargo update / cargo add, or nix flake update"}}'
        ;;
esac
exit 0
