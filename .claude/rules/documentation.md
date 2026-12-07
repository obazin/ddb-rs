# Documentation

## Mandatory

- A doc comment, a module header or a `docs/*.md` page answers three questions: what it is, why it exists, how it is used. It describes the present, concisely.
- README.md describes what a user meets: the views, every key `?` lists, every option of `--help`. A change to any of them updates README.md in the same commit (`just audit` compares the options with `--help`).
- A decision's history goes to commit messages or `audit/` decision records.
- Markdown paragraphs are one line each; newlines only where they mean something (headings, lists, code blocks).
- A path named in a doc exists (`just audit` checks).
- The rule index in CLAUDE.md matches the files of `.claude/rules/` and their `paths` (the pre-commit hook checks).

## Forbidden

- Narrating the past in living docs: "used to be", "was renamed from", "we considered X".
- Summarising code in CLAUDE.md or in a rule file.
- Hard-wrapping Markdown at a column.
