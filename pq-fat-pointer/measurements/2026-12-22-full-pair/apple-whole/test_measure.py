"""Synthetic parser checks only. No Apple execution or timings."""
import json
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from measure import LABELS, SPLIT, STAGES, TRAINING, check_dispatch, checks, compare, pgo_evidence, sha


def trace(*, split=128, sme=True, diagnostic=True):
    lines = []
    if split:
        lines.append(SPLIT + (" tile=256" if split == 256 else ""))
    if sme:
        lines += [
            "blake3 fixed: backend=streaming-sve rows=128 width=448",
            "blake3 planes: backend=sme planes=472",
            "signer diagonal: backend=sme rows=1024 gates=3793 planes=4",
            "signer diagonal: backend=sme rows=1024 gates=3793 planes=4",
            "whir ring: backend=sme-early lanes=49 planes=1568",
        ]
    else:
        lines += [
            "blake3 fixed: backend=neon-xar rows=128 width=448",
            "blake3 planes: backend=scalar planes=472",
            "signer diagonal: backend=cpu rows=1024 gates=3793",
            "signer diagonal: backend=cpu rows=1024 gates=3793",
        ]
    lines += ["signer fold: backend=neon rows=1024 pairs=7721"] * 2
    if diagnostic:
        if split:
            lines += [f"split callback returned: rows={split}",
                      "base completed: split width=56 lead=2097152 body=100663296"]
        else:
            lines += ["base completed: whole width=49 words=102760448"]
        counts = "hash=472 signer=8 ring=1568" if sme else "hash=0 signer=0 ring=0"
        lines.append(f"matrix completed: {counts} other=0 portable=0")
        lines.append(f'span=NTT  kind="base encode" log_domain=21 lanes={56 if split else 49} busy_ms=2.50')
    return "\n".join(lines)


class Harness(unittest.TestCase):
    def test_all_layouts_and_controls(self):
        for label, size, alt in [("reference", 0, False), ("candidate", 128, False),
                                 ("reference", 128, True), ("candidate", 256, True)]:
            for sme in (True, False):
                for diagnostic in (True, False):
                    text = trace(split=size, sme=sme, diagnostic=diagnostic)
                    got = check_dispatch(text, label, sme, diagnostic, alt)
                    self.assertEqual(got, 2.50 if diagnostic else None)

    def test_missing_events(self):
        for sme in (True, False):
            lines = trace(sme=sme).splitlines()
            for i, _ in enumerate(lines):
                with self.subTest(sme=sme, line=i), self.assertRaises(ValueError):
                    check_dispatch("\n".join(lines[:i] + lines[i + 1:]), "candidate", sme, True)

    def test_wrong_execution(self):
        for a, b in [("hash=472", "hash=471"), ("portable=0", "portable=1"),
                     ("ring=1568", "ring=0"), ("signer=8", "signer=7"),
                     ("body=100663296", "body=1"), ("rows=128", "rows=256"),
                     ("planes=472", "planes=0"), ("lanes=56", "lanes=49"),
                     ("rows=1024", "rows=1023"), ("other=0", "other=1")]:
            with self.subTest(a=a), self.assertRaises(ValueError):
                check_dispatch(trace().replace(a, b), "candidate", True, True)
        for more in ["gpu leaves: dispatched", "gpu parents: dispatched", SPLIT]:
            with self.assertRaises(ValueError):
                check_dispatch(trace() + "\n" + more, "candidate", True, True)
        with self.assertRaises(ValueError):
            check_dispatch(trace(), "candidate", True, False)
        with self.assertRaises(ValueError):
            check_dispatch(trace(sme=False) + "\nblake3 fixed: backend=streaming-sve rows=128 width=448",
                           "candidate", False, True)
        with self.assertRaises(ValueError):
            check_dispatch(trace(split=128), "candidate", True, True, True)

    def test_byte_comparison_independent_of_pin(self):
        with tempfile.TemporaryDirectory() as d, patch("measure.sha", return_value="pin"), patch("measure.PIN", "pin"):
            root = Path(d)
            for label, size in [("reference", 0), ("candidate", 128)]:
                dst = root / "1" / label
                dst.mkdir(parents=True)
                (dst / "parent.full").write_bytes(bytes(309580))
                (dst / "prove.log").write_text(trace(split=size, diagnostic=False))
                item = {"prove": {"stage_" + k: 1 for k in STAGES}, "verify": {}, "reference_verify": {}}
                (dst / "trial.json").write_text(json.dumps(item))
            self.assertEqual(len(checks(root, 1)[0]), 1)
            shutil.copytree(root / "1", root / "2")
            for label in ("reference", "candidate"):
                (root / "2" / label / "parent.full").write_bytes(bytes(309579) + b"y")
            with self.assertRaisesRegex(ValueError, "Different parent bytes across pairs"):
                checks(root, 2)
            (dst / "parent.full").write_bytes(bytes(309579) + b"x")
            with self.assertRaisesRegex(ValueError, "Different parent bytes"):
                checks(root, 1)

    def test_training_evidence(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "training-reader").write_bytes(b"plain")
            hashes = {}
            for label in LABELS:
                work = root / (label + "-pgo")
                train = work / "training"
                train.mkdir(parents=True)
                (train / "model").write_text("model-" + label)
                (work / "full_pair").write_text("release-" + label)
                hashes[label] = sha(work / "full_pair")
                (work / "profile.profdata").write_text("profile-" + label)
                for key in TRAINING:
                    (train / (key + ".full")).write_text(key)
            evidence = pgo_evidence(root, hashes)
            self.assertEqual(set(evidence["parents_sha256"]), {"h11-h10", "h10-h10", "h11-h11", "s8-sparse"})
            self.assertEqual(evidence["held_out"], "h10-h11")
            for name, data in [("training/h10-h11.full", b"unexpected"),
                               ("training/h11-h10.full", b"changed"),
                               ("training/model", b"plain"), ("full_pair", b"untrained"),
                               ("profile.profdata", b"")]:
                path = work / name
                original = path.read_bytes() if path.exists() else None
                path.write_bytes(data)
                with self.subTest(name=name), self.assertRaises(ValueError):
                    pgo_evidence(root, hashes)
                if original is None:
                    path.unlink()
                else:
                    path.write_bytes(original)
            with patch("measure.PIN", evidence["parents_sha256"]["h11-h10"]):
                with self.assertRaisesRegex(ValueError, "held-out"):
                    pgo_evidence(root, hashes)

    def test_paired_medians(self):
        def row(x):
            fields = ("seconds", "wall_s", "peak_kib", "faults", "system_s", "user_s")
            vals = {k: x for k in fields}
            vals.update({"stage_" + k: x for k in STAGES})
            return {"prove": vals, "verify": {"seconds": x, "peak_kib": x}}
        result = compare([{"reference": row(x), "candidate": row(y)}
                          for x, y in [(1, .5), (2, 3), (100, 90)]])
        self.assertEqual(result["seconds"]["wins"], 2)
        self.assertAlmostEqual(result["stage_commit"]["paired_pct"], -10.0)


if __name__ == "__main__":
    unittest.main()
