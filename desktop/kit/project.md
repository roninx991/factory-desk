# Project profile

Every factory agent reads this file. Keep it short and true.

## Status: not yet profiled

Factory Desk created this file when it set up the factory in this project.

- **Spec-writer:** inspect the repo on the first job. Find its languages, build and
  test commands, layout and conventions, and put them in the spec's
  "Project profile" section.
- **Builder:** replace this whole section with the real profile, in your worktree,
  so it merges with your code.

## Default stack (only if the repo has no code yet)

- **Language:** Python 3.13, standard library only (nothing to install).
- **Layout:** the application package goes in `app/`. Tests go in `tests/`, which
  holds an empty `__init__.py` and files named `test_*.py`.
- **Test command:** `python -m unittest` (run from the repo root or the worktree root)
- **Style:** PEP 8, type hints on public functions, small modules, and no global state.

## Conventions

- Branches: `factory/<job-id>`. Commits: `<job-id>: <imperative summary>`.
- Every acceptance criterion in a spec has at least one test.
- Don't add a third-party dependency without the spec calling for it. The
  approver escalates new dependencies.
