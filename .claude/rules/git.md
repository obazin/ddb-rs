# Git

## Mandatory

- Work on a branch from `main`; an issue's branch is `issue-<number>-<short-slug>`.
- A commit title is `type(domain): summary`, the type one of `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `chore`, `style`, `spike`, the domain the area changed (`cli`, `catalog`, `sql`, `runner`, `ui`, `keys`, `audit`, `nix`, …), and the issue number when there is one: `fix(sql): quote a sort column holding a double quote (#12)`.
- Before a branch is merged, its history is squashed into themed commits.
- A branch reaches `main` by fast-forward.

## Forbidden

- A title that names the process instead of the change: `address review findings`, `fix stuff`, `wip`.
- Committing to `main` directly, or a merge commit.
- Pushing, force-pushing or rewriting published history unless the user asked for it.
