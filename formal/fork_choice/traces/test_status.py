"""S1 compares exact block identities, including a stale read after a reorg."""

import unittest

from replay import replay, transitions
from status import status_contract, status_rows

G, A, B, X, U = (f"{i:064x}" for i in range(5))
WRITER = f"""ForkChoice 2
1 Initial 0 {G} -
2 Commit 1 {A} {G} 1 {A} - | 1 99 1 -
3 Commit 1 {B} {G} 1 {A} - | 1 99 1 -
4 Commit 2 {X} {B} 2 {X} 1 {B} {B} | 1 99 1 {B}
"""
READS = f"""BlockStatus 1
1 {A} - NotYetFinalized
2 {A} {B} CantBeFinalized
3 {B} {B} Finalized
4 {G} {B} Finalized
5 {X} {B} NotYetFinalized
6 {U} {B} CantBeFinalized
"""


class StatusTests(unittest.TestCase):
    def test_final_prefix(self):
        result = replay(WRITER, "S1", status=READS)
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_wrong_answers(self):
        for n in range(1, 7):
            with self.subTest(query=n):
                lines = READS.splitlines()
                prefix, answer = lines[n].rsplit(" ", 1)
                wrong = "NotYetFinalized" if answer == "Finalized" else "Finalized"
                lines[n] = prefix + " " + wrong
                result = replay(WRITER, "S1", status="\n".join(lines) + "\n")
                self.assertEqual(result.returncode, 12, result.stdout)
                self.assertIn("Invariant ObservedS1 is violated", result.stdout)

    def test_bad_capture(self):
        for text in (READS[:-1], "BlockStatus 1\n", READS.replace("\n2 ", "\n3 ", 1),
                     READS.replace("CantBeFinalized", "Missing"), READS.replace(f"{A} {B}", f"{A} {U}")):
            with self.assertRaises(ValueError):
                status_rows(transitions(WRITER, "S1"), text)
        with self.assertRaises(ValueError):
            replay(WRITER, "S1")

    def test_probe_contract(self):
        queries = [f" P  EXPECT_POW_BLOCK_FINALITY ({q} => Some({a}))"
                   for _, q, _, a in (line.split() for line in READS.splitlines()[1:])]
        log = "\n".join([f" P  LOAD_POW (1 - {A}, parent: {G})", queries[0],
                         f" P  LOAD_POW (1 - {B}, parent: {G})",
                         f" P  LOAD_POW (2 - {X}, parent: {B})", *queries[1:]])
        status_contract(WRITER, READS, log)
        for wrong in (READS.replace(f"{X} {B}", f"{X} -"), READS.replace("CantBe", "NotYet"),
                      "\n".join(READS.splitlines()[:-1]) + "\n"):
            with self.assertRaises(ValueError):
                status_contract(WRITER, wrong, log)
