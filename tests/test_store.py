import json
import re
import tempfile
import threading
import unittest
from pathlib import Path

from app.store import CorruptStoreError, LinkStore, StoreError

CODE_RE = re.compile(r"[A-Za-z0-9]{7}")
ISO_UTC_RE = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")


class StoreTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.dir = Path(self._tmp.name)
        self.path = self.dir / "links.json"

    def test_add_and_get(self) -> None:
        store = LinkStore(self.path)
        code = store.add("https://example.com/")
        self.assertRegex(code, CODE_RE)
        self.assertEqual(store.get(code), "https://example.com/")
        self.assertIsNone(store.get("zzzzzzz"))

    def test_persists_across_instances(self) -> None:
        first = LinkStore(self.path)
        a = first.add("https://example.com/a")
        b = first.add("http://example.org/b?x=1")

        second = LinkStore(self.path)
        self.assertEqual(second.get(a), "https://example.com/a")
        self.assertEqual(second.get(b), "http://example.org/b?x=1")

        data = json.loads(self.path.read_text(encoding="utf-8"))
        self.assertEqual(set(data), {"links"})
        self.assertEqual(set(data["links"]), {a, b})
        for code, entry in data["links"].items():
            self.assertEqual(set(entry), {"url", "created"})
            self.assertRegex(entry["created"], ISO_UTC_RE)
        self.assertEqual(data["links"][a]["url"], "https://example.com/a")
        self.assertFalse(self.path.with_name("links.json.tmp").exists())

    def test_unknown_keys_are_preserved(self) -> None:
        self.path.write_text(
            json.dumps(
                {
                    "version": 2,
                    "links": {"abcDEF1": {"url": "https://x.example/", "created": "t", "clicks": 5}},
                }
            ),
            encoding="utf-8",
        )
        store = LinkStore(self.path)
        self.assertEqual(store.get("abcDEF1"), "https://x.example/")
        store.add("https://y.example/")
        data = json.loads(self.path.read_text(encoding="utf-8"))
        self.assertEqual(data["version"], 2)
        self.assertEqual(data["links"]["abcDEF1"]["clicks"], 5)

    def test_missing_file_starts_empty(self) -> None:
        path = self.dir / "nested" / "deeper" / "links.json"
        store = LinkStore(path)
        self.assertIsNone(store.get("abcdefg"))
        self.assertFalse(path.exists())  # nothing written until the first add
        code = store.add("https://example.com/")
        self.assertTrue(path.exists())
        self.assertEqual(LinkStore(path).get(code), "https://example.com/")

    def test_corrupt_file_not_overwritten(self) -> None:
        cases = {
            "bad json": b'{"links": {',
            "not an object": b"[1, 2, 3]",
            "links missing": b'{"other": {}}',
            "links wrong type": b'{"links": []}',
            "entry without url": b'{"links": {"abcdefg": {"created": "x"}}}',
            "not utf-8": b"\xff\xfe\x00garbage",
        }
        for name, content in cases.items():
            with self.subTest(case=name):
                self.path.write_bytes(content)
                with self.assertRaises(CorruptStoreError) as ctx:
                    LinkStore(self.path)
                message = str(ctx.exception)
                self.assertIn(str(self.path), message)
                self.assertIn("will not be overwritten", message)
                self.assertEqual(self.path.read_bytes(), content)
                self.assertIsInstance(ctx.exception, StoreError)

    def test_concurrent_adds(self) -> None:
        store = LinkStore(self.path)
        n = 20
        codes: list[str] = [""] * n
        errors: list[BaseException] = []
        barrier = threading.Barrier(n)

        def worker(i: int) -> None:
            try:
                barrier.wait()
                codes[i] = store.add(f"https://example.com/{i}")
            except BaseException as exc:  # pragma: no cover - reported below
                errors.append(exc)

        threads = [threading.Thread(target=worker, args=(i,)) for i in range(n)]
        for t in threads:
            t.start()
        for t in threads:
            t.join(timeout=30)

        self.assertEqual(errors, [])
        self.assertEqual(len(set(codes)), n)
        data = json.loads(self.path.read_text(encoding="utf-8"))
        self.assertEqual(set(data["links"]), set(codes))
        reloaded = LinkStore(self.path)
        for i, code in enumerate(codes):
            self.assertEqual(reloaded.get(code), f"https://example.com/{i}")

    def test_retries_on_collision_and_reserved_code(self) -> None:
        sequence = iter(["AAAAAAA", "AAAAAAA", "shorten", "BBBBBBB"])
        store = LinkStore(self.path, code_factory=lambda: next(sequence))
        self.assertEqual(store.add("https://one.example/"), "AAAAAAA")
        self.assertEqual(store.add("https://two.example/"), "BBBBBBB")
        self.assertEqual(store.get("AAAAAAA"), "https://one.example/")

    def test_gives_up_after_repeated_collisions(self) -> None:
        store = LinkStore(self.path, code_factory=lambda: "AAAAAAA")
        store.add("https://one.example/")
        with self.assertRaises(StoreError):
            store.add("https://two.example/")
        data = json.loads(self.path.read_text(encoding="utf-8"))
        self.assertEqual(list(data["links"]), ["AAAAAAA"])


class CodesTests(unittest.TestCase):
    def test_new_code_shape(self) -> None:
        from app.codes import new_code

        codes = {new_code() for _ in range(200)}
        for code in codes:
            self.assertRegex(code, CODE_RE)
            self.assertEqual(len(code), 7)
        self.assertGreater(len(codes), 190)


if __name__ == "__main__":
    unittest.main()
