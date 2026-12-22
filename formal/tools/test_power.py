"""Exercise the large-power adapter without running TLC."""

from itertools import product
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "consensus"))
from power import limbs, reduced


class PowerTests(unittest.TestCase):
    def test_every_subset(self):
        t = 2_000_000_000_000_000_000
        for raw in ((10**12, 2*10**12), (t-1, t, t+1),
                    (256250003, 256249999, 256249999, 256249999),
                    (11, 9_876_543_210, 2_345_678_911, 1_234_567_891)):
            small = reduced(raw)
            self.assertLess(3*sum(small), 2**31)
            for subset in product((False, True), repeat=len(raw)):
                for k in (1, 2):
                    def enough(ws):
                        support = sum(w for use, w in zip(subset, ws) if use)
                        return support >= k*sum(ws)//3 + 1
                    self.assertEqual(enough(raw), enough(small))

    def test_fail_closed(self):
        for raw in ((), (0,1), (2**63,), (10**12,) * 16 + (1,)):
            with self.assertRaises(ValueError):
                reduced(raw)

    def test_exact_digits(self):
        for n in (0, 1, 65535, 65536, 2**64-1):
            digits = limbs(n)
            self.assertEqual(len(digits), 4)
            self.assertEqual(sum(b << (16*i) for i, b in enumerate(digits)), n)
