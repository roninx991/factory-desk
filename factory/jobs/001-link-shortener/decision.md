APPROVE
Reason: Four PASS reviews, all 9 ACs have evidence, 45 tests green, in scope, stdlib only, no high-risk changes.

## Rationale
- **Reviews:** round-1 is the only round. It has four PASS verdicts (code, security, UI, UX) with no findings, only minor suggestions. There is no rework.md.
- **Acceptance criteria:** each one has evidence.
  - AC1 through AC7 are covered by the tests the spec names, and all of them exist in `tests/` and pass. The AC4 rejection tests each assert that nothing was stored. AC6 checks that the corrupt file's bytes are unchanged across 6 kinds of corruption. AC7 uses 20 threads behind a barrier.
  - AC8: I ran `python -m unittest` in `.worktrees/001-link-shortener` (Python 3.13.14) and got `Ran 45 tests ... OK`. I also ran `python -m app` myself on port 8799, because 8000 is taken. POST /shorten returned 201 with `short_url` built from the base URL, GET /<code> returned 302 with the right `Location`, and the data file had the documented shape. I then stopped the server.
  - AC9: the code reviewer confirmed it, and the diff shows the "Stack" section replacing "Status: not yet established" and "Default stack".
- **Tests:** they pass. The worktree is clean and its HEAD (`36c23d8`) is the tip of `factory/001-link-shortener`.
- **Scope:** the diff touches only the files listed in the spec: `app/*`, `tests/*`, `.gitignore` (adds `data/`) and `factory/project.md`. It adds nothing that the spec puts out of scope (no HTML page, stats, custom codes, auth or dedupe). The extras stay within the spec's intent:
  - `RESERVED_CODES` stops the store from handing out the code `shorten`, which would shadow the route.
  - Chunked requests get 411.
  - Non-ASCII URLs are converted to ASCII so the `Location` header always encodes.
- **High-risk changes:** none.
  - No new dependencies; it uses only the standard library and adds no `requirements.txt`.
  - No auth, crypto or permission logic. `secrets` is only used to pick random codes.
  - No migrations or deletions. The only unlink removes the store's own `.tmp` file after a failed write.
  - No CI, build or deploy config, no secrets, and nothing under `.claude/`.
  - `factory/project.md` changed, but the spec requires this edit and project.md itself says the first builder should make it. The change only describes the stack. The Conventions section, including the dependency rule, is unchanged. No factory machinery (agents, board, dashboard) was touched.

## Follow-ups (not blocking)
- The security review found that a deeply nested JSON body under 8 KiB (`"[" * 8000`) raises an uncaught `RecursionError`. The client sees a dropped connection instead of a 400. Add `RecursionError` to the caught exceptions and add a test.
- Parse `Content-Length` strictly: accept only `^[0-9]+$` and reject duplicate headers. This matters before the app ever runs behind a proxy.
- HEAD requests get the stdlib default 501.
