# 001-link-shortener: build log

## Initial build
- Changes (worktree `.worktrees/001-link-shortener`, commit `36c23d8`):
  - `app/codes.py`: `new_code()` builds 7 characters from `[A-Za-z0-9]` with `secrets.choice`. Also adds `is_valid_code()` and `RESERVED_CODES = {"shorten"}`. The route `/shorten` has the same 7-letter shape as a code, so the store never hands out that code.
  - `app/validate.py`: `validate_url()` runs these checks in order:
    - It strips whitespace and rejects empty or non-string input.
    - It enforces the 2048-character limit.
    - It rejects control characters (C0, DEL, C1) **before** parsing, because `urlsplit` silently drops CR, LF and TAB.
    - It rejects bad syntax or ports, anything other than `http`/`https`, and a missing host.
    - A non-ASCII URL is converted to ASCII: the host is IDNA-encoded and the rest is percent-encoded, so the `Location` header can always be encoded. Without this, `http.server` would hit an encoding error and drop the connection.
  - `app/store.py`: `LinkStore(path, code_factory=new_code)`.
    - It reads the file once at startup. A missing file gives an empty store, and the parent directory is created on the first write.
    - A corrupt file raises `CorruptStoreError(StoreError)`, naming the path and saying it will not be overwritten. This covers bad JSON, non-UTF-8 bytes, the wrong top-level shape, and an entry with no string `url`.
    - `add` holds one lock across code selection, the in-memory insert and the atomic write (`<path>.tmp`, fsync, `os.replace`). It retries on a collision or a reserved code, up to 20 tries. If the write fails, it rolls back the in-memory insert.
    - Unknown keys are preserved, at the top level and per link.
  - `app/server.py`: `make_server(host, port, store, base_url, quiet=False)` returns a `LinkServer(ThreadingHTTPServer)`. The store and base URL live on the server instance, which the handler reaches through `self.server`.
    - `POST /shorten` checks, in order:
      - chunked transfer encoding gets 411
      - a bad `Content-Length` gets 400
      - a content type other than `application/json` (parameters such as charset are allowed) gets 415
      - a body over 8 KiB gets 413
      - invalid JSON or UTF-8 gets 400
      - a body that is not an object or has no `url` gets 400
      - a URL that fails validation gets 400
      - a valid request gets 201
    - `GET /<code>` returns 302 with `Location` and `Cache-Control: no-store`. The query string is ignored.
    - Unknown paths get 404 `{"error": "not found"}`. PUT, PATCH and DELETE on `/shorten` get 405 with `Allow: POST`. POST, PUT, PATCH and DELETE on `/<code>` get 405 with `Allow: GET`.
    - The handler reads and discards a body it does not use, up to 64 KiB, before it responds. Larger bodies are not read, and the connection is closed. Without this, Windows reset the connection before the client could read the 405 or 413; this showed up as a flaky test.
    - `short_url` always uses the configured base URL, with any trailing slash stripped. The handler socket timeout is 15 s.
  - `app/__main__.py`: `python -m app [--host] [--port] [--data] [--base-url]`. The default base URL is `http://<host>:<port>`. A corrupt or unreadable data file prints `error: ...` and exits with code 2.
  - Tests: `tests/__init__.py`, `tests/test_validate.py`, `tests/test_store.py` (which also holds `CodesTests`) and `tests/test_server.py` (which also holds `CliTests`).
  - `.gitignore`: added `data/`.
  - `factory/project.md` (in the worktree): replaced the "Status: not yet established" and "Default stack" sections with a "Stack" section. It covers the layout, test command, run command, HTTP conventions and data contracts.
- Acceptance criteria:
  - AC1 ✅ `tests.test_server.ShortenTests.test_shorten_valid_url` (also `test_short_url_ignores_host_header`)
  - AC2 ✅ `tests.test_server.RedirectTests.test_redirect_known_code` (also `test_redirect_survives_restart`, `test_redirect_non_ascii_url`)
  - AC3 ✅ `tests.test_server.RedirectTests.test_unknown_code_404`, `test_malformed_path_404`
  - AC4 ✅ `tests.test_validate.*` and `tests.test_server.ShortenTests.test_rejects_*`:
    - `invalid_json`, `missing_url`, `non_string_url`
    - `bad_schemes` (javascript, ftp, data)
    - `missing_host`, `too_long_url`, `crlf_in_url`
    - `oversized_body`, `oversized_declared_length_without_reading`
    - `wrong_content_type`, `bad_content_length`

    Each of these asserts that nothing was written to the store.
  - AC5 ✅ `tests.test_store.StoreTests.test_persists_across_instances`, which checks the exact file shape and ISO-8601 UTC `created`. Also `test_unknown_keys_are_preserved`.
  - AC6 ✅ `tests.test_store.StoreTests.test_corrupt_file_not_overwritten` (6 kinds of corruption, file bytes unchanged) and `test_missing_file_starts_empty`. Also `tests.test_server.CliTests.test_corrupt_data_file_exits_with_error`.
  - AC7 ✅ `tests.test_store.StoreTests.test_concurrent_adds`: 20 threads behind a barrier, with distinct codes, all of them in the file and resolvable after a reload. Also `test_retries_on_collision_and_reserved_code`.
  - AC8 ✅ `python -m unittest` is green, and the server was smoke-tested with curl (see below).
  - AC9 ✅ `factory/project.md` in the worktree, for reviewer inspection.
- Tests: `python -m unittest` (worktree root) → `Ran 45 tests in 2.050s` / `OK`. I ran it 40 times in a row with no failures, after fixing the connection-reset flake described above.
- How to see it (from the worktree root `D:\Projects\Personal\AI\.worktrees\001-link-shortener`):
  ```sh
  python -m unittest
  python -m app --port 8000            # data goes to data/links.json
  curl -s -X POST -H 'Content-Type: application/json' -d '{"url":"https://example.com/hello"}' http://127.0.0.1:8000/shorten
  # -> {"code": "0SDPd8s", "short_url": "http://127.0.0.1:8000/0SDPd8s"}
  curl -si http://127.0.0.1:8000/<code>      # -> HTTP/1.0 302 Found, Location: https://example.com/hello
  curl -s -X POST -H 'Content-Type: application/json' -d '{"url":"javascript:alert(1)"}' http://127.0.0.1:8000/shorten
  # -> {"error": "url must start with http:// or https://"}
  ```
  Note: on this machine another process (`python -m http.server 8000`) was already listening on 127.0.0.1:8000. I left it alone and ran the smoke test with `--port 8765`. Use any free port with `--port` if 8000 is taken.
