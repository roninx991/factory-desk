"""URL validation for submitted links."""

from urllib.parse import quote, urlsplit, urlunsplit

MAX_URL_LENGTH = 2048
ALLOWED_SCHEMES = ("http", "https")

# Printable ASCII is left untouched; only non-ASCII characters get percent-encoded.
_ASCII_SAFE = "".join(chr(c) for c in range(0x21, 0x7F)) + " "


def _has_control_chars(s: str) -> bool:
    return any(ord(ch) < 0x20 or 0x7F <= ord(ch) <= 0x9F for ch in s)


def _to_ascii(url: str) -> str:
    """IDNA-encode the host and percent-encode other non-ASCII characters.

    Needed because the URL ends up in a ``Location`` header, which must be ASCII.
    """
    parts = urlsplit(url)
    host = parts.hostname or ""
    try:
        ascii_host = host.encode("idna").decode("ascii")
    except UnicodeError:
        raise ValueError("url host is not a valid domain name") from None
    netloc = ascii_host
    if ":" in ascii_host:  # IPv6 literal
        netloc = f"[{ascii_host}]"
    if parts.port is not None:
        netloc = f"{netloc}:{parts.port}"
    if "@" in parts.netloc:
        userinfo = parts.netloc.rsplit("@", 1)[0]
        netloc = f"{quote(userinfo, safe=_ASCII_SAFE)}@{netloc}"
    return urlunsplit(
        (
            parts.scheme,
            netloc,
            quote(parts.path, safe=_ASCII_SAFE),
            quote(parts.query, safe=_ASCII_SAFE),
            quote(parts.fragment, safe=_ASCII_SAFE),
        )
    )


def validate_url(s: object) -> str:
    """Return the cleaned URL, or raise ``ValueError`` saying what to fix."""
    if not isinstance(s, str):
        raise ValueError("url must be a string")
    url = s.strip()
    if not url:
        raise ValueError("url must not be empty")
    if len(url) > MAX_URL_LENGTH:
        raise ValueError(f"url must be at most {MAX_URL_LENGTH} characters")
    # Checked before parsing: urlsplit silently drops CR, LF and TAB.
    if _has_control_chars(url):
        raise ValueError("url must not contain control characters (such as CR or LF)")
    try:
        parts = urlsplit(url)
        parts.port  # raises ValueError for a non-numeric or out-of-range port
    except ValueError:
        raise ValueError("url is not a well-formed URL") from None
    if parts.scheme.lower() not in ALLOWED_SCHEMES:
        raise ValueError("url must start with http:// or https://")
    if not parts.netloc or not parts.hostname:
        raise ValueError("url must include a host, e.g. https://example.com/")
    if not url.isascii():
        url = _to_ascii(url)
        if len(url) > MAX_URL_LENGTH:
            raise ValueError(
                f"url must be at most {MAX_URL_LENGTH} characters once encoded"
            )
    return url
