"""CLI entry point: ``python -m app``."""

import argparse
import sys
from pathlib import Path

from app.server import make_server
from app.store import LinkStore, StoreError


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(prog="python -m app", description="Run the link shortener.")
    parser.add_argument("--host", default="127.0.0.1", help="interface to bind (default: 127.0.0.1)")
    parser.add_argument("--port", type=int, default=8000, help="port to listen on (default: 8000)")
    parser.add_argument(
        "--data",
        type=Path,
        default=Path("data/links.json"),
        help="JSON data file (default: data/links.json)",
    )
    parser.add_argument(
        "--base-url",
        default=None,
        help="prefix for short_url in responses (default: http://<host>:<port>)",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    try:
        store = LinkStore(args.data)
    except StoreError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    base_url = args.base_url or f"http://{args.host}:{args.port}"
    server = make_server(args.host, args.port, store, base_url)
    host, port = server.server_address[:2]
    print(f"Serving on http://{host}:{port} (data: {args.data}, base URL: {base_url})", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
