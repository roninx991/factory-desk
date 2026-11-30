"""JSON-file link store.

File shape: ``{"links": {"<code>": {"url": "<url>", "created": "<ISO-8601 UTC>"}}}``.
Unknown keys (top level or per link) are preserved and ignored, so later jobs can
add fields.
"""

import json
import os
import threading
from collections.abc import Callable
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from app.codes import RESERVED_CODES, new_code

MAX_CODE_ATTEMPTS = 20


class StoreError(Exception):
    """The data file cannot be used."""


class CorruptStoreError(StoreError):
    """The data file exists but is not a valid link store. It is never overwritten."""


def _utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


class LinkStore:
    """Maps short codes to URLs, persisted atomically to a JSON file.

    The file is read once at construction; the instance then owns it. One lock
    covers every read-modify-write, so ``add`` is safe from many threads.
    """

    def __init__(self, path: Path, code_factory: Callable[[], str] = new_code) -> None:
        self._path = Path(path)
        self._tmp_path = self._path.with_name(self._path.name + ".tmp")
        self._new_code = code_factory
        self._lock = threading.Lock()
        self._data = self._load()

    @property
    def path(self) -> Path:
        return self._path

    def _load(self) -> dict[str, Any]:
        try:
            raw = self._path.read_bytes()
        except FileNotFoundError:
            return {"links": {}}
        except OSError as exc:
            raise StoreError(f"cannot read data file {self._path}: {exc}") from exc
        try:
            data = json.loads(raw.decode("utf-8"))
        except (json.JSONDecodeError, UnicodeDecodeError) as exc:
            raise CorruptStoreError(
                f"data file {self._path} is not valid JSON ({exc}); "
                "fix or move it away - it will not be overwritten"
            ) from exc
        if not isinstance(data, dict) or not isinstance(data.get("links"), dict):
            raise CorruptStoreError(
                f'data file {self._path} must be a JSON object with a "links" object; '
                "fix or move it away - it will not be overwritten"
            )
        for code, entry in data["links"].items():
            if not isinstance(entry, dict) or not isinstance(entry.get("url"), str):
                raise CorruptStoreError(
                    f'data file {self._path}: link "{code}" has no string "url"; '
                    "fix or move it away - it will not be overwritten"
                )
        return data

    def _write(self) -> None:
        self._path.parent.mkdir(parents=True, exist_ok=True)
        try:
            with open(self._tmp_path, "w", encoding="utf-8") as fh:
                json.dump(self._data, fh, indent=2, sort_keys=True)
                fh.write("\n")
                fh.flush()
                os.fsync(fh.fileno())
            os.replace(self._tmp_path, self._path)
        except BaseException:
            try:
                self._tmp_path.unlink()
            except OSError:
                pass
            raise

    def add(self, url: str) -> str:
        """Store ``url`` under a fresh code and return the code."""
        with self._lock:
            links = self._data["links"]
            for _ in range(MAX_CODE_ATTEMPTS):
                code = self._new_code()
                if code not in links and code not in RESERVED_CODES:
                    break
            else:
                raise StoreError("could not generate an unused code")
            links[code] = {"url": url, "created": _utc_now()}
            try:
                self._write()
            except BaseException:
                del links[code]
                raise
            return code

    def get(self, code: str) -> str | None:
        """Return the URL for ``code``, or None if unknown."""
        with self._lock:
            entry = self._data["links"].get(code)
            return entry["url"] if entry is not None else None
