# Project profile

Every factory agent reads this file. Keep it short and true.

## Stack (established by job 001-link-shortener)

A link shortener HTTP service.

- **Language:** Python 3.13, standard library only. There is nothing to install
  and no `requirements.txt`.
- **Layout:**
  - `app/`: the package. `codes.py` makes short codes, `validate.py` checks URLs,
    `store.py` holds `LinkStore` (the JSON file store), `server.py` has
    `make_server(...)` and the request handler, and `__main__.py` is the CLI.
  - `tests/`: an empty `__init__.py` plus `test_*.py` files, one per module.
- **Test command:** `python -m unittest`, run from the repo root or the worktree
  root.
- **Run:** `python -m app [--host 127.0.0.1] [--port 8000] [--data data/links.json] [--base-url http://127.0.0.1:8000]`.
  Runtime data lives in `data/`, which is gitignored.
- **HTTP:** `http.server.ThreadingHTTPServer`. Handlers reach shared objects
  through `self.server` (`LinkServer.store`, `.base_url`); there is no
  module-level state. Errors are JSON `{"error": "<what to fix>"}`. Server tests
  start `make_server(..., port=0, quiet=True)` in a thread and talk to it with
  `http.client`.
- **Data contracts:**
  - The data file is `{"links": {"<code>": {"url": ..., "created": "<ISO-8601 UTC>"}}}`.
    Readers must ignore unknown keys, and the store preserves them.
  - Codes are 7 characters from `[A-Za-z0-9]` (`app.codes`). Names of routes with
    the same shape (such as `shorten`) go in `RESERVED_CODES`.
  - Writes are atomic (write `.tmp`, then `os.replace`) under one lock. A corrupt
    file raises `CorruptStoreError` and is never overwritten.
- **Style:** PEP 8, type hints on public functions, small modules, and no global
  state.
- **Web UI (if any):** server-rendered HTML or a single static page with no build
  step and no CDN dependencies.

## Conventions

- Branches: `factory/<job-id>`. Commits: `<job-id>: <imperative summary>`.
- Every acceptance criterion in a spec has at least one test.
- Don't add a third-party dependency without the spec calling for it. The
  approver escalates new dependencies.
