"""Check inventory accounting and keep incomplete runs distinct from acceptance."""
import json
from pathlib import Path
import tempfile
import unittest

from . import kernels as k


class Outcome(unittest.TestCase):
    def test_success_requires_zero_status(self):
        self.assertEqual(k.outcome("con-ron", 0, "accepted"), "accepted")
        for code in (1, 2, 3, 101, -6):
            with self.subTest(code=code), self.assertRaises(RuntimeError):
                k.outcome("con-ron", code, "accepted")

    def test_budget_is_incomplete(self):
        log = ("con-ron: error: fuel exhausted: whnfCore "
               "[at theorem ApplicationTrace.identity_eval, fold position 8636] (--verified)")
        for cmd in k.EXTRA:
            self.assertEqual(k.outcome(cmd, 3, log),
                             "fuel exhausted in whnfCore at theorem ApplicationTrace.identity_eval")
        with self.assertRaises(RuntimeError):
            k.outcome("leanchecker", 3, log)
        with self.assertRaises(RuntimeError):
            k.outcome("con-ron", 1, log)

    def test_verified_mode(self):
        for cmd in k.EXTRA:
            self.assertEqual(k.command(cmd, Path("example")),
                             ["--verified", "--jobs=2", Path("example")])

    def test_export_selection(self):
        for roots in ([], ["--"], ["x y"]):
            with self.subTest(roots=roots), self.assertRaises(ValueError):
                k.export({}, Path("."), Path("unused"), roots)


class Inventory(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.fixture = Path(self.temp.name) / "test.ndjson"
        # A minimal fixture for the inventory reader only. No proof terms are run.
        self.records = [{"meta": {"format": {"version": "3.1.0"}}}]
        for i, name in enumerate(k.ALLOWED + ["Test", "lemma"], 1):
            self.records.append({"in": i, "str": {"pre": 4 if i == 5 else 0, "str": name}})
        self.records.extend({"axiom": {"name": i}} for i in range(1, 4))
        self.records.append({"thm": {"name": 5}})

    def check(self):
        self.fixture.write_text("".join(json.dumps(row) + "\n" for row in self.records))
        return k.inspect(self.fixture, {"Test.lemma": "theorem"})

    def test_found(self):
        self.assertEqual(self.check()["roots"], {"theorem": 1})

    def test_omitted_or_duplicate(self):
        original = self.records.pop()
        with self.assertRaises(ValueError):
            self.check()
        self.records.extend([original, original])
        with self.assertRaises(ValueError):
            self.check()

    def test_new_axiom(self):
        self.records.insert(-1, {"axiom": {"name": 4}})
        with self.assertRaises(ValueError):
            self.check()

    def test_kind_or_safety_changed(self):
        self.records[-1] = {"def": {"name": 5, "safety": "safe"}}
        with self.assertRaises(ValueError):
            self.check()
        self.records[-1] = {"thm": {"name": 5, "isUnsafe": True}}
        with self.assertRaises(ValueError):
            self.check()
