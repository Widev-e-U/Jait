"""Rust comparison scopes. Parse once per changed file, never execute its contents."""
from functools import lru_cache
import hashlib
import os
import json
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent


@lru_cache(maxsize=1)
def parser():
    target = HERE.parents[2] / ".jait/artifacts/disposable/matrix-review-scope-v1"
    if target.resolve() != target:
        raise ValueError("unsafe review parser output")
    target.mkdir(parents=True, exist_ok=True)
    subprocess.run(["cargo", "build", "--quiet", "--locked", "--offline",
                    "--manifest-path", HERE / "review-scope/Cargo.toml",
                    "--target-dir", target], check=True, env={
                        **os.environ, "TMPDIR": str(target)})
    return target / "debug/matrix-review-scope"


def parse(source):
    return json.loads(subprocess.check_output([parser()], input=source))


def fingerprint(parts, scope, original):
    """Include shared declarations and follow local names, including method calls.

    Wiring functions are pinned in full but their sibling handlers are independent.
    Explicit roots must be unique. For helper collisions include every definition.
    """
    roots = scope.get("functions", [])
    wiring = scope.get("wiring", [])
    if not parts or not roots or any(not name or len(parts.get(name, [])) != 1
                                     for name in roots + wiring):
        return None
    selected = {}
    pending = set(roots) | {""}
    while pending:
        name = pending.pop()
        if name in selected or name in wiring:
            continue
        selected[name] = [body for body, _ in parts.get(name, [])]
        for _, refs in parts.get(name, []):
            pending.update(ref for ref in refs if ref in parts and ref != name)
    for name in wiring:
        selected[name] = [body for body, _ in parts[name]]
    payload = [original, roots, wiring, selected]
    return hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()


def matches(parts, scope, original):
    actual = fingerprint(parts, scope, original)
    return actual is not None and actual == scope.get("sha256")


if __name__ == "__main__":
    # Renderer supplies the exact strings it read, never paths to open.
    data = json.load(sys.stdin)
    parsed = {path: parse(text.encode()) for path, text in data["sources"].items()}
    print(json.dumps([matches(parsed[path], scope, original)
                      for path, scope, original in data["checks"]]))
