"""Exercise the matrix review closeout check without changing live reviews."""
from contextlib import redirect_stdout, redirect_stderr
from hashlib import sha256
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
import json
import unittest

import matrix_reviews as reviews


FIRST = "packages/gateway/src/test.ts"
SECOND = "packages/gateway-rust/tests/test.rs"
ORIGINAL = sha256(b"old").hexdigest()
UPDATED = sha256(b"new").hexdigest()
CLEAN = {"stale": {}, "at_freeze": {}, "changed": {}}


class ReviewTests(unittest.TestCase):
    def setUp(self):
        disposable = reviews.ROOT / ".jait/artifacts/disposable"
        disposable.mkdir(parents=True, exist_ok=True)
        directory = TemporaryDirectory(prefix="matrix-reviews-", dir=disposable)
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.ledger = self.root / reviews.REVIEWS
        self.ledger.parent.mkdir(parents=True)
        self.sources = {FIRST: ORIGINAL, SECOND: ORIGINAL}
        for path in self.sources:
            (self.root / path).parent.mkdir(parents=True)
            (self.root / path).write_bytes(b"old")
        self.rows = [{"item": "A", "files": self.sources},
                     {"item": "B", "files": {FIRST: ORIGINAL}}]
        self.ledger.write_text(json.dumps(self.rows))

    def test_distinguishes_preexisting_drift_and_later_edits(self):
        self.assertEqual(reviews.review_drift(self.root, self.sources), CLEAN)
        (self.root / SECOND).write_bytes(b"new")
        frozen = {FIRST: ORIGINAL, SECOND: UPDATED}
        (self.root / FIRST).write_bytes(b"new")
        self.assertEqual(reviews.review_drift(self.root, frozen), {
            "stale": {"A": sorted([FIRST, SECOND]), "B": [FIRST]},
            "at_freeze": {"A": [SECOND]},
            "changed": {"A": [FIRST], "B": [FIRST]},
        })
        (self.root / SECOND).write_bytes(b"old")
        report = reviews.review_drift(self.root, frozen)
        self.assertEqual(report["stale"]["A"], [FIRST])
        self.assertEqual(report["changed"]["A"], sorted([FIRST, SECOND]))

    def test_missing_files_and_incomplete_snapshot(self):
        (self.root / SECOND).unlink()
        report = reviews.review_drift(self.root, {SECOND: ORIGINAL})
        self.assertEqual(report["stale"], {"A": [SECOND]})
        self.assertEqual(report["at_freeze"], {"A": [FIRST], "B": [FIRST]})
        self.assertEqual(report["changed"], {"A": sorted([FIRST, SECOND]), "B": [FIRST]})

    def test_rejects_paths_outside_the_gateway_sources(self):
        for path in ("../escape", "/absolute", "packages/gateway/../secret",
                     "packages/gateway/.env", "packages/gateway/src/.jait/test",
                     "packages/another/src/test.ts", r"packages/gateway/src\test.ts"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                self.ledger.write_text(json.dumps([{"item": "A", "files": {path: ORIGINAL}}]))
                reviews.review_drift(self.root)

    def test_rejects_links_even_when_bytes_match(self):
        for path in (self.root / FIRST, (self.root / SECOND).parent, self.ledger):
            target = path.rename(path.with_suffix(".original"))
            path.symlink_to(target)
            with self.subTest(path=path), self.assertRaises(OSError):
                reviews.review_drift(self.root)
            path.unlink()
            target.rename(path)

    def test_rejects_ambiguous_or_malformed_evidence(self):
        for text in ("[]", '[{"item":"A","files":{},"files":{}}]',
                     json.dumps(self.rows * 2), json.dumps([{"item": "missing"}]),
                     json.dumps([{"item": "A", "files": {FIRST: "bad digest"}}])):
            with self.subTest(text=text), self.assertRaises(ValueError):
                self.ledger.write_text(text)
                reviews.review_drift(self.root)

    def test_live_check_is_read_only_and_returns_nonzero_on_drift(self):
        with patch.object(reviews, "ROOT", self.root):
            with redirect_stdout(StringIO()) as output:
                self.assertEqual(reviews.main(), 0)
                self.assertEqual(json.loads(output.getvalue()), CLEAN)
            original = self.ledger.read_bytes()
            (self.root / SECOND).write_bytes(b"new")
            with redirect_stdout(StringIO()) as output:
                self.assertEqual(reviews.main(), 1)
                self.assertEqual(json.loads(output.getvalue()), {**CLEAN, "stale": {"A": [SECOND]}})
            self.assertEqual(self.ledger.read_bytes(), original)
            self.ledger.unlink()
            with redirect_stderr(StringIO()) as error:
                self.assertEqual(reviews.main(), 2)
                self.assertIn("error", json.loads(error.getvalue()))


class ScopeTests(unittest.TestCase):
    def test_scoped_dependencies_and_shared_helpers(self):
        scope = {"functions": ["target"], "wiring": ["router"]}
        source = b"""
            fn router() { target(); other(); }
            fn target() { helper(); }
            fn helper() { let x = r#"}"#; }
            fn other() { unrelated(); }
        """
        def digest(data):
            return reviews.review_scope.fingerprint(reviews.review_scope.parse(data), scope, ORIGINAL)
        expected = digest(source)
        self.assertIsNotNone(expected)
        self.assertEqual(expected, digest(source.replace(b"unrelated", b"elsewhere")))
        for change in (source.replace(b'"}"', b'"{"'), source.replace(b"target();", b"other();"),
                       source.replace(b"fn target", b"fn gone"), source + b"fn target() {}",
                       source + b"fn broken("):
            self.assertNotEqual(expected, digest(change))

    def test_scope_retains_full_snapshot_check_and_deduplicates_cases(self):
        path = "packages/gateway-rust/tests/binary_review.rs"
        old = b"fn checked() {} fn other() {}"
        new = old.replace(b"other", b"elsewhere")
        original = sha256(old).hexdigest()
        scope = {"functions": ["checked"], "original": original}
        scope["sha256"] = reviews.review_scope.fingerprint(reviews.review_scope.parse(old), scope, original)
        rows = [dict(item=name, test="checked", files={path: original}) for name in ("A", "B")]
        pins = {row["item"]: {path: scope} for row in rows}
        area = reviews.ROOT / ".jait/artifacts/disposable"
        area.mkdir(exist_ok=True, parents=True)
        with TemporaryDirectory(dir=area) as folder, patch.object(reviews, "PINS", Path(folder) / "pins"):
            root = Path(folder)
            reviews.PINS.write_text(json.dumps(pins))
            for file, data in [(reviews.REVIEWS, json.dumps(rows).encode()), (path, new)]:
                (root/file).parent.mkdir(exist_ok=True, parents=True)
                (root/file).write_bytes(data)
            report = reviews.review_drift(root, {path: original})
            self.assertEqual(report["stale"], {})
            self.assertEqual(report["changed"], {"A": [path], "B": [path]})
            self.assertEqual(reviews.review_drift(root, {path: sha256(new).hexdigest()}), CLEAN)
            (root/path).write_bytes(b"fn checked() { changed(); }")
            cases = set()
            self.assertEqual(len(reviews.review_drift(root, affected=cases)["stale"]), 2)
            self.assertEqual(cases, {("binary_review", "checked")})


if __name__ == "__main__":
    unittest.main()
