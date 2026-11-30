VERDICT: PASS

## Summary
All nine acceptance criteria are implemented and covered by named tests. `python -m unittest` in the worktree gave `Ran 45 tests` / `OK`.

## Acceptance criteria
- AC1 ✅ `test_shorten_valid_url` exists and passes. `short_url` is built from the configured base URL, not the Host header.
- AC2 ✅ `test_redirect_known_code` passes. The 302 carries `Location`.
- AC3 ✅ `test_unknown_code_404` and `test_malformed_path_404` pass. The 404 body is JSON.
- AC4 ✅ All `test_rejects_*` tests (server and validate) pass. Control characters are rejected before `urlsplit` parses the URL, so CR/LF can't be dropped silently. The 413 and 415 paths are in the code.
- AC5 ✅ `test_persists_across_instances` passes.
- AC6 ✅ `test_corrupt_file_not_overwritten` and `test_missing_file_starts_empty` pass. The corrupt-file path raises before any write.
- AC7 ✅ `test_concurrent_adds` passes. One lock covers code selection, the insert and the atomic write, and an insert is rolled back if the write fails.
- AC8 ✅ The suite is green. The `python -m app` entry point and the CLI error path are covered by `CliTests`. I did not start the server myself.
- AC9 ✅ `factory/project.md` in the worktree now describes the stack, test command, run command and data contracts.

## Findings
None.

## Suggestions
- [minor] HEAD requests get the stdlib default 501. Add a HEAD handler or a 405 in a later job.
- [minor] `LinkStore.get` takes the lock, so the redirect path is serialized. This is fine at this scale.
- [minor] `add` catches `BaseException` to roll back. That is correct, but `except Exception` plus `finally` semantics would be easier to read.
