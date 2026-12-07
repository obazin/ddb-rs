#!/usr/bin/env python3
"""The deterministic audit: measures the tree with tools, turns each measure
into a score with fixed thresholds, and writes the report and a snapshot.

    python3 scripts/audit.py [--date YYYY-MM-DD] [--skip-advisories]
    python3 scripts/audit.py --rules-only [--files FILE...]
    just audit

What: every number comes from a command whose output is parsed, or from a
parser (lizard) run over the files, never from a reading of the code. The same
tree with the same toolchain (the dev shell pins every tool) gives the same
score. The report says which commit it measured and whether the working tree
was clean.

Why: an audit whose findings come from a reading varies with the reader; this
one varies only with the code. Judgement still has a place, in the unscored
review `/audit` appends (`.claude/skills/audit/SKILL.md`).

How: run inside the dev shell. It writes audit/<date>-audit.md and
audit/<date>-audit.json and nothing else in the repository (scratch files go
to the system's temporary directory). The snapshot of the previous run, the
newest audit/*-audit.json older than this one, gives the delta.
`--rules-only` runs the rule checks alone, with any Python 3, and exits
non-zero on a violation: `.githooks/pre-commit` runs it on the staged files.

The metrics, their thresholds and the dimension weights are the `METRICS` and
`DIMENSIONS` tables below. Changing one changes what every later score means:
record the change in the report it first applies to.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

REPOSITORY = Path(__file__).resolve().parent.parent
os.chdir(REPOSITORY)

# ── Scoring tables ──────────────────────────────────────────────────────────

# The five dimensions, in priority order, and their weights.
DIMENSIONS = [
    {"key": "correctness", "title": "Correctness", "weight": 0.30},
    {"key": "robustness", "title": "Robustness", "weight": 0.25},
    {"key": "isolation", "title": "Isolation", "weight": 0.20},
    {"key": "simplicity", "title": "Simplicity", "weight": 0.15},
    {"key": "readability", "title": "Readability", "weight": 0.10},
]

# Each metric scores 10 at `good` or better, 0 at `bad` or worse, linearly in
# between (`good` above `bad` for a measure where more is better). A
# dimension's score is the mean of its metrics' scores.
METRICS = [
    {"key": "failing_suites", "dimension": "correctness", "title": "Test suites failing", "good": 0, "bad": 1},
    {"key": "clippy_warnings", "dimension": "correctness", "title": "Clippy warnings", "good": 0, "bad": 20},
    {
        "key": "panics_per_10k",
        "dimension": "correctness",
        "title": "`unwrap`/`expect` per 10,000 code lines of production Rust",
        "good": 0,
        "bad": 10,
    },
    {
        "key": "rule_violations",
        "dimension": "robustness",
        "title": "Mechanically checked rule violations",
        "good": 0,
        "bad": 10,
    },
    {"key": "rust_line_coverage", "dimension": "robustness", "title": "Rust line coverage, %", "good": 80, "bad": 40},
    {
        "key": "consistency_gates_failing",
        "dimension": "robustness",
        "title": "Consistency gates failing",
        "good": 0,
        "bad": 3,
    },
    {
        "key": "large_files_percent",
        "dimension": "isolation",
        "title": "Production files over 400 code lines, % of files",
        "good": 0,
        "bad": 10,
    },
    {
        "key": "long_functions_percent",
        "dimension": "isolation",
        "title": "Functions over 60 code lines, % of functions",
        "good": 0,
        "bad": 5,
    },
    {
        "key": "duplicated_tokens_percent",
        "dimension": "simplicity",
        "title": "Duplicated tokens, %",
        "good": 3,
        "bad": 10,
    },
    {
        "key": "complex_functions_percent",
        "dimension": "simplicity",
        "title": "Functions of cyclomatic complexity over 15, % of functions",
        "good": 0,
        "bad": 5,
    },
    {
        "key": "unformatted_files",
        "dimension": "readability",
        "title": "Files rustfmt, taplo or nixfmt would change",
        "good": 0,
        "bad": 10,
    },
    {"key": "rustdoc_warnings", "dimension": "readability", "title": "rustdoc warnings", "good": 0, "bad": 5},
    {
        "key": "broken_doc_references",
        "dimension": "readability",
        "title": "Paths named in the docs that do not exist",
        "good": 0,
        "bad": 10,
    },
]

LARGE_FILE_LINES = 400
LONG_FUNCTION_LINES = 60
COMPLEX_FUNCTION_CYCLOMATIC = 15
DUPLICATION_MINIMUM_TOKENS = 70

# The flags every query's process runs with (`.claude/rules/read-only.md`).
READ_ONLY_FLAGS = ["-readonly", "-safe", "-no-init"]

# Crates that would link a database instead of driving the CLI.
DATABASE_CRATES = ["duckdb", "libduckdb-sys", "rusqlite", "libsqlite3-sys", "sqlx", "diesel", "postgres", "mysql"]

# ── Running commands ────────────────────────────────────────────────────────


@dataclass
class CommandResult:
    code: int
    output: str


@dataclass
class LedgerEntry:
    title: str
    command: str
    passed: bool
    result: str


@dataclass
class Check:
    """A ledger check's verdict, with whatever its summary measured."""

    passed: bool
    text: str
    details: dict = field(default_factory=dict)


ledger: list[LedgerEntry] = []
scratch = Path(tempfile.mkdtemp(prefix="ddb-rs-audit-"))


def run(command: str, environment: dict[str, str] | None = None) -> CommandResult:
    """Runs `command` through the shell from the repository root."""
    completed = subprocess.run(
        ["sh", "-c", command],
        capture_output=True,
        text=True,
        errors="replace",
        env={**os.environ, **(environment or {})},
    )
    return CommandResult(completed.returncode, completed.stdout + completed.stderr)


def check(title: str, command: str, summarise: Callable[[CommandResult], Check]) -> Check:
    """Runs a ledger check, records its verdict, and returns it."""
    sys.stderr.write(f"audit: {title}\n")
    verdict = summarise(run(command))
    ledger.append(LedgerEntry(title, command.replace(str(scratch), "<scratch>"), verdict.passed, verdict.text))
    return verdict


def lines(text: str) -> list[str]:
    return text.split("\n")


def rounded(value: float, digits: int = 2) -> float:
    return round(value + 0.0, digits)


# ── The tree ────────────────────────────────────────────────────────────────

commit = run("git rev-parse --short HEAD").output.strip()
branch = run("git rev-parse --abbrev-ref HEAD").output.strip()
# The audit's own outputs do not make the tree it measures dirty.
dirty_files = [
    line
    for line in lines(run("git status --porcelain").output)
    if line and not re.search(r" audit/\d{4}-\d{2}-\d{2}-audit\.(md|json)$", line)
]
# The files on disk that git knows or would add: tracked ones still present,
# and new ones not ignored, so a run on a working tree measures that tree.
tracked = sorted(
    file
    for file in set(lines(run("git ls-files --cached --others --exclude-standard").output))
    if file and Path(file).is_file()
)


def read(file: str) -> str:
    return Path(file).read_text(encoding="utf-8")


def blank(text: str) -> str:
    """`text` with every character but newlines turned into a space."""
    return re.sub(r"[^\n]", " ", text)


def blank_comments(text: str) -> str:
    """`text` with its comments blanked (block comments, and a line comment
    unless its slashes follow `:`, as in a URL), line count preserved, so a rule
    search reads code and never prose."""
    text = re.sub(r"/\*.*?\*/", lambda match: blank(match.group(0)), text, flags=re.DOTALL)
    return re.sub(
        r"(^|[^:])//.*$",
        lambda match: match.group(1) + blank(match.group(0)[len(match.group(1)) :]),
        text,
        flags=re.MULTILINE,
    )


def code_of(file: str) -> str:
    return blank_comments(read(file))


def rust_test_lines(code: str) -> set[int]:
    """The lines (1-based) of each `#[cfg(test)]` item of a Rust file, wherever
    it sits: the attribute through the item's closing brace, or its `;`."""
    # String and character contents can hold braces or semicolons; only the
    # structure counts here.
    content = [
        re.sub(r"'(?:\\.|[^'\\])'", "' '", re.sub(r'"(?:\\.|[^"\\])*"', '""', line)) for line in lines(code)
    ]
    marked: set[int] = set()
    index = 0
    while index < len(content):
        if not re.match(r"^\s*#\[cfg\(test\)\]", content[index]):
            index += 1
            continue
        cursor = index + 1
        # Further attributes, possibly over several lines, before the item.
        while cursor < len(content) and re.match(r"^\s*#\[", content[cursor]):
            brackets = 0
            while True:
                brackets += content[cursor].count("[") - content[cursor].count("]")
                cursor += 1
                if brackets <= 0 or cursor >= len(content):
                    break
        depth = 0
        opened = False
        last = cursor
        while cursor < len(content):
            last = cursor
            for character in content[cursor]:
                if character == "{":
                    depth += 1
                    opened = True
                elif character == "}":
                    depth -= 1
            if (opened and depth <= 0) or (not opened and ";" in content[cursor]):
                break
            cursor += 1
        marked.update(range(index + 1, last + 2))
        index = last + 1
    return marked


candidates = [file for file in tracked if file.startswith("src/") and file.endswith(".rs")]


def test_only_files() -> set[str]:
    """Rust files only tests compile: those a parent declares as
    `#[cfg(test)] mod name;`."""
    found: set[str] = set()
    for file in candidates:
        content = lines(code_of(file))
        is_module_root = re.search(r"(^|/)(main|lib|mod)\.rs$", file)
        directory = Path(file).parent if is_module_root else Path(file[:-3])
        for index, line in enumerate(content):
            if not re.match(r"^\s*#\[cfg\(test\)\]", line) or index + 1 >= len(content):
                continue
            declaration = re.match(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;", content[index + 1])
            if declaration:
                found.add(str(directory / f"{declaration.group(1)}.rs"))
                found.add(str(directory / declaration.group(1) / "mod.rs"))
    return found


excluded_test_files = test_only_files()
production = [file for file in candidates if file not in excluded_test_files]
test_lines = {file: rust_test_lines(code_of(file)) for file in production}


def is_test_line(file: str, line: int) -> bool:
    return line in test_lines.get(file, set())


def code_line_count(file: str) -> int:
    """Code lines of a production file: not blank, not comment, not tests."""
    return sum(
        1 for index, line in enumerate(lines(code_of(file))) if line.strip() and not is_test_line(file, index + 1)
    )


sizes = [{"file": file, "lines": code_line_count(file)} for file in production]
production_lines = sum(size["lines"] for size in sizes)

# ── Rule checks ─────────────────────────────────────────────────────────────


def tracked_under(prefixes: list[str], excluded: list[str] | None = None) -> list[str]:
    return sorted(
        file
        for file in tracked
        if file.endswith(".rs") and any(file.startswith(prefix) for prefix in prefixes) and file not in (excluded or [])
    )


def search_code(pattern: str, files: list[str]) -> list[str]:
    """`file:line` of each line of `files` whose code (comments blanked)
    matches `pattern`."""
    expression = re.compile(pattern)
    return [
        f"{file}:{index + 1}"
        for file in files
        if Path(file).exists()
        for index, line in enumerate(lines(code_of(file)))
        if expression.search(line)
    ]


def search_text(pattern: str, files: list[str]) -> list[str]:
    """`file:line` of each line of `files` whose text, comments included,
    matches `pattern`: for markers that live in comments."""
    expression = re.compile(pattern)
    return [
        f"{file}:{index + 1}"
        for file in files
        if Path(file).exists()
        for index, line in enumerate(lines(read(file)))
        if expression.search(line)
    ]


def missing_read_only_flags() -> list[str]:
    code = code_of("src/duckdb_cli.rs")
    return [f'src/duckdb_cli.rs: "{flag}" is not among the arguments' for flag in READ_ONLY_FLAGS if f'"{flag}"' not in code]


def database_crates() -> list[str]:
    alternatives = "|".join(re.escape(crate) for crate in DATABASE_CRATES)
    expression = re.compile(rf"^\s*(\[(?:dev-|build-)?dependencies\.)?({alternatives})\b\s*(=|\])")
    return [f"Cargo.toml:{index + 1}" for index, line in enumerate(lines(read("Cargo.toml"))) if expression.search(line)]


def rule_index_mismatches() -> list[str]:
    """The index in CLAUDE.md against the frontmatter of `.claude/rules/`."""
    index: dict[str, dict] = {}
    for position, line in enumerate(lines(read("CLAUDE.md"))):
        match = re.match(r"^\|\s*\[`([\w-]+\.md)`\]\(\.claude/rules/[\w-]+\.md\)\s*\|[^|]*\|([^|]*)\|", line)
        if match:
            index[match.group(1)] = {"line": position + 1, "scope": match.group(2).strip()}
    files = sorted(path.name for path in Path(".claude/rules").glob("*.md"))
    problems = []
    for file in files:
        entry = index.get(file)
        if entry is None:
            problems.append(f"CLAUDE.md: {file} is missing from the index")
            continue
        frontmatter = re.match(r"^---\n(.*?)\n---\n", read(f".claude/rules/{file}"), flags=re.DOTALL)
        scoped = (
            re.findall(r"^\s*-\s*['\"]?([^'\"\n]+?)['\"]?\s*$", frontmatter.group(1), flags=re.MULTILINE)
            if frontmatter
            else []
        )
        listed = [] if entry["scope"] == "everywhere" else re.findall(r"`([^`]+)`", entry["scope"])
        if sorted(scoped) != sorted(listed):
            problems.append(
                f"CLAUDE.md:{entry['line']}: {file} is listed for {', '.join(listed) or 'everywhere'}, "
                f"its frontmatter says {', '.join(scoped) or 'everywhere'}"
            )
    for file, entry in index.items():
        if file not in files:
            problems.append(f"CLAUDE.md:{entry['line']}: {file} does not exist")
    return problems


@dataclass
class RuleCheck:
    rule: str
    title: str
    find: Callable[[], list[str]]
    # Paths whose change makes the check relevant to a commit even when no
    # site lies in a staged file.
    guards: list[str] = field(default_factory=list)
    sites: list[str] = field(default_factory=list)


RULE_CHECKS = [
    RuleCheck(
        "read-only.md",
        "The CLI's read-only flags",
        missing_read_only_flags,
        guards=["src/duckdb_cli.rs"],
    ),
    RuleCheck("read-only.md", "A database library among the dependencies", database_crates, guards=["Cargo.toml"]),
    RuleCheck(
        "layers.md",
        "The interface reaching the CLI or the runner",
        lambda: search_code(r"\bduckdb_cli\b|\bRunner\b|\.submit\(|\.cancel(_all)?\(", tracked_under(["src/ui/"])),
    ),
    RuleCheck(
        "layers.md",
        "Drawing outside `ui`",
        lambda: search_code(
            r"\bFrame\b|ratatui::widgets|\.render_widget\(|\.render_stateful_widget\(",
            [file for file in tracked_under(["src/"], excluded=["src/main.rs"]) if not file.startswith("src/ui/")],
        ),
    ),
    RuleCheck(
        "layers.md",
        "Colours outside `theme`",
        lambda: search_code(r"\bColor::", tracked_under(["src/"], excluded=["src/theme.rs"])),
    ),
    RuleCheck(
        "layers.md",
        "Printing while the terminal is taken",
        lambda: search_code(r"\b(e?print(ln)?|dbg)!", tracked_under(["src/"], excluded=["src/main.rs"])),
    ),
    RuleCheck(
        "hygiene",
        "`TODO`, `FIXME`, `todo!`, `unimplemented!`",
        lambda: search_text(r"\bTODO\b|\bFIXME\b|\btodo!|\bunimplemented!", tracked_under(["src/", "tests/"])),
    ),
    RuleCheck(
        "documentation.md",
        "The index in CLAUDE.md against the files of `.claude/rules/`",
        rule_index_mismatches,
        guards=["CLAUDE.md", ".claude/rules/"],
    ),
]


def run_rule_checks() -> int:
    for rule_check in RULE_CHECKS:
        rule_check.sites = rule_check.find()
    return sum(len(rule_check.sites) for rule_check in RULE_CHECKS)


def rules_only(files: list[str] | None) -> int:
    run_rule_checks()
    selected = None if files is None else set(files)

    def relevant(rule_check: RuleCheck, site: str) -> bool:
        if selected is None or site.split(":")[0] in selected:
            return True
        return any(file.startswith(guard) for guard in rule_check.guards for file in selected)

    found = [
        f"{rule_check.rule} — {rule_check.title}: {site}"
        for rule_check in RULE_CHECKS
        for site in rule_check.sites
        if relevant(rule_check, site)
    ]
    for violation in found:
        print(violation, file=sys.stderr)
    return 0 if not found else 1


# ── Correctness ─────────────────────────────────────────────────────────────


def rust_tests_with_coverage() -> Check:
    coverage_file = scratch / "rust-coverage.json"

    def summarise(result: CommandResult) -> Check:
        counts = re.findall(r"test result: \w+\. (\d+) passed; (\d+) failed", result.output)
        passed = sum(int(count[0]) for count in counts)
        failed = sum(int(count[1]) for count in counts)
        coverage = (
            rounded(json.loads(coverage_file.read_text())["data"][0]["totals"]["lines"]["percent"])
            if coverage_file.exists()
            else 0
        )
        return Check(
            result.code == 0,
            f"{passed} passed, {failed} failed; line coverage {coverage} %",
            {"coverage": coverage},
        )

    return check(
        "Rust tests, with coverage",
        f"cargo llvm-cov --all-targets --json --summary-only --output-path {coverage_file} "
        r"--ignore-filename-regex '(/tests/|/target/|/\.cargo/)'",
        summarise,
    )


def cargo_diagnostics(output: str) -> list[str]:
    """Compiler diagnostics of a `--message-format=json` cargo run, deduplicated."""
    seen = set()
    for line in lines(output):
        if not line.startswith("{"):
            continue
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if message.get("reason") != "compiler-message":
            continue
        diagnostic = message["message"]
        if diagnostic["level"] not in ("warning", "error") or not diagnostic["spans"]:
            continue
        span = diagnostic["spans"][0]
        seen.add(f"{span['file_name']}:{span['line_start']}: {diagnostic['message']}")
    return sorted(seen)


def diagnostics_check(title: str, command: str, noun: str) -> Check:
    def summarise(result: CommandResult) -> Check:
        diagnostics = cargo_diagnostics(result.output)
        return Check(
            result.code == 0 and not diagnostics, f"{len(diagnostics)} {noun}", {"diagnostics": diagnostics}
        )

    return check(title, command, summarise)


def panic_sites() -> list[str]:
    """`unwrap()` / `expect(` in the code of production Rust, tests left out."""
    return [
        f"{file}:{index + 1}"
        for file in production
        for index, line in enumerate(lines(code_of(file)))
        if re.search(r"\.unwrap\(\)|\.expect\(", line) and not is_test_line(file, index + 1)
    ]


# ── Robustness: consistency gates ───────────────────────────────────────────


def options_against_readme() -> Check:
    """The options `ddb-rs --help` lists against the README's options table."""

    def summarise(result: CommandResult) -> Check:
        if result.code != 0:
            return Check(False, f"`--help` failed (exit {result.code})")
        excluded = {"--help", "--version"}
        offered = set(re.findall(r"^\s+(?:-\w, )?(--[a-z][a-z-]*)", result.output, flags=re.MULTILINE)) - excluded
        documented = set(re.findall(r"^\|\s*`(--[a-z][a-z-]*)", read("README.md"), flags=re.MULTILINE))
        undocumented = sorted(offered - documented)
        stale = sorted(documented - offered)
        return Check(
            not undocumented and not stale,
            f"undocumented: {', '.join(undocumented) or 'none'}; documented, not offered: {', '.join(stale) or 'none'}",
        )

    return check("README options against `--help`", "cargo run --quiet -- --help", summarise)


def consistency_gates() -> list[Check]:
    shell_scripts = [file for file in tracked if file.startswith(".githooks/") or file.endswith(".sh")]
    return [
        # `cargo check --locked` refuses a lock file the manifest would change;
        # `cargo metadata` would need every platform's crates downloaded.
        check(
            "Cargo.lock matches Cargo.toml",
            "cargo check --locked --all-targets --quiet",
            lambda result: Check(result.code == 0, "in step" if result.code == 0 else "out of step"),
        ),
        check(
            "Shell scripts (shellcheck)",
            f"shellcheck {' '.join(shell_scripts)}" if shell_scripts else "true",
            lambda result: Check(
                result.code == 0,
                f"{len(shell_scripts)} scripts clean"
                if result.code == 0
                else f"{len(re.findall(r'SC[0-9]{4}', result.output))} findings",
            ),
        ),
        options_against_readme(),
    ]


# ── Isolation and simplicity: size, complexity, duplication ─────────────────


@dataclass
class FunctionMeasure:
    file: str
    name: str
    start: int
    length: int
    cyclomatic: int


def measure_functions_and_duplication() -> tuple[list[FunctionMeasure], dict]:
    """lizard over production Rust, its tests blanked so line numbers hold:
    each function's code lines and cyclomatic complexity, and the blocks of at
    least `DUPLICATION_MINIMUM_TOKENS` tokens found twice or more."""
    # Imported here so `--rules-only` runs on any Python 3; the dev shell's carries lizard.
    import lizard  # pyright: ignore[reportMissingImports]
    from lizard_ext.lizardduplicate import (  # pyright: ignore[reportMissingImports]
        LizardExtension as DuplicateExtension,
    )

    sys.stderr.write("audit: function length, complexity and duplication (lizard)\n")
    duplicate = DuplicateExtension()
    analyzer = lizard.FileAnalyzer(lizard.get_extensions([duplicate]))
    informations = []
    for file in production:
        source = "\n".join(
            "" if is_test_line(file, index + 1) else line for index, line in enumerate(lines(read(file)))
        )
        informations.append(analyzer.analyze_source_code(file, source))
    informations = list(duplicate.cross_file_process(informations))
    functions = [
        FunctionMeasure(file.filename, function.name, function.start_line, function.nloc, function.cyclomatic_complexity)
        for file in informations
        for function in file.function_list
    ]
    # lizard can report one block once per sample that reaches it.
    distinct = {
        tuple(f"{snippet.file_name}:{snippet.start_line}" for snippet in snippets): snippets[0].end_line
        - snippets[0].start_line
        + 1
        for snippets in duplicate.get_duplicates(DUPLICATION_MINIMUM_TOKENS)
    }
    clones = sorted(
        ({"lines": length, "places": list(places)} for places, length in distinct.items()),
        key=lambda clone: (-clone["lines"], clone["places"][0]),
    )
    percent = rounded((duplicate.duplicate_rate() or 0) * 100)
    ledger.append(
        LedgerEntry(
            "Function length, complexity and duplication",
            "lizard's Python API over every production `.rs` file, tests blanked",
            True,
            f"{len(functions)} functions; {len(clones)} duplicated blocks, {percent} % of tokens",
        )
    )
    return functions, {"percent": percent, "clones": clones}


# ── Readability: formatting, rustdoc, doc references ────────────────────────


def formatting_checks() -> list[Check]:
    toml_files = [file for file in tracked if file.endswith(".toml")]
    nix_files = [file for file in tracked if file.endswith(".nix")]

    def rustfmt(result: CommandResult) -> Check:
        files = sorted({line for line in lines(result.output) if line.endswith(".rs")})
        return Check(result.code == 0, f"{len(files)} files would change", {"files": files})

    def taplo(result: CommandResult) -> Check:
        files = sorted(set(re.findall(r'not properly formatted path="([^"]+)"', result.output)))
        files = [os.path.relpath(file, REPOSITORY) if os.path.isabs(file) else file for file in files]
        return Check(result.code == 0, f"{len(files)} files would change", {"files": files})

    def nixfmt(result: CommandResult) -> Check:
        files = sorted(file for file in nix_files if re.search(rf"^{re.escape(file)}: ", result.output, re.MULTILINE))
        if result.code != 0 and not files:
            files = nix_files
        return Check(result.code == 0, f"{len(files)} files would change", {"files": files})

    return [
        check("rustfmt", "cargo fmt --all -- --check -l", rustfmt),
        check("taplo", f"taplo fmt --check {' '.join(toml_files)}", taplo),
        check("nixfmt", f"nixfmt --check {' '.join(nix_files)}", nixfmt),
    ]


DOCUMENT_ROOTS = ["src/", "tests/", "docs/", "scripts/", ".githooks/", ".claude/", "audit/"]


def broken_doc_references() -> list[str]:
    """Paths the living docs name in backticks or links, starting with a folder
    the repository uses, that resolve to nothing from the repository root.
    Placeholders (`<…>`, `*`, `{…}`) are skipped."""
    documents = [
        "CLAUDE.md",
        "README.md",
        *[file for file in tracked if re.match(r"^\.claude/(rules|skills|agents)/.*\.md$", file)],
        *[file for file in tracked if re.match(r"^docs/.*\.md$", file)],
    ]
    broken = set()
    for document in documents:
        if not Path(document).exists():
            continue
        for index, line in enumerate(lines(read(document))):
            for match in re.finditer(r"`([^`\s]+)`|\]\(([^)\s#]+)", line):
                path = re.sub(r"[),.;]+$", "", re.sub(r"[:#].*$", "", match.group(1) or match.group(2)))
                if not any(path.startswith(root) for root in DOCUMENT_ROOTS):
                    continue
                if re.search(r"[<>*{}$]|\.\.\.", path):
                    continue
                if not Path(path).exists():
                    broken.add(f"{document}:{index + 1}: {path}")
    return sorted(broken)


# ── Advisories (reported, never scored) ─────────────────────────────────────


def advisories(skip: bool) -> dict:
    if skip:
        return {"skipped": True}
    sys.stderr.write("audit: advisories\n")
    result = run("cargo audit --json --quiet")
    try:
        report = json.loads(result.output[result.output.index("{") :])
        return {
            "database": report.get("database", {}).get("last-updated", "unknown"),
            "vulnerabilities": [
                f"{entry['advisory']['id']} {entry['package']['name']} {entry['package']['version']}: "
                f"{entry['advisory']['title']}"
                for entry in report["vulnerabilities"]["list"]
            ],
            "warnings": [
                f"{entry['kind']} {entry['package']['name']} {entry['package']['version']}"
                + (f": {entry['advisory']['id']}" if entry.get("advisory") else "")
                for group in (report.get("warnings") or {}).values()
                for entry in group
            ],
        }
    except (ValueError, KeyError):
        last = [line for line in lines(result.output) if line]
        return {"error": last[-1] if last else f"exit {result.code}"}


# ── Report ──────────────────────────────────────────────────────────────────


def metric_score(metric: dict, value: float) -> float:
    fraction = (value - metric["bad"]) / (metric["good"] - metric["bad"])
    return rounded(min(10, max(0, fraction * 10)))


def signed(value: float) -> str:
    return f"+{rounded(value)}" if value > 0 else f"{rounded(value)}"


def bullet_list(items: list[str], limit: int | None = None) -> str:
    if not items:
        return "_None._"
    shown = items if limit is None else items[:limit]
    text = "\n".join(f"- {item}" for item in shown)
    if limit is not None and len(items) > limit:
        text += f"\n- … and {len(items) - limit} more"
    return text


def escape_pipes(text: str) -> str:
    """`text` safe inside a Markdown table cell."""
    return text.replace("|", "\\|")


def shown_command(command: str) -> str:
    """A ledger command as code, or as prose when it is a description (it holds backticks)."""
    escaped = escape_pipes(command)
    return escaped if "`" in command else f"`{escaped[:160]}`"


def previous_snapshot(snapshot_name: str) -> dict | None:
    names = sorted(
        path.name
        for path in Path("audit").glob("*-audit.json")
        if re.match(r"^\d{4}-\d{2}-\d{2}-audit\.json$", path.name) and path.name < snapshot_name
    )
    return json.loads(Path("audit", names[-1]).read_text()) if names else None


def audit(date: str, skip_advisories: bool) -> None:
    if not os.environ.get("LLVM_PROFDATA") or shutil.which("cargo-llvm-cov") is None:
        sys.exit("audit: run inside the dev shell (direnv / nix develop): coverage needs cargo-llvm-cov and LLVM_PROFDATA")

    rule_violations = run_rule_checks()
    ledger.append(
        LedgerEntry(
            "Rule checks",
            f"{len(RULE_CHECKS)} searches (§ Rule checks)",
            rule_violations == 0,
            f"{rule_violations} violations",
        )
    )

    rust_tests = rust_tests_with_coverage()
    clippy = diagnostics_check(
        "Clippy", "cargo clippy --all-targets --message-format=json --quiet", "warnings or errors"
    )
    panics = panic_sites()
    gates = consistency_gates()

    large_files = sorted(
        (size for size in sizes if size["lines"] > LARGE_FILE_LINES), key=lambda size: (-size["lines"], size["file"])
    )
    functions, duplication = measure_functions_and_duplication()
    long_functions = sorted(
        (function for function in functions if function.length > LONG_FUNCTION_LINES),
        key=lambda function: (-function.length, function.file, function.start),
    )
    complex_functions = sorted(
        (function for function in functions if function.cyclomatic > COMPLEX_FUNCTION_CYCLOMATIC),
        key=lambda function: (-function.cyclomatic, function.file, function.start),
    )

    formatting = formatting_checks()
    unformatted = [file for formatter in formatting for file in formatter.details["files"]]
    rustdoc = diagnostics_check(
        "rustdoc", "cargo doc --no-deps --document-private-items --message-format=json --quiet", "warnings"
    )
    doc_references = broken_doc_references()
    ledger.append(
        LedgerEntry(
            "Paths named in the docs",
            "every rooted path in backticks or links in CLAUDE.md, README.md, `.claude/` rules, skills and agents, `docs/*.md`",
            not doc_references,
            f"{len(doc_references)} do not exist",
        )
    )
    advisory_report = advisories(skip_advisories)

    values = {
        "failing_suites": 0 if rust_tests.passed else 1,
        "clippy_warnings": len(clippy.details["diagnostics"]),
        "panics_per_10k": rounded(len(panics) / production_lines * 10000),
        "rule_violations": rule_violations,
        "rust_line_coverage": rust_tests.details["coverage"],
        "consistency_gates_failing": sum(1 for gate in gates if not gate.passed),
        "large_files_percent": rounded(len(large_files) / len(production) * 100),
        "long_functions_percent": rounded(len(long_functions) / len(functions) * 100),
        "duplicated_tokens_percent": duplication["percent"],
        "complex_functions_percent": rounded(len(complex_functions) / len(functions) * 100),
        "unformatted_files": len(unformatted),
        "rustdoc_warnings": len(rustdoc.details["diagnostics"]),
        "broken_doc_references": len(doc_references),
    }
    metrics = [{**metric, "value": values[metric["key"]], "score": metric_score(metric, values[metric["key"]])} for metric in METRICS]
    dimensions = []
    for dimension in DIMENSIONS:
        own = [metric for metric in metrics if metric["dimension"] == dimension["key"]]
        dimensions.append({**dimension, "score": rounded(sum(metric["score"] for metric in own) / len(own))})
    total = rounded(sum(dimension["weight"] * dimension["score"] for dimension in dimensions) * 10, 1)

    snapshot_name = f"{date}-audit.json"
    previous = previous_snapshot(snapshot_name)
    snapshot = {
        "date": date,
        "commit": commit,
        "branch": branch,
        "clean": not dirty_files,
        "total": total,
        "dimensions": {dimension["key"]: dimension["score"] for dimension in dimensions},
        "metrics": {metric["key"]: {"value": metric["value"], "score": metric["score"]} for metric in metrics},
        "size": {"productionFiles": len(production), "productionRustLines": production_lines},
    }

    def previous_dimension(dimension: dict) -> str:
        if not previous or dimension["key"] not in previous["dimensions"]:
            return "—"
        before = previous["dimensions"][dimension["key"]]
        return f"{before} ({signed(dimension['score'] - before)})"

    def previous_metric(metric: dict) -> str:
        if not previous or metric["key"] not in previous["metrics"]:
            return "—"
        return str(previous["metrics"][metric["key"]]["value"])

    tree_state = (
        f" · **working tree not clean** ({len(dirty_files)} changed paths): the figures describe the files on disk, not the commit"
        if dirty_files
        else " · clean working tree"
    )
    previous_total = (
        f"{previous['total']} % ({signed(total - previous['total'])}), {previous['date']} at `{previous['commit']}`"
        if previous
        else "—"
    )
    if advisory_report.get("skipped"):
        advisory_lines = ["_Skipped (`--skip-advisories`)._"]
    elif "error" in advisory_report:
        advisory_lines = [f"- **cargo audit:** not available — {advisory_report['error']}"]
    else:
        advisory_lines = [
            f"- **cargo audit, database of {advisory_report['database']}:** "
            f"{len(advisory_report['vulnerabilities'])} vulnerabilities, {len(advisory_report['warnings'])} warnings",
            *[f"  - {entry}" for entry in advisory_report["vulnerabilities"] + advisory_report["warnings"]],
        ]

    report = [
        "# ddb-rs — deterministic audit",
        "",
        f"**Date:** {date} · **Commit:** `{commit}` on `{branch}`{tree_state}",
        "",
        f"**Score: {total} %**",
        "",
        "Produced by `scripts/audit.py` (`just audit`). Every figure comes from a command or from lizard's parser; the "
        "thresholds and weights are the script's `METRICS` and `DIMENSIONS` tables. "
        f"Size: {len(production)} production files, {production_lines} code lines of Rust (comments, blank lines and tests excluded).",
        "",
        "## Score",
        "",
        "| Dimension | Weight | Score /10 | Previous |",
        "| --- | --- | --- | --- |",
        *[
            f"| {dimension['title']} | {round(dimension['weight'] * 100)} % | {dimension['score']} | {previous_dimension(dimension)} |"
            for dimension in dimensions
        ],
        f"| **Total** | | **{total} %** | {previous_total} |",
        "",
        "Total = (" + " + ".join(f"{dimension['weight']} × {dimension['score']}" for dimension in dimensions) + ") × 10.",
        "",
        "## Metrics",
        "",
        "A metric scores 10 at its good value or better, 0 at its bad value or worse, linearly between. A dimension scores the mean of its metrics.",
        "",
        "| Dimension | Metric | Value | Good | Bad | Score | Previous value |",
        "| --- | --- | --- | --- | --- | --- | --- |",
        *[
            f"| {metric['dimension']} | {metric['title']} | {metric['value']} | {metric['good']} | {metric['bad']} | {metric['score']} | {previous_metric(metric)} |"
            for metric in metrics
        ],
        "",
        "## Ledger",
        "",
        "| Check | Command | Passed | Result |",
        "| --- | --- | --- | --- |",
        *[
            f"| {entry.title} | {shown_command(entry.command)} | {'yes' if entry.passed else '**no**'} | {escape_pipes(entry.result)} |"
            for entry in ledger
        ],
        "",
        "## Rule checks",
        "",
    ]
    for rule_check in RULE_CHECKS:
        report += [f"### {rule_check.rule} — {rule_check.title}: {len(rule_check.sites)}", "", bullet_list(rule_check.sites, 30), ""]
    report += [
        "## Where the figures come from",
        "",
        f"### Production files over {LARGE_FILE_LINES} code lines: {len(large_files)} of {len(production)}",
        "",
        bullet_list([f"`{size['file']}` — {size['lines']}" for size in large_files]),
        "",
        f"### Functions over {LONG_FUNCTION_LINES} code lines: {len(long_functions)} of {len(functions)}",
        "",
        bullet_list(
            [f"`{function.file}:{function.start}` `{function.name}` — {function.length} code lines" for function in long_functions]
        ),
        "",
        f"### Functions of cyclomatic complexity over {COMPLEX_FUNCTION_CYCLOMATIC}: {len(complex_functions)} of {len(functions)}",
        "",
        bullet_list(
            [f"`{function.file}:{function.start}` `{function.name}` — {function.cyclomatic}" for function in complex_functions]
        ),
        "",
        f"### Duplicated blocks (at least {DUPLICATION_MINIMUM_TOKENS} tokens): {len(duplication['clones'])}",
        "",
        bullet_list(
            [
                f"{clone['lines']} lines: {' and '.join(f'`{place}`' for place in clone['places'])}"
                for clone in duplication["clones"]
            ],
            30,
        ),
        "",
        f"### `unwrap` / `expect` in production Rust: {len(panics)}",
        "",
        bullet_list([f"`{site}`" for site in panics]),
        "",
        f"### Clippy: {len(clippy.details['diagnostics'])}",
        "",
        bullet_list(clippy.details["diagnostics"], 30),
        "",
        f"### rustdoc: {len(rustdoc.details['diagnostics'])}",
        "",
        bullet_list(rustdoc.details["diagnostics"], 30),
        "",
        f"### Unformatted files: {len(unformatted)}",
        "",
        bullet_list([f"`{file}`" for file in unformatted]),
        "",
        f"### Paths named in the docs that do not exist: {len(doc_references)}",
        "",
        bullet_list(doc_references),
        "",
        "## Advisories (not scored)",
        "",
        "They depend on the day's advisory database, not only on the tree, so they are reported here and kept out of the score.",
        "",
        *advisory_lines,
        "",
        "## Not checked mechanically",
        "",
        "No command can tell these apart from correct code, so the score does not cover them; `/audit`'s unscored review reads for them:",
        "",
        "- the read-only boundary read adversarially (`.claude/rules/read-only.md`, the `duckdb-cli-reviewer` agent);",
        "- README.md describing what the explorer does: its views, keys and options (`.claude/rules/documentation.md`);",
        "- each layer keeping to its job beyond what the searches see (`.claude/rules/layers.md`);",
        "- naming, and whether a reader can follow the code.",
        "",
    ]

    Path("audit").mkdir(exist_ok=True)
    Path("audit", f"{date}-audit.md").write_text("\n".join(report), encoding="utf-8")
    Path("audit", snapshot_name).write_text(json.dumps(snapshot, indent=4, ensure_ascii=False) + "\n", encoding="utf-8")
    summary = ", ".join(f"{dimension['key']} {dimension['score']}" for dimension in dimensions)
    previous_note = f"; previous {previous['total']} % on {previous['date']}" if previous else ""
    print(f"audit/{date}-audit.md — {total} % ({summary}){previous_note}")


def main() -> None:
    parser = argparse.ArgumentParser(description="The deterministic audit of ddb-rs (docs/audit.md).")
    parser.add_argument("--date", default=datetime.date.today().isoformat(), help="the report's date, YYYY-MM-DD")
    parser.add_argument("--skip-advisories", action="store_true", help="leave out cargo audit (it needs the network)")
    parser.add_argument("--rules-only", action="store_true", help="run the rule checks alone; exit 1 on a violation")
    parser.add_argument("--files", nargs="*", help="with --rules-only: report only the sites in these files")
    arguments = parser.parse_args()
    try:
        if arguments.rules_only:
            sys.exit(rules_only(arguments.files))
        audit(arguments.date, arguments.skip_advisories)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
