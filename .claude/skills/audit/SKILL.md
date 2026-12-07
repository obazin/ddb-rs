---
name: audit
description: Run the deterministic audit (just audit), then append an unscored review of what no command can check. The scope is the whole repository.
disable-model-invocation: true
allowed-tools: Bash, Read, Write, Edit, Grep, Glob, Agent, TaskCreate, TaskUpdate, TaskList
---

# /audit — the deterministic audit, plus an unscored review

The score comes from `just audit` (`scripts/audit.py`, described in `docs/audit.md`) and from nothing else. This command runs it, then reads the code for what no command can check and appends those findings to the report. **The findings never change the score**: they are listed so the user can file them as issues.

## 1. Run the audit

Inside the dev shell, from the repository root:

```bash
just audit
```

It writes `audit/<date>-audit.md` and `audit/<date>-audit.json`. Do not edit the score, the metrics, the ledger or any figure the script wrote. If the script fails, report its error and stop: an audit without its measured part is not an audit.

## 2. Review what the script cannot check

The report's "Not checked mechanically" section lists these; read for them:

1. **The read-only boundary, adversarially — dispatch the `duckdb-cli-reviewer` subagent (mandatory).** Brief it on the current boundary: `src/duckdb_cli.rs`, `src/runner.rs`, `src/sql.rs`, `src/catalog.rs`, `src/query_output.rs`, and their callers in `src/application/` and `src/main.rs`. An inline read does not replace it.
2. **README.md against behaviour** (`.claude/rules/documentation.md`): check the views, keys and options it describes against `src/application/keys.rs` and the `?` help in `src/ui/popup.rs`, in both directions.
3. **The layers** (`.claude/rules/layers.md`): state decided in `ui`, drawing decided in `application`, parsing done outside `catalog` and `query_output`, a style built outside `theme`.
4. **Naming and followability**: identifiers that abbreviate (the user's naming rule), and code a reader cannot follow unaided. Start from the report's longest and most complex functions.

Rate each finding with the grid below, and give it `file:line` references.

**Impact:** **I3**, the opened file changed, unintended SQL run, a leaked or runaway process, or the explorer made unusable. **I2**, a view broken or showing wrong data, a hang, a crash, or the terminal left in raw mode. **I1**, cosmetic, degraded experience, or a maintenance burden.

**Reachability:** **R3**, ordinary use on an ordinary file. **R2**, a hostile or unusual file (odd names, huge values, a lock held by another process), a slow or failing CLI, sustained use. **R1**, needs the CLI itself or the machine compromised first.

|        | R3          | R2        | R1        |
| ------ | ----------- | --------- | --------- |
| **I3** | 🔴 Critical | 🟠 High   | 🟠 High   |
| **I2** | 🟠 High     | 🟡 Medium | 🟡 Medium |
| **I1** | ⚪ Low      | ⚪ Low    | ⚪ Low    |

A finding the script already measured (a long function, a rule check, a missing path) is not repeated: the report has it.

## 3. Append the review

Append one section to `audit/<date>-audit.md`, after everything the script wrote:

```markdown
## Review (not scored)

Read by the agent and the `duckdb-cli-reviewer` subagent on <date>. These findings do not change the score above.

### 🟠 <title> `[I2×R3 → High]`

`file:line` — what is wrong, what the user would see, a one-line fix.
```

Order the findings by severity. If the review finds nothing, write "No findings." under the heading.

## Output

- Print one line: the report's path, the score the script printed, and the review's counts by severity.
- Do not commit, and do not modify any file other than the report: the audit is read-only on the codebase.
