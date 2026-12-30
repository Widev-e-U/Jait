"""Check matrix review fingerprints without modifying evidence or granting credit."""
from contextlib import ExitStack, contextmanager
from pathlib import Path
import hashlib
import json
import os
import re
import stat
import sys


ROOT = Path(__file__).resolve().parents[3]
REVIEWS = "packages/gateway-rust/docs/matrix-reviews.json"


@contextmanager
def _open_input(root, name):
    # Match the package boundary in matrix-map.mjs. Walk by directory descriptor
    # so a concurrent symlink replacement cannot redirect a read outside it.
    parts = name.split("/")
    if (not name.startswith(("packages/gateway/", "packages/gateway-rust/"))
            or "\\" in name or ".." in name
            or any(not part or part.startswith(".") or part == "node_modules" for part in parts)):
        raise ValueError(f"unsafe matrix review path: {name!r}")
    with ExitStack() as stack:
        flags = os.O_RDONLY | os.O_NOFOLLOW
        directory = None
        for part in (root, *parts[:-1]):
            directory = os.open(part, flags | os.O_DIRECTORY, dir_fd=directory)
            stack.callback(os.close, directory)
        fd = os.open(parts[-1], flags | os.O_NONBLOCK, dir_fd=directory)
        stack.callback(os.close, fd)
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise ValueError(f"expected regular review input: {name}")
        with os.fdopen(fd, "rb", closefd=False) as stream:
            yield stream


def _unique_keys(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("duplicate key in matrix reviews")
    return result


def review_drift(root, sources=None, *, capture=None):
    """Report differences for every row, hashing each shared input only once."""
    with _open_input(root, REVIEWS) as stream:
        reviews = json.load(stream, object_pairs_hook=_unique_keys)
    if not isinstance(reviews, list) or not reviews:
        raise ValueError("expected a nonempty matrix review list")
    if sources is not None and not isinstance(sources, dict):
        raise ValueError("invalid frozen sources")
    result = {"stale": {}, "at_freeze": {}, "changed": {}}
    live = {}
    seen = set()
    for row in reviews:
        item = row.get("item") if isinstance(row, dict) else None
        if not isinstance(item, str) or not item.strip() or item in seen:
            raise ValueError(f"missing or duplicate matrix review item: {item!r}")
        seen.add(item)
        files = row.get("files")
        if not isinstance(files, dict) or not files:
            raise ValueError(f"missing matrix review files for {item}")
        for path, expected in sorted(files.items()):
            if not isinstance(expected, str) or not re.fullmatch("[0-9a-f]{64}", expected):
                raise ValueError(f"invalid review digest for {path}")
            if path not in live:
                try:
                    with _open_input(root, path) as stream:
                        digest = hashlib.sha256()
                        for chunk in iter(lambda: stream.read(64 * 1024), b""):
                            digest.update(chunk)
                    live[path] = digest.hexdigest()
                except FileNotFoundError:
                    live[path] = None
            if expected != live[path]:
                result["stale"].setdefault(item, []).append(path)
            if sources is not None:
                frozen = sources.get(path)
                if expected != frozen:
                    result["at_freeze"].setdefault(item, []).append(path)
                if frozen != live[path]:
                    result["changed"].setdefault(item, []).append(path)
    if capture is not None:
        capture.update(live)
    return result


def main():
    try:
        report = review_drift(ROOT)
    except (OSError, ValueError) as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        return 2
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return int(bool(report["stale"]))


if __name__ == "__main__":
    sys.exit(main())
