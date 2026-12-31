"""Check matrix review fingerprints without modifying evidence or granting credit."""
from contextlib import ExitStack, contextmanager
from pathlib import Path
import hashlib
import json
import os
import re
import stat
import sys

import review_scope


ROOT = Path(__file__).resolve().parents[3]
REVIEWS = "packages/gateway-rust/docs/matrix-reviews.json"
PINS = Path(__file__).with_name("review-scopes.json")


# Nested integration modules share their parent Cargo test target.
MODULES = {
    "thread/node_recovery.rs": "binary_thread_routes",
    "thread/chat_actions.rs": "binary_thread_routes",
    "nodes/resource_workers.rs": "binary_node_credentials",
    "boot/utcp.rs": "binary_boot_services",
}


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


def review_drift(root, sources=None, *, capture=None, affected=None):
    """Report differences for every row, hashing each shared input only once."""
    with _open_input(root, REVIEWS) as stream:
        reviews = json.load(stream, object_pairs_hook=_unique_keys)
    if not isinstance(reviews, list) or not reviews:
        raise ValueError("expected a nonempty matrix review list")
    if sources is not None and not isinstance(sources, dict):
        raise ValueError("invalid frozen sources")
    result = {"stale": {}, "at_freeze": {}, "changed": {}}
    live = {}
    parsed = {}
    pins = json.loads(PINS.read_bytes(),
                      object_pairs_hook=_unique_keys)
    scoped = {path for scopes in pins.values() for path in scopes}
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
                        if path in scoped and path.startswith("packages/gateway-rust/") and path.endswith(".rs"):
                            source = stream.read()
                            live[path] = hashlib.sha256(source).hexdigest()
                            parsed[path] = source
                        else:
                            live[path] = hashlib.file_digest(stream, "sha256").hexdigest()
                except FileNotFoundError:
                    live[path] = None
            current = expected == live[path]
            scope = pins.get(item, {}).get(path)
            if (not current and path in parsed and scope and scope["original"] == expected
                    and ("/tests/" not in path or all(fn in (row.get("test"), row.get("exclusionTest"))
                                                     for fn in scope["functions"]))):
                if isinstance(parsed[path], bytes):
                    parsed[path] = review_scope.parse(parsed[path])
                current = review_scope.matches(parsed[path], scope, expected)
            if not current:
                result["stale"].setdefault(item, []).append(path)
            if sources is not None:
                frozen = sources.get(path)
                if not (current if frozen == live[path] else expected == frozen):
                    result["at_freeze"].setdefault(item, []).append(path)
                if frozen != live[path]:
                    result["changed"].setdefault(item, []).append(path)
    if affected is not None:
        for row in reviews:
            if row["item"] not in result["stale"]:
                continue
            for name in filter(None, [row["test"], row.get("exclusionTest")]):
                suites = []
                for path in row["files"]:
                    relative = path.removeprefix("packages/gateway-rust/tests/")
                    if relative not in MODULES and not re.fullmatch(r"[a-z0-9_]+[.]rs", relative):
                        continue
                    with _open_input(root, path) as stream:
                        if re.search(r"(?m)^\s*(?:async\s+)?fn\s+" + re.escape(name) + r"\s*\(",
                                     stream.read().decode()):
                            stem = Path(path).stem
                            suites.append((MODULES[relative], f"{stem}::{name}")
                                          if relative in MODULES else (stem, name))
                if len(suites) != 1:
                    raise ValueError(f"Missing or ambiguous reviewed test: {name}")
                affected.add(suites[0])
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
