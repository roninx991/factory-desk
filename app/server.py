"""HTTP API: ``POST /shorten`` and ``GET /<code>``."""

import json
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any
from urllib.parse import urlsplit

from app.codes import is_valid_code
from app.store import LinkStore
from app.validate import validate_url

MAX_BODY_BYTES = 8 * 1024
# A rejected body up to this size is read and discarded so the client sees the
# error response instead of a connection reset; anything larger is not read.
MAX_DRAIN_BYTES = 64 * 1024
SHORTEN_PATH = "/shorten"


class LinkServer(ThreadingHTTPServer):
    """ThreadingHTTPServer that carries the store and base URL for its handlers."""

    daemon_threads = True

    def __init__(
        self,
        address: tuple[str, int],
        store: LinkStore,
        base_url: str,
        quiet: bool = False,
    ) -> None:
        self.store = store
        self.base_url = base_url.rstrip("/")
        self.quiet = quiet
        super().__init__(address, LinkHandler)


class LinkHandler(BaseHTTPRequestHandler):
    server: LinkServer
    server_version = "LinkShortener/1.0"
    timeout = 15  # seconds; stops a slow client from holding a thread forever

    # --- helpers -------------------------------------------------------------

    def log_message(self, format: str, *args: Any) -> None:
        if not self.server.quiet:
            super().log_message(format, *args)

    def _path(self) -> str:
        return urlsplit(self.path).path

    def _send_json(
        self, status: int, payload: dict[str, Any], headers: dict[str, str] | None = None
    ) -> None:
        body = json.dumps(payload).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        if self.close_connection:
            self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def _error(self, status: int, message: str, headers: dict[str, str] | None = None) -> None:
        self._send_json(status, {"error": message}, headers)

    def _route(self) -> str | None:
        """Return "shorten", "code", or None for an unknown path."""
        path = self._path()
        if path == SHORTEN_PATH:
            return "shorten"
        if path.startswith("/") and is_valid_code(path[1:]):
            return "code"
        return None

    def _method_not_allowed_or_404(self) -> None:
        self._skip_unused_body()
        route = self._route()
        if route == "shorten":
            self._error(HTTPStatus.METHOD_NOT_ALLOWED, "method not allowed; use POST", {"Allow": "POST"})
        elif route == "code":
            self._error(HTTPStatus.METHOD_NOT_ALLOWED, "method not allowed; use GET", {"Allow": "GET"})
        else:
            self._error(HTTPStatus.NOT_FOUND, "not found")

    def _discard_body(self, length: int) -> None:
        """Skip an unwanted body and mark the connection for closing."""
        self.close_connection = True
        if length > MAX_DRAIN_BYTES:
            return
        try:
            while length > 0:
                chunk = self.rfile.read(min(length, MAX_BODY_BYTES))
                if not chunk:
                    break
                length -= len(chunk)
        except OSError:
            pass

    def _skip_unused_body(self) -> None:
        """Consume a body the route does not use, so it is not parsed as the next request."""
        if "Transfer-Encoding" in self.headers:
            self._discard_body(MAX_DRAIN_BYTES + 1)  # unknown size: close, don't read
            return
        raw = self.headers.get("Content-Length")
        if raw is None:
            return
        try:
            length = int(raw.strip())
        except ValueError:
            length = -1
        if length < 0:
            self._discard_body(MAX_DRAIN_BYTES + 1)
        elif length > 0:
            self._discard_body(length)

    # --- methods -------------------------------------------------------------

    def do_GET(self) -> None:
        route = self._route()
        if route == "shorten":
            self._method_not_allowed_or_404()
            return
        self._skip_unused_body()
        if route == "code":
            url = self.server.store.get(self._path()[1:])
            if url is not None:
                self.send_response(HTTPStatus.FOUND)
                self.send_header("Location", url)
                self.send_header("Content-Length", "0")
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                return
        self._error(HTTPStatus.NOT_FOUND, "not found")

    def do_POST(self) -> None:
        if self._route() != "shorten":
            self._method_not_allowed_or_404()
            return

        if "chunked" in self.headers.get("Transfer-Encoding", "").lower():
            self.close_connection = True
            self._error(
                HTTPStatus.LENGTH_REQUIRED,
                "chunked bodies are not supported; send Content-Length",
            )
            return
        try:
            length = int(self.headers.get("Content-Length", "0").strip())
            if length < 0:
                raise ValueError
        except ValueError:
            self.close_connection = True
            self._error(HTTPStatus.BAD_REQUEST, "Content-Length must be a non-negative integer")
            return

        media_type = self.headers.get("Content-Type", "").split(";", 1)[0].strip().lower()
        if media_type != "application/json":
            self._discard_body(length)
            self._error(HTTPStatus.UNSUPPORTED_MEDIA_TYPE, "Content-Type must be application/json")
            return
        if length > MAX_BODY_BYTES:
            self._discard_body(length)
            self._error(
                HTTPStatus.REQUEST_ENTITY_TOO_LARGE,
                f"request body must be at most {MAX_BODY_BYTES} bytes",
            )
            return

        body = self.rfile.read(length)
        try:
            payload = json.loads(body.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError):
            self._error(
                HTTPStatus.BAD_REQUEST,
                'body must be valid JSON, e.g. {"url": "https://example.com/"}',
            )
            return
        if not isinstance(payload, dict) or "url" not in payload:
            self._error(HTTPStatus.BAD_REQUEST, 'body must be a JSON object with a "url" field')
            return
        try:
            url = validate_url(payload["url"])
        except ValueError as exc:
            self._error(HTTPStatus.BAD_REQUEST, str(exc))
            return

        code = self.server.store.add(url)
        self._send_json(
            HTTPStatus.CREATED,
            {"code": code, "short_url": f"{self.server.base_url}/{code}"},
        )

    def do_PUT(self) -> None:
        self._method_not_allowed_or_404()

    def do_PATCH(self) -> None:
        self._method_not_allowed_or_404()

    def do_DELETE(self) -> None:
        self._method_not_allowed_or_404()


def make_server(
    host: str, port: int, store: LinkStore, base_url: str, quiet: bool = False
) -> ThreadingHTTPServer:
    """Build (but do not start) the server. ``port=0`` picks a free port."""
    return LinkServer((host, port), store, base_url, quiet=quiet)
