---
name: implement-issue
description: Branch from main for a GitHub issue, plan it, implement it with atomic tested commits following every ddb-rs rule, review the branch in up to three passes, then run every gate.
argument-hint: '#<issue-number>'
disable-model-invocation: true
---

# /implement-issue — implement a GitHub issue end-to-end

Take the GitHub issue passed in `$ARGUMENTS` (a number with a leading `#`, e.g. `#42`), implement everything required to close it on a dedicated branch, commit each step atomically, and review it until a code review of the branch finds nothing actionable, within three passes.

## 0. Resolve the issue

- Strip the leading `#` from `$ARGUMENTS` to get the bare number. If no number was passed, stop and ask for one.
- Read it fully: `gh issue view <number> --comments`. Read the body and every comment: acceptance criteria and clarifications often live in the discussion.
- Follow every reference the issue makes (linked issues and pull requests, file paths) until you understand the complete scope.
- Restate, in two or three sentences, what "done" means for this issue. If the issue is ambiguous or under-specified, use `AskUserQuestion` to resolve it **before** branching: do not guess at scope.

## 1. Create the working branch (do this first)

- Confirm a clean working tree: `git status --short`. If there are uncommitted changes, **stop and ask**: don't branch over the user's work in progress.
- Bring `main` up to date: `git fetch origin main`, then fast-forward it (`git switch main && git merge --ff-only origin/main`). If the two have diverged, **stop and ask**.
- Branch off `main`, named as `.claude/rules/git.md` says: `git switch -c issue-<number>-<short-slug> main`.
- All later work happens on this branch.

## 2. Plan (mandatory — enter plan mode)

- Enter plan mode (`EnterPlanMode`). Investigate the codebase read-only: the modules, the keys, the SQL and the views the issue touches, and the README.md sections that describe them.
- Break the work into **discrete, independently committable steps**: these become the atomic commits of §4. Map each step to a task.
- Place each change on its layer (`.claude/rules/layers.md`), and name every change to the read-only boundary (`.claude/rules/read-only.md`).
- Present the plan with `ExitPlanMode` and wait for approval. **Do not edit any file before the plan is approved.**

## 3. Load the right tools up front

| If the work involves… | Use |
| --- | --- |
| ratatui, crossterm, clap or serde API specifics | context7 (`mcp__context7__*`): live docs, not memory |
| DuckDB SQL, the catalog functions or the CLI's flags | context7, and the CLI itself on a scratch database: `duckdb -c '<sql>'` |
| Any edit to `src/duckdb_cli.rs`, `src/runner.rs`, `src/sql.rs`, `src/catalog.rs` or `src/query_output.rs` | the `duckdb-cli-reviewer` agent after the edit |

## 4. Implement — one atomic commit per step, every rule applies

Track the work with `TaskCreate` / `TaskUpdate`, one task per step of the approved plan.

**Commit discipline — atomic, one commit per step:**

- Complete a single step, get it green, then commit _just that step_ before starting the next. Don't batch several steps into one commit, and never leave a step half-committed.
- "Green" before each commit: `cargo clippy --all-targets -- -D warnings` and `cargo test` pass; the pre-commit hook runs the rest.
- A step that adds or changes logic is written test first (`.claude/rules/testing.md`): its test, seen failing, then the code, committed together.
- A step that changes a view, a key or an option updates README.md in the same commit (`.claude/rules/documentation.md`).
- Stage only the files of that step, named explicitly: no `git add -A`.
- Commit titles follow `.claude/rules/git.md`: `type(domain): summary (#<number>)`, the summary saying what the commit changes, e.g. `feat(keys): copy the selected cell with y (#<number>)`.

**Every rule in `.claude/rules/` applies** (indexed in CLAUDE.md): read the ones covering the files a step touches before writing it.

## 5. Review loop — at most three passes

Every step is committed by now, so the working tree is clean: the review must be given the branch, not the working tree.

1. Run `/code-review high issue-<number>-<short-slug>` (the branch), so it reviews everything the branch changed since `main`. Check that the files it reviewed are those of `git diff --name-only main...HEAD`; if they are not, the review missed the branch: say so to the user and stop.
2. Triage every finding. Fix every correctness bug and every valid quality finding. A finding you reject goes in a list with the reason, kept for the next passes: a rejected finding raised again is not re-argued.
3. `cargo clippy --all-targets -- -D warnings` and `cargo test` pass.
4. Commit each fix where it belongs:
    - A fix to code an earlier step of this branch wrote is a fixup of that step's commit: `git commit --fixup=<sha>`. Step 6 folds it in.
    - A fix that stands on its own (a bug the issue's code exposed elsewhere, a test the step lacked) is its own commit, titled with what it changes.
    - Never a title that only says a review happened, such as `fix: address review findings`.
5. Run the next pass. The loop ends when a pass finds nothing actionable, when it finds only nits or findings already rejected, or after the third pass. When it ends on the cap with findings still open, list them for the user with your view of each.

## 6. Finish

- Run every gate of `.claude/rules/quality-gates.md` inside the dev shell: `just check`. A failure is fixed and committed like a review fix.
- Check that README.md describes every user-facing change and that the behaviours it already describes still work.
- Fold the fixups into their steps: `GIT_SEQUENCE_EDITOR=: git rebase -i --autosquash main`. If a fixup conflicts with a later step, resolve the conflict and `git rebase --continue`; when the right resolution is unclear, `git rebase --abort` and ask the user.
- Confirm the tree is fully committed: `git status` shows nothing to commit, and `git log --oneline main..HEAD` lists one commit per step, plus the standalone fixes, each title saying what it changes.
- Summarize for the user: the branch name, the commit list, and how the change satisfies the issue's "done" definition.
- **Do not push or open a pull request** unless the user explicitly asks: the work stays committed on the local branch.
