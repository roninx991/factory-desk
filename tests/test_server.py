import http.client
import json
import tempfile
import threading
import unittest
from pathlib import Path
from typing import Any

from app.server import MAX_BODY_BYTES, make_server
from app.store import LinkStore

BASE_URL = "https://sho.rt"


class ServerTestCase(unittest.TestCase):
    """Starts a real server on a free port with a temporary data file."""

    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.data_path = Path(tmp.name) / "data" / "links.json"
        self.store = LinkStore(self.data_path)
        # Trailing slash on purpose: short_url must not contain "//".
        self.server = make_server("127.0.0.1", 0, self.store, BASE_URL + "/", quiet=True)
        self.port = self.server.server_address[1]
        thread = threading.Thread(
            target=self.server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True
        )
        thread.start()
        self.addCleanup(thread.join, 5)
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def request(
        self,
        method: str,
        path: str,
        body: bytes | None = None,
        headers: dict[str, str] | None = None,
    ) -> tuple[http.client.HTTPResponse, bytes]:
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        self.addCleanup(conn.close)
        conn.request(method, path, body=body, headers=headers or {})
        resp = conn.getresponse()
        return resp, resp.read()

    def post_json(
        self, payload: Any, content_type: str = "application/json", host: str | None = None
    ) -> tuple[http.client.HTTPResponse, bytes]:
        body = payload if isinstance(payload, bytes) else json.dumps(payload).encode("utf-8")
        headers = {"Content-Type": content_type}
        if host is not None:
            headers["Host"] = host
        return self.request("POST", "/shorten", body, headers)

    def assertJsonError(self, resp: http.client.HTTPResponse, body: bytes, status: int) -> str:
        self.assertEqual(resp.status, status, body)
        self.assertTrue(resp.getheader("Content-Type", "").startswith("application/json"))
        payload = json.loads(body)
        self.assertEqual(set(payload), {"error"})
        self.assertIsInstance(payload["error"], str)
        self.assertTrue(payload["error"])
        return payload["error"]

    def assertNothingStored(self) -> None:
        self.assertFalse(self.data_path.exists(), "a rejected request wrote to the store")
        self.assertEqual(LinkStore(self.data_path).get("anything"), None)

    def shorten(self, url: str) -> str:
        resp, body = self.post_json({"url": url})
        self.assertEqual(resp.status, 201, body)
        return json.loads(body)["code"]


class ShortenTests(ServerTestCase):
    def test_shorten_valid_url(self) -> None:
        for url in ("https://example.com/some/long/path?x=1", "http://example.org"):
            with self.subTest(url=url):
                resp, body = self.post_json({"url": url})
                self.assertEqual(resp.status, 201, body)
                self.assertTrue(resp.getheader("Content-Type").startswith("application/json"))
                payload = json.loads(body)
                self.assertEqual(set(payload), {"code", "short_url"})
                self.assertRegex(payload["code"], r"^[A-Za-z0-9]{7}$")
                self.assertEqual(payload["short_url"], f"{BASE_URL}/{payload['code']}")
                self.assertEqual(LinkStore(self.data_path).get(payload["code"]), url)

    def test_short_url_ignores_host_header(self) -> None:
        resp, body = self.post_json({"url": "https://example.com/"}, host="evil.example")
        self.assertEqual(resp.status, 201)
        self.assertTrue(json.loads(body)["short_url"].startswith(BASE_URL + "/"))

    def test_accepts_json_with_charset(self) -> None:
        resp, _ = self.post_json(
            {"url": "https://example.com/"}, content_type="application/json; charset=utf-8"
        )
        self.assertEqual(resp.status, 201)

    def test_stores_stripped_url(self) -> None:
        code = self.shorten("   https://example.com/x   ")
        self.assertEqual(self.store.get(code), "https://example.com/x")

    def test_rejects_invalid_json(self) -> None:
        for raw in (b"{not json", b"", b"\xff\xfe"):
            with self.subTest(raw=raw):
                resp, body = self.post_json(raw)
                self.assertIn("valid JSON", self.assertJsonError(resp, body, 400))
        self.assertNothingStored()

    def test_rejects_missing_url(self) -> None:
        for payload in ({}, {"link": "https://example.com/"}, ["https://example.com/"], "x"):
            with self.subTest(payload=payload):
                resp, body = self.post_json(payload)
                self.assertIn('"url"', self.assertJsonError(resp, body, 400))
        self.assertNothingStored()

    def test_rejects_non_string_url(self) -> None:
        for value in (None, 42, ["https://example.com/"], {"href": "https://example.com/"}):
            with self.subTest(value=value):
                resp, body = self.post_json({"url": value})
                self.assertIn("string", self.assertJsonError(resp, body, 400))
        self.assertNothingStored()

    def test_rejects_bad_schemes(self) -> None:
        for url in ("javascript:alert(1)", "ftp://example.com/f", "data:text/html,hi"):
            with self.subTest(url=url):
                resp, body = self.post_json({"url": url})
                self.assertIn("http:// or https://", self.assertJsonError(resp, body, 400))
        self.assertNothingStored()

    def test_rejects_missing_host(self) -> None:
        resp, body = self.post_json({"url": "https:///nohost"})
        self.assertIn("host", self.assertJsonError(resp, body, 400))
        self.assertNothingStored()

    def test_rejects_too_long_url(self) -> None:
        url = "https://example.com/" + "a" * 2048
        resp, body = self.post_json({"url": url})
        self.assertIn("2048", self.assertJsonError(resp, body, 400))
        self.assertNothingStored()

    def test_rejects_crlf_in_url(self) -> None:
        for url in ("https://example.com/\r\nSet-Cookie: a=b", "https://example.com/\nx"):
            with self.subTest(url=url):
                resp, body = self.post_json({"url": url})
                self.assertIn("control characters", self.assertJsonError(resp, body, 400))
        self.assertNothingStored()

    def test_rejects_oversized_body(self) -> None:
        payload = json.dumps({"url": "https://example.com/" + "a" * MAX_BODY_BYTES}).encode()
        self.assertGreater(len(payload), MAX_BODY_BYTES)
        resp, body = self.post_json(payload)
        self.assertIn("at most", self.assertJsonError(resp, body, 413))
        self.assertNothingStored()

    def test_rejects_oversized_declared_length_without_reading(self) -> None:
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        self.addCleanup(conn.close)
        conn.putrequest("POST", "/shorten")
        conn.putheader("Content-Type", "application/json")
        conn.putheader("Content-Length", str(10 * 1024 * 1024))
        conn.endheaders()
        resp = conn.getresponse()
        self.assertJsonError(resp, resp.read(), 413)
        self.assertNothingStored()

    def test_rejects_wrong_content_type(self) -> None:
        for ctype in ("text/plain", "application/x-www-form-urlencoded", ""):
            with self.subTest(content_type=ctype):
                resp, body = self.post_json({"url": "https://example.com/"}, content_type=ctype)
                self.assertIn("application/json", self.assertJsonError(resp, body, 415))
        self.assertNothingStored()

    def test_rejects_bad_content_length(self) -> None:
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        self.addCleanup(conn.close)
        conn.putrequest("POST", "/shorten")
        conn.putheader("Content-Type", "application/json")
        conn.putheader("Content-Length", "abc")
        conn.endheaders()
        resp = conn.getresponse()
        self.assertJsonError(resp, resp.read(), 400)
        self.assertNothingStored()

    def test_get_shorten_is_405(self) -> None:
        resp, body = self.request("GET", "/shorten")
        self.assertJsonError(resp, body, 405)
        self.assertEqual(resp.getheader("Allow"), "POST")

    def test_other_methods_on_shorten_are_405(self) -> None:
        for method in ("PUT", "PATCH", "DELETE"):
            with self.subTest(method=method):
                resp, body = self.request(method, "/shorten")
                self.assertJsonError(resp, body, 405)


class RedirectTests(ServerTestCase):
    def test_redirect_known_code(self) -> None:
        url = "https://example.com/a/very/long/path?with=query&and=more#frag"
        code = self.shorten(url)
        resp, body = self.request("GET", f"/{code}")
        self.assertEqual(resp.status, 302)
        self.assertEqual(resp.getheader("Location"), url)
        self.assertEqual(body, b"")

    def test_redirect_ignores_query_string(self) -> None:
        code = self.shorten("https://example.com/")
        resp, _ = self.request("GET", f"/{code}?utm_source=x")
        self.assertEqual(resp.status, 302)
        self.assertEqual(resp.getheader("Location"), "https://example.com/")

    def test_redirect_non_ascii_url(self) -> None:
        code = self.shorten("https://bücher.example/straße")
        resp, _ = self.request("GET", f"/{code}")
        self.assertEqual(resp.status, 302)
        self.assertEqual(resp.getheader("Location"), "https://xn--bcher-kva.example/stra%C3%9Fe")

    def test_redirect_survives_restart(self) -> None:
        code = self.shorten("https://example.com/persisted")
        restarted = make_server("127.0.0.1", 0, LinkStore(self.data_path), BASE_URL, quiet=True)
        thread = threading.Thread(
            target=restarted.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True
        )
        thread.start()
        try:
            conn = http.client.HTTPConnection("127.0.0.1", restarted.server_address[1], timeout=10)
            conn.request("GET", f"/{code}")
            resp = conn.getresponse()
            resp.read()
            conn.close()
            self.assertEqual(resp.status, 302)
            self.assertEqual(resp.getheader("Location"), "https://example.com/persisted")
        finally:
            restarted.shutdown()
            restarted.server_close()
            thread.join(5)

    def test_unknown_code_404(self) -> None:
        self.shorten("https://example.com/")
        resp, body = self.request("GET", "/ZZZZZZ9")
        self.assertEqual(self.assertJsonError(resp, body, 404), "not found")

    def test_malformed_path_404(self) -> None:
        for path in ("/", "/abc", "/abcdefgh", "/abc-def", "/abcdef!", "/abcdefg/", "/a/bcdefg", "/favicon.ico"):
            with self.subTest(path=path):
                resp, body = self.request("GET", path)
                self.assertEqual(self.assertJsonError(resp, body, 404), "not found")

    def test_other_methods_on_code_are_405(self) -> None:
        code = self.shorten("https://example.com/")
        for method in ("POST", "PUT", "PATCH", "DELETE"):
            with self.subTest(method=method):
                headers = {"Content-Type": "application/json"}
                resp, body = self.request(method, f"/{code}", b"{}", headers)
                self.assertJsonError(resp, body, 405)
                self.assertEqual(resp.getheader("Allow"), "GET")

    def test_other_methods_on_unknown_path_are_404(self) -> None:
        resp, body = self.request("POST", "/nope/nope", b"{}", {"Content-Type": "application/json"})
        self.assertJsonError(resp, body, 404)


class CliTests(unittest.TestCase):
    def test_corrupt_data_file_exits_with_error(self) -> None:
        import contextlib
        import io

        from app.__main__ import main

        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "links.json"
            path.write_text("{broken", encoding="utf-8")
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                self.assertEqual(main(["--data", str(path), "--port", "0"]), 2)
            self.assertIn("not valid JSON", stderr.getvalue())
            self.assertEqual(path.read_text(encoding="utf-8"), "{broken")

    def test_parse_args_defaults(self) -> None:
        from app.__main__ import parse_args

        args = parse_args([])
        self.assertEqual((args.host, args.port), ("127.0.0.1", 8000))
        self.assertEqual(args.data, Path("data/links.json"))
        self.assertIsNone(args.base_url)


if __name__ == "__main__":
    unittest.main()
