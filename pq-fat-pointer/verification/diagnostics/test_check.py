"""Fast consistency checks for supplemental roster evidence."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
import tempfile
import unittest

from check_admission import corpus
from register import examples
from register.capture import REGISTER, V

from . import check, derive


class Inputs(unittest.TestCase):
    def test_model_pin(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "RustRoster.lean"
            path.write_text("different source\n")
            with self.assertRaisesRegex(ValueError, "Unexpected source"):
                derive.read(path, derive.MODEL)

    def test_driver_only_redirects_results(self):
        original = derive.read(V / "RunAdmission.lean", derive.ADAPTER)
        lifted = derive.driver(original)
        self.assertEqual(lifted.count("LookupView.regions "), 1)
        self.assertEqual(lifted.count("LookupView.offset "), 1)
        restored = lifted.replace("LookupView.regions ", "RustPilot.executeParts ")
        restored = restored.replace("LookupView.offset ", "RustPilot.execute ")
        marker = "open Aeneas.Std"
        self.assertEqual(restored[restored.index(marker):], original[original.index(marker):])

    def test_template(self):
        self.assertEqual((derive.HERE / "LookupView.lean.in").read_text().count(
            "-- Lift RustRoster here."), 1)
        self.assertEqual(sha256((V / "RunAdmission.lean").read_bytes()).hexdigest(), derive.ADAPTER)


class Evidence(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        records = examples.parse((REGISTER / examples.FILE).read_bytes())
        cls.rows = [row for row in records if row[0] == "admission"]
        cls.cases = list(corpus())

    def test_frozen_inputs(self):
        check.match_inputs(self.cases, self.rows)
        with self.assertRaises(ValueError):
            check.match_inputs(self.cases[::-1], self.rows)
        rows = deepcopy(self.rows)
        rows[0][5] = "0" * 64
        with self.assertRaises(ValueError):
            check.match_inputs(self.cases, rows)

    def test_skipped_inputs(self):
        rows = deepcopy(self.rows)
        self.assertEqual(len(check.EXTRA), 9)
        self.assertEqual(len(check.LARGE), 7)
        self.assertEqual(rows[0][10], "skipped")
        rows[0][10] = rows[0][6]
        with self.assertRaisesRegex(ValueError, "coverage"):
            check.match_inputs(self.cases, rows)

    def expected(self):
        # Synthetic observations exercise the table validator only.
        outputs = {i: "reject" if row[6] == "reject" else " ".join([row[6], *row[12:]])
                   for i, row in enumerate(self.rows)}
        return {"Lean": outputs.copy(), "Rust": outputs.copy(), "cached": outputs.copy(),
                "direct": {i: outputs[i] for i, r in enumerate(self.rows) if r[1] in check.EXTRA}}

    def test_separate_counts(self):
        lines = check.table(self.rows, self.expected()).decode().splitlines()
        data = [line.split("\t") for line in lines[1:]]
        self.assertEqual(len(data), 328)
        self.assertEqual(sum(r[3] == r[4] == "skipped" for r in data), 7)
        self.assertEqual(sum(r[3] != "skipped" for r in data), 312)
        self.assertEqual(sum(r[4] != "skipped" for r in data), 9)
        self.assertEqual(sum(r[5] == "reject" for r in data), 183)
        self.assertEqual(data[0][5], "135168 53248 81920 310512")

    def test_missing_or_changed_execution(self):
        for kind in ("Lean", "Rust", "cached", "direct"):
            for missing in (False, True):
                values = self.expected()
                index = next(iter(values[kind]))
                if missing:
                    del values[kind][index]
                else:
                    values[kind][index] = "incorrect regions"
                with self.subTest(kind=kind, missing=missing), self.assertRaises(ValueError):
                    check.table(self.rows, values)

    def test_wrong_shared_offset(self):
        values = self.expected()
        for model in ("Lean", "Rust", "cached"):
            values[model][0] = "135167 53248 81919 310513"
        with self.assertRaisesRegex(ValueError, "replay record"):
            check.table(self.rows, values)

    def test_extra_run_cannot_be_skipped(self):
        values = self.expected()
        values["direct"][next(iter(values["direct"]))] = "skipped"
        with self.assertRaisesRegex(ValueError, "Inconsistent results"):
            check.table(self.rows, values)

    def test_cannot_count_cached_as_direct(self):
        values = self.expected()
        values["direct"][0] = values["cached"][0]
        with self.assertRaisesRegex(ValueError, "direct comparison"):
            check.table(self.rows, values)


if __name__ == "__main__":
    unittest.main()
