# Project profile

Every factory agent reads this file. Keep it short and true.

## Status: not yet established

The repo was empty when the factory was installed (2026-11-30), so there was no
language, test command, or set of conventions to inspect. Until a job sets up the
real stack, use the default below. **The first job's builder replaces this
section** with the stack it actually set up.

## Default stack

- **Language:** Python 3.13, standard library only (nothing to install).
- **Layout:** the application package goes in `app/`. Tests go in `tests/`, which
  holds an empty `__init__.py` and files named `test_*.py`.
- **Test command:** `python -m unittest` (run from the repo root or the worktree root)
- **Run:** document the run command in the job's build.md ("How to see it").
- **Style:** PEP 8, type hints on public functions, small modules, and no global state.
- **Web UI (if any):** server-rendered HTML or a single static page with no
  build step and no CDN dependencies.

## Conventions

- Branches: `factory/<job-id>`. Commits: `<job-id>: <imperative summary>`.
- Every acceptance criterion in a spec has at least one test.
- Don't add a third-party dependency without the spec calling for it. The
  approver escalates new dependencies.
