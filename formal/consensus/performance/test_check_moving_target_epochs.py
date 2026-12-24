"""Synthetic P-099 epoch accounting examples and telemetry rejection controls."""

import json
import re
import unittest
from pathlib import Path

from check_moving_target_epochs import check


HERE = Path(__file__).resolve().parent
MODELS = HERE.parent / "moving_target"
CASES = {
    "continuous": ("MovingTarget.cfg", [1, 0, 0, 0, 0, 0]),
    "restored": ("MovingTargetRestored.cfg", [3, 4, 3, 2, 1, 0]),
    "equal": ("MovingTargetEqual.cfg", [2, 2, 2, 2, 2, 2]),
    "insufficient": ("MovingTargetSlow.cfg", [3, 4, 5, 6, 7, 8]),
}


def fixture(name):
    return (HERE / "epochs" / f"synthetic_{name}.jsonl").read_text(encoding="utf-8").splitlines()


def modified(name, row_index, **fields):
    rows = [json.loads(line) for line in fixture(name)]
    rows[row_index].update(fields)
    return [json.dumps(row) for row in rows]


def model_constants(name):
    text = (MODELS / name).read_text(encoding="utf-8")
    values = {key: int(re.search(rf"\b{key}\s*=\s*(\d+)", text).group(1))
              for key in ("MaxGap", "MaxEpoch", "MaxArrival", "Service")}
    available = re.search(r"AvailableEpochs\s*=\s*\{([^}]*)\}", text).group(1)
    values["AvailableEpochs"] = {int(value.strip()) for value in available.split(",")}
    return values


class MovingTargetEpochTests(unittest.TestCase):
    def test_four_authored_cases_match_documented_finite_config_schedules(self):
        for name, (cfg, gaps) in CASES.items():
            with self.subTest(name=name):
                report = check(fixture(name))
                model = model_constants(cfg)
                self.assertTrue(report["synthetic"])
                self.assertEqual(report["expected_epochs"], model["MaxEpoch"])
                self.assertEqual(report["initial_verified"], 0)
                self.assertLessEqual(report["initial_tip"], model["MaxGap"])
                self.assertEqual([row["gap_after"] for row in report["epochs"]], gaps)
                self.assertEqual({row["epoch"] for row in report["epochs"]
                                  if row["availability"] == "available"},
                                 model["AvailableEpochs"])
                for row in report["epochs"]:
                    self.assertLessEqual(row["arrivals"], model["MaxArrival"])
                    demand = row["gap_before"] + row["arrivals"]
                    # These authored toy rows mirror the cfg's chosen Service;
                    # the checker NEVER infers or enforces it for arbitrary inputs.
                    self.assertEqual(row["observed_completed_service"],
                                     min(demand, model["Service"] if row["availability"] == "available" else 0))
                    self.assertEqual(row["gap_after"], max(0, demand - row["observed_completed_service"]))
                    self.assertIsNone(row["service_capacity"])
                self.assertIsNone(report["summary"]["service_capacity"])

    def test_queue_drains_without_identifying_capacity(self):
        report = check(fixture("continuous"))
        self.assertEqual(report["epochs"][0]["observed_completed_service"], 2)
        self.assertTrue(report["epochs"][2]["queue_drained"])
        self.assertEqual(report["epochs"][2]["observed_completed_service"], 1)
        self.assertIsNone(report["epochs"][2]["service_capacity"])
        self.assertIsNone(report["summary"]["service_capacity"])
        self.assertEqual(report["summary"]["gap_at_end"], 0)
        self.assertEqual(check(fixture("equal"))["summary"]["gap_at_end"], 2)
        self.assertEqual(check(fixture("insufficient"))["summary"]["gap_at_end"], 8)

    def test_unavailable_and_censored_are_not_interchangeable(self):
        report = check(fixture("censored"))
        self.assertTrue(report["synthetic"])
        self.assertEqual(report["summary"]["unavailable_epochs"], 1)
        self.assertEqual(report["summary"]["censored_epochs"], 2)
        self.assertEqual(report["summary"]["observed_arrivals"], 1)
        self.assertEqual(report["summary"]["last_observed_gap"], 3)
        self.assertIsNone(report["summary"]["gap_at_end"])
        self.assertEqual(report["epochs"][1]["gap_before"], 3)
        self.assertIsNone(report["epochs"][2]["gap_before"])
        self.assertIsNone(report["epochs"][1]["observed_completed_service"])
        self.assertIsNone(report["epochs"][1]["service_capacity"])

    def test_rejects_inconsistent_telemetry_and_silent_missing_epochs(self):
        cases = [
            (modified("continuous", 1, arrivals=2), "tip increment differs"),
            (modified("continuous", 1, verified_increment=1), "verified-prefix increment differs"),
            (modified("continuous", 1, tip=4), "tip increment differs"),
            (modified("continuous", 1, verified=3), "verified-prefix increment differs"),
            (modified("continuous", 1, gap=0), "incoherent verified prefix or observed gap"),
            (modified("continuous", 1, availability="unavailable"), "unavailable epoch cannot"),
            (modified("continuous", 1, availability="unknown"), "unknown epoch availability"),
            (modified("continuous", 1, verified_increment=4, verified=4), "incoherent verified prefix"),
            (modified("continuous", 1, epoch=2), "epochs must be contiguous"),
            (modified("continuous", 1, t_ns=0), "timestamps must increase"),
            (modified("continuous", 0, initial_gap=1), "incoherent initial"),
            (modified("continuous", 0, initial_verified=3), "incoherent initial"),
            (modified("continuous", 0, expected_epochs=5), "epochs must be contiguous"),
            (modified("continuous", 0, synthetic=1), "synthetic boolean"),
            (modified("continuous", 1, extra="trace"), "expected fields"),
            (modified("censored", 2, arrivals=0), "expected fields"),
            (modified("continuous", 7, t_ns=7), "end must coincide"),
            (fixture("continuous")[:2] + fixture("continuous")[3:], "epochs must be contiguous"),
            (fixture("continuous")[:-2] + fixture("continuous")[-1:], "unmarked or missing epoch"),
            (fixture("continuous")[:-1], "missing start or end"),
            (['{"type":"start","type":"epoch"}'], "duplicate JSON field"),
        ]
        for rows, message in cases:
            with self.subTest(message=message, rows=rows[:2]), self.assertRaisesRegex(ValueError, message):
                check(rows)
        rows = [json.loads(line) for line in fixture("censored")]
        rows[3] = {"type": "epoch", "epoch": 3, "t_ns": 3, "availability": "available",
                   "arrivals": 1, "verified_increment": 1, "tip": 4, "verified": 1, "gap": 3}
        with self.assertRaisesRegex(ValueError, "complete epoch after censored state"):
            check([json.dumps(row) for row in rows])


if __name__ == "__main__":
    unittest.main()
