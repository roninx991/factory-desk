import unittest

from app.validate import MAX_URL_LENGTH, validate_url


class ValidateUrlTests(unittest.TestCase):
    def assertRejected(self, value: object, fragment: str) -> None:
        with self.assertRaises(ValueError) as ctx:
            validate_url(value)
        self.assertIn(fragment, str(ctx.exception))

    def test_accepts_http_and_https(self) -> None:
        self.assertEqual(validate_url("http://example.com"), "http://example.com")
        self.assertEqual(
            validate_url("https://example.com/a/b?q=1#frag"), "https://example.com/a/b?q=1#frag"
        )
        self.assertEqual(validate_url("HTTPS://Example.com/"), "HTTPS://Example.com/")
        self.assertEqual(validate_url("http://127.0.0.1:8080/x"), "http://127.0.0.1:8080/x")
        self.assertEqual(validate_url("http://[::1]:8080/x"), "http://[::1]:8080/x")

    def test_strips_surrounding_whitespace(self) -> None:
        self.assertEqual(validate_url("  https://example.com/  \n"), "https://example.com/")

    def test_rejects_disallowed_schemes(self) -> None:
        for url in (
            "javascript:alert(1)",
            "JavaScript://example.com/%0Aalert(1)",
            "ftp://example.com/file",
            "data:text/html,<script>alert(1)</script>",
            "file:///etc/passwd",
            "example.com",
            "//example.com/path",
        ):
            with self.subTest(url=url):
                self.assertRejected(url, "http:// or https://")

    def test_rejects_missing_host(self) -> None:
        for url in ("http://", "https:///path", "http://:80/", "https://user@/x"):
            with self.subTest(url=url):
                self.assertRejected(url, "host")

    def test_rejects_too_long(self) -> None:
        prefix = "https://example.com/"
        ok = prefix + "a" * (MAX_URL_LENGTH - len(prefix))
        self.assertEqual(validate_url(ok), ok)
        self.assertRejected(ok + "a", f"at most {MAX_URL_LENGTH}")

    def test_rejects_control_characters(self) -> None:
        for url in (
            "https://example.com/\r\nSet-Cookie: x=1",
            "https://example.com/a\nb",
            "https://example.com/a\rb",
            "https://exa\tmple.com/",
            "https://example.com/\x00",
            "https://example.com/\x7f",
        ):
            with self.subTest(url=url):
                self.assertRejected(url, "control characters")

    def test_rejects_empty_and_non_string(self) -> None:
        self.assertRejected("   ", "must not be empty")
        self.assertRejected(None, "must be a string")
        self.assertRejected(123, "must be a string")
        self.assertRejected(["https://example.com"], "must be a string")

    def test_rejects_malformed(self) -> None:
        self.assertRejected("http://[::1/", "well-formed")
        self.assertRejected("http://example.com:99999/", "well-formed")
        self.assertRejected("http://example.com:abc/", "well-formed")

    def test_non_ascii_is_encoded_for_location_header(self) -> None:
        url = validate_url("https://bücher.example/straße?q=ü")
        self.assertTrue(url.isascii())
        self.assertEqual(url, "https://xn--bcher-kva.example/stra%C3%9Fe?q=%C3%BC")
        # Already-encoded input is left alone.
        self.assertEqual(validate_url(url), url)


if __name__ == "__main__":
    unittest.main()
