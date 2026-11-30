# 001-link-shortener: Link shortener core

## Goal
Someone with a long URL can POST it to the service and get back a short code. Visiting `/<code>` redirects them to the original URL. Links are stored in a JSON file, so they still work after a restart. This job also sets up the project's stack, which later backlog items build on.

## Scope
- In: `POST /shorten` (JSON body), `GET /<code>` redirect, a JSON-file store, URL validation, a CLI entry point, tests, and replacing the "not yet established" section of `factory/project.md`.
- Out: HTML home page, rate limiting, click stats, custom or vanity codes, deleting or editing links, authentication, deduplicating repeated URLs.

## Design notes
- **Stack:** the project.md default, because nothing is established yet: Python 3.13, standard library only (`http.server.ThreadingHTTPServer`, `json`, `secrets`, `urllib.parse`, `threading`). No dependencies.
- **Files:**
  - `app/__init__.py`
  - `app/store.py`: `LinkStore(path: Path)` with `add(url: str) -> str`, `get(code: str) -> str | None`. It takes a `threading.Lock` around read-modify-write. It writes atomically: write to `<path>.tmp`, then `os.replace`. If the file is missing, the store starts empty and creates the parent directory on the first write. If the file is corrupt, it raises a clear error at startup and never overwrites the file.
  - `app/codes.py`: `new_code() -> str` returns 7 characters from `[A-Za-z0-9]` via `secrets.choice`. The store retries on a collision.
  - `app/validate.py`: `validate_url(s) -> str` raises `ValueError` with a human-readable message.
  - `app/server.py`: `make_server(host, port, store, base_url) -> ThreadingHTTPServer`. The handler reaches the store through `self.server`, so there is no module-level global state.
  - `app/__main__.py`: `python -m app [--host 127.0.0.1] [--port 8000] [--data data/links.json] [--base-url http://127.0.0.1:8000]`
  - `tests/__init__.py`, `tests/test_store.py`, `tests/test_validate.py`, `tests/test_server.py`
  - Add `data/` to `.gitignore`.
- **File shape:** `{"links": {"<code>": {"url": "<url>", "created": "<ISO-8601 UTC>"}}}`
- **API:**
  - `POST /shorten`, `Content-Type: application/json`, body `{"url": "https://..."}` returns **201** `{"code": "aB3x9Qz", "short_url": "<base_url>/aB3x9Qz"}`.
  - Errors are JSON `{"error": "<message>"}`:
    - 400 for invalid JSON, a missing or non-string `url`, or a URL that fails validation
    - 413 for a body over 8 KiB
    - 415 for a non-JSON content type
  - `GET /<code>`, where the code matches `^[A-Za-z0-9]{7}$`, returns **302** with `Location: <url>`. An unknown code or any other path returns **404** with JSON `{"error": "not found"}`.
  - Other methods on known paths return 405.
- **Validation:** strip whitespace. The scheme must be `http` or `https`, the netloc must be non-empty, the URL is at most 2048 characters, and it contains no control characters (CR, LF, etc.).
- `short_url` uses the configured `--base-url`, never the request `Host` header.
- **Server tests:** start `make_server(..., port=0)` in a thread with a temporary data file. Use `http.client`, which does not follow redirects, so the tests can assert the 302 and `Location`.
- **Builder:** replace the "Status: not yet established" and "Default stack" sections of `factory/project.md` with the stack actually set up, including the run command `python -m app`.

## Acceptance criteria
- [ ] AC1: POST /shorten with a valid http(s) URL returns 201 and JSON with a 7-char alphanumeric `code` and a `short_url` equal to `<base_url>/<code>`. Proven by: `tests.test_server.ShortenTests.test_shorten_valid_url`
- [ ] AC2: GET /<code> for a stored code returns 302 with `Location` equal to the original URL. Proven by: `tests.test_server.RedirectTests.test_redirect_known_code`
- [ ] AC3: GET for an unknown code, or a path that is not a valid code, returns 404 with a JSON error. Proven by: `tests.test_server.RedirectTests.test_unknown_code_404`, `test_malformed_path_404`
- [ ] AC4: Invalid input is rejected with a clear JSON `error`, and nothing is stored:
  - 400 for bad JSON, a missing `url`, the schemes `javascript:`, `ftp:`, and `data:`, no host, more than 2048 characters, or CR/LF in the URL
  - 413 for an oversized body
  - 415 for the wrong content type

  Proven by: `tests.test_validate`, `tests.test_server.ShortenTests.test_rejects_*`
- [ ] AC5: Links persist. A new `LinkStore` on the same file resolves codes created earlier, and the file matches the documented shape. Proven by: `tests.test_store.StoreTests.test_persists_across_instances`
- [ ] AC6: A corrupt data file raises a clear error and is left unchanged. A missing file starts an empty store. Proven by: `tests.test_store.StoreTests.test_corrupt_file_not_overwritten`, `test_missing_file_starts_empty`
- [ ] AC7: Concurrent `add` calls (for example, 20 threads) each return a distinct code, and every code is present in the file afterwards. Proven by: `tests.test_store.StoreTests.test_concurrent_adds`
- [ ] AC8: The full suite passes with `python -m unittest` from the repo root, and `python -m app --port 8000` serves the API. Proven by: `python -m unittest`, plus the run steps in build.md
- [ ] AC9: `factory/project.md` describes the established stack, test command, and run command. Proven by: reviewer inspection

## Risks
- **Security:**
  - A shortener is an open redirect by nature. The scheme allowlist blocks `javascript:` and `data:`.
  - Rejecting CR/LF prevents header injection in `Location`.
  - The body-size cap prevents memory abuse.
  - Codes come from `secrets`, not `random`.
  - `short_url` must not trust `Host`.
  - The data file path comes from the CLI only, never from requests.
- **Data safety:** writes must be atomic, and a corrupt file must never be silently replaced with an empty one.
- **Concurrency:** ThreadingHTTPServer runs handlers concurrently, so the store lock must cover the whole read-modify-write.
- **Compatibility:** the JSON file shape and the 7-char code format become contracts for the click-stats and home-page jobs. Click stats will probably add fields under each code, so readers should ignore unknown keys.
- **UX:** error messages should say what to fix, for example "url must start with http:// or https://".

## Later
- Home page form, which may also need `application/x-www-form-urlencoded` support on `/shorten`.
- Rate limiting per IP (429).
- Click counts and a `/stats/<code>` page.
- Optional dedupe of repeated URLs, custom codes, and link expiry.
