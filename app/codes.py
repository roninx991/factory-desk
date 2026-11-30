"""Short-code generation."""

import re
import secrets
import string

CODE_LENGTH = 7
ALPHABET = string.ascii_letters + string.digits
CODE_RE = re.compile(r"[A-Za-z0-9]{7}")

# Codes that would shadow a route of the same shape (``/shorten`` is 7 letters).
RESERVED_CODES = frozenset({"shorten"})


def new_code() -> str:
    """Return a random 7-character code from ``[A-Za-z0-9]``."""
    return "".join(secrets.choice(ALPHABET) for _ in range(CODE_LENGTH))


def is_valid_code(code: str) -> bool:
    """Return True if ``code`` has the short-code shape."""
    return CODE_RE.fullmatch(code) is not None
